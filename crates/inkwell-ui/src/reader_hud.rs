//! Brutalist × Bauhaus Reader Chrome: subtle reading footer, exposed-grid HUD bars, and Sleep Cover.

use crate::draw::{
    clamp_rect, draw_battery_icon, draw_bookmark_icon, draw_chevron_icon, draw_cover_image,
    draw_hline, draw_moon_icon, draw_search_icon, draw_slider, draw_toc_icon,
    draw_top_bookmark_ribbon, draw_ui_text, draw_ui_text_bold, draw_ui_text_centered,
    draw_ui_text_centered_bold, draw_ui_text_right, fill_rect, fill_rounded_rect, fill_top_rounded_rect, stroke_rect,
    stroke_rounded_rect, stroke_top_rounded_rect, wrap_ui_text, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

const TOP_BAR_H: i32 = 94;
const BOTTOM_HUD_H: i32 = 176;
const PAD_X: i32 = 34;

#[derive(Debug, Clone)]
pub struct ReaderHudState {
    pub book_title: String,
    pub book_author: String,
    pub chapter_title: String,
    pub chapter_index: usize,
    pub chapter_count: usize,
    pub page_in_chapter: usize,
    pub pages_in_chapter: usize,
    pub page_in_book: usize,
    pub pages_in_book: usize,
    pub book_percent: u8,
    pub battery_percent: u8,
    pub hud_visible: bool,
    pub dark_mode: bool,
    /// When `Some(s)`: if `s.is_empty()`, hide footer text; otherwise render `s` on the bottom-right.
    pub footer_override: Option<String>,
    pub is_bookmarked: bool,
    pub is_charging: bool,
    pub wifi_enabled: bool,
    pub clock_text: String,
    pub show_author_in_header: bool,
}

impl Default for ReaderHudState {
    fn default() -> Self {
        Self {
            book_title: String::new(),
            book_author: String::new(),
            chapter_title: String::new(),
            chapter_index: 0,
            chapter_count: 1,
            page_in_chapter: 0,
            pages_in_chapter: 1,
            page_in_book: 1,
            pages_in_book: 1,
            book_percent: 0,
            battery_percent: 100,
            hud_visible: false,
            dark_mode: false,
            footer_override: None,
            is_bookmarked: false,
            is_charging: false,
            wifi_enabled: false,
            clock_text: String::new(),
            show_author_in_header: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HudAction {
    BackToLibrary,
    OpenSearch,
    ToggleBookmark,
    ToggleHeaderTitleAuthor,
    OpenToc,
    ToggleDarkMode,
    ShowSleepCover,
    OpenSettings,
    PrevChapter,
    NextChapter,
    ScrubPage(usize),
    CycleFooter,
    DismissHud,
}

#[derive(Debug, Clone, Copy)]
struct HudLayout {
    back_btn: (i32, i32, i32, i32),
    search_btn: (i32, i32, i32, i32),
    bookmark_btn: (i32, i32, i32, i32),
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
    let pill_h = 56;
    let pill_y = (TOP_BAR_H - pill_h) / 2;
    let gap = 10;

    let back_btn = (PAD_X, pill_y, 152, pill_h);
    // 5 compact 56x56 circular icon pills on the right (Search, Bookmark, TOC, Dark, Aa)
    let icon_sz = 56;
    let aa_btn = (w - PAD_X - icon_sz, pill_y, icon_sz, icon_sz);
    let dark_btn = (aa_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let toc_btn = (dark_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let bookmark_btn = (toc_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let search_btn = (bookmark_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let cover_btn = (-1000, -1000, 0, 0);

    let bottom_top = h - BOTTOM_HUD_H;
    let nav_w = 152;
    let nav_h = 60;
    let nav_y = bottom_top + 92;
    let prev_ch_btn = (PAD_X, nav_y, nav_w, nav_h);
    let next_ch_btn = (w - PAD_X - nav_w, nav_y, nav_w, nav_h);

    let scrubber_x = prev_ch_btn.0 + prev_ch_btn.2 + 28;
    let scrubber_w = (next_ch_btn.0 - 28 - scrubber_x).max(80);
    let scrubber_y = nav_y + nav_h / 2;

    HudLayout {
        back_btn,
        search_btn,
        bookmark_btn,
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
/// optional top-right dog-ear bookmark ribbon, and crisp 2px progress rule at the very bottom).
pub fn render_status_bar(buf: &mut GrayBuffer, state: &ReaderHudState, font: Option<&UiFont>) {
    let w = buf.width as i32;
    let h = buf.height as i32;

    // Sleek minimalist top-right dog-ear bookmark ribbon (28x44px with V-notch)
    if state.is_bookmarked {
        draw_top_bookmark_ribbon(buf, w - 64, 28, 44, 24);
    }

    // Whisper-subtle top-right clock + battery icon + % (shifts left when bookmark ribbon is active)
    let bat_pct = state.battery_percent.min(100);
    let bat_right = if state.is_bookmarked { w - 78 } else { w - 44 };
    let bat_w = 28;
    let bat_h = 14;
    let bat_x = bat_right - bat_w;
    let bat_y = 22;
    let top_status_label = if state.clock_text.is_empty() {
        format!("{}%", bat_pct)
    } else {
        format!("{} · {}%", state.clock_text, bat_pct)
    };
    draw_battery_icon(buf, bat_x, bat_y, bat_w, bat_h, bat_pct, state.is_charging, 96);
    draw_ui_text_right(
        buf,
        font,
        &top_status_label,
        bat_x - 8,
        bat_y - 1,
        16.0,
        104,
        None,
    );

    let hide_footer_text = matches!(state.footer_override.as_deref(), Some(""));
    if !hide_footer_text {
        let text_y = h - 44;
        let margin = 56;

        let right_label = match state.footer_override.as_deref() {
            Some(custom) => custom.to_string(),
            None => {
                let pages = state.pages_in_chapter.max(1);
                let page_num = (state.page_in_chapter + 1).min(pages);
                let book_pages = state.pages_in_book.max(pages);
                let book_page = state.page_in_book.clamp(1, book_pages);
                format!(
                    "CH {:02}/{:02} · PG {}/{} · {:02}%",
                    page_num, pages, book_page, book_pages, state.book_percent
                )
            }
        };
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
    }

    // Crisp 2px progress rule at the very bottom
    let prog_y = h - 4;
    fill_rect(buf, 0, prog_y, w, 2, 220);
    let filled_w = ((w as f32) * (state.book_percent.min(100) as f32) / 100.0).round() as i32;
    if filled_w > 0 {
        fill_rect(buf, 0, prog_y, filled_w, 2, 0);
    }
}

/// Render the full interactive Modern Paper Reader HUD (pill top bar + floating bottom scrubber)
/// when `state.hud_visible` is `true`, otherwise renders just the subtle status bar.
pub fn render_reader_hud(buf: &mut GrayBuffer, state: &ReaderHudState, font: Option<&UiFont>) {
    if !state.hud_visible {
        render_status_bar(buf, state, font);
        return;
    }

    let w = buf.width as i32;
    let h = buf.height as i32;
    let layout = compute_layout(buf.width, buf.height);

    // --- Top bar: crisp white + subtle whisper bottom border ---
    fill_rect(buf, 0, 0, w, TOP_BAR_H, 255);
    draw_hline(buf, 0, TOP_BAR_H - 1, w, 1, 218);

    // Left pill: < Library
    let (bx, by, bw, bh) = layout.back_btn;
    fill_rounded_rect(buf, bx as f32, by as f32, bw as f32, bh as f32, (bh as f32) * 0.5, 238);
    stroke_rounded_rect(buf, bx as f32, by as f32, bw as f32, bh as f32, (bh as f32) * 0.5, 1.5, 184);
    draw_chevron_icon(buf, (bx + 28) as f32, (by + bh / 2) as f32, 8.5, false, 22);
    draw_ui_text_centered(
        buf,
        font,
        "Library",
        bx + bw / 2 + 10,
        by + (bh - 22) / 2,
        22.0,
        20,
        Some(bw - 40),
    );

    // Center: single-line inline "Title · Author" when it fits, or tap-carousel toggling Title <-> Author
    let title_left = bx + bw + 16;
    let title_right = layout.search_btn.0 - 16;
    let title_w = (title_right - title_left).max(40);
    let title_cx = title_left + title_w / 2;
    let line_y = by + (bh - 21) / 2;
    let author_trimmed = state.book_author.trim();

    if author_trimmed.is_empty() {
        draw_ui_text_centered_bold(buf, font, &state.book_title, title_cx, line_y, 21.0, 20, Some(title_w));
    } else {
        let sep_author = format!(" · {}", author_trimmed);
        let tw = crate::draw::measure_ui_text_bold(font, &state.book_title, 21.0);
        let aw = crate::draw::measure_ui_text(font, &sep_author, 19.0);
        if tw + aw <= title_w {
            let start_x = title_cx - (tw + aw) / 2;
            draw_ui_text_bold(buf, font, &state.book_title, start_x, line_y, 21.0, 18, None);
            draw_ui_text(buf, font, &sep_author, start_x + tw, line_y + 1, 19.0, 104, None);
        } else if state.show_author_in_header {
            let label = format!("by {}", author_trimmed);
            draw_ui_text_centered(buf, font, &label, title_cx, line_y + 1, 19.0, 72, Some(title_w));
        } else {
            draw_ui_text_centered_bold(buf, font, &state.book_title, title_cx, line_y, 21.0, 18, Some(title_w));
        }
    }

    // Right 5 compact circular icon pills: Search | Bookmark | TOC | Dark | Aa
    let (sqx, sqy, sqw, sqh) = layout.search_btn;
    fill_rounded_rect(buf, sqx as f32, sqy as f32, sqw as f32, sqh as f32, (sqh as f32) * 0.5, 238);
    stroke_rounded_rect(buf, sqx as f32, sqy as f32, sqw as f32, sqh as f32, (sqh as f32) * 0.5, 1.5, 184);
    draw_search_icon(buf, (sqx + sqw / 2) as f32, (sqy + sqh / 2) as f32, 9.5, 22);

    let (bmx, bmy, bmw, bmh) = layout.bookmark_btn;
    let bm_bg = if state.is_bookmarked { 18u8 } else { 238u8 };
    let bm_fg = if state.is_bookmarked { 255u8 } else { 22u8 };
    fill_rounded_rect(buf, bmx as f32, bmy as f32, bmw as f32, bmh as f32, (bmh as f32) * 0.5, bm_bg);
    if !state.is_bookmarked {
        stroke_rounded_rect(buf, bmx as f32, bmy as f32, bmw as f32, bmh as f32, (bmh as f32) * 0.5, 1.5, 184);
    }
    draw_bookmark_icon(
        buf,
        (bmx + bmw / 2) as f32,
        (bmy + bmh / 2) as f32,
        8.0,
        11.0,
        state.is_bookmarked,
        bm_fg,
    );

    let (tx, ty, tw, th) = layout.toc_btn;
    fill_rounded_rect(buf, tx as f32, ty as f32, tw as f32, th as f32, (th as f32) * 0.5, 238);
    stroke_rounded_rect(buf, tx as f32, ty as f32, tw as f32, th as f32, (th as f32) * 0.5, 1.5, 184);
    draw_toc_icon(buf, (tx + tw / 2) as f32, (ty + th / 2) as f32, 12.0, 22);

    let (dx, dy, dw, dh) = layout.dark_btn;
    let dark_bg = if state.dark_mode { 18u8 } else { 238u8 };
    let dark_fg = if state.dark_mode { 255u8 } else { 22u8 };
    fill_rounded_rect(buf, dx as f32, dy as f32, dw as f32, dh as f32, (dh as f32) * 0.5, dark_bg);
    if !state.dark_mode {
        stroke_rounded_rect(buf, dx as f32, dy as f32, dw as f32, dh as f32, (dh as f32) * 0.5, 1.5, 184);
    }
    draw_moon_icon(buf, (dx + dw / 2) as f32, (dy + dh / 2) as f32, 11.5, dark_bg, dark_fg);

    let (ax, ay, aw, ah) = layout.aa_btn;
    fill_rounded_rect(buf, ax as f32, ay as f32, aw as f32, ah as f32, (ah as f32) * 0.5, 238);
    stroke_rounded_rect(buf, ax as f32, ay as f32, aw as f32, ah as f32, (ah as f32) * 0.5, 1.5, 184);
    draw_ui_text_centered(buf, font, "Aa", ax + aw / 2, ay + (ah - 23) / 2, 23.0, 20, None);

    // --- Bottom floating top-rounded scrubber sheet ---
    let sheet_h = (h - layout.bottom_top).max(BOTTOM_HUD_H);
    fill_top_rounded_rect(buf, 0.0, layout.bottom_top as f32, w as f32, sheet_h as f32, 26.0, 255);
    stroke_top_rounded_rect(buf, 0.0, layout.bottom_top as f32, w as f32, sheet_h as f32, 26.0, 2.0, 180);

    let pages = state.pages_in_chapter.max(1);
    let page_num = (state.page_in_chapter + 1).min(pages);
    let book_pages = state.pages_in_book.max(pages);
    let book_page = state.page_in_book.clamp(1, book_pages);

    let bat_str = if state.is_charging {
        format!("+{}%", state.battery_percent)
    } else {
        format!("{}%", state.battery_percent)
    };
    let meta_right = if !state.clock_text.is_empty() {
        format!(
            "Ch {}/{} · {}% · {} · {}",
            page_num, pages, state.book_percent, state.clock_text, bat_str
        )
    } else {
        format!(
            "Ch {}/{} · Book {}/{} · {}% · {}",
            page_num, pages, book_page, book_pages, state.book_percent, bat_str
        )
    };
    let meta_right_w = crate::draw::measure_ui_text(font, &meta_right, 20.0);
    let ch_max_w = (w - 2 * PAD_X - meta_right_w - 20).max(80);

    draw_ui_text(
        buf,
        font,
        &state.chapter_title,
        PAD_X,
        layout.bottom_top + 28,
        22.0,
        18,
        Some(ch_max_w),
    );
    draw_ui_text_right(
        buf,
        font,
        &meta_right,
        w - PAD_X,
        layout.bottom_top + 30,
        20.0,
        96,
        None,
    );

    draw_hud_pill(buf, layout.prev_ch_btn, "< Prev Ch", false, font);
    draw_hud_pill(buf, layout.next_ch_btn, "Next Ch >", false, font);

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

fn draw_hud_pill(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let r = (h as f32) * 0.5;
    let ty = y + (h - 22) / 2;
    if active {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 18);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 22.0, 255, Some(w - 16));
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 238);
        stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 1.5, 184);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 22.0, 20, Some(w - 16));
    }
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    state: &ReaderHudState,
    x: u32,
    y: u32,
) -> Option<(HudAction, Option<Rect>)> {
    let w = width as i32;
    let h = height as i32;
    let ix = x as i32;
    let iy = y as i32;

    if !state.hud_visible {
        // Tapping bottom-right footer region cycles footer display mode
        let footer_rect = (w / 2, h - 68, w - w / 2, 68);
        if in_rect(footer_rect, ix, iy) {
            return Some((HudAction::CycleFooter, clamp_rect(footer_rect, width, height)));
        }
        return None;
    }
    let layout = compute_layout(width, height);

    if in_rect(layout.back_btn, ix, iy) {
        return Some((
            HudAction::BackToLibrary,
            clamp_rect(layout.back_btn, width, height),
        ));
    }
    let title_left = layout.back_btn.0 + layout.back_btn.2 + 12;
    let title_right = layout.search_btn.0 - 12;
    if iy < TOP_BAR_H && ix >= title_left && ix < title_right && title_right > title_left {
        return Some((
            HudAction::ToggleHeaderTitleAuthor,
            clamp_rect((title_left, 12, title_right - title_left, TOP_BAR_H - 24), width, height),
        ));
    }
    if in_rect(layout.search_btn, ix, iy) {
        return Some((
            HudAction::OpenSearch,
            clamp_rect(layout.search_btn, width, height),
        ));
    }
    if in_rect(layout.bookmark_btn, ix, iy) {
        return Some((
            HudAction::ToggleBookmark,
            clamp_rect(layout.bookmark_btn, width, height),
        ));
    }
    if in_rect(layout.toc_btn, ix, iy) {
        return Some((HudAction::OpenToc, clamp_rect(layout.toc_btn, width, height)));
    }
    if in_rect(layout.dark_btn, ix, iy) {
        return Some((
            HudAction::ToggleDarkMode,
            clamp_rect(layout.dark_btn, width, height),
        ));
    }
    if in_rect(layout.cover_btn, ix, iy) {
        return Some((
            HudAction::ShowSleepCover,
            clamp_rect(layout.cover_btn, width, height),
        ));
    }
    if in_rect(layout.aa_btn, ix, iy) {
        return Some((
            HudAction::OpenSettings,
            clamp_rect(layout.aa_btn, width, height),
        ));
    }
    if in_rect(layout.prev_ch_btn, ix, iy) {
        return Some((
            HudAction::PrevChapter,
            clamp_rect(layout.prev_ch_btn, width, height),
        ));
    }
    if in_rect(layout.next_ch_btn, ix, iy) {
        return Some((
            HudAction::NextChapter,
            clamp_rect(layout.next_ch_btn, width, height),
        ));
    }

    // Scrubber hit box (generous vertical touch target)
    if ix >= layout.scrubber_x - 16
        && ix <= layout.scrubber_x + layout.scrubber_w + 16
        && (iy - layout.scrubber_y).abs() <= 32
    {
        let pages = state.pages_in_chapter.max(1);
        let frac = ((ix - layout.scrubber_x) as f32 / (layout.scrubber_w as f32)).clamp(0.0, 1.0);
        let target = (frac * ((pages - 1) as f32)).round() as usize;
        let track_rect = (layout.scrubber_x, layout.scrubber_y - 20, layout.scrubber_w, 40);
        return Some((
            HudAction::ScrubPage(target),
            clamp_rect(track_rect, width, height),
        ));
    }

    // Tapping inside the reading area between top and bottom bars dismisses HUD (no widget flash)
    if iy > TOP_BAR_H && iy < layout.bottom_top {
        return Some((HudAction::DismissHud, None));
    }

    None
}

/// Hit-test a tap at `(x, y)` while the Reader HUD is visible.
pub fn hit_test(
    width: u32,
    height: u32,
    state: &ReaderHudState,
    x: u32,
    y: u32,
) -> Option<HudAction> {
    hit_test_with_rect(width, height, state, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped HUD widget at `(x, y)`.
pub fn hit_rect(
    width: u32,
    height: u32,
    state: &ReaderHudState,
    x: u32,
    y: u32,
) -> Option<Rect> {
    hit_test_with_rect(width, height, state, x, y).and_then(|(_, r)| r)
}

/// Render a real-font framed editorial sleep screen (clean bookplate aesthetic for coverless books).
pub fn render_editorial_sleep(
    buf: &mut GrayBuffer,
    title: &str,
    author: &str,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    buf.fill(255);

    // Refined double-rule editorial bookplate frame
    stroke_rect(buf, 48, 48, w - 96, h - 96, 2, 28);
    stroke_rect(buf, 64, 64, w - 128, h - 128, 1, 148);

    // Small-caps colophon mark near top
    draw_ui_text_centered(buf, font, "INKWELL", w / 2, 114, 16.0, 110, None);
    draw_hline(buf, w / 2 - 36, 144, 72, 1, 168);

    // Generously spaced bold title centered in optical middle
    let display_title = if title.trim().is_empty() {
        "Untitled"
    } else {
        title.trim()
    };
    let title_sz: f32 = if display_title.chars().count() > 42 {
        38.0
    } else {
        46.0
    };
    let line_step = (title_sz * 1.28).round() as i32;
    let lines = wrap_ui_text(font, display_title, title_sz, w - 200, 5);
    let total_title_h = (lines.len() as i32) * line_step;
    let mut ty = (h * 45) / 100 - total_title_h / 2;
    for line in &lines {
        draw_ui_text_centered_bold(buf, font, line, w / 2, ty, title_sz, 16, Some(w - 180));
        ty += line_step;
    }

    // Crisp editorial divider rule + author credit
    draw_hline(buf, w / 2 - 64, ty + 24, 128, 2, 36);
    if !author.trim().is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            author.trim(),
            w / 2,
            ty + 52,
            26.0,
            72,
            Some(w - 180),
        );
    }

    // Subtle rounded bottom wake pill
    let pill_w = 390;
    let pill_h = 46;
    let pill_x = (w - pill_w) / 2;
    let pill_y = h - 134;
    let pill_r = (pill_h as f32) * 0.5;
    fill_rounded_rect(buf, pill_x as f32, pill_y as f32, pill_w as f32, pill_h as f32, pill_r, 244);
    stroke_rounded_rect(buf, pill_x as f32, pill_y as f32, pill_w as f32, pill_h as f32, pill_r, 1.5, 184);
    draw_ui_text_centered(
        buf,
        font,
        "Tap or press any key to wake",
        w / 2,
        pill_y + (pill_h - 18) / 2,
        18.0,
        72,
        Some(pill_w - 28),
    );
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
        render_editorial_sleep(buf, title, author, font);
        return;
    }

    // Crisp bottom wake banner over cover art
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

#[cfg(test)]
mod tests {
    use super::*;
    use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

    #[test]
    fn reader_hud_search_bookmark_footer_and_editorial_sleep() {
        let mut state = ReaderHudState {
            book_title: "Empire of Silence".into(),
            chapter_title: "Chapter 1".into(),
            is_bookmarked: true,
            is_charging: true,
            clock_text: "14:32".into(),
            footer_override: Some("12 min left".into()),
            hud_visible: false,
            ..ReaderHudState::default()
        };

        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_status_bar(&mut buf, &state, None);
        // Dog-ear bookmark ribbon drew dark pixels at top-right (w - 50, 10)
        assert!(buf.pixels[(10 * DEFAULT_WIDTH + (DEFAULT_WIDTH - 50)) as usize] < 128);

        // Footer tap when HUD hidden emits CycleFooter
        assert_eq!(
            hit_test(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, DEFAULT_WIDTH - 100, DEFAULT_HEIGHT - 20),
            Some(HudAction::CycleFooter)
        );
        // Center tap when HUD hidden returns None
        assert_eq!(hit_test(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, 500, 500), None);

        // HUD visible: Search and Bookmark pills hit-test cleanly
        state.hud_visible = true;
        render_reader_hud(&mut buf, &state, None);
        let l = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT);
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                &state,
                (l.search_btn.0 + l.search_btn.2 / 2) as u32,
                (l.search_btn.1 + l.search_btn.3 / 2) as u32,
            ),
            Some(HudAction::OpenSearch)
        );
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                &state,
                (l.bookmark_btn.0 + l.bookmark_btn.2 / 2) as u32,
                (l.bookmark_btn.1 + l.bookmark_btn.3 / 2) as u32,
            ),
            Some(HudAction::ToggleBookmark)
        );

        // Editorial sleep screen smoke test
        render_editorial_sleep(&mut buf, "Empire of Silence", "Christopher Ruocchio", None);
    }
}
