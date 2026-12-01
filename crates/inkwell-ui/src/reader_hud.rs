//! Minimalist Reader Chrome: subtle reading footer, toggled HUD top/bottom bars, and Sleep Cover.

use crate::draw::{
    draw_cover_image, draw_hline, draw_slider, draw_ui_text, draw_ui_text_centered,
    draw_ui_text_right, fill_rect, fill_rounded_rect, stroke_rect, stroke_rounded_rect,
    wrap_ui_text, UiFont,
};
use inkwell_core::GrayBuffer;

const TOP_BAR_H: i32 = 98;
const BOTTOM_HUD_H: i32 = 152;
const PAD_X: i32 = 44;

#[derive(Debug, Clone)]
pub struct ReaderHudState {
    pub book_title: String,
    pub chapter_title: String,
    pub chapter_index: usize,
    pub chapter_count: usize,
    pub page_in_chapter: usize,
    pub pages_in_chapter: usize,
    pub book_percent: u8,
    pub battery_percent: u8,
    pub hud_visible: bool,
    pub dark_mode: bool,
}

impl Default for ReaderHudState {
    fn default() -> Self {
        Self {
            book_title: String::new(),
            chapter_title: String::new(),
            chapter_index: 0,
            chapter_count: 1,
            page_in_chapter: 0,
            pages_in_chapter: 1,
            book_percent: 0,
            battery_percent: 100,
            hud_visible: false,
            dark_mode: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudAction {
    BackToLibrary,
    ToggleDarkMode,
    ShowSleepCover,
    OpenSettings,
    PrevChapter,
    NextChapter,
    ScrubPage(usize),
    DismissHud,
}

#[derive(Debug, Clone, Copy)]
struct HudLayout {
    back_btn: (i32, i32, i32, i32),
    dark_btn: (i32, i32, i32, i32),
    cover_btn: (i32, i32, i32, i32),
    aa_btn: (i32, i32, i32, i32),
    prev_ch_btn: (i32, i32, i32, i32),
    next_ch_btn: (i32, i32, i32, i32),
    scrubber_x: i32,
    scrubber_y: i32,
    scrubber_w: i32,
    bottom_top: i32,
}

fn compute_layout(width: u32, height: u32) -> HudLayout {
    let w = width as i32;
    let h = height as i32;
    let btn_h = 46;
    let btn_y = (TOP_BAR_H - btn_h) / 2;

    let back_btn = (PAD_X, btn_y, 152, btn_h);
    let aa_w = 88;
    let cover_w = 110;
    let dark_w = 100;
    let gap = 12;

    let aa_btn = (w - PAD_X - aa_w, btn_y, aa_w, btn_h);
    let cover_btn = (aa_btn.0 - gap - cover_w, btn_y, cover_w, btn_h);
    let dark_btn = (cover_btn.0 - gap - dark_w, btn_y, dark_w, btn_h);

    let bottom_top = h - BOTTOM_HUD_H;
    let nav_w = 138;
    let nav_h = 44;
    let nav_y = bottom_top + 82;
    let prev_ch_btn = (PAD_X, nav_y, nav_w, nav_h);
    let next_ch_btn = (w - PAD_X - nav_w, nav_y, nav_w, nav_h);

    let scrubber_x = prev_ch_btn.0 + prev_ch_btn.2 + 28;
    let scrubber_w = (next_ch_btn.0 - 28 - scrubber_x).max(80);
    let scrubber_y = nav_y + nav_h / 2;

    HudLayout {
        back_btn,
        dark_btn,
        cover_btn,
        aa_btn,
        prev_ch_btn,
        next_ch_btn,
        scrubber_x,
        scrubber_y,
        scrubber_w,
        bottom_top,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Render the always-on minimalist reading footer (chapter title on left, page/percent on right,
/// and ultra-thin 2px progress line at the very bottom).
pub fn render_status_bar(buf: &mut GrayBuffer, state: &ReaderHudState, font: Option<&UiFont>) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let text_y = h - 46;
    let margin = 56;

    let pages = state.pages_in_chapter.max(1);
    let page_num = (state.page_in_chapter + 1).min(pages);
    let right_label = format!("Page {} of {} · {}%", page_num, pages, state.book_percent);
    let right_w = crate::draw::measure_ui_text(font, &right_label, 19.0);

    let left_max = (w - 2 * margin - right_w - 24).max(80);
    draw_ui_text(
        buf,
        font,
        &state.chapter_title,
        margin,
        text_y,
        19.0,
        110,
        Some(left_max),
    );
    draw_ui_text_right(
        buf,
        font,
        &right_label,
        w - margin,
        text_y,
        19.0,
        110,
        None,
    );

    // Thin 2px progress line at the very bottom
    let prog_y = h - 4;
    fill_rect(buf, 0, prog_y, w, 2, 224);
    let filled_w = ((w as f32) * (state.book_percent.min(100) as f32) / 100.0).round() as i32;
    if filled_w > 0 {
        fill_rect(buf, 0, prog_y, filled_w, 2, 48);
    }
}

/// Render the full interactive Reader HUD (top navigation bar + bottom chapter scrubber)
/// when `state.hud_visible` is `true`, otherwise renders just the subtle status bar.
pub fn render_reader_hud(buf: &mut GrayBuffer, state: &ReaderHudState, font: Option<&UiFont>) {
    if !state.hud_visible {
        render_status_bar(buf, state, font);
        return;
    }

    let w = buf.width as i32;
    let layout = compute_layout(buf.width, buf.height);

    // --- Top bar ---
    fill_rect(buf, 0, 0, w, TOP_BAR_H, 255);
    draw_hline(buf, 0, TOP_BAR_H - 1, w, 2, 185);

    // Back to Library button
    draw_pill_button(buf, layout.back_btn, "<- Library", false, font);

    // Centered book title (clamped between Library and Dark button)
    let title_left = layout.back_btn.0 + layout.back_btn.2 + 16;
    let title_right = layout.dark_btn.0 - 16;
    let title_w = (title_right - title_left).max(40);
    draw_ui_text_centered(
        buf,
        font,
        &state.book_title,
        title_left + title_w / 2,
        35,
        22.0,
        24,
        Some(title_w),
    );

    // Right action buttons: Dark Mode, Sleep Cover, Aa
    draw_pill_button(
        buf,
        layout.dark_btn,
        if state.dark_mode { "Light" } else { "Dark" },
        state.dark_mode,
        font,
    );
    draw_pill_button(buf, layout.cover_btn, "Cover", false, font);
    draw_pill_button(buf, layout.aa_btn, "Aa", false, font);

    // --- Bottom scrubber bar ---
    fill_rect(buf, 0, layout.bottom_top, w, BOTTOM_HUD_H, 255);
    draw_hline(buf, 0, layout.bottom_top, w, 2, 185);

    let pages = state.pages_in_chapter.max(1);
    let page_num = (state.page_in_chapter + 1).min(pages);
    let chapters = state.chapter_count.max(1);
    let ch_num = (state.chapter_index + 1).min(chapters);

    let meta_right = format!(
        "Ch {}/{} · Page {}/{} · {}% · {}% bat",
        ch_num, chapters, page_num, pages, state.book_percent, state.battery_percent
    );
    let meta_right_w = crate::draw::measure_ui_text(font, &meta_right, 19.0);
    let ch_max_w = (w - 2 * PAD_X - meta_right_w - 20).max(80);

    draw_ui_text(
        buf,
        font,
        &state.chapter_title,
        PAD_X,
        layout.bottom_top + 26,
        21.0,
        24,
        Some(ch_max_w),
    );
    draw_ui_text_right(
        buf,
        font,
        &meta_right,
        w - PAD_X,
        layout.bottom_top + 27,
        19.0,
        95,
        None,
    );

    draw_pill_button(buf, layout.prev_ch_btn, "< Prev Ch", false, font);
    draw_pill_button(buf, layout.next_ch_btn, "Next Ch >", false, font);

    let max_idx = (pages - 1).min(255) as u8;
    let cur_idx = state.page_in_chapter.min(pages - 1).min(255) as u8;
    draw_slider(
        buf,
        layout.scrubber_x,
        layout.scrubber_y,
        layout.scrubber_w,
        cur_idx,
        max_idx.max(1),
    );
}

fn draw_pill_button(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let r = (h as f32) * 0.5;
    if active {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 24);
        draw_ui_text_centered(buf, font, label, x + w / 2, y + 11, 20.0, 255, Some(w - 16));
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 246);
        stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 1.5, 145);
        draw_ui_text_centered(buf, font, label, x + w / 2, y + 11, 20.0, 22, Some(w - 16));
    }
}

/// Hit-test a tap at `(x, y)` while the Reader HUD is visible.
pub fn hit_test(
    width: u32,
    height: u32,
    state: &ReaderHudState,
    x: u32,
    y: u32,
) -> Option<HudAction> {
    if !state.hud_visible {
        return None;
    }
    let layout = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if in_rect(layout.back_btn, ix, iy) {
        return Some(HudAction::BackToLibrary);
    }
    if in_rect(layout.dark_btn, ix, iy) {
        return Some(HudAction::ToggleDarkMode);
    }
    if in_rect(layout.cover_btn, ix, iy) {
        return Some(HudAction::ShowSleepCover);
    }
    if in_rect(layout.aa_btn, ix, iy) {
        return Some(HudAction::OpenSettings);
    }
    if in_rect(layout.prev_ch_btn, ix, iy) {
        return Some(HudAction::PrevChapter);
    }
    if in_rect(layout.next_ch_btn, ix, iy) {
        return Some(HudAction::NextChapter);
    }

    // Scrubber hit box (generous vertical touch target)
    if ix >= layout.scrubber_x - 16
        && ix <= layout.scrubber_x + layout.scrubber_w + 16
        && (iy - layout.scrubber_y).abs() <= 32
    {
        let pages = state.pages_in_chapter.max(1);
        let frac = ((ix - layout.scrubber_x) as f32 / (layout.scrubber_w as f32)).clamp(0.0, 1.0);
        let target = (frac * ((pages - 1) as f32)).round() as usize;
        return Some(HudAction::ScrubPage(target));
    }

    // Tapping inside the reading area between top and bottom bars dismisses HUD
    if iy > TOP_BAR_H && iy < layout.bottom_top {
        return Some(HudAction::DismissHud);
    }

    None
}

/// Render a full-screen 0.74 Sleep Cover (like Kindle's "Display Cover" lock screen).
pub fn render_sleep_cover(
    buf: &mut GrayBuffer,
    cover_bytes: Option<&[u8]>,
    title: &str,
    author: &str,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    buf.fill(255);

    let drew = cover_bytes
        .map(|b| draw_cover_image(buf, b, 0, 0, w, h))
        .unwrap_or(false);

    if !drew {
        // Minimalist full-screen typographic cover fallback
        fill_rect(buf, 0, 0, w, h, 245);
        stroke_rect(buf, 48, 48, w - 96, h - 96, 2, 140);
        stroke_rect(buf, 62, 62, w - 124, h - 124, 1, 195);

        let lines = wrap_ui_text(font, title, 48.0, w - 180, 4);
        let mut ty = h / 2 - ((lines.len() as i32) * 60) / 2 - 40;
        for line in &lines {
            draw_ui_text_centered(buf, font, line, w / 2, ty, 48.0, 20, Some(w - 160));
            ty += 60;
        }
        draw_hline(buf, w / 2 - 70, ty + 20, 140, 2, 110);
        draw_ui_text_centered(buf, font, author, w / 2, ty + 48, 28.0, 80, Some(w - 160));
    }

    // Subtle bottom wake pill
    let pill_w = 340;
    let pill_h = 44;
    let pill_x = (w - pill_w) / 2;
    let pill_y = h - 76;
    fill_rounded_rect(
        buf,
        pill_x as f32,
        pill_y as f32,
        pill_w as f32,
        pill_h as f32,
        22.0,
        252,
    );
    stroke_rounded_rect(
        buf,
        pill_x as f32,
        pill_y as f32,
        pill_w as f32,
        pill_h as f32,
        22.0,
        1.5,
        80,
    );
    draw_ui_text_centered(
        buf,
        font,
        "Tap or press any key to wake",
        w / 2,
        pill_y + 11,
        20.0,
        24,
        Some(pill_w - 24),
    );
}
