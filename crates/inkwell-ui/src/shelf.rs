//! Minimalist 3-column Library Shelf with 0.74 Paperwhite aspect-ratio cover cards.

use crate::draw::{
    draw_cover_image, draw_hline, draw_ui_text, draw_ui_text_centered, fill_rect,
    fill_rounded_rect, stroke_rect, stroke_rounded_rect, wrap_ui_text, UiFont,
};
use inkwell_core::{BookEntry, GrayBuffer};

const HEADER_H: i32 = 96;
const FOOTER_H: i32 = 76;
const MARGIN_X: i32 = 52;
const COL_GAP: i32 = 38;
const ROW_GAP: i32 = 42;
const COLS: usize = 3;
const ROWS: usize = 2;
pub const BOOKS_PER_PAGE: usize = COLS * ROWS;
const COVER_ASPECT: f32 = 0.74; // Paperwhite native aspect ratio

#[derive(Debug, Clone, Default)]
pub struct ShelfState {
    pub page: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfAction {
    OpenBook(usize),
    ToggleDarkMode,
    OpenSettings,
    PrevPage,
    NextPage,
}

#[derive(Debug, Clone, Copy)]
struct ShelfLayout {
    cover_w: i32,
    cover_h: i32,
    cell_h: i32,
    grid_top: i32,
    dark_btn: (i32, i32, i32, i32),
    settings_btn: (i32, i32, i32, i32),
    prev_btn: (i32, i32, i32, i32),
    next_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32) -> ShelfLayout {
    let w = width as i32;
    let h = height as i32;
    let avail_w = w - 2 * MARGIN_X - (COLS as i32 - 1) * COL_GAP;
    let cover_w = (avail_w / COLS as i32).max(120);
    let cover_h = ((cover_w as f32) / COVER_ASPECT).round() as i32;
    let meta_h = 128; // series badge + 2-line title + author
    let cell_h = cover_h + meta_h;
    let grid_top = HEADER_H + 38;

    let btn_h = 46;
    let btn_y = (HEADER_H - btn_h) / 2;
    let settings_w = 112;
    let dark_w = 122;
    let settings_btn = (w - MARGIN_X - settings_w, btn_y, settings_w, btn_h);
    let dark_btn = (settings_btn.0 - 16 - dark_w, btn_y, dark_w, btn_h);

    let footer_y = h - FOOTER_H + 14;
    let nav_w = 140;
    let nav_h = 46;
    let prev_btn = (MARGIN_X, footer_y, nav_w, nav_h);
    let next_btn = (w - MARGIN_X - nav_w, footer_y, nav_w, nav_h);

    ShelfLayout {
        cover_w,
        cover_h,
        cell_h,
        grid_top,
        dark_btn,
        settings_btn,
        prev_btn,
        next_btn,
    }
}

fn card_rect(layout: &ShelfLayout, slot: usize) -> (i32, i32, i32, i32) {
    let col = (slot % COLS) as i32;
    let row = (slot / COLS) as i32;
    let x = MARGIN_X + col * (layout.cover_w + COL_GAP);
    let y = layout.grid_top + row * (layout.cell_h + ROW_GAP);
    (x, y, layout.cover_w, layout.cell_h)
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Render the Library Shelf view into `buf` (in light-mode coordinates; `DisplayBackend` inverts on Dark Mode).
pub fn render_shelf(
    buf: &mut GrayBuffer,
    books: &[BookEntry],
    state: &ShelfState,
    dark_mode: bool,
    font: Option<&UiFont>,
) {
    buf.fill(255);
    let layout = compute_layout(buf.width, buf.height);

    // --- Top minimalist header bar ---
    draw_ui_text(buf, font, "INKWELL", MARGIN_X, 30, 32.0, 16, None);

    let count_label = if books.len() == 1 {
        "1 book".to_string()
    } else {
        format!("{} books", books.len())
    };
    let title_w = crate::draw::measure_ui_text(font, "INKWELL", 32.0);
    fill_rounded_rect(
        buf,
        (MARGIN_X + title_w + 22) as f32,
        30.0,
        118.0,
        34.0,
        17.0,
        240,
    );
    draw_ui_text_centered(
        buf,
        font,
        &count_label,
        MARGIN_X + title_w + 22 + 59,
        37,
        20.0,
        75,
        Some(108),
    );

    // Dark Mode pill button
    let (dx, dy, dw, dh) = layout.dark_btn;
    if dark_mode {
        fill_rounded_rect(buf, dx as f32, dy as f32, dw as f32, dh as f32, 23.0, 24);
        draw_ui_text_centered(buf, font, "Light", dx + dw / 2, dy + 11, 22.0, 255, None);
    } else {
        fill_rounded_rect(buf, dx as f32, dy as f32, dw as f32, dh as f32, 23.0, 246);
        stroke_rounded_rect(
            buf,
            dx as f32,
            dy as f32,
            dw as f32,
            dh as f32,
            23.0,
            1.5,
            150,
        );
        draw_ui_text_centered(buf, font, "Dark", dx + dw / 2, dy + 11, 22.0, 24, None);
    }

    // Settings / Aa pill button
    let (sx, sy, sw, sh) = layout.settings_btn;
    fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, 23.0, 246);
    stroke_rounded_rect(
        buf,
        sx as f32,
        sy as f32,
        sw as f32,
        sh as f32,
        23.0,
        1.5,
        150,
    );
    draw_ui_text_centered(buf, font, "Aa", sx + sw / 2, sy + 10, 24.0, 20, None);

    draw_hline(buf, 0, HEADER_H - 1, buf.width as i32, 1, 210);

    // --- Empty state ---
    if books.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            "No EPUB books found",
            (buf.width / 2) as i32,
            (buf.height / 2) as i32 - 30,
            30.0,
            70,
            None,
        );
        draw_ui_text_centered(
            buf,
            font,
            "Pass --library <DIR> or --book <PATH>",
            (buf.width / 2) as i32,
            (buf.height / 2) as i32 + 16,
            22.0,
            125,
            None,
        );
        return;
    }

    // --- 3-column cover grid ---
    let total_pages = books.len().div_ceil(BOOKS_PER_PAGE).max(1);
    let page = state.page.min(total_pages - 1);
    let start = page * BOOKS_PER_PAGE;
    let end = (start + BOOKS_PER_PAGE).min(books.len());

    for (slot, book) in books[start..end].iter().enumerate() {
        let (cx, cy, cw, _ch) = card_rect(&layout, slot);
        let ch = layout.cover_h;

        // Subtle e-ink drop shadow
        fill_rect(buf, cx + 4, cy + 5, cw, ch, 224);

        // Cover art or minimalist typographic placeholder
        let drew_cover = book
            .cover_bytes
            .as_deref()
            .map(|b| draw_cover_image(buf, b, cx, cy, cw, ch))
            .unwrap_or(false);

        if !drew_cover {
            fill_rect(buf, cx, cy, cw, ch, 244);
            stroke_rect(buf, cx + 12, cy + 12, cw - 24, ch - 24, 1, 185);
            let lines = wrap_ui_text(font, &book.title, 24.0, cw - 44, 4);
            let mut ty = cy + ch / 2 - ((lines.len() as i32) * 30) / 2 - 12;
            for line in &lines {
                draw_ui_text_centered(buf, font, line, cx + cw / 2, ty, 24.0, 28, Some(cw - 40));
                ty += 30;
            }
            draw_hline(buf, cx + cw / 2 - 28, ty + 10, 56, 1, 140);
            draw_ui_text_centered(
                buf,
                font,
                &book.author,
                cx + cw / 2,
                ty + 24,
                18.0,
                95,
                Some(cw - 40),
            );
        }

        // Crisp 1px cover frame
        stroke_rect(buf, cx, cy, cw, ch, 1, 130);

        // Metadata below cover
        let mut meta_y = cy + ch + 12;

        if let Some(series) = &book.series {
            let badge = match book.series_index {
                Some(idx) if (idx - idx.round()).abs() < 0.01 => {
                    format!("{} #{}", series, idx.round() as i32)
                }
                Some(idx) => format!("{} #{:.1}", series, idx),
                None => series.clone(),
            };
            let badge_w = (crate::draw::measure_ui_text(font, &badge, 17.0) + 18).min(cw);
            fill_rounded_rect(buf, cx as f32, meta_y as f32, badge_w as f32, 24.0, 12.0, 236);
            draw_ui_text(
                buf,
                font,
                &badge,
                cx + 9,
                meta_y + 3,
                17.0,
                60,
                Some(badge_w - 14),
            );
            meta_y += 30;
        }

        let title_lines = wrap_ui_text(font, &book.title, 22.0, cw, 2);
        for line in &title_lines {
            draw_ui_text(buf, font, line, cx, meta_y, 22.0, 18, Some(cw));
            meta_y += 26;
        }

        draw_ui_text(
            buf,
            font,
            &book.author,
            cx,
            meta_y + 2,
            19.0,
            100,
            Some(cw),
        );
    }

    // --- Pagination footer ---
    if total_pages > 1 {
        let footer_top = buf.height as i32 - FOOTER_H;
        draw_hline(buf, MARGIN_X, footer_top, buf.width as i32 - 2 * MARGIN_X, 1, 220);

        if page > 0 {
            let (px, py, pw, ph) = layout.prev_btn;
            fill_rounded_rect(buf, px as f32, py as f32, pw as f32, ph as f32, 23.0, 246);
            stroke_rounded_rect(
                buf,
                px as f32,
                py as f32,
                pw as f32,
                ph as f32,
                23.0,
                1.5,
                150,
            );
            draw_ui_text_centered(buf, font, "< Prev", px + pw / 2, py + 11, 21.0, 24, None);
        }

        let page_str = format!("Page {} of {}", page + 1, total_pages);
        draw_ui_text_centered(
            buf,
            font,
            &page_str,
            (buf.width / 2) as i32,
            footer_top + 25,
            21.0,
            90,
            None,
        );

        if page + 1 < total_pages {
            let (nx, ny, nw, nh) = layout.next_btn;
            fill_rounded_rect(buf, nx as f32, ny as f32, nw as f32, nh as f32, 23.0, 246);
            stroke_rounded_rect(
                buf,
                nx as f32,
                ny as f32,
                nw as f32,
                nh as f32,
                23.0,
                1.5,
                150,
            );
            draw_ui_text_centered(buf, font, "Next >", nx + nw / 2, ny + 11, 21.0, 24, None);
        }
    }
}

/// Hit-test a tap at `(x, y)` on the Library Shelf view.
pub fn hit_test(
    width: u32,
    height: u32,
    books_len: usize,
    state: &ShelfState,
    x: u32,
    y: u32,
) -> Option<ShelfAction> {
    let layout = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if in_rect(layout.dark_btn, ix, iy) {
        return Some(ShelfAction::ToggleDarkMode);
    }
    if in_rect(layout.settings_btn, ix, iy) {
        return Some(ShelfAction::OpenSettings);
    }

    let total_pages = books_len.div_ceil(BOOKS_PER_PAGE).max(1);
    let page = state.page.min(total_pages - 1);

    if total_pages > 1 {
        if page > 0 && in_rect(layout.prev_btn, ix, iy) {
            return Some(ShelfAction::PrevPage);
        }
        if page + 1 < total_pages && in_rect(layout.next_btn, ix, iy) {
            return Some(ShelfAction::NextPage);
        }
    }

    let start = page * BOOKS_PER_PAGE;
    let end = (start + BOOKS_PER_PAGE).min(books_len);
    for slot in 0..(end - start) {
        if in_rect(card_rect(&layout, slot), ix, iy) {
            return Some(ShelfAction::OpenBook(start + slot));
        }
    }

    None
}
