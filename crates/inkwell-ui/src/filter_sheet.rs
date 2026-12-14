//! Modern Paper E-Ink paginated Author / Series filter picker sheet with built-in search bar.

use crate::draw::{
    clamp_rect, draw_bauhaus_close_icon, draw_chevron_icon, draw_hline, draw_search_icon,
    draw_ui_text, draw_ui_text_bold, draw_ui_text_centered, draw_ui_text_right, fill_rounded_rect,
    fill_top_rounded_rect, stroke_rounded_rect, stroke_top_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

pub const FILTER_ROWS_PER_PAGE: usize = 8;

const MARGIN_X: i32 = 40;
const SHEET_RADIUS: f32 = 24.0;
const HEADER_H: i32 = 104;
const SEARCH_ROW_H: i32 = 74;
const FOOTER_H: i32 = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    Author,
    Series,
}

#[derive(Debug, Clone)]
pub struct FilterOption {
    pub label: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilterSheetAction {
    SelectAll,
    SelectValue(String),
    OpenSearch,
    ClearSearch,
    PrevPage,
    NextPage,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct FilterLayout {
    sheet_top: i32,
    close_btn: (i32, i32, i32, i32),
    all_btn: (i32, i32, i32, i32),
    search_btn: (i32, i32, i32, i32),
    search_clear_btn: (i32, i32, i32, i32),
    list_top: i32,
    row_h: i32,
    prev_btn: (i32, i32, i32, i32),
    next_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32) -> FilterLayout {
    let w = width as i32;
    let h = height as i32;
    let sheet_top = if w > h { 44 } else { 110 };

    let close_sz = 62;
    let btn_y = sheet_top + 32;
    let close_btn = (w - MARGIN_X - close_sz, btn_y, close_sz, close_sz);
    let all_w = 160;
    let all_btn = (close_btn.0 - 14 - all_w, btn_y, all_w, close_sz);

    // Search bar pill right below header
    let search_h = 56;
    let search_y = sheet_top + HEADER_H + 6;
    let search_w = w - 2 * MARGIN_X;
    let search_btn = (MARGIN_X, search_y, search_w, search_h);
    let clear_w = 56;
    let search_clear_btn = (MARGIN_X + search_w - clear_w, search_y, clear_w, search_h);

    let list_top = sheet_top + HEADER_H + SEARCH_ROW_H + 8;
    let list_h = (h - FOOTER_H - list_top - 8).max(300);
    let row_h = (list_h / FILTER_ROWS_PER_PAGE as i32).max(60);

    let nav_w = 164;
    let nav_h = 62;
    let nav_y = h - FOOTER_H + (FOOTER_H - nav_h) / 2;
    let prev_btn = (MARGIN_X, nav_y, nav_w, nav_h);
    let next_btn = (w - MARGIN_X - nav_w, nav_y, nav_w, nav_h);

    FilterLayout {
        sheet_top,
        close_btn,
        all_btn,
        search_btn,
        search_clear_btn,
        list_top,
        row_h,
        prev_btn,
        next_btn,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Render the modern paginated Author or Series filter picker sheet with live search bar.
pub fn render_filter_sheet(
    buf: &mut GrayBuffer,
    kind: FilterKind,
    options: &[FilterOption],
    active_value: Option<&str>,
    search_query: &str,
    page: usize,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let l = compute_layout(buf.width, buf.height);

    fill_top_rounded_rect(buf, 0.0, l.sheet_top as f32, w as f32, (h - l.sheet_top) as f32, SHEET_RADIUS, 255);
    stroke_top_rounded_rect(buf, 0.0, l.sheet_top as f32, w as f32, (h - l.sheet_top) as f32, SHEET_RADIUS, 1.5, 184);

    // Subtle grab bar
    let handle_w = 64;
    fill_rounded_rect(
        buf,
        ((w - handle_w) / 2) as f32,
        (l.sheet_top + 12) as f32,
        handle_w as f32,
        5.0,
        2.5,
        210,
    );

    // Title
    let title = match kind {
        FilterKind::Author => format!("Authors · {}", options.len()),
        FilterKind::Series => format!("Series · {}", options.len()),
    };
    draw_ui_text_bold(
        buf,
        font,
        &title,
        MARGIN_X,
        l.sheet_top + 46,
        30.0,
        14,
        Some(l.all_btn.0 - MARGIN_X - 16),
    );

    // All Books architectural button
    let (ax, ay, aw, ah) = l.all_btn;
    let ar = 10.0;
    if active_value.is_none() {
        fill_rounded_rect(buf, ax as f32, ay as f32, aw as f32, ah as f32, ar, 18);
        draw_ui_text_centered(buf, font, "All Books", ax + aw / 2, ay + (ah - 22) / 2, 22.0, 255, None);
    } else {
        fill_rounded_rect(buf, ax as f32, ay as f32, aw as f32, ah as f32, ar, 246);
        stroke_rounded_rect(buf, ax as f32, ay as f32, aw as f32, ah as f32, ar, 1.2, 204);
        draw_ui_text_centered(buf, font, "All Books", ax + aw / 2, ay + (ah - 22) / 2, 22.0, 24, None);
    }

    // Rounded-square × close button
    let (cx, cy, cw, ch) = l.close_btn;
    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 12.0, 246);
    stroke_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 12.0, 1.2, 204);
    draw_bauhaus_close_icon(buf, (cx + cw / 2) as f32, (cy + ch / 2) as f32, 10.5, 2.4, 28);

    // Recessed architectural search bar
    let (sx, sy, sw, sh) = l.search_btn;
    let sr = 10.0;
    if search_query.is_empty() {
        fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, sr, 246);
        stroke_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, sr, 1.2, 206);
        draw_search_icon(buf, (sx + 26) as f32, (sy + sh / 2) as f32, 9.5, 95);
        let placeholder = match kind {
            FilterKind::Author => "Search authors...",
            FilterKind::Series => "Search series...",
        };
        draw_ui_text(
            buf,
            font,
            placeholder,
            sx + 50,
            sy + (sh - 22) / 2,
            22.0,
            110,
            Some(sw - 70),
        );
    } else {
        fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, sr, 18);
        draw_search_icon(buf, (sx + 26) as f32, (sy + sh / 2) as f32, 9.5, 255);
        draw_ui_text(
            buf,
            font,
            search_query,
            sx + 50,
            sy + (sh - 22) / 2,
            22.0,
            255,
            Some(sw - 120),
        );
        let (clx, cly, clw, clh) = l.search_clear_btn;
        draw_ui_text_centered(buf, font, "×", clx + clw / 2, cly + (clh - 26) / 2, 26.0, 230, None);
    }

    draw_hline(buf, MARGIN_X, l.list_top - 4, w - 2 * MARGIN_X, 1, 228);

    // Rows
    let total_pages = options.len().div_ceil(FILTER_ROWS_PER_PAGE).max(1);
    let page = page.min(total_pages - 1);
    let start = page * FILTER_ROWS_PER_PAGE;
    let end = (start + FILTER_ROWS_PER_PAGE).min(options.len());

    if options.is_empty() {
        draw_ui_text_centered(buf, font, "No matching items", w / 2, l.list_top + 140, 26.0, 105, None);
    } else {
        for (slot, opt) in options[start..end].iter().enumerate() {
            let ry = l.list_top + (slot as i32) * l.row_h;
            let selected = active_value
                .map(|v| v.eq_ignore_ascii_case(&opt.label))
                .unwrap_or(false);

            if selected {
                fill_rounded_rect(
                    buf,
                    (MARGIN_X - 12) as f32,
                    (ry + 6) as f32,
                    (w - 2 * MARGIN_X + 24) as f32,
                    (l.row_h - 12) as f32,
                    10.0,
                    240,
                );
                fill_rounded_rect(
                    buf,
                    (MARGIN_X - 12) as f32,
                    (ry + 16) as f32,
                    4.0,
                    (l.row_h - 32).max(16) as f32,
                    2.0,
                    18,
                );
            }

            let fg = if selected { 14u8 } else { 22u8 };
            let count_fg = if selected { 36u8 } else { 108u8 };
            let ty = ry + (l.row_h - 25) / 2;
            let max_label_w = w - 2 * MARGIN_X - 100;
            if selected {
                draw_ui_text_bold(buf, font, &opt.label, MARGIN_X + 6, ty, 25.0, fg, Some(max_label_w));
            } else {
                draw_ui_text(buf, font, &opt.label, MARGIN_X + 6, ty, 25.0, fg, Some(max_label_w));
            }
            draw_ui_text_right(buf, font, &format!("{}", opt.count), w - MARGIN_X - 4, ty + 2, 22.0, count_fg, None);

            if !selected {
                draw_hline(buf, MARGIN_X, ry + l.row_h - 1, w - 2 * MARGIN_X, 1, 236);
            }
        }
    }

    // Footer architectural navigation
    let footer_top = h - FOOTER_H;
    draw_hline(buf, MARGIN_X, footer_top, w - 2 * MARGIN_X, 1, 228);

    let (px, py, pw, ph) = l.prev_btn;
    let r = 10.0;
    let has_prev = page > 0;
    fill_rounded_rect(buf, px as f32, py as f32, pw as f32, ph as f32, r, if has_prev { 246 } else { 252 });
    stroke_rounded_rect(buf, px as f32, py as f32, pw as f32, ph as f32, r, 1.2, if has_prev { 204 } else { 232 });
    let prev_ink = if has_prev { 22 } else { 184 };
    draw_chevron_icon(buf, (px + 30) as f32, (py + ph / 2) as f32, 8.5, false, prev_ink);
    draw_ui_text_centered(buf, font, "Prev", px + pw / 2 + 10, py + (ph - 22) / 2, 22.0, prev_ink, None);

    draw_ui_text_centered(
        buf,
        font,
        &format!("Page {} of {}", page + 1, total_pages),
        w / 2,
        py + (ph - 21) / 2,
        21.0,
        96,
        None,
    );

    let (nx, ny, nw, nh) = l.next_btn;
    let has_next = page + 1 < total_pages;
    fill_rounded_rect(buf, nx as f32, ny as f32, nw as f32, nh as f32, r, if has_next { 246 } else { 252 });
    stroke_rounded_rect(buf, nx as f32, ny as f32, nw as f32, nh as f32, r, 1.2, if has_next { 204 } else { 232 });
    let next_ink = if has_next { 22 } else { 184 };
    draw_ui_text_centered(buf, font, "Next", nx + nw / 2 - 10, ny + (nh - 22) / 2, 22.0, next_ink, None);
    draw_chevron_icon(buf, (nx + nw - 30) as f32, (ny + nh / 2) as f32, 8.5, true, next_ink);
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    options: &[FilterOption],
    search_query: &str,
    page: usize,
    x: u32,
    y: u32,
) -> Option<(FilterSheetAction, Option<Rect>)> {
    let l = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.sheet_top {
        return Some((FilterSheetAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((
            FilterSheetAction::Close,
            clamp_rect(l.close_btn, width, height),
        ));
    }
    if in_rect(l.all_btn, ix, iy) {
        return Some((
            FilterSheetAction::SelectAll,
            clamp_rect(l.all_btn, width, height),
        ));
    }
    if !search_query.is_empty() && in_rect(l.search_clear_btn, ix, iy) {
        return Some((
            FilterSheetAction::ClearSearch,
            clamp_rect(l.search_clear_btn, width, height),
        ));
    }
    if in_rect(l.search_btn, ix, iy) {
        return Some((
            FilterSheetAction::OpenSearch,
            clamp_rect(l.search_btn, width, height),
        ));
    }

    let total_pages = options.len().div_ceil(FILTER_ROWS_PER_PAGE).max(1);
    let page = page.min(total_pages - 1);

    if total_pages > 1 {
        if page > 0 && in_rect(l.prev_btn, ix, iy) {
            return Some((
                FilterSheetAction::PrevPage,
                clamp_rect(l.prev_btn, width, height),
            ));
        }
        if page + 1 < total_pages && in_rect(l.next_btn, ix, iy) {
            return Some((
                FilterSheetAction::NextPage,
                clamp_rect(l.next_btn, width, height),
            ));
        }
    }

    let start = page * FILTER_ROWS_PER_PAGE;
    let end = (start + FILTER_ROWS_PER_PAGE).min(options.len());
    if iy >= l.list_top && iy < (height as i32 - FOOTER_H) {
        let slot = ((iy - l.list_top) / l.row_h) as usize;
        if slot < (end - start) {
            let ry = l.list_top + (slot as i32) * l.row_h;
            let row_rect = (
                MARGIN_X - 16,
                ry + 6,
                width as i32 - 2 * MARGIN_X + 32,
                l.row_h - 12,
            );
            return Some((
                FilterSheetAction::SelectValue(options[start + slot].label.clone()),
                clamp_rect(row_rect, width, height),
            ));
        }
    }

    None
}

/// Hit-test a tap `(x, y)` on the Author / Series filter picker.
pub fn hit_test(
    width: u32,
    height: u32,
    options: &[FilterOption],
    search_query: &str,
    page: usize,
    x: u32,
    y: u32,
) -> Option<FilterSheetAction> {
    hit_test_with_rect(width, height, options, search_query, page, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped filter sheet widget at `(x, y)`.
pub fn hit_rect(
    width: u32,
    height: u32,
    options: &[FilterOption],
    search_query: &str,
    page: usize,
    x: u32,
    y: u32,
) -> Option<Rect> {
    hit_test_with_rect(width, height, options, search_query, page, x, y).and_then(|(_, r)| r)
}
