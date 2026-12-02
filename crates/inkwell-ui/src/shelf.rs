//! Modern Paper E-Ink Library Shelf (Kobo × reMarkable × Apple Books aesthetic)
//! with airy whitespace, tonal pill controls, elevated 0.74 cover cards,
//! and centered Kindle-style Last-Read quick-resume cover.

use crate::draw::{
    clamp_rect, draw_battery_icon, draw_chevron_icon, draw_cover_image, draw_hline,
    draw_refresh_icon, draw_search_icon, draw_ui_text, draw_ui_text_bold, draw_ui_text_centered,
    draw_ui_text_centered_bold, draw_ui_text_right, fill_rounded_rect, measure_ui_text,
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShelfAction {
    OpenBook(usize),
    ResumeLastBook,
    OpenSearch,
    ClearSearch,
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
    let (cols, rows) = grid.dims();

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
        // 2x2: keep true book aspect ratio centered inside a full-width framed card slot
        let pad_cover_h = (max_cover_h - 18).max(120);
        let cw = (slot_w - 28).min(((pad_cover_h as f32) * COVER_ASPECT).floor() as i32);
        let ch = ((cw as f32) / COVER_ASPECT).round() as i32;
        (cw, ch)
    } else if cols >= 4 {
        // 4x3: fill exact slot width edge-to-edge while keeping height within 3 clean rows
        let cw = slot_w;
        let ch = max_cover_h.min(((cw as f32) / COVER_ASPECT).round() as i32);
        (cw, ch)
    } else {
        // 3x2: fills exact slot width edge-to-edge at natural 0.74 aspect ratio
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

    // Airy header: circular icon pills on right (64x64)
    let icon_sz = 64;
    let icon_y = (HEADER_H - icon_sz) / 2 + 4;
    let settings_btn = (w - MARGIN_X - icon_sz, icon_y, icon_sz, icon_sz);
    let refresh_btn = (settings_btn.0 - 16 - icon_sz, icon_y, icon_sz, icon_sz);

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
    let title_y = 28;
    draw_ui_text_bold(buf, font, "Library", MARGIN_X, title_y, 38.0, 12, None);
    let count_str = format!("{} books", books.len());
    let title_w = measure_ui_text_bold(font, "Library", 38.0);
    draw_ui_text(
        buf,
        font,
        &count_str,
        MARGIN_X + title_w + 18,
        title_y + 13,
        22.0,
        118,
        None,
    );

    // Live clock + battery indicator tucked cleanly to the left of Refresh pill
    let (rx, ry, rw, rh) = layout.refresh_btn;
    let bat_pct = state.battery_percent.min(100);
    let bat_label = if state.clock_text.is_empty() {
        format!("{}%", bat_pct)
    } else {
        format!("{} · {}%", state.clock_text, bat_pct)
    };
    let bat_icon_w = 34;
    let bat_icon_h = 17;
    let bat_icon_x = rx - 22 - bat_icon_w;
    let bat_icon_y = ry + (rh - bat_icon_h) / 2;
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
    let _ = measure_ui_text(font, &bat_label, 19.0);
    draw_ui_text_right(
        buf,
        font,
        &bat_label,
        bat_icon_x - 8,
        ry + (rh - 19) / 2,
        19.0,
        88,
        None,
    );

    // Refresh circular pill button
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
    let per_page = state.items_per_page().max(1);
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

                // Miniature cover thumbnail on the left
                let thumb_h = (rh - 22).clamp(64, 92);
                let thumb_w = ((thumb_h as f32) * COVER_ASPECT).round() as i32;
                let tx = rx;
                let ty = ry + (rh - thumb_h) / 2;
                let drew_cover = book
                    .cover_bytes
                    .as_deref()
                    .map(|b| draw_cover_image(buf, b, tx, ty, thumb_w, thumb_h))
                    .unwrap_or(false);
                if !drew_cover {
                    fill_rounded_rect(buf, tx as f32, ty as f32, thumb_w as f32, thumb_h as f32, 3.0, 240);
                }
                stroke_rect(buf, tx, ty, thumb_w, thumb_h, 1, 175);

                // Right-aligned progress badge if started
                let right_reserve = if book.last_chapter > 0 || book.last_page > 0 { 116 } else { 16 };
                let text_x = tx + thumb_w + 22;
                let text_max_w = (rw - (text_x - rx) - right_reserve).max(140);

                // Title (single clean bold line) + Author / Series subtitle
                draw_ui_text_bold(
                    buf,
                    font,
                    display_title,
                    text_x,
                    ry + rh / 2 - 28,
                    24.0,
                    14,
                    Some(text_max_w),
                );
                let sub = match (&book.series, book.series_index) {
                    (Some(s), Some(idx)) => format!("{}  ·  {} #{}", author, s, idx),
                    (Some(s), None) => format!("{}  ·  {}", author, s),
                    _ => author,
                };
                draw_ui_text(buf, font, &sub, text_x, ry + rh / 2 + 6, 19.0, 105, Some(text_max_w));

                if book.last_chapter > 0 || book.last_page > 0 {
                    let badge = format!("Ch {}", book.last_chapter + 1);
                    crate::draw::draw_ui_text_right(
                        buf,
                        font,
                        &badge,
                        rx + rw,
                        ry + (rh - 20) / 2,
                        20.0,
                        75,
                        None,
                    );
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

                // In 2x2 mode, frame each full-width column slot as a clean paper card so outer
                // margins match 3x2, 4x3, and List view to the pixel without distorting cover art.
                let (cx, cy, meta_x, meta_w) = if layout.cols == 2 {
                    fill_rounded_rect(buf, slot_x as f32, slot_y as f32, slot_w as f32, slot_h as f32, 12.0, 248);
                    stroke_rounded_rect(buf, slot_x as f32, slot_y as f32, slot_w as f32, slot_h as f32, 12.0, 1.5, 212);
                    (slot_x + (slot_w - cw) / 2, slot_y + 14, slot_x + 18, slot_w - 36)
                } else {
                    (slot_x + (slot_w - cw) / 2, slot_y, slot_x, slot_w)
                };

                // Soft paper elevation shadow (bottom-right offset)
                fill_rounded_rect(buf, (cx + 5) as f32, (cy + 6) as f32, cw as f32, ch as f32, 4.0, 224);

                let drew_cover = book
                    .cover_bytes
                    .as_deref()
                    .map(|b| draw_cover_image(buf, b, cx, cy, cw, ch))
                    .unwrap_or(false);

                if !drew_cover {
                    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 4.0, 245);
                    let lines = wrap_ui_text(font, display_title, title_sz, cw - 32, 4);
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

                // Crisp subtle hairline border around cover
                stroke_rect(buf, cx, cy, cw, ch, 1, 175);

                // Metadata below cover: clean bold title + muted author + sleek rounded progress track
                let title_y = cy + ch + (if dense { 6 } else { 8 });
                let title_lines = wrap_ui_text(font, display_title, title_sz, meta_w, max_title_lines);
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
                draw_ui_text(buf, font, &author, meta_x, author_y, author_sz, 108, Some(meta_w));

                let min_rule_y = author_y + (author_sz as i32) + 10;
                let rule_y = (slot_y + slot_h - 8).max(min_rule_y);
                fill_rounded_rect(buf, meta_x as f32, rule_y as f32, meta_w as f32, 4.0, 2.0, 228);
                let progress_frac = if book.last_chapter > 0 || book.last_page > 0 {
                    (((book.last_chapter * 10 + book.last_page) as f32) / 100.0).clamp(0.08, 1.0)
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

    let per_page = state.items_per_page().max(1);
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
}
