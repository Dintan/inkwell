//! Minimalist 2D grayscale vector primitives, UI font rendering, and cover blitting.

use anyhow::{Context, Result};
use image::imageops::FilterType;
use inkwell_core::{GrayBuffer, Rect};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;
use swash::{FontRef, Tag};
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path as SkiaPath, PathBuilder, Pixmap, Stroke,
    Transform,
};

/// Fast FNV-1a 64-bit hash for cover & font cache keys.
#[inline]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x00000100000001b3);
    }
    h
}

/// Clamp a signed `(x, y, w, h)` tuple into a valid framebuffer `Rect`.
pub(crate) fn clamp_rect(rect: (i32, i32, i32, i32), max_w: u32, max_h: u32) -> Option<Rect> {
    let (x, y, w, h) = rect;
    if w <= 0 || h <= 0 {
        return None;
    }
    let x0 = x.max(0).min(max_w as i32) as u32;
    let y0 = y.max(0).min(max_h as i32) as u32;
    let x1 = (x + w).max(0).min(max_w as i32) as u32;
    let y1 = (y + h).max(0).min(max_h as i32) as u32;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    })
}

/// Loaded UI font (TTF/OTF bytes) used for crisp antialiased UI labels via `swash`,
/// optionally carrying a paired bold face for typographic hierarchy.
/// When absent, UI text automatically falls back to the built-in crisp bitmap font.
#[derive(Clone)]
pub struct UiFont {
    data: Vec<u8>,
    index: usize,
    font_id: u64,
    bold_bytes: Option<Vec<u8>>,
    bold_font_id: u64,
}

impl UiFont {
    pub fn from_bytes(data: Vec<u8>, index: usize) -> Result<Self> {
        FontRef::from_index(&data, index).context("Invalid font data for UiFont")?;
        let font_id = fnv1a_64(&data) ^ ((index as u64).wrapping_mul(0x9e3779b97f4a7c15));
        Ok(Self {
            data,
            index,
            font_id,
            bold_bytes: None,
            bold_font_id: 0,
        })
    }

    /// Construct a dual-weight `UiFont` from regular font bytes and optional bold font bytes.
    pub fn from_bytes_with_bold(regular: Vec<u8>, bold: Option<Vec<u8>>) -> Option<Self> {
        let mut base = Self::from_bytes(regular, 0).ok()?;
        if let Some(bold_data) = bold {
            if FontRef::from_index(&bold_data, 0).is_some() {
                base.bold_font_id = fnv1a_64(&bold_data) ^ 0xB01D_5A17_9E37_79B9;
                base.bold_bytes = Some(bold_data);
            }
        }
        Some(base)
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let data = std::fs::read(path)
            .with_context(|| format!("Failed to read UI font: {}", path.display()))?;
        let mut font = Self::from_bytes(data, 0)?;
        if let Some(bold_path) = find_paired_bold_file(path) {
            if let Ok(bold_data) = std::fs::read(&bold_path) {
                if FontRef::from_index(&bold_data, 0).is_some() {
                    font.bold_font_id = fnv1a_64(&bold_data) ^ 0xB01D_5A17_9E37_79B9;
                    font.bold_bytes = Some(bold_data);
                }
            }
        }
        Ok(font)
    }

    /// Returns `true` if a dedicated bold face is loaded.
    pub fn has_bold(&self) -> bool {
        self.bold_bytes.is_some()
    }

    /// Best-effort discovery of a clean sans-serif UI font from a user directory or OS fonts.
    pub fn discover(fonts_dir: Option<&Path>) -> Option<Self> {
        let preferred_names = [
            "SpaceGrotesk-Medium.ttf",
            "SpaceGrotesk-Regular.ttf",
            "IBMPlexSans-Medium.ttf",
            "IBMPlexSans-Regular.ttf",
            "IBM Plex Sans Regular.ttf",
            "Inter-Medium.ttf",
            "Inter-Regular.ttf",
            "AtkinsonHyperlegible-Regular.ttf",
            "DejaVuSans.ttf",
            "SegoeUI.ttf",
            "segoeui.ttf",
            "arial.ttf",
        ];

        if let Some(dir) = fonts_dir {
            if let Ok(entries) = std::fs::read_dir(dir) {
                let mut candidates = Vec::new();
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                            let ext_l = ext.to_ascii_lowercase();
                            if ext_l == "ttf" || ext_l == "otf" {
                                candidates.push(p);
                            }
                        }
                    }
                }
                // Prefer sans-serif regular fonts first
                for name in &preferred_names {
                    if let Some(found) = candidates.iter().find(|p| {
                        p.file_name()
                            .and_then(|n| n.to_str())
                            .map(|n| n.eq_ignore_ascii_case(name))
                            .unwrap_or(false)
                    }) {
                        if let Ok(font) = Self::from_file(found) {
                            return Some(font);
                        }
                    }
                }
                if let Some(found) = candidates.iter().find(|p| {
                    let s = p
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    s.contains("sans") && s.contains("regular")
                }) {
                    if let Ok(font) = Self::from_file(found) {
                        return Some(font);
                    }
                }
            }
        }

        // OS fallbacks
        let os_candidates = [
            r"C:\Windows\Fonts\segoeui.ttf",
            r"C:\Windows\Fonts\arial.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/java/lib/fonts/AmazonEmber_Rg.ttf",
            "/usr/java/lib/fonts/Futura-Medium.ttf",
        ];
        for path_str in &os_candidates {
            let p = Path::new(path_str);
            if p.exists() {
                if let Ok(font) = Self::from_file(p) {
                    return Some(font);
                }
            }
        }
        None
    }

    #[inline]
    fn as_ref(&self) -> Option<FontRef<'_>> {
        FontRef::from_index(&self.data, self.index)
    }

    #[inline]
    fn as_bold_ref(&self) -> Option<(u64, FontRef<'_>)> {
        let bytes = self.bold_bytes.as_deref()?;
        FontRef::from_index(bytes, 0).map(|f| (self.bold_font_id, f))
    }
}

/// Best-effort lookup of a sibling Bold font file next to `regular_path`.
fn find_paired_bold_file(regular_path: &Path) -> Option<std::path::PathBuf> {
    let dir = regular_path.parent()?;
    let stem = regular_path.file_stem()?.to_str()?;
    let ext = regular_path.extension()?.to_str()?;

    let mut candidates = Vec::new();
    for suffix in ["-Regular", "-Medium", " Regular", " Medium", "_Rg"] {
        if let Some(prefix) = stem.strip_suffix(suffix) {
            candidates.push(format!("{prefix}-Bold.{ext}"));
            candidates.push(format!("{prefix}-SemiBold.{ext}"));
            candidates.push(format!("{prefix} Bold.{ext}"));
            candidates.push(format!("{prefix}_Bd.{ext}"));
        }
    }
    if stem.eq_ignore_ascii_case("segoeui") {
        candidates.push(format!("segoeuib.{ext}"));
    } else if stem.eq_ignore_ascii_case("arial") {
        candidates.push(format!("arialbd.{ext}"));
    }
    candidates.push(format!("{stem}-Bold.{ext}"));
    candidates.push(format!("{stem}Bold.{ext}"));

    for name in candidates {
        let p = dir.join(&name);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Fill an axis-aligned rectangle with a solid grayscale level (0 = black, 255 = white).
pub fn fill_rect(buf: &mut GrayBuffer, x: i32, y: i32, w: i32, h: i32, gray: u8) {
    if w <= 0 || h <= 0 {
        return;
    }
    let x0 = x.max(0).min(buf.width as i32) as u32;
    let y0 = y.max(0).min(buf.height as i32) as u32;
    let x1 = (x + w).max(0).min(buf.width as i32) as u32;
    let y1 = (y + h).max(0).min(buf.height as i32) as u32;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let bw = buf.width as usize;
    for py in y0..y1 {
        let row = (py as usize) * bw;
        buf.pixels[row + (x0 as usize)..row + (x1 as usize)].fill(gray);
    }
}

/// Stroke an axis-aligned rectangle with `thickness` pixels.
pub fn stroke_rect(
    buf: &mut GrayBuffer,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    thickness: i32,
    gray: u8,
) {
    if w <= 0 || h <= 0 || thickness <= 0 {
        return;
    }
    fill_rect(buf, x, y, w, thickness, gray);
    fill_rect(buf, x, y + h - thickness, w, thickness, gray);
    fill_rect(buf, x, y, thickness, h, gray);
    fill_rect(buf, x + w - thickness, y, thickness, h, gray);
}

/// Draw a horizontal divider line.
pub fn draw_hline(buf: &mut GrayBuffer, x: i32, y: i32, w: i32, thickness: i32, gray: u8) {
    fill_rect(buf, x, y, w, thickness.max(1), gray);
}

/// Draw a vertical divider line.
pub fn draw_vline(buf: &mut GrayBuffer, x: i32, y: i32, h: i32, thickness: i32, gray: u8) {
    fill_rect(buf, x, y, thickness.max(1), h, gray);
}

/// Draw an antialiased straight line segment with square/butt caps via `tiny-skia`.
pub fn draw_line(
    buf: &mut GrayBuffer,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    stroke_width: f32,
    gray: u8,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(x0, y0);
    pb.line_to(x1, y1);
    let Some(path) = pb.finish() else {
        return;
    };
    let bounds = path.bounds();
    let pad = stroke_width.ceil() + 2.0;
    let ox = (bounds.left() - pad).floor() as i32;
    let oy = (bounds.top() - pad).floor() as i32;
    let rw = ((bounds.right() + pad).ceil() as i32 - ox).max(1);
    let rh = ((bounds.bottom() + pad).ceil() as i32 - oy).max(1);

    let Some(mut pixmap) = Pixmap::new(rw as u32, rh as u32) else {
        return;
    };

    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(gray, gray, gray, 255));
    paint.anti_alias = true;

    let stroke = Stroke {
        width: stroke_width,
        line_cap: LineCap::Square,
        line_join: LineJoin::Miter,
        ..Stroke::default()
    };
    let transform = Transform::from_translate(-(ox as f32), -(oy as f32));
    pixmap.stroke_path(&path, &paint, &stroke, transform, None);

    let data = pixmap.data();
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    for ly in 0..ph {
        let gy = oy + ly;
        if gy < 0 || gy >= buf.height as i32 {
            continue;
        }
        let row_off = (ly as usize) * (pw as usize) * 4;
        for lx in 0..pw {
            let gx = ox + lx;
            if gx < 0 || gx >= buf.width as i32 {
                continue;
            }
            let alpha = data[row_off + (lx as usize) * 4 + 3];
            if alpha > 0 {
                buf.blend_pixel(gx as u32, gy as u32, gray, alpha);
            }
        }
    }
}

/// Draw a crisp Bauhaus vector `×` icon centered at `(cx, cy)` using two diagonal strokes.
pub fn draw_bauhaus_close_icon(
    buf: &mut GrayBuffer,
    cx: f32,
    cy: f32,
    half_size: f32,
    stroke_width: f32,
    gray: u8,
) {
    draw_line(
        buf,
        cx - half_size,
        cy - half_size,
        cx + half_size,
        cy + half_size,
        stroke_width,
        gray,
    );
    draw_line(
        buf,
        cx + half_size,
        cy - half_size,
        cx - half_size,
        cy + half_size,
        stroke_width,
        gray,
    );
}

/// Draw a modern minimalist vector magnifying-glass search icon centered near `(cx, cy)`.
pub fn draw_search_icon(buf: &mut GrayBuffer, cx: f32, cy: f32, radius: f32, gray: u8) {
    let r = radius.max(5.0);
    let ocx = cx - r * 0.22;
    let ocy = cy - r * 0.22;
    stroke_circle(buf, ocx, ocy, r, 2.6, gray);
    let diag = r * 0.72;
    draw_line(
        buf,
        ocx + diag,
        ocy + diag,
        ocx + diag + r * 0.72,
        ocy + diag + r * 0.72,
        3.0,
        gray,
    );
}

/// Draw a modern circular refresh icon (`↻`) centered at `(cx, cy)`.
pub fn draw_refresh_icon(buf: &mut GrayBuffer, cx: f32, cy: f32, radius: f32, gray: u8) {
    let r = radius.max(6.0);
    // Draw ~300-degree arc via short polyline segments
    let mut pb = PathBuilder::new();
    let steps = 28;
    let start_deg = -40.0_f32;
    let sweep_deg = 295.0_f32;
    for i in 0..=steps {
        let ang = (start_deg + sweep_deg * (i as f32 / steps as f32)).to_radians();
        let px = cx + r * ang.cos();
        let py = cy + r * ang.sin();
        if i == 0 {
            pb.move_to(px, py);
        } else {
            pb.line_to(px, py);
        }
    }
    if let Some(path) = pb.finish() {
        composite_path(buf, &path, gray, Some(2.6));
    }
    // Small arrowhead at start_deg (-40 deg)
    let end_ang = start_deg.to_radians();
    let ax = cx + r * end_ang.cos();
    let ay = cy + r * end_ang.sin();
    draw_line(buf, ax, ay, ax - 7.5, ay - 2.0, 2.6, gray);
    draw_line(buf, ax, ay, ax - 1.5, ay - 7.5, 2.6, gray);
}

/// Draw a clean vector chevron (`<` or `>`) centered at `(cx, cy)`.
pub fn draw_chevron_icon(
    buf: &mut GrayBuffer,
    cx: f32,
    cy: f32,
    half_h: f32,
    pointing_right: bool,
    gray: u8,
) {
    let dx = if pointing_right { half_h * 0.6 } else { -half_h * 0.6 };
    draw_line(buf, cx - dx * 0.5, cy - half_h, cx + dx * 0.5, cy, 2.8, gray);
    draw_line(buf, cx + dx * 0.5, cy, cx - dx * 0.5, cy + half_h, 2.8, gray);
}

/// Draw a clean 3-line Table of Contents list icon centered at `(cx, cy)`.
pub fn draw_toc_icon(buf: &mut GrayBuffer, cx: f32, cy: f32, half_w: f32, gray: u8) {
    let gap = 8.0_f32;
    for row in [-1.0_f32, 0.0, 1.0] {
        let y = cy + row * gap;
        draw_line(buf, cx - half_w, y, cx + half_w, y, 2.6, gray);
    }
}

/// Draw 3 crisp ascending vertical bar-chart pillars centered at `(cx, cy)` for Reading Statistics.
pub fn draw_stats_icon(buf: &mut GrayBuffer, cx: f32, cy: f32, r: f32, gray: u8) {
    let r = r.max(6.0);
    let full_h = r * 1.5;
    let bar_w = (r * 0.36).clamp(3.5, 8.0);
    let gap = (r * 0.24).clamp(2.5, 6.0);
    let total_w = bar_w * 3.0 + gap * 2.0;
    let x0 = cx - total_w * 0.5;
    let y_bot = cy + full_h * 0.5;
    let radius = (bar_w * 0.28).clamp(1.0, 2.5);
    let heights = [full_h * 0.45, full_h * 0.75, full_h];
    for (i, &bh) in heights.iter().enumerate() {
        let bx = x0 + (i as f32) * (bar_w + gap);
        let by = y_bot - bh;
        fill_rounded_rect(buf, bx, by, bar_w, bh, radius, gray);
    }
}

/// Draw a clean crescent moon icon centered at `(cx, cy)` for Dark Mode toggle.
pub fn draw_moon_icon(buf: &mut GrayBuffer, cx: f32, cy: f32, radius: f32, bg_gray: u8, fg_gray: u8) {
    fill_circle(buf, cx, cy, radius, fg_gray);
    fill_circle(buf, cx + radius * 0.42, cy - radius * 0.28, radius * 0.86, bg_gray);
}

/// Draw a minimalist bookmark ribbon icon centered at `(cx, cy)` (filled when active, stroked when inactive).
pub fn draw_bookmark_icon(
    buf: &mut GrayBuffer,
    cx: f32,
    cy: f32,
    half_w: f32,
    half_h: f32,
    filled: bool,
    gray: u8,
) {
    let mut pb = PathBuilder::new();
    let x0 = cx - half_w;
    let x1 = cx + half_w;
    let y0 = cy - half_h;
    let y1 = cy + half_h;
    let notch_y = y1 - half_h * 0.55;
    pb.move_to(x0, y0);
    pb.line_to(x1, y0);
    pb.line_to(x1, y1);
    pb.line_to(cx, notch_y);
    pb.line_to(x0, y1);
    pb.close();
    if let Some(path) = pb.finish() {
        composite_path(buf, &path, gray, if filled { None } else { Some(2.4) });
    }
}

/// Draw a crisp 5-pointed monochrome vector star centered at `(cx, cy)`
/// with outer radius `r` and inner radius `r * 0.42`.
pub fn draw_star_icon(buf: &mut GrayBuffer, cx: f32, cy: f32, r: f32, filled: bool, gray: u8) {
    if !r.is_finite() || r <= 0.5 || !cx.is_finite() || !cy.is_finite() {
        return;
    }
    let inner_r = r * 0.42;
    let mut verts = [(0.0_f32, 0.0_f32); 10];
    for (i, slot) in verts.iter_mut().enumerate() {
        let angle = -std::f32::consts::FRAC_PI_2 + (i as f32) * (std::f32::consts::PI / 5.0);
        let rad = if i % 2 == 0 { r } else { inner_r };
        *slot = (cx + rad * angle.cos(), cy + rad * angle.sin());
    }

    if filled {
        // Scanline polygon rasterization inside the 10 vertices with 1px edge anti-aliasing.
        let min_x = ((cx - r - 1.0).floor() as i32).max(0);
        let max_x = ((cx + r + 1.0).ceil() as i32).min(buf.width as i32 - 1);
        let min_y = ((cy - r - 1.0).floor() as i32).max(0);
        let max_y = ((cy + r + 1.0).ceil() as i32).min(buf.height as i32 - 1);
        if min_x > max_x || min_y > max_y {
            return;
        }
        const SUB_Y: usize = 8;
        let row_w = (max_x - min_x + 1) as usize;
        let mut cov = vec![0.0_f32; row_w];
        for py in min_y..=max_y {
            cov.fill(0.0);
            for s in 0..SUB_Y {
                let sy = (py as f32) + ((s as f32) + 0.5) / (SUB_Y as f32);
                let mut xs = [0.0_f32; 10];
                let mut count = 0usize;
                for i in 0..10 {
                    let (x0, y0) = verts[i];
                    let (x1, y1) = verts[(i + 1) % 10];
                    if (y0 <= sy && y1 > sy) || (y1 <= sy && y0 > sy) {
                        let t = (sy - y0) / (y1 - y0);
                        xs[count] = x0 + t * (x1 - x0);
                        count += 1;
                    }
                }
                for i in 1..count {
                    let key = xs[i];
                    let mut j = i;
                    while j > 0 && xs[j - 1] > key {
                        xs[j] = xs[j - 1];
                        j -= 1;
                    }
                    xs[j] = key;
                }
                let mut k = 0;
                while k + 1 < count {
                    let xa = xs[k];
                    let xb = xs[k + 1];
                    let ix0 = (xa.floor() as i32).max(min_x);
                    let ix1 = (xb.floor() as i32).min(max_x);
                    for px in ix0..=ix1 {
                        let left = xa.max(px as f32);
                        let right = xb.min((px + 1) as f32);
                        if right > left {
                            cov[(px - min_x) as usize] += right - left;
                        }
                    }
                    k += 2;
                }
            }
            for (dx, &c) in cov.iter().enumerate() {
                if c > 0.0 {
                    let alpha = ((c / (SUB_Y as f32)) * 255.0).round().clamp(0.0, 255.0) as u8;
                    if alpha > 0 {
                        buf.blend_pixel((min_x + dx as i32) as u32, py as u32, gray, alpha);
                    }
                }
            }
        }
    } else {
        let stroke_width = (r * 0.16).clamp(1.2, 2.4);
        let mut pb = PathBuilder::new();
        pb.move_to(verts[0].0, verts[0].1);
        for &(vx, vy) in &verts[1..] {
            pb.line_to(vx, vy);
        }
        pb.close();
        if let Some(path) = pb.finish() {
            composite_path(buf, &path, gray, Some(stroke_width));
        }
    }
}

/// Draw a sleek minimalist top-right dog-ear bookmark ribbon anchored at `(x, 0)` with V-notch.
pub fn draw_top_bookmark_ribbon(buf: &mut GrayBuffer, x: i32, w: i32, h: i32, gray: u8) {
    if w <= 0 || h <= 0 {
        return;
    }
    let fx0 = x as f32;
    let fx1 = (x + w) as f32;
    let fcx = (x as f32) + (w as f32) * 0.5;
    let fy1 = h as f32;
    let notch_y = (h as f32) * 0.72;
    let mut pb = PathBuilder::new();
    pb.move_to(fx0, 0.0);
    pb.line_to(fx1, 0.0);
    pb.line_to(fx1, fy1);
    pb.line_to(fcx, notch_y);
    pb.line_to(fx0, fy1);
    pb.close();
    if let Some(path) = pb.finish() {
        composite_path(buf, &path, gray, None);
    }
}

/// Draw a realistic folded paper dog-ear in the top-right corner of the page
/// (`x = page_w - size .. page_w`, `y = 0 .. size`).
pub fn draw_folded_dog_ear(buf: &mut GrayBuffer, page_w: i32, size: i32) {
    if size <= 4 || page_w <= 0 {
        return;
    }
    let x0 = (page_w - size) as f32;
    let x1 = page_w as f32;
    let y0 = 0.0_f32;
    let y1 = size as f32;

    // 1. Outer upper-right triangle filled with subtle recessed gray (underlying page peeking through)
    let mut pb_back = PathBuilder::new();
    pb_back.move_to(x0, y0);
    pb_back.line_to(x1, y0);
    pb_back.line_to(x1, y1);
    pb_back.close();
    if let Some(path) = pb_back.finish() {
        composite_path(buf, &path, 232, None);
    }

    // 2. Soft diagonal shadow triangle slightly below-left of the fold crease
    let mut pb_shadow = PathBuilder::new();
    pb_shadow.move_to(x0, y0);
    pb_shadow.line_to(x0 - 5.0, y1 + 5.0);
    pb_shadow.line_to(x1, y1);
    pb_shadow.close();
    if let Some(path) = pb_shadow.finish() {
        composite_path(buf, &path, 212, None);
    }

    // 3. Folded-over inner corner triangle filled with crisp paper white + delicate crease border
    let mut pb_flap = PathBuilder::new();
    pb_flap.move_to(x0, y0);
    pb_flap.line_to(x0, y1);
    pb_flap.line_to(x1, y1);
    pb_flap.close();
    if let Some(path) = pb_flap.finish() {
        composite_path(buf, &path, 255, None);
        composite_path(buf, &path, 132, Some(1.4));
    }
}

/// Draw a subtle vertical hardcover book-spine hinge along the left side of a cover.
pub fn draw_hardcover_spine_crease(buf: &mut GrayBuffer, x: i32, y: i32, w: i32, h: i32) {
    if w <= 12 || h <= 4 {
        return;
    }
    let cx = x + (w / 18).clamp(5, 11);
    let y0 = y.max(0).min(buf.height as i32) as u32;
    let y1 = (y + h).max(0).min(buf.height as i32) as u32;
    let bw = buf.width as i32;
    if y0 >= y1 {
        return;
    }
    for py in y0..y1 {
        if cx >= 0 && cx < bw {
            buf.blend_pixel(cx as u32, py, 20, 62);
        }
        if cx + 1 >= 0 && cx + 1 < bw {
            buf.blend_pixel((cx + 1) as u32, py, 20, 62);
        }
        if cx + 2 >= 0 && cx + 2 < bw {
            buf.blend_pixel((cx + 2) as u32, py, 255, 95);
        }
    }
}

/// Crisp vector battery icon (rounded body + right terminal nub + proportional fill + charging bolt).
pub fn draw_battery_icon(
    buf: &mut GrayBuffer,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    percent: u8,
    charging: bool,
    gray: u8,
) {
    if w < 14 || h < 8 {
        return;
    }
    let nub_w = 3;
    let body_w = (w - nub_w - 1).max(10);
    let r = (h as f32 * 0.22).clamp(2.0, 4.0);

    // Outer rounded battery body
    stroke_rounded_rect(buf, x as f32, y as f32, body_w as f32, h as f32, r, 1.6, gray);

    // Right terminal nub
    let nub_h = ((h as f32) * 0.46).round().max(4.0) as i32;
    let nub_y = y + (h - nub_h) / 2;
    fill_rounded_rect(
        buf,
        (x + body_w + 1) as f32,
        nub_y as f32,
        nub_w as f32,
        nub_h as f32,
        1.2,
        gray,
    );

    // Proportional inner charge bar
    let pad = 3;
    let inner_w = (body_w - 2 * pad).max(2);
    let inner_h = (h - 2 * pad).max(2);
    let pct = percent.min(100) as f32 / 100.0;
    let fill_w = ((inner_w as f32) * pct).round() as i32;
    if fill_w > 0 {
        let fill_gray = if percent <= 15 { 10 } else { gray };
        fill_rounded_rect(
            buf,
            (x + pad) as f32,
            (y + pad) as f32,
            fill_w.max(2) as f32,
            inner_h as f32,
            1.2,
            fill_gray,
        );
    }

    // Crisp charging bolt overlay when plugged in
    if charging {
        let cx = (x + body_w / 2) as f32;
        let cy = (y + h / 2) as f32;
        let bh = (h as f32) * 0.48;
        let bw = (body_w as f32) * 0.16;
        let mut pb = PathBuilder::new();
        pb.move_to(cx + bw * 0.4, cy - bh);
        pb.line_to(cx - bw * 1.1, cy + bh * 0.08);
        pb.line_to(cx + bw * 0.1, cy + bh * 0.08);
        pb.line_to(cx - bw * 0.4, cy + bh);
        pb.line_to(cx + bw * 1.1, cy - bh * 0.08);
        pb.line_to(cx - bw * 0.1, cy - bh * 0.08);
        pb.close();
        if let Some(path) = pb.finish() {
            // Subtle white halo behind bolt so it reads clearly over dark fill
            composite_path(buf, &path, 255, Some(2.6));
            composite_path(buf, &path, 16, None);
        }
    }
}

/// Draw a modern iOS/Daylight-style rounded pill toggle switch.
pub fn draw_modern_toggle(
    buf: &mut GrayBuffer,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    on: bool,
) {
    let r = (h as f32) * 0.5;
    if on {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 18);
        let knob_r = r - 6.0;
        fill_circle(buf, (x + w) as f32 - r, y as f32 + r, knob_r, 255);
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 224);
        let knob_r = r - 6.0;
        fill_circle(buf, x as f32 + r, y as f32 + r, knob_r, 255);
        stroke_circle(buf, x as f32 + r, y as f32 + r, knob_r, 1.5, 165);
    }
}

/// Build a rounded rectangle `tiny_skia::Path`.
fn build_rounded_rect_path(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r_tl: f32,
    r_tr: f32,
    r_br: f32,
    r_bl: f32,
) -> Option<SkiaPath> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let max_r = (w * 0.5).min(h * 0.5);
    let tl = r_tl.clamp(0.0, max_r);
    let tr = r_tr.clamp(0.0, max_r);
    let br = r_br.clamp(0.0, max_r);
    let bl = r_bl.clamp(0.0, max_r);
    let k = 0.552_284_8_f32; // cubic bezier circle approximation

    let mut pb = PathBuilder::new();
    pb.move_to(x + tl, y);
    pb.line_to(x + w - tr, y);
    if tr > 0.0 {
        pb.cubic_to(x + w - tr * (1.0 - k), y, x + w, y + tr * (1.0 - k), x + w, y + tr);
    }
    pb.line_to(x + w, y + h - br);
    if br > 0.0 {
        pb.cubic_to(
            x + w,
            y + h - br * (1.0 - k),
            x + w - br * (1.0 - k),
            y + h,
            x + w - br,
            y + h,
        );
    }
    pb.line_to(x + bl, y + h);
    if bl > 0.0 {
        pb.cubic_to(
            x + bl * (1.0 - k),
            y + h,
            x,
            y + h - bl * (1.0 - k),
            x,
            y + h - bl,
        );
    }
    pb.line_to(x, y + tl);
    if tl > 0.0 {
        pb.cubic_to(x, y + tl * (1.0 - k), x + tl * (1.0 - k), y, x + tl, y);
    }
    pb.close();
    pb.finish()
}

/// Rasterize a `tiny_skia::Path` into a tight local `Pixmap` and alpha-blend onto `GrayBuffer`.
fn composite_path(buf: &mut GrayBuffer, path: &SkiaPath, gray: u8, stroke_width: Option<f32>) {
    let bounds = path.bounds();
    let pad = stroke_width.unwrap_or(0.0).ceil() + 2.0;
    let ox = (bounds.left() - pad).floor() as i32;
    let oy = (bounds.top() - pad).floor() as i32;
    let rw = ((bounds.right() + pad).ceil() as i32 - ox).max(1);
    let rh = ((bounds.bottom() + pad).ceil() as i32 - oy).max(1);

    let Some(mut pixmap) = Pixmap::new(rw as u32, rh as u32) else {
        return;
    };

    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(gray, gray, gray, 255));
    paint.anti_alias = true;

    let transform = Transform::from_translate(-(ox as f32), -(oy as f32));
    if let Some(sw) = stroke_width {
        let stroke = Stroke {
            width: sw,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        pixmap.stroke_path(path, &paint, &stroke, transform, None);
    } else {
        pixmap.fill_path(path, &paint, FillRule::Winding, transform, None);
    }

    let data = pixmap.data();
    let pw = pixmap.width() as i32;
    let ph = pixmap.height() as i32;
    for ly in 0..ph {
        let gy = oy + ly;
        if gy < 0 || gy >= buf.height as i32 {
            continue;
        }
        let row_off = (ly as usize) * (pw as usize) * 4;
        for lx in 0..pw {
            let gx = ox + lx;
            if gx < 0 || gx >= buf.width as i32 {
                continue;
            }
            let alpha = data[row_off + (lx as usize) * 4 + 3];
            if alpha > 0 {
                buf.blend_pixel(gx as u32, gy as u32, gray, alpha);
            }
        }
    }
}

/// Fill a rounded rectangle with antialiased corners via `tiny-skia`.
pub fn fill_rounded_rect(
    buf: &mut GrayBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    gray: u8,
) {
    if let Some(path) = build_rounded_rect_path(x, y, w, h, radius, radius, radius, radius) {
        composite_path(buf, &path, gray, None);
    }
}

/// Fill a rectangle rounded only on its top two corners (ideal for bottom-sheet drawers).
pub fn fill_top_rounded_rect(
    buf: &mut GrayBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    gray: u8,
) {
    if let Some(path) = build_rounded_rect_path(x, y, w, h, radius, radius, 0.0, 0.0) {
        composite_path(buf, &path, gray, None);
    }
}

/// Stroke a rounded rectangle with antialiased corners via `tiny-skia`.
pub fn stroke_rounded_rect(
    buf: &mut GrayBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke_width: f32,
    gray: u8,
) {
    if let Some(path) = build_rounded_rect_path(x, y, w, h, radius, radius, radius, radius) {
        composite_path(buf, &path, gray, Some(stroke_width));
    }
}

/// Stroke a top-rounded rectangle (for bottom sheet border).
pub fn stroke_top_rounded_rect(
    buf: &mut GrayBuffer,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    stroke_width: f32,
    gray: u8,
) {
    if let Some(path) = build_rounded_rect_path(x, y, w, h, radius, radius, 0.0, 0.0) {
        composite_path(buf, &path, gray, Some(stroke_width));
    }
}

/// Fill an antialiased circle.
pub fn fill_circle(buf: &mut GrayBuffer, cx: f32, cy: f32, radius: f32, gray: u8) {
    if radius <= 0.0 {
        return;
    }
    if let Some(path) = PathBuilder::from_circle(cx, cy, radius) {
        composite_path(buf, &path, gray, None);
    }
}

/// Stroke an antialiased circle.
pub fn stroke_circle(
    buf: &mut GrayBuffer,
    cx: f32,
    cy: f32,
    radius: f32,
    stroke_width: f32,
    gray: u8,
) {
    if radius <= 0.0 {
        return;
    }
    if let Some(path) = PathBuilder::from_circle(cx, cy, radius) {
        composite_path(buf, &path, gray, Some(stroke_width));
    }
}

/// Draw a Dieter Rams-inspired architectural e-ink slider with subtle quarter-step
/// calibration pips, crisp active ink fill, and a paper-white ringed thumb.
pub fn draw_slider(
    buf: &mut GrayBuffer,
    x: i32,
    y: i32,
    w: i32,
    value: u8,
    max_value: u8,
) {
    let max_v = max_value.max(1);
    let frac = (value.min(max_v) as f32) / (max_v as f32);
    let track_h = 4.0_f32;
    let cy = y as f32;

    // Subtle quarter-step calibration pips along the rail (0%, 25%, 50%, 75%, 100%)
    for q in 0..=4 {
        let px = x + ((w as f32) * (q as f32 / 4.0)).round() as i32;
        let pip_h = if q == 0 || q == 4 { 12 } else { 8 };
        draw_vline(buf, px, y - pip_h / 2, pip_h, 1, 188);
    }

    // Background recessed track
    fill_rounded_rect(
        buf,
        x as f32,
        cy - track_h * 0.5,
        w as f32,
        track_h,
        2.0,
        214,
    );

    // Active filled ink bar
    let fill_w = (w as f32 * frac).max(track_h);
    fill_rounded_rect(buf, x as f32, cy - 2.5, fill_w, 5.0, 2.5, 18);

    // Crisp ringed architectural thumb
    let thumb_x = x as f32 + (w as f32) * frac;
    fill_circle(buf, thumb_x, cy, 14.0, 255);
    stroke_circle(buf, thumb_x, cy, 14.0, 2.8, 18);
    fill_circle(buf, thumb_x, cy, 4.0, 18);
}

/// Draw a minimalist e-ink slider with vertical chapter-boundary tick marks along the track.
pub fn draw_chapter_ticked_slider(
    buf: &mut GrayBuffer,
    x: i32,
    cy: i32,
    w: i32,
    value: u8,
    max_value: u8,
    tick_fracs: &[f32],
) {
    let max_v = max_value.max(1);
    let frac = (value.min(max_v) as f32) / (max_v as f32);
    let track_h = 6.0_f32;
    let cy_f = cy as f32;

    // Background track
    fill_rounded_rect(
        buf,
        x as f32,
        cy_f - track_h * 0.5,
        w as f32,
        track_h,
        3.0,
        205,
    );

    // Chapter boundary tick marks (1.5px x 12px, gray 145)
    for &t in tick_fracs {
        if t.is_finite() && (0.0..=1.0).contains(&t) {
            let tx = x as f32 + (w as f32) * t;
            draw_line(buf, tx, cy_f - 6.0, tx, cy_f + 6.0, 1.5, 145);
        }
    }

    // Active filled track
    let fill_w = (w as f32 * frac).max(track_h);
    fill_rounded_rect(buf, x as f32, cy_f - track_h * 0.5, fill_w, track_h, 3.0, 24);

    // Crisp circular thumb on top
    let thumb_x = x as f32 + (w as f32) * frac;
    fill_circle(buf, thumb_x, cy_f, 15.0, 255);
    stroke_circle(buf, thumb_x, cy_f, 15.0, 3.0, 20);
    fill_circle(buf, thumb_x, cy_f, 5.0, 20);
}

/// Draw a modern pill toggle switch.
pub fn draw_toggle(buf: &mut GrayBuffer, x: i32, y: i32, w: i32, h: i32, on: bool) {
    let radius = (h as f32) * 0.5;
    if on {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, radius, 24);
        let knob_r = radius - 5.0;
        let knob_cx = x as f32 + w as f32 - radius;
        fill_circle(buf, knob_cx, y as f32 + radius, knob_r, 255);
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, radius, 232);
        stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, radius, 2.0, 120);
        let knob_r = radius - 5.0;
        let knob_cx = x as f32 + radius;
        fill_circle(buf, knob_cx, y as f32 + radius, knob_r, 255);
        stroke_circle(buf, knob_cx, y as f32 + radius, knob_r, 2.0, 90);
    }
}

/// Draw a Brutalist × Bauhaus 0px rectangular slider bar:
/// crisp white track with 2px black border, solid black fill bar, and vertical solid black cursor bar.
pub fn draw_bauhaus_slider(
    buf: &mut GrayBuffer,
    x: i32,
    cy: i32,
    w: i32,
    track_h: i32,
    value: u8,
    max_value: u8,
) {
    let max_v = max_value.max(1);
    let frac = (value.min(max_v) as f32) / (max_v as f32);
    let th = track_h.max(8);
    let ty = cy - th / 2;

    // 0px sharp track: white fill + 2px solid black border
    fill_rect(buf, x, ty, w, th, 255);
    stroke_rect(buf, x, ty, w, th, 2, 0);

    // Solid black fill bar
    let fill_w = ((w as f32) * frac).round() as i32;
    if fill_w > 0 {
        fill_rect(buf, x, ty, fill_w.min(w), th, 0);
    }

    // Crisp vertical solid black cursor bar extending above and below the track
    let cursor_w = 8;
    let cursor_h = th + 16;
    let cursor_x = (x + fill_w - cursor_w / 2).clamp(x, x + w - cursor_w);
    let cursor_y = cy - cursor_h / 2;
    fill_rect(buf, cursor_x, cursor_y, cursor_w, cursor_h, 0);
}

/// Draw a Brutalist × Bauhaus 0px solid-inverted block toggle (`ON` = solid black, `OFF` = 2px black border).
pub fn draw_bauhaus_toggle(
    buf: &mut GrayBuffer,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    on: bool,
    font: Option<&UiFont>,
) {
    let text_y = y + (h - 20) / 2;
    if on {
        fill_rect(buf, x, y, w, h, 0);
        draw_ui_text_centered(buf, font, "ON", x + w / 2, text_y, 20.0, 255, Some(w - 12));
    } else {
        fill_rect(buf, x, y, w, h, 255);
        stroke_rect(buf, x, y, w, h, 2, 0);
        draw_ui_text_centered(buf, font, "OFF", x + w / 2, text_y, 20.0, 0, Some(w - 12));
    }
}

// ---------------------------------------------------------------------------
// 64x64 Void-and-Cluster Blue-Noise Threshold Matrix + Cover Bitmap Cache
// ---------------------------------------------------------------------------

const BN_SIZE: usize = 64;
const BN_PIXELS: usize = BN_SIZE * BN_SIZE;
const MAX_COVER_CACHE_ENTRIES: usize = 48;

static BLUE_NOISE_64: OnceLock<[u8; BN_PIXELS]> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct CoverCacheKey {
    bytes_len: usize,
    hash: u64,
    target_w: u32,
    target_h: u32,
}

struct CoverCache {
    map: HashMap<CoverCacheKey, Vec<u8>>,
    order: VecDeque<CoverCacheKey>,
}

impl CoverCache {
    fn new() -> Self {
        Self {
            map: HashMap::with_capacity(MAX_COVER_CACHE_ENTRIES),
            order: VecDeque::with_capacity(MAX_COVER_CACHE_ENTRIES),
        }
    }

    fn get(&self, key: &CoverCacheKey) -> Option<&[u8]> {
        self.map.get(key).map(|v| v.as_slice())
    }

    fn insert(&mut self, key: CoverCacheKey, pixels: Vec<u8>) {
        if self.map.contains_key(&key) {
            return;
        }
        while self.map.len() >= MAX_COVER_CACHE_ENTRIES {
            if let Some(oldest) = self.order.pop_front() {
                self.map.remove(&oldest);
            } else {
                self.map.clear();
                break;
            }
        }
        self.order.push_back(key);
        self.map.insert(key, pixels);
    }
}

static COVER_CACHE: OnceLock<Mutex<CoverCache>> = OnceLock::new();

/// Generate a genuine toroidal 64×64 Ulichney Void-and-Cluster blue-noise threshold matrix.
/// Computed once lazily (~15ms) and cached for O(1)-per-pixel isotropic, worm-free 16-level e-ink halftones.
fn blue_noise_matrix() -> &'static [u8; BN_PIXELS] {
    BLUE_NOISE_64.get_or_init(|| {
        const RADIUS: isize = 6;
        const DIAM: usize = (2 * RADIUS + 1) as usize;
        const SIGMA: f32 = 1.9;
        let inv_two_sigma2 = 1.0 / (2.0 * SIGMA * SIGMA);

        let mut gauss = [0.0f32; DIAM * DIAM];
        for dy in -RADIUS..=RADIUS {
            for dx in -RADIUS..=RADIUS {
                let d2 = (dx * dx + dy * dy) as f32;
                let idx = ((dy + RADIUS) as usize) * DIAM + ((dx + RADIUS) as usize);
                gauss[idx] = (-d2 * inv_two_sigma2).exp();
            }
        }

        let add_energy = |energy: &mut [f32], center: usize, sign: f32| {
            let cx = (center & 63) as isize;
            let cy = (center >> 6) as isize;
            for dy in -RADIUS..=RADIUS {
                let ny = ((cy + dy) & 63) as usize;
                let row_off = ny << 6;
                let g_row = ((dy + RADIUS) as usize) * DIAM;
                for dx in -RADIUS..=RADIUS {
                    let nx = ((cx + dx) & 63) as usize;
                    let g = gauss[g_row + ((dx + RADIUS) as usize)];
                    energy[row_off + nx] += sign * g;
                }
            }
        };

        // Deterministic xorshift64 initial binary pattern (~10% ones = 410 pixels)
        let init_ones: usize = 410;
        let mut pattern = vec![false; BN_PIXELS];
        let mut energy = vec![0.0f32; BN_PIXELS];
        let mut rng: u64 = 0x5A17_C0DE_9E37_79B9;
        let mut placed = 0usize;
        while placed < init_ones {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            let idx = (rng as usize) & (BN_PIXELS - 1);
            if !pattern[idx] {
                pattern[idx] = true;
                add_energy(&mut energy, idx, 1.0);
                placed += 1;
            }
        }

        // Phase 0: Relax initial binary pattern to uniform blue-noise prototype
        for _ in 0..512 {
            let mut cluster_idx = 0usize;
            let mut max_e = f32::NEG_INFINITY;
            for i in 0..BN_PIXELS {
                if pattern[i] && energy[i] > max_e {
                    max_e = energy[i];
                    cluster_idx = i;
                }
            }
            pattern[cluster_idx] = false;
            add_energy(&mut energy, cluster_idx, -1.0);

            let mut void_idx = 0usize;
            let mut min_e = f32::INFINITY;
            for i in 0..BN_PIXELS {
                if !pattern[i] && energy[i] < min_e {
                    min_e = energy[i];
                    void_idx = i;
                }
            }
            pattern[void_idx] = true;
            add_energy(&mut energy, void_idx, 1.0);
            if void_idx == cluster_idx {
                break;
            }
        }

        let proto_pattern = pattern.clone();
        let proto_energy = energy.clone();
        let mut ranks = vec![0u16; BN_PIXELS];

        // Phase 1: Remove prototype ones from tightest clusters down to rank 0
        for rank in (0..init_ones).rev() {
            let mut cluster_idx = 0usize;
            let mut max_e = f32::NEG_INFINITY;
            for i in 0..BN_PIXELS {
                if pattern[i] && energy[i] > max_e {
                    max_e = energy[i];
                    cluster_idx = i;
                }
            }
            ranks[cluster_idx] = rank as u16;
            pattern[cluster_idx] = false;
            add_energy(&mut energy, cluster_idx, -1.0);
        }

        // Phase 2: Insert ones into largest voids from init_ones up to half-fill
        pattern = proto_pattern;
        energy = proto_energy;
        let half = BN_PIXELS / 2;
        for rank in init_ones..half {
            let mut void_idx = 0usize;
            let mut min_e = f32::INFINITY;
            for i in 0..BN_PIXELS {
                if !pattern[i] && energy[i] < min_e {
                    min_e = energy[i];
                    void_idx = i;
                }
            }
            ranks[void_idx] = rank as u16;
            pattern[void_idx] = true;
            add_energy(&mut energy, void_idx, 1.0);
        }

        // Phase 3: Invert remaining zeros and remove tightest zero-clusters from half..4096
        let mut zeros = vec![false; BN_PIXELS];
        let mut z_energy = vec![0.0f32; BN_PIXELS];
        for i in 0..BN_PIXELS {
            if !pattern[i] {
                zeros[i] = true;
                add_energy(&mut z_energy, i, 1.0);
            }
        }
        for rank in half..BN_PIXELS {
            let mut cluster_idx = 0usize;
            let mut max_e = f32::NEG_INFINITY;
            for i in 0..BN_PIXELS {
                if zeros[i] && z_energy[i] > max_e {
                    max_e = z_energy[i];
                    cluster_idx = i;
                }
            }
            ranks[cluster_idx] = rank as u16;
            zeros[cluster_idx] = false;
            add_energy(&mut z_energy, cluster_idx, -1.0);
        }

        // Map 0..4095 uniformly to 0..255 (exact 16 occurrences per threshold level)
        let mut matrix = [0u8; BN_PIXELS];
        for i in 0..BN_PIXELS {
            matrix[i] = (ranks[i] >> 4) as u8;
        }
        matrix
    })
}

/// Build a 256-entry adaptive contrast LUT (2%..98% percentile stretch + gentle soft S-curve)
/// so book covers render like crisp archival print on 16-level Carta e-ink.
fn build_adaptive_contrast_lut(luma: &[u8]) -> [u8; 256] {
    let mut lut = [0u8; 256];
    let n = luma.len();
    if n == 0 {
        for (i, slot) in lut.iter_mut().enumerate() {
            *slot = i as u8;
        }
        return lut;
    }

    let mut hist = [0u32; 256];
    for &p in luma {
        hist[p as usize] += 1;
    }

    let lo_target = ((n * 2) / 100) as u32;
    let hi_target = ((n * 98) / 100) as u32;

    let mut cum = 0u32;
    let mut lo = 0u8;
    for (i, &c) in hist.iter().enumerate() {
        cum += c;
        if cum >= lo_target {
            lo = i as u8;
            break;
        }
    }

    let mut cum = 0u32;
    let mut hi = 255u8;
    for (i, &c) in hist.iter().enumerate() {
        cum += c;
        if cum >= hi_target {
            hi = i as u8;
            break;
        }
    }

    // Gentle 75% stretch toward full dynamic range (avoids crushing subtle pastel covers)
    let (lo_eff, hi_eff) = if hi > lo.saturating_add(16) {
        let le = (lo as f32) * 0.75;
        let he = 255.0 - ((255 - hi) as f32) * 0.75;
        (le, he.max(le + 16.0))
    } else {
        (0.0, 255.0)
    };
    let inv_span = 1.0 / (hi_eff - lo_eff);

    for (i, slot) in lut.iter_mut().enumerate() {
        let t = (((i as f32) - lo_eff) * inv_span).clamp(0.0, 1.0);
        // Strictly monotonic soft archival S-curve (preserves 0.0, 0.5, 1.0)
        let s = (t + 0.32 * t * (1.0 - t) * (2.0 * t - 1.0)).clamp(0.0, 1.0);
        *slot = (s * 255.0).round() as u8;
    }
    lut
}

/// Blit a pre-dithered `(w × h)` grayscale bitmap into `buf` at `(x, y)` using fast row copies.
fn blit_gray_bitmap(buf: &mut GrayBuffer, src: &[u8], x: i32, y: i32, w: i32, h: i32) {
    let bw = buf.width as i32;
    let bh = buf.height as i32;
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(bw);
    let y1 = (y + h).min(bh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let copy_w = (x1 - x0) as usize;
    let src_x0 = (x0 - x) as usize;
    let src_stride = w as usize;
    let dst_stride = buf.width as usize;

    for dy in y0..y1 {
        let sy = (dy - y) as usize;
        let src_off = sy * src_stride + src_x0;
        let dst_off = (dy as usize) * dst_stride + (x0 as usize);
        buf.pixels[dst_off..dst_off + copy_w]
            .copy_from_slice(&src[src_off..src_off + copy_w]);
    }
}

/// Decode an image (JPEG/PNG/WEBP/GIF), aspect-fill (center-crop) it into `(w, h)`,
/// apply adaptive contrast + 64×64 blue-noise 16-level e-ink halftoning, cache the result,
/// and blit it into `buf` at `(x, y)`. Returns `true` on success.
pub fn draw_cover_image(
    buf: &mut GrayBuffer,
    bytes: &[u8],
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> bool {
    if w <= 0 || h <= 0 || bytes.is_empty() {
        return false;
    }

    let key = CoverCacheKey {
        bytes_len: bytes.len(),
        hash: fnv1a_64(bytes),
        target_w: w as u32,
        target_h: h as u32,
    };

    // Fast path: blit pre-dithered bitmap straight from cache (< 0.5ms)
    let cache_lock = COVER_CACHE.get_or_init(|| Mutex::new(CoverCache::new()));
    if let Ok(cache) = cache_lock.lock() {
        if let Some(cached) = cache.get(&key) {
            blit_gray_bitmap(buf, cached, x, y, w, h);
            return true;
        }
    }

    let Ok(img) = image::load_from_memory(bytes) else {
        return false;
    };
    let gray_img = img.to_luma8();
    let (sw, sh) = gray_img.dimensions();
    if sw == 0 || sh == 0 {
        return false;
    }

    // Center-crop to match target aspect ratio before resizing
    let target_aspect = (w as f32) / (h as f32);
    let src_aspect = (sw as f32) / (sh as f32);

    let (crop_x, crop_y, crop_w, crop_h) = if src_aspect > target_aspect {
        let new_w = ((sh as f32) * target_aspect).round().max(1.0) as u32;
        let cx = sw.saturating_sub(new_w) / 2;
        (cx, 0, new_w.min(sw), sh)
    } else {
        let new_h = ((sw as f32) / target_aspect).round().max(1.0) as u32;
        let cy = sh.saturating_sub(new_h) / 2;
        (0, cy, sw, new_h.min(sh))
    };

    let cropped = image::imageops::crop_imm(&gray_img, crop_x, crop_y, crop_w, crop_h).to_image();
    let resized = image::imageops::resize(&cropped, w as u32, h as u32, FilterType::Triangle);
    let raw = resized.as_raw();

    // Adaptive contrast stretch (2%..98% + soft S-curve) + O(1) 64×64 blue-noise 16-level halftone
    let contrast_lut = build_adaptive_contrast_lut(raw);
    let bn = blue_noise_matrix();
    let uw = w as usize;
    let uh = h as usize;
    let mut dithered = vec![0u8; uw * uh];

    for py in 0..uh {
        let row_off = py * uw;
        let bn_row = (py & 63) << 6;
        for px in 0..uw {
            let v = contrast_lut[raw[row_off + px] as usize];
            // 16-level e-ink quantization (0, 17, 34, ..., 255) with blue-noise threshold
            let scaled = (v as f32) * (1.0 / 17.0);
            let base = scaled.floor();
            let frac = scaled - base;
            let threshold = ((bn[bn_row + (px & 63)] as f32) + 0.5) * (1.0 / 256.0);
            let level = if frac > threshold {
                (base as u8).saturating_add(1).min(15)
            } else {
                base as u8
            };
            dithered[row_off + px] = level * 17;
        }
    }

    blit_gray_bitmap(buf, &dithered, x, y, w, h);

    if let Ok(mut cache) = cache_lock.lock() {
        cache.insert(key, dithered);
    }

    true
}

/// Fast TrueType `kern` format-0 binary-search pairwise kerning lookup.
struct KernLookup<'a> {
    pairs: &'a [u8],
    n_pairs: usize,
    scale: f32,
}

impl<'a> KernLookup<'a> {
    fn from_font(font_ref: FontRef<'a>, size_px: f32) -> Option<Self> {
        let upem = font_ref.metrics(&[]).units_per_em as f32;
        if upem <= 0.0 {
            return None;
        }
        let scale = size_px / upem;
        let data = font_ref.table(Tag::from_be_bytes(*b"kern"))?;
        if data.len() < 4 {
            return None;
        }
        let version = u16::from_be_bytes([data[0], data[1]]);
        if version == 0 {
            // Microsoft / OpenType `kern` table (version 0)
            let n_tables = u16::from_be_bytes([data[2], data[3]]) as usize;
            let mut off = 4usize;
            for _ in 0..n_tables {
                if off + 6 > data.len() {
                    break;
                }
                let sub_len = u16::from_be_bytes([data[off + 2], data[off + 3]]) as usize;
                let coverage = u16::from_be_bytes([data[off + 4], data[off + 5]]);
                let format = coverage >> 8;
                let is_horizontal = (coverage & 0x0001) != 0;
                let is_minimum = (coverage & 0x0002) != 0;
                let is_cross_stream = (coverage & 0x0004) != 0;
                if format == 0 && is_horizontal && !is_minimum && !is_cross_stream {
                    let fmt0_off = off + 6;
                    if fmt0_off + 8 <= data.len() {
                        let n_pairs =
                            u16::from_be_bytes([data[fmt0_off], data[fmt0_off + 1]]) as usize;
                        let pairs_start = fmt0_off + 8;
                        let pairs_bytes = n_pairs.saturating_mul(6);
                        if pairs_start + pairs_bytes <= data.len() {
                            return Some(Self {
                                pairs: &data[pairs_start..pairs_start + pairs_bytes],
                                n_pairs,
                                scale,
                            });
                        }
                    }
                }
                if sub_len < 6 {
                    break;
                }
                off = off.saturating_add(sub_len);
            }
        } else if version == 1 && data.len() >= 8 {
            // Apple AAT `kern` table (version 1.0 = 0x00010000)
            let n_tables = u32::from_be_bytes([data[4], data[5], data[6], data[7]]) as usize;
            let mut off = 8usize;
            for _ in 0..n_tables {
                if off + 8 > data.len() {
                    break;
                }
                let sub_len =
                    u32::from_be_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]])
                        as usize;
                let coverage = u16::from_be_bytes([data[off + 4], data[off + 5]]);
                let format = coverage & 0x00FF;
                let is_vertical = (coverage & 0x8000) != 0;
                let is_cross_stream = (coverage & 0x4000) != 0;
                let is_variation = (coverage & 0x2000) != 0;
                if format == 0 && !is_vertical && !is_cross_stream && !is_variation {
                    let fmt0_off = off + 8;
                    if fmt0_off + 8 <= data.len() {
                        let n_pairs =
                            u16::from_be_bytes([data[fmt0_off], data[fmt0_off + 1]]) as usize;
                        let pairs_start = fmt0_off + 8;
                        let pairs_bytes = n_pairs.saturating_mul(6);
                        if pairs_start + pairs_bytes <= data.len() {
                            return Some(Self {
                                pairs: &data[pairs_start..pairs_start + pairs_bytes],
                                n_pairs,
                                scale,
                            });
                        }
                    }
                }
                if sub_len < 8 {
                    break;
                }
                off = off.saturating_add(sub_len);
            }
        }
        None
    }

    #[inline]
    fn kern_px(&self, left: u16, right: u16) -> f32 {
        let target = ((left as u32) << 16) | (right as u32);
        let mut lo = 0usize;
        let mut hi = self.n_pairs;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let off = mid * 6;
            let key = u32::from_be_bytes([
                self.pairs[off],
                self.pairs[off + 1],
                self.pairs[off + 2],
                self.pairs[off + 3],
            ]);
            if key < target {
                lo = mid + 1;
            } else if key > target {
                hi = mid;
            } else {
                let val = i16::from_be_bytes([self.pairs[off + 4], self.pairs[off + 5]]);
                return (val as f32) * self.scale;
            }
        }
        0.0
    }
}

fn measure_swash_text(font_ref: FontRef<'_>, text: &str, size_px: f32) -> i32 {
    let gm = font_ref.glyph_metrics(&[]).scale(size_px);
    let charmap = font_ref.charmap();
    let kern = KernLookup::from_font(font_ref, size_px);
    let mut w = 0.0_f32;
    let mut prev_gid: Option<u16> = None;
    for ch in text.chars() {
        let gid = charmap.map(ch);
        if let (Some(prev), Some(ref k)) = (prev_gid, &kern) {
            w += k.kern_px(prev, gid);
        }
        w += gm.advance_width(gid);
        prev_gid = Some(gid);
    }
    w.ceil() as i32
}

/// Measure pixel width of a UI text string at `size_px` (with pairwise kerning).
pub fn measure_ui_text(font: Option<&UiFont>, text: &str, size_px: f32) -> i32 {
    if let Some(ui_font) = font {
        if let Some(font_ref) = ui_font.as_ref() {
            return measure_swash_text(font_ref, text, size_px);
        }
    }
    let scale = bitmap_scale(size_px);
    (text.chars().count() as i32) * 6 * scale
}

/// Measure pixel width of a bold UI text string at `size_px` (uses bold face when present).
pub fn measure_ui_text_bold(font: Option<&UiFont>, text: &str, size_px: f32) -> i32 {
    if let Some(ui_font) = font {
        if let Some((_, bold_ref)) = ui_font.as_bold_ref() {
            return measure_swash_text(bold_ref, text, size_px);
        }
    }
    measure_ui_text(font, text, size_px)
}

/// Draw crisp UI text anchored at `(x, y)` where `y` is the **top** of the text box.
/// If `max_width` is provided, truncates with `...` cleanly. Returns drawn width in pixels.
pub fn draw_ui_text(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    text: &str,
    x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
    max_width: Option<i32>,
) -> i32 {
    let truncated = if let Some(mw) = max_width {
        truncate_to_width(font, text, size_px, mw)
    } else {
        text.to_string()
    };

    if let Some(ui_font) = font {
        if let Some(font_ref) = ui_font.as_ref() {
            return draw_swash_text(buf, ui_font.font_id, font_ref, &truncated, x, y, size_px, gray);
        }
    }
    draw_bitmap_text(buf, &truncated, x, y, size_px, gray)
}

/// Draw bold UI text anchored at `(x, y)` (top-left). Uses the dedicated bold face when loaded,
/// or falls back to subtle synthetic emboldening (`gray.saturating_sub(14)` + 1px micro-offset).
pub fn draw_ui_text_bold(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    text: &str,
    x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
    max_width: Option<i32>,
) -> i32 {
    if let Some(ui_font) = font {
        if let Some((bold_id, bold_ref)) = ui_font.as_bold_ref() {
            let truncated = if let Some(mw) = max_width {
                truncate_to_width_bold(font, text, size_px, mw)
            } else {
                text.to_string()
            };
            return draw_swash_text(buf, bold_id, bold_ref, &truncated, x, y, size_px, gray);
        }
    }
    let truncated = if let Some(mw) = max_width {
        truncate_to_width(font, text, size_px, mw)
    } else {
        text.to_string()
    };
    let bold_gray = gray.saturating_sub(14);
    let w = draw_ui_text(buf, font, &truncated, x, y, size_px, bold_gray, None);
    let _ = draw_ui_text(buf, font, &truncated, x + 1, y, size_px, bold_gray, None);
    w
}

/// Draw UI text horizontally centered around `center_x` with top at `y`.
pub fn draw_ui_text_centered(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    text: &str,
    center_x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
    max_width: Option<i32>,
) -> i32 {
    let truncated = if let Some(mw) = max_width {
        truncate_to_width(font, text, size_px, mw)
    } else {
        text.to_string()
    };
    let w = measure_ui_text(font, &truncated, size_px);
    draw_ui_text(buf, font, &truncated, center_x - w / 2, y, size_px, gray, None)
}

/// Draw bold UI text horizontally centered around `center_x` with top at `y`.
pub fn draw_ui_text_centered_bold(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    text: &str,
    center_x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
    max_width: Option<i32>,
) -> i32 {
    let truncated = if let Some(mw) = max_width {
        truncate_to_width_bold(font, text, size_px, mw)
    } else {
        text.to_string()
    };
    let w = measure_ui_text_bold(font, &truncated, size_px);
    draw_ui_text_bold(buf, font, &truncated, center_x - w / 2, y, size_px, gray, None)
}

/// Draw UI text right-aligned so its right edge is `right_x`, top at `y`.
pub fn draw_ui_text_right(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    text: &str,
    right_x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
    max_width: Option<i32>,
) -> i32 {
    let truncated = if let Some(mw) = max_width {
        truncate_to_width(font, text, size_px, mw)
    } else {
        text.to_string()
    };
    let w = measure_ui_text(font, &truncated, size_px);
    draw_ui_text(buf, font, &truncated, right_x - w, y, size_px, gray, None)
}

/// Wrap text into at most `max_lines` lines fitting `max_width`.
pub fn wrap_ui_text(
    font: Option<&UiFont>,
    text: &str,
    size_px: f32,
    max_width: i32,
    max_lines: usize,
) -> Vec<String> {
    if max_lines == 0 || max_width <= 0 {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut current = String::new();

    for word in text.split_whitespace() {
        let candidate = if current.is_empty() {
            word.to_string()
        } else {
            format!("{current} {word}")
        };
        if measure_ui_text(font, &candidate, size_px) <= max_width {
            current = candidate;
        } else {
            if !current.is_empty() {
                lines.push(current);
                if lines.len() >= max_lines {
                    if let Some(last) = lines.last_mut() {
                        *last = truncate_to_width(font, &format!("{last}…"), size_px, max_width);
                    }
                    return lines;
                }
            }
            current = truncate_to_width(font, word, size_px, max_width);
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    lines
}

fn truncate_to_width(font: Option<&UiFont>, text: &str, size_px: f32, max_width: i32) -> String {
    if max_width <= 0 {
        return String::new();
    }
    if measure_ui_text(font, text, size_px) <= max_width {
        return text.to_string();
    }
    let ellipsis = "...";
    let ell_w = measure_ui_text(font, ellipsis, size_px);
    let mut out = String::new();
    for ch in text.chars() {
        let mut next = out.clone();
        next.push(ch);
        if measure_ui_text(font, &next, size_px) + ell_w > max_width {
            break;
        }
        out = next;
    }
    out.push_str(ellipsis);
    out
}

fn truncate_to_width_bold(
    font: Option<&UiFont>,
    text: &str,
    size_px: f32,
    max_width: i32,
) -> String {
    if max_width <= 0 {
        return String::new();
    }
    if measure_ui_text_bold(font, text, size_px) <= max_width {
        return text.to_string();
    }
    let ellipsis = "...";
    let ell_w = measure_ui_text_bold(font, ellipsis, size_px);
    let mut out = String::new();
    for ch in text.chars() {
        let mut next = out.clone();
        next.push(ch);
        if measure_ui_text_bold(font, &next, size_px) + ell_w > max_width {
            break;
        }
        out = next;
    }
    out.push_str(ellipsis);
    out
}

// ---------------------------------------------------------------------------
// Bounded UI Glyph Rasterization Cache + Carta 300-PPI Stem-Darkening
// ---------------------------------------------------------------------------

const MAX_UI_GLYPH_CACHE: usize = 8192;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct UiGlyphKey {
    font_id: u64,
    glyph_id: u16,
    size_tenths: u16,
}

#[derive(Clone)]
struct CachedUiGlyph {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    alpha: Vec<u8>,
}

static UI_GLYPH_CACHE: OnceLock<Mutex<HashMap<UiGlyphKey, CachedUiGlyph>>> = OnceLock::new();
static STEM_DARKEN_LUT: OnceLock<[u8; 256]> = OnceLock::new();

/// Gentle perceptual stem-darkening curve for unhinted 300-PPI Carta e-ink UI typography.
/// Preserves 0 -> 0 and 255 -> 255 while subtly boosting mid-alpha coverage (`a^0.84`).
fn stem_darken_lut() -> &'static [u8; 256] {
    STEM_DARKEN_LUT.get_or_init(|| {
        let mut lut = [0u8; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let a = (i as f32) / 255.0;
            *slot = (a.powf(0.84) * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        lut
    })
}

fn draw_swash_text(
    buf: &mut GrayBuffer,
    font_id: u64,
    font_ref: FontRef<'_>,
    text: &str,
    x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
) -> i32 {
    let metrics = font_ref.metrics(&[]).scale(size_px);
    let gm = font_ref.glyph_metrics(&[]).scale(size_px);
    let charmap = font_ref.charmap();
    let kern = KernLookup::from_font(font_ref, size_px);
    let size_tenths = (size_px * 10.0).round().clamp(1.0, u16::MAX as f32) as u16;
    let lut = stem_darken_lut();

    let cap_h = if metrics.cap_height > 1.0 {
        metrics.cap_height
    } else {
        size_px * 0.70
    };
    let baseline_y = (y as f32) + (size_px + cap_h) * 0.5;
    let mut pen_x = x as f32;
    let mut prev_gid: Option<u16> = None;

    let cache_lock = UI_GLYPH_CACHE.get_or_init(|| Mutex::new(HashMap::with_capacity(512)));
    let mut cache_guard = cache_lock.lock().ok();
    let mut scale_ctx: Option<ScaleContext> = None;

    for ch in text.chars() {
        let gid = charmap.map(ch);
        if let (Some(prev), Some(ref k)) = (prev_gid, &kern) {
            pen_x += k.kern_px(prev, gid);
        }
        prev_gid = Some(gid);
        let adv = gm.advance_width(gid);
        let key = UiGlyphKey {
            font_id,
            glyph_id: gid,
            size_tenths,
        };

        let cached_opt = cache_guard.as_ref().and_then(|c| c.get(&key).cloned());
        let glyph = if let Some(hit) = cached_opt {
            Some(hit)
        } else {
            let ctx = scale_ctx.get_or_insert_with(ScaleContext::new);
            let mut scaler = ctx.builder(font_ref).size(size_px).hint(false).build();
            let rendered = Render::new(&[Source::Outline])
                .format(Format::Alpha)
                .render(&mut scaler, gid)
                .map(|img| {
                    let darkened: Vec<u8> = img.data.iter().map(|&a| lut[a as usize]).collect();
                    CachedUiGlyph {
                        left: img.placement.left,
                        top: img.placement.top,
                        width: img.placement.width as i32,
                        height: img.placement.height as i32,
                        alpha: darkened,
                    }
                });
            if let (Some(ref g), Some(ref mut c)) = (&rendered, &mut cache_guard) {
                if c.len() >= MAX_UI_GLYPH_CACHE {
                    c.clear();
                }
                c.insert(key, g.clone());
            }
            rendered
        };

        if let Some(g) = glyph {
            let gx0 = pen_x.round() as i32 + g.left;
            let gy0 = baseline_y.round() as i32 - g.top;
            let gw = g.width;
            let gh = g.height;

            for row in 0..gh {
                let dy = gy0 + row;
                if dy < 0 || dy >= buf.height as i32 {
                    continue;
                }
                let row_idx = (row as usize) * (gw as usize);
                for col in 0..gw {
                    let dx = gx0 + col;
                    if dx < 0 || dx >= buf.width as i32 {
                        continue;
                    }
                    let alpha = g.alpha[row_idx + (col as usize)];
                    if alpha > 0 {
                        buf.blend_pixel(dx as u32, dy as u32, gray, alpha);
                    }
                }
            }
        }
        pen_x += adv;
    }

    (pen_x - x as f32).ceil() as i32
}

// ---------------------------------------------------------------------------
// Built-in crisp 5x7 scalable bitmap fallback font (guarantees readable UI
// labels even in minimal headless/Kindle environments with no UI TTF loaded).
// ---------------------------------------------------------------------------

#[inline]
fn bitmap_scale(size_px: f32) -> i32 {
    (size_px / 8.5).round().max(1.0) as i32
}

fn draw_bitmap_text(
    buf: &mut GrayBuffer,
    text: &str,
    x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
) -> i32 {
    let scale = bitmap_scale(size_px);
    let mut pen_x = x;
    let top_pad = ((size_px - (7 * scale) as f32) * 0.5).max(0.0) as i32;

    for ch in text.chars() {
        let glyph = bitmap_glyph(ch);
        for (row_idx, &bits) in glyph.iter().enumerate() {
            for col in 0..5 {
                if (bits >> (4 - col)) & 1 != 0 {
                    fill_rect(
                        buf,
                        pen_x + col * scale,
                        y + top_pad + (row_idx as i32) * scale,
                        scale,
                        scale,
                        gray,
                    );
                }
            }
        }
        pen_x += 6 * scale;
    }
    pen_x - x
}

fn bitmap_glyph(ch: char) -> [u8; 7] {
    match ch {
        ' ' => [0, 0, 0, 0, 0, 0, 0],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '"' => [0x0A, 0x0A, 0x00, 0x00, 0x00, 0x00, 0x00],
        '#' => [0x0A, 0x1F, 0x0A, 0x0A, 0x1F, 0x0A, 0x00],
        '%' => [0x18, 0x19, 0x02, 0x04, 0x08, 0x13, 0x03],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '\'' => [0x04, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        '+' => [0x00, 0x04, 0x04, 0x1F, 0x04, 0x04, 0x00],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        '-' | '−' | '–' | '—' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        '·' => [0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1F, 0x02, 0x04, 0x02, 0x01, 0x11, 0x0E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        ';' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x04, 0x08],
        '<' | '‹' => [0x02, 0x04, 0x08, 0x10, 0x08, 0x04, 0x02],
        '=' => [0x00, 0x00, 0x1F, 0x00, 0x1F, 0x00, 0x00],
        '>' | '›' => [0x08, 0x04, 0x02, 0x01, 0x02, 0x04, 0x08],
        '?' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x00, 0x04],
        '←' => [0x00, 0x04, 0x08, 0x1F, 0x08, 0x04, 0x00],
        '→' => [0x00, 0x04, 0x02, 0x1F, 0x02, 0x04, 0x00],
        '×' | '✕' => [0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x00],
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x02, 0x12, 0x0C],
        'K' => [0x11, 0x12, 0x14, 0x18, 0x14, 0x12, 0x11],
        'L' => [0x10, 0x10, 0x10, 0x10, 0x10, 0x10, 0x1F],
        'M' => [0x11, 0x1B, 0x15, 0x15, 0x11, 0x11, 0x11],
        'N' => [0x11, 0x19, 0x15, 0x13, 0x11, 0x11, 0x11],
        'O' => [0x0E, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'P' => [0x1E, 0x11, 0x11, 0x1E, 0x10, 0x10, 0x10],
        'Q' => [0x0E, 0x11, 0x11, 0x11, 0x15, 0x12, 0x0D],
        'R' => [0x1E, 0x11, 0x11, 0x1E, 0x14, 0x12, 0x11],
        'S' => [0x0F, 0x10, 0x10, 0x0E, 0x01, 0x01, 0x1E],
        'T' => [0x1F, 0x04, 0x04, 0x04, 0x04, 0x04, 0x04],
        'U' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x11, 0x0E],
        'V' => [0x11, 0x11, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'W' => [0x11, 0x11, 0x11, 0x15, 0x15, 0x1B, 0x11],
        'X' => [0x11, 0x11, 0x0A, 0x04, 0x0A, 0x11, 0x11],
        'Y' => [0x11, 0x11, 0x0A, 0x04, 0x04, 0x04, 0x04],
        'Z' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x10, 0x1F],
        'a' => [0x00, 0x00, 0x0E, 0x01, 0x0F, 0x11, 0x0F],
        'b' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x1E],
        'c' => [0x00, 0x00, 0x0E, 0x10, 0x10, 0x11, 0x0E],
        'd' => [0x01, 0x01, 0x0F, 0x11, 0x11, 0x11, 0x0F],
        'e' => [0x00, 0x00, 0x0E, 0x11, 0x1F, 0x10, 0x0E],
        'f' => [0x06, 0x08, 0x1C, 0x08, 0x08, 0x08, 0x08],
        'g' => [0x00, 0x0F, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'h' => [0x10, 0x10, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'i' => [0x04, 0x00, 0x0C, 0x04, 0x04, 0x04, 0x0E],
        'j' => [0x02, 0x00, 0x06, 0x02, 0x02, 0x12, 0x0C],
        'k' => [0x10, 0x10, 0x12, 0x14, 0x18, 0x14, 0x12],
        'l' => [0x0C, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'm' => [0x00, 0x00, 0x1A, 0x15, 0x15, 0x11, 0x11],
        'n' => [0x00, 0x00, 0x1E, 0x11, 0x11, 0x11, 0x11],
        'o' => [0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E],
        'p' => [0x00, 0x00, 0x1E, 0x11, 0x1E, 0x10, 0x10],
        'q' => [0x00, 0x00, 0x0F, 0x11, 0x0F, 0x01, 0x01],
        'r' => [0x00, 0x00, 0x16, 0x18, 0x10, 0x10, 0x10],
        's' => [0x00, 0x00, 0x0F, 0x10, 0x0E, 0x01, 0x1E],
        't' => [0x08, 0x08, 0x1E, 0x08, 0x08, 0x09, 0x06],
        'u' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x13, 0x0D],
        'v' => [0x00, 0x00, 0x11, 0x11, 0x11, 0x0A, 0x04],
        'w' => [0x00, 0x00, 0x11, 0x11, 0x15, 0x15, 0x0A],
        'x' => [0x00, 0x00, 0x11, 0x0A, 0x04, 0x0A, 0x11],
        'y' => [0x00, 0x00, 0x11, 0x11, 0x0F, 0x01, 0x0E],
        'z' => [0x00, 0x00, 0x1F, 0x02, 0x04, 0x08, 0x1F],
        _ => [0x0E, 0x11, 0x02, 0x04, 0x04, 0x00, 0x04],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blue_noise_matrix_has_uniform_distribution() {
        let bn = blue_noise_matrix();
        let mut counts = [0usize; 256];
        for &v in bn.iter() {
            counts[v as usize] += 1;
        }
        // 4096 pixels / 256 levels = exact 16 occurrences per threshold level
        for (level, &c) in counts.iter().enumerate() {
            assert_eq!(c, 16, "level {level} should appear exactly 16 times");
        }
    }

    #[test]
    fn adaptive_contrast_lut_is_monotonic_and_preserves_extremes() {
        let sample: Vec<u8> = (30..=220).cycle().take(1024).collect();
        let lut = build_adaptive_contrast_lut(&sample);
        assert_eq!(lut[0], 0);
        assert_eq!(lut[255], 255);
        for i in 1..256 {
            assert!(lut[i] >= lut[i - 1], "LUT must be monotonic at {i}");
        }
    }

    #[test]
    fn stem_darken_lut_preserves_endpoints_and_boosts_midtones() {
        let lut = stem_darken_lut();
        assert_eq!(lut[0], 0);
        assert_eq!(lut[255], 255);
        assert!(lut[128] > 128, "mid-alpha should be gently darkened");
    }

    #[test]
    fn cover_cache_blits_identical_16_level_pixels() {
        use image::{ImageBuffer, ImageFormat, Luma};
        use std::io::Cursor;

        // Synthesize a small PNG gradient cover in memory
        let img = ImageBuffer::from_fn(32, 48, |x, y| {
            Luma([((x * 4 + y * 3) % 256) as u8])
        });
        let mut png_bytes = Vec::new();
        img.write_to(&mut Cursor::new(&mut png_bytes), ImageFormat::Png)
            .unwrap();

        let mut buf1 = GrayBuffer::new(100, 120, 255);
        let mut buf2 = GrayBuffer::new(100, 120, 255);

        assert!(draw_cover_image(&mut buf1, &png_bytes, 10, 10, 40, 60));
        // Second call hits COVER_CACHE
        assert!(draw_cover_image(&mut buf2, &png_bytes, 10, 10, 40, 60));
        assert_eq!(buf1.pixels, buf2.pixels);

        // Verify all dithered cover pixels are quantized to exact 16-level e-ink values (multiples of 17)
        for py in 10..70 {
            for px in 10..50 {
                let p = buf1.pixels[(py * 100 + px) as usize];
                assert_eq!(p % 17, 0, "cover pixel {p} must be a 4-bit e-ink level");
            }
        }
    }

    #[test]
    fn clamp_rect_clips_cleanly() {
        assert_eq!(
            clamp_rect((-10, -5, 50, 40), 100, 100),
            Some(Rect {
                x: 0,
                y: 0,
                w: 40,
                h: 35,
            })
        );
        assert_eq!(clamp_rect((100, 10, 20, 20), 100, 100), None);
        assert_eq!(clamp_rect((10, 10, 0, 20), 100, 100), None);
    }

    #[test]
    fn draw_star_icon_filled_and_outlined() {
        let mut filled = GrayBuffer::new(48, 48, 255);
        draw_star_icon(&mut filled, 24.0, 24.0, 15.0, true, 18);
        assert_eq!(filled.pixels[(24 * 48 + 24) as usize], 18);
        // Top outer point at y = 24 - 15 = 9 should have inked pixels nearby
        assert!(
            (8..=11).any(|y| filled.pixels[(y * 48 + 24) as usize] < 255),
            "top tip of filled star should be rasterized"
        );
        // Far corner remains white
        assert_eq!(filled.pixels[0], 255);

        let mut outlined = GrayBuffer::new(48, 48, 255);
        draw_star_icon(&mut outlined, 24.0, 24.0, 15.0, false, 96);
        // Center stays unfilled background
        assert_eq!(outlined.pixels[(24 * 48 + 24) as usize], 255);
        // Perimeter has strokes
        assert!(
            outlined.pixels.iter().any(|&p| p < 255),
            "outlined star should draw antialiased edges"
        );
    }
}
