//! Modern Paper E-Ink Library Shelf (Kobo × reMarkable × Apple Books aesthetic)
//! with airy whitespace, tonal pill controls, elevated 0.74 cover cards,
//! and centered Kindle-style Last-Read quick-resume cover.

use crate::draw::{
    clamp_rect, draw_battery_icon, draw_cover_image,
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
    Finished,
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
    pub show_hero: bool,
    pub hero_book_index: Option<usize>,
    pub hero_chapter_label: Option<String>,
    pub hero_est_minutes: Option<u32>,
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
            show_hero: false,
            hero_book_index: None,
            hero_chapter_label: None,
            hero_est_minutes: None,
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
    ToggleFinishedFilter,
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
    finished_btn: (i32, i32, i32, i32),
    author_btn: (i32, i32, i32, i32),
    series_btn: (i32, i32, i32, i32),
    sort_btn: (i32, i32, i32, i32),
    az_rail: (i32, i32, i32, i32),
    prev_btn: (i32, i32, i32, i32),
    next_btn: (i32, i32, i32, i32),
    last_read_btn: (i32, i32, i32, i32),
    hero_rect: Option<(i32, i32, i32, i32)>,
}

#[inline]
fn hero_visible(state: &ShelfState, books_len: usize) -> bool {
    state.show_hero
        && state.page == 0
        && matches!(state.filter, ShelfFilter::All)
        && state.search_query.is_empty()
        && state.hero_book_index.is_some_and(|i| i < books_len)
}

#[cfg(test)]
fn compute_layout(width: u32, height: u32, grid: ShelfGrid, list_rows: usize) -> ShelfLayout {
    compute_layout_with_hero(width, height, grid, list_rows, false)
}

fn compute_layout_with_hero(
    width: u32,
    height: u32,
    grid: ShelfGrid,
    list_rows: usize,
    show_hero: bool,
) -> ShelfLayout {
    let w = width as i32;
    let h = height as i32;
    let (cols, rows) = grid.dims_for(width, height);

    let hero_rect = if show_hero {
        let hero_h = if w > h { 112 } else { 132 };
        Some((MARGIN_X, TOP_CHROME_H + 14, w - 2 * MARGIN_X, hero_h))
    } else {
        None
    };

    // Unified Swiss-grid outer margins: every grid size aligns flush to MARGIN_X on left & right.
    let col_gap = if cols >= 4 { 24 } else { 28 };
    let usable_w = w - 2 * MARGIN_X;
    let slot_w = ((usable_w - (cols as i32 - 1) * col_gap) / cols as i32).max(110);

    let content_top = match hero_rect {
        Some((_, hy, _, hh)) => hy + hh + 12,
        None => TOP_CHROME_H + 10,
    };
    let content_h = (h - content_top - FOOTER_H - 10).max(if show_hero { 360 } else { 480 });
    let min_gap = if rows >= 3 { 14 } else { 20 };
    let meta_h = if rows >= 3 {
        72
    } else if cols == 2 {
        92
    } else {
        100
    };

    let max_cover_h = ((content_h - (rows as i32 + 1) * min_gap) / rows as i32 - meta_h).max(100);
    // Lock natural 0.74 portrait cover aspect ratio in every grid mode (portrait & landscape)
    let cw = slot_w.min(((max_cover_h as f32) * COVER_ASPECT).floor() as i32);
    let ch = ((cw as f32) / COVER_ASPECT).round() as i32;
    let (cover_w, cover_h) = (cw, ch);
    let cell_h = cover_h + meta_h;

    let slack_y = (content_h - cell_h * rows as i32).max(0);
    let row_gap = (slack_y / (rows as i32 + 1)).max(min_gap);
    let grid_top = content_top + (slack_y - row_gap * (rows as i32 - 1)) / 2;

    // List view geometry (configurable 6 / 8 / 10 rows per page)
    let list_top = match hero_rect {
        Some((_, hy, _, hh)) => hy + hh + 12,
        None => TOP_CHROME_H + 8,
    };
    let list_avail_h = (h - FOOTER_H - 24 - list_top).max(if show_hero { 280 } else { 400 });
    let list_rows_clamped = list_rows.clamp(4, 12) as i32;
    let list_row_h = (list_avail_h / list_rows_clamped).max(if show_hero { 52 } else { 68 });

    // Airy header: back pill on left + circular icon pills on right (64x64)
    let icon_sz = 64;
    let icon_y = (HEADER_H - icon_sz) / 2 + 4;
    let back_btn = (MARGIN_X, icon_y, 148, 56);
    let settings_btn = (w - MARGIN_X - icon_sz, icon_y, icon_sz, icon_sz);
    let refresh_btn = (settings_btn.0 - 16 - icon_sz, icon_y, icon_sz, icon_sz);
    let stats_btn = (refresh_btn.0 - 16 - icon_sz, icon_y, icon_sz, icon_sz);

    // Floating Search & Filter Pill Row (Search + Reading + Read + Authors + Series + Sort)
    let pill_h = 56;
    let pill_y = HEADER_H + (FILTER_BAR_H - pill_h) / 2 - 4;
    let gap = 8;
    let sort_w = 172;
    let series_w = 112;
    let author_w = 122;
    let finished_w = 92;
    let reading_w = 120;
    let sort_btn = (w - MARGIN_X - sort_w, pill_y, sort_w, pill_h);
    let series_btn = (sort_btn.0 - gap - series_w, pill_y, series_w, pill_h);
    let author_btn = (series_btn.0 - gap - author_w, pill_y, author_w, pill_h);
    let finished_btn = (author_btn.0 - gap - finished_w, pill_y, finished_w, pill_h);
    let reading_btn = (finished_btn.0 - gap - reading_w, pill_y, reading_w, pill_h);
    let search_w = (reading_btn.0 - gap - MARGIN_X).max(150);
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

    // Vertically and horizontally centered Last-Read cover inside the footer dock
    let lr_w = 64;
    let lr_h = 86;
    let lr_x = (w - lr_w) / 2;
    let lr_y = h - FOOTER_H + (FOOTER_H - lr_h) / 2;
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
        finished_btn,
        author_btn,
        series_btn,
        sort_btn,
        az_rail,
        prev_btn,
        next_btn,
        last_read_btn,
        hero_rect,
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
    let show_hero = hero_visible(state, books.len());
    let layout = compute_layout_with_hero(buf.width, buf.height, state.grid, state.list_rows, show_hero);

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

    let finished_count = books.iter().filter(|b| b.finished).count();
    let count_str = if books.len() == 1 {
        "1 book".to_string()
    } else {
        format!("{} books", books.len())
    };
    let context_meta = if finished_count > 0 && !matches!(state.filter, ShelfFilter::All | ShelfFilter::Reading | ShelfFilter::Finished) {
        format!("{count_str} · {finished_count} read")
    } else {
        count_str.clone()
    };
    let drilled_in = !matches!(state.filter, ShelfFilter::All);
    if drilled_in {
        // Row 1: clean navigation bar — only `‹ Library` on left + status/icons on right
        crate::theme::draw_nav_button(buf, layout.back_btn, "Library", false, true, font);
    } else {
        let title_y = 28;
        draw_ui_text_bold(buf, font, "Library", MARGIN_X, title_y, 38.0, crate::theme::INK, None);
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
                crate::theme::INK_MUTED,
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
        crate::theme::INK,
    );
    draw_ui_text_right(
        buf,
        font,
        &bat_label,
        bat_icon_x - 8,
        sty + (sth - 19) / 2,
        19.0,
        crate::theme::INK,
        None,
    );

    // High-contrast E-Ink icon buttons: pure white + 2px solid black border
    let stats_ink = crate::theme::draw_icon_button_frame(buf, (stx, sty, stw, sth), false);
    draw_stats_icon(buf, (stx + stw / 2) as f32, (sty + sth / 2) as f32, 13.0, stats_ink);

    let (rx, ry, rw, rh) = layout.refresh_btn;
    let ref_ink = crate::theme::draw_icon_button_frame(buf, (rx, ry, rw, rh), false);
    draw_refresh_icon(buf, (rx + rw / 2) as f32, (ry + rh / 2) as f32, 13.0, ref_ink);

    let (sx, sy, sw, sh) = layout.settings_btn;
    let aa_ink = crate::theme::draw_icon_button_frame(buf, (sx, sy, sw, sh), false);
    draw_ui_text_centered_bold(buf, font, "Aa", sx + sw / 2, sy + (sh - 25) / 2, 25.0, aa_ink, None);

    if drilled_in {
        // Row 2 (Context Bar): full-width title + progress summary on left, ONLY `Sort` on right.
        // No redundant `All Series` / `All Authors` / duplicate `Reading` buttons!
        let group_title = match &state.filter {
            ShelfFilter::Series(s) => s.as_str(),
            ShelfFilter::Author(a) => a.as_str(),
            ShelfFilter::Reading => "Currently Reading",
            ShelfFilter::Finished => "Read / Finished",
            ShelfFilter::All => "Library",
        };
        let row2_y = layout.sort_btn.1;
        let row2_h = layout.sort_btn.3;
        let right_edge = layout.sort_btn.0 - 20;
        let avail_w = (right_edge - MARGIN_X).max(120);
        let meta_w = measure_ui_text(font, &context_meta, 20.0);
        let max_title_w = (avail_w - meta_w - 18).max(120);
        draw_ui_text_bold(
            buf,
            font,
            group_title,
            MARGIN_X,
            row2_y + (row2_h - 30) / 2,
            30.0,
            crate::theme::INK,
            Some(max_title_w),
        );
        let actual_title_w = measure_ui_text_bold(font, group_title, 30.0).min(max_title_w);
        if MARGIN_X + actual_title_w + 16 + meta_w <= right_edge {
            draw_ui_text(
                buf,
                font,
                &context_meta,
                MARGIN_X + actual_title_w + 16,
                row2_y + (row2_h - 20) / 2 + 2,
                20.0,
                crate::theme::INK_MUTED,
                None,
            );
        }
        // Contextual sort label: inside a Series, "Series" order reads naturally as "Order"
        let sort_name = match (&state.filter, state.sort) {
            (ShelfFilter::Series(_), ShelfSort::Series) => "Order",
            (_, s) => s.label(),
        };
        let sort_label = format!("Sort: {sort_name}");
        draw_filter_pill(buf, layout.sort_btn, &sort_label, false, font);
    } else {
        // --- Crisp E-Ink Search Input & Filter Row ---
        let (qbx, qby, qbw, qbh) = layout.search_btn;
        let field_r = crate::theme::RADIUS_BTN;
        if state.search_query.is_empty() {
            fill_rounded_rect(buf, qbx as f32, qby as f32, qbw as f32, qbh as f32, field_r, crate::theme::BG);
            stroke_rounded_rect(buf, qbx as f32, qby as f32, qbw as f32, qbh as f32, field_r, crate::theme::BORDER_W, crate::theme::BORDER);
            draw_search_icon(buf, (qbx + 26) as f32, (qby + qbh / 2) as f32, 9.5, crate::theme::INK);
            draw_ui_text(
                buf,
                font,
                "Search library...",
                qbx + 48,
                qby + (qbh - 22) / 2,
                22.0,
                crate::theme::INK_MUTED,
                Some(qbw - 62),
            );
        } else {
            fill_rounded_rect(buf, qbx as f32, qby as f32, qbw as f32, qbh as f32, field_r, crate::theme::INK);
            draw_search_icon(buf, (qbx + 26) as f32, (qby + qbh / 2) as f32, 9.5, crate::theme::BG);
            let max_q_w = (layout.search_clear_btn.0 - qbx - 54).max(60);
            draw_ui_text(
                buf,
                font,
                &state.search_query,
                qbx + 48,
                qby + (qbh - 22) / 2,
                22.0,
                crate::theme::BG,
                Some(max_q_w),
            );
            let (cx, cy, cw, ch) = layout.search_clear_btn;
            draw_ui_text_centered_bold(buf, font, "×", cx + cw / 2, cy + (ch - 26) / 2, 26.0, crate::theme::BG, None);
        }

        // Editorial underlined tab filters (Reading, Read, Authors, Series)
        let reading_active = matches!(state.filter, ShelfFilter::Reading);
        let finished_active = matches!(state.filter, ShelfFilter::Finished);
        draw_filter_tab(buf, layout.reading_btn, "Reading", reading_active, font);
        draw_filter_tab(buf, layout.finished_btn, "Read", finished_active, font);
        draw_filter_tab(buf, layout.author_btn, "Authors", false, font);
        draw_filter_tab(buf, layout.series_btn, "Series", false, font);

        // Sort chip (clean architectural frame)
        let (sox, soy, sow, soh) = layout.sort_btn;
        let sort_label = format!("Sort: {}", state.sort.label());
        draw_filter_pill(buf, (sox, soy, sow, soh), &sort_label, false, font);
    }

    // Crisp 2px solid black rule below top chrome
    draw_hline(buf, MARGIN_X, TOP_CHROME_H - 2, w - 2 * MARGIN_X, 2, crate::theme::BORDER);

    // Optional "Currently Reading" hero card below top chrome.
    // Prefer `last_read` directly (the exact book `ResumeLastBook` opens) so it never
    // displays a stale Series Stack cover/title when the active book is collapsed into a stack.
    if show_hero {
        if let Some(hr) = layout.hero_rect {
            let hero_book = last_read
                .filter(|b| !b.finished)
                .or_else(|| state.hero_book_index.and_then(|i| books.get(i)));
            if let Some(hero_book) = hero_book {
                render_hero_card(buf, hr, hero_book, state, font);
            }
        }
    }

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
                    fill_rect(buf, tx + 6, ty - 5, thumb_w, thumb_h, crate::theme::BG);
                    stroke_rect(buf, tx + 6, ty - 5, thumb_w, thumb_h, 1, crate::theme::BORDER);
                    fill_rect(buf, tx + 3, ty - 2, thumb_w, thumb_h, crate::theme::BG);
                    stroke_rect(buf, tx + 3, ty - 2, thumb_w, thumb_h, 1, crate::theme::BORDER);
                }
                let drew_cover = book
                    .cover_bytes
                    .as_deref()
                    .map(|b| draw_cover_image(buf, b, tx, ty, thumb_w, thumb_h))
                    .unwrap_or(false);
                if !drew_cover {
                    fill_rect(buf, tx, ty, thumb_w, thumb_h, crate::theme::BG);
                }
                draw_hardcover_spine_crease(buf, tx, ty, thumb_w, thumb_h);
                stroke_rect(buf, tx, ty, thumb_w, thumb_h, 2, crate::theme::BORDER);

                // Right-aligned Series Stack pill or progress badge + rating
                let stack_pill = if is_stack {
                    let label = if book.stack_finished_count > 0 {
                        let done = book.stack_finished_count.min(book.stack_count);
                        format!("{done}/{} read ›", book.stack_count)
                    } else {
                        format!("{} books ›", book.stack_count)
                    };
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

                // Title (single clean bold line, with inline UP NEXT badge when flagged) + Author / Series subtitle
                let show_up_next = !is_stack && book.is_up_next;
                let up_next_w = if show_up_next {
                    (measure_ui_text_bold(font, "UP NEXT", 13.0) + 18).max(74)
                } else {
                    0
                };
                let up_next_gap = if show_up_next { 12 } else { 0 };
                let title_max_w = (text_max_w - up_next_w - up_next_gap).max(80);
                let title_y = ry + rh / 2 - 28;
                let drawn_title_w = draw_ui_text_bold(
                    buf,
                    font,
                    row_title,
                    text_x,
                    title_y,
                    24.0,
                    crate::theme::INK,
                    Some(title_max_w),
                );
                if show_up_next {
                    let badge_x = text_x + drawn_title_w.min(title_max_w) + up_next_gap;
                    let badge_y = title_y + 1;
                    crate::theme::draw_badge(
                        buf,
                        (badge_x, badge_y, up_next_w, 24),
                        "UP NEXT",
                        13.0,
                        true,
                        font,
                    );
                }
                let sub = if is_stack {
                    author
                } else {
                    match (&book.series, book.series_index) {
                        (Some(s), Some(idx)) => format!("{}  ·  {} #{}", author, s, idx),
                        (Some(s), None) => format!("{}  ·  {}", author, s),
                        _ => author,
                    }
                };
                draw_ui_text(buf, font, &sub, text_x, ry + rh / 2 + 6, 19.0, crate::theme::INK_MUTED, Some(text_max_w));

                if let Some((label, pw)) = stack_pill {
                    let ph = 38;
                    let px = rx + rw - pw - 6;
                    let py = ry + (rh - ph) / 2;
                    crate::theme::draw_button(buf, (px, py, pw, ph), &label, 18.0, false, true, font);
                } else {
                    if let Some(ref badge) = list_badge {
                        draw_ui_text_right(
                            buf,
                            font,
                            badge,
                            rx + rw,
                            ry + (rh - 20) / 2,
                            20.0,
                            crate::theme::INK,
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

                // Crisp high-contrast row separator
                draw_hline(buf, rx, ry + rh - 1, rw, 1, crate::theme::RULE_SUBTLE);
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
                    draw_ui_text_centered_bold(
                        buf,
                        font,
                        label,
                        az_x + az_w / 2,
                        ly0 + ((ly1 - ly0) - 13) / 2,
                        13.0,
                        crate::theme::INK_MUTED,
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

                let (cx, cy, meta_x, meta_w) =
                    (slot_x + (slot_w - cw) / 2, slot_y, slot_x, slot_w);

                // Series Stack: 2 crisp pure-white offset book-edge cards with 1px black borders
                if is_stack {
                    fill_rect(buf, cx + 10, cy - 8, cw, ch, crate::theme::BG);
                    stroke_rect(buf, cx + 10, cy - 8, cw, ch, 1, crate::theme::BORDER);
                    fill_rect(buf, cx + 5, cy - 4, cw, ch, crate::theme::BG);
                    stroke_rect(buf, cx + 5, cy - 4, cw, ch, 1, crate::theme::BORDER);
                }

                let drew_cover = book
                    .cover_bytes
                    .as_deref()
                    .map(|b| draw_cover_image(buf, b, cx, cy, cw, ch))
                    .unwrap_or(false);

                if !drew_cover {
                    fill_rect(buf, cx, cy, cw, ch, crate::theme::BG);
                    let lines = wrap_ui_text(font, card_title, title_sz, cw - 32, 4);
                    let mut ty = cy + ch / 2 - ((lines.len() as i32) * (title_lh + 2)) / 2 - 8;
                    for line in &lines {
                        draw_ui_text_centered_bold(buf, font, line, cx + cw / 2, ty, title_sz, crate::theme::INK, Some(cw - 28));
                        ty += title_lh + 2;
                    }
                    draw_ui_text_centered(
                        buf,
                        font,
                        &author,
                        cx + cw / 2,
                        ty + 10,
                        author_sz,
                        crate::theme::INK_MUTED,
                        Some(cw - 28),
                    );
                }

                // Physical hardcover spine hinge crease + crisp 2px solid black cover frame
                draw_hardcover_spine_crease(buf, cx, cy, cw, ch);
                stroke_rect(buf, cx, cy, cw, ch, 2, crate::theme::BORDER);

                // Series Stack bottom-right solid black badge ("N books" or "F/N read")
                // + crisp 4px completion bar along the bottom edge of the stacked cover
                if is_stack {
                    let has_finished = book.stack_finished_count > 0;
                    let done = book.stack_finished_count.min(book.stack_count);
                    if has_finished {
                        let bar_x = cx + 2;
                        let bar_w = (cw - 4).max(1);
                        let bar_y = cy + ch - 6;
                        let frac = (done as f32) / (book.stack_count.max(1) as f32);
                        let fill_w = ((bar_w as f32) * frac).round().clamp(4.0, bar_w as f32) as i32;
                        fill_rect(buf, bar_x, bar_y - 1, bar_w, 5, crate::theme::BG);
                        draw_hline(buf, bar_x, bar_y - 1, bar_w, 1, crate::theme::BORDER);
                        fill_rect(buf, bar_x, bar_y, fill_w, 4, crate::theme::INK);
                    }

                    let badge_text = if has_finished {
                        format!("{done}/{} read", book.stack_count)
                    } else {
                        format!("{} books", book.stack_count)
                    };
                    let badge_tw = measure_ui_text(font, &badge_text, 14.0);
                    let badge_w = (badge_tw + 18).clamp(58, (cw - 16).max(58));
                    let badge_h = 24;
                    let badge_x = cx + cw - badge_w - 8;
                    let badge_y = cy + ch - badge_h - if has_finished { 12 } else { 8 };
                    fill_rounded_rect(
                        buf,
                        badge_x as f32,
                        badge_y as f32,
                        badge_w as f32,
                        badge_h as f32,
                        crate::theme::RADIUS_BADGE,
                        crate::theme::INK,
                    );
                    stroke_rounded_rect(
                        buf,
                        badge_x as f32,
                        badge_y as f32,
                        badge_w as f32,
                        badge_h as f32,
                        crate::theme::RADIUS_BADGE,
                        1.5,
                        crate::theme::BG,
                    );
                    draw_ui_text_centered_bold(
                        buf,
                        font,
                        &badge_text,
                        badge_x + badge_w / 2,
                        badge_y + (badge_h - 14) / 2,
                        14.0,
                        crate::theme::BG,
                        Some(badge_w - 8),
                    );
                } else if book.is_up_next {
                    // High-contrast monochrome "UP NEXT" pill badge on top-left of cover
                    let up_label = "UP NEXT";
                    let up_sz = if dense { 12.0 } else { 13.0 };
                    let up_tw = measure_ui_text_bold(font, up_label, up_sz);
                    let up_w = (up_tw + 16).clamp(64, (cw - 16).max(64));
                    let up_h = if dense { 22 } else { 24 };
                    let up_x = cx + 8;
                    let up_y = cy + 8;
                    fill_rounded_rect(
                        buf,
                        up_x as f32,
                        up_y as f32,
                        up_w as f32,
                        up_h as f32,
                        crate::theme::RADIUS_BADGE,
                        crate::theme::INK,
                    );
                    stroke_rounded_rect(
                        buf,
                        up_x as f32,
                        up_y as f32,
                        up_w as f32,
                        up_h as f32,
                        crate::theme::RADIUS_BADGE,
                        1.5,
                        crate::theme::BG,
                    );
                    draw_ui_text_centered_bold(
                        buf,
                        font,
                        up_label,
                        up_x + up_w / 2,
                        up_y + (up_h - up_sz as i32) / 2,
                        up_sz,
                        crate::theme::BG,
                        Some(up_w - 8),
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
                            crate::theme::INK_MUTED,
                            Some(author_max_w),
                        );
                    }
                } else {
                    draw_ui_text(buf, font, &author, meta_x, author_y, author_sz, crate::theme::INK_MUTED, Some(meta_w));
                }

                let min_rule_y = author_y + (author_sz as i32) + 10;
                let rule_y = (slot_y + slot_h - 8).max(min_rule_y);
                let progress_frac = if book.finished {
                    1.0
                } else if book.progress_percent > 0 {
                    (book.progress_percent.min(100) as f32) / 100.0
                } else if book.last_chapter > 0 || book.last_page > 0 {
                    0.06
                } else {
                    0.0
                };
                // Only draw the reading progress track on books that have been started (crisp 1px rail + 4px black fill)
                if progress_frac > 0.0 {
                    draw_hline(buf, meta_x, rule_y + 1, meta_w, 1, crate::theme::BORDER);
                    let filled_w = ((meta_w as f32) * progress_frac).round().max(8.0).min(meta_w as f32) as i32;
                    fill_rect(buf, meta_x, rule_y, filled_w, 4, crate::theme::INK);
                }
            }
        }
    }

    render_footer(buf, &layout, page, total_pages, last_read, font);
}

fn render_hero_card(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    book: &BookEntry,
    state: &ShelfState,
    font: Option<&UiFont>,
) {
    let (hx, hy, hw, hh) = rect;
    fill_rounded_rect(
        buf,
        hx as f32,
        hy as f32,
        hw as f32,
        hh as f32,
        crate::theme::RADIUS_CARD,
        crate::theme::BG,
    );
    stroke_rounded_rect(
        buf,
        hx as f32,
        hy as f32,
        hw as f32,
        hh as f32,
        crate::theme::RADIUS_CARD,
        crate::theme::BORDER_W,
        crate::theme::BORDER,
    );

    let pad_y = 14;
    let pad_x = 18;
    let thumb_h = (hh - 2 * pad_y).max(60);
    let thumb_w = ((thumb_h as f32) * COVER_ASPECT).round() as i32;
    let tx = hx + pad_x;
    let ty = hy + (hh - thumb_h) / 2;

    let drew = book
        .cover_bytes
        .as_deref()
        .map(|b| draw_cover_image(buf, b, tx, ty, thumb_w, thumb_h))
        .unwrap_or(false);
    if !drew {
        fill_rect(buf, tx, ty, thumb_w, thumb_h, crate::theme::BG);
    }
    draw_hardcover_spine_crease(buf, tx, ty, thumb_w, thumb_h);
    stroke_rect(buf, tx, ty, thumb_w, thumb_h, 2, crate::theme::BORDER);

    let btn_w = 148;
    let btn_h = 46;
    let btn_x = hx + hw - pad_x - btn_w;
    let btn_y = hy + (hh - btn_h) / 2;
    crate::theme::draw_button(
        buf,
        (btn_x, btn_y, btn_w, btn_h),
        "Continue",
        19.0,
        true,
        true,
        font,
    );

    let text_x = tx + thumb_w + 22;
    let text_max_w = (btn_x - text_x - 24).max(120);
    let compact = hh <= 116;

    draw_ui_text_bold(
        buf,
        font,
        "CURRENTLY READING",
        text_x,
        hy + if compact { 14 } else { 18 },
        13.0,
        crate::theme::INK_MUTED,
        Some(text_max_w),
    );

    let title = clean_display_title(&book.title);
    draw_ui_text_bold(
        buf,
        font,
        title,
        text_x,
        hy + if compact { 34 } else { 42 },
        if compact { 21.0 } else { 23.0 },
        crate::theme::INK,
        Some(text_max_w),
    );

    let author = normalize_author(&book.author);
    let mut parts = vec![author];
    if let Some(ch) = state
        .hero_chapter_label
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        parts.push(ch.to_string());
    }
    if book.finished {
        parts.push("Finished".to_string());
    } else if book.progress_percent > 0 {
        parts.push(format!("{}%", book.progress_percent.min(100)));
    }
    if let Some(mins) = state.hero_est_minutes.filter(|&m| m > 0) {
        if mins >= 60 {
            parts.push(format!("~{}h {}m left", mins / 60, mins % 60));
        } else {
            parts.push(format!("~{mins} min left"));
        }
    }
    let meta_line = parts.join(" · ");
    draw_ui_text(
        buf,
        font,
        &meta_line,
        text_x,
        hy + if compact { 62 } else { 74 },
        16.0,
        crate::theme::INK_MUTED,
        Some(text_max_w),
    );

    // Crisp 4px monochrome progress bar
    let bar_y = hy + hh - if compact { 20 } else { 24 };
    draw_hline(buf, text_x, bar_y + 1, text_max_w, 1, crate::theme::BORDER);
    let frac = if book.finished {
        1.0
    } else if book.progress_percent > 0 {
        (book.progress_percent.min(100) as f32) / 100.0
    } else if book.last_chapter > 0 || book.last_page > 0 {
        0.04
    } else {
        0.0
    };
    if frac > 0.0 {
        let filled_w = ((text_max_w as f32) * frac).round().clamp(6.0, text_max_w as f32) as i32;
        fill_rect(buf, text_x, bar_y, filled_w, 4, crate::theme::INK);
    }
}

fn draw_filter_tab(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    crate::theme::draw_tab(buf, rect, label, 22.0, active, font);
}

fn draw_filter_pill(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    crate::theme::draw_button(buf, rect, label, 21.0, active, true, font);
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

    // Clean white dock + crisp 2px solid black rule
    draw_hline(buf, MARGIN_X, footer_top, w - 2 * MARGIN_X, 2, crate::theme::BORDER);

    let (px, py, pw, ph) = layout.prev_btn;
    let (nx, _, _, _) = layout.next_btn;
    let (lx, ly, lw, lh) = layout.last_read_btn;

    if total_pages > 1 {
        crate::theme::draw_nav_button(buf, layout.prev_btn, "Prev", false, page > 0, font);
        crate::theme::draw_nav_button(buf, layout.next_btn, "Next", true, page + 1 < total_pages, font);

        // Dynamically center `Page X of Y`: exact center `w/2` when no cover is shown,
        // or balanced in the left gap when the Last-Read cover occupies the center.
        let page_str = format!("Page {} of {}", page + 1, total_pages);
        let page_cx = if last_read.is_some() {
            (px + pw + lx) / 2
        } else {
            w / 2
        };
        draw_ui_text_centered_bold(
            buf,
            font,
            &page_str,
            page_cx,
            py + (ph - 21) / 2,
            21.0,
            crate::theme::INK,
            None,
        );
    }

    // Last-Read Book Cover centered cleanly inside the bottom dock (zero divider notch, zero shadow)
    if let Some(book) = last_read {
        let drew = book
            .cover_bytes
            .as_deref()
            .map(|b| draw_cover_image(buf, b, lx, ly, lw, lh))
            .unwrap_or(false);
        if !drew {
            fill_rect(buf, lx, ly, lw, lh, crate::theme::INK);
            draw_ui_text_centered_bold(buf, font, "Read", lx + lw / 2, ly + lh / 2 - 9, 17.0, crate::theme::BG, None);
        }
        draw_hardcover_spine_crease(buf, lx, ly, lw, lh);
        stroke_rect(buf, lx, ly, lw, lh, 2, crate::theme::BORDER);

        // When pagination is visible on the left, balance the right gap with a subtle reading status label
        if total_pages > 1 {
            let right_cx = (lx + lw + nx) / 2;
            let resume_label = if book.finished {
                "Finished".to_string()
            } else if book.progress_percent > 0 {
                format!("Continue · {}%", book.progress_percent.min(100))
            } else {
                "Continue".to_string()
            };
            draw_ui_text_centered(
                buf,
                font,
                &resume_label,
                right_cx,
                py + (ph - 19) / 2,
                19.0,
                crate::theme::INK_MUTED,
                Some((nx - (lx + lw) - 16).max(60)),
            );
        }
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
    let show_hero = hero_visible(state, books_len);
    let layout = compute_layout_with_hero(width, height, state.grid, state.list_rows, show_hero);
    let ix = x as i32;
    let iy = y as i32;

    if let Some(hr) = layout.hero_rect {
        if in_rect(hr, ix, iy) {
            return Some((
                ShelfAction::ResumeLastBook,
                clamp_rect(hr, width, height),
            ));
        }
    }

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
    let drilled_in = !matches!(state.filter, ShelfFilter::All);
    if !drilled_in {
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
        if in_rect(layout.reading_btn, ix, iy) {
            return Some((
                ShelfAction::ToggleReadingFilter,
                clamp_rect(layout.reading_btn, width, height),
            ));
        }
        if in_rect(layout.finished_btn, ix, iy) {
            return Some((
                ShelfAction::ToggleFinishedFilter,
                clamp_rect(layout.finished_btn, width, height),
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
            stack_finished_count: 0,
            is_up_next: false,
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

    #[test]
    fn render_series_stack_completion_and_up_next_badges() {
        use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

        let mut stack_book = sample_book("stack_prog", 0, None, 9);
        stack_book.stack_finished_count = 4;

        let mut up_next_book = sample_book("up_next", 0, None, 1);
        up_next_book.is_up_next = true;
        up_next_book.progress_percent = 0;

        let books = vec![stack_book, up_next_book];

        // Grid view: verify 4px completion bar on slot 0 and UP NEXT badge on slot 1
        let mut grid_state = ShelfState::default();
        grid_state.view_mode = ShelfViewMode::Grid;
        let mut grid_buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_shelf(&mut grid_buf, &books, &grid_state, None, false, None);

        let layout = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT, grid_state.grid, grid_state.list_rows);
        let (sx0, sy0, sw0, _) = card_rect(&layout, DEFAULT_WIDTH as i32, 0);
        let cx0 = sx0 + (sw0 - layout.cover_w) / 2;
        let bar_y = (sy0 + layout.cover_h - 4) as u32;
        // Left side of 4/9 completion bar is inked black (0); far right remains paper white (255)
        assert_eq!(grid_buf.pixels[(bar_y * DEFAULT_WIDTH + (cx0 + 6) as u32) as usize], 0);
        assert_eq!(
            grid_buf.pixels[(bar_y * DEFAULT_WIDTH + (cx0 + layout.cover_w - 6) as u32) as usize],
            255
        );

        let (sx1, sy1, sw1, _) = card_rect(&layout, DEFAULT_WIDTH as i32, 1);
        let cx1 = sx1 + (sw1 - layout.cover_w) / 2;
        // Top-left of slot 1 cover has solid black UP NEXT pill
        assert_eq!(
            grid_buf.pixels[((sy1 + 12) as u32 * DEFAULT_WIDTH + (cx1 + 12) as u32) as usize],
            0
        );

        // List view: renders cleanly with both stack completion label and inline UP NEXT badge
        let mut list_state = ShelfState::default();
        list_state.view_mode = ShelfViewMode::List;
        let mut list_buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_shelf(&mut list_buf, &books, &list_state, None, false, None);
        assert!(list_buf.pixels.iter().any(|&p| p == 0));
    }

    #[test]
    fn currently_reading_hero_card_shifts_content_and_emits_resume() {
        use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

        let books = vec![sample_book("hero", 4, Some(4.4), 1), sample_book("b2", 0, None, 1)];
        let mut state = ShelfState::default();
        state.show_hero = true;
        state.hero_book_index = Some(0);
        state.hero_chapter_label = Some("Ch. 7".into());
        state.hero_est_minutes = Some(42);

        for &(w, h) in &[(DEFAULT_WIDTH, DEFAULT_HEIGHT), (1448, 1072)] {
            let mut buf = GrayBuffer::new(w, h, 255);
            render_shelf(&mut buf, &books, &state, None, false, None);
            let l = compute_layout_with_hero(w, h, state.grid, state.list_rows, true);
            let hr = l.hero_rect.expect("hero_rect should be present");
            assert!(hr.1 + hr.3 <= l.grid_top, "hero must not overlap grid");
            assert!(hr.1 + hr.3 <= l.list_top, "hero must not overlap list");
            assert_eq!(
                hit_test(
                    w,
                    h,
                    books.len(),
                    &state,
                    false,
                    (hr.0 + hr.2 / 2) as u32,
                    (hr.1 + hr.3 / 2) as u32,
                ),
                Some(ShelfAction::ResumeLastBook)
            );
        }

        // Hidden on page > 0
        state.page = 1;
        assert!(!hero_visible(&state, books.len()));
    }
}
