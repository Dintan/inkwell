//! Modern Paper / Printed Ledger Reading Journal & Stats modal sheet.

use crate::draw::{
    clamp_rect, draw_bauhaus_close_icon, draw_hline, draw_ui_text, draw_ui_text_bold,
    draw_ui_text_centered, draw_ui_text_centered_bold, draw_ui_text_right, fill_rounded_rect,
    fill_top_rounded_rect, stroke_rounded_rect, stroke_top_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

const SHEET_RADIUS: f32 = 24.0;

#[derive(Debug, Clone)]
pub struct DayBar {
    /// Short day label, e.g. "Mon", "Tue", ..., "Today".
    pub label: String,
    pub minutes: u32,
    pub pages: u32,
}

#[derive(Debug, Clone)]
pub struct StatsBookRow {
    pub title: String,
    pub author: String,
    pub progress_percent: u8,
    pub total_seconds_read: u64,
    pub finished: bool,
}

#[derive(Debug, Clone, Default)]
pub struct ReadingStatsView {
    pub today_minutes: u32,
    pub today_pages: u32,
    pub streak_days: u32,
    pub books_finished: usize,
    pub total_minutes_all_time: u64,
    pub pages_per_hour: u32,
    pub last_7_days: Vec<DayBar>,
    pub recent_books: Vec<StatsBookRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatsAction {
    Close,
}

#[derive(Debug, Clone, Copy)]
struct StatsLayout {
    landscape: bool,
    margin_x: i32,
    sheet_top: i32,
    close_btn: (i32, i32, i32, i32),
    header_line_y: i32,
    kpi_y: i32,
    kpi_h: i32,
    kpi_gap: i32,
    chart_header_y: i32,
    chart_top: i32,
    chart_bottom: i32,
    recent_header_y: i32,
    list_top: i32,
    row_h: i32,
    max_recent_rows: usize,
}

fn compute_layout(width: u32, height: u32) -> StatsLayout {
    let w = width as i32;
    let h = height as i32;
    let landscape = height < 1200;

    let margin_x = if landscape { 48 } else { 44 };
    let sheet_top = if landscape { 44 } else { 88 };

    let close_sz = if landscape { 56 } else { 62 };
    let btn_y = sheet_top + if landscape { 26 } else { 32 };
    let close_btn = ((w - margin_x - close_sz).max(0), btn_y, close_sz, close_sz);

    let header_line_y = sheet_top + if landscape { 94 } else { 108 };

    let kpi_y = header_line_y + if landscape { 18 } else { 24 };
    let kpi_h = if landscape { 114 } else { 138 };
    let kpi_gap = if landscape { 18 } else { 16 };

    let chart_header_y = kpi_y + kpi_h + if landscape { 24 } else { 34 };
    let chart_top = chart_header_y + if landscape { 26 } else { 32 };
    let chart_h = if landscape { 206 } else { 266 };
    let chart_bottom = chart_top + chart_h;

    let recent_header_y = chart_bottom + if landscape { 24 } else { 36 };
    let list_top = recent_header_y + if landscape { 28 } else { 34 };
    let max_recent_rows = if landscape { 3 } else { 5 };

    let bottom_pad = if landscape { 24 } else { 36 };
    let avail_list_h = (h - list_top - bottom_pad).max(max_recent_rows as i32 * 56);
    let row_h = (avail_list_h / max_recent_rows as i32).clamp(64, if landscape { 98 } else { 112 });

    StatsLayout {
        landscape,
        margin_x,
        sheet_top,
        close_btn,
        header_line_y,
        kpi_y,
        kpi_h,
        kpi_gap,
        chart_header_y,
        chart_top,
        chart_bottom,
        recent_header_y,
        list_top,
        row_h,
        max_recent_rows,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

fn format_minutes_metric(minutes: u32) -> String {
    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes % 60 == 0 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}h {}m", minutes / 60, minutes % 60)
    }
}

fn format_bar_minutes(minutes: u32) -> String {
    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes % 60 == 0 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}h{:02}m", minutes / 60, minutes % 60)
    }
}

fn format_total_all_time(total_minutes: u64) -> String {
    if total_minutes < 60 {
        format!("{total_minutes}m total")
    } else {
        format!("{:.1}h total", (total_minutes as f64) / 60.0)
    }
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

fn render_kpi_card(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    landscape: bool,
    kicker: &str,
    metric: &str,
    sub_label: &str,
) {
    if w <= 0 || h <= 0 {
        return;
    }
    let r = 12.0;
    fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 250);
    stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 1.2, 210);
    if kicker == "TODAY" {
        fill_rounded_rect(buf, (x + 14) as f32, y as f32, (w - 28).max(16) as f32, 3.0, 1.5, 18);
    }

    let pad_x = if landscape { 20 } else { 18 };
    let text_max_w = (w - 2 * pad_x).max(20);

    let kicker_size = if landscape { 14.0 } else { 15.0 };
    let metric_size = if landscape { 28.0 } else { 31.0 };
    let sub_size = if landscape { 17.0 } else { 18.0 };

    let kicker_y = y + if landscape { 14 } else { 18 };
    let metric_y = y + if landscape { 38 } else { 48 };
    let sub_y = y + if landscape { 78 } else { 96 };

    draw_ui_text(
        buf,
        font,
        kicker,
        x + pad_x,
        kicker_y,
        kicker_size,
        108,
        Some(text_max_w),
    );
    draw_ui_text_bold(
        buf,
        font,
        metric,
        x + pad_x,
        metric_y,
        metric_size,
        14,
        Some(text_max_w),
    );
    draw_ui_text(
        buf,
        font,
        sub_label,
        x + pad_x,
        sub_y,
        sub_size,
        100,
        Some(text_max_w),
    );
}

/// Render the printed-ledger Reading Journal / Stats modal sheet.
pub fn render_stats_sheet(buf: &mut GrayBuffer, view: &ReadingStatsView, font: Option<&UiFont>) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    if w <= 0 || h <= 0 {
        return;
    }

    let l = compute_layout(buf.width, buf.height);
    let content_w = (w - 2 * l.margin_x).max(0);

    // Top-rounded white sheet container
    let sheet_h = (h - l.sheet_top).max(0);
    fill_top_rounded_rect(
        buf,
        0.0,
        l.sheet_top as f32,
        w as f32,
        sheet_h as f32,
        SHEET_RADIUS,
        255,
    );
    stroke_top_rounded_rect(
        buf,
        0.0,
        l.sheet_top as f32,
        w as f32,
        sheet_h as f32,
        SHEET_RADIUS,
        1.5,
        184,
    );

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

    // Header: bold "Reading Journal" title + rounded-square close button
    let title_size = if l.landscape { 30.0 } else { 32.0 };
    let title_y = l.sheet_top + if l.landscape { 36 } else { 44 };
    let title_max_w = (l.close_btn.0 - l.margin_x - 20).max(40);
    draw_ui_text_bold(
        buf,
        font,
        "Reading Journal",
        l.margin_x,
        title_y,
        title_size,
        14,
        Some(title_max_w),
    );

    let (cx, cy, cw, ch) = l.close_btn;
    let cr = 12.0;
    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, cr, 246);
    stroke_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, cr, 1.2, 204);
    draw_bauhaus_close_icon(
        buf,
        (cx + cw / 2) as f32,
        (cy + ch / 2) as f32,
        if l.landscape { 9.5 } else { 10.5 },
        2.4,
        28,
    );

    draw_hline(buf, l.margin_x, l.header_line_y, content_w, 1, 228);

    // 4 KPI Cards Row: TODAY | STREAK | FINISHED | PACE
    let card_w = ((content_w - 3 * l.kpi_gap) / 4).max(40);
    let today_metric = format_minutes_metric(view.today_minutes);
    let today_sub = if view.today_pages == 1 {
        "1 page".to_string()
    } else {
        format!("{} pages", view.today_pages)
    };
    let streak_metric = if view.streak_days == 1 {
        "1 day".to_string()
    } else {
        format!("{} days", view.streak_days)
    };
    let finished_metric = if view.books_finished == 1 {
        "1 book".to_string()
    } else {
        format!("{} books", view.books_finished)
    };
    let finished_sub = format_total_all_time(view.total_minutes_all_time);
    let pace_metric = format!("{} p/hr", view.pages_per_hour);

    let kpis = [
        ("TODAY", today_metric.as_str(), today_sub.as_str()),
        ("STREAK", streak_metric.as_str(), "current"),
        ("FINISHED", finished_metric.as_str(), finished_sub.as_str()),
        ("PACE", pace_metric.as_str(), "avg speed"),
    ];
    for (idx, (kicker, metric, sub)) in kpis.iter().enumerate() {
        let kx = l.margin_x + (idx as i32) * (card_w + l.kpi_gap);
        render_kpi_card(
            buf,
            font,
            kx,
            l.kpi_y,
            card_w,
            l.kpi_h,
            l.landscape,
            kicker,
            metric,
            sub,
        );
    }

    // 7-Day Reading Activity Bar Chart
    let days: &[DayBar] = if view.last_7_days.len() > 7 {
        &view.last_7_days[view.last_7_days.len() - 7..]
    } else {
        &view.last_7_days
    };

    let section_size = if l.landscape { 15.0 } else { 16.0 };
    draw_ui_text_bold(
        buf,
        font,
        "LAST 7 DAYS",
        l.margin_x,
        l.chart_header_y,
        section_size,
        96,
        Some(content_w / 2),
    );

    let week_minutes: u32 = days.iter().map(|d| d.minutes).sum();
    let week_pages: u32 = days.iter().map(|d| d.pages).sum();
    if week_minutes > 0 || week_pages > 0 {
        let summary = format!(
            "{} · {} {}",
            format_minutes_metric(week_minutes),
            week_pages,
            if week_pages == 1 { "page" } else { "pages" }
        );
        draw_ui_text_right(
            buf,
            font,
            &summary,
            w - l.margin_x,
            l.chart_header_y,
            section_size,
            108,
            Some(content_w / 2),
        );
    }

    let value_label_h = if l.landscape { 24 } else { 26 };
    let day_label_h = if l.landscape { 30 } else { 34 };
    let bar_top_min = l.chart_top + value_label_h;
    let baseline_y = l.chart_bottom - day_label_h;
    let max_bar_h = (baseline_y - bar_top_min).max(24);

    // Subtle mid-guide hairline and baseline hairline
    let mid_y = bar_top_min + max_bar_h / 2;
    draw_hline(buf, l.margin_x, mid_y, content_w, 1, 240);
    draw_hline(buf, l.margin_x, baseline_y, content_w, 1, 196);

    if days.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            "No reading activity yet",
            w / 2,
            bar_top_min + max_bar_h / 2 - 12,
            20.0,
            128,
            Some(content_w),
        );
    } else {
        let max_minutes = days.iter().map(|d| d.minutes).max().unwrap_or(0).max(1);
        let slots = days.len().max(1) as i32;
        let col_w = (content_w / slots).max(20);
        let bar_w = (col_w * 46 / 100).clamp(24, 62);
        let val_size = if l.landscape { 16.0 } else { 17.0 };
        let day_size = if l.landscape { 17.0 } else { 18.0 };

        for (idx, day) in days.iter().enumerate() {
            let col_x = l.margin_x + (idx as i32) * col_w;
            let col_cx = col_x + col_w / 2;
            let is_today =
                idx + 1 == days.len() || day.label.eq_ignore_ascii_case("today");

            if day.minutes > 0 {
                let scaled = ((day.minutes as f32 / max_minutes as f32) * (max_bar_h as f32))
                    .round() as i32;
                let bar_h = scaled.clamp(6, max_bar_h);
                let bar_y = baseline_y - bar_h;
                let bar_x = col_cx - bar_w / 2;
                let bar_gray = if is_today { 18 } else { 96 };

                fill_top_rounded_rect(
                    buf,
                    bar_x as f32,
                    bar_y as f32,
                    bar_w as f32,
                    bar_h as f32,
                    8.0,
                    bar_gray,
                );

                let min_label = format_bar_minutes(day.minutes);
                draw_ui_text_centered(
                    buf,
                    font,
                    &min_label,
                    col_cx,
                    (bar_y - value_label_h + 2).max(l.chart_top),
                    val_size,
                    if is_today { 18 } else { 88 },
                    Some(col_w - 4),
                );
            } else {
                // Subtle zero-activity tick resting on baseline
                let tick_w = (bar_w * 2 / 3).max(16);
                let tick_x = col_cx - tick_w / 2;
                fill_rounded_rect(
                    buf,
                    tick_x as f32,
                    (baseline_y - 3) as f32,
                    tick_w as f32,
                    3.0,
                    1.5,
                    212,
                );
            }

            let label_y = baseline_y + if l.landscape { 8 } else { 10 };
            if is_today {
                draw_ui_text_centered_bold(
                    buf,
                    font,
                    &day.label,
                    col_cx,
                    label_y,
                    day_size,
                    18,
                    Some(col_w - 4),
                );
            } else {
                draw_ui_text_centered(
                    buf,
                    font,
                    &day.label,
                    col_cx,
                    label_y,
                    day_size,
                    96,
                    Some(col_w - 4),
                );
            }
        }
    }

    // Recent Reading Ledger
    draw_ui_text_bold(
        buf,
        font,
        "RECENT BOOKS",
        l.margin_x,
        l.recent_header_y,
        section_size,
        96,
        Some(content_w),
    );
    draw_hline(buf, l.margin_x, l.list_top - 4, content_w, 1, 228);

    if view.recent_books.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            "Start reading to track your progress",
            w / 2,
            l.list_top + if l.landscape { 56 } else { 84 },
            22.0,
            110,
            Some(content_w),
        );
    } else {
        let visible_rows = view.recent_books.len().min(l.max_recent_rows);
        let pill_w = 94;
        let pill_h = if l.landscape { 38 } else { 42 };
        let title_size = if l.landscape { 22.0 } else { 24.0 };
        let meta_size = if l.landscape { 18.0 } else { 19.0 };
        let pill_text_size = if l.landscape { 18.0 } else { 19.0 };
        let left_max_w = (content_w - pill_w - 24).max(60);

        for (slot, row) in view.recent_books[..visible_rows].iter().enumerate() {
            let ry = l.list_top + (slot as i32) * l.row_h;
            if ry >= h {
                break;
            }

            let title_y = ry + (l.row_h / 2) - if l.landscape { 24 } else { 27 };
            let meta_y = ry + (l.row_h / 2) + if l.landscape { 4 } else { 6 };

            draw_ui_text_bold(
                buf,
                font,
                &row.title,
                l.margin_x,
                title_y,
                title_size,
                16,
                Some(left_max_w),
            );

            let time_str = format_duration_seconds(row.total_seconds_read);
            let meta_text = match (row.author.trim().is_empty(), time_str.is_empty()) {
                (false, false) => format!("{} · {}", row.author.trim(), time_str),
                (false, true) => row.author.trim().to_string(),
                (true, false) => time_str,
                (true, true) => "Just started".to_string(),
            };
            draw_ui_text(
                buf,
                font,
                &meta_text,
                l.margin_x,
                meta_y,
                meta_size,
                102,
                Some(left_max_w),
            );

            // Right-aligned architectural status badge
            let px = w - l.margin_x - pill_w;
            let py = ry + (l.row_h - pill_h) / 2;
            let pr = 8.0;
            if row.finished {
                fill_rounded_rect(buf, px as f32, py as f32, pill_w as f32, pill_h as f32, pr, 18);
                draw_ui_text_centered_bold(
                    buf,
                    font,
                    "Done",
                    px + pill_w / 2,
                    py + (pill_h - pill_text_size as i32) / 2,
                    pill_text_size,
                    255,
                    Some(pill_w - 12),
                );
            } else {
                let pct_label = format!("{}%", row.progress_percent.min(100));
                fill_rounded_rect(buf, px as f32, py as f32, pill_w as f32, pill_h as f32, pr, 246);
                stroke_rounded_rect(
                    buf,
                    px as f32,
                    py as f32,
                    pill_w as f32,
                    pill_h as f32,
                    pr,
                    1.2,
                    204,
                );
                draw_ui_text_centered(
                    buf,
                    font,
                    &pct_label,
                    px + pill_w / 2,
                    py + (pill_h - pill_text_size as i32) / 2,
                    pill_text_size,
                    28,
                    Some(pill_w - 12),
                );
            }

            if slot + 1 < visible_rows {
                draw_hline(buf, l.margin_x, ry + l.row_h - 1, content_w, 1, 232);
            }
        }
    }
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    x: u32,
    y: u32,
) -> Option<(StatsAction, Option<Rect>)> {
    let l = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.sheet_top {
        return Some((StatsAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((StatsAction::Close, clamp_rect(l.close_btn, width, height)));
    }
    None
}

/// Hit-test a tap `(x, y)` on the Reading Journal / Stats modal sheet.
pub fn stats_hit_test(width: u32, height: u32, x: u32, y: u32) -> Option<StatsAction> {
    hit_test_with_rect(width, height, x, y).map(|(action, _)| action)
}

/// Return the exact pixel `Rect` of the tapped Stats sheet widget at `(x, y)`.
pub fn stats_hit_rect(width: u32, height: u32, x: u32, y: u32) -> Option<Rect> {
    hit_test_with_rect(width, height, x, y).and_then(|(_, rect)| rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_view() -> ReadingStatsView {
        ReadingStatsView {
            today_minutes: 42,
            today_pages: 28,
            streak_days: 5,
            books_finished: 3,
            total_minutes_all_time: 852,
            pages_per_hour: 38,
            last_7_days: vec![
                DayBar { label: "Mon".into(), minutes: 25, pages: 16 },
                DayBar { label: "Tue".into(), minutes: 0, pages: 0 },
                DayBar { label: "Wed".into(), minutes: 50, pages: 32 },
                DayBar { label: "Thu".into(), minutes: 15, pages: 9 },
                DayBar { label: "Fri".into(), minutes: 65, pages: 41 },
                DayBar { label: "Sat".into(), minutes: 30, pages: 19 },
                DayBar { label: "Today".into(), minutes: 42, pages: 28 },
            ],
            recent_books: vec![
                StatsBookRow {
                    title: "A Wizard of Earthsea".into(),
                    author: "Ursula K. Le Guin".into(),
                    progress_percent: 100,
                    total_seconds_read: 8040,
                    finished: true,
                },
                StatsBookRow {
                    title: "Piranesi".into(),
                    author: "Susanna Clarke".into(),
                    progress_percent: 64,
                    total_seconds_read: 3720,
                    finished: false,
                },
                StatsBookRow {
                    title: "The Left Hand of Darkness".into(),
                    author: "Ursula K. Le Guin".into(),
                    progress_percent: 22,
                    total_seconds_read: 1080,
                    finished: false,
                },
                StatsBookRow {
                    title: "Dune".into(),
                    author: "Frank Herbert".into(),
                    progress_percent: 12,
                    total_seconds_read: 540,
                    finished: false,
                },
                StatsBookRow {
                    title: "The Dispossessed".into(),
                    author: "Ursula K. Le Guin".into(),
                    progress_percent: 5,
                    total_seconds_read: 300,
                    finished: false,
                },
            ],
        }
    }

    #[test]
    fn renders_portrait_and_landscape_without_panicking() {
        let view = sample_view();

        let mut portrait = GrayBuffer::new(1072, 1448, 220);
        render_stats_sheet(&mut portrait, &view, None);
        assert!(portrait.pixels.iter().any(|&p| p < 40));
        assert!(portrait.pixels.iter().any(|&p| p == 255));

        let mut landscape = GrayBuffer::new(1448, 1072, 220);
        render_stats_sheet(&mut landscape, &view, None);
        assert!(landscape.pixels.iter().any(|&p| p < 40));
        assert!(landscape.pixels.iter().any(|&p| p == 255));
    }

    #[test]
    fn renders_empty_view_cleanly() {
        let empty = ReadingStatsView::default();
        let mut buf = GrayBuffer::new(1072, 1448, 220);
        render_stats_sheet(&mut buf, &empty, None);
        assert!(buf.pixels.iter().any(|&p| p < 120));
    }

    #[test]
    fn hit_test_handles_backdrop_and_close_button_both_orientations() {
        for &(w, h) in &[(1072u32, 1448u32), (1448u32, 1072u32)] {
            let l = compute_layout(w, h);
            // Backdrop above sheet_top closes without a highlight rect
            assert_eq!(stats_hit_test(w, h, w / 2, 10), Some(StatsAction::Close));
            assert_eq!(stats_hit_rect(w, h, w / 2, 10), None);

            // Close button closes and returns its clamped rect
            let cx = (l.close_btn.0 + l.close_btn.2 / 2) as u32;
            let cy = (l.close_btn.1 + l.close_btn.3 / 2) as u32;
            assert_eq!(stats_hit_test(w, h, cx, cy), Some(StatsAction::Close));
            assert!(stats_hit_rect(w, h, cx, cy).is_some());

            // Body tap returns None
            assert_eq!(stats_hit_test(w, h, w / 2, h / 2), None);
            assert_eq!(stats_hit_rect(w, h, w / 2, h / 2), None);
        }
    }

    #[test]
    fn formatting_helpers_match_expected_ledger_style() {
        assert_eq!(format_minutes_metric(0), "0m");
        assert_eq!(format_minutes_metric(42), "42m");
        assert_eq!(format_minutes_metric(120), "2h");
        assert_eq!(format_minutes_metric(134), "2h 14m");
        assert_eq!(format_total_all_time(45), "45m total");
        assert_eq!(format_total_all_time(852), "14.2h total");
        assert_eq!(format_duration_seconds(0), "");
        assert_eq!(format_duration_seconds(35), "<1m");
        assert_eq!(format_duration_seconds(1080), "18m");
        assert_eq!(format_duration_seconds(8040), "2h 14m");
    }
}
