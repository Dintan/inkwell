//! Minimalist 2D grayscale vector primitives, UI font rendering, and cover blitting.

use anyhow::{Context, Result};
use image::imageops::FilterType;
use inkwell_core::GrayBuffer;
use std::path::Path;
use swash::scale::{Render, ScaleContext, Source};
use swash::zeno::Format;
use swash::FontRef;
use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, Path as SkiaPath, PathBuilder, Pixmap, Stroke,
    Transform,
};

/// Loaded UI font (TTF/OTF bytes) used for crisp antialiased UI labels via `swash`.
/// When absent, UI text automatically falls back to the built-in crisp bitmap font.
#[derive(Clone)]
pub struct UiFont {
    data: Vec<u8>,
    index: usize,
}

impl UiFont {
    pub fn from_bytes(data: Vec<u8>, index: usize) -> Result<Self> {
        FontRef::from_index(&data, index).context("Invalid font data for UiFont")?;
        Ok(Self { data, index })
    }

    pub fn from_file(path: &Path) -> Result<Self> {
        let data = std::fs::read(path)
            .with_context(|| format!("Failed to read UI font: {}", path.display()))?;
        Self::from_bytes(data, 0)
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

/// Draw a minimalist e-ink slider (track + filled active segment + crisp circular thumb).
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
    let track_h = 6.0_f32;
    let cy = y as f32;

    // Background track
    fill_rounded_rect(
        buf,
        x as f32,
        cy - track_h * 0.5,
        w as f32,
        track_h,
        3.0,
        205,
    );

    // Active filled track
    let fill_w = (w as f32 * frac).max(track_h);
    fill_rounded_rect(buf, x as f32, cy - track_h * 0.5, fill_w, track_h, 3.0, 24);

    // Crisp circular thumb
    let thumb_x = x as f32 + (w as f32) * frac;
    fill_circle(buf, thumb_x, cy, 15.0, 255);
    stroke_circle(buf, thumb_x, cy, 15.0, 3.0, 20);
    fill_circle(buf, thumb_x, cy, 5.0, 20);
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

/// Decode an image (JPEG/PNG/WEBP/GIF) and aspect-fill (center-crop) it into `(x, y, w, h)`.
/// Returns `true` if decoded and drawn successfully.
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

    for py in 0..h {
        let dy = y + py;
        if dy < 0 || dy >= buf.height as i32 {
            continue;
        }
        for px in 0..w {
            let dx = x + px;
            if dx < 0 || dx >= buf.width as i32 {
                continue;
            }
            let luma = resized.get_pixel(px as u32, py as u32).0[0];
            buf.set_pixel(dx as u32, dy as u32, luma);
        }
    }
    let dx0 = x.max(0) as u32;
    let dy0 = y.max(0) as u32;
    let dx1 = (x + w).max(0) as u32;
    let dy1 = (y + h).max(0) as u32;
    if dx1 > dx0 && dy1 > dy0 {
        buf.dither_4bit_rect(dx0, dy0, dx1 - dx0, dy1 - dy0);
    }
    true
}

/// Measure pixel width of a UI text string at `size_px`.
pub fn measure_ui_text(font: Option<&UiFont>, text: &str, size_px: f32) -> i32 {
    if let Some(ui_font) = font {
        if let Some(font_ref) = ui_font.as_ref() {
            let gm = font_ref.glyph_metrics(&[]).scale(size_px);
            let charmap = font_ref.charmap();
            let mut w = 0.0_f32;
            for ch in text.chars() {
                let gid = charmap.map(ch);
                w += gm.advance_width(gid);
            }
            return w.ceil() as i32;
        }
    }
    let scale = bitmap_scale(size_px);
    (text.chars().count() as i32) * 6 * scale
}

/// Draw crisp UI text anchored at `(x, baseline_y)` (or top-left? Here `y` is the **top** of the text box for easy layout!).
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
            return draw_swash_text(buf, font_ref, &truncated, x, y, size_px, gray);
        }
    }
    draw_bitmap_text(buf, &truncated, x, y, size_px, gray)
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

fn draw_swash_text(
    buf: &mut GrayBuffer,
    font_ref: FontRef<'_>,
    text: &str,
    x: i32,
    y: i32,
    size_px: f32,
    gray: u8,
) -> i32 {
    let mut context = ScaleContext::new();
    let mut scaler = context.builder(font_ref).size(size_px).hint(true).build();
    let metrics = font_ref.metrics(&[]).scale(size_px);
    let gm = font_ref.glyph_metrics(&[]).scale(size_px);
    let charmap = font_ref.charmap();

    let baseline_y = (y as f32) + metrics.ascent;
    let mut pen_x = x as f32;

    for ch in text.chars() {
        let gid = charmap.map(ch);
        let adv = gm.advance_width(gid);

        if let Some(img) = Render::new(&[Source::Outline])
            .format(Format::Alpha)
            .render(&mut scaler, gid)
        {
            let gx0 = pen_x.round() as i32 + img.placement.left;
            let gy0 = baseline_y.round() as i32 - img.placement.top;
            let gw = img.placement.width as i32;
            let gh = img.placement.height as i32;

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
                    let alpha = img.data[row_idx + (col as usize)];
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
