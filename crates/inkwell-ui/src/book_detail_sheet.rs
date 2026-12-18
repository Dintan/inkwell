//! Fine-press Book Jacket Details modal sheet (triggered by LongPress on a shelf book).

use crate::draw::{
    clamp_rect, draw_cover_image, draw_hardcover_spine_crease, draw_hline, draw_star_icon,
    draw_ui_text, draw_ui_text_bold, draw_ui_text_centered, draw_ui_text_centered_bold, fill_rect,
    measure_ui_text, stroke_rect, wrap_ui_text, UiFont,
};
use crate::shelf::{clean_display_title, normalize_author};
use inkwell_core::{BookEntry, GrayBuffer, Rect};

const COVER_ASPECT: f32 = 0.74;
const STAR_TOUCH_SIZE: i32 = 48;
const STAR_GAP: i32 = 8;

/// Read-only view model for the Book Jacket Details modal sheet.
#[derive(Debug, Clone, Copy)]
pub struct BookDetailView<'a> {
    pub book: &'a BookEntry,
    pub description: Option<&'a str>,
}

/// Interactive actions emitted by the Book Jacket Details modal sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BookDetailAction {
    ReadBook,
    ToggleFinished,
    ResetProgress,
    SetRating(u8),
    Close,
}

#[derive(Debug, Clone, Copy)]
struct DetailLayout {
    landscape: bool,
    card: (i32, i32, i32, i32),
    pad_x: i32,
    close_btn: (i32, i32, i32, i32),
    cover: (i32, i32, i32, i32),
    meta_x: i32,
    meta_w: i32,
    star_rects: [(i32, i32, i32, i32); 5],
    hero_divider_y: i32,
    synopsis_label_y: i32,
    synopsis_top: i32,
    synopsis_bottom: i32,
    footer_divider_y: i32,
    read_btn: (i32, i32, i32, i32),
    finished_btn: (i32, i32, i32, i32),
    reset_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32) -> DetailLayout {
    let w = width as i32;
    let h = height as i32;
    let landscape = width > height;

    let (card_w, card_h) = if landscape {
        ((w - 220).clamp(760, 1160), (h - 92).clamp(640, 940))
    } else {
        ((w - 96).clamp(640, 980), (h - 160).clamp(860, 1140))
    };
    let card_x = ((w - card_w) / 2).max(0);
    let card_y = ((h - card_h) / 2).max(0);
    let card = (card_x, card_y, card_w, card_h);

    let pad_x = 36;
    let pad_y = if landscape { 28 } else { 34 };
    let inner_x = card_x + pad_x;
    let content_w = (card_w - 2 * pad_x).max(200);

    let close_sz = if landscape { 52 } else { 56 };
    let close_btn = (
        card_x + card_w - pad_x - close_sz,
        card_y + pad_y,
        close_sz,
        close_sz,
    );

    // Locked 0.74 hardcover thumbnail in top hero row
    let cover_w = if landscape { 188 } else { 212 };
    let cover_h = ((cover_w as f32) / COVER_ASPECT).round() as i32;
    let cover = (inner_x, card_y + pad_y, cover_w, cover_h);

    let meta_x = cover.0 + cover.2 + 28;
    let meta_w = (card_x + card_w - pad_x - meta_x).max(160);

    // Interactive 1–5★ personal rating row anchored deterministically at bottom of hero column
    let stars_y = cover.1 + cover.3 - STAR_TOUCH_SIZE;
    let mut star_rects = [(0, 0, 0, 0); 5];
    for (idx, slot) in star_rects.iter_mut().enumerate() {
        let sx = meta_x + (idx as i32) * (STAR_TOUCH_SIZE + STAR_GAP);
        *slot = (sx, stars_y, STAR_TOUCH_SIZE, STAR_TOUCH_SIZE);
    }

    let hero_divider_y = cover.1 + cover.3 + if landscape { 22 } else { 28 };
    let synopsis_label_y = hero_divider_y + if landscape { 18 } else { 22 };
    let synopsis_top = synopsis_label_y + if landscape { 28 } else { 32 };

    // Bottom action bar: Read Book (primary) | Mark Finished/Unread | Reset
    let btn_h = if landscape { 58 } else { 64 };
    let btn_y = card_y + card_h - pad_y - btn_h;
    let footer_divider_y = btn_y - if landscape { 18 } else { 22 };
    let synopsis_bottom = (footer_divider_y - 16).max(synopsis_top + 32);

    let btn_gap = 16;
    let avail_btn_w = (content_w - 2 * btn_gap).max(240);
    let read_w = (avail_btn_w * 42) / 100;
    let finished_w = (avail_btn_w * 36) / 100;
    let reset_w = (avail_btn_w - read_w - finished_w).max(80);

    let read_btn = (inner_x, btn_y, read_w, btn_h);
    let finished_btn = (read_btn.0 + read_btn.2 + btn_gap, btn_y, finished_w, btn_h);
    let reset_btn = (
        finished_btn.0 + finished_btn.2 + btn_gap,
        btn_y,
        reset_w,
        btn_h,
    );

    DetailLayout {
        landscape,
        card,
        pad_x,
        close_btn,
        cover,
        meta_x,
        meta_w,
        star_rects,
        hero_divider_y,
        synopsis_label_y,
        synopsis_top,
        synopsis_bottom,
        footer_divider_y,
        read_btn,
        finished_btn,
        reset_btn,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

fn format_duration_seconds(seconds: u64) -> String {
    if seconds == 0 {
        return String::new();
    }
    let total_mins = seconds / 60;
    if total_mins == 0 {
        return "<1m".to_string();
    }
    if total_mins < 60 {
        format!("{total_mins}m")
    } else {
        let h = total_mins / 60;
        let m = total_mins % 60;
        if m == 0 {
            format!("{h}h")
        } else {
            format!("{h}h {m}m")
        }
    }
}

fn format_series_badge(book: &BookEntry) -> Option<String> {
    let series = book.series.as_deref()?.trim();
    if series.is_empty() {
        return None;
    }
    match book.series_index {
        Some(idx) if idx.is_finite() && idx > 0.0 => {
            if (idx - idx.round()).abs() < 0.01 {
                Some(format!("{series} #{}", idx.round() as i32))
            } else {
                Some(format!("{series} #{idx:.1}"))
            }
        }
        _ => Some(series.to_string()),
    }
}

fn format_reading_status(book: &BookEntry) -> String {
    let dur = format_duration_seconds(book.total_seconds_read);
    if book.finished {
        if dur.is_empty() {
            "Finished".to_string()
        } else {
            format!("Finished · {dur}")
        }
    } else if book.progress_percent > 0
        || book.last_chapter > 0
        || book.last_page > 0
        || book.total_seconds_read > 0
    {
        let pct = book.progress_percent.min(100);
        if dur.is_empty() {
            format!("{pct}% read")
        } else {
            format!("{pct}% · {dur} read")
        }
    } else {
        "Unread".to_string()
    }
}

/// Render the fine-press Book Jacket Details modal card over the current buffer.
pub fn render_book_detail_sheet(
    buf: &mut GrayBuffer,
    view: &BookDetailView<'_>,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    if w <= 0 || h <= 0 {
        return;
    }

    let l = compute_layout(buf.width, buf.height);
    let book = view.book;
    let (card_x, card_y, card_w, card_h) = l.card;
    let inner_x = card_x + l.pad_x;
    let content_w = (card_w - 2 * l.pad_x).max(40);

    // Crisp pure-white modal card with 2px solid black border over the shelf
    crate::theme::draw_card_frame(buf, card_x, card_y, card_w, card_h);

    // Top-right `×` close button
    crate::theme::draw_close_button(buf, l.close_btn);

    // --- Hero Row: Hardcover Thumbnail ---
    let (cx, cy, cw, ch) = l.cover;
    let display_title = clean_display_title(&book.title);
    let author = normalize_author(&book.author);

    let drew_cover = book
        .cover_bytes
        .as_deref()
        .map(|bytes| draw_cover_image(buf, bytes, cx, cy, cw, ch))
        .unwrap_or(false);
    if !drew_cover {
        fill_rect(buf, cx, cy, cw, ch, crate::theme::BG);
        let fallback_lines = wrap_ui_text(font, display_title, 18.0, cw - 24, 4);
        let mut ty = cy + ch / 2 - ((fallback_lines.len() as i32) * 22) / 2 - 8;
        for line in &fallback_lines {
            draw_ui_text_centered_bold(
                buf,
                font,
                line,
                cx + cw / 2,
                ty,
                18.0,
                crate::theme::INK,
                Some(cw - 20),
            );
            ty += 22;
        }
        draw_ui_text_centered(
            buf,
            font,
            &author,
            cx + cw / 2,
            ty + 8,
            15.0,
            crate::theme::INK_MUTED,
            Some(cw - 20),
        );
    }
    draw_hardcover_spine_crease(buf, cx, cy, cw, ch);
    stroke_rect(buf, cx, cy, cw, ch, 2, crate::theme::BORDER);

    // --- Hero Row: Title, Author, Series Badge, Status, Community Rating & 1–5★ Personal Rating ---
    let title_sz = if l.landscape { 26.0 } else { 29.0 };
    let title_lh = if l.landscape { 30 } else { 34 };
    let title_max_w = (l.close_btn.0 - l.meta_x - 16).max(120);
    let title_lines = wrap_ui_text(font, display_title, title_sz, title_max_w, 2);
    let mut cursor_y = cy + 2;
    for line in &title_lines {
        draw_ui_text_bold(
            buf,
            font,
            line,
            l.meta_x,
            cursor_y,
            title_sz,
            crate::theme::INK,
            Some(title_max_w),
        );
        cursor_y += title_lh;
    }

    let author_sz = if l.landscape { 20.0 } else { 21.0 };
    cursor_y += if l.landscape { 4 } else { 6 };
    draw_ui_text(
        buf,
        font,
        &author,
        l.meta_x,
        cursor_y,
        author_sz,
        crate::theme::INK_MUTED,
        Some(l.meta_w),
    );
    cursor_y += if l.landscape { 28 } else { 32 };

    // Optional Series + `#N` badge
    if let Some(series_label) = format_series_badge(book) {
        let badge_sz = if l.landscape { 16.0 } else { 17.0 };
        let badge_h = if l.landscape { 30 } else { 32 };
        let badge_tw = measure_ui_text(font, &series_label, badge_sz);
        let badge_w = (badge_tw + 22).clamp(64, l.meta_w);
        crate::theme::draw_badge(
            buf,
            (l.meta_x, cursor_y, badge_w, badge_h),
            &series_label,
            badge_sz,
            false,
            font,
        );
        cursor_y += badge_h + if l.landscape { 10 } else { 12 };
    } else {
        cursor_y += 4;
    }

    // Reading status + optional community rating (`★ 4.4`)
    let status_text = format_reading_status(book);
    let status_sz = if l.landscape { 18.0 } else { 19.0 };
    let max_status_y = l.star_rects[0].1 - if l.landscape { 26 } else { 30 };
    let status_y = cursor_y.min(max_status_y);
    let comm_rating = book.community_rating.filter(|&c| c.is_finite() && c > 0.0);

    let comm_reserve = if let Some(c) = comm_rating {
        let c_str = format!("{c:.1}");
        measure_ui_text(font, &c_str, status_sz) + 34
    } else {
        0
    };
    let status_max_w = (l.meta_w - comm_reserve).max(80);
    let status_w = draw_ui_text_bold(
        buf,
        font,
        &status_text,
        l.meta_x,
        status_y,
        status_sz,
        crate::theme::INK,
        Some(status_max_w),
    );

    if let Some(c) = comm_rating {
        let comm_x = l.meta_x + status_w.min(status_max_w) + 14;
        let sep_w = draw_ui_text(
            buf,
            font,
            "·",
            comm_x,
            status_y,
            status_sz,
            crate::theme::INK_MUTED,
            None,
        );
        let star_r = 8.0_f32;
        let star_cx = (comm_x + sep_w + 10) as f32 + star_r;
        let star_cy = (status_y as f32) + status_sz * 0.5;
        draw_star_icon(buf, star_cx, star_cy, star_r, true, crate::theme::INK_MUTED);
        let c_str = format!("{c:.1}");
        let label_x = (star_cx + star_r + 6.0).round() as i32;
        let remain_w = (l.meta_x + l.meta_w - label_x).max(32);
        draw_ui_text(
            buf,
            font,
            &c_str,
            label_x,
            status_y,
            status_sz,
            crate::theme::INK_MUTED,
            Some(remain_w),
        );
    }

    // Interactive 1–5★ Personal Rating row (five 48×48 touch targets)
    let my_rating = book.my_rating.min(5);
    for (idx, &(sx, sy, sw, sh)) in l.star_rects.iter().enumerate() {
        let star_val = (idx + 1) as u8;
        let filled = star_val <= my_rating;
        let star_cx = (sx + sw / 2) as f32;
        let star_cy = (sy + sh / 2) as f32;
        let star_gray = if filled {
            crate::theme::INK
        } else {
            crate::theme::INK_MUTED
        };
        draw_star_icon(buf, star_cx, star_cy, 15.5, filled, star_gray);
    }

    let rating_note_x = l.star_rects[4].0 + l.star_rects[4].2 + 12;
    let rating_note_w = (l.meta_x + l.meta_w - rating_note_x).max(0);
    if rating_note_w >= 48 {
        let rating_note = if my_rating > 0 {
            format!("{my_rating}/5")
        } else {
            "Rate".to_string()
        };
        let note_sz = if l.landscape { 17.0 } else { 18.0 };
        let note_y = l.star_rects[0].1 + (STAR_TOUCH_SIZE - note_sz as i32) / 2;
        draw_ui_text(
            buf,
            font,
            &rating_note,
            rating_note_x,
            note_y,
            note_sz,
            crate::theme::INK_MUTED,
            Some(rating_note_w),
        );
    }

    // --- Middle Section: Publisher Synopsis / Blurb ---
    draw_hline(buf, inner_x, l.hero_divider_y, content_w, 2, crate::theme::BORDER);
    crate::theme::draw_section_label(
        buf,
        font,
        "SYNOPSIS",
        inner_x,
        l.synopsis_label_y,
        if l.landscape { 15.0 } else { 16.0 },
        Some(content_w),
    );

    let (synopsis_text, synopsis_gray) = match view
        .description
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(desc) => (desc, crate::theme::INK),
        None => (
            "No synopsis available in EPUB metadata.",
            crate::theme::INK_MUTED,
        ),
    };
    let syn_sz = if l.landscape { 20.0 } else { 21.0 };
    let syn_lh = if l.landscape { 28 } else { 31 };
    let max_lines = ((l.synopsis_bottom - l.synopsis_top) / syn_lh).max(1) as usize;
    let wrapped = wrap_ui_text(font, synopsis_text, syn_sz, content_w, max_lines);
    let mut sy = l.synopsis_top;
    for line in &wrapped {
        if sy + syn_lh > l.synopsis_bottom + 4 {
            break;
        }
        draw_ui_text(buf, font, line, inner_x, sy, syn_sz, synopsis_gray, Some(content_w));
        sy += syn_lh;
    }

    // --- Bottom Action Bar ---
    draw_hline(buf, inner_x, l.footer_divider_y, content_w, 2, crate::theme::BORDER);
    let btn_font_sz = if l.landscape { 20.0 } else { 21.0 };
    let finished_label = if book.finished {
        "Mark Unread"
    } else {
        "Mark Finished"
    };

    crate::theme::draw_button(buf, l.read_btn, "Read Book", btn_font_sz, true, true, font);
    crate::theme::draw_button(
        buf,
        l.finished_btn,
        finished_label,
        btn_font_sz,
        false,
        true,
        font,
    );
    crate::theme::draw_button(buf, l.reset_btn, "Reset", btn_font_sz, false, true, font);
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    x: u32,
    y: u32,
) -> Option<(BookDetailAction, Option<Rect>)> {
    let l = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if !in_rect(l.card, ix, iy) {
        return Some((BookDetailAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((
            BookDetailAction::Close,
            clamp_rect(l.close_btn, width, height),
        ));
    }
    for (idx, &rect) in l.star_rects.iter().enumerate() {
        if in_rect(rect, ix, iy) {
            return Some((
                BookDetailAction::SetRating((idx + 1) as u8),
                clamp_rect(rect, width, height),
            ));
        }
    }
    if in_rect(l.read_btn, ix, iy) {
        return Some((
            BookDetailAction::ReadBook,
            clamp_rect(l.read_btn, width, height),
        ));
    }
    if in_rect(l.finished_btn, ix, iy) {
        return Some((
            BookDetailAction::ToggleFinished,
            clamp_rect(l.finished_btn, width, height),
        ));
    }
    if in_rect(l.reset_btn, ix, iy) {
        return Some((
            BookDetailAction::ResetProgress,
            clamp_rect(l.reset_btn, width, height),
        ));
    }
    None
}

/// Hit-test a tap `(x, y)` on the Book Jacket Details modal sheet.
pub fn hit_test(width: u32, height: u32, x: u32, y: u32) -> Option<BookDetailAction> {
    hit_test_with_rect(width, height, x, y).map(|(action, _)| action)
}

/// Return the exact pixel `Rect` of the tapped Book Jacket Details widget at `(x, y)`.
pub fn hit_rect(width: u32, height: u32, x: u32, y: u32) -> Option<Rect> {
    hit_test_with_rect(width, height, x, y).and_then(|(_, rect)| rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn sample_book() -> BookEntry {
        BookEntry {
            id: "b1".into(),
            title: "[The Sun Eater 01] Empire of Silence".into(),
            author: "Ruocchio, Christopher".into(),
            series: Some("The Sun Eater".into()),
            series_index: Some(1.0),
            language: "en".into(),
            path: PathBuf::from("book.epub"),
            cover_bytes: None,
            last_chapter: 4,
            last_page: 12,
            stack_count: 1,
            stack_finished_count: 0,
            is_up_next: false,
            progress_percent: 42,
            finished: false,
            total_seconds_read: 11_700, // 3h 15m
            last_opened_unix: 1_700_000_000,
            my_rating: 4,
            community_rating: Some(4.4),
        }
    }

    #[test]
    fn renders_portrait_and_landscape_with_and_without_synopsis() {
        let book = sample_book();
        let with_desc = BookDetailView {
            book: &book,
            description: Some(
                "A sweeping chronicle of a distant empire across the stars, recorded in the memoirs of a legendary exile.",
            ),
        };
        let without_desc = BookDetailView {
            book: &book,
            description: None,
        };

        for &(w, h) in &[(1072u32, 1448u32), (1448u32, 1072u32)] {
            let mut buf = GrayBuffer::new(w, h, 220);
            render_book_detail_sheet(&mut buf, &with_desc, None);
            assert!(buf.pixels.iter().any(|&p| p == 0));
            assert!(buf.pixels.iter().any(|&p| p == 255));

            let mut buf_empty = GrayBuffer::new(w, h, 220);
            render_book_detail_sheet(&mut buf_empty, &without_desc, None);
            assert!(buf_empty.pixels.iter().any(|&p| p == 0));
        }
    }

    #[test]
    fn hit_test_and_hit_rect_cover_all_controls_both_orientations() {
        for &(w, h) in &[(1072u32, 1448u32), (1448u32, 1072u32)] {
            let l = compute_layout(w, h);

            // Cover preserves locked 0.74 aspect ratio
            let aspect = (l.cover.2 as f32) / (l.cover.3 as f32);
            assert!((aspect - COVER_ASPECT).abs() < 0.01);

            // Backdrop tap outside card closes with None hit_rect
            assert_eq!(hit_test(w, h, 4, 4), Some(BookDetailAction::Close));
            assert_eq!(hit_rect(w, h, 4, 4), None);

            // Close pill
            let cx = (l.close_btn.0 + l.close_btn.2 / 2) as u32;
            let cy = (l.close_btn.1 + l.close_btn.3 / 2) as u32;
            assert_eq!(hit_test(w, h, cx, cy), Some(BookDetailAction::Close));
            assert!(hit_rect(w, h, cx, cy).is_some());

            // 1–5★ touch targets (48×48 each)
            for (idx, &(sx, sy, sw, sh)) in l.star_rects.iter().enumerate() {
                assert_eq!(sw, 48);
                assert_eq!(sh, 48);
                let tx = (sx + sw / 2) as u32;
                let ty = (sy + sh / 2) as u32;
                assert_eq!(
                    hit_test(w, h, tx, ty),
                    Some(BookDetailAction::SetRating((idx + 1) as u8))
                );
                assert!(hit_rect(w, h, tx, ty).is_some());
            }

            // Action buttons
            for &(rect, expected) in &[
                (l.read_btn, BookDetailAction::ReadBook),
                (l.finished_btn, BookDetailAction::ToggleFinished),
                (l.reset_btn, BookDetailAction::ResetProgress),
            ] {
                let tx = (rect.0 + rect.2 / 2) as u32;
                let ty = (rect.1 + rect.3 / 2) as u32;
                assert_eq!(hit_test(w, h, tx, ty), Some(expected));
                assert!(hit_rect(w, h, tx, ty).is_some());
            }
        }
    }

    #[test]
    fn formatting_helpers_match_expected_copy() {
        let mut b = sample_book();
        assert_eq!(format_reading_status(&b), "42% · 3h 15m read");
        assert_eq!(format_series_badge(&b).as_deref(), Some("The Sun Eater #1"));

        b.finished = true;
        b.total_seconds_read = 29_400; // 8h 10m
        assert_eq!(format_reading_status(&b), "Finished · 8h 10m");

        b.finished = false;
        b.progress_percent = 0;
        b.last_chapter = 0;
        b.last_page = 0;
        b.total_seconds_read = 0;
        assert_eq!(format_reading_status(&b), "Unread");
    }
}
