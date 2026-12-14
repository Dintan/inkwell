//! Modern Editorial Monograph Table of Contents & Bookmarks Drawer.

use crate::draw::{
    clamp_rect, draw_bauhaus_close_icon, draw_hline, draw_ui_text, draw_ui_text_bold,
    draw_ui_text_centered, draw_ui_text_right, fill_rect, fill_rounded_rect,
    fill_top_rounded_rect, stroke_rounded_rect, stroke_top_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

pub const TOC_ROWS_PER_PAGE: usize = 12;

const PANEL_TOP_Y: i32 = 132;
const SHEET_RADIUS: f32 = 24.0;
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

/// Interactive actions emitted by tapping the TOC / Bookmarks drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TocAction {
    SelectChapter(usize),
    SelectBookmark(usize, usize),
    /// Switch between Chapters (`false`) and Bookmarks (`true`) tabs.
    SwitchTab(bool),
    PrevPage,
    NextPage,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct TocLayout {
    top: i32,
    tab_chapters: (i32, i32, i32, i32),
    tab_bookmarks: (i32, i32, i32, i32),
    close_btn: (i32, i32, i32, i32),
    rows_top: i32,
    rows_bottom: i32,
    footer_top: i32,
    prev_btn: (i32, i32, i32, i32),
    next_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32) -> TocLayout {
    let w = width as i32;
    let h = height as i32;

    let top = if w > h {
        52
    } else {
        PANEL_TOP_Y.min((h - 320).max(0))
    };
    let header_y = top + TOP_BORDER_H;
    let close_btn = (w - PAD_X - CLOSE_BTN_W, header_y + 4, CLOSE_BTN_W, CLOSE_BTN_W);

    // Underlined editorial tabs: Contents | Bookmarks along left side of header
    let tab_w = ((w - CLOSE_BTN_W - 2 * PAD_X - 180) / 2).clamp(150, 210);
    let tab_chapters = (PAD_X, header_y, tab_w, HEADER_RAIL_H);
    let tab_bookmarks = (PAD_X + tab_w + 16, header_y, tab_w, HEADER_RAIL_H);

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
    bookmarks_active: bool,
    item_count: usize,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;

    // Top-rounded floating paper sheet + crisp subtle border + grab bar
    fill_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 255);
    stroke_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 1.8, 175);
    let handle_w = 68;
    fill_rounded_rect(
        buf,
        ((w - handle_w) / 2) as f32,
        (l.top + 10) as f32,
        handle_w as f32,
        5.0,
        2.5,
        208,
    );

    // Editorial underlined tabs: Contents | Bookmarks
    let (ch_x, ch_y, ch_w, ch_h) = l.tab_chapters;
    let (bm_x, _bm_y, bm_w, _bm_h) = l.tab_bookmarks;
    let tab_text_y = ch_y + (ch_h - 24) / 2;
    let underline_y = l.rows_top - 4;

    if !bookmarks_active {
        draw_ui_text_bold(buf, font, "Contents", ch_x, tab_text_y, 25.0, 16, Some(ch_w));
        let active_w = crate::draw::measure_ui_text_bold(font, "Contents", 25.0).min(ch_w);
        fill_rect(buf, ch_x, underline_y, active_w, 3, 18);
        draw_ui_text(buf, font, "Bookmarks", bm_x, tab_text_y, 25.0, 112, Some(bm_w));
    } else {
        draw_ui_text(buf, font, "Contents", ch_x, tab_text_y, 25.0, 112, Some(ch_w));
        draw_ui_text_bold(buf, font, "Bookmarks", bm_x, tab_text_y, 25.0, 16, Some(bm_w));
        let active_w = crate::draw::measure_ui_text_bold(font, "Bookmarks", 25.0).min(bm_w);
        fill_rect(buf, bm_x, underline_y, active_w, 3, 18);
    }

    let hdr_text_y = ch_y + (ch_h - 19) / 2;
    let noun = if bookmarks_active {
        if item_count == 1 { "bookmark" } else { "bookmarks" }
    } else if item_count == 1 {
        "chapter"
    } else {
        "chapters"
    };
    let items_label = format!("{} {}", item_count, noun);
    draw_ui_text_right(
        buf,
        font,
        &items_label,
        l.close_btn.0 - 22,
        hdr_text_y,
        19.0,
        106,
        None,
    );

    // Refined rounded-square close button
    let (cx, cy, cw, ch) = l.close_btn;
    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 12.0, 242);
    stroke_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 12.0, 1.2, 198);
    draw_bauhaus_close_icon(
        buf,
        (cx + cw / 2) as f32,
        (cy + ch / 2) as f32,
        10.0,
        2.4,
        24,
    );

    // Inset hairline below header
    draw_hline(buf, PAD_X, l.rows_top - 1, w - 2 * PAD_X, 1, 218);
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

    fill_rect(buf, 0, l.footer_top, w, h - l.footer_top, 255);
    draw_hline(buf, PAD_X, l.footer_top, w - 2 * PAD_X, 1, 218);

    let footer_text_y = l.footer_top + (FOOTER_RAIL_H - 20) / 2;
    let page_str = format!("Page {} of {}", page + 1, total_pages);
    draw_ui_text(buf, font, &page_str, PAD_X, footer_text_y, 20.0, 96, None);

    // Prev button
    let (px, py, pw, ph) = l.prev_btn;
    let has_prev = page > 0;
    fill_rounded_rect(
        buf,
        px as f32,
        py as f32,
        pw as f32,
        ph as f32,
        10.0,
        if has_prev { 242 } else { 250 },
    );
    stroke_rounded_rect(
        buf,
        px as f32,
        py as f32,
        pw as f32,
        ph as f32,
        10.0,
        1.2,
        if has_prev { 190 } else { 232 },
    );
    draw_ui_text_centered(
        buf,
        font,
        "‹ Prev",
        px + pw / 2,
        py + (ph - 20) / 2,
        20.0,
        if has_prev { 20 } else { 176 },
        None,
    );

    // Next button
    let (nx, ny, nw, nh) = l.next_btn;
    let has_next = page + 1 < total_pages;
    fill_rounded_rect(
        buf,
        nx as f32,
        ny as f32,
        nw as f32,
        nh as f32,
        10.0,
        if has_next { 242 } else { 250 },
    );
    stroke_rounded_rect(
        buf,
        nx as f32,
        ny as f32,
        nw as f32,
        nh as f32,
        10.0,
        1.2,
        if has_next { 190 } else { 232 },
    );
    draw_ui_text_centered(
        buf,
        font,
        "Next ›",
        nx + nw / 2,
        ny + (nh - 20) / 2,
        20.0,
        if has_next { 20 } else { 176 },
        None,
    );
}

/// Render the Brutalist × Bauhaus Table of Contents drawer over `buf`.
pub fn render_toc_sheet(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    rows: &[TocRow],
    current_chapter: usize,
    toc_page: usize,
) {
    let w = buf.width as i32;
    let l = compute_layout(buf.width, buf.height);

    render_drawer_header(buf, font, &l, false, rows.len());

    // --- Chapter Rows (12 slots separated by 1px black horizontal hairlines) ---
    let total_pages = rows.len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
    let page = toc_page.min(total_pages - 1);
    let start = page * TOC_ROWS_PER_PAGE;
    let end = (start + TOC_ROWS_PER_PAGE).min(rows.len());

    if rows.is_empty() {
        let mid_y = (l.rows_top + l.rows_bottom) / 2 - 12;
        draw_ui_text_centered(
            buf,
            font,
            "No table of contents",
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
                    // Recessed editorial highlight + crisp 4px left ink accent bar
                    fill_rounded_rect(
                        buf,
                        (PAD_X - 16) as f32,
                        (ry + 4) as f32,
                        (w - 2 * (PAD_X - 16)) as f32,
                        (rh - 8).max(20) as f32,
                        8.0,
                        240,
                    );
                    fill_rounded_rect(
                        buf,
                        (PAD_X - 16) as f32,
                        (ry + 12) as f32,
                        4.0,
                        (rh - 24).max(12) as f32,
                        2.0,
                        18,
                    );
                }

                // Main chapter label + subtle printed dot-leaders & right-aligned page number
                let label_x = PAD_X + if is_active { 6 } else { 0 };
                let label_y = ry + (rh - 22) / 2;
                let fg = if is_active { 14u8 } else { 32u8 };

                if row.start_page > 0 {
                    let page_str = row.start_page.to_string();
                    let page_w = crate::draw::measure_ui_text(font, &page_str, 20.0);
                    let page_fg = if is_active { 24u8 } else { 104u8 };
                    let page_y = ry + (rh - 20) / 2;
                    draw_ui_text_right(buf, font, &page_str, w - PAD_X, page_y, 20.0, page_fg, None);

                    let right_edge = if is_active {
                        let tag_x = w - PAD_X - page_w - 18;
                        let tag_w = crate::draw::measure_ui_text_bold(font, "Reading", 15.0);
                        let tag_y = ry + (rh - 15) / 2;
                        draw_ui_text_right(buf, font, "Reading", tag_x, tag_y, 15.0, 28, None);
                        tag_x - tag_w - 16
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

                    // Whisper printed dot-leaders filling the gap between title and page number
                    let mut dot_x = label_x + title_w + 16;
                    let dot_y = ry + rh / 2 + 4;
                    let dot_fg = if is_active { 158u8 } else { 196u8 };
                    while dot_x + 2 < right_edge {
                        fill_rect(buf, dot_x, dot_y, 2, 2, dot_fg);
                        dot_x += 12;
                    }
                } else {
                    let right_reserve = if is_active { 116 } else { PAD_X };
                    let label_max_w = (w - label_x - right_reserve).max(80);
                    if is_active {
                        draw_ui_text_bold(buf, font, &row.label, label_x, label_y, 22.0, fg, Some(label_max_w));
                        let tag_y = ry + (rh - 16) / 2;
                        draw_ui_text_right(buf, font, "Reading", w - PAD_X, tag_y, 16.0, 28, None);
                    } else {
                        draw_ui_text(buf, font, &row.label, label_x, label_y, 22.0, fg, Some(label_max_w));
                    }
                }

                // Subtle inset row separator (skip immediately above/below active highlight)
                if slot + 1 < TOC_ROWS_PER_PAGE && global_idx + 1 < end && !is_active {
                    let next_active = rows[global_idx + 1].chapter_index == current_chapter;
                    if !next_active {
                        draw_hline(buf, PAD_X, ry + rh - 1, w - 2 * PAD_X, 1, 228);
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
    let w = buf.width as i32;
    let l = compute_layout(buf.width, buf.height);

    render_drawer_header(buf, font, &l, true, bookmarks.len());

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

fn hit_test_with_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    rows: &[TocRow],
    toc_page: usize,
) -> Option<(TocAction, Option<Rect>)> {
    let l = compute_layout(buf_w, buf_h);
    let ix = x as i32;
    let iy = y as i32;

    // Tapping above the drawer closes it without flashing a widget rect
    if iy < l.top {
        return Some((TocAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((TocAction::Close, clamp_rect(l.close_btn, buf_w, buf_h)));
    }
    if in_rect(l.tab_chapters, ix, iy) {
        return Some((
            TocAction::SwitchTab(false),
            clamp_rect(l.tab_chapters, buf_w, buf_h),
        ));
    }
    if in_rect(l.tab_bookmarks, ix, iy) {
        return Some((
            TocAction::SwitchTab(true),
            clamp_rect(l.tab_bookmarks, buf_w, buf_h),
        ));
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
    hit_test_with_rect(buf_w, buf_h, x, y, rows, toc_page).map(|(a, _)| a)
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
    hit_test_with_rect(buf_w, buf_h, x, y, rows, toc_page).and_then(|(_, r)| r)
}

fn bookmarks_hit_test_with_rect(
    buf_w: u32,
    buf_h: u32,
    x: u32,
    y: u32,
    bookmarks: &[BookmarkRow],
    toc_page: usize,
) -> Option<(TocAction, Option<Rect>)> {
    let l = compute_layout(buf_w, buf_h);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.top {
        return Some((TocAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((TocAction::Close, clamp_rect(l.close_btn, buf_w, buf_h)));
    }
    if in_rect(l.tab_chapters, ix, iy) {
        return Some((
            TocAction::SwitchTab(false),
            clamp_rect(l.tab_chapters, buf_w, buf_h),
        ));
    }
    if in_rect(l.tab_bookmarks, ix, iy) {
        return Some((
            TocAction::SwitchTab(true),
            clamp_rect(l.tab_bookmarks, buf_w, buf_h),
        ));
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
    bookmarks_hit_test_with_rect(buf_w, buf_h, x, y, bookmarks, toc_page).map(|(a, _)| a)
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
    bookmarks_hit_test_with_rect(buf_w, buf_h, x, y, bookmarks, toc_page).and_then(|(_, r)| r)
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

        let l = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT);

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
    }
}
