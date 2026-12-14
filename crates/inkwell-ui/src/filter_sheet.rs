//! Modern Paper E-Ink paginated Author / Series filter picker sheet with built-in search bar.

use crate::draw::{
    clamp_rect, draw_hline, draw_search_icon, draw_ui_text, draw_ui_text_bold,
    draw_ui_text_centered, draw_ui_text_right, fill_rounded_rect, stroke_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

pub const FILTER_ROWS_PER_PAGE: usize = 8;

const MARGIN_X: i32 = 40;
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

    crate::theme::draw_sheet_frame(buf, l.sheet_top);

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
        crate::theme::INK,
        Some(l.all_btn.0 - MARGIN_X - 16),
    );

    // All Books button + Close button
    crate::theme::draw_button(buf, l.all_btn, "All Books", 22.0, active_value.is_none(), true, font);
    crate::theme::draw_close_button(buf, l.close_btn);

    // Crisp 2px black-bordered search input
    let (sx, sy, sw, sh) = l.search_btn;
    let sr = crate::theme::RADIUS_BTN;
    if search_query.is_empty() {
        fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, sr, crate::theme::BG);
        stroke_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, sr, crate::theme::BORDER_W, crate::theme::BORDER);
        draw_search_icon(buf, (sx + 26) as f32, (sy + sh / 2) as f32, 9.5, crate::theme::INK);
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
            crate::theme::INK_MUTED,
            Some(sw - 70),
        );
    } else {
        fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, sr, crate::theme::INK);
        draw_search_icon(buf, (sx + 26) as f32, (sy + sh / 2) as f32, 9.5, crate::theme::BG);
        draw_ui_text(
            buf,
            font,
            search_query,
            sx + 50,
            sy + (sh - 22) / 2,
            22.0,
            crate::theme::BG,
            Some(sw - 120),
        );
        let (clx, cly, clw, clh) = l.search_clear_btn;
        draw_ui_text_centered(buf, font, "×", clx + clw / 2, cly + (clh - 26) / 2, 26.0, crate::theme::BG, None);
    }

    draw_hline(buf, MARGIN_X, l.list_top - 4, w - 2 * MARGIN_X, 2, crate::theme::BORDER);

    // Rows
    let total_pages = options.len().div_ceil(FILTER_ROWS_PER_PAGE).max(1);
    let page = page.min(total_pages - 1);
    let start = page * FILTER_ROWS_PER_PAGE;
    let end = (start + FILTER_ROWS_PER_PAGE).min(options.len());

    if options.is_empty() {
        draw_ui_text_centered(buf, font, "No matching items", w / 2, l.list_top + 140, 26.0, crate::theme::INK_MUTED, None);
    } else {
        for (slot, opt) in options[start..end].iter().enumerate() {
            let ry = l.list_top + (slot as i32) * l.row_h;
            let selected = active_value
                .map(|v| v.eq_ignore_ascii_case(&opt.label))
                .unwrap_or(false);

            if selected {
                crate::theme::draw_active_row_frame(
                    buf,
                    MARGIN_X - 12,
                    ry + 6,
                    w - 2 * MARGIN_X + 24,
                    (l.row_h - 12).max(24),
                );
            }

            let ty = ry + (l.row_h - 25) / 2;
            let max_label_w = w - 2 * MARGIN_X - 100;
            if selected {
                draw_ui_text_bold(buf, font, &opt.label, MARGIN_X + 6, ty, 25.0, crate::theme::INK, Some(max_label_w));
            } else {
                draw_ui_text(buf, font, &opt.label, MARGIN_X + 6, ty, 25.0, crate::theme::INK, Some(max_label_w));
            }
            draw_ui_text_right(
                buf,
                font,
                &format!("{}", opt.count),
                w - MARGIN_X - 4,
                ty + 2,
                22.0,
                if selected { crate::theme::INK } else { crate::theme::INK_MUTED },
                None,
            );

            let next_selected = options
                .get(start + slot + 1)
                .and_then(|n| active_value.map(|v| v.eq_ignore_ascii_case(&n.label)))
                .unwrap_or(false);
            if !selected && !next_selected && start + slot + 1 < end {
                draw_hline(buf, MARGIN_X, ry + l.row_h - 1, w - 2 * MARGIN_X, 1, crate::theme::RULE_SUBTLE);
            }
        }
    }

    // Footer navigation (hide Prev/Next when everything fits on 1 page)
    let footer_top = h - FOOTER_H;
    draw_hline(buf, MARGIN_X, footer_top, w - 2 * MARGIN_X, 2, crate::theme::BORDER);

    let (_, py, _, ph) = l.prev_btn;
    if total_pages > 1 {
        crate::theme::draw_nav_button(buf, l.prev_btn, "Prev", false, page > 0, font);
        crate::theme::draw_nav_button(buf, l.next_btn, "Next", true, page + 1 < total_pages, font);
    }
    draw_ui_text_centered(
        buf,
        font,
        &format!("Page {} of {}", page + 1, total_pages),
        w / 2,
        py + (ph - 21) / 2,
        21.0,
        crate::theme::INK,
        None,
    );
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
