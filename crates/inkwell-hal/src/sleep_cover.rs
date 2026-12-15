//! Full-screen gallery-mastered book cover sleep screen renderer and minimalist fallback sleep screen.

use anyhow::{Context, Result};
use image::imageops::FilterType;
use inkwell_core::{GrayBuffer, Rect};

/// Geometry and clamped pan state returned by [`render_image_viewer`].
#[derive(Debug, Clone, Copy)]
pub struct ImageViewport {
    pub clamped_pan_x: i32,
    pub clamped_pan_y: i32,
    pub max_pan_x: i32,
    pub max_pan_y: i32,
    pub image_rect: Rect,
    pub minimap_rect: Option<Rect>,
}

impl Default for ImageViewport {
    fn default() -> Self {
        Self {
            clamped_pan_x: 0,
            clamped_pan_y: 0,
            max_pan_x: 0,
            max_pan_y: 0,
            image_rect: Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            },
            minimap_rect: None,
        }
    }
}

/// Decode JPEG/PNG (or other enabled `image` formats) cover bytes and master them for
/// 300-PPI 16-level Carta e-ink:
/// 1. Smart aspect framing: edge-to-edge full-bleed when aspect is within ~8% of the screen,
///    otherwise exact aspect-fit centered on an edge-matched black/white gallery matte so
///    author names and titles are never cropped off.
/// 2. Lanczos3 resampling + gentle 3×3 unsharp mask so upscaled cover typography is razor-sharp.
/// 3. Carta perceptual print tone curve (1%..99% stretch + slight midtone lift + soft S-curve).
/// 4. 64×64 blue-noise 16-level halftoning.
pub fn render_cover_fullscreen(cover_bytes: &[u8], buf: &mut GrayBuffer) -> Result<()> {
    if buf.width == 0 || buf.height == 0 {
        return Ok(());
    }

    let img = image::load_from_memory(cover_bytes)
        .context("failed to decode book cover image bytes")?;
    let (src_w, src_h) = (img.width().max(1), img.height().max(1));
    let src_aspect = (src_w as f32) / (src_h as f32);
    let dst_aspect = (buf.width as f32) / (buf.height as f32);

    let expected_len = (buf.width as usize) * (buf.height as usize);
    if buf.pixels.len() != expected_len {
        buf.pixels.resize(expected_len, 255);
    }

    // If aspect ratio is within ~8% of the screen (e.g. 0.68..=0.80 on 0.74 Kindle),
    // fill edge-to-edge; otherwise aspect-fit so no cover text/art is ever sliced off.
    let aspect_ratio_diff = (src_aspect / dst_aspect - 1.0).abs();
    let (gray, dst_x, dst_y) = if aspect_ratio_diff <= 0.085 {
        let filled = img.resize_to_fill(buf.width, buf.height, FilterType::Lanczos3);
        (filled.to_luma8(), 0u32, 0u32)
    } else {
        let fitted = img.resize(buf.width, buf.height, FilterType::Lanczos3);
        let luma = fitted.to_luma8();
        let ox = buf.width.saturating_sub(luma.width()) / 2;
        let oy = buf.height.saturating_sub(luma.height()) / 2;
        (luma, ox, oy)
    };

    let gw = gray.width() as usize;
    let gh = gray.height() as usize;
    let raw = gray.as_raw();

    // Sample border pixels to pick a seamless gallery matte (pure black for dark covers,
    // clean paper-white for light covers).
    let matte = if dst_x > 0 || dst_y > 0 {
        let mut border_sum: u64 = 0;
        let mut border_cnt: u64 = 0;
        for x in 0..gw {
            border_sum += raw[x] as u64;
            border_sum += raw[(gh - 1) * gw + x] as u64;
            border_cnt += 2;
        }
        for y in 0..gh {
            border_sum += raw[y * gw] as u64;
            border_sum += raw[y * gw + (gw - 1)] as u64;
            border_cnt += 2;
        }
        let avg = (border_sum / border_cnt.max(1)) as u8;
        if avg < 140 { 0u8 } else { 255u8 }
    } else {
        0u8
    };
    buf.fill(matte);

    // 1. Build Carta print tone curve (1%..99% percentile stretch + subtle midtone lift + S-curve).
    let tone_lut = build_carta_cover_lut(raw);

    // 2. Apply gentle 3x3 unsharp mask + tone curve so cover lettering & art pop at 300 PPI.
    let stride = buf.width as usize;
    let ox = dst_x as usize;
    let oy = dst_y as usize;
    for y in 0..gh {
        let y_up = y.saturating_sub(1);
        let y_dn = (y + 1).min(gh - 1);
        let row_c = y * gw;
        let row_u = y_up * gw;
        let row_d = y_dn * gw;
        let dst_row = (oy + y) * stride + ox;

        for x in 0..gw {
            let x_l = x.saturating_sub(1);
            let x_r = (x + 1).min(gw - 1);

            let c = raw[row_c + x] as i32;
            let blur = (raw[row_u + x_l] as i32
                + raw[row_u + x] as i32 * 2
                + raw[row_u + x_r] as i32
                + raw[row_c + x_l] as i32 * 2
                + c * 4
                + raw[row_c + x_r] as i32 * 2
                + raw[row_d + x_l] as i32
                + raw[row_d + x] as i32 * 2
                + raw[row_d + x_r] as i32)
                >> 4;
            // Subtle unsharp mask (amount ≈ 0.50) with noise coring (ignore ±2 JPEG noise)
            let diff = c - blur;
            let sharpened = if diff.abs() <= 2 {
                c
            } else {
                (c + (diff >> 1)).clamp(0, 255)
            };
            buf.pixels[dst_row + x] = tone_lut[sharpened as usize];
        }
    }

    // 3. 64×64 blue-noise 16-level e-ink halftoning over the cover region.
    buf.dither_4bit_rect(dst_x, dst_y, gw as u32, gh as u32);
    Ok(())
}

/// Render an in-book map or illustration full-screen (`buf.width × buf.height`) with `Lanczos3`
/// resampling, optional 2× zoom + clamped pan `(pan_x, pan_y)`, our 3×3 unsharp mask, Carta
/// perceptual print tone curve, and 64×64 blue-noise 16-level halftoning.
pub fn render_image_zoomed(
    img_bytes: &[u8],
    buf: &mut GrayBuffer,
    zoom_2x: bool,
    pan_x: i32,
    pan_y: i32,
) -> Result<()> {
    let zoom = if zoom_2x { 2.0 } else { 1.0 };
    render_image_viewer(img_bytes, buf, zoom, pan_x, pan_y, false, false).map(|_| ())
}

/// Stock-Kindle-parity full-screen image viewer renderer with arbitrary `1.0×..=4.0×` zoom,
/// optional 90° clockwise rotation (ideal for wide fantasy/galaxy maps), exact clamped pan,
/// and a bottom-right Picture-in-Picture minimap showing the active viewport slice.
pub fn render_image_viewer(
    img_bytes: &[u8],
    buf: &mut GrayBuffer,
    zoom: f32,
    pan_x: i32,
    pan_y: i32,
    rotated_90: bool,
    show_minimap: bool,
) -> Result<ImageViewport> {
    if buf.width == 0 || buf.height == 0 {
        return Ok(ImageViewport::default());
    }

    let expected_len = (buf.width as usize) * (buf.height as usize);
    if buf.pixels.len() != expected_len {
        buf.pixels.resize(expected_len, 255);
    }

    let decoded = image::load_from_memory(img_bytes)
        .context("failed to decode full-screen image bytes")?;
    let img = if rotated_90 {
        decoded.rotate90()
    } else {
        decoded
    };
    let (src_w, src_h) = (img.width().max(1), img.height().max(1));

    let fit_scale = ((buf.width as f32) / (src_w as f32)).min((buf.height as f32) / (src_h as f32));
    let zoom = zoom.clamp(1.0, 4.0);
    let target_w = ((src_w as f32) * fit_scale * zoom).round().max(1.0) as u32;
    let target_h = ((src_h as f32) * fit_scale * zoom).round().max(1.0) as u32;

    let gray = img
        .resize_exact(target_w, target_h, FilterType::Lanczos3)
        .to_luma8();
    let gw = gray.width() as usize;
    let gh = gray.height() as usize;
    let raw = gray.as_raw();

    // Compute centered crop + clamped pan window.
    let (src_x, dst_x, copy_w, clamped_pan_x, max_pan_x) = if gray.width() <= buf.width {
        (0u32, (buf.width - gray.width()) / 2, gray.width(), 0i32, 0i32)
    } else {
        let overflow = (gray.width() - buf.width) as i32;
        let half = overflow / 2;
        let sx = (half + pan_x).clamp(0, overflow);
        (sx as u32, 0u32, buf.width, sx - half, half.max(1))
    };

    let (src_y, dst_y, copy_h, clamped_pan_y, max_pan_y) = if gray.height() <= buf.height {
        (0u32, (buf.height - gray.height()) / 2, gray.height(), 0i32, 0i32)
    } else {
        let overflow = (gray.height() - buf.height) as i32;
        let half = overflow / 2;
        let sy = (half + pan_y).clamp(0, overflow);
        (sy as u32, 0u32, buf.height, sy - half, half.max(1))
    };

    // Edge-matched matte when letterboxed/pillarboxed.
    let matte = if dst_x > 0 || dst_y > 0 {
        let mut border_sum: u64 = 0;
        let mut border_cnt: u64 = 0;
        for x in 0..gw {
            border_sum += raw[x] as u64;
            border_sum += raw[(gh - 1) * gw + x] as u64;
            border_cnt += 2;
        }
        for y in 0..gh {
            border_sum += raw[y * gw] as u64;
            border_sum += raw[y * gw + (gw - 1)] as u64;
            border_cnt += 2;
        }
        let avg = (border_sum / border_cnt.max(1)) as u8;
        if avg < 140 { 0u8 } else { 255u8 }
    } else {
        255u8
    };
    buf.fill(matte);

    // 1. Carta print tone curve across the full resized image.
    let tone_lut = build_carta_cover_lut(raw);

    // 2. Apply 3×3 unsharp mask + tone curve over the visible cropped window.
    let stride = buf.width as usize;
    let sx0 = src_x as usize;
    let sy0 = src_y as usize;
    let dx0 = dst_x as usize;
    let dy0 = dst_y as usize;
    let cw = copy_w as usize;
    let ch = copy_h as usize;

    for y in 0..ch {
        let sy = sy0 + y;
        let y_up = sy.saturating_sub(1);
        let y_dn = (sy + 1).min(gh - 1);
        let row_c = sy * gw;
        let row_u = y_up * gw;
        let row_d = y_dn * gw;
        let dst_row = (dy0 + y) * stride + dx0;

        for x in 0..cw {
            let sx = sx0 + x;
            let x_l = sx.saturating_sub(1);
            let x_r = (sx + 1).min(gw - 1);

            let c = raw[row_c + sx] as i32;
            let blur = (raw[row_u + x_l] as i32
                + raw[row_u + sx] as i32 * 2
                + raw[row_u + x_r] as i32
                + raw[row_c + x_l] as i32 * 2
                + c * 4
                + raw[row_c + x_r] as i32 * 2
                + raw[row_d + x_l] as i32
                + raw[row_d + sx] as i32 * 2
                + raw[row_d + x_r] as i32)
                >> 4;
            let diff = c - blur;
            let sharpened = if diff.abs() <= 2 {
                c
            } else {
                (c + (diff >> 1)).clamp(0, 255)
            };
            buf.pixels[dst_row + x] = tone_lut[sharpened as usize];
        }
    }

    // 3. 64×64 blue-noise 16-level e-ink halftoning over the visible image region.
    buf.dither_4bit_rect(dst_x, dst_y, copy_w, copy_h);

    // 4. Picture-in-Picture Minimap (stock Kindle parity) when zoomed in.
    let minimap_rect = if show_minimap && zoom > 1.05 && buf.width >= 320 && buf.height >= 320 {
        let max_box = 188.0f32.min((buf.width.min(buf.height) as f32) * 0.22);
        let mm_scale = (max_box / (src_w as f32)).min(max_box / (src_h as f32));
        let mm_w = ((src_w as f32) * mm_scale).round().clamp(48.0, max_box) as u32;
        let mm_h = ((src_h as f32) * mm_scale).round().clamp(48.0, max_box) as u32;
        let mm_x = buf.width.saturating_sub(mm_w + 28);
        let mm_y = buf.height.saturating_sub(mm_h + 112);

        // Outer 2px white halo + 2px pure-black frame for crisp legibility on any background.
        fill_rect_raw(
            buf,
            mm_x.saturating_sub(4),
            mm_y.saturating_sub(4),
            mm_w + 8,
            mm_h + 8,
            255,
        );
        fill_rect_raw(
            buf,
            mm_x.saturating_sub(2),
            mm_y.saturating_sub(2),
            mm_w + 4,
            mm_h + 4,
            0,
        );

        let thumb = img
            .resize_exact(mm_w, mm_h, FilterType::Triangle)
            .to_luma8();
        let tr = thumb.as_raw();
        for ty in 0..mm_h {
            let dst_row = (mm_y + ty) as usize * stride + mm_x as usize;
            let src_row = (ty as usize) * (mm_w as usize);
            for tx in 0..mm_w as usize {
                // Slightly lighten minimap outside viewport so the active box pops.
                let v = tone_lut[tr[src_row + tx] as usize];
                buf.pixels[dst_row + tx] = v.saturating_add(28).min(250);
            }
        }
        buf.dither_4bit_rect(mm_x, mm_y, mm_w, mm_h);

        // Compute active viewport rectangle inside the minimap.
        let vx = mm_x + ((src_x as f32 / gw as f32) * mm_w as f32).round() as u32;
        let vy = mm_y + ((src_y as f32 / gh as f32) * mm_h as f32).round() as u32;
        let vw = ((copy_w as f32 / gw as f32) * mm_w as f32)
            .round()
            .clamp(12.0, mm_w as f32) as u32;
        let vh = ((copy_h as f32 / gh as f32) * mm_h as f32)
            .round()
            .clamp(12.0, mm_h as f32) as u32;
        let vx = vx.min(mm_x + mm_w.saturating_sub(vw));
        let vy = vy.min(mm_y + mm_h.saturating_sub(vh));

        // High-contrast double stroke: 2px black outer + 1px white inner viewport indicator.
        stroke_rect_raw(buf, vx, vy, vw, vh, 2, 0);
        if vw > 6 && vh > 6 {
            stroke_rect_raw(buf, vx + 2, vy + 2, vw - 4, vh - 4, 1, 255);
        }

        Some(Rect {
            x: mm_x,
            y: mm_y,
            w: mm_w,
            h: mm_h,
        })
    } else {
        None
    };

    Ok(ImageViewport {
        clamped_pan_x,
        clamped_pan_y,
        max_pan_x,
        max_pan_y,
        image_rect: Rect {
            x: dst_x,
            y: dst_y,
            w: copy_w,
            h: copy_h,
        },
        minimap_rect,
    })
}

fn fill_rect_raw(buf: &mut GrayBuffer, x: u32, y: u32, w: u32, h: u32, gray: u8) {
    let x1 = (x + w).min(buf.width);
    let y1 = (y + h).min(buf.height);
    let stride = buf.width as usize;
    for py in y..y1 {
        let row = py as usize * stride;
        for px in x..x1 {
            buf.pixels[row + px as usize] = gray;
        }
    }
}

fn stroke_rect_raw(buf: &mut GrayBuffer, x: u32, y: u32, w: u32, h: u32, t: u32, gray: u8) {
    if w == 0 || h == 0 || t == 0 {
        return;
    }
    fill_rect_raw(buf, x, y, w, t.min(h), gray);
    fill_rect_raw(buf, x, y + h.saturating_sub(t), w, t.min(h), gray);
    fill_rect_raw(buf, x, y, t.min(w), h, gray);
    fill_rect_raw(buf, x + w.saturating_sub(t), y, t.min(w), h, gray);
}

/// Perceptual Carta e-ink print tone LUT:
/// - Gentle 1%..99% dynamic range stretch (blended 70% so dark/light moods stay faithful)
/// - Slight shadow/midtone lift (gamma 0.92) so dark covers don't crush to muddy gray on e-ink
/// - Mild archival S-curve for crisp 16-level tonal separation.
fn build_carta_cover_lut(raw: &[u8]) -> [u8; 256] {
    let mut hist = [0u32; 256];
    for &p in raw {
        hist[p as usize] += 1;
    }
    let total = raw.len().max(1) as u32;
    let lo_target = (total / 100).max(1);
    let hi_target = total.saturating_sub(lo_target);

    let mut acc = 0u32;
    let mut lo = 0u8;
    let mut hi = 255u8;
    let mut found_lo = false;
    for (i, &count) in hist.iter().enumerate() {
        acc += count;
        if !found_lo && acc >= lo_target {
            lo = i as u8;
            found_lo = true;
        }
        if acc >= hi_target {
            hi = i as u8;
            break;
        }
    }
    if hi <= lo.saturating_add(24) {
        lo = 0;
        hi = 255;
    }
    let range = (hi as f32 - lo as f32).max(1.0);

    let mut lut = [0u8; 256];
    for i in 0..256usize {
        let orig = i as f32 / 255.0;
        let stretched = ((i as f32 - lo as f32) / range).clamp(0.0, 1.0);
        let blended = orig * 0.30 + stretched * 0.70;
        // Subtle midtone lift for 12:1 Carta reflectance
        let lifted = blended.powf(0.92);
        // Gentle archival S-curve
        let s = lifted * lifted * (3.0 - 2.0 * lifted);
        let out = (lifted * 0.75 + s * 0.25).clamp(0.0, 1.0);
        lut[i] = (out * 255.0).round() as u8;
    }
    lut[0] = 0;
    lut[255] = 255;
    lut
}

/// Render a clean, minimalist editorial sleep screen when a book has no cover image.
pub fn render_fallback_sleep(title: &str, author: &str, buf: &mut GrayBuffer) {
    let w = buf.width;
    let h = buf.height;
    if w == 0 || h == 0 {
        return;
    }

    // Soft off-white paper canvas.
    buf.fill(246);

    // Outer & inner editorial frame.
    let pad = (w.min(h) / 14).max(20);
    draw_rect_outline(buf, pad, pad, w.saturating_sub(pad * 2), h.saturating_sub(pad * 2), 3, 40);
    let inner_pad = pad + 10;
    draw_rect_outline(
        buf,
        inner_pad,
        inner_pad,
        w.saturating_sub(inner_pad * 2),
        h.saturating_sub(inner_pad * 2),
        1,
        110,
    );

    // Decorative top & bottom rules around the centered title block.
    let center_y = h / 2;
    let rule_w = (w / 4).max(80);
    let rule_x = (w.saturating_sub(rule_w)) / 2;

    let display_title = if title.trim().is_empty() {
        "UNTITLED"
    } else {
        title.trim()
    };
    let display_author = author.trim();

    let title_scale = ((w / 180).clamp(2, 6)) as u32;
    let author_scale = (title_scale.saturating_sub(2)).max(2);
    let footer_scale = 2u32;

    let max_text_w = w.saturating_sub(inner_pad * 2 + 48);
    let title_lines = wrap_text(display_title, max_text_w, title_scale);
    let line_step = (7 + 4) * title_scale;
    let total_title_h = (title_lines.len() as u32) * line_step;

    let title_start_y = center_y.saturating_sub(total_title_h / 2 + 32);

    // Top ornament rule.
    draw_hline(buf, rule_x, title_start_y.saturating_sub(36), rule_w, 2, 64);

    // Centered title lines.
    for (idx, line) in title_lines.iter().enumerate() {
        let y = title_start_y + (idx as u32) * line_step;
        draw_text_centered(buf, line, w / 2, y, title_scale, 20);
    }

    // Divider rule below title.
    let divider_y = title_start_y + total_title_h + 24;
    draw_hline(buf, rule_x, divider_y, rule_w, 2, 64);

    // Centered author line(s).
    if !display_author.is_empty() {
        let author_lines = wrap_text(display_author, max_text_w, author_scale);
        let author_step = (7 + 4) * author_scale;
        let author_start_y = divider_y + 28;
        for (idx, line) in author_lines.iter().enumerate() {
            let y = author_start_y + (idx as u32) * author_step;
            draw_text_centered(buf, line, w / 2, y, author_scale, 80);
        }
    }

    // Minimalist footer label.
    let footer_y = h.saturating_sub(inner_pad + 42);
    draw_text_centered(buf, "INKWELL  -  SLEEPING", w / 2, footer_y, footer_scale, 128);
}

fn draw_hline(buf: &mut GrayBuffer, x: u32, y: u32, len: u32, thickness: u32, color: u8) {
    for dy in 0..thickness {
        for dx in 0..len {
            buf.set_pixel(x.saturating_add(dx), y.saturating_add(dy), color);
        }
    }
}

fn draw_rect_outline(
    buf: &mut GrayBuffer,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
    thickness: u32,
    color: u8,
) {
    if w == 0 || h == 0 || thickness == 0 {
        return;
    }
    // Top & bottom
    draw_hline(buf, x, y, w, thickness, color);
    draw_hline(buf, x, y.saturating_add(h.saturating_sub(thickness)), w, thickness, color);
    // Left & right
    for dy in 0..h {
        for t in 0..thickness {
            buf.set_pixel(x.saturating_add(t), y.saturating_add(dy), color);
            buf.set_pixel(
                x.saturating_add(w.saturating_sub(thickness)).saturating_add(t),
                y.saturating_add(dy),
                color,
            );
        }
    }
}

fn wrap_text(text: &str, max_width_px: u32, scale: u32) -> Vec<String> {
    let char_adv = 6 * scale;
    let max_chars = (max_width_px / char_adv.max(1)).max(8) as usize;
    let mut lines = Vec::new();
    let mut current = String::new();

    for word in text.split_whitespace() {
        if current.is_empty() {
            if word.chars().count() > max_chars {
                current.push_str(&word.chars().take(max_chars).collect::<String>());
            } else {
                current.push_str(word);
            }
        } else if current.chars().count() + 1 + word.chars().count() <= max_chars {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(current);
            current = word.chars().take(max_chars).collect();
        }
        if lines.len() >= 4 {
            break;
        }
    }
    if !current.is_empty() && lines.len() < 5 {
        lines.push(current);
    }
    lines
}

fn draw_text_centered(buf: &mut GrayBuffer, text: &str, center_x: u32, y: u32, scale: u32, color: u8) {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() {
        return;
    }
    let char_adv = 6 * scale;
    let total_w = (chars.len() as u32) * char_adv - scale;
    let start_x = center_x.saturating_sub(total_w / 2);

    for (i, ch) in chars.iter().enumerate() {
        let gx = start_x + (i as u32) * char_adv;
        draw_glyph_5x7(buf, *ch, gx, y, scale, color);
    }
}

fn draw_glyph_5x7(buf: &mut GrayBuffer, ch: char, x: u32, y: u32, scale: u32, color: u8) {
    let rows = glyph_5x7(ch.to_ascii_uppercase());
    for (row_idx, &bits) in rows.iter().enumerate() {
        for col_idx in 0..5u32 {
            if (bits >> (4 - col_idx)) & 1 != 0 {
                for sy in 0..scale {
                    for sx in 0..scale {
                        buf.set_pixel(
                            x + col_idx * scale + sx,
                            y + (row_idx as u32) * scale + sy,
                            color,
                        );
                    }
                }
            }
        }
    }
}

/// Minimal 5×7 bitmap glyph table for ASCII uppercase letters, digits, and basic punctuation.
fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        'A' => [0x0E, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'B' => [0x1E, 0x11, 0x11, 0x1E, 0x11, 0x11, 0x1E],
        'C' => [0x0E, 0x11, 0x10, 0x10, 0x10, 0x11, 0x0E],
        'D' => [0x1C, 0x12, 0x11, 0x11, 0x11, 0x12, 0x1C],
        'E' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x1F],
        'F' => [0x1F, 0x10, 0x10, 0x1E, 0x10, 0x10, 0x10],
        'G' => [0x0E, 0x11, 0x10, 0x17, 0x11, 0x11, 0x0F],
        'H' => [0x11, 0x11, 0x11, 0x1F, 0x11, 0x11, 0x11],
        'I' => [0x0E, 0x04, 0x04, 0x04, 0x04, 0x04, 0x0E],
        'J' => [0x07, 0x02, 0x02, 0x02, 0x12, 0x12, 0x0C],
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
        '0' => [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E],
        '1' => [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E],
        '2' => [0x0E, 0x11, 0x01, 0x02, 0x04, 0x08, 0x1F],
        '3' => [0x1E, 0x01, 0x01, 0x0E, 0x01, 0x01, 0x1E],
        '4' => [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02],
        '5' => [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E],
        '6' => [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E],
        '7' => [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08],
        '8' => [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E],
        '9' => [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C],
        '-' | '\u{2013}' | '\u{2014}' => [0x00, 0x00, 0x00, 0x1F, 0x00, 0x00, 0x00],
        '.' => [0x00, 0x00, 0x00, 0x00, 0x00, 0x0C, 0x0C],
        ',' => [0x00, 0x00, 0x00, 0x00, 0x04, 0x04, 0x08],
        ':' => [0x00, 0x0C, 0x0C, 0x00, 0x0C, 0x0C, 0x00],
        '\'' | '\u{2019}' => [0x04, 0x04, 0x08, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x04, 0x04, 0x04, 0x04, 0x04, 0x00, 0x04],
        '?' => [0x0E, 0x11, 0x01, 0x06, 0x04, 0x00, 0x04],
        '&' => [0x0C, 0x12, 0x14, 0x08, 0x15, 0x12, 0x0D],
        '/' => [0x01, 0x01, 0x02, 0x04, 0x08, 0x10, 0x10],
        '(' => [0x02, 0x04, 0x08, 0x08, 0x08, 0x04, 0x02],
        ')' => [0x08, 0x04, 0x02, 0x02, 0x02, 0x04, 0x08],
        _ => [0x00; 7],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Luma, GrayImage};
    use std::io::Cursor;

    fn make_test_png(w: u32, h: u32) -> Vec<u8> {
        let mut img = GrayImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                let v = (((x * 255) / w.max(1) + (y * 255) / h.max(1)) / 2) as u8;
                img.put_pixel(x, y, Luma([v]));
            }
        }
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn render_image_zoomed_1x_and_2x_with_clamped_pan() {
        let png = make_test_png(120, 80);
        let mut buf = GrayBuffer::new(100, 140, 255);

        render_image_zoomed(&png, &mut buf, false, 0, 0).expect("1x render should succeed");
        for &p in &buf.pixels {
            assert_eq!(p % 17, 0, "expected 4-bit dithered pixel, got {p}");
        }

        // 2x zoom with extreme pan offsets must clamp cleanly without panicking.
        render_image_zoomed(&png, &mut buf, true, 10_000, -10_000).expect("2x pan should clamp");
        for &p in &buf.pixels {
            assert_eq!(p % 17, 0, "expected 4-bit dithered pixel, got {p}");
        }
    }
}
