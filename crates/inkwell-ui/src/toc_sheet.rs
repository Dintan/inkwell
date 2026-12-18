//! Modern Editorial Monograph Table of Contents & Bookmarks Drawer.

use crate::draw::{
    clamp_rect, draw_hline, draw_star_icon, draw_ui_text, draw_ui_text_bold,
    draw_ui_text_centered, draw_ui_text_centered_bold, draw_ui_text_right, fill_rect,
    wrap_ui_text, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

pub const TOC_ROWS_PER_PAGE: usize = 12;

const PANEL_TOP_Y: i32 = 132;
const TOP_BORDER_H: i32 = 24;
const HEADER_RAIL_H: i32 = 64;
const FOOTER_RAIL_H: i32 = 76;
const PAD_X: i32 = 40;
const CLOSE_BTN_W: i32 = 56;
const NAV_BTN_W: i32 = 144;

/// A single row in the Table of Contents drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TocRow {
    pub label: String,
    pub chapter_index: usize,
    pub start_page: usize,
}

/// A single row in the Bookmarks tab of the TOC drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkRow {
    pub chapter_index: usize,
    pub page_index: usize,
    pub label: String,
}

/// A single highlight/note entry in the unified Notebook tab of the TOC drawer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightRow {
    pub chapter_index: usize,
    pub page_index: usize,
    pub text: String,
    pub note: Option<String>,
}

/// Active tab in the Table of Contents / Notebook / References drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TocTab {
    #[default]
    Chapters,
    Bookmarks,
    Refs,
}

/// Interactive actions emitted by tapping the TOC / Notebook / Refs drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TocAction {
    SelectChapter(usize),
    SelectBookmark(usize, usize),
    SelectHighlight(usize),
    DeleteHighlight(usize),
    SelectRef(usize),
    /// Switch between Chapters (`false`) and Notebook/Bookmarks (`true`) tabs.
    SwitchTab(bool),
    /// Switch between Chapters, Notebook/Bookmarks, and Refs tabs.
    SwitchTabMode(TocTab),
    PrevPage,
    NextPage,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct TocLayout {
    top: i32,
    tab_chapters: (i32, i32, i32, i32),
    tab_bookmarks: (i32, i32, i32, i32),
    tab_refs: Option<(i32, i32, i32, i32)>,
    close_btn: (i32, i32, i32, i32),
    rows_top: i32,
    rows_bottom: i32,
    footer_top: i32,
    prev_btn: (i32, i32, i32, i32),
    next_btn: (i32, i32, i32, i32),
}

fn compute_layout_ex(width: u32, height: u32, has_refs: bool) -> TocLayout {
    let w = width as i32;
    let h = height as i32;

    let top = if w > h {
        52
    } else {
        PANEL_TOP_Y.min((h - 320).max(0))
    };
    let header_y = top + TOP_BORDER_H;
    let close_btn = (w - PAD_X - CLOSE_BTN_W, header_y + 4, CLOSE_BTN_W, CLOSE_BTN_W);

    // Underlined editorial tabs: Contents | Bookmarks | (optional Refs) along left side of header
    let (tab_chapters, tab_bookmarks, tab_refs) = if has_refs {
        let ch_w = 154;
        let bm_w = 172;
        let rf_w = 104;
        let tc = (PAD_X, header_y, ch_w, HEADER_RAIL_H);
        let tb = (tc.0 + tc.2 + 16, header_y, bm_w, HEADER_RAIL_H);
        let tr = (tb.0 + tb.2 + 16, header_y, rf_w, HEADER_RAIL_H);
        (tc, tb, Some(tr))
    } else {
        let tab_w = ((w - CLOSE_BTN_W - 2 * PAD_X - 180) / 2).clamp(150, 210);
        let tc = (PAD_X, header_y, tab_w, HEADER_RAIL_H);
        let tb = (PAD_X + tab_w + 16, header_y, tab_w, HEADER_RAIL_H);
        (tc, tb, None)
    };

    // Subtle inset hairline below header
    let rows_top = header_y + HEADER_RAIL_H + 6;

    // Editorial bottom pagination dock
    let footer_top = (h - FOOTER_RAIL_H).max(rows_top + TOC_ROWS_PER_PAGE as i32);
    let rows_bottom = footer_top - 4;

    let btn_h = 48;
    let btn_y = footer_top + (FOOTER_RAIL_H - btn_h) / 2;
    let next_btn = (w - PAD_X - NAV_BTN_W, btn_y, NAV_BTN_W, btn_h);
    let prev_btn = (next_btn.0 - 12 - NAV_BTN_W, btn_y, NAV_BTN_W, btn_h);

    TocLayout {
        top,
        tab_chapters,
        tab_bookmarks,
        tab_refs,
        close_btn,
        rows_top,
        rows_bottom,
        footer_top,
        prev_btn,
        next_btn,
    }
}

#[inline]
fn row_bounds(layout: &TocLayout, slot: usize) -> (i32, i32) {
    let avail_h = (layout.rows_bottom - layout.rows_top).max(TOC_ROWS_PER_PAGE as i32);
    let y0 = layout.rows_top + ((slot as i32) * avail_h) / (TOC_ROWS_PER_PAGE as i32);
    let y1 = layout.rows_top + (((slot + 1) as i32) * avail_h) / (TOC_ROWS_PER_PAGE as i32);
    (y0, (y1 - y0).max(1))
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Compute the TOC page index containing `current_chapter` so opening the drawer
/// automatically lands on the user's current position.
pub fn page_for_chapter(rows: &[TocRow], current_chapter: usize) -> usize {
    if rows.is_empty() {
        return 0;
    }
    if let Some(pos) = rows.iter().position(|r| r.chapter_index == current_chapter) {
        return pos / TOC_ROWS_PER_PAGE;
    }
    if let Some(pos) = rows.iter().rposition(|r| r.chapter_index <= current_chapter) {
        return pos / TOC_ROWS_PER_PAGE;
    }
    0
}

fn render_drawer_header(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    l: &TocLayout,
    active_tab: TocTab,
    item_count: usize,
) {
    let w = buf.width as i32;

    // Pure-white E-Ink sheet with crisp 2px solid black top rule
    crate::theme::draw_sheet_frame(buf, l.top);

    // High-contrast underlined tabs: Contents | Bookmarks | (optional Refs)
    let (ch_x, ch_y, ch_w, ch_h) = l.tab_chapters;
    let (bm_x, _bm_y, bm_w, _bm_h) = l.tab_bookmarks;
    let tab_text_y = ch_y + (ch_h - 24) / 2;
    let underline_y = l.rows_top - 4;

    if active_tab == TocTab::Chapters {
        draw_ui_text_bold(buf, font, "Contents", ch_x, tab_text_y, 25.0, crate::theme::INK, Some(ch_w));
        let active_w = crate::draw::measure_ui_text_bold(font, "Contents", 25.0).min(ch_w);
        fill_rect(buf, ch_x, underline_y, active_w, 4, crate::theme::INK);
    } else {
        draw_ui_text(buf, font, "Contents", ch_x, tab_text_y, 25.0, crate::theme::INK_MUTED, Some(ch_w));
    }

    if active_tab == TocTab::Bookmarks {
        draw_ui_text_bold(buf, font, "Notebook", bm_x, tab_text_y, 25.0, crate::theme::INK, Some(bm_w));
        let active_w = crate::draw::measure_ui_text_bold(font, "Notebook", 25.0).min(bm_w);
        fill_rect(buf, bm_x, underline_y, active_w, 4, crate::theme::INK);
    } else {
        draw_ui_text(buf, font, "Notebook", bm_x, tab_text_y, 25.0, crate::theme::INK_MUTED, Some(bm_w));
    }

    if let Some((rf_x, _rf_y, rf_w, _rf_h)) = l.tab_refs {
        if active_tab == TocTab::Refs {
            draw_ui_text_bold(buf, font, "Refs", rf_x, tab_text_y, 25.0, crate::theme::INK, Some(rf_w));
            let active_w = crate::draw::measure_ui_text_bold(font, "Refs", 25.0).min(rf_w);
            fill_rect(buf, rf_x, underline_y, active_w, 4, crate::theme::INK);
        } else {
            draw_ui_text(buf, font, "Refs", rf_x, tab_text_y, 25.0, crate::theme::INK_MUTED, Some(rf_w));
        }
    }

    let hdr_text_y = ch_y + (ch_h - 19) / 2;
    let noun = match active_tab {
        TocTab::Bookmarks => {
            if item_count == 1 { "entry" } else { "entries" }
        }
        TocTab::Refs => {
            if item_count == 1 { "ref" } else { "refs" }
        }
        TocTab::Chapters => {
            if item_count == 1 { "chapter" } else { "chapters" }
        }
    };
    let items_label = format!("{} {}", item_count, noun);
    draw_ui_text_right(
        buf,
        font,
        &items_label,
        l.close_btn.0 - 22,
        hdr_text_y,
        19.0,
        crate::theme::INK_MUTED,
        None,
    );

    crate::theme::draw_close_button(buf, l.close_btn);

    // Crisp 2px solid black header divider
    draw_hline(buf, PAD_X, l.rows_top - 2, w - 2 * PAD_X, 2, crate::theme::BORDER);
}

fn render_drawer_footer(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    l: &TocLayout,
    page: usize,
    total_pages: usize,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;

    fill_rect(buf, 0, l.footer_top, w, h - l.footer_top, crate::theme::BG);
    draw_hline(buf, PAD_X, l.footer_top, w - 2 * PAD_X, 2, crate::theme::BORDER);

    let footer_text_y = l.footer_top + (FOOTER_RAIL_H - 20) / 2;
    let page_str = format!("Page {} of {}", page + 1, total_pages);
    draw_ui_text_bold(buf, font, &page_str, PAD_X, footer_text_y, 20.0, crate::theme::INK, None);

    if total_pages > 1 {
        crate::theme::draw_nav_button(buf, l.prev_btn, "Prev", false, page > 0, font);
        crate::theme::draw_nav_button(buf, l.next_btn, "Next", true, page + 1 < total_pages, font);
    }
}

/// Render the Brutalist × Bauhaus Table of Contents drawer over `buf`.
pub fn render_toc_sheet(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    rows: &[TocRow],
    current_chapter: usize,
    toc_page: usize,
) {
    render_toc_sheet_ex(buf, font, rows, current_chapter, toc_page, false);
}

/// Extended Table of Contents drawer renderer that optionally shows the 3rd `Refs` tab in the header.
pub fn render_toc_sheet_ex(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    rows: &[TocRow],
    current_chapter: usize,
    toc_page: usize,
    has_refs: bool,
) {
    render_toc_rows_sheet(
        buf,
        font,
        rows,
        current_chapter,
        toc_page,
        TocTab::Chapters,
        has_refs,
        "No table of contents",
    );
}

/// Render the References (Maps / Glossary / Dramatis Personae / Appendix) tab of the TOC drawer.
pub fn render_refs_sheet(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    refs: &[TocRow],
    current_chapter: usize,
    toc_page: usize,
) {
    render_toc_rows_sheet(
        buf,
        font,
        refs,
        current_chapter,
        toc_page,
        TocTab::Refs,
        true,
        "No references",
    );
}

#[allow(clippy::too_many_arguments)]
fn render_toc_rows_sheet(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    rows: &[TocRow],
    current_chapter: usize,
    toc_page: usize,
    active_tab: TocTab,
    has_refs: bool,
    empty_label: &str,
) {
    let w = buf.width as i32;
    let l = compute_layout_ex(buf.width, buf.height, has_refs);

    render_drawer_header(buf, font, &l, active_tab, rows.len());

    // --- Chapter / Ref Rows (12 slots separated by 1px black horizontal hairlines) ---
    let total_pages = rows.len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
    let page = toc_page.min(total_pages - 1);
    let start = page * TOC_ROWS_PER_PAGE;
    let end = (start + TOC_ROWS_PER_PAGE).min(rows.len());

    if rows.is_empty() {
        let mid_y = (l.rows_top + l.rows_bottom) / 2 - 12;
        draw_ui_text_centered(
            buf,
            font,
            empty_label,
            w / 2,
            mid_y,
            22.0,
            104,
            None,
        );
    } else {
        for slot in 0..TOC_ROWS_PER_PAGE {
            let (ry, rh) = row_bounds(&l, slot);
            let global_idx = start + slot;

            if global_idx < end {
                let row = &rows[global_idx];
                let is_active = row.chapter_index == current_chapter;

                if is_active {
                    // Crisp 2px solid black frame + 6px solid black left accent bar (zero gray wash!)
                    crate::theme::draw_active_row_frame(
                        buf,
                        PAD_X - 16,
                        ry + 4,
                        w - 2 * (PAD_X - 16),
                        (rh - 8).max(24),
                    );
                }

                // Main chapter label + crisp dot-leaders & right-aligned page number
                let label_x = PAD_X + if is_active { 6 } else { 0 };
                let label_y = ry + (rh - 22) / 2;
                let fg = crate::theme::INK;

                if row.start_page > 0 {
                    let page_str = row.start_page.to_string();
                    let page_w = crate::draw::measure_ui_text(font, &page_str, 20.0);
                    let page_fg = if is_active { crate::theme::INK } else { crate::theme::INK_MUTED };
                    let page_y = ry + (rh - 20) / 2;
                    draw_ui_text_right(buf, font, &page_str, w - PAD_X, page_y, 20.0, page_fg, None);

                    let right_edge = if is_active {
                        let badge_w = 88;
                        let badge_h = 26;
                        let badge_x = w - PAD_X - page_w - 16 - badge_w;
                        let badge_y = ry + (rh - badge_h) / 2;
                        crate::theme::draw_badge(buf, (badge_x, badge_y, badge_w, badge_h), "READING", 13.0, true, font);
                        badge_x - 14
                    } else {
                        w - PAD_X - page_w - 16
                    };

                    let label_max_w = (right_edge - label_x).max(80);
                    let title_w = if is_active {
                        draw_ui_text_bold(buf, font, &row.label, label_x, label_y, 22.0, fg, Some(label_max_w));
                        crate::draw::measure_ui_text_bold(font, &row.label, 22.0).min(label_max_w)
                    } else {
                        draw_ui_text(buf, font, &row.label, label_x, label_y, 22.0, fg, Some(label_max_w));
                        crate::draw::measure_ui_text(font, &row.label, 22.0).min(label_max_w)
                    };

                    // Crisp printed dot-leaders
                    let mut dot_x = label_x + title_w + 16;
                    let dot_y = ry + rh / 2 + 4;
                    let dot_fg = crate::theme::RULE_SUBTLE;
                    while dot_x + 2 < right_edge {
                        fill_rect(buf, dot_x, dot_y, 2, 2, dot_fg);
                        dot_x += 12;
                    }
                } else {
                    let right_reserve = if is_active { 120 } else { PAD_X };
                    let label_max_w = (w - label_x - right_reserve).max(80);
                    if is_active {
                        draw_ui_text_bold(buf, font, &row.label, label_x, label_y, 22.0, fg, Some(label_max_w));
                        let badge_w = 88;
                        let badge_h = 26;
                        let badge_x = w - PAD_X - badge_w;
                        let badge_y = ry + (rh - badge_h) / 2;
                        crate::theme::draw_badge(buf, (badge_x, badge_y, badge_w, badge_h), "READING", 13.0, true, font);
                    } else {
                        draw_ui_text(buf, font, &row.label, label_x, label_y, 22.0, fg, Some(label_max_w));
                    }
                }

                // Crisp row separator
                if slot + 1 < TOC_ROWS_PER_PAGE && global_idx + 1 < end && !is_active {
                    let next_active = rows[global_idx + 1].chapter_index == current_chapter;
                    if !next_active {
                        draw_hline(buf, PAD_X, ry + rh - 1, w - 2 * PAD_X, 1, crate::theme::RULE_SUBTLE);
                    }
                }
            }
        }
    }

    render_drawer_footer(buf, font, &l, page, total_pages);
}

/// Render the Bookmarks tab of the TOC drawer over `buf`.
pub fn render_bookmarks_sheet(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
) {
    render_bookmarks_sheet_ex(buf, font, bookmarks, toc_page, false);
}

/// Extended Bookmarks tab renderer that optionally shows the 3rd `Refs` tab in the header.
pub fn render_bookmarks_sheet_ex(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
    has_refs: bool,
) {
    let w = buf.width as i32;
    let l = compute_layout_ex(buf.width, buf.height, has_refs);

    render_drawer_header(buf, font, &l, TocTab::Bookmarks, bookmarks.len());

    let total_pages = bookmarks.len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
    let page = toc_page.min(total_pages - 1);
    let start = page * TOC_ROWS_PER_PAGE;
    let end = (start + TOC_ROWS_PER_PAGE).min(bookmarks.len());

    if bookmarks.is_empty() {
        let mid_y = (l.rows_top + l.rows_bottom) / 2 - 12;
        draw_ui_text_centered(
            buf,
            font,
            "No bookmarks yet",
            w / 2,
            mid_y,
            22.0,
            104,
            None,
        );
    } else {
        for slot in 0..TOC_ROWS_PER_PAGE {
            let (ry, rh) = row_bounds(&l, slot);
            let global_idx = start + slot;

            if global_idx < end {
                let bm = &bookmarks[global_idx];
                let loc_label = format!("Ch. {} · p. {}", bm.chapter_index + 1, bm.page_index + 1);
                let loc_w = crate::draw::measure_ui_text(font, &loc_label, 18.0);
                let label_x = PAD_X;
                let label_max_w = (w - label_x - loc_w - PAD_X - 24).max(80);
                let label_y = ry + (rh - 22) / 2;
                draw_ui_text(
                    buf,
                    font,
                    &bm.label,
                    label_x,
                    label_y,
                    22.0,
                    24,
                    Some(label_max_w),
                );
                draw_ui_text_right(
                    buf,
                    font,
                    &loc_label,
                    w - PAD_X,
                    ry + (rh - 18) / 2,
                    18.0,
                    104,
                    None,
                );

                if slot + 1 < TOC_ROWS_PER_PAGE && global_idx + 1 < end {
                    draw_hline(buf, PAD_X, ry + rh - 1, w - 2 * PAD_X, 1, 228);
                }
            }
        }
    }

    render_drawer_footer(buf, font, &l, page, total_pages);
}

fn hit_test_header_tabs(
    l: &TocLayout,
    buf_w: u32,
    buf_h: u32,
    ix: i32,
    iy: i32,
    has_refs: bool,
) -> Option<(TocAction, Option<Rect>)> {
    if in_rect(l.tab_chapters, ix, iy) {
        let act = if has_refs {
            TocAction::SwitchTabMode(TocTab::Chapters)
        } else {
            TocAction::SwitchTab(false)
        };
        return Some((act, clamp_rect(l.tab_chapters, buf_w, buf_h)));
    }
    if in_rect(l.tab_bookmarks, ix, iy) {
        let act = if has_refs {
            TocAction::SwitchTabMode(TocTab::Bookmarks)
        } else {
            TocAction::SwitchTab(true)
        };
        return Some((act, clamp_rect(l.tab_bookmarks, buf_w, buf_h)));
    }
    if let Some(tr) = l.tab_refs {
        if in_rect(tr, ix, iy) {
            return Some((
                TocAction::SwitchTabMode(TocTab::Refs),
                clamp_rect(tr, buf_w, buf_h),
            ));
        }
    }
    None
}

fn hit_test_with_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    rows: &[TocRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<(TocAction, Option<Rect>)> {
    let l = compute_layout_ex(buf_w, buf_h, has_refs);
    let ix = x as i32;
    let iy = y as i32;

    // Tapping above the drawer closes it without flashing a widget rect
    if iy < l.top {
        return Some((TocAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((TocAction::Close, clamp_rect(l.close_btn, buf_w, buf_h)));
    }
    if let Some(tab_hit) = hit_test_header_tabs(&l, buf_w, buf_h, ix, iy, has_refs) {
        return Some(tab_hit);
    }

    let total_pages = rows.len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
    let page = toc_page.min(total_pages - 1);

    // Pagination buttons
    if total_pages > 1 {
        if page > 0 && in_rect(l.prev_btn, ix, iy) {
            return Some((TocAction::PrevPage, clamp_rect(l.prev_btn, buf_w, buf_h)));
        }
        if page + 1 < total_pages && in_rect(l.next_btn, ix, iy) {
            return Some((TocAction::NextPage, clamp_rect(l.next_btn, buf_w, buf_h)));
        }
    }

    // Chapter rows
    if iy >= l.rows_top && iy < l.rows_bottom {
        let start = page * TOC_ROWS_PER_PAGE;
        let end = (start + TOC_ROWS_PER_PAGE).min(rows.len());
        for slot in 0..(end - start) {
            let (ry, rh) = row_bounds(&l, slot);
            if iy >= ry && iy < ry + rh {
                return Some((
                    TocAction::SelectChapter(rows[start + slot].chapter_index),
                    clamp_rect((0, ry, buf_w as i32, rh), buf_w, buf_h),
                ));
            }
        }
    }

    None
}

/// Hit-test a tap at `(x, y)` on the Table of Contents drawer.
pub fn hit_test(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    rows: &[TocRow],
    toc_page: usize,
) -> Option<TocAction> {
    hit_test_ex(buf_w, buf_h, x, y, rows, toc_page, false)
}

/// Extended hit-test on the Table of Contents drawer with optional `Refs` header tab.
pub fn hit_test_ex(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    rows: &[TocRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<TocAction> {
    hit_test_with_rect(buf_w, buf_h, x, y, rows, toc_page, has_refs).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped TOC row, close button, or pagination cell.
pub fn hit_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    rows: &[TocRow],
    toc_page: usize,
) -> Option<Rect> {
    hit_rect_ex(buf_w, buf_h, x, y, rows, toc_page, false)
}

/// Extended hit-rect on the Table of Contents drawer with optional `Refs` header tab.
pub fn hit_rect_ex(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    rows: &[TocRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<Rect> {
    hit_test_with_rect(buf_w, buf_h, x, y, rows, toc_page, has_refs).and_then(|(_, r)| r)
}

fn bookmarks_hit_test_with_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<(TocAction, Option<Rect>)> {
    let l = compute_layout_ex(buf_w, buf_h, has_refs);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.top {
        return Some((TocAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((TocAction::Close, clamp_rect(l.close_btn, buf_w, buf_h)));
    }
    if let Some(tab_hit) = hit_test_header_tabs(&l, buf_w, buf_h, ix, iy, has_refs) {
        return Some(tab_hit);
    }

    let total_pages = bookmarks.len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
    let page = toc_page.min(total_pages - 1);

    if total_pages > 1 {
        if page > 0 && in_rect(l.prev_btn, ix, iy) {
            return Some((TocAction::PrevPage, clamp_rect(l.prev_btn, buf_w, buf_h)));
        }
        if page + 1 < total_pages && in_rect(l.next_btn, ix, iy) {
            return Some((TocAction::NextPage, clamp_rect(l.next_btn, buf_w, buf_h)));
        }
    }

    if iy >= l.rows_top && iy < l.rows_bottom {
        let start = page * TOC_ROWS_PER_PAGE;
        let end = (start + TOC_ROWS_PER_PAGE).min(bookmarks.len());
        for slot in 0..(end - start) {
            let (ry, rh) = row_bounds(&l, slot);
            if iy >= ry && iy < ry + rh {
                let bm = &bookmarks[start + slot];
                return Some((
                    TocAction::SelectBookmark(bm.chapter_index, bm.page_index),
                    clamp_rect((0, ry, buf_w as i32, rh), buf_w, buf_h),
                ));
            }
        }
    }

    None
}

/// Hit-test a tap at `(x, y)` on the Bookmarks tab of the TOC drawer.
pub fn bookmarks_hit_test(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
) -> Option<TocAction> {
    bookmarks_hit_test_ex(buf_w, buf_h, x, y, bookmarks, toc_page, false)
}

/// Extended hit-test on the Bookmarks tab with optional `Refs` header tab.
pub fn bookmarks_hit_test_ex(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<TocAction> {
    bookmarks_hit_test_with_rect(buf_w, buf_h, x, y, bookmarks, toc_page, has_refs).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped Bookmarks row, tab, close button, or pagination cell.
pub fn bookmarks_hit_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
) -> Option<Rect> {
    bookmarks_hit_rect_ex(buf_w, buf_h, x, y, bookmarks, toc_page, false)
}

/// Extended hit-rect on the Bookmarks tab with optional `Refs` header tab.
pub fn bookmarks_hit_rect_ex(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<Rect> {
    bookmarks_hit_test_with_rect(buf_w, buf_h, x, y, bookmarks, toc_page, has_refs)
        .and_then(|(_, r)| r)
}

fn refs_hit_test_with_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    refs: &[TocRow],
    toc_page: usize,
) -> Option<(TocAction, Option<Rect>)> {
    let l = compute_layout_ex(buf_w, buf_h, true);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.top {
        return Some((TocAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((TocAction::Close, clamp_rect(l.close_btn, buf_w, buf_h)));
    }
    if let Some(tab_hit) = hit_test_header_tabs(&l, buf_w, buf_h, ix, iy, true) {
        return Some(tab_hit);
    }

    let total_pages = refs.len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
    let page = toc_page.min(total_pages - 1);

    if total_pages > 1 {
        if page > 0 && in_rect(l.prev_btn, ix, iy) {
            return Some((TocAction::PrevPage, clamp_rect(l.prev_btn, buf_w, buf_h)));
        }
        if page + 1 < total_pages && in_rect(l.next_btn, ix, iy) {
            return Some((TocAction::NextPage, clamp_rect(l.next_btn, buf_w, buf_h)));
        }
    }

    if iy >= l.rows_top && iy < l.rows_bottom {
        let start = page * TOC_ROWS_PER_PAGE;
        let end = (start + TOC_ROWS_PER_PAGE).min(refs.len());
        for slot in 0..(end - start) {
            let (ry, rh) = row_bounds(&l, slot);
            if iy >= ry && iy < ry + rh {
                return Some((
                    TocAction::SelectRef(refs[start + slot].chapter_index),
                    clamp_rect((0, ry, buf_w as i32, rh), buf_w, buf_h),
                ));
            }
        }
    }

    None
}

/// Hit-test a tap at `(x, y)` on the Refs tab of the TOC drawer.
pub fn refs_hit_test(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    refs: &[TocRow],
    toc_page: usize,
) -> Option<TocAction> {
    refs_hit_test_with_rect(buf_w, buf_h, x, y, refs, toc_page).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped Refs row, tab, close button, or pagination cell.
pub fn refs_hit_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    refs: &[TocRow],
    toc_page: usize,
) -> Option<Rect> {
    refs_hit_test_with_rect(buf_w, buf_h, x, y, refs, toc_page).and_then(|(_, r)| r)
}

#[derive(Debug, Clone, Copy)]
enum NotebookItemRef {
    Bookmark(usize),
    Highlight(usize),
}

const NOTEBOOK_DEL_SZ: i32 = 44;

fn paginate_notebook(
    bookmarks: &[BookmarkRow],
    highlights: &[HighlightRow],
    avail_h: i32,
    landscape: bool,
) -> Vec<Vec<(NotebookItemRef, i32)>> {
    let bm_h = if landscape { 62 } else { 68 };
    let hl_h = if landscape { 104 } else { 112 };
    let hl_note_h = if landscape { 130 } else { 140 };
    let max_h = avail_h.max(hl_note_h);

    let mut pages: Vec<Vec<(NotebookItemRef, i32)>> = Vec::new();
    let mut cur: Vec<(NotebookItemRef, i32)> = Vec::new();
    let mut used = 0;

    let mut push = |item: NotebookItemRef, h: i32| {
        if !cur.is_empty() && used + h > max_h {
            pages.push(std::mem::take(&mut cur));
            used = 0;
        }
        cur.push((item, h));
        used += h;
    };

    for i in 0..bookmarks.len() {
        push(NotebookItemRef::Bookmark(i), bm_h);
    }
    for (i, hl) in highlights.iter().enumerate() {
        let has_note = hl.note.as_deref().map(str::trim).is_some_and(|s| !s.is_empty());
        push(
            NotebookItemRef::Highlight(i),
            if has_note { hl_note_h } else { hl_h },
        );
    }

    if !cur.is_empty() {
        pages.push(cur);
    }
    pages
}

#[inline]
fn highlight_delete_rect(w: i32, ry: i32, rh: i32) -> (i32, i32, i32, i32) {
    (w - PAD_X - NOTEBOOK_DEL_SZ, ry + (rh - NOTEBOOK_DEL_SZ) / 2, NOTEBOOK_DEL_SZ, NOTEBOOK_DEL_SZ)
}

/// Render the unified "Notebook" tab containing both saved Bookmarks and Highlights/Notes
/// cleanly paginated in a single monochrome editorial list.
pub fn render_notebook_sheet(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    bookmarks: &[BookmarkRow],
    highlights: &[HighlightRow],
    toc_page: usize,
    has_refs: bool,
) {
    let w = buf.width as i32;
    let l = compute_layout_ex(buf.width, buf.height, has_refs);
    let total_entries = bookmarks.len() + highlights.len();

    render_drawer_header(buf, font, &l, TocTab::Bookmarks, total_entries);

    let avail_h = (l.rows_bottom - l.rows_top).max(120);
    let landscape = buf.width > buf.height;
    let pages = paginate_notebook(bookmarks, highlights, avail_h, landscape);
    let total_pages = pages.len().max(1);
    let page = toc_page.min(total_pages - 1);

    if total_entries == 0 {
        let mid_y = (l.rows_top + l.rows_bottom) / 2 - 12;
        draw_ui_text_centered(
            buf,
            font,
            "No bookmarks or highlights yet",
            w / 2,
            mid_y,
            22.0,
            crate::theme::INK_MUTED,
            None,
        );
    } else if let Some(items) = pages.get(page) {
        let mut ry = l.rows_top;
        for (slot, &(item, rh)) in items.iter().enumerate() {
            match item {
                NotebookItemRef::Bookmark(idx) => {
                    let bm = &bookmarks[idx];
                    let loc_label =
                        format!("Ch. {} · p. {}", bm.chapter_index + 1, bm.page_index + 1);
                    let loc_w = crate::draw::measure_ui_text(font, &loc_label, 18.0);
                    let star_r = 7.5_f32;
                    let star_cx = (PAD_X as f32) + star_r + 2.0;
                    let star_cy = (ry + rh / 2) as f32;
                    draw_star_icon(buf, star_cx, star_cy, star_r, true, crate::theme::INK);

                    let label_x = PAD_X + 28;
                    let label_max_w = (w - label_x - loc_w - PAD_X - 24).max(80);
                    let label_y = ry + (rh - 22) / 2;
                    draw_ui_text_bold(
                        buf,
                        font,
                        &bm.label,
                        label_x,
                        label_y,
                        21.0,
                        crate::theme::INK,
                        Some(label_max_w),
                    );
                    draw_ui_text_right(
                        buf,
                        font,
                        &loc_label,
                        w - PAD_X,
                        ry + (rh - 18) / 2,
                        18.0,
                        crate::theme::INK_MUTED,
                        None,
                    );
                }
                NotebookItemRef::Highlight(idx) => {
                    let hl = &highlights[idx];
                    let del_rect = highlight_delete_rect(w, ry, rh);
                    // Crisp 4px black vertical accent rule marking a quoted highlight
                    fill_rect(buf, PAD_X, ry + 14, 4, (rh - 28).max(18), crate::theme::INK);

                    let content_x = PAD_X + 18;
                    let content_max_w = (del_rect.0 - content_x - 20).max(100);
                    let loc_label =
                        format!("Ch. {} · p. {}", hl.chapter_index + 1, hl.page_index + 1);

                    // Quoted text wrapped to 2 lines
                    let quote = format!("\u{201C}{}\u{201D}", hl.text.trim());
                    let q_lines = wrap_ui_text(font, &quote, 19.0, content_max_w, 2);
                    let mut cy = ry + 12;
                    for line in &q_lines {
                        draw_ui_text(
                            buf,
                            font,
                            line,
                            content_x,
                            cy,
                            19.0,
                            crate::theme::INK,
                            Some(content_max_w),
                        );
                        cy += 24;
                    }

                    // Optional muted note line
                    if let Some(note) = hl.note.as_deref().map(str::trim).filter(|s| !s.is_empty())
                    {
                        draw_ui_text(
                            buf,
                            font,
                            note,
                            content_x,
                            cy + 2,
                            17.0,
                            crate::theme::INK_MUTED,
                            Some(content_max_w),
                        );
                        cy += 24;
                    }

                    draw_ui_text(
                        buf,
                        font,
                        &loc_label,
                        content_x,
                        (cy + 2).min(ry + rh - 24),
                        16.0,
                        crate::theme::INK_MUTED,
                        Some(content_max_w),
                    );

                    // Compact bordered `×` delete button on the right
                    let _ = crate::theme::draw_icon_button_frame(buf, del_rect, false);
                    draw_ui_text_centered_bold(
                        buf,
                        font,
                        "×",
                        del_rect.0 + del_rect.2 / 2,
                        del_rect.1 + (del_rect.3 - 22) / 2,
                        22.0,
                        crate::theme::INK,
                        None,
                    );
                }
            }

            if slot + 1 < items.len() {
                draw_hline(
                    buf,
                    PAD_X,
                    ry + rh - 1,
                    w - 2 * PAD_X,
                    1,
                    crate::theme::RULE_SUBTLE,
                );
            }
            ry += rh;
        }
    }

    render_drawer_footer(buf, font, &l, page, total_pages);
}

fn notebook_hit_test_with_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    highlights: &[HighlightRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<(TocAction, Option<Rect>)> {
    let w = buf_w as i32;
    let l = compute_layout_ex(buf_w, buf_h, has_refs);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.top {
        return Some((TocAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((TocAction::Close, clamp_rect(l.close_btn, buf_w, buf_h)));
    }
    if let Some(tab_hit) = hit_test_header_tabs(&l, buf_w, buf_h, ix, iy, has_refs) {
        return Some(tab_hit);
    }

    let avail_h = (l.rows_bottom - l.rows_top).max(120);
    let landscape = buf_w > buf_h;
    let pages = paginate_notebook(bookmarks, highlights, avail_h, landscape);
    let total_pages = pages.len().max(1);
    let page = toc_page.min(total_pages - 1);

    if total_pages > 1 {
        if page > 0 && in_rect(l.prev_btn, ix, iy) {
            return Some((TocAction::PrevPage, clamp_rect(l.prev_btn, buf_w, buf_h)));
        }
        if page + 1 < total_pages && in_rect(l.next_btn, ix, iy) {
            return Some((TocAction::NextPage, clamp_rect(l.next_btn, buf_w, buf_h)));
        }
    }

    if iy >= l.rows_top && iy < l.rows_bottom {
        if let Some(items) = pages.get(page) {
            let mut ry = l.rows_top;
            for &(item, rh) in items {
                if iy >= ry && iy < ry + rh {
                    return match item {
                        NotebookItemRef::Bookmark(idx) => {
                            let bm = &bookmarks[idx];
                            Some((
                                TocAction::SelectBookmark(bm.chapter_index, bm.page_index),
                                clamp_rect((0, ry, w, rh), buf_w, buf_h),
                            ))
                        }
                        NotebookItemRef::Highlight(idx) => {
                            let del_rect = highlight_delete_rect(w, ry, rh);
                            if in_rect(del_rect, ix, iy) {
                                Some((
                                    TocAction::DeleteHighlight(idx),
                                    clamp_rect(del_rect, buf_w, buf_h),
                                ))
                            } else {
                                Some((
                                    TocAction::SelectHighlight(idx),
                                    clamp_rect((0, ry, w, rh), buf_w, buf_h),
                                ))
                            }
                        }
                    };
                }
                ry += rh;
            }
        }
    }

    None
}

/// Hit-test a tap at `(x, y)` on the unified Notebook tab of the TOC drawer.
#[allow(clippy::too_many_arguments)]
pub fn notebook_hit_test(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    highlights: &[HighlightRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<TocAction> {
    notebook_hit_test_with_rect(buf_w, buf_h, x, y, bookmarks, highlights, toc_page, has_refs)
        .map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped Notebook item, delete button, tab, close, or pagination button.
#[allow(clippy::too_many_arguments)]
pub fn notebook_hit_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    highlights: &[HighlightRow],
    toc_page: usize,
    has_refs: bool,
) -> Option<Rect> {
    notebook_hit_test_with_rect(buf_w, buf_h, x, y, bookmarks, highlights, toc_page, has_refs)
        .and_then(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

    fn sample_rows(count: usize) -> Vec<TocRow> {
        (0..count)
            .map(|i| TocRow {
                label: format!("Chapter {:02}: The Long Journey", i + 1),
                chapter_index: i + 2, // offset by 2 to verify chapter_index != row_index
                start_page: i * 18 + 1,
            })
            .collect()
    }

    #[test]
    fn toc_page_for_chapter_and_hit_testing() {
        let rows = sample_rows(30); // 3 pages (12 + 12 + 6)

        // page_for_chapter auto-scrolls to exact chapter page
        assert_eq!(page_for_chapter(&rows, 2), 0);
        assert_eq!(page_for_chapter(&rows, 13), 0); // row index 11 -> page 0
        assert_eq!(page_for_chapter(&rows, 14), 1); // row index 12 -> page 1
        assert_eq!(page_for_chapter(&rows, 26), 2); // row index 24 -> page 2
        assert_eq!(page_for_chapter(&[], 5), 0);

        // Render smoke test across pages with active chapter highlighted
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_toc_sheet(&mut buf, None, &rows, 14, 1);

        let l = compute_layout_ex(DEFAULT_WIDTH, DEFAULT_HEIGHT, false);

        // Close button hit-test
        let close = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            (l.close_btn.0 + 20) as u32,
            (l.close_btn.1 + 20) as u32,
            &rows,
            1,
        );
        assert_eq!(close, Some(TocAction::Close));

        // Tap above panel closes drawer
        let above = hit_test(DEFAULT_WIDTH, DEFAULT_HEIGHT, 200, 40, &rows, 1);
        assert_eq!(above, Some(TocAction::Close));

        // Row selection on page 1, slot 2 -> row index 14 -> chapter_index 16
        let (ry, rh) = row_bounds(&l, 2);
        let select = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            300,
            (ry + rh / 2) as u32,
            &rows,
            1,
        );
        assert_eq!(select, Some(TocAction::SelectChapter(16)));

        // Pagination: page 0 has NextPage, no PrevPage
        let next_p0 = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            (l.next_btn.0 + 30) as u32,
            (l.next_btn.1 + 20) as u32,
            &rows,
            0,
        );
        assert_eq!(next_p0, Some(TocAction::NextPage));

        let prev_p0 = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            (l.prev_btn.0 + 30) as u32,
            (l.prev_btn.1 + 20) as u32,
            &rows,
            0,
        );
        assert_eq!(prev_p0, None);

        // Pagination: page 1 has both PrevPage and NextPage
        let prev_p1 = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            (l.prev_btn.0 + 30) as u32,
            (l.prev_btn.1 + 20) as u32,
            &rows,
            1,
        );
        assert_eq!(prev_p1, Some(TocAction::PrevPage));

        // Pagination: last page (page 2) has PrevPage, no NextPage
        let next_p2 = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            (l.next_btn.0 + 30) as u32,
            (l.next_btn.1 + 20) as u32,
            &rows,
            2,
        );
        assert_eq!(next_p2, None);

        // Bookmarks tab switching and bookmark selection
        let switch_bm = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            (l.tab_bookmarks.0 + 30) as u32,
            (l.tab_bookmarks.1 + 20) as u32,
            &rows,
            0,
        );
        assert_eq!(switch_bm, Some(TocAction::SwitchTab(true)));

        let bms = vec![BookmarkRow {
            chapter_index: 4,
            page_index: 7,
            label: "Key passage".into(),
        }];
        render_bookmarks_sheet(&mut buf, None, &bms, 0);
        let (ry0, rh0) = row_bounds(&l, 0);
        assert_eq!(
            bookmarks_hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                200,
                (ry0 + rh0 / 2) as u32,
                &bms,
                0,
            ),
            Some(TocAction::SelectBookmark(4, 7))
        );

        // 3rd Refs tab rendering and hit-testing
        let refs = vec![
            TocRow {
                label: "Dramatis Personae".into(),
                chapter_index: 1,
                start_page: 4,
            },
            TocRow {
                label: "Glossary".into(),
                chapter_index: 42,
                start_page: 580,
            },
        ];
        render_toc_sheet_ex(&mut buf, None, &rows, 14, 0, true);
        render_refs_sheet(&mut buf, None, &refs, 1, 0);
        let lr = compute_layout_ex(DEFAULT_WIDTH, DEFAULT_HEIGHT, true);
        let tab_refs = lr.tab_refs.expect("tab_refs should exist when has_refs=true");
        assert_eq!(
            hit_test_ex(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                (tab_refs.0 + tab_refs.2 / 2) as u32,
                (tab_refs.1 + tab_refs.3 / 2) as u32,
                &rows,
                0,
                true,
            ),
            Some(TocAction::SwitchTabMode(TocTab::Refs))
        );
        let (rry1, rrh1) = row_bounds(&lr, 1);
        assert_eq!(
            refs_hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                250,
                (rry1 + rrh1 / 2) as u32,
                &refs,
                0,
            ),
            Some(TocAction::SelectRef(42))
        );
        assert!(refs_hit_rect(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            250,
            (rry1 + rrh1 / 2) as u32,
            &refs,
            0,
        )
        .is_some());
    }

    #[test]
    fn notebook_renders_and_hit_tests_bookmarks_and_highlights() {
        let bms = vec![BookmarkRow {
            chapter_index: 2,
            page_index: 5,
            label: "Prologue clue".into(),
        }];
        let hls = vec![
            HighlightRow {
                chapter_index: 4,
                page_index: 11,
                text: "The towers stood silent beneath the pale northern moon.".into(),
                note: Some("Foreshadowing".into()),
            },
            HighlightRow {
                chapter_index: 7,
                page_index: 2,
                text: "Keep moving until the bell tolls twice.".into(),
                note: None,
            },
        ];

        for &(w, h) in &[(DEFAULT_WIDTH, DEFAULT_HEIGHT), (DEFAULT_HEIGHT, DEFAULT_WIDTH)] {
            let mut buf = GrayBuffer::new(w, h, 255);
            render_notebook_sheet(&mut buf, None, &bms, &hls, 0, true);

            let l = compute_layout_ex(w, h, true);
            let avail_h = (l.rows_bottom - l.rows_top).max(120);
            let pages = paginate_notebook(&bms, &hls, avail_h, w > h);
            let bm_h = pages[0][0].1;
            let hl0_h = pages[0][1].1;
            let hl0_y = l.rows_top + bm_h;

            assert_eq!(
                notebook_hit_test(w, h, 200, (l.rows_top + bm_h / 2) as u32, &bms, &hls, 0, true),
                Some(TocAction::SelectBookmark(2, 5))
            );
            assert_eq!(
                notebook_hit_test(w, h, 200, (hl0_y + hl0_h / 2) as u32, &bms, &hls, 0, true),
                Some(TocAction::SelectHighlight(0))
            );
            let del = highlight_delete_rect(w as i32, hl0_y, hl0_h);
            assert_eq!(
                notebook_hit_test(
                    w,
                    h,
                    (del.0 + del.2 / 2) as u32,
                    (del.1 + del.3 / 2) as u32,
                    &bms,
                    &hls,
                    0,
                    true,
                ),
                Some(TocAction::DeleteHighlight(0))
            );
            assert!(notebook_hit_rect(
                w,
                h,
                (del.0 + del.2 / 2) as u32,
                (del.1 + del.3 / 2) as u32,
                &bms,
                &hls,
                0,
                true,
            )
            .is_some());
        }
    }
}
