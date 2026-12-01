//! Full-screen book cover sleep screen renderer and minimalist fallback sleep screen.

use anyhow::{Context, Result};
use image::imageops::FilterType;
use inkwell_core::GrayBuffer;

/// Decode JPEG/PNG (or other enabled `image` formats) cover bytes, scale to aspect-fill
/// `buf.width x buf.height` (center-cropped with Lanczos3), convert to 8-bit grayscale,
/// and write edge-to-edge into `buf`.
pub fn render_cover_fullscreen(cover_bytes: &[u8], buf: &mut GrayBuffer) -> Result<()> {
    if buf.width == 0 || buf.height == 0 {
        return Ok(());
    }

    let img = image::load_from_memory(cover_bytes)
        .context("failed to decode book cover image bytes")?;

    let filled = img.resize_to_fill(buf.width, buf.height, FilterType::Lanczos3);
    let gray = filled.to_luma8();

    let expected_len = (buf.width as usize) * (buf.height as usize);
    if buf.pixels.len() != expected_len {
        buf.pixels.resize(expected_len, 255);
    }

    let src = gray.as_raw();
    let copy_len = expected_len.min(src.len());
    buf.pixels[..copy_len].copy_from_slice(&src[..copy_len]);
    buf.dither_4bit_rect(0, 0, buf.width, buf.height);
    Ok(())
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
