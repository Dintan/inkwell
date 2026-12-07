//! Modern Paper E-Ink Library Shelf (Kobo × reMarkable × Apple Books aesthetic)
//! with airy whitespace, tonal pill controls, elevated 0.74 cover cards,
//! and centered Kindle-style Last-Read quick-resume cover.

use crate::draw::{
    clamp_rect, draw_battery_icon, draw_chevron_icon, draw_cover_image,
    draw_hardcover_spine_crease, draw_hline, draw_refresh_icon, draw_search_icon, draw_star_icon,
    draw_stats_icon, draw_ui_text, draw_ui_text_bold, draw_ui_text_centered,
    draw_ui_text_centered_bold, draw_ui_text_right, fill_rect, fill_rounded_rect, measure_ui_text,
    measure_ui_text_bold, stroke_rect, stroke_rounded_rect, wrap_ui_text, UiFont,
};
use inkwell_core::{BookEntry, GrayBuffer, Rect};

const HEADER_H: i32 = 104;
const FILTER_BAR_H: i32 = 76;
const TOP_CHROME_H: i32 = HEADER_H + FILTER_BAR_H;
const FOOTER_H: i32 = 108;
const MARGIN_X: i32 = 40;
pub const BOOKS_PER_PAGE: usize = 6;
pub const LIST_BOOKS_PER_PAGE: usize = 8;
const COVER_ASPECT: f32 = 0.74;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShelfViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShelfGrid {
    G2x2,
    #[default]
    G3x2,
    G4x3,
}

impl ShelfGrid {
    pub fn from_count(n: u8) -> Self {
        match n {
            4 => Self::G2x2,
            9 | 12 => Self::G4x3,
            _ => Self::G3x2,
        }
    }

    pub fn dims(self) -> (usize, usize) {
        match self {
            Self::G2x2 => (2, 2),
            Self::G3x2 => (3, 2),
            Self::G4x3 => (4, 3),
        }
    }

    pub fn dims_for(self, width: u32, height: u32) -> (usize, usize) {
        if width > height {
            match self {
                Self::G2x2 => (4, 1),
                Self::G3x2 => (4, 2),
                Self::G4x3 => (6, 2),
            }
        } else {
            self.dims()
        }
    }

    pub fn count(self) -> usize {
        let (c, r) = self.dims();
        c * r
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShelfSort {
    #[default]
    Series,
    Title,
    Author,
    Reading,
}

impl ShelfSort {
    pub fn next(self) -> Self {
        match self {
            Self::Series => Self::Title,
            Self::Title => Self::Author,
            Self::Author => Self::Reading,
            Self::Reading => Self::Series,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Series => "Series",
            Self::Title => "Title",
            Self::Author => "Author",
            Self::Reading => "Reading",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ShelfFilter {
    #[default]
    All,
    Reading,
    Author(String),
    Series(String),
}

#[derive(Debug, Clone)]
pub struct ShelfState {
    pub page: usize,
    pub search_query: String,
    pub sort: ShelfSort,
    pub filter: ShelfFilter,
    pub view_mode: ShelfViewMode,
    pub grid: ShelfGrid,
    pub list_rows: usize,
    pub battery_percent: u8,
    pub is_charging: bool,
    pub clock_text: String,
}

impl Default for ShelfState {
    fn default() -> Self {
        Self {
            page: 0,
            search_query: String::new(),
            sort: ShelfSort::default(),
            filter: ShelfFilter::default(),
            view_mode: ShelfViewMode::default(),
            grid: ShelfGrid::default(),
            list_rows: LIST_BOOKS_PER_PAGE,
            battery_percent: 100,
            is_charging: false,
            clock_text: String::new(),
        }
    }
}

impl ShelfState {
    pub fn items_per_page(&self) -> usize {
        match self.view_mode {
            ShelfViewMode::List => self.list_rows.clamp(4, 12),
            ShelfViewMode::Grid => self.grid.count(),
        }
    }

    pub fn items_per_page_for(&self, width: u32, height: u32) -> usize {
        match self.view_mode {
            ShelfViewMode::List => self.list_rows.clamp(4, 12),
            ShelfViewMode::Grid => {
                let (c, r) = self.grid.dims_for(width, height);
                c * r
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfAction {
    OpenBook(usize),
    ResumeLastBook,
    OpenSearch,
    ClearSearch,
    ClearFilter,
    OpenStats,
    ToggleReadingFilter,
    OpenAuthorFilter,
    OpenSeriesFilter,
    CycleSort,
    JumpToLetter(char),
    RefreshLibrary,
    ToggleDarkMode,
    OpenSettings,
    PrevPage,
    NextPage,
}

#[derive(Debug, Clone, Copy)]
struct ShelfLayout {
    cols: usize,
    rows: usize,
    slot_w: i32,
    cover_w: i32,
    cover_h: i32,
    cell_h: i32,
    col_gap: i32,
    row_gap: i32,
    grid_top: i32,
    list_top: i32,
    list_row_h: i32,
    back_btn: (i32, i32, i32, i32),
    stats_btn: (i32, i32, i32, i32),
    refresh_btn: (i32, i32, i32, i32),
    settings_btn: (i32, i32, i32, i32),
    search_btn: (i32, i32, i32, i32),
    search_clear_btn: (i32, i32, i32, i32),
    reading_btn: (i32, i32, i32, i32),
    author_btn: (i32, i32, i32, i32),
    series_btn: (i32, i32, i32, i32),
    sort_btn: (i32, i32, i32, i32),
    az_rail: (i32, i32, i32, i32),
    prev_btn: (i32, i32, i32, i32),
    next_btn: (i32, i32, i32, i32),
    last_read_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32, grid: ShelfGrid, list_rows: usize) -> ShelfLayout {
    let w = width as i32;
    let h = height as i32;
    let (cols, rows) = grid.dims_for(width, height);

    // Unified Swiss-grid outer margins: every grid size aligns flush to MARGIN_X on left & right.
    let col_gap = if cols >= 4 { 24 } else { 28 };
    let usable_w = w - 2 * MARGIN_X;
    let slot_w = ((usable_w - (cols as i32 - 1) * col_gap) / cols as i32).max(110);

    let content_h = (h - TOP_CHROME_H - FOOTER_H - 20).max(480);
    let min_gap = if rows >= 3 { 14 } else { 20 };
    let meta_h = if rows >= 3 {
        72
    } else if cols == 2 {
        92
    } else {
        100
    };

    let max_cover_h = ((content_h - (rows as i32 + 1) * min_gap) / rows as i32 - meta_h).max(120);
    let (cover_w, cover_h) = if cols == 2 {
        // Portrait 2x2: keep true book aspect ratio centered inside a full-width framed card slot
        let pad_cover_h = (max_cover_h - 18).max(120);
        let cw = (slot_w - 28).min(((pad_cover_h as f32) * COVER_ASPECT).floor() as i32);
        let ch = ((cw as f32) / COVER_ASPECT).round() as i32;
        (cw, ch)
    } else {
        // Lock natural 0.74 portrait cover aspect ratio in every grid mode (portrait & landscape)
        let cw = slot_w.min(((max_cover_h as f32) * COVER_ASPECT).floor() as i32);
        let ch = ((cw as f32) / COVER_ASPECT).round() as i32;
        (cw, ch)
    };
    let cell_h = if cols == 2 {
        cover_h + meta_h + 20
    } else {
        cover_h + meta_h
    };

    let slack_y = (content_h - cell_h * rows as i32).max(0);
    let row_gap = (slack_y / (rows as i32 + 1)).max(min_gap);
    let grid_top = TOP_CHROME_H + 10 + (slack_y - row_gap * (rows as i32 - 1)) / 2;

    // List view geometry (configurable 6 / 8 / 10 rows per page)
    let list_top = TOP_CHROME_H + 8;
    let list_avail_h = (h - FOOTER_H - 24 - list_top).max(400);
    let list_rows_clamped = list_rows.clamp(4, 12) as i32;
    let list_row_h = (list_avail_h / list_rows_clamped).max(68);

    // Airy header: back pill on left + circular icon pills on right (64x64)
    let icon_sz = 64;
    let icon_y = (HEADER_H - icon_sz) / 2 + 4;
    let back_btn = (MARGIN_X, icon_y, 148, 56);
    let settings_btn = (w - MARGIN_X - icon_sz, icon_y, icon_sz, icon_sz);
    let refresh_btn = (settings_btn.0 - 16 - icon_sz, icon_y, icon_sz, icon_sz);
    let stats_btn = (refresh_btn.0 - 16 - icon_sz, icon_y, icon_sz, icon_sz);

    // Floating Search & Filter Pill Row (Search + Reading + Authors + Series + Sort)
    let pill_h = 56;
    let pill_y = HEADER_H + (FILTER_BAR_H - pill_h) / 2 - 4;
    let gap = 10;
    let sort_w = 184;
    let series_w = 140;
    let author_w = 144;
    let reading_w = 132;
    let sort_btn = (w - MARGIN_X - sort_w, pill_y, sort_w, pill_h);
    let series_btn = (sort_btn.0 - gap - series_w, pill_y, series_w, pill_h);
    let author_btn = (series_btn.0 - gap - author_w, pill_y, author_w, pill_h);
    let reading_btn = (author_btn.0 - gap - reading_w, pill_y, reading_w, pill_h);
    let search_w = (reading_btn.0 - gap - MARGIN_X).max(160);
    let search_btn = (MARGIN_X, pill_y, search_w, pill_h);
    let clear_w = 52;
    let search_clear_btn = (search_btn.0 + search_w - clear_w, pill_y, clear_w, pill_h);

    // List-view A–Z vertical quick-jump rail along right margin
    let az_rail = (w - 34, list_top, 34, list_avail_h);

    // Floating bottom dock with pill navigation + centered Last-Read cover
    let nav_w = 160;
    let nav_h = 64;
    let nav_y = h - FOOTER_H + (FOOTER_H - nav_h) / 2;
    let prev_btn = (MARGIN_X, nav_y, nav_w, nav_h);
    let next_btn = (w - MARGIN_X - nav_w, nav_y, nav_w, nav_h);

    let lr_w = 88;
    let lr_h = 118;
    let lr_x = (w - lr_w) / 2;
    let lr_y = h - lr_h - 10;
    let last_read_btn = (lr_x, lr_y, lr_w, lr_h);

    ShelfLayout {
        cols,
        rows,
        slot_w,
        cover_w,
        cover_h,
        cell_h,
        col_gap,
        row_gap,
        grid_top,
        list_top,
        list_row_h,
        back_btn,
        stats_btn,
        refresh_btn,
        settings_btn,
        search_btn,
        search_clear_btn,
        reading_btn,
        author_btn,
        series_btn,
        sort_btn,
        az_rail,
        prev_btn,
        next_btn,
        last_read_btn,
    }
}

fn card_rect(layout: &ShelfLayout, _total_w: i32, slot: usize) -> (i32, i32, i32, i32) {
    let col = (slot % layout.cols) as i32;
    let row = (slot / layout.cols) as i32;
    let x = MARGIN_X + col * (layout.slot_w + layout.col_gap);
    let y = layout.grid_top + row * (layout.cell_h + layout.row_gap);
    (x, y, layout.slot_w, layout.cell_h)
}

fn list_row_rect(layout: &ShelfLayout, total_w: i32, slot: usize) -> (i32, i32, i32, i32) {
    let y = layout.list_top + (slot as i32) * layout.list_row_h;
    (MARGIN_X, y, total_w - 2 * MARGIN_X, layout.list_row_h)
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Normalize author names from `"Last, First"` to `"First Last"`.
pub fn normalize_author(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((last, first)) = trimmed.split_once(',') {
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

/// Strip leading `[Series Name 01] ` bracket prefix for cleaner shelf card titles.
pub fn clean_display_title(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let after = rest[end + 1..].trim();
            if !after.is_empty() {
                return after;
            }
        }
    }
    trimmed
}

/// Format compact shelf rating label alongside `(star_filled, ink_gray)`.
fn format_book_rating(book: &BookEntry) -> Option<(String, bool, u8)> {
    let comm = book.community_rating.filter(|&c| c.is_finite() && c > 0.0);
    match (book.my_rating, comm) {
        (r, Some(c)) if r > 0 => Some((format!("{r} ({c:.1})"), true, 18)),
        (r, None) if r > 0 => Some((format!("{r}"), true, 18)),
        (0, Some(c)) => Some((format!("{c:.1}"), false, 96)),
        _ => None,
    }
}

/// Render the modern paper Library Shelf view into `buf`.
pub fn render_shelf(
    buf: &mut GrayBuffer,
    books: &[BookEntry],
    state: &ShelfState,
    last_read: Option<&BookEntry>,
    _dark_mode: bool,
    font: Option<&UiFont>,
) {
    buf.fill(255);
    let w = buf.width as i32;
    let h = buf.height as i32;
    let layout = compute_layout(buf.width, buf.height, state.grid, state.list_rows);

    // --- Airy Header (no grid walls!) ---
    // Live clock + battery indicator tucked cleanly to the left of Stats pill
    let (stx, sty, stw, sth) = layout.stats_btn;
    let bat_pct = state.battery_percent.min(100);
    let bat_label = if state.clock_text.is_empty() {
        format!("{}%", bat_pct)
    } else {
        format!("{} · {}%", state.clock_text, bat_pct)
    };
    let bat_icon_w = 34;
    let bat_icon_h = 17;
    let bat_icon_x = stx - 22 - bat_icon_w;
    let bat_icon_y = sty + (sth - bat_icon_h) / 2;
    let bat_label_w = measure_ui_text(font, &bat_label, 19.0);
    let status_left = bat_icon_x - 8 - bat_label_w;

    let count_str = format!("{} books", books.len());
    if !matches!(state.filter, ShelfFilter::All) {
        let (bx, by, bw, bh) = layout.back_btn;
        let br = (bh as f32) * 0.5;
        fill_rounded_rect(buf, bx as f32, by as f32, bw as f32, bh as f32, br, 238);
        stroke_rounded_rect(buf, bx as f32, by as f32, bw as f32, bh as f32, br, 1.5, 192);
        draw_chevron_icon(buf, (bx + 26) as f32, (by + bh / 2) as f32, 8.5, false, 22);
        draw_ui_text_centered(
            buf,
            font,
            "Library",
            bx + bw / 2 + 10,
            by + (bh - 22) / 2,
            22.0,
            20,
            Some(bw - 38),
        );

        let group_title = match &state.filter {
            ShelfFilter::Series(s) => s.as_str(),
            ShelfFilter::Author(a) => a.as_str(),
            ShelfFilter::Reading => "Reading",
            ShelfFilter::All => "Library",
        };
        let group_x = bx + bw + 18;
        let avail_w = (status_left - 20 - group_x).max(0);
        let count_w = measure_ui_text(font, &count_str, 20.0);
        if avail_w >= count_w + 80 {
            let max_title_w = avail_w - count_w - 14;
            draw_ui_text_bold(
                buf,
                font,
                group_title,
                group_x,
                by + (bh - 32) / 2,
                32.0,
                12,
                Some(max_title_w),
            );
            let actual_title_w = measure_ui_text_bold(font, group_title, 32.0).min(max_title_w);
            draw_ui_text(
                buf,
                font,
                &count_str,
                group_x + actual_title_w + 14,
                by + (bh - 20) / 2 + 3,
                20.0,
                118,
                None,
            );
        } else if avail_w > 40 {
            draw_ui_text_bold(
                buf,
                font,
                group_title,
                group_x,
                by + (bh - 32) / 2,
                32.0,
                12,
                Some(avail_w),
            );
        }
    } else {
        let title_y = 28;
        draw_ui_text_bold(buf, font, "Library", MARGIN_X, title_y, 38.0, 12, None);
        let title_w = measure_ui_text_bold(font, "Library", 38.0);
        let count_x = MARGIN_X + title_w + 18;
        let count_max_w = (status_left - 20 - count_x).max(0);
        if count_max_w > 24 {
            draw_ui_text(
                buf,
                font,
                &count_str,
                count_x,
                title_y + 13,
                22.0,
                118,
                Some(count_max_w),
            );
        }
    }

    draw_battery_icon(
        buf,
        bat_icon_x,
        bat_icon_y,
        bat_icon_w,
        bat_icon_h,
        bat_pct,
        state.is_charging,
        64,
    );
    draw_ui_text_right(
        buf,
        font,
        &bat_label,
        bat_icon_x - 8,
        sty + (sth - 19) / 2,
        19.0,
        88,
        None,
    );

    // Reading Stats circular pill button
    fill_rounded_rect(buf, stx as f32, sty as f32, stw as f32, sth as f32, (sth as f32) * 0.5, 236);
    stroke_rounded_rect(buf, stx as f32, sty as f32, stw as f32, sth as f32, (sth as f32) * 0.5, 1.5, 192);
    draw_stats_icon(buf, (stx + stw / 2) as f32, (sty + sth / 2) as f32, 13.0, 24);

    // Refresh circular pill button
    let (rx, ry, rw, rh) = layout.refresh_btn;
    fill_rounded_rect(buf, rx as f32, ry as f32, rw as f32, rh as f32, (rh as f32) * 0.5, 236);
    stroke_rounded_rect(buf, rx as f32, ry as f32, rw as f32, rh as f32, (rh as f32) * 0.5, 1.5, 192);
    draw_refresh_icon(buf, (rx + rw / 2) as f32, (ry + rh / 2) as f32, 13.0, 24);

    // Settings (Aa) circular pill button
    let (sx, sy, sw, sh) = layout.settings_btn;
    fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, (sh as f32) * 0.5, 236);
    stroke_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, (sh as f32) * 0.5, 1.5, 192);
    draw_ui_text_centered(buf, font, "Aa", sx + sw / 2, sy + (sh - 26) / 2, 26.0, 18, None);

    // --- Floating Search & Filter Pill Row ---
    let (qbx, qby, qbw, qbh) = layout.search_btn;
    let pill_r = (qbh as f32) * 0.5;
    if state.search_query.is_empty() {
        fill_rounded_rect(buf, qbx as f32, qby as f32, qbw as f32, qbh as f32, pill_r, 238);
        stroke_rounded_rect(buf, qbx as f32, qby as f32, qbw as f32, qbh as f32, pill_r, 1.5, 192);
        draw_search_icon(buf, (qbx + 28) as f32, (qby + qbh / 2) as f32, 9.5, 95);
        draw_ui_text(
            buf,
            font,
            "Search library...",
            qbx + 50,
            qby + (qbh - 22) / 2,
            22.0,
            110,
            Some(qbw - 64),
        );
    } else {
        fill_rounded_rect(buf, qbx as f32, qby as f32, qbw as f32, qbh as f32, pill_r, 18);
        draw_search_icon(buf, (qbx + 28) as f32, (qby + qbh / 2) as f32, 9.5, 255);
        let max_q_w = (layout.search_clear_btn.0 - qbx - 56).max(60);
        draw_ui_text(
            buf,
            font,
            &state.search_query,
            qbx + 50,
            qby + (qbh - 22) / 2,
            22.0,
            255,
            Some(max_q_w),
        );
        let (cx, cy, cw, ch) = layout.search_clear_btn;
        draw_ui_text_centered(buf, font, "×", cx + cw / 2, cy + (ch - 26) / 2, 26.0, 230, None);
    }

    // Currently Reading filter pill
    let reading_active = matches!(state.filter, ShelfFilter::Reading);
    draw_filter_pill(buf, layout.reading_btn, "Reading", reading_active, font);

    // Authors filter pill
    let (ax, ay, aw, ah) = layout.author_btn;
    let author_active = matches!(state.filter, ShelfFilter::Author(_));
    let author_label = match &state.filter {
        ShelfFilter::Author(name) => name.as_str(),
        _ => "Authors",
    };
    draw_filter_pill(buf, (ax, ay, aw, ah), author_label, author_active, font);

    // Series filter pill
    let (srx, sry, srw, srh) = layout.series_btn;
    let series_active = matches!(state.filter, ShelfFilter::Series(_));
    let series_label = match &state.filter {
        ShelfFilter::Series(name) => name.as_str(),
        _ => "Series",
    };
    draw_filter_pill(buf, (srx, sry, srw, srh), series_label, series_active, font);

    // Sort pill
    let (sox, soy, sow, soh) = layout.sort_btn;
    let sort_label = format!("Sort: {}", state.sort.label());
    draw_filter_pill(buf, (sox, soy, sow, soh), &sort_label, false, font);

    // Subtle whisper divider below top chrome
    draw_hline(buf, MARGIN_X, TOP_CHROME_H - 2, w - 2 * MARGIN_X, 1, 226);

    // --- Empty state ---
    if books.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            "No matching books",
            w / 2,
            h / 2 - 20,
            28.0,
            90,
            None,
        );
        render_footer(buf, &layout, 0, 1, last_read, font);
        return;
    }

    // --- Grid or List view ---
    let per_page = state.items_per_page_for(buf.width, buf.height).max(1);
    let total_pages = books.len().div_ceil(per_page).max(1);
    let page = state.page.min(total_pages - 1);
    let start = page * per_page;
    let end = (start + per_page).min(books.len());

    match state.view_mode {
        ShelfViewMode::List => {
            for (slot, book) in books[start..end].iter().enumerate() {
                let (rx, ry, rw, rh) = list_row_rect(&layout, w, slot);
                let author = normalize_author(&book.author);
                let display_title = clean_display_title(&book.title);
                let is_stack = book.stack_count >= 2;
                let row_title = if is_stack {
                    book.series
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(display_title)
                } else {
                    display_title
                };

                // Miniature cover thumbnail on the left (with subtle double-edge offset for Series Stacks)
                let thumb_h = (rh - 22).clamp(64, 92);
                let thumb_w = ((thumb_h as f32) * COVER_ASPECT).round() as i32;
                let tx = rx;
                let ty = ry + (rh - thumb_h) / 2;
                if is_stack {
                    fill_rect(buf, tx + 6, ty - 5, thumb_w, thumb_h, 238);
                    stroke_rect(buf, tx + 6, ty - 5, thumb_w, thumb_h, 1, 165);
                    fill_rect(buf, tx + 3, ty - 2, thumb_w, thumb_h, 246);
                    stroke_rect(buf, tx + 3, ty - 2, thumb_w, thumb_h, 1, 150);
                }
                let drew_cover = book
                    .cover_bytes
                    .as_deref()
                    .map(|b| draw_cover_image(buf, b, tx, ty, thumb_w, thumb_h))
                    .unwrap_or(false);
                if !drew_cover {
                    fill_rounded_rect(buf, tx as f32, ty as f32, thumb_w as f32, thumb_h as f32, 3.0, 240);
                }
                draw_hardcover_spine_crease(buf, tx, ty, thumb_w, thumb_h);
                stroke_rect(buf, tx, ty, thumb_w, thumb_h, 1, 175);

                // Right-aligned Series Stack pill or progress badge + rating
                let stack_pill = if is_stack {
                    let label = format!("{} books >", book.stack_count);
                    let pw = (measure_ui_text(font, &label, 18.0) + 28).max(118);
                    Some((label, pw))
                } else {
                    None
                };
                let list_badge = if !is_stack {
                    if book.finished {
                        Some("Done".to_string())
                    } else if book.progress_percent > 0 {
                        Some(format!("{}%", book.progress_percent.min(100)))
                    } else if book.last_chapter > 0 || book.last_page > 0 {
                        Some(format!("Ch {}", book.last_chapter + 1))
                    } else {
                        None
                    }
                } else {
                    None
                };
                let list_rating = if !is_stack {
                    format_book_rating(book)
                } else {
                    None
                };
                let badge_w = list_badge
                    .as_deref()
                    .map(|b| measure_ui_text(font, b, 20.0))
                    .unwrap_or(0);
                let list_star_r = 7.5_f32;
                let list_star_d = (list_star_r * 2.0).ceil() as i32;
                let list_star_gap = 5;
                let rating_block_w = list_rating.as_ref().map_or(0, |(label, _, _)| {
                    list_star_d + list_star_gap + measure_ui_text(font, label, 18.0)
                });
                let right_reserve = if let Some((_, pw)) = &stack_pill {
                    pw + 24
                } else {
                    let mut res = if list_badge.is_some() {
                        (badge_w + 24).max(116)
                    } else {
                        16
                    };
                    if rating_block_w > 0 {
                        let needed = if list_badge.is_some() {
                            badge_w + 16 + rating_block_w + 20
                        } else {
                            rating_block_w + 20
                        };
                        res = res.max(needed);
                    }
                    res
                };
                let text_x = tx + thumb_w + 22;
                let text_max_w = (rw - (text_x - rx) - right_reserve).max(140);

                // Title (single clean bold line) + Author / Series subtitle
                draw_ui_text_bold(
                    buf,
                    font,
                    row_title,
                    text_x,
                    ry + rh / 2 - 28,
                    24.0,
                    14,
                    Some(text_max_w),
                );
                let sub = if is_stack {
                    author
                } else {
                    match (&book.series, book.series_index) {
                        (Some(s), Some(idx)) => format!("{}  ·  {} #{}", author, s, idx),
                        (Some(s), None) => format!("{}  ·  {}", author, s),
                        _ => author,
                    }
                };
                draw_ui_text(buf, font, &sub, text_x, ry + rh / 2 + 6, 19.0, 105, Some(text_max_w));

                if let Some((label, pw)) = stack_pill {
                    let ph = 36;
                    let px = rx + rw - pw - 6;
                    let py = ry + (rh - ph) / 2;
                    let pr = (ph as f32) * 0.5;
                    fill_rounded_rect(buf, px as f32, py as f32, pw as f32, ph as f32, pr, 238);
                    stroke_rounded_rect(buf, px as f32, py as f32, pw as f32, ph as f32, pr, 1.5, 184);
                    draw_ui_text_centered(
                        buf,
                        font,
                        &label,
                        px + pw / 2,
                        py + (ph - 18) / 2,
                        18.0,
                        22,
                        Some(pw - 16),
                    );
                } else {
                    if let Some(ref badge) = list_badge {
                        draw_ui_text_right(
                            buf,
                            font,
                            badge,
                            rx + rw,
                            ry + (rh - 20) / 2,
                            20.0,
                            75,
                            None,
                        );
                    }
                    if let Some((rating_label, filled, rating_ink)) = list_rating {
                        let rating_right = if list_badge.is_some() {
                            rx + rw - badge_w - 16
                        } else {
                            rx + rw
                        };
                        let text_w = draw_ui_text_right(
                            buf,
                            font,
                            &rating_label,
                            rating_right,
                            ry + (rh - 18) / 2,
                            18.0,
                            rating_ink,
                            None,
                        );
                        let star_cx = (rating_right - text_w - list_star_gap) as f32 - list_star_r;
                        let star_cy = (ry + rh / 2) as f32;
                        draw_star_icon(buf, star_cx, star_cy, list_star_r, filled, rating_ink);
                    }
                }

                // Subtle hairline between rows
                draw_hline(buf, rx, ry + rh - 1, rw, 1, 232);
            }

            // Minimalist A–Z vertical quick-jump rail along right margin
            let (az_x, az_y, az_w, az_h) = layout.az_rail;
            if az_h >= 260 {
                let mut letter_buf = [0u8; 1];
                for i in 0..26i32 {
                    let ly0 = az_y + (i * az_h) / 26;
                    let ly1 = az_y + ((i + 1) * az_h) / 26;
                    letter_buf[0] = b'A' + (i as u8);
                    let label = std::str::from_utf8(&letter_buf).unwrap_or("A");
                    draw_ui_text_centered(
                        buf,
                        font,
                        label,
                        az_x + az_w / 2,
                        ly0 + ((ly1 - ly0) - 13) / 2,
                        13.0,
                        130,
                        None,
                    );
                }
            }
        }
        ShelfViewMode::Grid => {
            let dense = layout.rows >= 3;
            let title_sz = if dense { 18.0 } else { 20.0 };
            let title_lh = if dense { 21 } else { 23 };
            let author_sz = if dense { 15.0 } else { 17.0 };
            let max_title_lines = if dense { 1 } else { 2 };

            for (slot, book) in books[start..end].iter().enumerate() {
                let (slot_x, slot_y, slot_w, slot_h) = card_rect(&layout, w, slot);
                let cw = layout.cover_w;
                let ch = layout.cover_h;
                let author = normalize_author(&book.author);
                let display_title = clean_display_title(&book.title);
                let is_stack = book.stack_count >= 2;
                let card_title = if is_stack {
                    book.series
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or(display_title)
                } else {
                    display_title
                };

                // In 2x2 mode, frame each full-width column slot as a clean paper card so outer
                // margins match 3x2, 4x3, and List view to the pixel without distorting cover art.
                let (cx, cy, meta_x, meta_w) = if layout.cols == 2 {
                    fill_rounded_rect(buf, slot_x as f32, slot_y as f32, slot_w as f32, slot_h as f32, 12.0, 248);
                    stroke_rounded_rect(buf, slot_x as f32, slot_y as f32, slot_w as f32, slot_h as f32, 12.0, 1.5, 212);
                    (slot_x + (slot_w - cw) / 2, slot_y + 14, slot_x + 18, slot_w - 36)
                } else {
                    (slot_x + (slot_w - cw) / 2, slot_y, slot_x, slot_w)
                };

                // Series Stack: 2 layered offset book-edge cards peeking out behind the top-right
                if is_stack {
                    fill_rect(buf, cx + 10, cy - 8, cw, ch, 238);
                    stroke_rect(buf, cx + 10, cy - 8, cw, ch, 1, 165);
                    fill_rect(buf, cx + 5, cy - 4, cw, ch, 246);
                    stroke_rect(buf, cx + 5, cy - 4, cw, ch, 1, 150);
                }

                // Soft paper elevation shadow (bottom-right offset)
                fill_rounded_rect(buf, (cx + 5) as f32, (cy + 6) as f32, cw as f32, ch as f32, 4.0, 224);

                let drew_cover = book
                    .cover_bytes
                    .as_deref()
                    .map(|b| draw_cover_image(buf, b, cx, cy, cw, ch))
                    .unwrap_or(false);

                if !drew_cover {
                    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 4.0, 245);
                    let lines = wrap_ui_text(font, card_title, title_sz, cw - 32, 4);
                    let mut ty = cy + ch / 2 - ((lines.len() as i32) * (title_lh + 2)) / 2 - 8;
                    for line in &lines {
                        draw_ui_text_centered_bold(buf, font, line, cx + cw / 2, ty, title_sz, 20, Some(cw - 28));
                        ty += title_lh + 2;
                    }
                    draw_ui_text_centered(
                        buf,
                        font,
                        &author,
                        cx + cw / 2,
                        ty + 10,
                        author_sz,
                        95,
                        Some(cw - 28),
                    );
                }

                // Physical hardcover spine hinge crease + crisp hairline border
                draw_hardcover_spine_crease(buf, cx, cy, cw, ch);
                stroke_rect(buf, cx, cy, cw, ch, 1, 175);

                // Series Stack top-right dark pill badge ("N books") with 1px white border
                if is_stack {
                    let badge_text = format!("{} books", book.stack_count);
                    let badge_tw = measure_ui_text(font, &badge_text, 14.0);
                    let badge_w = (badge_tw + 18).clamp(58, (cw - 16).max(58));
                    let badge_h = 24;
                    let badge_x = cx + cw - badge_w - 8;
                    let badge_y = cy + 8;
                    let badge_r = (badge_h as f32) * 0.5;
                    fill_rounded_rect(
                        buf,
                        badge_x as f32,
                        badge_y as f32,
                        badge_w as f32,
                        badge_h as f32,
                        badge_r,
                        22,
                    );
                    stroke_rounded_rect(
                        buf,
                        badge_x as f32,
                        badge_y as f32,
                        badge_w as f32,
                        badge_h as f32,
                        badge_r,
                        1.0,
                        255,
                    );
                    draw_ui_text_centered(
                        buf,
                        font,
                        &badge_text,
                        badge_x + badge_w / 2,
                        badge_y + (badge_h - 14) / 2,
                        14.0,
                        255,
                        Some(badge_w - 8),
                    );
                }

                // Metadata below cover: clean bold title (or series name) + muted author + sleek rounded progress track
                let title_y = cy + ch + (if dense { 6 } else { 8 });
                let title_lines = wrap_ui_text(font, card_title, title_sz, meta_w, max_title_lines);
                let mut ty = title_y;
                for line in &title_lines {
                    draw_ui_text_bold(buf, font, line, meta_x, ty, title_sz, 14, Some(meta_w));
                    ty += title_lh;
                }

                let author_y = if dense {
                    title_y + 23
                } else {
                    title_y + 48
                };
                let grid_rating = if !is_stack {
                    format_book_rating(book)
                } else {
                    None
                };
                if let Some((rating_label, filled, rating_ink)) = grid_rating {
                    let star_r: f32 = if dense { 6.5 } else { 7.0 };
                    let star_d = (star_r * 2.0).ceil() as i32;
                    let star_gap = 4;
                    let rating_sz = if dense { 14.0 } else { 15.0 };
                    let rating_y = author_y + ((author_sz - rating_sz) * 0.5).round() as i32;
                    let rating_text_w = draw_ui_text_right(
                        buf,
                        font,
                        &rating_label,
                        meta_x + meta_w,
                        rating_y,
                        rating_sz,
                        rating_ink,
                        None,
                    );
                    let star_cx = (meta_x + meta_w - rating_text_w - star_gap) as f32 - star_r;
                    let star_cy = (author_y as f32) + author_sz * 0.5;
                    draw_star_icon(buf, star_cx, star_cy, star_r, filled, rating_ink);

                    let rating_total_w = star_d + star_gap + rating_text_w;
                    let author_max_w = meta_w - rating_total_w - 8;
                    let min_author_w = measure_ui_text(font, "...", author_sz) + 6;
                    if author_max_w >= min_author_w {
                        draw_ui_text(
                            buf,
                            font,
                            &author,
                            meta_x,
                            author_y,
                            author_sz,
                            108,
                            Some(author_max_w),
                        );
                    }
                } else {
                    draw_ui_text(buf, font, &author, meta_x, author_y, author_sz, 108, Some(meta_w));
                }

                let min_rule_y = author_y + (author_sz as i32) + 10;
                let rule_y = (slot_y + slot_h - 8).max(min_rule_y);
                fill_rounded_rect(buf, meta_x as f32, rule_y as f32, meta_w as f32, 4.0, 2.0, 228);
                let progress_frac = if book.finished {
                    1.0
                } else if book.progress_percent > 0 {
                    (book.progress_percent.min(100) as f32) / 100.0
                } else if book.last_chapter > 0 || book.last_page > 0 {
                    0.06
                } else {
                    0.0
                };
                if progress_frac > 0.0 {
                    let filled_w = ((meta_w as f32) * progress_frac).max(10.0).min(meta_w as f32);
                    fill_rounded_rect(buf, meta_x as f32, rule_y as f32, filled_w, 4.0, 2.0, 24);
                }
            }
        }
    }

    render_footer(buf, &layout, page, total_pages, last_read, font);
}

fn draw_filter_pill(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let r = (h as f32) * 0.5;
    if active {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 18);
        draw_ui_text_centered(
            buf,
            font,
            label,
            x + w / 2,
            y + (h - 22) / 2,
            22.0,
            255,
            Some(w - 24),
        );
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 238);
        stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 1.5, 192);
        draw_ui_text_centered(
            buf,
            font,
            label,
            x + w / 2,
            y + (h - 22) / 2,
            22.0,
            28,
            Some(w - 24),
        );
    }
}

fn render_footer(
    buf: &mut GrayBuffer,
    layout: &ShelfLayout,
    page: usize,
    total_pages: usize,
    last_read: Option<&BookEntry>,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let footer_top = h - FOOTER_H;

    // Clean white dock + subtle whisper divider
    draw_hline(buf, 0, footer_top, w, 1, 224);

    // Rounded [ < Prev ] pill
    let (px, py, pw, ph) = layout.prev_btn;
    let r = (ph as f32) * 0.5;
    let has_prev = page > 0;
    fill_rounded_rect(buf, px as f32, py as f32, pw as f32, ph as f32, r, if has_prev { 238 } else { 248 });
    stroke_rounded_rect(buf, px as f32, py as f32, pw as f32, ph as f32, r, 1.5, if has_prev { 192 } else { 228 });
    let prev_ink = if has_prev { 22 } else { 180 };
    draw_chevron_icon(buf, (px + 34) as f32, (py + ph / 2) as f32, 9.0, false, prev_ink);
    draw_ui_text_centered(buf, font, "Prev", px + pw / 2 + 10, py + (ph - 23) / 2, 23.0, prev_ink, None);

    // Page indicator between Prev pill and Last-Read cover
    let page_str = format!("{} / {}", page + 1, total_pages);
    let page_cx = (px + pw + layout.last_read_btn.0) / 2;
    draw_ui_text_centered(buf, font, &page_str, page_cx, py + (ph - 22) / 2, 22.0, 96, None);

    // Rounded [ Next > ] pill
    let (nx, ny, nw, nh) = layout.next_btn;
    let has_next = page + 1 < total_pages;
    fill_rounded_rect(buf, nx as f32, ny as f32, nw as f32, nh as f32, r, if has_next { 238 } else { 248 });
    stroke_rounded_rect(buf, nx as f32, ny as f32, nw as f32, nh as f32, r, 1.5, if has_next { 192 } else { 228 });
    let next_ink = if has_next { 22 } else { 180 };
    draw_ui_text_centered(buf, font, "Next", nx + nw / 2 - 10, ny + (nh - 23) / 2, 23.0, next_ink, None);
    draw_chevron_icon(buf, (nx + nw - 34) as f32, (ny + nh / 2) as f32, 9.0, true, next_ink);

    // Elevated Last-Read Book Cover centered on the bottom dock (Kindle quick-resume)
    if let Some(book) = last_read {
        let (lx, ly, lw, lh) = layout.last_read_btn;
        // White rounded halo + soft elevation shadow
        fill_rounded_rect(
            buf,
            (lx - 8) as f32,
            (ly - 8) as f32,
            (lw + 16) as f32,
            (lh + 16) as f32,
            10.0,
            255,
        );
        fill_rounded_rect(
            buf,
            (lx + 4) as f32,
            (ly + 5) as f32,
            lw as f32,
            lh as f32,
            4.0,
            215,
        );
        let drew = book
            .cover_bytes
            .as_deref()
            .map(|b| draw_cover_image(buf, b, lx, ly, lw, lh))
            .unwrap_or(false);
        if !drew {
            fill_rounded_rect(buf, lx as f32, ly as f32, lw as f32, lh as f32, 4.0, 24);
            draw_ui_text_centered(buf, font, "Read", lx + lw / 2, ly + lh / 2 - 11, 20.0, 255, None);
        }
        draw_hardcover_spine_crease(buf, lx, ly, lw, lh);
        stroke_rounded_rect(buf, lx as f32, ly as f32, lw as f32, lh as f32, 4.0, 2.0, 36);
    }
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    books_len: usize,
    state: &ShelfState,
    has_last_read: bool,
    x: u32,
    y: u32,
) -> Option<(ShelfAction, Option<Rect>)> {
    let layout = compute_layout(width, height, state.grid, state.list_rows);
    let ix = x as i32;
    let iy = y as i32;

    if has_last_read && in_rect(layout.last_read_btn, ix, iy) {
        return Some((
            ShelfAction::ResumeLastBook,
            clamp_rect(layout.last_read_btn, width, height),
        ));
    }

    if !matches!(state.filter, ShelfFilter::All) && in_rect(layout.back_btn, ix, iy) {
        return Some((
            ShelfAction::ClearFilter,
            clamp_rect(layout.back_btn, width, height),
        ));
    }
    if !state.search_query.is_empty() && in_rect(layout.search_clear_btn, ix, iy) {
        return Some((
            ShelfAction::ClearSearch,
            clamp_rect(layout.search_clear_btn, width, height),
        ));
    }
    if in_rect(layout.search_btn, ix, iy) {
        return Some((
            ShelfAction::OpenSearch,
            clamp_rect(layout.search_btn, width, height),
        ));
    }
    if in_rect(layout.stats_btn, ix, iy) {
        return Some((
            ShelfAction::OpenStats,
            clamp_rect(layout.stats_btn, width, height),
        ));
    }
    if in_rect(layout.refresh_btn, ix, iy) {
        return Some((
            ShelfAction::RefreshLibrary,
            clamp_rect(layout.refresh_btn, width, height),
        ));
    }
    if in_rect(layout.settings_btn, ix, iy) {
        return Some((
            ShelfAction::OpenSettings,
            clamp_rect(layout.settings_btn, width, height),
        ));
    }
    if in_rect(layout.reading_btn, ix, iy) {
        return Some((
            ShelfAction::ToggleReadingFilter,
            clamp_rect(layout.reading_btn, width, height),
        ));
    }
    if in_rect(layout.author_btn, ix, iy) {
        return Some((
            ShelfAction::OpenAuthorFilter,
            clamp_rect(layout.author_btn, width, height),
        ));
    }
    if in_rect(layout.series_btn, ix, iy) {
        return Some((
            ShelfAction::OpenSeriesFilter,
            clamp_rect(layout.series_btn, width, height),
        ));
    }
    if in_rect(layout.sort_btn, ix, iy) {
        return Some((
            ShelfAction::CycleSort,
            clamp_rect(layout.sort_btn, width, height),
        ));
    }

    let per_page = state.items_per_page_for(width, height).max(1);
    let total_pages = books_len.div_ceil(per_page).max(1);
    let page = state.page.min(total_pages - 1);

    if total_pages > 1 {
        if page > 0 && in_rect(layout.prev_btn, ix, iy) {
            return Some((
                ShelfAction::PrevPage,
                clamp_rect(layout.prev_btn, width, height),
            ));
        }
        if page + 1 < total_pages && in_rect(layout.next_btn, ix, iy) {
            return Some((
                ShelfAction::NextPage,
                clamp_rect(layout.next_btn, width, height),
            ));
        }
    }

    // List-view A–Z quick-jump rail along right margin
    if state.view_mode == ShelfViewMode::List && in_rect(layout.az_rail, ix, iy) {
        let (az_x, az_y, az_w, az_h) = layout.az_rail;
        if az_h > 0 {
            let idx = (((iy - az_y) * 26) / az_h).clamp(0, 25);
            let ch = (b'A' + idx as u8) as char;
            let ly0 = az_y + (idx * az_h) / 26;
            let ly1 = az_y + ((idx + 1) * az_h) / 26;
            return Some((
                ShelfAction::JumpToLetter(ch),
                clamp_rect((az_x, ly0, az_w, (ly1 - ly0).max(1)), width, height),
            ));
        }
    }

    let start = page * per_page;
    let end = (start + per_page).min(books_len);
    for slot in 0..(end - start) {
        let rect = match state.view_mode {
            ShelfViewMode::List => list_row_rect(&layout, width as i32, slot),
            ShelfViewMode::Grid => card_rect(&layout, width as i32, slot),
        };
        if in_rect(rect, ix, iy) {
            return Some((
                ShelfAction::OpenBook(start + slot),
                clamp_rect(rect, width, height),
            ));
        }
    }

    None
}

/// Hit-test a tap at `(x, y)` on the Library Shelf view.
pub fn hit_test(
    width: u32,
    height: u32,
    books_len: usize,
    state: &ShelfState,
    has_last_read: bool,
    x: u32,
    y: u32,
) -> Option<ShelfAction> {
    hit_test_with_rect(width, height, books_len, state, has_last_read, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the interactive widget tapped at `(x, y)` on the Library Shelf.
pub fn hit_rect(
    width: u32,
    height: u32,
    books_len: usize,
    state: &ShelfState,
    has_last_read: bool,
    x: u32,
    y: u32,
) -> Option<Rect> {
    hit_test_with_rect(width, height, books_len, state, has_last_read, x, y).and_then(|(_, r)| r)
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

    #[test]
    fn cleans_bracket_series_prefix() {
        assert_eq!(
            clean_display_title("[A Song of Ice and Fire 01] A Game of Thrones"),
            "A Game of Thrones"
        );
    }

    #[test]
    fn reading_pill_and_az_rail_hit_testing() {
        use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

        let mut state = ShelfState::default();
        state.view_mode = ShelfViewMode::List;
        let layout = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT, state.grid, state.list_rows);

        // Reading filter pill
        let (rx, ry, rw, rh) = layout.reading_btn;
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                20,
                &state,
                false,
                (rx + rw / 2) as u32,
                (ry + rh / 2) as u32,
            ),
            Some(ShelfAction::ToggleReadingFilter)
        );

        // A–Z quick-jump rail top -> 'A', bottom -> 'Z'
        let (ax, ay, aw, ah) = layout.az_rail;
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                20,
                &state,
                false,
                (ax + aw / 2) as u32,
                (ay + 2) as u32,
            ),
            Some(ShelfAction::JumpToLetter('A'))
        );
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                20,
                &state,
                false,
                (ax + aw / 2) as u32,
                (ay + ah - 2) as u32,
            ),
            Some(ShelfAction::JumpToLetter('Z'))
        );
    }

    #[test]
    fn stats_back_pill_and_landscape_grid_layout() {
        use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

        // Landscape dims_for mapping
        assert_eq!(ShelfGrid::G2x2.dims_for(1448, 1072), (4, 1));
        assert_eq!(ShelfGrid::G3x2.dims_for(1448, 1072), (4, 2));
        assert_eq!(ShelfGrid::G4x3.dims_for(1448, 1072), (6, 2));
        assert_eq!(ShelfGrid::G4x3.dims_for(1072, 1448), (4, 3));

        // Cover aspect ratio stays locked to ~0.74 across portrait 4x3 and landscape grids
        for &(w, h, grid) in &[
            (DEFAULT_WIDTH, DEFAULT_HEIGHT, ShelfGrid::G4x3),
            (1448, 1072, ShelfGrid::G2x2),
            (1448, 1072, ShelfGrid::G3x2),
            (1448, 1072, ShelfGrid::G4x3),
        ] {
            let l = compute_layout(w, h, grid, 8);
            let aspect = (l.cover_w as f32) / (l.cover_h as f32);
            assert!(
                (aspect - COVER_ASPECT).abs() < 0.02,
                "expected ~0.74 aspect, got {aspect} for {w}x{h} {grid:?}"
            );
        }

        // Stats button and filtered Back pill hit-testing
        let mut state = ShelfState::default();
        assert_eq!(state.items_per_page_for(1448, 1072), 8);
        let l = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT, state.grid, state.list_rows);
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                10,
                &state,
                false,
                (l.stats_btn.0 + l.stats_btn.2 / 2) as u32,
                (l.stats_btn.1 + l.stats_btn.3 / 2) as u32,
            ),
            Some(ShelfAction::OpenStats)
        );
        // Back button inactive when ShelfFilter::All
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                10,
                &state,
                false,
                (l.back_btn.0 + l.back_btn.2 / 2) as u32,
                (l.back_btn.1 + l.back_btn.3 / 2) as u32,
            ),
            None
        );
        // Back button emits ClearFilter when filtered
        state.filter = ShelfFilter::Series("Sun Eater".into());
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                10,
                &state,
                false,
                (l.back_btn.0 + l.back_btn.2 / 2) as u32,
                (l.back_btn.1 + l.back_btn.3 / 2) as u32,
            ),
            Some(ShelfAction::ClearFilter)
        );
    }

    fn sample_book(id: &str, my_rating: u8, community_rating: Option<f32>, stack_count: usize) -> BookEntry {
        BookEntry {
            id: id.into(),
            title: "A Very Long Fantasy Title That Needs Wrapping".into(),
            author: "Very Long Author Name For Truncation Check".into(),
            series: Some("Chronicles".into()),
            series_index: Some(1.0),
            language: "en".into(),
            path: std::path::PathBuf::from("book.epub"),
            cover_bytes: None,
            last_chapter: 1,
            last_page: 2,
            stack_count,
            progress_percent: 42,
            finished: false,
            total_seconds_read: 3600,
            last_opened_unix: 0,
            my_rating,
            community_rating,
        }
    }

    #[test]
    fn render_shelf_grid_and_list_ratings() {
        use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

        let b_both = sample_book("both", 5, Some(4.3), 1);
        let b_mine = sample_book("mine", 4, None, 1);
        let b_comm = sample_book("comm", 0, Some(3.8), 1);
        let mut b_unrated = sample_book("none", 0, Some(0.0), 1);
        b_unrated.finished = true;
        let b_stack = sample_book("stack", 5, Some(4.9), 3);

        assert_eq!(format_book_rating(&b_both), Some(("5 (4.3)".into(), true, 18)));
        assert_eq!(format_book_rating(&b_mine), Some(("4".into(), true, 18)));
        assert_eq!(format_book_rating(&b_comm), Some(("3.8".into(), false, 96)));
        assert_eq!(format_book_rating(&b_unrated), None);

        let books = vec![b_both, b_mine, b_comm, b_unrated, b_stack];

        // Grid view (3x2 and dense 4x3)
        for grid in [ShelfGrid::G3x2, ShelfGrid::G4x3] {
            let mut state = ShelfState::default();
            state.view_mode = ShelfViewMode::Grid;
            state.grid = grid;
            let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
            render_shelf(&mut buf, &books, &state, None, false, None);

            let layout = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT, state.grid, state.list_rows);
            let dense = layout.rows >= 3;
            let author_sz = if dense { 15.0 } else { 17.0 };
            let star_r = if dense { 6.5 } else { 7.0 };
            let rating_sz = if dense { 14.0 } else { 15.0 };

            // Slot 0 has both -> filled star at ink 18
            let (sx0, sy0, sw0, _) = card_rect(&layout, DEFAULT_WIDTH as i32, 0);
            let (_, cy0, meta_x0, meta_w0) = (
                sx0 + (sw0 - layout.cover_w) / 2,
                sy0,
                sx0,
                sw0,
            );
            let title_y0 = cy0 + layout.cover_h + (if dense { 6 } else { 8 });
            let author_y0 = title_y0 + (if dense { 23 } else { 48 });
            let tw0 = measure_ui_text(None, "5 (4.3)", rating_sz);
            let star_cx0 = ((meta_x0 + meta_w0 - tw0 - 4) as f32 - star_r).round() as u32;
            let star_cy0 = ((author_y0 as f32) + author_sz * 0.5).round() as u32;
            assert_eq!(buf.pixels[(star_cy0 * DEFAULT_WIDTH + star_cx0) as usize], 18);

            // Slot 2 has community only -> outlined star (center untouched white 255, outer strokes < 255)
            let (sx2, sy2, sw2, _) = card_rect(&layout, DEFAULT_WIDTH as i32, 2);
            let cy2 = sy2;
            let title_y2 = cy2 + layout.cover_h + (if dense { 6 } else { 8 });
            let author_y2 = title_y2 + (if dense { 23 } else { 48 });
            let tw2 = measure_ui_text(None, "3.8", rating_sz);
            let star_cx2 = ((sx2 + sw2 - tw2 - 4) as f32 - star_r).round() as u32;
            let star_cy2 = ((author_y2 as f32) + author_sz * 0.5).round() as u32;
            assert_eq!(buf.pixels[(star_cy2 * DEFAULT_WIDTH + star_cx2) as usize], 255);
            let has_outline = ((star_cy2 - 8)..=(star_cy2 + 8)).any(|py| {
                ((star_cx2 - 8)..=(star_cx2 + 8))
                    .any(|px| buf.pixels[(py * DEFAULT_WIDTH + px) as usize] < 255)
            });
            assert!(has_outline, "community rating should draw outlined star");
        }

        // List view
        let mut list_state = ShelfState::default();
        list_state.view_mode = ShelfViewMode::List;
        let mut list_buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_shelf(&mut list_buf, &books, &list_state, None, false, None);

        let layout = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT, list_state.grid, list_state.list_rows);
        // Row 0 ("42%" badge + "5 (4.3)" filled star)
        let (rx0, ry0, rw0, rh0) = list_row_rect(&layout, DEFAULT_WIDTH as i32, 0);
        let badge_w0 = measure_ui_text(None, "42%", 20.0);
        let rating_tw0 = measure_ui_text(None, "5 (4.3)", 18.0);
        let star_cx0 = ((rx0 + rw0 - badge_w0 - 16 - rating_tw0 - 5) as f32 - 7.5).round() as u32;
        let star_cy0 = (ry0 + rh0 / 2) as u32;
        assert_eq!(list_buf.pixels[(star_cy0 * DEFAULT_WIDTH + star_cx0) as usize], 18);

        // Row 2 ("42%" badge + "3.8" outlined star)
        let (rx2, ry2, rw2, rh2) = list_row_rect(&layout, DEFAULT_WIDTH as i32, 2);
        let badge_w2 = measure_ui_text(None, "42%", 20.0);
        let rating_tw2 = measure_ui_text(None, "3.8", 18.0);
        let star_cx2 = ((rx2 + rw2 - badge_w2 - 16 - rating_tw2 - 5) as f32 - 7.5).round() as u32;
        let star_cy2 = (ry2 + rh2 / 2) as u32;
        assert_eq!(list_buf.pixels[(star_cy2 * DEFAULT_WIDTH + star_cx2) as usize], 255);
        let has_list_outline = ((star_cy2 - 9)..=(star_cy2 + 9)).any(|py| {
            ((star_cx2 - 9)..=(star_cx2 + 9))
                .any(|px| list_buf.pixels[(py * DEFAULT_WIDTH + px) as usize] < 255)
        });
        assert!(has_list_outline, "list view community rating should draw outlined star");
    }
}
