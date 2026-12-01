//! Brutalist × Bauhaus Reader Chrome: subtle reading footer, exposed-grid HUD bars, and Sleep Cover.

use crate::draw::{
    draw_bauhaus_slider, draw_cover_image, draw_hline, draw_ui_text, draw_ui_text_centered,
    draw_ui_text_right, draw_vline, fill_rect, stroke_rect, wrap_ui_text, UiFont,
};
use inkwell_core::GrayBuffer;

const TOP_BAR_H: i32 = 76;
const BOTTOM_HUD_H: i32 = 148;
const PAD_X: i32 = 32;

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
    OpenToc,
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
    toc_btn: (i32, i32, i32, i32),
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
    let bar_h = TOP_BAR_H - 2;

    let back_btn = (0, 0, 184, bar_h);
    let aa_w = 92;
    let cover_w = 114;
    let dark_w = 110;
    let toc_w = 100;

    let aa_btn = (w - aa_w, 0, aa_w, bar_h);
    let cover_btn = (aa_btn.0 - cover_w, 0, cover_w, bar_h);
    let dark_btn = (cover_btn.0 - dark_w, 0, dark_w, bar_h);
    let toc_btn = (dark_btn.0 - toc_w, 0, toc_w, bar_h);

    let bottom_top = h - BOTTOM_HUD_H;
    let nav_w = 152;
    let nav_h = 48;
    let nav_y = bottom_top + 78;
    let prev_ch_btn = (PAD_X, nav_y, nav_w, nav_h);
    let next_ch_btn = (w - PAD_X - nav_w, nav_y, nav_w, nav_h);

    let scrubber_x = prev_ch_btn.0 + prev_ch_btn.2 + 24;
    let scrubber_w = (next_ch_btn.0 - 24 - scrubber_x).max(80);
    let scrubber_y = nav_y + nav_h / 2;

    HudLayout {
        back_btn,
        toc_btn,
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
/// and crisp 2px progress rule at the very bottom).
pub fn render_status_bar(buf: &mut GrayBuffer, state: &ReaderHudState, font: Option<&UiFont>) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let text_y = h - 44;
    let margin = 56;

    let pages = state.pages_in_chapter.max(1);
    let page_num = (state.page_in_chapter + 1).min(pages);
    let right_label = format!(
        "PG {:02}/{:02} · {:02}%",
        page_num, pages, state.book_percent
    );
    let right_w = crate::draw::measure_ui_text(font, &right_label, 18.0);

    let left_max = (w - 2 * margin - right_w - 24).max(80);
    draw_ui_text(
        buf,
        font,
        &state.chapter_title.to_uppercase(),
        margin,
        text_y,
        18.0,
        96,
        Some(left_max),
    );
    draw_ui_text_right(
        buf,
        font,
        &right_label,
        w - margin,
        text_y,
        18.0,
        96,
        None,
    );

    // Crisp 2px progress rule at the very bottom
    let prog_y = h - 4;
    fill_rect(buf, 0, prog_y, w, 2, 220);
    let filled_w = ((w as f32) * (state.book_percent.min(100) as f32) / 100.0).round() as i32;
    if filled_w > 0 {
        fill_rect(buf, 0, prog_y, filled_w, 2, 0);
    }
}

/// Render the full interactive Brutalist × Bauhaus Reader HUD (exposed-grid top bar + bottom scrubber)
/// when `state.hud_visible` is `true`, otherwise renders just the subtle status bar.
pub fn render_reader_hud(buf: &mut GrayBuffer, state: &ReaderHudState, font: Option<&UiFont>) {
    if !state.hud_visible {
        render_status_bar(buf, state, font);
        return;
    }

    let w = buf.width as i32;
    let layout = compute_layout(buf.width, buf.height);
    let bar_h = TOP_BAR_H - 2;
    let bar_text_y = (bar_h - 20) / 2;

    // --- Top exposed-grid bar (76px, 2px bottom border, 2px vertical hairlines) ---
    fill_rect(buf, 0, 0, w, TOP_BAR_H, 255);
    draw_hline(buf, 0, TOP_BAR_H - 2, w, 2, 0);

    // Left cell: < LIBRARY
    let (bx, _by, bw, _bh) = layout.back_btn;
    draw_ui_text_centered(
        buf,
        font,
        "< LIBRARY",
        bx + bw / 2,
        bar_text_y,
        20.0,
        0,
        Some(bw - 16),
    );
    draw_vline(buf, bx + bw, 0, bar_h, 2, 0);

    // Center cell: book title
    let title_left = bx + bw + 16;
    let title_right = layout.toc_btn.0 - 16;
    let title_w = (title_right - title_left).max(40);
    draw_ui_text_centered(
        buf,
        font,
        &state.book_title.to_uppercase(),
        title_left + title_w / 2,
        bar_text_y,
        20.0,
        0,
        Some(title_w),
    );

    // Right cells: TOC | DARK | COVER | Aa
    draw_bar_cell(buf, layout.toc_btn, "TOC", false, font);
    draw_bar_cell(
        buf,
        layout.dark_btn,
        if state.dark_mode { "LIGHT" } else { "DARK" },
        state.dark_mode,
        font,
    );
    draw_bar_cell(buf, layout.cover_btn, "COVER", false, font);
    draw_bar_cell(buf, layout.aa_btn, "Aa", false, font);

    // --- Bottom exposed-grid scrubber bar ---
    fill_rect(buf, 0, layout.bottom_top, w, BOTTOM_HUD_H, 255);
    draw_hline(buf, 0, layout.bottom_top, w, 2, 0);

    let pages = state.pages_in_chapter.max(1);
    let page_num = (state.page_in_chapter + 1).min(pages);
    let chapters = state.chapter_count.max(1);
    let ch_num = (state.chapter_index + 1).min(chapters);

    let meta_right = format!(
        "CH {:02}/{:02} · PG {:02}/{:02} · {:02}% · {}% BAT",
        ch_num, chapters, page_num, pages, state.book_percent, state.battery_percent
    );
    let meta_right_w = crate::draw::measure_ui_text(font, &meta_right, 18.0);
    let ch_max_w = (w - 2 * PAD_X - meta_right_w - 20).max(80);

    draw_ui_text(
        buf,
        font,
        &state.chapter_title.to_uppercase(),
        PAD_X,
        layout.bottom_top + 24,
        19.0,
        0,
        Some(ch_max_w),
    );
    draw_ui_text_right(
        buf,
        font,
        &meta_right,
        w - PAD_X,
        layout.bottom_top + 25,
        18.0,
        70,
        None,
    );

    draw_cell_button(buf, layout.prev_ch_btn, "< PREV CH", false, font);
    draw_cell_button(buf, layout.next_ch_btn, "NEXT CH >", false, font);

    let max_idx = (pages - 1).min(255) as u8;
    let cur_idx = state.page_in_chapter.min(pages - 1).min(255) as u8;
    draw_bauhaus_slider(
        buf,
        layout.scrubber_x,
        layout.scrubber_y,
        layout.scrubber_w,
        20,
        cur_idx,
        max_idx.max(1),
    );
}

fn draw_bar_cell(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - 20) / 2;
    if active {
        fill_rect(buf, x, y, w, h, 0);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 20.0, 255, Some(w - 12));
    } else {
        fill_rect(buf, x, y, w, h, 255);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 20.0, 0, Some(w - 12));
    }
    draw_vline(buf, x, y, h, 2, 0);
}

fn draw_cell_button(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - 19) / 2;
    if active {
        fill_rect(buf, x, y, w, h, 0);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 19.0, 255, Some(w - 14));
    } else {
        fill_rect(buf, x, y, w, h, 255);
        stroke_rect(buf, x, y, w, h, 2, 0);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 19.0, 0, Some(w - 14));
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
    if in_rect(layout.toc_btn, ix, iy) {
        return Some(HudAction::OpenToc);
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
        // Bauhaus full-screen typographic cover fallback (0px corners, 2px borders)
        fill_rect(buf, 0, 0, w, h, 255);
        stroke_rect(buf, 44, 44, w - 88, h - 88, 3, 0);
        stroke_rect(buf, 58, 58, w - 116, h - 116, 2, 0);

        let lines = wrap_ui_text(font, &title.to_uppercase(), 44.0, w - 180, 4);
        let mut ty = h / 2 - ((lines.len() as i32) * 56) / 2 - 40;
        for line in &lines {
            draw_ui_text_centered(buf, font, line, w / 2, ty, 44.0, 0, Some(w - 160));
            ty += 56;
        }
        draw_hline(buf, w / 2 - 72, ty + 20, 144, 2, 0);
        draw_ui_text_centered(
            buf,
            font,
            &author.to_uppercase(),
            w / 2,
            ty + 46,
            24.0,
            60,
            Some(w - 160),
        );
    }

    // Crisp 0px bottom wake banner
    let banner_w = 420;
    let banner_h = 46;
    let banner_x = (w - banner_w) / 2;
    let banner_y = h - 78;
    fill_rect(buf, banner_x, banner_y, banner_w, banner_h, 255);
    stroke_rect(buf, banner_x, banner_y, banner_w, banner_h, 2, 0);
    draw_ui_text_centered(
        buf,
        font,
        "TAP OR PRESS ANY KEY TO WAKE",
        w / 2,
        banner_y + 13,
        18.0,
        0,
        Some(banner_w - 24),
    );
}
