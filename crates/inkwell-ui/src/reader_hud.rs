//! Brutalist × Bauhaus Reader Chrome: subtle reading footer, exposed-grid HUD bars, and Sleep Cover.

use crate::draw::{
    clamp_rect, draw_battery_icon, draw_bookmark_icon, draw_chapter_ticked_slider,
    draw_cover_image, draw_folded_dog_ear, draw_hardcover_spine_crease, draw_hline, draw_moon_icon,
    draw_search_icon, draw_star_icon, draw_toc_icon, draw_ui_text, draw_ui_text_bold,
    draw_ui_text_centered, draw_ui_text_centered_bold, draw_ui_text_right, draw_vline, fill_rect,
    fill_rounded_rect, stroke_rect, stroke_rounded_rect, wrap_ui_text, UiFont,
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
    pub book_paper_mode: bool,
    pub chapter_tick_fracs: Vec<f32>,
    pub jump_back_label: Option<String>,
    pub scrubber_preview: Option<String>,
    /// Estimated reading minutes remaining in the current chapter (`None` on last page or unknown).
    pub est_chapter_minutes: Option<u32>,
    /// When `true` (`footer_mode == 4`), render only a crisp 2px full-width e-ink progress hairline.
    pub footer_hairline: bool,
    /// Optional 1-2 line prose snippet shown beneath `scrubber_preview` in the floating Skim Preview Card.
    pub scrubber_snippet: Option<String>,
    /// When `true`, show a compact `Refs` pill in the bottom HUD bar (emitting `HudAction::OpenRefs`).
    pub has_refs: bool,
    /// `true` whenever a finger-in-book ribbon is planted anywhere in the book.
    pub ribbon_active: bool,
    /// `true` when the *current* page is the pinned ribbon page (renders physical silk ribbon on top-left edge).
    pub is_ribbon_page: bool,
    /// Active finger-in-book ribbon label when planted on a *different* page (`Some(lbl)` shows floating jump chip).
    pub ribbon_label: Option<String>,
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
            book_paper_mode: true,
            chapter_tick_fracs: Vec::new(),
            jump_back_label: None,
            scrubber_preview: None,
            est_chapter_minutes: None,
            footer_hairline: false,
            scrubber_snippet: None,
            has_refs: false,
            ribbon_active: false,
            is_ribbon_page: false,
            ribbon_label: None,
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
    OpenRefs,
    ToggleRibbon,
    JumpToRibbon,
    ToggleDarkMode,
    ShowSleepCover,
    OpenSettings,
    PrevChapter,
    NextChapter,
    ScrubPage(usize),
    JumpBack,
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
    ribbon_btn: (i32, i32, i32, i32),
    refs_btn: Option<(i32, i32, i32, i32)>,
    next_ch_btn: (i32, i32, i32, i32),
    scrubber_x: i32,
    scrubber_y: i32,
    scrubber_w: i32,
    bottom_top: i32,
}

fn compute_layout(width: u32, height: u32) -> HudLayout {
    compute_layout_for_state(width, height, false)
}

fn compute_layout_for_state(width: u32, height: u32, has_refs: bool) -> HudLayout {
    let w = width as i32;
    let h = height as i32;
    let pill_h = 56;
    let pill_y = (TOP_BAR_H - pill_h) / 2;
    let gap = 10;

    let back_btn = (PAD_X, pill_y, 152, pill_h);
    // 6 compact 56x56 icon pills on the right (Search, Ribbon/Pin, Bookmark, TOC, Dark, Aa)
    let icon_sz = 56;
    let aa_btn = (w - PAD_X - icon_sz, pill_y, icon_sz, icon_sz);
    let dark_btn = (aa_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let toc_btn = (dark_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let bookmark_btn = (toc_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let ribbon_btn = (bookmark_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let search_btn = (ribbon_btn.0 - gap - icon_sz, pill_y, icon_sz, icon_sz);
    let cover_btn = (-1000, -1000, 0, 0);

    let bottom_top = h - BOTTOM_HUD_H;
    let nav_w = 140;
    let nav_h = 60;
    let nav_y = bottom_top + 92;
    let prev_ch_btn = (PAD_X, nav_y, nav_w, nav_h);
    let next_ch_btn = (w - PAD_X - nav_w, nav_y, nav_w, nav_h);
    let refs_btn = if has_refs {
        let refs_w = 88;
        Some((next_ch_btn.0 - 10 - refs_w, nav_y, refs_w, nav_h))
    } else {
        None
    };

    let scrubber_x = prev_ch_btn.0 + prev_ch_btn.2 + 24;
    let scrubber_right = refs_btn.map(|r| r.0).unwrap_or(next_ch_btn.0) - 24;
    let scrubber_w = (scrubber_right - scrubber_x).max(80);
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
        ribbon_btn,
        refs_btn,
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

#[inline]
fn non_empty_trimmed(opt: &Option<String>) -> Option<&str> {
    opt.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn jump_back_pill_rect(
    width: u32,
    height: u32,
    state: &ReaderHudState,
) -> Option<(i32, i32, i32, i32)> {
    if !state.hud_visible {
        return None;
    }
    let label = non_empty_trimmed(&state.jump_back_label)?;
    let w = width as i32;
    let layout = compute_layout(width, height);
    let measure_text = format!("< Back to {label}");
    let text_w = crate::draw::measure_ui_text(None, &measure_text, 20.0);
    let max_w = (w - 2 * PAD_X).clamp(180, 420);
    let pill_w = (text_w + 44).clamp(180, max_w);
    let pill_h = 48;
    let pill_y = (layout.bottom_top - 64).max(TOP_BAR_H + 12);
    let has_preview = non_empty_trimmed(&state.scrubber_preview).is_some();
    let pill_x = if has_preview { PAD_X } else { (w - pill_w) / 2 };
    Some((pill_x, pill_y, pill_w, pill_h))
}

fn scrubber_preview_pill_rect(
    width: u32,
    height: u32,
    state: &ReaderHudState,
    jb_rect: Option<(i32, i32, i32, i32)>,
    font: Option<&UiFont>,
) -> Option<(i32, i32, i32, i32)> {
    if !state.hud_visible {
        return None;
    }
    let preview = non_empty_trimmed(&state.scrubber_preview)?;
    let snippet = non_empty_trimmed(&state.scrubber_snippet);
    let w = width as i32;
    let layout = compute_layout(width, height);
    let text_w = crate::draw::measure_ui_text(font, preview, 20.0);

    let (px, pw) = if let Some((jb_x, _, jb_w, _)) = jb_rect {
        let min_x = jb_x + jb_w + 16;
        let right_limit = w - PAD_X;
        let avail_w = right_limit - min_x;
        if avail_w < 80 {
            return None;
        }
        let max_w = avail_w.min(560);
        let min_w = if snippet.is_some() { 260 } else { 140 }.min(max_w);
        let pw = (text_w + 40).clamp(min_w, max_w);
        let px = ((w - pw) / 2).max(min_x).min(right_limit - pw);
        (px, pw)
    } else {
        let max_w = (w - 2 * PAD_X).clamp(140, 560);
        let min_w = if snippet.is_some() { 360 } else { 140 }.min(max_w);
        let pw = (text_w + 40).clamp(min_w, max_w);
        let px = (w - pw) / 2;
        (px, pw)
    };

    let ph = if let Some(snip) = snippet {
        let lines = wrap_ui_text(font, snip, 17.0, (pw - 36).max(80), 2);
        44 + (lines.len().max(1) as i32) * 22 + 14
    } else {
        44
    };
    let py = (layout.bottom_top - ph - 14).max(TOP_BAR_H + 12);
    Some((px, py, pw, ph))
}

fn ribbon_pill_rect(
    width: u32,
    height: u32,
    state: &ReaderHudState,
    jb_rect: Option<(i32, i32, i32, i32)>,
    sp_rect: Option<(i32, i32, i32, i32)>,
) -> Option<(i32, i32, i32, i32)> {
    if !state.hud_visible {
        return None;
    }
    let label = non_empty_trimmed(&state.ribbon_label)?;
    let w = width as i32;
    let layout = compute_layout(width, height);
    let text = format!("Ribbon · {label}");
    let text_w = crate::draw::measure_ui_text(None, &text, 19.0);
    let max_w = (w - 2 * PAD_X).clamp(180, 420);
    let pill_w = (text_w + 40).clamp(160.min(max_w), max_w);
    let pill_h = 46;
    let pill_x = (w - pill_w) / 2;

    let base_y = match (jb_rect, sp_rect) {
        (Some((_, jy, _, _)), Some((_, sy, _, _))) => jy.min(sy) - pill_h - 10,
        (Some((_, jy, _, _)), None) => jy - pill_h - 10,
        (None, Some((_, sy, _, _))) => sy - pill_h - 10,
        (None, None) => layout.bottom_top - 64,
    };
    let pill_y = base_y.max(TOP_BAR_H + 12);
    Some((pill_x, pill_y, pill_w, pill_h))
}

/// Render the always-on minimalist reading chrome:
/// - In `book_paper_mode`: alternating running header, quiet centered printed folio footer, and folded paper dog-ear when bookmarked.
/// - In classic mode: chapter title on left, CH/PG/% on right, and crisp 2px progress rule at the very bottom.
pub fn render_status_bar(buf: &mut GrayBuffer, state: &ReaderHudState, font: Option<&UiFont>) {
    let w = buf.width as i32;
    let h = buf.height as i32;

    // Realistic folded paper dog-ear bookmark in top-right corner
    if state.is_bookmarked {
        draw_folded_dog_ear(buf, w, 48);
    }

    // Physical silk ribbon bookmark tail hanging from top-left page edge when this page is pinned
    if state.is_ribbon_page {
        draw_page_ribbon_tail(buf, 46, 18, 46);
    }

    // Whisper-subtle top-right clock + battery icon + % (shifts left cleanly when dog-ear is active)
    let bat_pct = state.battery_percent.min(100);
    let bat_right = if state.is_bookmarked { w - 64 } else { w - 44 };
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

    if state.book_paper_mode {
        // Classic printed-book rule: chapter opening pages (`page_in_chapter == 0`) omit the running head.
        if state.page_in_chapter > 0 {
            // Alternating running header at y = 20:
            // even page_in_book -> book_title; odd -> chapter_title (fallback book_title if empty)
            let running_text = if state.page_in_book % 2 == 0 {
                state.book_title.trim()
            } else if !state.chapter_title.trim().is_empty() {
                state.chapter_title.trim()
            } else {
                state.book_title.trim()
            };
            if !running_text.is_empty() {
                let status_text_w = crate::draw::measure_ui_text(font, &top_status_label, 16.0);
                let status_left = bat_x - 8 - status_text_w;
                let half_avail = (status_left - 24 - w / 2).max(40);
                let header_max_w = (half_avail * 2).min(w - 160).max(80);
                draw_ui_text_centered(
                    buf,
                    font,
                    running_text,
                    w / 2,
                    20,
                    16.0,
                    116,
                    Some(header_max_w),
                );
            }
        }

        // Hairline-only footer mode (`footer_mode == 4`): zero text clutter
        if state.footer_hairline {
            let prog_y = h - 6;
            fill_rect(buf, 0, prog_y, w, 2, 212);
            let filled_w =
                ((w as f32) * (state.book_percent.min(100) as f32) / 100.0).round() as i32;
            if filled_w > 0 {
                fill_rect(buf, 0, prog_y, filled_w, 2, 32);
            }
            return;
        }

        // Quiet centered printed folio footer (omit bottom 2px tech progress bar)
        if !hide_footer_text {
            let folio_y = h - 42;
            match state.footer_override.as_deref() {
                Some(custom) => {
                    draw_ui_text_centered(
                        buf,
                        font,
                        custom,
                        w / 2,
                        folio_y,
                        18.0,
                        96,
                        Some(w - 112),
                    );
                }
                None => {
                    let book_pages = state.pages_in_book.max(state.pages_in_chapter).max(1);
                    let book_page = state.page_in_book.clamp(1, book_pages);
                    let folio = format!("— {} —", book_page);
                    draw_ui_text_centered(
                        buf,
                        font,
                        &folio,
                        w / 2,
                        folio_y,
                        18.0,
                        96,
                        Some(w - 112),
                    );
                }
            }
        }
        return;
    }

    if state.footer_hairline {
        let prog_y = h - 6;
        fill_rect(buf, 0, prog_y, w, 2, 212);
        let filled_w = ((w as f32) * (state.book_percent.min(100) as f32) / 100.0).round() as i32;
        if filled_w > 0 {
            fill_rect(buf, 0, prog_y, filled_w, 2, 32);
        }
        return;
    }

    if !hide_footer_text {
        let text_y = h - 44;
        let margin = 56;

        let right_label = match state.footer_override.as_deref() {
            Some(custom) => custom.to_string(),
            None => {
                let pages = state.pages_in_chapter.max(1);
                let book_pages = state.pages_in_book.max(pages);
                let book_page = state.page_in_book.clamp(1, book_pages);
                format!(
                    "Page {} / {} · {}%",
                    book_page, book_pages, state.book_percent
                )
            }
        };
        let right_w = crate::draw::measure_ui_text(font, &right_label, 18.0);

        let left_max = (w - 2 * margin - right_w - 24).max(80);
        draw_ui_text(
            buf,
            font,
            &state.chapter_title,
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
    fill_rect(buf, 0, prog_y, w, 2, 224);
    let filled_w = ((w as f32) * (state.book_percent.min(100) as f32) / 100.0).round() as i32;
    if filled_w > 0 {
        fill_rect(buf, 0, prog_y, filled_w, 2, 18);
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
    let layout = compute_layout_for_state(buf.width, buf.height, state.has_refs);

    // --- Top bar: pure white + crisp 2px solid black rule ---
    fill_rect(buf, 0, 0, w, TOP_BAR_H, crate::theme::BG);
    draw_hline(buf, 0, TOP_BAR_H - 2, w, 2, crate::theme::BORDER);

    // Left architectural button: ‹ Library
    let (bx, by, bw, bh) = layout.back_btn;
    crate::theme::draw_nav_button(buf, layout.back_btn, "Library", false, true, font);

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

    // Right 6 crisp 2px black-bordered E-Ink icon buttons: Search | Ribbon/Pin | Bookmark | TOC | Dark | Aa
    let (sqx, sqy, sqw, sqh) = layout.search_btn;
    let sq_ink = crate::theme::draw_icon_button_frame(buf, layout.search_btn, false);
    draw_search_icon(buf, (sqx + sqw / 2) as f32, (sqy + sqh / 2) as f32, 9.5, sq_ink);

    let ribbon_is_set = state.ribbon_active || non_empty_trimmed(&state.ribbon_label).is_some();
    let (rx, ry, rw, rh) = layout.ribbon_btn;
    let rb_fg = crate::theme::draw_icon_button_frame(buf, layout.ribbon_btn, ribbon_is_set);
    draw_pin_ribbon_icon(buf, rx + rw / 2, ry + rh / 2, rb_fg);

    let (bmx, bmy, bmw, bmh) = layout.bookmark_btn;
    let bm_fg = crate::theme::draw_icon_button_frame(buf, layout.bookmark_btn, state.is_bookmarked);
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
    let toc_ink = crate::theme::draw_icon_button_frame(buf, layout.toc_btn, false);
    draw_toc_icon(buf, (tx + tw / 2) as f32, (ty + th / 2) as f32, 12.0, toc_ink);

    let (dx, dy, dw, dh) = layout.dark_btn;
    let dark_bg = if state.dark_mode { crate::theme::INK } else { crate::theme::BG };
    let dark_fg = crate::theme::draw_icon_button_frame(buf, layout.dark_btn, state.dark_mode);
    draw_moon_icon(buf, (dx + dw / 2) as f32, (dy + dh / 2) as f32, 11.5, dark_bg, dark_fg);

    let (ax, ay, aw, ah) = layout.aa_btn;
    let aa_ink = crate::theme::draw_icon_button_frame(buf, layout.aa_btn, false);
    draw_ui_text_centered_bold(buf, font, "Aa", ax + aw / 2, ay + (ah - 23) / 2, 23.0, aa_ink, None);

    // --- Bottom E-Ink scrubber bar: pure white + crisp 2px solid black top rule ---
    crate::theme::draw_sheet_frame(buf, layout.bottom_top);

    let pages = state.pages_in_chapter.max(1);
    let page_num = (state.page_in_chapter + 1).min(pages);
    let book_pages = state.pages_in_book.max(pages);
    let book_page = state.page_in_book.clamp(1, book_pages);

    let bat_str = if state.is_charging {
        format!("+{}%", state.battery_percent)
    } else {
        format!("{}%", state.battery_percent)
    };
    let est_str = match state.est_chapter_minutes {
        Some(m) if m >= 60 => format!("~{}h {}m · ", m / 60, m % 60),
        Some(m) if m > 0 => format!("~{}m · ", m),
        _ => String::new(),
    };
    let meta_right = if !state.clock_text.is_empty() {
        format!(
            "p. {}/{} · Ch {}/{} · {}{}% · {} · {}",
            book_page, book_pages, page_num, pages, est_str, state.book_percent, state.clock_text, bat_str
        )
    } else {
        format!(
            "p. {}/{} · Ch {}/{} · {}{}% · {}",
            book_page, book_pages, page_num, pages, est_str, state.book_percent, bat_str
        )
    };
    let meta_right_w = crate::draw::measure_ui_text(font, &meta_right, 20.0);
    let ch_max_w = (w - 2 * PAD_X - meta_right_w - 20).max(80);

    draw_ui_text_bold(
        buf,
        font,
        &state.chapter_title,
        PAD_X,
        layout.bottom_top + 30,
        22.0,
        18,
        Some(ch_max_w),
    );
    draw_ui_text_right(
        buf,
        font,
        &meta_right,
        w - PAD_X,
        layout.bottom_top + 32,
        20.0,
        96,
        None,
    );

    draw_hud_nav_btn(buf, layout.prev_ch_btn, "Ch", false, font);
    if let Some(refs_btn) = layout.refs_btn {
        crate::theme::draw_button(buf, refs_btn, "Refs", 20.0, false, true, font);
    }
    draw_hud_nav_btn(buf, layout.next_ch_btn, "Ch", true, font);

    // Plot the scrubber thumb across the whole book (`book_page / book_pages`) so it aligns
    // with `chapter_tick_fracs` and updates immediately when switching chapters via TOC.
    let book_frac = if book_pages > 1 {
        ((book_page - 1) as f32 / (book_pages - 1) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cur_idx = (book_frac * 255.0).round() as u8;
    draw_chapter_ticked_slider(
        buf,
        layout.scrubber_x,
        layout.scrubber_y,
        layout.scrubber_w,
        cur_idx,
        255,
        &state.chapter_tick_fracs,
    );

    // --- Floating "Thumb-Hold" Jump-Back Chip, Skim Preview Card & Ribbon Chip (zero drop shadows!) ---
    let jb_rect = jump_back_pill_rect(buf.width, buf.height, state);
    if let Some((jx, jy, jw, jh)) = jb_rect {
        if let Some(label) = non_empty_trimmed(&state.jump_back_label) {
            let text = format!("Back to {label}");
            crate::theme::draw_nav_button(buf, (jx, jy, jw, jh), &text, false, true, font);
        }
    }

    let sp_rect = scrubber_preview_pill_rect(buf.width, buf.height, state, jb_rect, font);
    if let Some((sx, sy, sw, sh)) = sp_rect {
        if let Some(preview) = non_empty_trimmed(&state.scrubber_preview) {
            if let Some(snip) = non_empty_trimmed(&state.scrubber_snippet) {
                crate::theme::draw_card_frame(buf, sx, sy, sw, sh);
                draw_ui_text_centered_bold(
                    buf,
                    font,
                    preview,
                    sx + sw / 2,
                    sy + 11,
                    19.0,
                    crate::theme::INK,
                    Some((sw - 28).max(40)),
                );
                draw_hline(buf, sx + 16, sy + 38, (sw - 32).max(20), 1, crate::theme::RULE_SUBTLE);
                let lines = wrap_ui_text(font, snip, 17.0, (sw - 36).max(80), 2);
                for (i, line) in lines.iter().enumerate() {
                    draw_ui_text_centered(
                        buf,
                        font,
                        line,
                        sx + sw / 2,
                        sy + 46 + (i as i32) * 22,
                        17.0,
                        crate::theme::INK_MUTED,
                        Some((sw - 32).max(40)),
                    );
                }
            } else {
                crate::theme::draw_button(buf, (sx, sy, sw, sh), preview, 20.0, true, true, font);
            }
        }
    }

    if let Some(rb_rect) = ribbon_pill_rect(buf.width, buf.height, state, jb_rect, sp_rect) {
        if let Some(lbl) = non_empty_trimmed(&state.ribbon_label) {
            let text = format!("Ribbon · {lbl}");
            crate::theme::draw_nav_button(buf, rb_rect, &text, false, true, font);
        }
    }
}

/// Physical monochrome silk ribbon bookmark tail hanging from the top page edge.
fn draw_page_ribbon_tail(buf: &mut GrayBuffer, x: i32, w: i32, h: i32) {
    let notch_h = (w / 2).max(6);
    let body_h = (h - notch_h).max(8);
    fill_rect(buf, x, 0, w, body_h, 24);
    // Subtle inner woven highlight stripe
    fill_rect(buf, x + 3, 0, 1, body_h - 2, 160);
    fill_rect(buf, x + w - 4, 0, 1, body_h - 2, 160);
    // Classic swallowtail V-notch at bottom
    for dy in 0..notch_h {
        let inset = dy;
        let left_w = (w / 2 - inset).max(0);
        if left_w > 0 {
            fill_rect(buf, x, body_h + dy, left_w, 1, 24);
            fill_rect(buf, x + w - left_w, body_h + dy, left_w, 1, 24);
        }
    }
}

/// Crisp geometric pushpin / place-holder icon for the top-bar Ribbon toggle.
fn draw_pin_ribbon_icon(buf: &mut GrayBuffer, cx: i32, cy: i32, ink: u8) {
    // Top cap bar
    fill_rect(buf, cx - 7, cy - 11, 14, 3, ink);
    // Body trapezoid/column
    fill_rect(buf, cx - 4, cy - 8, 8, 8, ink);
    // Flange shoulder
    fill_rect(buf, cx - 9, cy, 18, 3, ink);
    // Tapered needle tip
    fill_rect(buf, cx - 1, cy + 3, 2, 7, ink);
    fill_rect(buf, cx, cy + 10, 1, 3, ink);
}

fn draw_hud_pill(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    crate::theme::draw_button(buf, rect, label, 22.0, active, true, font);
}

fn draw_hud_nav_btn(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    chevron_right: bool,
    font: Option<&UiFont>,
) {
    crate::theme::draw_nav_button(buf, rect, label, chevron_right, true, font);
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
        // Tapping footer region cycles footer display mode (includes centered folio in book_paper_mode)
        let footer_rect = if state.book_paper_mode {
            (w / 4, h - 96, w - w / 4, 96)
        } else {
            (w / 2, h - 96, w - w / 2, 96)
        };
        if in_rect(footer_rect, ix, iy) {
            return Some((HudAction::CycleFooter, clamp_rect(footer_rect, width, height)));
        }
        return None;
    }
    let layout = compute_layout_for_state(width, height, state.has_refs);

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
    if in_rect(layout.ribbon_btn, ix, iy) {
        return Some((
            HudAction::ToggleRibbon,
            clamp_rect(layout.ribbon_btn, width, height),
        ));
    }
    if let Some(refs_btn) = layout.refs_btn {
        if in_rect(refs_btn, ix, iy) {
            return Some((HudAction::OpenRefs, clamp_rect(refs_btn, width, height)));
        }
    }
    if in_rect(layout.next_ch_btn, ix, iy) {
        return Some((
            HudAction::NextChapter,
            clamp_rect(layout.next_ch_btn, width, height),
        ));
    }

    // Scrubber hit box (generous vertical touch target; maps across whole-book pages)
    if ix >= layout.scrubber_x - 16
        && ix <= layout.scrubber_x + layout.scrubber_w + 16
        && (iy - layout.scrubber_y).abs() <= 32
    {
        let book_pages = state.pages_in_book.max(state.pages_in_chapter).max(1);
        let frac = ((ix - layout.scrubber_x) as f32 / (layout.scrubber_w as f32)).clamp(0.0, 1.0);
        let target = (frac * ((book_pages - 1) as f32)).round() as usize;
        let track_rect = (layout.scrubber_x, layout.scrubber_y - 20, layout.scrubber_w, 40);
        return Some((
            HudAction::ScrubPage(target),
            clamp_rect(track_rect, width, height),
        ));
    }

    // Floating "Thumb-Hold" Jump-Back Pill & Ribbon Pill above the bottom scrubber (hit-tested before DismissHud)
    let jb_rect = jump_back_pill_rect(width, height, state);
    if let Some(jb) = jb_rect {
        if in_rect(jb, ix, iy) {
            return Some((HudAction::JumpBack, clamp_rect(jb, width, height)));
        }
    }
    let sp_rect = scrubber_preview_pill_rect(width, height, state, jb_rect, None);
    if let Some(rb) = ribbon_pill_rect(width, height, state, jb_rect, sp_rect) {
        if in_rect(rb, ix, iy) {
            return Some((HudAction::JumpToRibbon, clamp_rect(rb, width, height)));
        }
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

/// Render an open-book 2-page editorial sleep spread for Landscape orientation (`1448x1072`).
#[allow(clippy::too_many_arguments)]
pub fn render_landscape_sleep_spread(
    buf: &mut GrayBuffer,
    cover_bytes: Option<&[u8]>,
    title: &str,
    author: &str,
    series: Option<&str>,
    chapter: &str,
    progress_percent: u8,
    total_seconds_read: u64,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let mid_x = w / 2;

    // Warm paper-white canvas
    buf.fill(252);

    // Double outer hairline frame (30px & 42px inset)
    stroke_rect(buf, 30, 30, w - 60, h - 60, 2, 36);
    stroke_rect(buf, 42, 42, w - 84, h - 84, 1, 152);

    // Subtle vertical center book-gutter shadow at x = w / 2
    let gutter_y = 44;
    let gutter_h = (h - 88).max(1);
    let gutter_shades = [242u8, 228, 214, 228, 242];
    for (idx, &shade) in gutter_shades.iter().enumerate() {
        draw_vline(buf, mid_x - 2 + idx as i32, gutter_y, gutter_h, 1, shade);
    }

    let display_title = if title.trim().is_empty() {
        "Untitled"
    } else {
        title.trim()
    };
    let author_trimmed = author.trim();

    // --- Left Page (44 .. w/2 - 20): centered 0.74 portrait book cover ---
    let left_x0 = 44;
    let left_x1 = mid_x - 20;
    let left_w = (left_x1 - left_x0).max(160);
    let base_ch = (h - 220).clamp(400, 820);
    let base_cw = ((base_ch as f32) * 0.74).round() as i32;
    let max_cw = (left_w - 48).max(120);
    let (cw, ch) = if base_cw > max_cw {
        (max_cw, ((max_cw as f32) / 0.74).round() as i32)
    } else {
        (base_cw, base_ch)
    };
    let cx = left_x0 + (left_w - cw) / 2;
    let cy = (h - ch) / 2;

    // Soft elevation shadow behind the book cover
    fill_rounded_rect(
        buf,
        (cx + 8) as f32,
        (cy + 10) as f32,
        cw as f32,
        ch as f32,
        4.0,
        222,
    );

    let drew_cover = cover_bytes
        .map(|b| draw_cover_image(buf, b, cx, cy, cw, ch))
        .unwrap_or(false);

    if !drew_cover {
        // Clean framed typographic cover card fallback
        fill_rect(buf, cx, cy, cw, ch, 244);
        stroke_rect(buf, cx + 16, cy + 16, cw - 32, ch - 32, 1, 168);
        let card_title_sz: f32 = if display_title.chars().count() > 32 {
            28.0
        } else {
            34.0
        };
        let card_step = (card_title_sz * 1.26).round() as i32;
        let card_lines = wrap_ui_text(font, display_title, card_title_sz, cw - 68, 5);
        let total_h = (card_lines.len() as i32) * card_step;
        let mut cty = cy + (ch * 44) / 100 - total_h / 2;
        for line in &card_lines {
            draw_ui_text_centered_bold(
                buf,
                font,
                line,
                cx + cw / 2,
                cty,
                card_title_sz,
                20,
                Some(cw - 60),
            );
            cty += card_step;
        }
        draw_hline(buf, cx + cw / 2 - 42, cty + 18, 84, 1, 148);
        if !author_trimmed.is_empty() {
            draw_ui_text_centered(
                buf,
                font,
                author_trimmed,
                cx + cw / 2,
                cty + 38,
                20.0,
                88,
                Some(cw - 60),
            );
        }
    }

    draw_hardcover_spine_crease(buf, cx, cy, cw, ch);
    stroke_rect(buf, cx, cy, cw, ch, 1, 148);

    // --- Right Page (w/2 + 20 .. w - 44): fine-press centered typography ---
    let right_x0 = mid_x + 20;
    let right_x1 = w - 44;
    let right_w = (right_x1 - right_x0).max(200);
    let right_cx = right_x0 + right_w / 2;
    let text_max_w = (right_w - 84).max(160);

    // Small "INKWELL" mark + hairline
    draw_ui_text_centered(buf, font, "INKWELL", right_cx, 108, 15.0, 112, None);
    draw_hline(buf, right_cx - 32, 136, 64, 1, 172);

    // Compute vertical center block heights so it sits optically centered on the right page
    let series_trimmed = series.map(str::trim).filter(|s| !s.is_empty());
    let chapter_trimmed = chapter.trim();

    let title_sz: f32 = if display_title.chars().count() > 38 {
        34.0
    } else {
        42.0
    };
    let title_step = (title_sz * 1.24).round() as i32;
    let title_lines = wrap_ui_text(font, display_title, title_sz, text_max_w, 4);
    let title_h = (title_lines.len() as i32) * title_step;

    let total_mins = total_seconds_read / 60;
    let pct = progress_percent.min(100);
    let progress_line = if pct > 0 && total_mins >= 60 {
        Some(format!(
            "{}%  ·  {}h {}m read",
            pct,
            total_mins / 60,
            total_mins % 60
        ))
    } else if pct > 0 && total_mins > 0 {
        Some(format!("{}%  ·  {}m read", pct, total_mins))
    } else if pct > 0 {
        Some(format!("{}% read", pct))
    } else if total_mins >= 60 {
        Some(format!("{}h {}m read", total_mins / 60, total_mins % 60))
    } else if total_mins > 0 {
        Some(format!("{}m read", total_mins))
    } else {
        None
    };

    let mut block_h = title_h;
    if series_trimmed.is_some() {
        block_h += 36;
    }
    if !author_trimmed.is_empty() {
        block_h += 44;
    }
    block_h += 48; // ornament rule breathing room
    if !chapter_trimmed.is_empty() {
        block_h += 36;
    }
    if progress_line.is_some() {
        block_h += 30;
    }

    let mut cursor_y = ((h - 60) / 2 - block_h / 2).max(176);

    if let Some(s) = series_trimmed {
        draw_ui_text_centered(buf, font, s, right_cx, cursor_y, 19.0, 108, Some(text_max_w));
        cursor_y += 36;
    }

    for line in &title_lines {
        draw_ui_text_centered_bold(
            buf,
            font,
            line,
            right_cx,
            cursor_y,
            title_sz,
            16,
            Some(text_max_w),
        );
        cursor_y += title_step;
    }

    if !author_trimmed.is_empty() {
        cursor_y += 12;
        draw_ui_text_centered(
            buf,
            font,
            author_trimmed,
            right_cx,
            cursor_y,
            23.0,
            84,
            Some(text_max_w),
        );
        cursor_y += 36;
    } else {
        cursor_y += 14;
    }

    // Fine-press ornament rule (— ◆ —) rendered as crisp vector hairlines + diamond
    let orn_y = cursor_y + 18;
    draw_hline(buf, right_cx - 64, orn_y, 48, 1, 152);
    draw_hline(buf, right_cx + 16, orn_y, 48, 1, 152);
    // Crisp 7x7 monochrome diamond at (right_cx, orn_y)
    fill_rect(buf, right_cx, orn_y - 3, 1, 7, 96);
    fill_rect(buf, right_cx - 1, orn_y - 2, 3, 5, 96);
    fill_rect(buf, right_cx - 2, orn_y - 1, 5, 3, 96);
    fill_rect(buf, right_cx - 3, orn_y, 7, 1, 96);
    cursor_y = orn_y + 30;

    if !chapter_trimmed.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            chapter_trimmed,
            right_cx,
            cursor_y,
            20.0,
            64,
            Some(text_max_w),
        );
        cursor_y += 36;
    }

    if let Some(ref prog) = progress_line {
        draw_ui_text_centered(
            buf,
            font,
            prog,
            right_cx,
            cursor_y,
            18.0,
            104,
            Some(text_max_w),
        );
    }

    // Subtle engraved-style monochrome EX LIBRIS crest ornament at bottom of right editorial panel
    let pill_w = (right_w - 110).clamp(260, 380);
    let pill_h = 44;
    let pill_x = right_cx - pill_w / 2;
    let pill_y = h - 122;
    draw_ex_libris_crest(buf, right_cx, pill_y - 54, right_w - 100, "INKWELL EDITION", font);

    // Quiet rounded wake pill near the bottom of the right page
    let pill_r = (pill_h as f32) * 0.5;
    fill_rounded_rect(
        buf,
        pill_x as f32,
        pill_y as f32,
        pill_w as f32,
        pill_h as f32,
        pill_r,
        244,
    );
    stroke_rounded_rect(
        buf,
        pill_x as f32,
        pill_y as f32,
        pill_w as f32,
        pill_h as f32,
        pill_r,
        1.5,
        184,
    );
    draw_ui_text_centered(
        buf,
        font,
        "Tap or press any key to wake",
        right_cx,
        pill_y + (pill_h - 17) / 2,
        17.0,
        76,
        Some(pill_w - 28),
    );
}

/// Draw a subtle engraved-style monochrome `EX LIBRIS · {name}` bookplate crest.
fn draw_ex_libris_crest(
    buf: &mut GrayBuffer,
    cx: i32,
    top_y: i32,
    max_w: i32,
    name: &str,
    font: Option<&UiFont>,
) {
    let trimmed = name.trim();
    let label = if trimmed.is_empty() {
        "EX LIBRIS · INKWELL EDITION".to_string()
    } else if trimmed.to_ascii_uppercase().starts_with("EX LIBRIS") {
        trimmed.to_uppercase()
    } else {
        format!("EX LIBRIS · {}", trimmed.to_uppercase())
    };

    // Engraved top rule with crisp monochrome center diamond
    let rule_half = (max_w / 2).clamp(48, 92);
    draw_hline(buf, cx - rule_half, top_y + 3, rule_half - 10, 1, 148);
    draw_hline(buf, cx + 10, top_y + 3, rule_half - 10, 1, 148);
    fill_rect(buf, cx, top_y, 1, 7, 72);
    fill_rect(buf, cx - 1, top_y + 1, 3, 5, 72);
    fill_rect(buf, cx - 2, top_y + 2, 5, 3, 72);
    fill_rect(buf, cx - 3, top_y + 3, 7, 1, 72);

    draw_ui_text_centered(
        buf,
        font,
        &label,
        cx,
        top_y + 12,
        14.0,
        80,
        Some(max_w.max(120)),
    );

    // Subtle bottom hairline rule
    let bot_half = (rule_half - 16).max(32);
    draw_hline(buf, cx - bot_half, top_y + 32, bot_half * 2, 1, 168);
}

/// Interactive actions on the end-of-book Colophon / Endpaper screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColophonAction {
    BackToPage,
    ReturnToLibrary,
    SetRating(u8),
    OpenNextInSeries,
}

#[derive(Debug, Clone, Copy)]
struct ColophonLayout {
    back_btn: (i32, i32, i32, i32),
    library_btn: (i32, i32, i32, i32),
    star_boxes: [(i32, i32, i32, i32); 5],
    next_card: Option<(i32, i32, i32, i32)>,
}

fn compute_colophon_layout_ex(width: u32, height: u32, has_next_book: bool) -> ColophonLayout {
    let w = width as i32;
    let h = height as i32;
    let landscape = h < 1200;
    let pill_h = if has_next_book && landscape { 58 } else { 64 };
    let gap = 24;
    let pill_w = ((w - 200 - gap) / 2).clamp(210, 310);
    let total_w = pill_w * 2 + gap;
    let start_x = (w - total_w) / 2;
    let pill_y = if has_next_book {
        if landscape {
            h - 144
        } else {
            h - 168
        }
    } else {
        (h - 196).max((h * 72) / 100)
    };
    let back_btn = (start_x, pill_y, pill_w, pill_h);
    let library_btn = (start_x + pill_w + gap, pill_y, pill_w, pill_h);

    let next_card = if has_next_book {
        let card_h = if landscape { 108 } else { 128 };
        let card_w = (w - 200).clamp(500, 680);
        let card_x = (w - card_w) / 2;
        let card_y = pill_y - card_h - if landscape { 20 } else { 28 };
        Some((card_x, card_y, card_w, card_h))
    } else {
        None
    };

    let star_sz = 48;
    let stars_x0 = (w - 5 * star_sz) / 2;
    let stars_y = if let Some((_, card_y, _, _)) = next_card {
        card_y - if landscape { 98 } else { 122 }
    } else {
        pill_y - (h / 9).clamp(124, 176)
    };
    let star_boxes = [
        (stars_x0, stars_y, star_sz, star_sz),
        (stars_x0 + star_sz, stars_y, star_sz, star_sz),
        (stars_x0 + star_sz * 2, stars_y, star_sz, star_sz),
        (stars_x0 + star_sz * 3, stars_y, star_sz, star_sz),
        (stars_x0 + star_sz * 4, stars_y, star_sz, star_sz),
    ];

    ColophonLayout {
        back_btn,
        library_btn,
        star_boxes,
        next_card,
    }
}

/// Render an editorial End-of-Book Colophon / Endpaper screen.
#[allow(clippy::too_many_arguments)]
pub fn render_book_colophon(
    buf: &mut GrayBuffer,
    title: &str,
    author: &str,
    total_pages: usize,
    est_minutes: u32,
    my_rating: u8,
    community_rating: Option<f32>,
    font: Option<&UiFont>,
) {
    render_book_colophon_ex(
        buf,
        title,
        author,
        total_pages,
        est_minutes,
        my_rating,
        community_rating,
        None,
        "INKWELL EDITION",
        font,
    );
}

/// Extended End-of-Book Colophon renderer with engraved Ex Libris bookplate crest
/// and optional "Up Next in Series" continuation card.
#[allow(clippy::too_many_arguments)]
pub fn render_book_colophon_ex(
    buf: &mut GrayBuffer,
    title: &str,
    author: &str,
    total_pages: usize,
    est_minutes: u32,
    my_rating: u8,
    community_rating: Option<f32>,
    next_book: Option<(&str, Option<&[u8]>)>,
    ex_libris_name: &str,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let has_next = next_book.is_some();
    let landscape = h < 1200;

    // Soft off-white paper canvas
    buf.fill(250);

    // Classic double hairline border frame
    stroke_rect(buf, 48, 48, w - 96, h - 96, 2, 36);
    stroke_rect(buf, 62, 62, w - 124, h - 124, 1, 152);

    // Engraved-style monochrome Ex Libris crest near the top of the colophon frame
    let crest_y = if landscape { 80 } else { 94 };
    draw_ex_libris_crest(buf, w / 2, crest_y, w - 220, ex_libris_name, font);

    // Centered "— FINIS —" small label
    let finis_y = if has_next {
        if landscape { 144 } else { (h * 16) / 100 }
    } else {
        (h * 22) / 100
    };
    draw_ui_text_centered(buf, font, "— FINIS —", w / 2, finis_y, 18.0, 108, None);

    // Bold Book Title
    let display_title = if title.trim().is_empty() {
        "Untitled"
    } else {
        title.trim()
    };
    let title_sz: f32 = if display_title.chars().count() > 42 || (has_next && landscape) {
        34.0
    } else {
        44.0
    };
    let line_step = (title_sz * 1.26).round() as i32;
    let max_lines = if has_next && landscape { 3 } else { 4 };
    let lines = wrap_ui_text(font, display_title, title_sz, w - 200, max_lines);
    let total_title_h = (lines.len() as i32) * line_step;
    let title_center_y = if has_next {
        if landscape {
            (h * 29) / 100
        } else {
            (h * 33) / 100
        }
    } else {
        (h * 41) / 100
    };
    let mut ty = (title_center_y - total_title_h / 2).max(finis_y + 34);
    for line in &lines {
        draw_ui_text_centered_bold(buf, font, line, w / 2, ty, title_sz, 16, Some(w - 180));
        ty += line_step;
    }

    // Muted Author name
    let mut cursor_y = ty + 12;
    if !author.trim().is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            author.trim(),
            w / 2,
            cursor_y,
            24.0,
            84,
            Some(w - 180),
        );
        cursor_y += if has_next && landscape { 36 } else { 44 };
    } else {
        cursor_y += 14;
    }

    // Delicate ornament rule
    draw_hline(buf, w / 2 - 64, cursor_y, 128, 1, 148);
    fill_rect(buf, w / 2 - 2, cursor_y - 2, 5, 5, 96);

    // Reading summary
    let summary = if est_minutes >= 60 {
        format!(
            "{} pages  ·  ~{}h {}m read",
            total_pages,
            est_minutes / 60,
            est_minutes % 60
        )
    } else if est_minutes > 0 {
        format!("{} pages  ·  ~{}m read", total_pages, est_minutes)
    } else {
        format!("{} pages", total_pages)
    };
    draw_ui_text_centered(
        buf,
        font,
        &summary,
        w / 2,
        cursor_y + 24,
        20.0,
        96,
        Some(w - 180),
    );

    let layout = compute_colophon_layout_ex(buf.width, buf.height, has_next);

    // Optional muted community rating line above the 5 interactive stars
    if let Some(c) = community_rating.filter(|&v| v.is_finite() && v > 0.0) {
        let comm_text = format!("Community · {c:.1} / 5");
        draw_ui_text_centered(
            buf,
            font,
            &comm_text,
            w / 2,
            layout.star_boxes[0].1 - 28,
            18.0,
            108,
            Some(w - 180),
        );
    }

    // Interactive row of 5 star hit-boxes (48x48 spacing, r = 15.0)
    let rated = my_rating.min(5);
    for (idx, &(bx, by, bw, bh)) in layout.star_boxes.iter().enumerate() {
        let filled = (idx as u8) + 1 <= rated;
        let gray = if filled { 18 } else { 136 };
        let cx = (bx as f32) + (bw as f32) * 0.5;
        let cy = (by as f32) + (bh as f32) * 0.5;
        draw_star_icon(buf, cx, cy, 15.0, filled, gray);
    }

    // Caption below stars
    let rating_caption = if rated > 0 {
        format!("Your rating · {rated} / 5")
    } else {
        "Tap stars to rate".to_string()
    };
    let caption_ink = if rated > 0 { 52 } else { 108 };
    draw_ui_text_centered(
        buf,
        font,
        &rating_caption,
        w / 2,
        layout.star_boxes[0].1 + layout.star_boxes[0].3 + 8,
        18.0,
        caption_ink,
        Some(w - 180),
    );

    // Optional "Up Next in Series" continuation card cleanly above the bottom pills
    if let (Some((next_title, next_cover)), Some((cx, cy, cw, ch))) = (next_book, layout.next_card)
    {
        crate::theme::draw_card_frame(buf, cx, cy, cw, ch);

        let mut text_x = cx + 22;
        if let Some(cov_bytes) = next_cover {
            let cov_h = (ch - 22).max(48);
            let cov_w = ((cov_h as f32) * 0.74).round() as i32;
            let cov_x = cx + 14;
            let cov_y = cy + (ch - cov_h) / 2;
            if draw_cover_image(buf, cov_bytes, cov_x, cov_y, cov_w, cov_h) {
                stroke_rect(buf, cov_x, cov_y, cov_w, cov_h, 1, 128);
                text_x = cov_x + cov_w + 18;
            }
        }

        let btn_w = 160;
        let btn_h = 46;
        let btn_x = cx + cw - 16 - btn_w;
        let btn_y = cy + (ch - btn_h) / 2;
        crate::theme::draw_button(
            buf,
            (btn_x, btn_y, btn_w, btn_h),
            "Read Next ›",
            19.0,
            true,
            true,
            font,
        );

        let text_max_w = (btn_x - 16 - text_x).max(80);
        let kicker_y = cy + 20;
        draw_ui_text(
            buf,
            font,
            "UP NEXT IN SERIES",
            text_x,
            kicker_y,
            14.0,
            96,
            Some(text_max_w),
        );
        let next_display = if next_title.trim().is_empty() {
            "Next Volume"
        } else {
            next_title.trim()
        };
        let next_lines = wrap_ui_text(font, next_display, 21.0, text_max_w, 2);
        for (i, line) in next_lines.iter().enumerate() {
            draw_ui_text_bold(
                buf,
                font,
                line,
                text_x,
                kicker_y + 24 + (i as i32) * 26,
                21.0,
                16,
                Some(text_max_w),
            );
        }
    }

    // Two centered modern pills: < Back to Book | Return to Library
    draw_hud_pill(buf, layout.back_btn, "‹ Back to Book", false, font);
    draw_hud_pill(buf, layout.library_btn, "Return to Library", true, font);
}

fn colophon_hit_test_with_rect(
    width: u32,
    height: u32,
    has_next_book: bool,
    x: u32,
    y: u32,
) -> Option<(ColophonAction, Option<Rect>)> {
    let layout = compute_colophon_layout_ex(width, height, has_next_book);
    let ix = x as i32;
    let iy = y as i32;
    for (idx, &star_box) in layout.star_boxes.iter().enumerate() {
        if in_rect(star_box, ix, iy) {
            return Some((
                ColophonAction::SetRating((idx + 1) as u8),
                clamp_rect(star_box, width, height),
            ));
        }
    }
    if let Some(card) = layout.next_card {
        if in_rect(card, ix, iy) {
            return Some((
                ColophonAction::OpenNextInSeries,
                clamp_rect(card, width, height),
            ));
        }
    }
    if in_rect(layout.back_btn, ix, iy) {
        return Some((
            ColophonAction::BackToPage,
            clamp_rect(layout.back_btn, width, height),
        ));
    }
    if in_rect(layout.library_btn, ix, iy) {
        return Some((
            ColophonAction::ReturnToLibrary,
            clamp_rect(layout.library_btn, width, height),
        ));
    }
    None
}

/// Hit-test a tap at `(x, y)` on the end-of-book Colophon screen.
pub fn colophon_hit_test(width: u32, height: u32, x: u32, y: u32) -> Option<ColophonAction> {
    colophon_hit_test_ex(width, height, false, x, y)
}

/// Hit-test a tap at `(x, y)` on the extended end-of-book Colophon screen.
pub fn colophon_hit_test_ex(
    width: u32,
    height: u32,
    has_next_book: bool,
    x: u32,
    y: u32,
) -> Option<ColophonAction> {
    colophon_hit_test_with_rect(width, height, has_next_book, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped Colophon pill at `(x, y)`.
pub fn colophon_hit_rect(width: u32, height: u32, x: u32, y: u32) -> Option<Rect> {
    colophon_hit_rect_ex(width, height, false, x, y)
}

/// Return the exact pixel `Rect` of the tapped extended Colophon widget at `(x, y)`.
pub fn colophon_hit_rect_ex(
    width: u32,
    height: u32,
    has_next_book: bool,
    x: u32,
    y: u32,
) -> Option<Rect> {
    colophon_hit_test_with_rect(width, height, has_next_book, x, y).and_then(|(_, r)| r)
}

/// Interactive controls for the full-screen image/map viewer (stock Kindle parity).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageViewerAction {
    Close,
    ZoomOut,
    ZoomReset,
    ZoomIn,
    Rotate,
}

#[derive(Debug, Clone, Copy)]
struct ImageViewerHudLayout {
    top_close: (i32, i32, i32, i32),
    bar: (i32, i32, i32, i32),
    zoom_out: (i32, i32, i32, i32),
    zoom_reset: (i32, i32, i32, i32),
    zoom_in: (i32, i32, i32, i32),
    rotate: (i32, i32, i32, i32),
    bottom_close: (i32, i32, i32, i32),
}

fn compute_image_viewer_hud_layout(width: u32, height: u32) -> ImageViewerHudLayout {
    let w = width as i32;
    let h = height as i32;

    // Unmistakable top-right Close pill (always visible so exiting is always 1 tap away)
    let close_w = 148;
    let close_h = 64;
    let top_close = (w - close_w - 24, 24, close_w, close_h);

    // Centered bottom floating control bar: [ - | 2.0x | + | Rotate | Close ]
    let bar_h = 64;
    let btn_sm = 78;
    let btn_zoom = 112;
    let btn_rot = 126;
    let btn_cls = 122;
    let total_w = (btn_sm * 2 + btn_zoom + btn_rot + btn_cls).min(w - 40);
    let bar_x = (w - total_w) / 2;
    let bar_y = h - bar_h - 24;

    let zoom_out = (bar_x, bar_y, btn_sm, bar_h);
    let zoom_reset = (bar_x + btn_sm, bar_y, btn_zoom, bar_h);
    let zoom_in = (bar_x + btn_sm + btn_zoom, bar_y, btn_sm, bar_h);
    let rotate = (bar_x + btn_sm * 2 + btn_zoom, bar_y, btn_rot, bar_h);
    let bottom_close = (
        bar_x + btn_sm * 2 + btn_zoom + btn_rot,
        bar_y,
        total_w - (btn_sm * 2 + btn_zoom + btn_rot),
        bar_h,
    );

    ImageViewerHudLayout {
        top_close,
        bar: (bar_x, bar_y, total_w, bar_h),
        zoom_out,
        zoom_reset,
        zoom_in,
        rotate,
        bottom_close,
    }
}

/// Render high-contrast E-Ink controls over the full-screen image/map viewer:
/// - Always-visible top-right `X Close` pill (pure white fill, 2px black border)
/// - Bottom floating toolbar (`-`, zoom readout / `Fit`, `+`, `Rotate`, `Close`)
pub fn render_image_viewer_hud(
    buf: &mut GrayBuffer,
    zoom: f32,
    rotated_90: bool,
    show_controls: bool,
    font: Option<&UiFont>,
) {
    let l = compute_image_viewer_hud_layout(buf.width, buf.height);

    // Top-right Close pill with 2px white halo + 2px black border so it pops on dark art too
    let (cx, cy, cw, ch) = l.top_close;
    fill_rect(buf, cx - 2, cy - 2, cw + 4, ch + 4, 255);
    fill_rect(buf, cx, cy, cw, ch, 255);
    stroke_rect(buf, cx, cy, cw, ch, 2, 0);
    draw_ui_text_centered_bold(buf, font, "× Close", cx + cw / 2, cy + 20, 22.0, 0, Some(cw - 16));

    if !show_controls {
        return;
    }

    // Bottom floating control bar
    let (bx, by, bw, bh) = l.bar;
    fill_rect(buf, bx - 2, by - 2, bw + 4, bh + 4, 255);
    fill_rect(buf, bx, by, bw, bh, 255);
    stroke_rect(buf, bx, by, bw, bh, 2, 0);

    // `-` Zoom Out
    let out_ink = if zoom <= 1.05 { 160 } else { 0 };
    draw_ui_text_centered_bold(
        buf,
        font,
        "−",
        l.zoom_out.0 + l.zoom_out.2 / 2,
        by + 16,
        28.0,
        out_ink,
        Some(l.zoom_out.2 - 8),
    );
    draw_vline(buf, l.zoom_reset.0, by + 10, bh - 20, 1, 0);

    // Zoom readout / Fit toggle
    let zoom_label = if zoom <= 1.05 {
        "Fit".to_string()
    } else {
        format!("{:.1}×", zoom)
    };
    draw_ui_text_centered_bold(
        buf,
        font,
        &zoom_label,
        l.zoom_reset.0 + l.zoom_reset.2 / 2,
        by + 20,
        21.0,
        0,
        Some(l.zoom_reset.2 - 8),
    );
    draw_vline(buf, l.zoom_in.0, by + 10, bh - 20, 1, 0);

    // `+` Zoom In
    let in_ink = if zoom >= 3.95 { 160 } else { 0 };
    draw_ui_text_centered_bold(
        buf,
        font,
        "+",
        l.zoom_in.0 + l.zoom_in.2 / 2,
        by + 16,
        28.0,
        in_ink,
        Some(l.zoom_in.2 - 8),
    );
    draw_vline(buf, l.rotate.0, by + 10, bh - 20, 1, 0);

    // Rotate 90° (inverted when active)
    if rotated_90 {
        fill_rect(buf, l.rotate.0 + 2, by + 2, l.rotate.2 - 4, bh - 4, 0);
    }
    draw_ui_text_centered_bold(
        buf,
        font,
        if rotated_90 { "90°" } else { "Rotate" },
        l.rotate.0 + l.rotate.2 / 2,
        by + 20,
        20.0,
        if rotated_90 { 255 } else { 0 },
        Some(l.rotate.2 - 8),
    );
    draw_vline(buf, l.bottom_close.0, by + 10, bh - 20, 1, 0);

    // Bottom Close button (inverted solid black for unmistakable exit)
    fill_rect(
        buf,
        l.bottom_close.0 + 2,
        by + 2,
        l.bottom_close.2 - 4,
        bh - 4,
        0,
    );
    draw_ui_text_centered_bold(
        buf,
        font,
        "Close",
        l.bottom_close.0 + l.bottom_close.2 / 2,
        by + 20,
        20.0,
        255,
        Some(l.bottom_close.2 - 8),
    );
}

/// Hit-test taps against the image viewer HUD controls.
/// Uses generous bezel-friendly hit zones extending to the top-right and bottom screen edges
/// so tapping either Close button never accidentally pans the zoomed image.
pub fn image_viewer_hud_hit_test(
    width: u32,
    height: u32,
    show_controls: bool,
    x: u32,
    y: u32,
) -> Option<ImageViewerAction> {
    let ix = x as i32;
    let iy = y as i32;
    let w = width as i32;
    let h = height as i32;
    let l = compute_image_viewer_hud_layout(width, height);

    // Top-right Close pill: cover the entire top-right corner generously
    if ix >= l.top_close.0 - 28 && iy <= l.top_close.1 + l.top_close.3 + 28 {
        return Some(ImageViewerAction::Close);
    }
    if !show_controls {
        return None;
    }

    // Bottom floating toolbar: extend hit band vertically from `bar.y - 22` all the way to `h`
    let bar_top = l.bar.1 - 22;
    if iy >= bar_top && iy <= h {
        if ix >= l.zoom_out.0 - 24 && ix < l.zoom_reset.0 {
            return Some(ImageViewerAction::ZoomOut);
        }
        if ix >= l.zoom_reset.0 && ix < l.zoom_in.0 {
            return Some(ImageViewerAction::ZoomReset);
        }
        if ix >= l.zoom_in.0 && ix < l.rotate.0 {
            return Some(ImageViewerAction::ZoomIn);
        }
        if ix >= l.rotate.0 && ix < l.bottom_close.0 {
            return Some(ImageViewerAction::Rotate);
        }
        if ix >= l.bottom_close.0 && ix <= (l.bottom_close.0 + l.bottom_close.2 + 32).min(w) {
            return Some(ImageViewerAction::Close);
        }
    }
    None
}

/// Interactive actions emitted by the modal text Reference Quick-Peek card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefPeekAction {
    PrevPage,
    NextPage,
    OpenFullChapter,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct RefPeekLayout {
    card: (i32, i32, i32, i32),
    close_btn: (i32, i32, i32, i32),
    header_bottom: i32,
    body_x: i32,
    body_y: i32,
    body_w: i32,
    body_h: i32,
    footer_top: i32,
    prev_btn: (i32, i32, i32, i32),
    page_cx: i32,
    next_btn: (i32, i32, i32, i32),
    open_btn: (i32, i32, i32, i32),
}

const REF_PEEK_BODY_SIZE: f32 = 22.0;
const REF_PEEK_LINE_H: i32 = 34;

fn compute_ref_peek_layout(width: u32, height: u32) -> RefPeekLayout {
    let w = width as i32;
    let h = height as i32;
    let landscape = w > h;
    let card_w = if landscape {
        (w - 220).clamp(640, 1080)
    } else {
        (w - 96).clamp(520, 960)
    };
    let card_h = if landscape {
        (h - 160).clamp(520, 880)
    } else {
        (h - 320).clamp(600, 1060)
    };
    let card_x = (w - card_w) / 2;
    let card_y = (h - card_h) / 2;
    let pad = 32;
    let header_h = 74;
    let close_sz = 48;
    let close_btn = (
        card_x + card_w - pad - close_sz,
        card_y + (header_h - close_sz) / 2,
        close_sz,
        close_sz,
    );
    let header_bottom = card_y + header_h;
    let footer_h = 76;
    let footer_top = card_y + card_h - footer_h;

    let body_x = card_x + pad;
    let body_y = header_bottom + 24;
    let body_w = (card_w - 2 * pad).max(160);
    let body_h = (footer_top - body_y - 20).max(REF_PEEK_LINE_H);

    let btn_h = 46;
    let btn_y = footer_top + (footer_h - btn_h) / 2;
    let nav_w = 112;
    let open_w = if landscape { 196 } else { 184 };
    let prev_btn = (card_x + pad, btn_y, nav_w, btn_h);
    let open_btn = (card_x + card_w - pad - open_w, btn_y, open_w, btn_h);
    let next_btn = (open_btn.0 - 16 - nav_w, btn_y, nav_w, btn_h);
    let page_cx = (prev_btn.0 + prev_btn.2 + next_btn.0) / 2;

    RefPeekLayout {
        card: (card_x, card_y, card_w, card_h),
        close_btn,
        header_bottom,
        body_x,
        body_y,
        body_w,
        body_h,
        footer_top,
        prev_btn,
        page_cx,
        next_btn,
        open_btn,
    }
}

fn wrap_ref_peek_lines(font: Option<&UiFont>, body_text: &str, max_w: i32) -> Vec<String> {
    let mut all_lines = Vec::new();
    for raw_para in body_text.split('\n') {
        let para = raw_para.trim();
        if para.is_empty() {
            if !all_lines.is_empty() && !all_lines.last().is_some_and(String::is_empty) {
                all_lines.push(String::new());
            }
            continue;
        }
        let wrapped = wrap_ui_text(font, para, REF_PEEK_BODY_SIZE, max_w, usize::MAX);
        if !all_lines.is_empty() && !all_lines.last().is_some_and(String::is_empty) {
            all_lines.push(String::new());
        }
        all_lines.extend(wrapped);
    }
    while all_lines.last().is_some_and(String::is_empty) {
        all_lines.pop();
    }
    all_lines
}

/// Render a crisp monochrome modal quick-peek overlay card for text References (glossary,
/// dramatis personae, appendices). Returns the total page count calculated from wrapped lines
/// so the caller can clamp pagination cleanly.
pub fn render_ref_peek_card(
    buf: &mut GrayBuffer,
    title: &str,
    body_text: &str,
    page: usize,
    font: Option<&UiFont>,
) -> usize {
    let l = compute_ref_peek_layout(buf.width, buf.height);
    let (cx, cy, cw, ch) = l.card;

    // Pure white card with crisp 2px solid black border (zero drop shadows)
    fill_rounded_rect(
        buf,
        cx as f32,
        cy as f32,
        cw as f32,
        ch as f32,
        crate::theme::RADIUS_CARD,
        crate::theme::BG,
    );
    stroke_rounded_rect(
        buf,
        cx as f32,
        cy as f32,
        cw as f32,
        ch as f32,
        crate::theme::RADIUS_CARD,
        crate::theme::BORDER_W,
        crate::theme::BORDER,
    );

    // Header: bold title + close pill
    let title_max_w = (l.close_btn.0 - l.body_x - 16).max(80);
    let display_title = if title.trim().is_empty() {
        "Reference"
    } else {
        title.trim()
    };
    draw_ui_text_bold(
        buf,
        font,
        display_title,
        l.body_x,
        cy + (l.header_bottom - cy - 24) / 2,
        24.0,
        crate::theme::INK,
        Some(title_max_w),
    );
    crate::theme::draw_close_button(buf, l.close_btn);
    draw_hline(
        buf,
        cx + 2,
        l.header_bottom,
        cw - 4,
        2,
        crate::theme::BORDER,
    );

    // Body: clean readable wrapped prose preserving paragraph breaks
    let lines = wrap_ref_peek_lines(font, body_text, l.body_w);
    let lines_per_page = (l.body_h / REF_PEEK_LINE_H).max(1) as usize;
    let total_pages = lines.len().div_ceil(lines_per_page).max(1);
    let cur_page = page.min(total_pages - 1);
    let start = cur_page * lines_per_page;
    let end = (start + lines_per_page).min(lines.len());

    if lines.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            "No reference text available",
            cx + cw / 2,
            l.body_y + l.body_h / 2 - 11,
            20.0,
            crate::theme::INK_MUTED,
            Some(l.body_w),
        );
    } else {
        let mut y = l.body_y;
        for line in &lines[start..end] {
            if !line.is_empty() {
                draw_ui_text(
                    buf,
                    font,
                    line,
                    l.body_x,
                    y,
                    REF_PEEK_BODY_SIZE,
                    crate::theme::INK,
                    Some(l.body_w),
                );
            }
            y += REF_PEEK_LINE_H;
        }
    }

    // Bottom bar: crisp rule + ‹ Prev | Page X of Y | Next › | Open Chapter
    draw_hline(
        buf,
        cx + 2,
        l.footer_top,
        cw - 4,
        2,
        crate::theme::BORDER,
    );
    crate::theme::draw_nav_button(
        buf,
        l.prev_btn,
        "Prev",
        false,
        total_pages > 1 && cur_page > 0,
        font,
    );
    let page_label = format!("Page {} of {}", cur_page + 1, total_pages);
    let page_max_w = (l.next_btn.0 - (l.prev_btn.0 + l.prev_btn.2) - 16).max(60);
    draw_ui_text_centered(
        buf,
        font,
        &page_label,
        l.page_cx,
        l.prev_btn.1 + (l.prev_btn.3 - 19) / 2,
        19.0,
        crate::theme::INK_MUTED,
        Some(page_max_w),
    );
    crate::theme::draw_nav_button(
        buf,
        l.next_btn,
        "Next",
        true,
        total_pages > 1 && cur_page + 1 < total_pages,
        font,
    );
    crate::theme::draw_button(
        buf,
        l.open_btn,
        "Open Chapter",
        19.0,
        true,
        true,
        font,
    );

    total_pages
}

/// Hit-test a tap at `(x, y)` on the modal Reference Quick-Peek overlay card.
pub fn ref_peek_hit_test(
    width: u32,
    height: u32,
    total_pages: usize,
    x: u32,
    y: u32,
) -> Option<RefPeekAction> {
    let l = compute_ref_peek_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if !in_rect(l.card, ix, iy) || in_rect(l.close_btn, ix, iy) {
        return Some(RefPeekAction::Close);
    }
    if in_rect(l.open_btn, ix, iy) {
        return Some(RefPeekAction::OpenFullChapter);
    }
    if total_pages > 1 {
        if in_rect(l.prev_btn, ix, iy) {
            return Some(RefPeekAction::PrevPage);
        }
        if in_rect(l.next_btn, ix, iy) {
            return Some(RefPeekAction::NextPage);
        }
    }
    None
}

/// Interactive actions emitted by the "Previously…" re-entry card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviouslyAction {
    Continue,
    Dismiss,
}

#[derive(Debug, Clone, Copy)]
struct PreviouslyLayout {
    card: (i32, i32, i32, i32),
    continue_btn: (i32, i32, i32, i32),
}

fn compute_previously_layout(width: u32, height: u32) -> PreviouslyLayout {
    let w = width as i32;
    let h = height as i32;
    let landscape = w > h;
    let card_w = if landscape {
        (w - 360).clamp(560, 820)
    } else {
        (w - 144).clamp(480, 780)
    };
    let card_h = if landscape { 430 } else { 476 };
    let card_x = (w - card_w) / 2;
    let card_y = (h - card_h) / 2;
    let btn_w = 276;
    let btn_h = 56;
    let btn_x = card_x + (card_w - btn_w) / 2;
    let btn_y = card_y + card_h - 36 - btn_h;
    PreviouslyLayout {
        card: (card_x, card_y, card_w, card_h),
        continue_btn: (btn_x, btn_y, btn_w, btn_h),
    }
}

/// Render a quiet, fine-press monochrome "Previously…" re-entry card centered over the reading page.
#[allow(clippy::too_many_arguments)]
pub fn render_previously_card(
    buf: &mut GrayBuffer,
    book_title: &str,
    chapter_title: &str,
    snippet: &str,
    progress_pct: u8,
    days_ago: u64,
    time_read_mins: u32,
    font: Option<&UiFont>,
) {
    let l = compute_previously_layout(buf.width, buf.height);
    let (cx, cy, cw, ch) = l.card;
    let pad = 44;
    let inner_w = (cw - 2 * pad).max(120);
    let center_x = cx + cw / 2;

    // Fine-press monochrome card with crisp 2px outer border + delicate 1px inset rule
    fill_rounded_rect(
        buf,
        cx as f32,
        cy as f32,
        cw as f32,
        ch as f32,
        crate::theme::RADIUS_CARD,
        crate::theme::BG,
    );
    stroke_rounded_rect(
        buf,
        cx as f32,
        cy as f32,
        cw as f32,
        ch as f32,
        crate::theme::RADIUS_CARD,
        crate::theme::BORDER_W,
        crate::theme::BORDER,
    );
    stroke_rect(buf, cx + 10, cy + 10, cw - 20, ch - 20, 1, crate::theme::RULE_SUBTLE);

    let eyebrow = match days_ago {
        0 => "PREVIOUSLY · TODAY".to_string(),
        1 => "PREVIOUSLY · 1 DAY AGO".to_string(),
        n => format!("PREVIOUSLY · {n} DAYS AGO"),
    };
    draw_ui_text_centered(
        buf,
        font,
        &eyebrow,
        center_x,
        cy + 36,
        15.0,
        crate::theme::INK_MUTED,
        Some(inner_w),
    );

    let display_book = book_title.trim();
    if !display_book.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            display_book,
            center_x,
            cy + 66,
            17.0,
            crate::theme::INK_MUTED,
            Some(inner_w),
        );
    }

    let display_ch = if chapter_title.trim().is_empty() {
        "Current Chapter"
    } else {
        chapter_title.trim()
    };
    draw_ui_text_centered_bold(
        buf,
        font,
        display_ch,
        center_x,
        cy + 98,
        26.0,
        crate::theme::INK,
        Some(inner_w),
    );

    let rule_w = (cw / 3).clamp(120, 220);
    draw_hline(buf, center_x - rule_w / 2, cy + 144, rule_w, 1, crate::theme::BORDER);

    let snip_trimmed = snippet.trim();
    let max_snip_lines = if buf.width > buf.height { 2 } else { 3 };
    if !snip_trimmed.is_empty() {
        let quoted = format!("\u{201C}{snip_trimmed}\u{201D}");
        let lines = wrap_ui_text(font, &quoted, 20.0, inner_w, max_snip_lines);
        let line_h = 30;
        let block_h = (lines.len() as i32) * line_h;
        let mut sy = cy + 168 + ((110 - block_h).max(0) / 2);
        for line in &lines {
            draw_ui_text_centered(
                buf,
                font,
                line,
                center_x,
                sy,
                20.0,
                crate::theme::INK,
                Some(inner_w),
            );
            sy += line_h;
        }
    }

    let time_str = if time_read_mins >= 60 {
        format!("{}h {}m read", time_read_mins / 60, time_read_mins % 60)
    } else if time_read_mins > 0 {
        format!("{time_read_mins}m read")
    } else {
        "Just started".to_string()
    };
    let summary = format!("{}% · {}", progress_pct.min(100), time_str);
    draw_ui_text_centered(
        buf,
        font,
        &summary,
        center_x,
        l.continue_btn.1 - 44,
        18.0,
        crate::theme::INK_MUTED,
        Some(inner_w),
    );

    crate::theme::draw_button(
        buf,
        l.continue_btn,
        "Continue Reading",
        21.0,
        true,
        true,
        font,
    );
}

/// Hit-test a tap at `(x, y)` on the "Previously…" re-entry card.
/// Tapping outside the card emits `Some(PreviouslyAction::Dismiss)`.
pub fn previously_hit_test(width: u32, height: u32, x: u32, y: u32) -> Option<PreviouslyAction> {
    let l = compute_previously_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;
    if !in_rect(l.card, ix, iy) {
        return Some(PreviouslyAction::Dismiss);
    }
    if in_rect(l.continue_btn, ix, iy) {
        return Some(PreviouslyAction::Continue);
    }
    None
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
            chapter_tick_fracs: vec![0.0, 0.25, 0.5, 0.75, 1.0],
            ..ReaderHudState::default()
        };

        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_status_bar(&mut buf, &state, None);
        // Folded paper dog-ear drew recessed gray (232) in the outer top-right triangle
        assert_eq!(
            buf.pixels[(6 * DEFAULT_WIDTH + (DEFAULT_WIDTH - 6)) as usize],
            232
        );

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

    #[test]
    fn book_colophon_renders_and_hit_tests() {
        for &(w, h) in &[(DEFAULT_WIDTH, DEFAULT_HEIGHT), (1448, 1072)] {
            let mut buf = GrayBuffer::new(w, h, 255);
            render_book_colophon(
                &mut buf,
                "Empire of Silence",
                "Christopher Ruocchio",
                612,
                510,
                3,
                Some(4.5),
                None,
            );
            // Off-white paper canvas
            assert_eq!(buf.pixels[0], 250);

            let layout = compute_colophon_layout_ex(w, h, false);
            let back_btn = layout.back_btn;
            let lib_btn = layout.library_btn;
            assert_eq!(
                colophon_hit_test(
                    w,
                    h,
                    (back_btn.0 + back_btn.2 / 2) as u32,
                    (back_btn.1 + back_btn.3 / 2) as u32,
                ),
                Some(ColophonAction::BackToPage)
            );
            assert_eq!(
                colophon_hit_test(
                    w,
                    h,
                    (lib_btn.0 + lib_btn.2 / 2) as u32,
                    (lib_btn.1 + lib_btn.3 / 2) as u32,
                ),
                Some(ColophonAction::ReturnToLibrary)
            );
            assert!(colophon_hit_rect(w, h, (lib_btn.0 + 10) as u32, (lib_btn.1 + 10) as u32).is_some());

            // Interactive 1..=5 star hit-boxes + filled vs outlined star pixels
            for (idx, &star_box) in layout.star_boxes.iter().enumerate() {
                let star_num = (idx + 1) as u8;
                let cx = (star_box.0 + star_box.2 / 2) as u32;
                let cy = (star_box.1 + star_box.3 / 2) as u32;
                assert_eq!(
                    colophon_hit_test(w, h, cx, cy),
                    Some(ColophonAction::SetRating(star_num))
                );
                assert_eq!(
                    colophon_hit_rect(w, h, cx, cy),
                    clamp_rect(star_box, w, h)
                );
                let center_px = buf.pixels[(cy * w + cx) as usize];
                if star_num <= 3 {
                    assert_eq!(center_px, 18, "star {star_num} should be filled (18)");
                } else {
                    assert_eq!(center_px, 250, "star {star_num} should be outlined");
                }
            }

            assert_eq!(colophon_hit_test(w, h, 100, 100), None);
        }

        // Unrated colophon leaves all 5 star centers untouched (250)
        let mut unrated_buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_book_colophon(
            &mut unrated_buf,
            "Dune",
            "Frank Herbert",
            520,
            420,
            0,
            None,
            None,
        );
        let layout = compute_colophon_layout_ex(DEFAULT_WIDTH, DEFAULT_HEIGHT, false);
        for &star_box in &layout.star_boxes {
            let cx = (star_box.0 + star_box.2 / 2) as u32;
            let cy = (star_box.1 + star_box.3 / 2) as u32;
            assert_eq!(unrated_buf.pixels[(cy * DEFAULT_WIDTH + cx) as usize], 250);
        }
    }

    #[test]
    fn landscape_sleep_spread_renders_warm_canvas_and_gutter() {
        let mut buf = GrayBuffer::new(1448, 1072, 0);
        render_landscape_sleep_spread(
            &mut buf,
            None,
            "Empire of Silence",
            "Christopher Ruocchio",
            Some("Sun Eater"),
            "Chapter 12",
            42,
            8100,
            None,
        );
        // Warm paper-white canvas at corner
        assert_eq!(buf.pixels[0], 252);
        // Center gutter shadow darkest line at x = 1448 / 2
        assert_eq!(buf.pixels[(100 * 1448 + 724) as usize], 214);
    }

    #[test]
    fn running_header_suppressed_on_chapter_first_page_and_floating_pills() {
        // 1. Suppress running header on page_in_chapter == 0, keep dog-ear/clock/folio; render on > 0
        let mut state = ReaderHudState {
            book_title: "Dune".into(),
            chapter_title: "Chapter 1".into(),
            page_in_book: 2,
            page_in_chapter: 0,
            pages_in_chapter: 12,
            pages_in_book: 300,
            book_paper_mode: true,
            is_bookmarked: true,
            clock_text: "09:45".into(),
            hud_visible: false,
            ..ReaderHudState::default()
        };

        let mut buf_open = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_status_bar(&mut buf_open, &state, None);

        // Center top running header band stays untouched white (255) on chapter opening page
        let header_x0 = DEFAULT_WIDTH / 2 - 100;
        let header_x1 = DEFAULT_WIDTH / 2 + 100;
        for y in 16..40 {
            for x in header_x0..header_x1 {
                assert_eq!(
                    buf_open.pixels[(y * DEFAULT_WIDTH + x) as usize],
                    255,
                    "running header should be suppressed on page_in_chapter == 0 at ({x}, {y})"
                );
            }
        }
        // Dog-ear, top-right status, and bottom folio footer are still rendered
        assert_eq!(
            buf_open.pixels[(6 * DEFAULT_WIDTH + (DEFAULT_WIDTH - 6)) as usize],
            232
        );
        let has_top_right_status = (20..40).any(|y| {
            (DEFAULT_WIDTH - 160..DEFAULT_WIDTH - 48)
                .any(|x| buf_open.pixels[(y * DEFAULT_WIDTH + x) as usize] < 255)
        });
        assert!(has_top_right_status, "top-right clock/battery must remain visible");
        let has_folio = ((DEFAULT_HEIGHT - 50)..(DEFAULT_HEIGHT - 16)).any(|y| {
            (DEFAULT_WIDTH / 2 - 80..DEFAULT_WIDTH / 2 + 80)
                .any(|x| buf_open.pixels[(y * DEFAULT_WIDTH + x) as usize] < 255)
        });
        assert!(has_folio, "bottom folio footer must remain visible");

        // On page_in_chapter > 0, running header renders in the center top band
        state.page_in_chapter = 1;
        let mut buf_next = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_status_bar(&mut buf_next, &state, None);
        let has_running_header = (18..40).any(|y| {
            (header_x0..header_x1).any(|x| buf_next.pixels[(y * DEFAULT_WIDTH + x) as usize] < 255)
        });
        assert!(has_running_header, "running header must render when page_in_chapter > 0");

        // 2. JumpBack hit-testing when HUD hidden vs visible (solo centered)
        state.jump_back_label = Some("p. 42".into());
        assert_eq!(
            hit_test(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, DEFAULT_WIDTH / 2, DEFAULT_HEIGHT - 220),
            None
        );

        state.hud_visible = true;
        let jb_solo = jump_back_pill_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state)
            .expect("jump_back pill rect should exist");
        let layout = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT);
        assert_eq!(jb_solo.1, layout.bottom_top - 64);
        assert_eq!(jb_solo.3, 48);
        assert!((180..=420).contains(&jb_solo.2));
        assert_eq!(jb_solo.0, (DEFAULT_WIDTH as i32 - jb_solo.2) / 2);

        let jb_cx = (jb_solo.0 + jb_solo.2 / 2) as u32;
        let jb_cy = (jb_solo.1 + jb_solo.3 / 2) as u32;
        assert_eq!(
            hit_test(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, jb_cx, jb_cy),
            Some(HudAction::JumpBack)
        );
        assert_eq!(
            hit_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, jb_cx, jb_cy),
            clamp_rect(jb_solo, DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );
        // Tapping outside the pill dismisses HUD
        assert_eq!(
            hit_test(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, DEFAULT_WIDTH / 2, 400),
            Some(HudAction::DismissHud)
        );

        // 3. Scrubber preview rendering alone
        let mut preview_only = state.clone();
        preview_only.jump_back_label = None;
        preview_only.scrubber_preview = Some("Ch 4 · p. 112 (45%)".into());
        let sp_solo = scrubber_preview_pill_rect(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            &preview_only,
            None,
            None,
        )
        .expect("scrubber_preview pill rect should exist");
        assert_eq!(sp_solo.1, layout.bottom_top - 58);
        assert_eq!(sp_solo.3, 44);
        assert_eq!(sp_solo.0, (DEFAULT_WIDTH as i32 - sp_solo.2) / 2);

        let mut buf_preview = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_reader_hud(&mut buf_preview, &preview_only, None);
        // Dark chip interior (fill = 0 pure black) in top padding, white text (255) across center row
        let pad_px = buf_preview.pixels
            [((sp_solo.1 + 4) as u32 * DEFAULT_WIDTH + (sp_solo.0 + sp_solo.2 / 2) as u32) as usize];
        assert_eq!(pad_px, 0);
        let has_white_preview_text = (sp_solo.1 + 12..sp_solo.1 + 32).any(|y| {
            (sp_solo.0 + 16..sp_solo.0 + sp_solo.2 - 16)
                .any(|x| buf_preview.pixels[(y as u32 * DEFAULT_WIDTH + x as u32) as usize] == 255)
        });
        assert!(has_white_preview_text, "scrubber_preview must render white text");

        // 4. Both JumpBack and Scrubber Preview simultaneously: left-aligned JumpBack + non-overlapping preview
        state.jump_back_label = Some("Chapter 12: Long Return Destination".into());
        state.scrubber_preview = Some("Chapter 18: Epilogue · p. 410 (98%)".into());
        let jb_both = jump_back_pill_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state)
            .expect("jump_back pill rect should exist with preview");
        assert_eq!(jb_both.0, PAD_X);
        let sp_both = scrubber_preview_pill_rect(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            &state,
            Some(jb_both),
            None,
        )
        .expect("scrubber_preview pill rect should exist with jump_back");
        assert!(
            jb_both.0 + jb_both.2 + 16 <= sp_both.0,
            "jump_back ({jb_both:?}) and scrubber_preview ({sp_both:?}) must never overlap"
        );
        assert!(sp_both.0 + sp_both.2 <= DEFAULT_WIDTH as i32 - PAD_X);

        let mut buf_both = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_reader_hud(&mut buf_both, &state, None);
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                &state,
                (jb_both.0 + jb_both.2 / 2) as u32,
                (jb_both.1 + jb_both.3 / 2) as u32,
            ),
            Some(HudAction::JumpBack)
        );
        assert_eq!(
            hit_rect(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                &state,
                (jb_both.0 + jb_both.2 / 2) as u32,
                (jb_both.1 + jb_both.3 / 2) as u32,
            ),
            clamp_rect(jb_both, DEFAULT_WIDTH, DEFAULT_HEIGHT)
        );
        // Empty whitespace-only strings produce no pill or JumpBack hit
        state.jump_back_label = Some("   ".into());
        state.scrubber_preview = Some(String::new());
        assert_eq!(jump_back_pill_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state), None);
        assert_eq!(
            scrubber_preview_pill_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, None, None),
            None
        );
    }

    #[test]
    fn image_viewer_hud_close_and_controls_hit_test() {
        for &(w, h) in &[(DEFAULT_WIDTH, DEFAULT_HEIGHT), (DEFAULT_HEIGHT, DEFAULT_WIDTH)] {
            let l = compute_image_viewer_hud_layout(w, h);
            // Top-right Close (center and very top-right bezel corner)
            assert_eq!(
                image_viewer_hud_hit_test(w, h, true, (l.top_close.0 + l.top_close.2 / 2) as u32, (l.top_close.1 + l.top_close.3 / 2) as u32),
                Some(ImageViewerAction::Close)
            );
            assert_eq!(
                image_viewer_hud_hit_test(w, h, false, w - 2, 2),
                Some(ImageViewerAction::Close)
            );
            // Bottom Close (center and very bottom bezel edge)
            assert_eq!(
                image_viewer_hud_hit_test(w, h, true, (l.bottom_close.0 + l.bottom_close.2 / 2) as u32, (l.bottom_close.1 + l.bottom_close.3 / 2) as u32),
                Some(ImageViewerAction::Close)
            );
            assert_eq!(
                image_viewer_hud_hit_test(w, h, true, (l.bottom_close.0 + l.bottom_close.2 / 2) as u32, h - 2),
                Some(ImageViewerAction::Close)
            );
            assert_eq!(
                image_viewer_hud_hit_test(w, h, true, (l.zoom_in.0 + l.zoom_in.2 / 2) as u32, (l.zoom_in.1 + l.zoom_in.3 / 2) as u32),
                Some(ImageViewerAction::ZoomIn)
            );
            assert_eq!(
                image_viewer_hud_hit_test(w, h, true, (l.rotate.0 + l.rotate.2 / 2) as u32, (l.rotate.1 + l.rotate.3 / 2) as u32),
                Some(ImageViewerAction::Rotate)
            );
        }
    }

    #[test]
    fn hud_hairline_ribbon_refs_snippet_and_colophon_next_book() {
        // 1. Hairline footer renders 2px full-width track (212) and fill (32) at y = h - 6
        let mut state = ReaderHudState {
            book_percent: 50,
            footer_hairline: true,
            hud_visible: false,
            ..ReaderHudState::default()
        };
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_status_bar(&mut buf, &state, None);
        let prog_y = DEFAULT_HEIGHT - 6;
        assert_eq!(buf.pixels[(prog_y * DEFAULT_WIDTH + 10) as usize], 32);
        assert_eq!(
            buf.pixels[(prog_y * DEFAULT_WIDTH + DEFAULT_WIDTH - 10) as usize],
            212
        );

        // 2. Visible HUD with has_refs, ribbon_label, jump_back_label, scrubber_preview + snippet
        state.hud_visible = true;
        state.has_refs = true;
        state.ribbon_label = Some("Ch. 3 · p. 44".into());
        state.jump_back_label = Some("p. 12".into());
        state.scrubber_preview = Some("Ch. 8 · p. 180 (50%)".into());
        state.scrubber_snippet = Some("The wind rose over the ridges as night fell across the valley.".into());
        render_reader_hud(&mut buf, &state, None);

        let l = compute_layout_for_state(DEFAULT_WIDTH, DEFAULT_HEIGHT, true);
        let refs_btn = l.refs_btn.expect("refs_btn should be present");
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                &state,
                (refs_btn.0 + refs_btn.2 / 2) as u32,
                (refs_btn.1 + refs_btn.3 / 2) as u32,
            ),
            Some(HudAction::OpenRefs)
        );
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                &state,
                (l.ribbon_btn.0 + l.ribbon_btn.2 / 2) as u32,
                (l.ribbon_btn.1 + l.ribbon_btn.3 / 2) as u32,
            ),
            Some(HudAction::ToggleRibbon)
        );
        let jb = jump_back_pill_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state);
        let sp = scrubber_preview_pill_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, jb, None);
        let rb = ribbon_pill_rect(DEFAULT_WIDTH, DEFAULT_HEIGHT, &state, jb, sp)
            .expect("ribbon pill rect should exist");
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                &state,
                (rb.0 + rb.2 / 2) as u32,
                (rb.1 + rb.3 / 2) as u32,
            ),
            Some(HudAction::JumpToRibbon)
        );

        // 3. Extended colophon with Up Next in Series card in both Portrait & Landscape
        for &(w, h) in &[(DEFAULT_WIDTH, DEFAULT_HEIGHT), (1448, 1072)] {
            let mut cbuf = GrayBuffer::new(w, h, 255);
            render_book_colophon_ex(
                &mut cbuf,
                "Empire of Silence",
                "Christopher Ruocchio",
                612,
                510,
                4,
                Some(4.5),
                Some(("Howling Dark", None)),
                "ASTER LIBRARY",
                None,
            );
            let cl = compute_colophon_layout_ex(w, h, true);
            let card = cl.next_card.expect("next_card should exist");
            assert_eq!(
                colophon_hit_test_ex(
                    w,
                    h,
                    true,
                    (card.0 + card.2 / 2) as u32,
                    (card.1 + card.3 / 2) as u32,
                ),
                Some(ColophonAction::OpenNextInSeries)
            );
            assert!(colophon_hit_rect_ex(
                w,
                h,
                true,
                (card.0 + card.2 / 2) as u32,
                (card.1 + card.3 / 2) as u32,
            )
            .is_some());
        }
    }

    #[test]
    fn ref_peek_and_previously_cards_render_and_hit_test() {
        let long_body = (0..28)
            .map(|i| format!("Paragraph {} explaining a key archival reference entry in crisp editorial prose for pagination testing.", i + 1))
            .collect::<Vec<_>>()
            .join("\n\n");

        for &(w, h) in &[(DEFAULT_WIDTH, DEFAULT_HEIGHT), (1448, 1072)] {
            let mut buf = GrayBuffer::new(w, h, 255);
            let total_pages = render_ref_peek_card(&mut buf, "Glossary", &long_body, 0, None);
            assert!(total_pages > 1, "long reference text should paginate");

            let l = compute_ref_peek_layout(w, h);
            // Outside closes
            assert_eq!(ref_peek_hit_test(w, h, total_pages, 10, 10), Some(RefPeekAction::Close));
            // Close button
            assert_eq!(
                ref_peek_hit_test(
                    w,
                    h,
                    total_pages,
                    (l.close_btn.0 + l.close_btn.2 / 2) as u32,
                    (l.close_btn.1 + l.close_btn.3 / 2) as u32,
                ),
                Some(RefPeekAction::Close)
            );
            // Prev / Next / Open Chapter
            assert_eq!(
                ref_peek_hit_test(
                    w,
                    h,
                    total_pages,
                    (l.prev_btn.0 + l.prev_btn.2 / 2) as u32,
                    (l.prev_btn.1 + l.prev_btn.3 / 2) as u32,
                ),
                Some(RefPeekAction::PrevPage)
            );
            assert_eq!(
                ref_peek_hit_test(
                    w,
                    h,
                    total_pages,
                    (l.next_btn.0 + l.next_btn.2 / 2) as u32,
                    (l.next_btn.1 + l.next_btn.3 / 2) as u32,
                ),
                Some(RefPeekAction::NextPage)
            );
            assert_eq!(
                ref_peek_hit_test(
                    w,
                    h,
                    total_pages,
                    (l.open_btn.0 + l.open_btn.2 / 2) as u32,
                    (l.open_btn.1 + l.open_btn.3 / 2) as u32,
                ),
                Some(RefPeekAction::OpenFullChapter)
            );

            // Previously card
            let mut pbuf = GrayBuffer::new(w, h, 255);
            render_previously_card(
                &mut pbuf,
                "Empire of Silence",
                "Chapter 4: The Scholiast",
                "He stood beneath the glass archway listening to the distant rain.",
                42,
                3,
                95,
                None,
            );
            let pl = compute_previously_layout(w, h);
            assert_eq!(previously_hit_test(w, h, 10, 10), Some(PreviouslyAction::Dismiss));
            assert_eq!(
                previously_hit_test(
                    w,
                    h,
                    (pl.continue_btn.0 + pl.continue_btn.2 / 2) as u32,
                    (pl.continue_btn.1 + pl.continue_btn.3 / 2) as u32,
                ),
                Some(PreviouslyAction::Continue)
            );
        }
    }
}
