//! Brutalist × Bauhaus 3-column Library Shelf with 0.74 Paperwhite cover cards.

use crate::draw::{
    draw_cover_image, draw_hline, draw_ui_text, draw_ui_text_centered, draw_ui_text_right,
    draw_vline, fill_rect, stroke_rect, wrap_ui_text, UiFont,
};
use inkwell_core::{BookEntry, GrayBuffer};

const HEADER_H: i32 = 76;
const FOOTER_H: i32 = 72;
const MARGIN_X: i32 = 32;
const COL_GAP: i32 = 26;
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
    row_gap: i32,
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
    let meta_h = 118; // 2-line title + normalized author + 3px progress rule
    let cell_h = cover_h + meta_h;

    let content_h = (h - HEADER_H - FOOTER_H).max(cell_h * ROWS as i32);
    let slack_y = (content_h - cell_h * ROWS as i32).max(0);
    // Equal architectural vertical rhythm: top pad == row gap == bottom pad
    let gap_unit = (slack_y / 3).max(24);
    let row_gap = gap_unit;
    let grid_top = HEADER_H + (slack_y - row_gap) / 2;

    // Top exposed structural bar cells (full bar height above 2px bottom border)
    let bar_h = HEADER_H - 2;
    let settings_w = 112;
    let dark_w = 152;
    let settings_btn = (w - settings_w, 0, settings_w, bar_h);
    let dark_btn = (settings_btn.0 - dark_w, 0, dark_w, bar_h);

    // Bottom exposed structural rail cells (full rail height below 2px top border)
    let footer_y = h - FOOTER_H + 2;
    let footer_cell_h = FOOTER_H - 2;
    let nav_w = 168;
    let next_btn = (w - nav_w, footer_y, nav_w, footer_cell_h);
    let prev_btn = (next_btn.0 - nav_w, footer_y, nav_w, footer_cell_h);

    ShelfLayout {
        cover_w,
        cover_h,
        cell_h,
        row_gap,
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
    let y = layout.grid_top + row * (layout.cell_h + layout.row_gap);
    (x, y, layout.cover_w, layout.cell_h)
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Normalize author names from `"Last, First"` to `"First Last"` (e.g. `"Ruocchio, Christopher"` -> `"Christopher Ruocchio"`).
pub fn normalize_author(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((last, first)) = trimmed.split_once(',') {
        // Only flip when there is a single comma (avoids mangling "Author A, Author B, Author C")
        if !first.contains(',') {
            let f = first.trim();
            let l = last.trim();
            if !f.is_empty() && !l.is_empty() {
                return format!("{f} {l}");
            }
        }
    }
    trimmed.to_string()
}

/// Render the Brutalist × Bauhaus Library Shelf view into `buf`
/// (in light-mode coordinates; `DisplayBackend` inverts on Dark Mode).
pub fn render_shelf(
    buf: &mut GrayBuffer,
    books: &[BookEntry],
    state: &ShelfState,
    dark_mode: bool,
    font: Option<&UiFont>,
) {
    buf.fill(255);
    let w = buf.width as i32;
    let h = buf.height as i32;
    let layout = compute_layout(buf.width, buf.height);

    // --- Top exposed structural bar (76px, 2px bottom border, 2px vertical hairlines) ---
    let bar_h = HEADER_H - 2;
    let text_y = (bar_h - 22) / 2;

    // Left cell: "01 / LIBRARY" + "07 VOLS"
    draw_ui_text(buf, font, "01 / LIBRARY", MARGIN_X, text_y, 23.0, 0, None);
    let vols_label = format!("{:02} VOLS", books.len());
    draw_ui_text_right(
        buf,
        font,
        &vols_label,
        layout.dark_btn.0 - 24,
        text_y + 1,
        20.0,
        64,
        None,
    );

    // Dark Mode cell (solid black when active, pure white when inactive)
    let (dx, dy, dw, dh) = layout.dark_btn;
    if dark_mode {
        fill_rect(buf, dx, dy, dw, dh, 0);
        draw_ui_text_centered(buf, font, "LIGHT", dx + dw / 2, text_y + 1, 21.0, 255, None);
    } else {
        fill_rect(buf, dx, dy, dw, dh, 255);
        draw_ui_text_centered(buf, font, "DARK", dx + dw / 2, text_y + 1, 21.0, 0, None);
    }
    draw_vline(buf, dx, 0, bar_h, 2, 0);

    // Settings / Aa cell
    let (sx, sy, sw, sh) = layout.settings_btn;
    fill_rect(buf, sx, sy, sw, sh, 255);
    draw_vline(buf, sx, 0, bar_h, 2, 0);
    draw_ui_text_centered(buf, font, "Aa", sx + sw / 2, text_y, 23.0, 0, None);

    // 2px structural bottom hairline for top bar
    draw_hline(buf, 0, HEADER_H - 2, w, 2, 0);

    // --- Empty state ---
    if books.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            "NO EPUB VOLUMES FOUND",
            w / 2,
            h / 2 - 28,
            26.0,
            0,
            None,
        );
        draw_ui_text_centered(
            buf,
            font,
            "PASS --LIBRARY <DIR> OR --BOOK <PATH>",
            w / 2,
            h / 2 + 16,
            19.0,
            85,
            None,
        );
        render_footer(buf, &layout, 0, 1, font);
        return;
    }

    // --- 3-column 0.74 cover grid ---
    let total_pages = books.len().div_ceil(BOOKS_PER_PAGE).max(1);
    let page = state.page.min(total_pages - 1);
    let start = page * BOOKS_PER_PAGE;
    let end = (start + BOOKS_PER_PAGE).min(books.len());

    for (slot, book) in books[start..end].iter().enumerate() {
        let global_idx = start + slot;
        let (cx, cy, cw, _cell_h) = card_rect(&layout, slot);
        let ch = layout.cover_h;
        let author = normalize_author(&book.author);

        // Cover art or Bauhaus typographic placeholder (0px corners, zero shadow)
        let drew_cover = book
            .cover_bytes
            .as_deref()
            .map(|b| draw_cover_image(buf, b, cx, cy, cw, ch))
            .unwrap_or(false);

        if !drew_cover {
            fill_rect(buf, cx, cy, cw, ch, 244);
            stroke_rect(buf, cx + 14, cy + 14, cw - 28, ch - 28, 2, 0);
            let lines = wrap_ui_text(font, &book.title, 23.0, cw - 48, 4);
            let mut ty = cy + ch / 2 - ((lines.len() as i32) * 29) / 2 - 10;
            for line in &lines {
                draw_ui_text_centered(buf, font, line, cx + cw / 2, ty, 23.0, 0, Some(cw - 44));
                ty += 29;
            }
            draw_hline(buf, cx + cw / 2 - 32, ty + 10, 64, 2, 0);
            draw_ui_text_centered(
                buf,
                font,
                &author,
                cx + cw / 2,
                ty + 24,
                18.0,
                55,
                Some(cw - 44),
            );
        }

        // Sharp 2px solid black outer frame around cover
        stroke_rect(buf, cx, cy, cw, ch, 2, 0);

        // Solid-black index tag ("01", "02", ...) in top-left corner of the card
        let tag_w = 46;
        let tag_h = 32;
        fill_rect(buf, cx, cy, tag_w, tag_h, 0);
        let idx_str = format!("{:02}", global_idx + 1);
        draw_ui_text_centered(
            buf,
            font,
            &idx_str,
            cx + tag_w / 2,
            cy + 6,
            18.0,
            255,
            None,
        );

        // Metadata below cover: 2-line title + normalized author + 3px progress rule
        let title_y = cy + ch + 12;
        let title_lines = wrap_ui_text(font, &book.title, 21.0, cw, 2);
        let mut ty = title_y;
        for line in &title_lines {
            draw_ui_text(buf, font, line, cx, ty, 21.0, 0, Some(cw));
            ty += 26;
        }

        let author_y = title_y + 56;
        draw_ui_text(buf, font, &author, cx, author_y, 18.0, 75, Some(cw));

        // 3px progress rule at the bottom of the card metadata
        let rule_y = cy + ch + 96;
        fill_rect(buf, cx, rule_y, cw, 3, 204);
        let progress_frac = if book.last_chapter > 0 || book.last_page > 0 {
            (((book.last_chapter * 10 + book.last_page) as f32) / 100.0).clamp(0.08, 1.0)
        } else {
            0.0
        };
        if progress_frac > 0.0 {
            let filled_w = ((cw as f32) * progress_frac).round() as i32;
            fill_rect(buf, cx, rule_y, filled_w.max(8).min(cw), 3, 0);
        }
    }

    // --- Bottom exposed structural rail (72px, 2px top border) ---
    render_footer(buf, &layout, page, total_pages, font);
}

fn render_footer(
    buf: &mut GrayBuffer,
    layout: &ShelfLayout,
    page: usize,
    total_pages: usize,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let footer_top = h - FOOTER_H;
    let cell_h = FOOTER_H - 2;
    let text_y = footer_top + 2 + (cell_h - 20) / 2;

    fill_rect(buf, 0, footer_top, w, FOOTER_H, 255);
    draw_hline(buf, 0, footer_top, w, 2, 0);

    let page_str = format!("PAGE {:02} / {:02}", page + 1, total_pages);
    draw_ui_text(buf, font, &page_str, MARGIN_X, text_y, 20.0, 0, None);

    // [ < PREV ] cell
    let (px, py, pw, ph) = layout.prev_btn;
    draw_vline(buf, px, py, ph, 2, 0);
    let prev_ink = if page > 0 { 0 } else { 170 };
    draw_ui_text_centered(buf, font, "< PREV", px + pw / 2, text_y, 20.0, prev_ink, None);

    // [ NEXT > ] cell
    let (nx, ny, nw, nh) = layout.next_btn;
    draw_vline(buf, nx, ny, nh, 2, 0);
    let next_ink = if page + 1 < total_pages { 0 } else { 170 };
    draw_ui_text_centered(buf, font, "NEXT >", nx + nw / 2, text_y, 20.0, next_ink, None);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_last_first_author_names() {
        assert_eq!(
            normalize_author("Ruocchio, Christopher"),
            "Christopher Ruocchio"
        );
        assert_eq!(
            normalize_author("Christopher Ruocchio"),
            "Christopher Ruocchio"
        );
        assert_eq!(normalize_author("  Tolkien, J.R.R. "), "J.R.R. Tolkien");
    }
}
