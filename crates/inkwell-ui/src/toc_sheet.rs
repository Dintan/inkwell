//! Brutalist × Bauhaus Table of Contents (`03 / CONTENTS`) Drawer.

use crate::draw::{
    clamp_rect, draw_bauhaus_close_icon, draw_hline, draw_ui_text, draw_ui_text_centered,
    draw_ui_text_right, draw_vline, fill_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

pub const TOC_ROWS_PER_PAGE: usize = 12;

const PANEL_TOP_Y: i32 = 140;
const TOP_BORDER_H: i32 = 3;
const HEADER_RAIL_H: i32 = 68;
const FOOTER_RAIL_H: i32 = 68;
const PAD_X: i32 = 32;
const CLOSE_BTN_W: i32 = 84;
const INDEX_COL_W: i32 = 88;
const NAV_BTN_W: i32 = 168;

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
    header_y: i32,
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
    let close_btn = (w - CLOSE_BTN_W, header_y, CLOSE_BTN_W, HEADER_RAIL_H);

    // Segmented [ CHAPTERS | BOOKMARKS ] tabs along left side of header rail
    let tab_w = ((w - CLOSE_BTN_W - 180) / 2).clamp(150, 230);
    let tab_chapters = (0, header_y, tab_w, HEADER_RAIL_H);
    let tab_bookmarks = (tab_w, header_y, tab_w, HEADER_RAIL_H);

    // 2px hairline directly below the 68px header rail
    let rows_top = header_y + HEADER_RAIL_H + 2;

    // 68px bottom pagination rail with 2px top border
    let footer_top = (h - FOOTER_RAIL_H).max(rows_top + TOC_ROWS_PER_PAGE as i32);
    let rows_bottom = footer_top;

    let footer_cell_y = footer_top + 2;
    let footer_cell_h = (h - footer_cell_y).max(1);
    let next_btn = (w - NAV_BTN_W, footer_cell_y, NAV_BTN_W, footer_cell_h);
    let prev_btn = (next_btn.0 - NAV_BTN_W, footer_cell_y, NAV_BTN_W, footer_cell_h);

    TocLayout {
        top,
        header_y,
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

    // 0px sharp white panel anchored from y = 140 to bottom + 3px solid black top border
    fill_rect(buf, 0, l.top, w, h - l.top, 255);
    draw_hline(buf, 0, l.top, w, TOP_BORDER_H, 0);

    // Segmented [ CHAPTERS | BOOKMARKS ] tabs
    let (ch_x, ch_y, ch_w, ch_h) = l.tab_chapters;
    let (bm_x, bm_y, bm_w, bm_h) = l.tab_bookmarks;
    if !bookmarks_active {
        fill_rect(buf, ch_x, ch_y, ch_w, ch_h, 0);
        draw_ui_text_centered(
            buf,
            font,
            "CHAPTERS",
            ch_x + ch_w / 2,
            ch_y + (ch_h - 20) / 2,
            20.0,
            255,
            Some(ch_w - 16),
        );
        fill_rect(buf, bm_x, bm_y, bm_w, bm_h, 255);
        draw_ui_text_centered(
            buf,
            font,
            "BOOKMARKS",
            bm_x + bm_w / 2,
            bm_y + (bm_h - 20) / 2,
            20.0,
            40,
            Some(bm_w - 16),
        );
    } else {
        fill_rect(buf, ch_x, ch_y, ch_w, ch_h, 255);
        draw_ui_text_centered(
            buf,
            font,
            "CHAPTERS",
            ch_x + ch_w / 2,
            ch_y + (ch_h - 20) / 2,
            20.0,
            40,
            Some(ch_w - 16),
        );
        fill_rect(buf, bm_x, bm_y, bm_w, bm_h, 0);
        draw_ui_text_centered(
            buf,
            font,
            "BOOKMARKS",
            bm_x + bm_w / 2,
            bm_y + (bm_h - 20) / 2,
            20.0,
            255,
            Some(bm_w - 16),
        );
    }
    draw_vline(buf, bm_x, l.header_y, HEADER_RAIL_H, 2, 0);
    draw_vline(buf, bm_x + bm_w, l.header_y, HEADER_RAIL_H, 2, 0);

    let hdr_text_y = l.header_y + (HEADER_RAIL_H - 20) / 2;
    let items_label = format!("{:02} ITEMS", item_count);
    draw_ui_text_right(
        buf,
        font,
        &items_label,
        l.close_btn.0 - 24,
        hdr_text_y,
        19.0,
        64,
        None,
    );

    // Close cell [ × ] with 2px left hairline + crisp vector diagonal strokes
    let (cx, cy, cw, ch) = l.close_btn;
    fill_rect(buf, cx, cy, cw, ch, 255);
    draw_vline(buf, cx, cy, ch, 2, 0);
    draw_bauhaus_close_icon(
        buf,
        (cx + cw / 2) as f32,
        (cy + ch / 2) as f32,
        12.0,
        2.6,
        0,
    );

    // 2px structural bottom hairline for header rail
    draw_hline(buf, 0, l.rows_top - 2, w, 2, 0);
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
    draw_hline(buf, 0, l.footer_top, w, 2, 0);

    let footer_text_y = l.footer_top + 2 + ((h - l.footer_top - 2) - 20) / 2;
    let page_str = format!("PAGE {:02} / {:02}", page + 1, total_pages);
    draw_ui_text(buf, font, &page_str, PAD_X, footer_text_y, 20.0, 0, None);

    // [ < PREV ] cell
    let (px, py, pw, ph) = l.prev_btn;
    draw_vline(buf, px, py, ph, 2, 0);
    let prev_ink = if page > 0 { 0 } else { 170 };
    draw_ui_text_centered(
        buf,
        font,
        "< PREV",
        px + pw / 2,
        footer_text_y,
        20.0,
        prev_ink,
        None,
    );

    // [ NEXT > ] cell
    let (nx, ny, nw, nh) = l.next_btn;
    draw_vline(buf, nx, ny, nh, 2, 0);
    let next_ink = if page + 1 < total_pages { 0 } else { 170 };
    draw_ui_text_centered(
        buf,
        font,
        "NEXT >",
        nx + nw / 2,
        footer_text_y,
        20.0,
        next_ink,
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
            "NO TABLE OF CONTENTS",
            w / 2,
            mid_y,
            22.0,
            70,
            None,
        );
    } else {
        for slot in 0..TOC_ROWS_PER_PAGE {
            let (ry, rh) = row_bounds(&l, slot);
            let global_idx = start + slot;

            if global_idx < end {
                let row = &rows[global_idx];
                let is_active = row.chapter_index == current_chapter;
                let (bg, fg, rule_fg) = if is_active {
                    (0u8, 255u8, 255u8)
                } else {
                    (255u8, 0u8, 0u8)
                };

                fill_rect(buf, 0, ry, w, rh, bg);

                // Left index cell ("01", "02", ...) + vertical divider hairline
                let idx_label = format!("{:02}", global_idx + 1);
                let idx_y = ry + (rh - 20) / 2;
                draw_ui_text_centered(
                    buf,
                    font,
                    &idx_label,
                    INDEX_COL_W / 2,
                    idx_y,
                    20.0,
                    fg,
                    Some(INDEX_COL_W - 12),
                );
                draw_vline(buf, INDEX_COL_W, ry, rh, 2, rule_fg);

                // Main chapter label + optional printed dot-leaders & right-aligned page number
                let label_x = INDEX_COL_W + 24;
                let label_y = ry + (rh - 22) / 2;

                if row.start_page > 0 {
                    let page_str = row.start_page.to_string();
                    let page_w = crate::draw::measure_ui_text(font, &page_str, 20.0);
                    let page_fg = if is_active { 230u8 } else { 92u8 };
                    let page_y = ry + (rh - 20) / 2;
                    draw_ui_text_right(buf, font, &page_str, w - PAD_X, page_y, 20.0, page_fg, None);

                    let right_edge = if is_active {
                        let now_x = w - PAD_X - page_w - 16;
                        let now_w = crate::draw::measure_ui_text(font, "NOW", 16.0);
                        let now_y = ry + (rh - 16) / 2;
                        draw_ui_text_right(buf, font, "NOW", now_x, now_y, 16.0, 255, None);
                        now_x - now_w - 14
                    } else {
                        w - PAD_X - page_w - 14
                    };

                    let label_max_w = (right_edge - label_x).max(80);
                    draw_ui_text(
                        buf,
                        font,
                        &row.label,
                        label_x,
                        label_y,
                        22.0,
                        fg,
                        Some(label_max_w),
                    );

                    // Classic printed dot-leaders filling the gap between title and page number
                    let title_w = crate::draw::measure_ui_text(font, &row.label, 22.0).min(label_max_w);
                    let mut dot_x = label_x + title_w + 14;
                    let dot_y = ry + rh / 2 + 4;
                    let dot_fg = if is_active { 164u8 } else { 156u8 };
                    while dot_x + 2 < right_edge {
                        fill_rect(buf, dot_x, dot_y, 2, 2, dot_fg);
                        dot_x += 12;
                    }
                } else {
                    let right_reserve = if is_active { 104 } else { PAD_X };
                    let label_max_w = (w - label_x - right_reserve).max(80);
                    draw_ui_text(
                        buf,
                        font,
                        &row.label,
                        label_x,
                        label_y,
                        22.0,
                        fg,
                        Some(label_max_w),
                    );

                    if is_active {
                        let now_y = ry + (rh - 18) / 2;
                        draw_ui_text_right(buf, font, "NOW", w - PAD_X, now_y, 18.0, 255, None);
                    }
                }
            } else {
                // Empty trailing slot keeps the exposed structural index rail consistent
                fill_rect(buf, 0, ry, w, rh, 255);
                draw_vline(buf, INDEX_COL_W, ry, rh, 2, 220);
            }

            // 1px black horizontal hairline separating rows
            if slot + 1 < TOC_ROWS_PER_PAGE {
                draw_hline(buf, 0, ry + rh - 1, w, 1, 0);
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
            "NO BOOKMARKS YET",
            w / 2,
            mid_y,
            22.0,
            70,
            None,
        );
    } else {
        for slot in 0..TOC_ROWS_PER_PAGE {
            let (ry, rh) = row_bounds(&l, slot);
            let global_idx = start + slot;

            if global_idx < end {
                let bm = &bookmarks[global_idx];
                fill_rect(buf, 0, ry, w, rh, 255);

                let idx_label = format!("{:02}", global_idx + 1);
                let idx_y = ry + (rh - 20) / 2;
                draw_ui_text_centered(
                    buf,
                    font,
                    &idx_label,
                    INDEX_COL_W / 2,
                    idx_y,
                    20.0,
                    0,
                    Some(INDEX_COL_W - 12),
                );
                draw_vline(buf, INDEX_COL_W, ry, rh, 2, 0);

                let loc_label = format!("CH {} · PG {}", bm.chapter_index + 1, bm.page_index + 1);
                let loc_w = crate::draw::measure_ui_text(font, &loc_label, 18.0);
                let label_x = INDEX_COL_W + 24;
                let label_max_w = (w - label_x - loc_w - PAD_X - 24).max(80);
                let label_y = ry + (rh - 22) / 2;
                draw_ui_text(
                    buf,
                    font,
                    &bm.label,
                    label_x,
                    label_y,
                    22.0,
                    0,
                    Some(label_max_w),
                );
                draw_ui_text_right(
                    buf,
                    font,
                    &loc_label,
                    w - PAD_X,
                    ry + (rh - 18) / 2,
                    18.0,
                    88,
                    None,
                );
            } else {
                fill_rect(buf, 0, ry, w, rh, 255);
                draw_vline(buf, INDEX_COL_W, ry, rh, 2, 220);
            }

            if slot + 1 < TOC_ROWS_PER_PAGE {
                draw_hline(buf, 0, ry + rh - 1, w, 1, 0);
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
