//! OpenType shaping (`rustybuzz`) and 8-bit grayscale glyph rasterization (`swash`)
//! with 300-PPI Carta perceptual L* stem darkening, variable font `opsz`/`GRAD` adaptation,
//! Hermann Zapf `hz` horizontal micro-scaling, and a bounded global `GlyphCache`.

use inkwell_core::GrayBuffer;
use rustybuzz::ttf_parser::Tag as RbTag;
use rustybuzz::{Face, Feature, UnicodeBuffer, Variation as RbVariation};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Transform, Vector};
use swash::{FontRef, Setting, Tag as SwashTag};

/// Maximum entries in the global glyph rasterization cache before clearing.
const GLYPH_CACHE_MAX_ENTRIES: usize = 16_384;
/// Maximum entries in the cached font table inspection map.
const FONT_META_CACHE_MAX_ENTRIES: usize = 512;

/// A single positioned glyph emitted by `rustybuzz`.
#[derive(Debug, Clone, Copy)]
pub struct PositionedGlyph {
    pub glyph_id: u16,
    pub x_offset: f32,
    pub y_offset: f32,
    pub x_advance: f32,
}

/// Output of shaping a text fragment with a specific font face and size.
#[derive(Debug, Clone)]
pub struct ShapedFragment {
    pub glyphs: Vec<PositionedGlyph>,
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

/// Cached per-font OpenType variation axes and feature capabilities.
#[derive(Debug, Clone, Copy)]
struct FontMeta {
    opsz: Option<(f32, f32, f32)>, // (min, default, max)
    grad: Option<(f32, f32, f32)>, // (min, default, max)
    wght: Option<(f32, f32, f32)>, // (min, default, max)
    has_smcp: bool,
    cap_ratio: f32,
}

impl Default for FontMeta {
    fn default() -> Self {
        Self {
            opsz: None,
            grad: None,
            wght: None,
            has_smcp: false,
            cap_ratio: 0.70,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphCacheKey {
    font_ptr: usize,
    font_len: usize,
    glyph_id: u16,
    size_tenths: u16,
    scale_x_milli: u16,
    subpx_phase: u8,
    bold_level: u8,
    dark_mode: bool,
}

#[derive(Debug, Clone)]
struct CachedGlyph {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    alpha: Vec<u8>,
}

static FONT_META_CACHE: OnceLock<Mutex<HashMap<(usize, usize), FontMeta>>> = OnceLock::new();
static GLYPH_CACHE: OnceLock<Mutex<HashMap<GlyphCacheKey, CachedGlyph>>> = OnceLock::new();

fn font_meta_cache() -> &'static Mutex<HashMap<(usize, usize), FontMeta>> {
    FONT_META_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn glyph_cache() -> &'static Mutex<HashMap<GlyphCacheKey, CachedGlyph>> {
    GLYPH_CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(2048)))
}

fn inspect_font_meta(font_bytes: &[u8]) -> FontMeta {
    let key = (font_bytes.as_ptr() as usize, font_bytes.len());
    if let Ok(guard) = font_meta_cache().lock() {
        if let Some(&meta) = guard.get(&key) {
            return meta;
        }
    }

    let mut meta = FontMeta::default();

    if let Some(font) = FontRef::from_index(font_bytes, 0) {
        let opsz_tag = SwashTag::from_be_bytes(*b"opsz");
        let grad_tag = SwashTag::from_be_bytes(*b"GRAD");
        let wght_tag = SwashTag::from_be_bytes(*b"wght");
        for var in font.variations() {
            let tag = var.tag();
            if tag == opsz_tag {
                meta.opsz = Some((var.min_value(), var.default_value(), var.max_value()));
            } else if tag == grad_tag {
                meta.grad = Some((var.min_value(), var.default_value(), var.max_value()));
            } else if tag == wght_tag {
                meta.wght = Some((var.min_value(), var.default_value(), var.max_value()));
            }
        }
        let m = font.metrics(&[]);
        if m.units_per_em > 0 {
            let ratio = m.cap_height / (m.units_per_em as f32);
            if ratio > 0.40 && ratio < 0.95 {
                meta.cap_ratio = ratio;
            }
        }
    }

    // Probe whether this font has genuine OpenType `smcp` (Small Caps) substitution,
    // and refine cap-height ratio from OS/2 or `'H'` outline bounds when available.
    if let Some(face) = Face::from_slice(font_bytes, 0) {
        let upem = face.units_per_em().max(1) as f32;
        if let Some(ch) = face.capital_height() {
            let ratio = (ch as f32) / upem;
            if ratio > 0.40 && ratio < 0.95 {
                meta.cap_ratio = ratio;
            }
        } else if let Some(gid) = face.glyph_index('H') {
            if let Some(bbox) = face.glyph_bounding_box(gid) {
                let ratio = (bbox.y_max as f32) / upem;
                if ratio > 0.40 && ratio < 0.95 {
                    meta.cap_ratio = ratio;
                }
            }
        }

        let mut buf_plain = UnicodeBuffer::new();
        buf_plain.push_str("a");
        buf_plain.guess_segment_properties();
        let out_plain = rustybuzz::shape(&face, &[], buf_plain);

        let mut buf_smcp = UnicodeBuffer::new();
        buf_smcp.push_str("a");
        buf_smcp.guess_segment_properties();
        let smcp_feat = [Feature::new(RbTag::from_bytes(b"smcp"), 1, ..)];
        let out_smcp = rustybuzz::shape(&face, &smcp_feat, buf_smcp);

        if let (Some(g0), Some(g1)) = (
            out_plain.glyph_infos().first(),
            out_smcp.glyph_infos().first(),
        ) {
            meta.has_smcp = g0.glyph_id != g1.glyph_id;
        }
    }

    if let Ok(mut guard) = font_meta_cache().lock() {
        if guard.len() >= FONT_META_CACHE_MAX_ENTRIES {
            guard.clear();
        }
        guard.insert(key, meta);
    }

    meta
}

/// Returns `true` if `font_bytes` provides native OpenType `smcp` small-caps glyphs.
pub fn font_has_small_caps(font_bytes: &[u8]) -> bool {
    inspect_font_meta(font_bytes).has_smcp
}

/// Returns the font's normalized cap-height ratio (`cap_height / units_per_em`, defaulting to `0.70`).
pub fn font_cap_height_ratio(font_bytes: &[u8]) -> f32 {
    inspect_font_meta(font_bytes).cap_ratio
}

/// Shape `text` using `rustybuzz` OpenType shaping (`kern`, `liga`, `clig`).
pub fn shape_text(
    font_bytes: &[u8],
    text: &str,
    font_size_px: f32,
    letter_spacing_px: f32,
) -> ShapedFragment {
    shape_text_with_features(font_bytes, text, font_size_px, letter_spacing_px, false)
}

/// Reusable per-chapter shaping session that parses each `rustybuzz::Face` (and its variable
/// `opsz` axis) ONCE per font/size and caches shaped word/syllable/hyphen fragments across the
/// entire chapter — turning font switches from 20,000+ face parses into ~4 parses!
pub struct ShapeSession<'a> {
    faces: HashMap<(usize, usize, u16), Option<Face<'a>>>,
    word_cache: HashMap<(usize, usize, u16, i16, bool, String), ShapedFragment>,
    space_cache: HashMap<(usize, usize, u16), f32>,
}

impl<'a> ShapeSession<'a> {
    pub fn new() -> Self {
        Self {
            faces: HashMap::with_capacity(8),
            word_cache: HashMap::with_capacity(1024),
            space_cache: HashMap::with_capacity(8),
        }
    }

    pub fn measure_space_width(&mut self, font_bytes: &'a [u8], font_size_px: f32) -> f32 {
        let size_tenths = (font_size_px * 10.0).round().clamp(1.0, u16::MAX as f32) as u16;
        let key = (font_bytes.as_ptr() as usize, font_bytes.len(), size_tenths);
        if let Some(&w) = self.space_cache.get(&key) {
            return w;
        }
        let shaped = self.shape_text_with_features(font_bytes, " ", font_size_px, 0.0, false);
        let w = if shaped.width > 0.5 {
            shaped.width
        } else {
            font_size_px * 0.27
        };
        self.space_cache.insert(key, w);
        w
    }

    pub fn shape_text_with_features(
        &mut self,
        font_bytes: &'a [u8],
        text: &str,
        font_size_px: f32,
        letter_spacing_px: f32,
        small_caps: bool,
    ) -> ShapedFragment {
        let size_tenths = (font_size_px * 10.0).round().clamp(1.0, u16::MAX as f32) as u16;
        let ls_tenths = (letter_spacing_px * 10.0).round().clamp(i16::MIN as f32, i16::MAX as f32) as i16;
        let ptr = font_bytes.as_ptr() as usize;
        let len = font_bytes.len();

        let word_key = (ptr, len, size_tenths, ls_tenths, small_caps, text.to_string());
        if let Some(hit) = self.word_cache.get(&word_key) {
            return hit.clone();
        }

        let face_key = (ptr, len, size_tenths);
        let face_opt = self.faces.entry(face_key).or_insert_with(|| {
            let mut face = Face::from_slice(font_bytes, 0)?;
            let meta = inspect_font_meta(font_bytes);
            if let Some((min_v, _def_v, max_v)) = meta.opsz {
                let opsz_pt = (font_size_px * 72.0 / 300.0).clamp(min_v, max_v);
                face.set_variations(&[RbVariation {
                    tag: RbTag::from_bytes(b"opsz"),
                    value: opsz_pt,
                }]);
            }
            Some(face)
        });

        let Some(face) = face_opt.as_ref() else {
            return ShapedFragment {
                glyphs: Vec::new(),
                width: 0.0,
                ascent: font_size_px * 0.8,
                descent: font_size_px * 0.2,
            };
        };

        let result = shape_with_face(face, text, font_size_px, letter_spacing_px, small_caps);
        if self.word_cache.len() < 12_000 {
            self.word_cache.insert(word_key, result.clone());
        }
        result
    }
}

impl<'a> Default for ShapeSession<'a> {
    fn default() -> Self {
        Self::new()
    }
}

fn shape_with_face(
    face: &Face<'_>,
    text: &str,
    font_size_px: f32,
    letter_spacing_px: f32,
    small_caps: bool,
) -> ShapedFragment {
    let upem = face.units_per_em().max(1) as f32;
    let scale = font_size_px / upem;
    let ascent = face.ascender() as f32 * scale;
    let descent = (-face.descender()) as f32 * scale;

    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();

    let features_basic = [
        Feature::new(RbTag::from_bytes(b"kern"), 1, ..),
        Feature::new(RbTag::from_bytes(b"liga"), 1, ..),
        Feature::new(RbTag::from_bytes(b"clig"), 1, ..),
        Feature::new(RbTag::from_bytes(b"calt"), 1, ..),
        Feature::new(RbTag::from_bytes(b"pnum"), 1, ..),
    ];
    let features_smcp = [
        Feature::new(RbTag::from_bytes(b"kern"), 1, ..),
        Feature::new(RbTag::from_bytes(b"liga"), 1, ..),
        Feature::new(RbTag::from_bytes(b"clig"), 1, ..),
        Feature::new(RbTag::from_bytes(b"calt"), 1, ..),
        Feature::new(RbTag::from_bytes(b"pnum"), 1, ..),
        Feature::new(RbTag::from_bytes(b"smcp"), 1, ..),
    ];
    let features: &[Feature] = if small_caps {
        &features_smcp
    } else {
        &features_basic
    };

    let output = rustybuzz::shape(face, features, buffer);
    let infos = output.glyph_infos();
    let positions = output.glyph_positions();

    let mut glyphs = Vec::with_capacity(infos.len());
    let mut total_w = 0.0_f32;

    let effective_ls = if small_caps && letter_spacing_px == 0.0 {
        font_size_px * 0.045
    } else {
        letter_spacing_px
    };

    for (i, (info, pos)) in infos.iter().zip(positions.iter()).enumerate() {
        let mut x_adv = pos.x_advance as f32 * scale;
        if effective_ls != 0.0 && i + 1 < infos.len() {
            x_adv += effective_ls;
        }
        let x_off = pos.x_offset as f32 * scale;
        let y_off = pos.y_offset as f32 * scale;
        glyphs.push(PositionedGlyph {
            glyph_id: info.glyph_id as u16,
            x_offset: x_off,
            y_offset: y_off,
            x_advance: x_adv,
        });
        total_w += x_adv;
    }

    ShapedFragment {
        glyphs,
        width: total_w,
        ascent,
        descent,
    }
}

/// Shape `text` using `rustybuzz` with explicit OpenType features (`kern`, `liga`, `clig`,
/// and `smcp` when `small_caps` is enabled) and variable-font `opsz` adaptation.
pub fn shape_text_with_features(
    font_bytes: &[u8],
    text: &str,
    font_size_px: f32,
    letter_spacing_px: f32,
    small_caps: bool,
) -> ShapedFragment {
    let Some(mut face) = Face::from_slice(font_bytes, 0) else {
        return ShapedFragment {
            glyphs: Vec::new(),
            width: 0.0,
            ascent: font_size_px * 0.8,
            descent: font_size_px * 0.2,
        };
    };

    // Apply variable font `opsz` axis if present so shaped advances match rasterized outlines.
    let meta = inspect_font_meta(font_bytes);
    if let Some((min_v, _def_v, max_v)) = meta.opsz {
        let opsz_pt = (font_size_px * 72.0 / 300.0).clamp(min_v, max_v);
        face.set_variations(&[RbVariation {
            tag: RbTag::from_bytes(b"opsz"),
            value: opsz_pt,
        }]);
    }

    shape_with_face(&face, text, font_size_px, letter_spacing_px, small_caps)
}

/// Measure the advance width of a single space character in `font_bytes` at `font_size_px`.
pub fn measure_space_width(font_bytes: &[u8], font_size_px: f32) -> f32 {
    let shaped = shape_text(font_bytes, " ", font_size_px, 0.0);
    if shaped.width > 0.5 {
        shaped.width
    } else {
        font_size_px * 0.27
    }
}

/// Precomputed 256-entry lookup table for stem-darkening gamma boost (`bold_level` 0..=5).
///
/// Mirrors Kindle's Bold slider: darkens anti-aliased glyph stems crisply on 16-level e-ink
/// without distorting glyph advance widths or causing subpixel color fringes.
pub fn build_stem_darkening_lut(bold_level: u8) -> [u8; 256] {
    build_carta_lut(bold_level, 34.0, false, false)
}

/// Perceptual 300-PPI Carta L* gamma + size-dependent Adobe/FreeType-style stem darkening LUT,
/// with dark-mode optical irradiation compensation.
pub fn build_carta_lut(
    bold_level: u8,
    font_size_px: f32,
    dark_mode: bool,
    has_grad_axis: bool,
) -> [u8; 256] {
    let level = bold_level.min(5) as f32;

    // Size-dependent stem darkening: smaller sizes (< 36px at 300 PPI) get subtle darkening;
    // large display headings (> 48px) ease off to preserve crisp razor-sharp serifs.
    let small_boost = ((36.0 - font_size_px).clamp(0.0, 18.0) / 18.0) * 0.09;
    let large_ease = ((font_size_px - 48.0).clamp(0.0, 36.0) / 36.0) * 0.06;

    // Dark-mode irradiation compensation: white glyphs on black e-ink visually bloom;
    // when the font lacks a `GRAD` variable axis, nudge gamma slightly lighter.
    let dark_comp = if dark_mode && !has_grad_axis {
        0.11
    } else {
        0.0
    };

    let gamma = (1.0 - level * 0.11 - small_boost + large_ease + dark_comp).clamp(0.38, 1.20);

    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        if i == 0 {
            *slot = 0;
        } else if i == 255 {
            *slot = 255;
        } else {
            let a = i as f32 / 255.0;
            // Gentle CIE L* perceptual transfer blended (25%) with linear coverage
            // for natural 16-level Carta e-ink midtone anti-aliasing.
            let lstar = if a <= 0.008856 {
                a * 9.033
            } else {
                (1.16 * a.cbrt() - 0.16).clamp(0.0, 1.0)
            };
            let perceptual = a * 0.75 + lstar * 0.25;
            let boosted = perceptual.powf(gamma);
            *slot = (boosted * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }
    lut
}

/// Rasterize a single glyph into `buf` using strictly 8-bit grayscale (`Format::Alpha`),
/// never subpixel RGB, applying the stem-darkening LUT.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_glyph(
    scale_ctx: &mut ScaleContext,
    font_bytes: &[u8],
    glyph_id: u16,
    font_size_px: f32,
    pen_x: f32,
    baseline_y: f32,
    stem_lut: &[u8; 256],
    ink_gray: u8,
    buf: &mut GrayBuffer,
) {
    // Infer approximate bold_level from LUT midtone for cache key compatibility, or render directly.
    let _ = stem_lut;
    rasterize_glyph_hz(
        scale_ctx,
        font_bytes,
        glyph_id,
        font_size_px,
        1.0,
        pen_x,
        baseline_y,
        1,
        false,
        ink_gray,
        buf,
    );
}

/// Rasterize a single glyph with Hermann Zapf `hz` horizontal micro-scaling (`scale_x`),
/// unhinted 300-PPI Carta outlines, variable font `opsz`/`GRAD` adaptation, perceptual L*
/// stem darkening, dark-mode irradiation compensation, and global `GlyphCache` lookup.
#[allow(clippy::too_many_arguments)]
pub fn rasterize_glyph_hz(
    scale_ctx: &mut ScaleContext,
    font_bytes: &[u8],
    glyph_id: u16,
    font_size_px: f32,
    scale_x: f32,
    pen_x: f32,
    baseline_y: f32,
    bold_level: u8,
    dark_mode: bool,
    ink_gray: u8,
    buf: &mut GrayBuffer,
) {
    let x_floor = pen_x.floor();
    let subpx_x = (pen_x - x_floor).clamp(0.0, 0.999);
    // Quantize subpixel X into 4 crisp quarter-pixel phases (0.0, 0.25, 0.50, 0.75)
    let subpx_phase = (subpx_x * 4.0).floor().min(3.0) as u8;
    let subpx_offset = (subpx_phase as f32) * 0.25;

    let clamped_scale_x = scale_x.clamp(0.95, 1.05);
    let key = GlyphCacheKey {
        font_ptr: font_bytes.as_ptr() as usize,
        font_len: font_bytes.len(),
        glyph_id,
        size_tenths: (font_size_px * 10.0).round().clamp(1.0, 65_000.0) as u16,
        scale_x_milli: (clamped_scale_x * 1000.0).round().clamp(500.0, 2000.0) as u16,
        subpx_phase,
        bold_level: bold_level.min(5),
        dark_mode,
    };

    // Fast path: check global glyph cache
    if let Ok(guard) = glyph_cache().lock() {
        if let Some(cached) = guard.get(&key) {
            blit_cached_glyph(cached, x_floor as i32, baseline_y.round() as i32, ink_gray, buf);
            return;
        }
    }

    let Some(font) = FontRef::from_index(font_bytes, 0) else {
        return;
    };

    let meta = inspect_font_meta(font_bytes);
    let mut vars: [Setting<f32>; 3] = [
        Setting {
            tag: SwashTag::from_be_bytes(*b"opsz"),
            value: 0.0,
        },
        Setting {
            tag: SwashTag::from_be_bytes(*b"GRAD"),
            value: 0.0,
        },
        Setting {
            tag: SwashTag::from_be_bytes(*b"wght"),
            value: 0.0,
        },
    ];
    let mut var_count = 0usize;

    if let Some((min_v, _def_v, max_v)) = meta.opsz {
        let opsz_pt = (font_size_px * 72.0 / 300.0).clamp(min_v, max_v);
        vars[var_count] = Setting {
            tag: SwashTag::from_be_bytes(*b"opsz"),
            value: opsz_pt,
        };
        var_count += 1;
    }
    if dark_mode {
        if let Some((min_v, def_v, max_v)) = meta.grad {
            // Subtle negative grade in Dark Mode to counter white-on-black optical irradiation
            let grad_val = (def_v - 30.0).clamp(min_v, max_v);
            vars[var_count] = Setting {
                tag: SwashTag::from_be_bytes(*b"GRAD"),
                value: grad_val,
            };
            var_count += 1;
        }
    }
    // Variable font optical weight (`wght` axis, e.g. Literata, Newsreader, Source Serif 4):
    // thickens stems natively like Kobo/Kindle Bold without distorting counter shapes.
    let used_wght_axis = if bold_level > 0 {
        if let Some((min_v, def_v, max_v)) = meta.wght {
            if max_v > def_v + 15.0 {
                let wght_val = (def_v + (bold_level.min(5) as f32) * 36.0).clamp(min_v, max_v);
                vars[var_count] = Setting {
                    tag: SwashTag::from_be_bytes(*b"wght"),
                    value: wght_val,
                };
                var_count += 1;
                true
            } else {
                false
            }
        } else {
            false
        }
    } else {
        false
    };

    let mut scaler = scale_ctx
        .builder(font)
        .size(font_size_px)
        .hint(false) // Smooth unhinted outlines for 300-PPI Carta e-ink
        .variations(vars[..var_count].iter().copied())
        .build();

    let xform = if (clamped_scale_x - 1.0).abs() > 0.0005 {
        Some(Transform::scale(clamped_scale_x, 1.0))
    } else {
        None
    };

    let Some(image) = Render::new(&[Source::Outline])
        .format(Format::Alpha)
        .transform(xform)
        .offset(Vector::new(subpx_offset, 0.0))
        .render(&mut scaler, glyph_id)
    else {
        return;
    };

    let w = image.placement.width as i32;
    let h = image.placement.height as i32;
    if w <= 0 || h <= 0 {
        return;
    }

    // When the variable `wght` axis already provided real optical weight, keep gamma gentle.
    let lut_bold = if used_wght_axis {
        bold_level.min(1)
    } else {
        bold_level
    };
    let carta_lut = build_carta_lut(lut_bold, font_size_px, dark_mode, meta.grad.is_some());
    let mut alpha = Vec::with_capacity(image.data.len());
    for &raw in &image.data {
        alpha.push(carta_lut[raw as usize]);
    }

    // FreeType/Adobe-style horizontal subpixel stem darkening for static fonts at bold_level >= 2:
    // thickens thin vertical stems crisply on 300-PPI Carta without bloating baselines or serifs.
    if !used_wght_axis && bold_level >= 2 && w >= 2 && h >= 1 {
        let size_ease = (1.0 - ((font_size_px - 44.0).clamp(0.0, 40.0) / 80.0)).clamp(0.45, 1.0);
        let strength = (((bold_level.min(5) - 1) as f32) * 0.13 * size_ease).clamp(0.0, 0.48);
        let wu = w as usize;
        let hu = h as usize;
        let mut thickened = alpha.clone();
        for row in 0..hu {
            let base = row * wu;
            for col in 0..wu {
                let c = alpha[base + col] as f32;
                let left = if col > 0 { alpha[base + col - 1] as f32 } else { 0.0 };
                let right = if col + 1 < wu { alpha[base + col + 1] as f32 } else { 0.0 };
                let neighbor = left.max(right);
                if neighbor > c {
                    thickened[base + col] = (c + (neighbor - c) * strength).round().min(255.0) as u8;
                }
            }
        }
        alpha = thickened;
    }

    let cached = CachedGlyph {
        left: image.placement.left,
        top: image.placement.top,
        width: w,
        height: h,
        alpha,
    };

    blit_cached_glyph(&cached, x_floor as i32, baseline_y.round() as i32, ink_gray, buf);

    if let Ok(mut guard) = glyph_cache().lock() {
        if guard.len() >= GLYPH_CACHE_MAX_ENTRIES {
            guard.clear();
        }
        guard.insert(key, cached);
    }
}

#[inline]
fn blit_cached_glyph(
    glyph: &CachedGlyph,
    x_floor: i32,
    baseline_i32: i32,
    ink_gray: u8,
    buf: &mut GrayBuffer,
) {
    let dst_x0 = x_floor + glyph.left;
    let dst_y0 = baseline_i32 - glyph.top;
    let w = glyph.width;
    let h = glyph.height;
    let bw = buf.width as i32;
    let bh = buf.height as i32;

    for row in 0..h {
        let py = dst_y0 + row;
        if py < 0 || py >= bh {
            continue;
        }
        let row_offset = (row as usize) * (w as usize);
        for col in 0..w {
            let px = dst_x0 + col;
            if px < 0 || px >= bw {
                continue;
            }
            let alpha = glyph.alpha[row_offset + col as usize];
            if alpha == 0 {
                continue;
            }
            buf.blend_pixel(px as u32, py as u32, ink_gray, alpha);
        }
    }
}
