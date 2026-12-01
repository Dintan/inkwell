//! OpenType shaping (`rustybuzz`) and 8-bit grayscale glyph rasterization (`swash`)
//! with e-ink stem-darkening gamma boost.

use inkwell_core::GrayBuffer;
use rustybuzz::{Face, UnicodeBuffer};
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::{Format, Vector};
use swash::FontRef;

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

/// Shape `text` using `rustybuzz` OpenType shaping (kerning, ligatures, mark positioning).
pub fn shape_text(
    font_bytes: &[u8],
    text: &str,
    font_size_px: f32,
    letter_spacing_px: f32,
) -> ShapedFragment {
    let Some(face) = Face::from_slice(font_bytes, 0) else {
        return ShapedFragment {
            glyphs: Vec::new(),
            width: 0.0,
            ascent: font_size_px * 0.8,
            descent: font_size_px * 0.2,
        };
    };

    let upem = face.units_per_em().max(1) as f32;
    let scale = font_size_px / upem;
    let ascent = face.ascender() as f32 * scale;
    let descent = (-face.descender()) as f32 * scale;

    let mut buffer = UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();

    let output = rustybuzz::shape(&face, &[], buffer);
    let infos = output.glyph_infos();
    let positions = output.glyph_positions();

    let mut glyphs = Vec::with_capacity(infos.len());
    let mut total_w = 0.0_f32;

    for (i, (info, pos)) in infos.iter().zip(positions.iter()).enumerate() {
        let mut x_adv = pos.x_advance as f32 * scale;
        if letter_spacing_px != 0.0 && i + 1 < infos.len() {
            x_adv += letter_spacing_px;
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
    let level = bold_level.min(5) as f32;
    // level 0 -> gamma 1.00 (neutral), level 1 -> 0.89, ..., level 5 -> 0.45
    let gamma = (1.0 - level * 0.11).max(0.40);
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        if i == 0 {
            *slot = 0;
        } else if i == 255 {
            *slot = 255;
        } else {
            let norm = i as f32 / 255.0;
            let boosted = norm.powf(gamma);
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
    let Some(font) = FontRef::from_index(font_bytes, 0) else {
        return;
    };

    let mut scaler = scale_ctx
        .builder(font)
        .size(font_size_px)
        .hint(true)
        .build();

    let x_floor = pen_x.floor();
    let subpx_x = (pen_x - x_floor).clamp(0.0, 0.99);

    let Some(image) = Render::new(&[Source::Outline])
        .format(Format::Alpha)
        .offset(Vector::new(subpx_x, 0.0))
        .render(&mut scaler, glyph_id)
    else {
        return;
    };

    let dst_x0 = x_floor as i32 + image.placement.left;
    let dst_y0 = baseline_y.round() as i32 - image.placement.top;
    let w = image.placement.width as i32;
    let h = image.placement.height as i32;

    if w <= 0 || h <= 0 {
        return;
    }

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
            let raw_alpha = image.data[row_offset + col as usize];
            if raw_alpha == 0 {
                continue;
            }
            let darkened_alpha = stem_lut[raw_alpha as usize];
            buf.blend_pixel(px as u32, py as u32, ink_gray, darkened_alpha);
        }
    }
}
