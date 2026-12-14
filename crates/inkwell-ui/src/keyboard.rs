//! Modern Paper E-Ink on-screen QWERTY keyboard overlay (iOS / reMarkable aesthetic).

use crate::draw::{
    clamp_rect, draw_search_icon, draw_ui_text, draw_ui_text_right, fill_rounded_rect,
    stroke_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

const SHEET_H: i32 = 524;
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
    let l = compute_layout(buf.width, buf.height);

    // Pure-white E-Ink keyboard deck with crisp 2px solid black top rule (zero shadows)
    crate::theme::draw_sheet_frame(buf, l.top);

    // Crisp 2px black-bordered search input field
    let (ix, iy, iw, ih) = l.input_pill;
    let ir = crate::theme::RADIUS_BTN;
    fill_rounded_rect(buf, ix as f32, iy as f32, iw as f32, ih as f32, ir, crate::theme::BG);
    stroke_rounded_rect(buf, ix as f32, iy as f32, iw as f32, ih as f32, ir, crate::theme::BORDER_W, crate::theme::BORDER);
    draw_search_icon(buf, (ix + 26) as f32, (iy + ih / 2) as f32, 9.5, crate::theme::INK);

    let display_q = if query.is_empty() {
        "Title, author, or series...".to_string()
    } else {
        format!("{}_", query)
    };
    let q_ink = if query.is_empty() { crate::theme::INK_MUTED } else { crate::theme::INK };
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
        crate::theme::INK_MUTED,
        None,
    );

    // Clear & Done buttons
    crate::theme::draw_button(buf, l.clear_btn, "Clear", 22.0, false, true, font);
    crate::theme::draw_button(buf, l.done_btn, "Done", 22.0, true, true, font);

    // High-contrast flat E-Ink keycaps (2px solid black borders on pure white; solid black for Search)
    for &((kx, ky, kw, kh), _, label, solid) in &l.keys {
        let fsz = if solid { 26.0 } else { 29.0 };
        crate::theme::draw_button(buf, (kx, ky, kw, kh), label, fsz, solid, true, font);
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
