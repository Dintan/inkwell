//! Modern Paper E-Ink on-screen QWERTY keyboard overlay (iOS / reMarkable aesthetic).

use crate::draw::{
    clamp_rect, draw_search_icon, draw_ui_text, draw_ui_text_centered, draw_ui_text_right,
    fill_rounded_rect, fill_top_rounded_rect, stroke_rounded_rect, stroke_top_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

const SHEET_H: i32 = 524;
const SHEET_RADIUS: f32 = 24.0;
const HEADER_H: i32 = 96;
const PAD_X: i32 = 20;
const KEY_GAP: i32 = 10;

const ROW1: &[char] = &['Q', 'W', 'E', 'R', 'T', 'Y', 'U', 'I', 'O', 'P'];
const ROW2: &[char] = &['A', 'S', 'D', 'F', 'G', 'H', 'J', 'K', 'L'];
const ROW3: &[char] = &['Z', 'X', 'C', 'V', 'B', 'N', 'M'];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardAction {
    Char(char),
    Backspace,
    Clear,
    Close,
}

#[derive(Debug, Clone)]
struct KeyboardLayout {
    top: i32,
    input_pill: (i32, i32, i32, i32),
    clear_btn: (i32, i32, i32, i32),
    done_btn: (i32, i32, i32, i32),
    keys: Vec<((i32, i32, i32, i32), KeyboardAction, &'static str, bool)>,
}

fn compute_layout(width: u32, height: u32) -> KeyboardLayout {
    let w = width as i32;
    let h = height as i32;
    let top = (h - SHEET_H).max(40);
    let header_y = top + 24;
    let pill_h = 62;

    let done_w = 128;
    let clear_w = 100;
    let done_btn = (w - PAD_X - done_w, header_y, done_w, pill_h);
    let clear_btn = (done_btn.0 - 10 - clear_w, header_y, clear_w, pill_h);
    let input_pill = (PAD_X, header_y, (clear_btn.0 - 10 - PAD_X).max(200), pill_h);

    let keys_top = top + HEADER_H + 14;
    let keys_h = (h - keys_top - 20).max(260);
    let row_h = (keys_h - 3 * KEY_GAP) / 4;
    let avail_w = w - 2 * PAD_X;

    let mut keys: Vec<((i32, i32, i32, i32), KeyboardAction, &'static str, bool)> =
        Vec::with_capacity(32);

    let r1_y = keys_top;
    let k1_w = (avail_w - (ROW1.len() as i32 - 1) * KEY_GAP) / ROW1.len() as i32;
    for (i, &ch) in ROW1.iter().enumerate() {
        let x = PAD_X + (i as i32) * (k1_w + KEY_GAP);
        keys.push(((x, r1_y, k1_w, row_h), KeyboardAction::Char(ch), char_label(ch), false));
    }

    let r2_y = r1_y + row_h + KEY_GAP;
    let r2_total_w = (ROW2.len() as i32) * k1_w + (ROW2.len() as i32 - 1) * KEY_GAP;
    let r2_start_x = (w - r2_total_w) / 2;
    for (i, &ch) in ROW2.iter().enumerate() {
        let x = r2_start_x + (i as i32) * (k1_w + KEY_GAP);
        keys.push(((x, r2_y, k1_w, row_h), KeyboardAction::Char(ch), char_label(ch), false));
    }

    let r3_y = r2_y + row_h + KEY_GAP;
    let del_w = (k1_w * 2 + KEY_GAP).min(avail_w - 7 * (k1_w + KEY_GAP));
    let r3_total_w = 7 * k1_w + 7 * KEY_GAP + del_w;
    let r3_start_x = (w - r3_total_w) / 2;
    for (i, &ch) in ROW3.iter().enumerate() {
        let x = r3_start_x + (i as i32) * (k1_w + KEY_GAP);
        keys.push(((x, r3_y, k1_w, row_h), KeyboardAction::Char(ch), char_label(ch), false));
    }
    let del_x = r3_start_x + 7 * (k1_w + KEY_GAP);
    keys.push(((del_x, r3_y, del_w, row_h), KeyboardAction::Backspace, "Del", false));

    let r4_y = r3_y + row_h + KEY_GAP;
    let search_w = 240;
    let space_w = avail_w - search_w - KEY_GAP;
    keys.push(((PAD_X, r4_y, space_w, row_h), KeyboardAction::Char(' '), "space", false));
    keys.push(((PAD_X + space_w + KEY_GAP, r4_y, search_w, row_h), KeyboardAction::Close, "Search", true));

    KeyboardLayout {
        top,
        input_pill,
        clear_btn,
        done_btn,
        keys,
    }
}

fn char_label(ch: char) -> &'static str {
    match ch {
        'Q' => "Q", 'W' => "W", 'E' => "E", 'R' => "R", 'T' => "T",
        'Y' => "Y", 'U' => "U", 'I' => "I", 'O' => "O", 'P' => "P",
        'A' => "A", 'S' => "S", 'D' => "D", 'F' => "F", 'G' => "G",
        'H' => "H", 'J' => "J", 'K' => "K", 'L' => "L",
        'Z' => "Z", 'X' => "X", 'C' => "C", 'V' => "V", 'B' => "B",
        'N' => "N", 'M' => "M", _ => "?",
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Render the modern rounded on-screen search keyboard sheet over `buf`.
pub fn render_keyboard(
    buf: &mut GrayBuffer,
    query: &str,
    match_count: usize,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let l = compute_layout(buf.width, buf.height);

    // Subtle mist-paper keyboard deck with top-rounded corners
    fill_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 244);
    stroke_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 1.5, 184);

    // Architectural search input field
    let (ix, iy, iw, ih) = l.input_pill;
    let ir = 10.0;
    fill_rounded_rect(buf, ix as f32, iy as f32, iw as f32, ih as f32, ir, 255);
    stroke_rounded_rect(buf, ix as f32, iy as f32, iw as f32, ih as f32, ir, 1.2, 200);
    draw_search_icon(buf, (ix + 26) as f32, (iy + ih / 2) as f32, 9.5, 90);

    let display_q = if query.is_empty() {
        "Title, author, or series...".to_string()
    } else {
        format!("{}_", query)
    };
    let q_ink = if query.is_empty() { 130 } else { 14 };
    draw_ui_text(
        buf,
        font,
        &display_q,
        ix + 50,
        iy + (ih - 23) / 2,
        23.0,
        q_ink,
        Some((iw - 170).max(120)),
    );
    draw_ui_text_right(
        buf,
        font,
        &format!("{}", match_count),
        ix + iw - 20,
        iy + (ih - 20) / 2,
        20.0,
        105,
        None,
    );

    // Clear architectural button
    let (cx, cy, cw, ch) = l.clear_btn;
    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 10.0, 255);
    stroke_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 10.0, 1.2, 204);
    draw_ui_text_centered(buf, font, "Clear", cx + cw / 2, cy + (ch - 22) / 2, 22.0, 30, None);

    // Done architectural button (solid obsidian)
    let (dx, dy, dw, dh) = l.done_btn;
    fill_rounded_rect(buf, dx as f32, dy as f32, dw as f32, dh as f32, 10.0, 18);
    draw_ui_text_centered(buf, font, "Done", dx + dw / 2, dy + (dh - 22) / 2, 22.0, 255, None);

    // Crisp tactile white keycaps on mist-paper deck
    for &((kx, ky, kw, kh), _, label, solid) in &l.keys {
        if solid {
            fill_rounded_rect(buf, kx as f32, ky as f32, kw as f32, kh as f32, 10.0, 18);
            draw_ui_text_centered(buf, font, label, kx + kw / 2, ky + (kh - 26) / 2, 26.0, 255, None);
        } else {
            // Subtle tactile bottom bevel shadow
            fill_rounded_rect(buf, kx as f32, (ky + 2) as f32, kw as f32, kh as f32, 10.0, 214);
            fill_rounded_rect(buf, kx as f32, ky as f32, kw as f32, kh as f32, 10.0, 255);
            stroke_rounded_rect(buf, kx as f32, ky as f32, kw as f32, kh as f32, 10.0, 1.1, 208);
            draw_ui_text_centered(buf, font, label, kx + kw / 2, ky + (kh - 28) / 2, 29.0, 18, None);
        }
    }
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    x: u32,
    y: u32,
) -> Option<(KeyboardAction, Option<Rect>)> {
    let l = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.top {
        return Some((KeyboardAction::Close, None));
    }
    if in_rect(l.clear_btn, ix, iy) {
        return Some((
            KeyboardAction::Clear,
            clamp_rect(l.clear_btn, width, height),
        ));
    }
    if in_rect(l.done_btn, ix, iy) {
        return Some((
            KeyboardAction::Close,
            clamp_rect(l.done_btn, width, height),
        ));
    }

    for &(rect, action, _, _) in &l.keys {
        if in_rect(rect, ix, iy) {
            return Some((action, clamp_rect(rect, width, height)));
        }
    }

    None
}

/// Hit-test a tap `(x, y)` on the on-screen keyboard overlay.
pub fn hit_test(width: u32, height: u32, x: u32, y: u32) -> Option<KeyboardAction> {
    hit_test_with_rect(width, height, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped key or button on the keyboard overlay.
pub fn hit_rect(width: u32, height: u32, x: u32, y: u32) -> Option<Rect> {
    hit_test_with_rect(width, height, x, y).and_then(|(_, r)| r)
}
