//! Inkwell — Native E-Ink Reader Application (CLI, Headless PNG Renderer & Interactive Simulator).

mod hardcover;
mod upload_server;

use anyhow::{anyhow, Context, Result};
use clap::Parser;
use image::GrayImage;
use inkwell_core::{
    BookEntry, DailyReadingStat, GrayBuffer, HardwareBackend, InputEvent, ReaderSettings, Rect,
    RefreshMode, DEFAULT_HEIGHT, DEFAULT_WIDTH,
};
use inkwell_epub::EpubBook;
use inkwell_hal::kindle::LibraryWatcher;
use inkwell_hal::sleep_cover::{render_cover_fullscreen, render_image_viewer, ImageViewport};
use inkwell_hal::wifi::{connect_wifi_network, query_wifi_status, WifiStatus};
use inkwell_hal::SimFrameState;
use inkwell_typeset::{paginate_chapter, render_page, FontStore, RenderedPage};
use inkwell_ui::book_detail_sheet::{
    hit_rect as book_detail_hit_rect, hit_test as book_detail_hit_test, render_book_detail_sheet,
    BookDetailAction, BookDetailView,
};
use inkwell_ui::fictionary::{
    hit_test_dismiss, render_fictionary_card, render_footnote_card, FictionaryDb, FictionaryEntry,
};
use inkwell_ui::filter_sheet::{
    hit_rect as filter_hit_rect, hit_test as filter_hit_test, render_filter_sheet, FilterKind,
    FilterOption, FilterSheetAction, FILTER_ROWS_PER_PAGE,
};
use inkwell_ui::keyboard::{
    hit_rect as keyboard_hit_rect, hit_test as keyboard_hit_test, render_keyboard, KeyboardAction,
};
use inkwell_ui::reader_hud::{
    colophon_hit_rect_ex, colophon_hit_test_ex, hit_rect as hud_hit_rect, hit_test as hud_hit_test,
    image_viewer_hud_hit_test, ref_peek_hit_test, render_book_colophon_ex, render_editorial_sleep,
    render_image_viewer_hud, render_landscape_sleep_spread, render_previously_card,
    render_reader_hud, render_ref_peek_card, ColophonAction, HudAction, ImageViewerAction,
    ReaderHudState, RefPeekAction,
};
use inkwell_ui::settings_sheet::{
    hit_rect as settings_hit_rect, hit_test as settings_hit_test, render_settings_sheet_ex,
    render_shelf_settings_sheet, shelf_settings_hit_rect, shelf_settings_hit_test, SettingsAction,
    SettingsTab,
};
use inkwell_ui::shelf::{
    clean_display_title, hit_rect as shelf_hit_rect, hit_test as shelf_hit_test, normalize_author,
    render_shelf, ShelfAction, ShelfFilter, ShelfGrid, ShelfSort, ShelfState, ShelfViewMode,
};
use inkwell_ui::stats_sheet::{
    render_stats_sheet, stats_hit_rect, stats_hit_test, DayBar, ReadingStatsView, StatsAction,
    StatsBookRow,
};
use inkwell_ui::toc_sheet::{
    hit_rect_ex as toc_hit_rect_ex, hit_test_ex as toc_hit_test_ex, notebook_hit_rect,
    notebook_hit_test, page_for_chapter, refs_hit_rect, refs_hit_test, render_notebook_sheet,
    render_refs_sheet, render_toc_sheet_ex, BookmarkRow, HighlightRow, TocAction, TocRow, TocTab,
    TOC_ROWS_PER_PAGE,
};
use inkwell_ui::wifi_sheet::{
    render_wifi_sheet, wifi_hit_rect, wifi_hit_test, WifiRow, WifiSheetAction, WIFI_ROWS_PER_PAGE,
};
use inkwell_ui::UiFont;
use log::{info, warn};
use serde::{Deserialize, Serialize};
use hardcover::{
    fetch_community_ratings_batch, generate_goodreads_csv, load_book_metadata, save_book_metadata,
    spawn_sync_hardcover_book, BookMetaEntry,
};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use upload_server::{UploadServer, WebSyncBridge};

#[derive(Parser, Debug)]
#[command(name = "inkwell", version, about = "Inkwell native e-ink EPUB reader")]
struct Cli {
    /// Open a specific .epub file directly in Reader view.
    #[arg(long)]
    book: Option<PathBuf>,

    /// Directory of .epub files to scan into the 0.74 cover shelf.
    #[arg(long)]
    library: Option<PathBuf>,

    /// Directory of user reading fonts (.ttf / .otf).
    #[arg(long)]
    fonts: Option<PathBuf>,

    /// Path to persisted reading state JSON file.
    #[arg(long)]
    state: Option<PathBuf>,

    /// Optional SQLite FTS5 Fictionary database path.
    #[arg(long)]
    fictionary: Option<PathBuf>,

    /// Headless mode: render a 1072x1448 grayscale PNG and exit.
    #[arg(long)]
    render_png: Option<PathBuf>,

    /// Chapter index (0-based) for headless --render-png mode.
    #[arg(long, default_value_t = 0)]
    chapter: usize,

    /// Page index (0-based) within the chapter for headless --render-png mode.
    #[arg(long, default_value_t = 0)]
    page: usize,

    /// Enable Dark Mode on startup / in headless --render-png mode.
    #[arg(long)]
    dark: bool,

    /// Render the Sleep Cover screen in headless --render-png mode.
    #[arg(long)]
    sleep_cover: bool,

    /// Overlay the Aa & Display bottom-sheet drawer in headless --render-png mode.
    #[arg(long)]
    show_settings: bool,

    /// Active settings tab (`type` or `display`) for headless --render-png mode.
    #[arg(long, default_value = "type")]
    settings_tab: String,

    /// Render the Library Shelf view in headless --render-png mode.
    #[arg(long)]
    show_shelf: bool,

    /// Overlay the Table of Contents drawer in headless --render-png mode.
    #[arg(long)]
    show_toc: bool,
}

fn default_secs_per_page() -> f32 {
    45.0
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct HighlightEntry {
    pub chapter_index: usize,
    pub page_index: usize,
    pub text: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub created_unix: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BookProgress {
    #[serde(default)]
    pub progress_percent: u8,
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    pub total_seconds_read: u64,
    #[serde(default)]
    pub pages_read: u32,
    #[serde(default)]
    pub finished_unix: u64,
    #[serde(default)]
    pub last_opened_unix: u64,
    #[serde(default)]
    pub my_rating: u8,
    #[serde(default)]
    pub highlights: Vec<HighlightEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    settings: ReaderSettings,
    #[serde(default)]
    book_progress: HashMap<String, (usize, usize)>,
    #[serde(default)]
    book_stats: HashMap<String, BookProgress>,
    #[serde(default)]
    last_book_path: Option<String>,
    #[serde(default)]
    book_bookmarks: HashMap<String, Vec<(usize, usize, String)>>,
    #[serde(default = "default_secs_per_page")]
    secs_per_page_ema: f32,
    #[serde(default)]
    tz_offset_secs: Option<i64>,
    #[serde(default)]
    pub daily_stats: BTreeMap<String, DailyReadingStat>,
    #[serde(default)]
    pub hardcover_token: Option<String>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            settings: ReaderSettings::default(),
            book_progress: HashMap::new(),
            book_stats: HashMap::new(),
            last_book_path: None,
            book_bookmarks: HashMap::new(),
            secs_per_page_ema: default_secs_per_page(),
            tz_offset_secs: None,
            daily_stats: BTreeMap::new(),
            hardcover_token: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedBookRecord {
    mtime_secs: u64,
    size: u64,
    entry: BookEntry,
}

fn load_persisted_state(path: &Path) -> PersistedState {
    match std::fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<PersistedState>(&text) {
            Ok(state) => {
                info!("Loaded persisted state from {}", path.display());
                state
            }
            Err(err) => {
                warn!(
                    "Failed to parse state file {} ({err}); using defaults",
                    path.display()
                );
                PersistedState::default()
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => PersistedState::default(),
        Err(err) => {
            warn!(
                "Failed to read state file {} ({err}); using defaults",
                path.display()
            );
            PersistedState::default()
        }
    }
}

fn save_persisted_state(path: &Path, state: &PersistedState) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            if let Err(err) = std::fs::create_dir_all(parent) {
                warn!(
                    "Failed to create state directory {}: {err}",
                    parent.display()
                );
                return;
            }
        }
    }
    match serde_json::to_string_pretty(state) {
        Ok(json) => {
            let tmp_path = path.with_extension("json.tmp");
            if std::fs::write(&tmp_path, &json).is_ok() {
                if std::fs::rename(&tmp_path, path).is_ok() {
                    return;
                }
                let _ = std::fs::remove_file(&tmp_path);
            }
            if let Err(err) = std::fs::write(path, json) {
                warn!("Failed to save state to {}: {err}", path.display());
            }
        }
        Err(err) => {
            warn!("Failed to serialize persisted state: {err}");
        }
    }
}

fn library_index_path_for(state_path: Option<&Path>) -> PathBuf {
    if let Some(sp) = state_path {
        if let Some(parent) = sp.parent() {
            if !parent.as_os_str().is_empty() {
                return parent.join("library_index.json");
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        PathBuf::from("/tmp/inkwell_library_index.json")
    }
    #[cfg(not(target_os = "linux"))]
    {
        std::env::temp_dir().join("inkwell_library_index.json")
    }
}

fn load_library_index(path: &Path) -> HashMap<String, CachedBookRecord> {
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_default(),
        Err(_) => HashMap::new(),
    }
}

fn save_library_index(path: &Path, index: &HashMap<String, CachedBookRecord>) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    if let Ok(json) = serde_json::to_string(index) {
        let tmp_path = path.with_extension("json.tmp");
        if std::fs::write(&tmp_path, &json).is_ok() {
            if std::fs::rename(&tmp_path, path).is_ok() {
                return;
            }
            let _ = std::fs::remove_file(&tmp_path);
        }
        let _ = std::fs::write(path, json);
    }
}

fn load_ui_font_for_family(fonts: &FontStore, family: &str) -> Option<UiFont> {
    let regular = fonts.resolve(Some(family), "", false, false)?.to_vec();
    let bold = fonts
        .resolve(Some(family), "", true, false)
        .map(|b| b.to_vec())
        .filter(|b| b != &regular);
    UiFont::from_bytes_with_bold(regular, bold)
}

const TZ_OFFSET_UNSET: i64 = i64::MIN;

/// Non-blocking background IP-geolocation timezone lookup (`ip-api.com`, ~150 bytes HTTP)
/// so traveling to a new country/timezone automatically updates the clock whenever WiFi connects.
fn spawn_tz_sync(target: Arc<AtomicI64>) {
    std::thread::spawn(move || {
        use std::io::{Read, Write};
        use std::net::{TcpStream, ToSocketAddrs};
        use std::time::Duration;

        let Ok(mut addrs) = ("ip-api.com", 80u16).to_socket_addrs() else {
            return;
        };
        let Some(addr) = addrs.next() else {
            return;
        };
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(3)) else {
            return;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(3)));
        let req = b"GET /json/?fields=status,offset HTTP/1.1\r\nHost: ip-api.com\r\nConnection: close\r\n\r\n";
        if stream.write_all(req).is_err() {
            return;
        }
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        if let Some((_, body)) = resp.split_once("\r\n\r\n") {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(body.trim()) {
                if val.get("status").and_then(|s| s.as_str()) == Some("success") {
                    if let Some(offset) = val.get("offset").and_then(|o| o.as_i64()) {
                        if (-43_200..=50_400).contains(&offset) {
                            target.store(offset, Ordering::Relaxed);
                            info!("Auto-detected local timezone UTC offset: {}s", offset);
                        }
                    }
                }
            }
        }
    });
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Convert Unix days since 1970-01-01 into `(year, month 1..=12, day 1..=31)`.
fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u32, d as u32)
}

fn date_key_from_days(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}

fn weekday_short_from_days(days: i64) -> &'static str {
    match (days + 4).rem_euclid(7) {
        0 => "Sun",
        1 => "Mon",
        2 => "Tue",
        3 => "Wed",
        4 => "Thu",
        5 => "Fri",
        _ => "Sat",
    }
}

fn local_day_number(tz_offset_secs: Option<i64>) -> i64 {
    let utc = now_unix() as i64;
    let offset = tz_offset_secs.unwrap_or(0);
    (utc + offset).div_euclid(86_400)
}

fn format_local_clock(tz_offset_secs: Option<i64>) -> String {
    if let Some(offset) = tz_offset_secs {
        let utc_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let local_secs = (utc_secs + offset).rem_euclid(86_400);
        let hh = local_secs / 3_600;
        let mm = (local_secs % 3_600) / 60;
        return format!("{:02}:{:02}", hh, mm);
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(out) = std::process::Command::new("date").arg("+%H:%M").output() {
            if out.status.success() {
                let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if s.len() == 5 && s.as_bytes()[2] == b':' {
                    return s;
                }
            }
        }
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let mins = (secs / 60) % (24 * 60);
    format!("{:02}:{:02}", mins / 60, mins % 60)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveScreen {
    Shelf,
    Reader,
}

struct ActiveBook {
    entry: BookEntry,
    epub: EpubBook,
    chapter_index: usize,
    page_index: usize,
    pages: Vec<RenderedPage>,
    /// Per-chapter `(text_chars, image_count)` for loaded chapters (`(0, 0)` when unloaded).
    chapter_stats: Vec<(usize, usize)>,
    /// Exact paginated page counts for chapters visited under the current typography/viewport settings.
    chapter_exact_pages: Vec<Option<usize>>,
}

fn compute_single_chapter_stats(ch: &inkwell_epub::Chapter) -> (usize, usize) {
    let mut chars = 0usize;
    let mut images = 0usize;
    for block in &ch.blocks {
        match block {
            inkwell_epub::Block::Heading { spans, .. }
            | inkwell_epub::Block::Paragraph { spans, .. } => {
                for sp in spans {
                    chars += sp.text.chars().count();
                }
                chars += 12; // paragraph break overhead
            }
            inkwell_epub::Block::Image { .. } => {
                images += 1;
            }
            inkwell_epub::Block::SceneBreak { .. } | inkwell_epub::Block::Rule => {
                chars += 24;
            }
        }
    }
    (chars, images)
}

fn compute_chapter_stats(epub: &EpubBook) -> Vec<(usize, usize)> {
    epub.chapters.iter().map(compute_single_chapter_stats).collect()
}

const MAX_PAGE_CACHE: usize = 5;
const READER_FULL_REFRESH_EVERY: u8 = 12;

struct PreRenderJob {
    generation: u64,
    key: (usize, usize, bool),
    page: RenderedPage,
    fonts: FontStore,
    settings: ReaderSettings,
    width: u32,
    height: u32,
    hud: ReaderHudState,
    ui_font: Option<UiFont>,
}

fn spawn_prerender_worker(
    cache: Arc<Mutex<HashMap<(usize, usize, bool), GrayBuffer>>>,
    order: Arc<Mutex<Vec<(usize, usize, bool)>>>,
    generation: Arc<AtomicU64>,
) -> Option<SyncSender<PreRenderJob>> {
    let (tx, rx) = mpsc::sync_channel::<PreRenderJob>(4);
    let spawned = std::thread::Builder::new()
        .name("inkwell-prerender".to_string())
        .spawn(move || {
            while let Ok(job) = rx.recv() {
                if job.generation != generation.load(Ordering::Acquire) {
                    continue;
                }
                let mut tmp = GrayBuffer::new(job.width, job.height, 255);
                render_page(&job.page, &job.fonts, &job.settings, &mut tmp);
                render_reader_hud(&mut tmp, &job.hud, job.ui_font.as_ref());

                if job.generation != generation.load(Ordering::Acquire) {
                    continue;
                }
                if let (Ok(mut c), Ok(mut ord)) = (cache.lock(), order.lock()) {
                    if job.generation != generation.load(Ordering::Acquire) {
                        continue;
                    }
                    if let Some(pos) = ord.iter().position(|k| *k == job.key) {
                        ord.remove(pos);
                    } else {
                        while ord.len() >= MAX_PAGE_CACHE {
                            let oldest = ord.remove(0);
                            c.remove(&oldest);
                        }
                    }
                    ord.push(job.key);
                    c.insert(job.key, tmp);
                }
            }
        });
    match spawned {
        Ok(_) => Some(tx),
        Err(err) => {
            warn!("Failed to spawn background pre-render worker: {err}");
            None
        }
    }
}

struct ImageViewerState {
    bytes: Vec<u8>,
    zoom: f32,
    pan_x: i32,
    pan_y: i32,
    rotated_90: bool,
    show_controls: bool,
    last_viewport: Option<ImageViewport>,
}

fn next_zoom_step(zoom: f32, zoom_in: bool) -> f32 {
    const STEPS: [f32; 5] = [1.0, 1.5, 2.0, 3.0, 4.0];
    if zoom_in {
        for &s in &STEPS {
            if s > zoom + 0.05 {
                return s;
            }
        }
        4.0
    } else {
        for &s in STEPS.iter().rev() {
            if s < zoom - 0.05 {
                return s;
            }
        }
        1.0
    }
}

struct AppState {
    width: u32,
    height: u32,
    screen: ActiveScreen,
    library_dir: Option<PathBuf>,
    library_index_path: PathBuf,
    library_watcher: Option<LibraryWatcher>,
    upload_server: Option<UploadServer>,
    books: Vec<BookEntry>,
    visible_books: Vec<BookEntry>,
    cover_cache: HashMap<PathBuf, Option<Vec<u8>>>,
    shelf_state: ShelfState,
    pre_filter_page: usize,
    keyboard_open: bool,
    filter_picker: Option<FilterKind>,
    filter_page: usize,
    filter_search_query: String,
    filter_options: Vec<FilterOption>,
    book_search_mode: bool,
    book_search_query: String,
    book_search_results: Vec<(usize, String)>,
    active_book: Option<ActiveBook>,
    base_fonts: FontStore,
    active_fonts: FontStore,
    font_families: Vec<String>,
    ui_font: Option<UiFont>,
    settings: ReaderSettings,
    supports_warmth: bool,
    is_charging: bool,
    wifi_enabled: bool,
    wifi_open: bool,
    wifi_status: WifiStatus,
    wifi_page: usize,
    wifi_password_target: Option<String>,
    wifi_password_input: String,
    stats_open: bool,
    cached_clock_text: String,
    cached_clock_at: Instant,
    tz_offset_atomic: Arc<AtomicI64>,
    state_path: Option<PathBuf>,
    book_metadata_path: Option<PathBuf>,
    book_metadata: HashMap<String, BookMetaEntry>,
    hardcover_token: Option<String>,
    web_bridge: Arc<Mutex<WebSyncBridge>>,
    pending_hc_ratings: Arc<Mutex<Option<HashMap<u64, f32>>>>,
    book_progress: HashMap<String, (usize, usize)>,
    book_stats: HashMap<String, BookProgress>,
    daily_stats: BTreeMap<String, DailyReadingStat>,
    book_bookmarks: HashMap<String, Vec<(usize, usize, String)>>,
    last_book_path: Option<String>,
    last_page_turn: Instant,
    last_reading_tick: Option<Instant>,
    secs_per_page_ema: f32,
    hud_visible: bool,
    hud_show_author: bool,
    jump_back_stack: Vec<(usize, usize, usize)>,
    ribbon_pos: Option<(usize, usize)>,
    scrubber_preview: Option<String>,
    show_colophon: bool,
    settings_open: bool,
    settings_tab: SettingsTab,
    show_toc: bool,
    toc_tab: TocTab,
    toc_page: usize,
    book_detail_idx: Option<usize>,
    book_detail_description: Option<String>,
    sleeping: bool,
    fictionary_db: Option<FictionaryDb>,
    active_fictionary: Option<FictionaryEntry>,
    active_footnote: Option<(String, String)>,
    ref_peek: Option<(usize, String, String, usize, usize)>,
    previously_card: Option<(String, String, String, u8, u64, u32)>,
    active_zoom_image: Option<ImageViewerState>,
    /// Speculative N±1 pre-rasterized reading pages keyed by `(chapter_index, page_index, dark_mode)`.
    page_cache: Arc<Mutex<HashMap<(usize, usize, bool), GrayBuffer>>>,
    /// Insertion/access order for bounded LRU eviction (max 5 pages).
    page_cache_order: Arc<Mutex<Vec<(usize, usize, bool)>>>,
    /// Generation counter invalidated on book/settings/dark_mode/orientation changes.
    page_cache_gen: Arc<AtomicU64>,
    /// Non-blocking channel to the Core 1 background pre-rasterizer thread.
    prerender_tx: Option<SyncSender<PreRenderJob>>,
    /// Clean base screen snapshot taken once when opening any modal overlay.
    overlay_backdrop: Option<GrayBuffer>,
    /// Bounding box of the most recently drawn overlay for partial damage-rect flushing.
    last_overlay_rect: Option<Rect>,
    /// Counter of consecutive text-only reader page turns (auto-upgrades to FullGc16 every 12).
    reader_turn_count: u8,
}

#[derive(Debug, Clone, Copy, Default)]
struct TapOutcome {
    dirty: bool,
    base_dirty: bool,
    feedback_rect: Option<Rect>,
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.upload_server = None;
        self.persist_state();
    }
}

impl AppState {
    fn current_tz_offset(&self) -> Option<i64> {
        let raw = self.tz_offset_atomic.load(Ordering::Relaxed);
        if raw == TZ_OFFSET_UNSET {
            None
        } else {
            Some(raw)
        }
    }

    fn refresh_clock_if_needed(&mut self) {
        if self.cached_clock_at.elapsed().as_secs() >= 2 {
            let next = format_local_clock(self.current_tz_offset());
            if next != self.cached_clock_text {
                self.cached_clock_text = next;
                self.invalidate_page_cache();
            }
            self.cached_clock_at = Instant::now();
        }
    }

    fn record_page_turn_timing(&mut self) {
        let elapsed = self.last_page_turn.elapsed().as_secs_f32();
        self.last_page_turn = Instant::now();
        if (3.0..=180.0).contains(&elapsed) {
            self.secs_per_page_ema =
                (self.secs_per_page_ema * 0.85 + elapsed * 0.15).clamp(8.0, 180.0);
        }
    }

    fn shelf_items_per_page(&self) -> usize {
        let (w, h) = if self.settings.landscape {
            (self.width.max(self.height), self.width.min(self.height))
        } else {
            (self.width.min(self.height), self.width.max(self.height))
        };
        self.shelf_state.items_per_page_for(w, h).max(1)
    }

    fn hydrate_book_entry(&self, entry: &mut BookEntry) {
        let key = entry.path.to_string_lossy();
        if let Some(&(ch, pg)) = self.book_progress.get(key.as_ref()) {
            entry.last_chapter = ch;
            entry.last_page = pg;
        }
        if let Some(st) = self.book_stats.get(key.as_ref()) {
            entry.progress_percent = st.progress_percent;
            entry.finished = st.finished;
            entry.total_seconds_read = st.total_seconds_read;
            entry.last_opened_unix = st.last_opened_unix;
            entry.my_rating = st.my_rating;
        }
        if let Some(stem) = entry.path.file_stem().and_then(|s| s.to_str()) {
            if let Some(meta) = self.book_metadata.get(stem) {
                if let Some(r) = meta.community_rating.filter(|&v| v > 0.0) {
                    entry.community_rating = Some(r);
                }
            }
        }
    }

    fn metadata_for_path(&self, path: &Path) -> Option<&BookMetaEntry> {
        let stem = path.file_stem().and_then(|s| s.to_str())?;
        self.book_metadata.get(stem)
    }

    fn build_goodreads_export_csv(&self) -> String {
        let tz = self.current_tz_offset().unwrap_or(0);
        let mut finished_dates = HashMap::new();
        for (path_key, st) in &self.book_stats {
            if st.finished && st.finished_unix > 0 {
                let days = (st.finished_unix as i64 + tz).div_euclid(86_400);
                finished_dates.insert(
                    path_key.clone(),
                    date_key_from_days(days).replace('-', "/"),
                );
            }
        }
        generate_goodreads_csv(&self.books, &finished_dates, &self.book_metadata)
    }

    fn build_bookmarks_markdown(&self) -> String {
        let mut md = String::from("# Inkwell Bookmarks & Reading Journal\n\n");
        let stats = self.build_reading_stats_view();
        md.push_str(&format!(
            "- **Books finished**: {}\n- **Current streak**: {} day(s)\n- **Total reading time**: {}h {}m\n\n",
            stats.books_finished,
            stats.streak_days,
            stats.total_minutes_all_time / 60,
            stats.total_minutes_all_time % 60
        ));

        let mut any_bm = false;
        let mut keys: Vec<&String> = self.book_bookmarks.keys().collect();
        keys.sort();
        for key in keys {
            let Some(list) = self.book_bookmarks.get(key) else {
                continue;
            };
            if list.is_empty() {
                continue;
            }
            any_bm = true;
            let (title, author) = self
                .books
                .iter()
                .find(|b| b.path.to_string_lossy() == key.as_str())
                .map(|b| {
                    (
                        clean_display_title(&b.title).to_string(),
                        normalize_author(&b.author),
                    )
                })
                .unwrap_or_else(|| {
                    let fallback = Path::new(key)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(key.as_str())
                        .to_string();
                    (fallback, String::new())
                });
            if author.is_empty() {
                md.push_str(&format!("## {title}\n\n"));
            } else {
                md.push_str(&format!("## {title} — *{author}*\n\n"));
            }
            for (ch, pg, label) in list {
                md.push_str(&format!("- **Ch. {} · p. {}** — {}\n", ch + 1, pg + 1, label));
            }
            md.push('\n');
        }
        if !any_bm {
            md.push_str("_No bookmarks saved yet._\n\n");
        }

        md.push_str("## Highlights\n\n");
        let mut any_hl = false;
        let mut hl_keys: Vec<&String> = self.book_stats.keys().collect();
        hl_keys.sort();
        for key in hl_keys {
            let Some(st) = self.book_stats.get(key) else {
                continue;
            };
            if st.highlights.is_empty() {
                continue;
            }
            any_hl = true;
            let (title, author) = self
                .books
                .iter()
                .find(|b| b.path.to_string_lossy() == key.as_str())
                .map(|b| {
                    (
                        clean_display_title(&b.title).to_string(),
                        normalize_author(&b.author),
                    )
                })
                .unwrap_or_else(|| {
                    let fallback = Path::new(key)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or(key.as_str())
                        .to_string();
                    (fallback, String::new())
                });
            if author.is_empty() {
                md.push_str(&format!("### {title}\n\n"));
            } else {
                md.push_str(&format!("### {title} — *{author}*\n\n"));
            }
            for hl in &st.highlights {
                md.push_str(&format!(
                    "> {}  \n> — *Ch. {} · p. {}*\n\n",
                    hl.text.trim(),
                    hl.chapter_index + 1,
                    hl.page_index + 1
                ));
                if let Some(note) = hl.note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    md.push_str(&format!("*Note:* {note}\n\n"));
                }
            }
        }
        if !any_hl {
            md.push_str("_No highlights saved yet._\n");
        }
        md
    }

    fn refresh_web_bridge(&self) {
        let csv = self.build_goodreads_export_csv();
        let md = self.build_bookmarks_markdown();
        if let Ok(mut g) = self.web_bridge.lock() {
            g.goodreads_csv = csv;
            g.bookmarks_markdown = md;
            if !g.ex_libris_updated {
                g.ex_libris_name = self.settings.ex_libris_name.clone();
            }
            if !g.token_updated {
                g.hardcover_token = self.hardcover_token.clone();
            }
        }
    }

    fn spawn_fetch_all_community_ratings(&self, token: String) {
        let mut hc_ids: Vec<u64> = self
            .book_metadata
            .values()
            .filter_map(|m| m.hc_id)
            .collect();
        hc_ids.sort_unstable();
        hc_ids.dedup();
        if hc_ids.is_empty() {
            return;
        }
        let sink = Arc::clone(&self.pending_hc_ratings);
        let _ = std::thread::Builder::new()
            .name("inkwell-hc-ratings".to_string())
            .spawn(move || {
                let ratings = fetch_community_ratings_batch(&token, &hc_ids);
                if let Ok(mut slot) = sink.lock() {
                    *slot = Some(ratings);
                }
            });
    }

    fn active_book_percent(&self) -> Option<u8> {
        let book = self.active_book.as_ref()?;
        let (starts, total_pages) = self.estimate_chapter_pages(book);
        let ch_start = starts.get(book.chapter_index).copied().unwrap_or(1);
        let page_in_book = (ch_start + book.page_index).min(total_pages.max(1));
        let pct = (((page_in_book as f32) / (total_pages.max(1) as f32)) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8;
        Some(pct)
    }

    fn record_reading_session(&mut self, count_page: bool) {
        let Some(book) = &mut self.active_book else {
            self.last_reading_tick = None;
            return;
        };
        let elapsed = self
            .last_reading_tick
            .map(|t| t.elapsed().as_secs().min(300))
            .unwrap_or(0);
        self.last_reading_tick = Some(Instant::now());

        if elapsed == 0 && !count_page {
            return;
        }

        let key = book.entry.path.to_string_lossy().into_owned();
        let now = now_unix();
        let prog = self.book_stats.entry(key).or_default();
        prog.total_seconds_read = prog.total_seconds_read.saturating_add(elapsed);
        if count_page {
            prog.pages_read = prog.pages_read.saturating_add(1);
        }
        prog.last_opened_unix = now;
        let total_secs = prog.total_seconds_read;

        book.entry.total_seconds_read = total_secs;
        book.entry.last_opened_unix = now;

        for entry in &mut self.books {
            if entry.path == book.entry.path {
                entry.total_seconds_read = total_secs;
                entry.last_opened_unix = now;
            }
        }

        let today_key = date_key_from_days(local_day_number(self.current_tz_offset()));
        let day_stat = self.daily_stats.entry(today_key).or_default();
        day_stat.seconds = day_stat.seconds.saturating_add(elapsed);
        if count_page {
            day_stat.pages = day_stat.pages.saturating_add(1);
        }

        while self.daily_stats.len() > 120 {
            if let Some(oldest) = self.daily_stats.keys().next().cloned() {
                self.daily_stats.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn build_reading_stats_view(&self) -> ReadingStatsView {
        let today_day = local_day_number(self.current_tz_offset());
        let today_key = date_key_from_days(today_day);
        let today_stat = self.daily_stats.get(&today_key).copied().unwrap_or_default();
        let today_minutes = (today_stat.seconds / 60) as u32;
        let today_pages = today_stat.pages;

        let has_activity = |day: i64| -> bool {
            let k = date_key_from_days(day);
            self.daily_stats
                .get(&k)
                .map(|s| s.seconds > 0 || s.pages > 0)
                .unwrap_or(false)
        };

        let mut streak_days = 0u32;
        let mut cursor_day = if has_activity(today_day) {
            Some(today_day)
        } else if has_activity(today_day - 1) {
            Some(today_day - 1)
        } else {
            None
        };
        while let Some(d) = cursor_day {
            if has_activity(d) {
                streak_days += 1;
                cursor_day = Some(d - 1);
            } else {
                break;
            }
        }

        let books_finished = self
            .book_stats
            .values()
            .filter(|s| s.finished)
            .count()
            .max(self.books.iter().filter(|b| b.finished).count());

        let daily_total_secs: u64 = self.daily_stats.values().map(|d| d.seconds).sum();
        let book_total_secs: u64 = self.book_stats.values().map(|b| b.total_seconds_read).sum();
        let total_minutes_all_time = daily_total_secs.max(book_total_secs) / 60;

        let daily_total_pages: u64 = self.daily_stats.values().map(|d| d.pages as u64).sum();
        let book_total_pages: u64 = self.book_stats.values().map(|b| b.pages_read as u64).sum();
        let pace_secs = if daily_total_secs >= 60 {
            daily_total_secs
        } else {
            book_total_secs
        };
        let pace_pages = if daily_total_secs >= 60 {
            daily_total_pages
        } else {
            book_total_pages
        };
        let pages_per_hour = if pace_secs >= 60 && pace_pages > 0 {
            ((pace_pages as f64) * 3600.0 / (pace_secs as f64)).round() as u32
        } else {
            0
        };

        let mut last_7_days = Vec::with_capacity(7);
        for offset in (0..7i64).rev() {
            let d = today_day - offset;
            let k = date_key_from_days(d);
            let st = self.daily_stats.get(&k).copied().unwrap_or_default();
            let label = if offset == 0 {
                "Today".to_string()
            } else {
                weekday_short_from_days(d).to_string()
            };
            last_7_days.push(DayBar {
                label,
                minutes: (st.seconds / 60) as u32,
                pages: st.pages,
            });
        }

        let mut recent: Vec<&BookEntry> = self
            .books
            .iter()
            .filter(|b| {
                b.total_seconds_read > 0
                    || b.progress_percent > 0
                    || b.finished
                    || b.last_chapter > 0
                    || b.last_page > 0
            })
            .collect();
        recent.sort_by(|a, b| {
            b.last_opened_unix
                .cmp(&a.last_opened_unix)
                .then_with(|| b.total_seconds_read.cmp(&a.total_seconds_read))
                .then_with(|| b.progress_percent.cmp(&a.progress_percent))
        });
        let recent_books: Vec<StatsBookRow> = recent
            .into_iter()
            .take(8)
            .map(|b| StatsBookRow {
                title: clean_display_title(&b.title).to_string(),
                author: normalize_author(&b.author),
                progress_percent: b.progress_percent,
                total_seconds_read: b.total_seconds_read,
                finished: b.finished,
            })
            .collect();

        ReadingStatsView {
            today_minutes,
            today_pages,
            streak_days,
            books_finished,
            total_minutes_all_time,
            pages_per_hour,
            last_7_days,
            recent_books,
        }
    }

    fn persist_state(&mut self) {
        let computed_pct = self.active_book_percent();
        if let Some(book) = &mut self.active_book {
            let key = book.entry.path.to_string_lossy().into_owned();
            let pos = (book.chapter_index, book.page_index);
            self.book_progress.insert(key.clone(), pos);
            self.last_book_path = Some(key.clone());

            let pct = if book.entry.finished {
                100
            } else {
                computed_pct.unwrap_or(book.entry.progress_percent)
            };
            let prog = self.book_stats.entry(key).or_default();
            prog.progress_percent = pct;
            if book.entry.finished {
                prog.finished = true;
            }
            if book.entry.total_seconds_read > prog.total_seconds_read {
                prog.total_seconds_read = book.entry.total_seconds_read;
            }
            if book.entry.last_opened_unix > prog.last_opened_unix {
                prog.last_opened_unix = book.entry.last_opened_unix;
            }
            let synced = prog.clone();
            book.entry.last_chapter = pos.0;
            book.entry.last_page = pos.1;
            book.entry.progress_percent = synced.progress_percent;
            book.entry.finished = synced.finished;
            book.entry.total_seconds_read = synced.total_seconds_read;
            book.entry.last_opened_unix = synced.last_opened_unix;
            book.entry.my_rating = synced.my_rating;

            for entry in &mut self.books {
                if entry.path == book.entry.path {
                    entry.last_chapter = pos.0;
                    entry.last_page = pos.1;
                    entry.progress_percent = synced.progress_percent;
                    entry.finished = synced.finished;
                    entry.total_seconds_read = synced.total_seconds_read;
                    entry.last_opened_unix = synced.last_opened_unix;
                    entry.my_rating = synced.my_rating;
                }
            }
        }
        if let Some(path) = &self.state_path {
            let persisted = PersistedState {
                settings: self.settings.clone(),
                book_progress: self.book_progress.clone(),
                book_stats: self.book_stats.clone(),
                last_book_path: self.last_book_path.clone(),
                book_bookmarks: self.book_bookmarks.clone(),
                secs_per_page_ema: self.secs_per_page_ema,
                tz_offset_secs: self.current_tz_offset(),
                daily_stats: self.daily_stats.clone(),
                hardcover_token: self.hardcover_token.clone(),
            };
            save_persisted_state(path, &persisted);
        }
    }

    fn rebuild_visible_books(&mut self) {
        let q = self.shelf_state.search_query.trim().to_ascii_lowercase();
        let mut filtered: Vec<BookEntry> = self
            .books
            .iter()
            .filter(|b| {
                let matches_filter = match &self.shelf_state.filter {
                    ShelfFilter::All => true,
                    ShelfFilter::Reading => {
                        (b.last_chapter > 0 || b.last_page > 0 || b.progress_percent > 0)
                            && !b.finished
                    }
                    ShelfFilter::Finished => b.finished,
                    ShelfFilter::Author(target) => {
                        normalize_author(&b.author).eq_ignore_ascii_case(target)
                    }
                    ShelfFilter::Series(target) => b
                        .series
                        .as_deref()
                        .map(|s| s.eq_ignore_ascii_case(target))
                        .unwrap_or(false),
                };
                if !matches_filter {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                let title_l = b.title.to_ascii_lowercase();
                let author_l = normalize_author(&b.author).to_ascii_lowercase();
                let series_l = b
                    .series
                    .as_deref()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                title_l.contains(&q) || author_l.contains(&q) || series_l.contains(&q)
            })
            .cloned()
            .collect();

        match self.shelf_state.sort {
            ShelfSort::Series => {
                filtered.sort_by(|a, b| {
                    let has_a = a.series.is_some();
                    let has_b = b.series.is_some();
                    has_b
                        .cmp(&has_a)
                        .then_with(|| {
                            a.series
                                .as_deref()
                                .unwrap_or("")
                                .to_ascii_lowercase()
                                .cmp(&b.series.as_deref().unwrap_or("").to_ascii_lowercase())
                        })
                        .then_with(|| {
                            a.series_index
                                .unwrap_or(f32::MAX)
                                .partial_cmp(&b.series_index.unwrap_or(f32::MAX))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
                });
            }
            ShelfSort::Title => {
                filtered.sort_by(|a, b| {
                    clean_display_title(&a.title)
                        .to_ascii_lowercase()
                        .cmp(&clean_display_title(&b.title).to_ascii_lowercase())
                });
            }
            ShelfSort::Author => {
                filtered.sort_by(|a, b| {
                    normalize_author(&a.author)
                        .to_ascii_lowercase()
                        .cmp(&normalize_author(&b.author).to_ascii_lowercase())
                        .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
                });
            }
            ShelfSort::Reading => {
                filtered.sort_by(|a, b| {
                    let prog_a = a.last_chapter > 0 || a.last_page > 0;
                    let prog_b = b.last_chapter > 0 || b.last_page > 0;
                    prog_b
                        .cmp(&prog_a)
                        .then_with(|| b.last_chapter.cmp(&a.last_chapter))
                        .then_with(|| b.last_page.cmp(&a.last_page))
                        .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
                });
            }
        }

        // Interactive Series Stacks: when viewing the full unfiltered shelf with stacking enabled,
        // collapse any series with >= 2 books into a single layered hardcover stack card.
        if self.settings.shelf_stack_series
            && matches!(self.shelf_state.filter, ShelfFilter::All)
            && q.is_empty()
        {
            let mut series_counts: HashMap<String, usize> = HashMap::new();
            let mut series_finished: HashMap<String, usize> = HashMap::new();
            let mut series_authors: HashMap<String, std::collections::HashSet<String>> =
                HashMap::new();
            for b in &filtered {
                if let Some(s) = b.series.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let key = s.to_ascii_lowercase();
                    *series_counts.entry(key.clone()).or_insert(0) += 1;
                    if b.finished {
                        *series_finished.entry(key.clone()).or_insert(0) += 1;
                    }
                    let norm_a = normalize_author(&b.author).trim().to_ascii_lowercase();
                    if !norm_a.is_empty() && norm_a != "unknown author" {
                        series_authors.entry(key).or_default().insert(norm_a);
                    }
                }
            }
            let mut stacked: Vec<BookEntry> = Vec::with_capacity(filtered.len());
            let mut seen_series: HashMap<String, usize> = HashMap::new();
            for mut b in filtered {
                b.stack_count = 0;
                b.stack_finished_count = 0;
                b.is_up_next = false;
                if let Some(s) = b.series.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    let key = s.to_ascii_lowercase();
                    let count = series_counts.get(&key).copied().unwrap_or(1);
                    if count >= 2 {
                        let finished_count = series_finished.get(&key).copied().unwrap_or(0);
                        let multi_author = series_authors
                            .get(&key)
                            .map_or(false, |authors| authors.len() >= 2);
                        if let Some(&idx) = seen_series.get(&key) {
                            let existing = &mut stacked[idx];
                            let b_rank = (
                                b.last_opened_unix,
                                b.progress_percent,
                                b.last_chapter,
                                b.last_page,
                            );
                            let existing_rank = (
                                existing.last_opened_unix,
                                existing.progress_percent,
                                existing.last_chapter,
                                existing.last_page,
                            );
                            if b_rank > existing_rank {
                                let stack_count = existing.stack_count;
                                *existing = b;
                                existing.stack_count = stack_count;
                                existing.stack_finished_count = finished_count;
                                if multi_author {
                                    existing.author = "Various Authors".to_string();
                                }
                            }
                        } else {
                            b.stack_count = count;
                            b.stack_finished_count = finished_count;
                            if multi_author {
                                b.author = "Various Authors".to_string();
                            }
                            let idx = stacked.len();
                            seen_series.insert(key, idx);
                            stacked.push(b);
                        }
                        continue;
                    }
                }
                stacked.push(b);
            }
            if matches!(self.shelf_state.sort, ShelfSort::Author) {
                stacked.sort_by(|a, b| {
                    normalize_author(&a.author)
                        .to_ascii_lowercase()
                        .cmp(&normalize_author(&b.author).to_ascii_lowercase())
                        .then_with(|| {
                            a.series
                                .as_deref()
                                .unwrap_or_else(|| clean_display_title(&a.title))
                                .to_ascii_lowercase()
                                .cmp(
                                    &b.series
                                        .as_deref()
                                        .unwrap_or_else(|| clean_display_title(&b.title))
                                        .to_ascii_lowercase(),
                                )
                        })
                });
            }
            filtered = stacked;
        } else {
            for b in &mut filtered {
                b.stack_count = 0;
                b.stack_finished_count = 0;
                b.is_up_next = false;
            }
            if matches!(self.shelf_state.filter, ShelfFilter::Series(_)) && !filtered.is_empty() {
                let mut order: Vec<usize> = (0..filtered.len()).collect();
                order.sort_by(|&ia, &ib| {
                    let a = &filtered[ia];
                    let b = &filtered[ib];
                    a.series_index
                        .unwrap_or(f32::MAX)
                        .partial_cmp(&b.series_index.unwrap_or(f32::MAX))
                        .unwrap_or(std::cmp::Ordering::Equal)
                        .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
                });
                let highest_active_pos = order.iter().rposition(|&i| {
                    let b = &filtered[i];
                    b.finished || b.progress_percent > 0 || b.last_chapter > 0 || b.last_page > 0
                });
                if let Some(pos) = highest_active_pos {
                    if let Some(&up_next_idx) = order[pos + 1..].iter().find(|&&i| {
                        let b = &filtered[i];
                        !b.finished && b.progress_percent == 0
                    }) {
                        filtered[up_next_idx].is_up_next = true;
                    }
                }
            }
        }

        let per_page = self.shelf_items_per_page();
        let total_pages = filtered.len().div_ceil(per_page).max(1);
        if self.shelf_state.page >= total_pages {
            self.shelf_state.page = 0;
        }
        self.visible_books = filtered;
        self.sync_shelf_hero_state();
        self.ensure_visible_covers();
    }

    fn sync_shelf_hero_state(&mut self) {
        self.shelf_state.show_hero = self.settings.shelf_show_hero;
        if !self.settings.shelf_show_hero
            || !matches!(self.shelf_state.filter, ShelfFilter::All)
            || !self.shelf_state.search_query.trim().is_empty()
        {
            self.shelf_state.hero_book_index = None;
            self.shelf_state.hero_chapter_label = None;
            self.shelf_state.hero_est_minutes = None;
            return;
        }
        let best = self
            .last_book_path
            .as_deref()
            .and_then(|lp| {
                let target_path = Path::new(lp);
                // 1) Exact book match in visible_books
                if let Some(hit) = self
                    .visible_books
                    .iter()
                    .enumerate()
                    .find(|(_, b)| b.path == target_path && !b.finished)
                {
                    return Some(hit);
                }
                // 2) If that book is folded inside a Series Stack, match its stack
                let target_series = self
                    .books
                    .iter()
                    .find(|b| b.path == target_path && !b.finished)
                    .and_then(|b| b.series.as_deref());
                if let Some(series) = target_series {
                    return self.visible_books.iter().enumerate().find(|(_, b)| {
                        b.stack_count >= 2 && b.series.as_deref() == Some(series)
                    });
                }
                None
            })
            .or_else(|| {
                self.visible_books
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| {
                        !b.finished && (b.progress_percent > 0 || b.last_opened_unix > 0)
                    })
                    .max_by_key(|(_, b)| (b.last_opened_unix, b.progress_percent))
            });
        if let Some(last) = self.last_read_entry() {
            if let Some((idx, _)) = best {
                self.shelf_state.hero_book_index = Some(idx);
            } else {
                self.shelf_state.hero_book_index = (!self.visible_books.is_empty()).then_some(0);
            }
            self.shelf_state.hero_chapter_label = Some(format!("Ch. {}", last.last_chapter + 1));
            self.shelf_state.hero_est_minutes = None;
        } else if let Some((idx, b)) = best {
            self.shelf_state.hero_book_index = Some(idx);
            self.shelf_state.hero_chapter_label = Some(format!("Ch. {}", b.last_chapter + 1));
            self.shelf_state.hero_est_minutes = None;
        } else {
            self.shelf_state.hero_book_index = None;
            self.shelf_state.hero_chapter_label = None;
            self.shelf_state.hero_est_minutes = None;
        }
    }

    fn ensure_visible_covers(&mut self) {
        if self.visible_books.is_empty() {
            return;
        }
        let per_page = self.shelf_items_per_page();
        let total_pages = self.visible_books.len().div_ceil(per_page).max(1);
        let page = self.shelf_state.page.min(total_pages - 1);
        let start = page * per_page;
        let end = (start + per_page).min(self.visible_books.len());

        // Cap cover cache to ~48 covers to keep Kindle RAM usage low.
        if self.cover_cache.len() > 48 {
            self.cover_cache.clear();
        }

        for book in &mut self.visible_books[start..end] {
            if book.cover_bytes.is_none() {
                let bytes = self
                    .cover_cache
                    .entry(book.path.clone())
                    .or_insert_with(|| EpubBook::load_cover(&book.path))
                    .clone();
                book.cover_bytes = bytes;
            }
        }

        // Ensure the Currently Reading Hero banner book always has its cover loaded.
        if let Some(hero_idx) = self.shelf_state.hero_book_index {
            if let Some(book) = self.visible_books.get_mut(hero_idx) {
                if book.cover_bytes.is_none() {
                    let bytes = self
                        .cover_cache
                        .entry(book.path.clone())
                        .or_insert_with(|| EpubBook::load_cover(&book.path))
                        .clone();
                    book.cover_bytes = bytes;
                }
            }
        }

        // Ensure the open Book Jacket sheet always has its cover cached.
        if let Some(lib_idx) = self.book_detail_idx {
            if let Some(book) = self.books.get(lib_idx) {
                self.cover_cache
                    .entry(book.path.clone())
                    .or_insert_with(|| EpubBook::load_cover(&book.path));
            }
        }

        // Also ensure the Last-Read book's cover is cached for the bottom-center quick-resume pill.
        if let Some(last_path) = self.last_book_path.as_deref() {
            let p = PathBuf::from(last_path);
            if p.is_file() {
                self.cover_cache
                    .entry(p.clone())
                    .or_insert_with(|| EpubBook::load_cover(&p));
            }
        }
    }

    fn last_read_entry(&self) -> Option<BookEntry> {
        if let Some(active) = &self.active_book {
            let mut e = active.entry.clone();
            e.last_chapter = active.chapter_index;
            e.last_page = active.page_index;
            if e.cover_bytes.is_none() {
                e.cover_bytes = active.epub.cover.clone();
            }
            return Some(e);
        }
        let last_path = self.last_book_path.as_deref()?;
        let p = Path::new(last_path);
        if let Some(found) = self.books.iter().find(|b| b.path == p) {
            let mut e = found.clone();
            if e.cover_bytes.is_none() {
                e.cover_bytes = self.cover_cache.get(&e.path).cloned().flatten();
            }
            return Some(e);
        }
        None
    }

    fn resume_last_book(&mut self, hw: Option<&mut dyn HardwareBackend>) {
        if self.active_book.is_some() {
            self.screen = ActiveScreen::Reader;
            self.hud_visible = false;
            self.last_page_turn = Instant::now();
            self.last_reading_tick = Some(Instant::now());
            return;
        }
        if let Some(entry) = self.last_read_entry() {
            if let Err(err) = self.open_book_entry(entry, hw) {
                warn!("Failed to resume last book: {err}");
            }
        }
    }

    fn build_filter_options(&self, kind: FilterKind, query: &str) -> Vec<FilterOption> {
        let q = query.trim().to_ascii_lowercase();
        let mut counts: HashMap<String, (String, usize)> = HashMap::new();
        for b in &self.books {
            let label = match kind {
                FilterKind::Author => normalize_author(&b.author),
                FilterKind::Series => match &b.series {
                    Some(s) if !s.trim().is_empty() => s.trim().to_string(),
                    _ => continue,
                },
            };
            let key = label.to_ascii_lowercase();
            if !q.is_empty() && !key.contains(&q) {
                continue;
            }
            let entry = counts.entry(key).or_insert((label, 0));
            entry.1 += 1;
        }
        let mut opts: Vec<FilterOption> = counts
            .into_values()
            .map(|(label, count)| FilterOption { label, count })
            .collect();
        opts.sort_by(|a, b| a.label.to_ascii_lowercase().cmp(&b.label.to_ascii_lowercase()));
        opts
    }

    fn rescan_library(&mut self) {
        if let Some(dir) = self.library_dir.clone() {
            let mut scanned = scan_library_cached(&dir, &self.library_index_path);
            for entry in &mut scanned {
                self.hydrate_book_entry(entry);
            }
            info!("Rescanned {} EPUB books from {}", scanned.len(), dir.display());
            self.books = scanned;
            self.cover_cache.clear();
            self.rebuild_visible_books();
        }
    }

    fn open_book_by_index(&mut self, idx: usize, hw: Option<&mut dyn HardwareBackend>) {
        if let Some(entry) = self.visible_books.get(idx).cloned() {
            if let Err(err) = self.open_book_entry(entry, hw) {
                warn!("Failed to open book at index {idx}: {err}");
            }
        }
    }

    fn open_book_entry(
        &mut self,
        mut entry: BookEntry,
        mut hw: Option<&mut dyn HardwareBackend>,
    ) -> Result<()> {
        info!("Opening EPUB lazily: {}", entry.path.display());
        if let Some(ref mut h) = hw {
            h.set_cpu_boost(true);
        }
        let mut epub = match EpubBook::open_lazy(&entry.path) {
            Ok(book) => book,
            Err(err) => {
                if let Some(ref mut h) = hw {
                    h.set_cpu_boost(false);
                }
                return Err(err);
            }
        };
        let key = entry.path.to_string_lossy().into_owned();
        if let Some(&(saved_ch, saved_pg)) = self.book_progress.get(&key) {
            if entry.last_chapter == 0 && entry.last_page == 0 {
                entry.last_chapter = saved_ch;
                entry.last_page = saved_pg;
            }
        }
        let now = now_unix();
        let community_rating = self
            .metadata_for_path(&entry.path)
            .and_then(|m| m.community_rating);
        let sync_hc_id = self.metadata_for_path(&entry.path).and_then(|m| m.hc_id);
        let (prev_opened, prev_progress_pct, prev_total_secs) = {
            let st = self.book_stats.entry(key).or_default();
            let prev = st.last_opened_unix;
            st.last_opened_unix = now;
            entry.progress_percent = st.progress_percent;
            entry.finished = st.finished;
            entry.total_seconds_read = st.total_seconds_read;
            entry.last_opened_unix = now;
            entry.my_rating = st.my_rating;
            if let Some(r) = community_rating.filter(|&v| v > 0.0) {
                entry.community_rating = Some(r);
            }
            (prev, st.progress_percent, st.total_seconds_read)
        };
        let mut fonts = self.base_fonts.clone();
        fonts.register_embedded(&epub.embedded_fonts);
        self.active_fonts = fonts;
        self.font_families = self.active_fonts.available_families();

        if !self.font_families.is_empty()
            && !self
                .font_families
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&self.settings.font_family))
        {
            self.settings.font_family = self.font_families[0].clone();
        }

        let ch_idx = entry.last_chapter.min(epub.chapters.len().saturating_sub(1));
        let _ = epub.ensure_chapter_loaded(ch_idx);
        let pages = if let Some(ch) = epub.chapters.get(ch_idx) {
            paginate_chapter(
                ch,
                ch_idx,
                &self.active_fonts,
                &self.settings,
                self.width,
                self.height,
                &epub.language,
            )
        } else {
            Vec::new()
        };
        if let Some(ref mut h) = hw {
            h.set_cpu_boost(false);
        }

        let pg_idx = entry.last_page.min(pages.len().saturating_sub(1));
        let chapter_stats = compute_chapter_stats(&epub);
        let mut chapter_exact_pages = vec![None; epub.chapters.len()];
        if let Some(slot) = chapter_exact_pages.get_mut(ch_idx) {
            *slot = Some(pages.len().max(1));
        }

        let previously_card = if (entry.last_chapter > 0 || entry.last_page > 0)
            && prev_opened > 0
            && now.saturating_sub(prev_opened) >= 3 * 86400
        {
            let days_ago = now.saturating_sub(prev_opened) / 86400;
            let book_title = clean_display_title(&epub.title).to_string();
            let ch_title = epub
                .chapters
                .get(ch_idx)
                .map(|c| c.title.trim())
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("Chapter {}", ch_idx + 1));
            let snippet = epub
                .chapters
                .get(ch_idx)
                .and_then(|ch| {
                    let mut raw = String::new();
                    for block in &ch.blocks {
                        if let inkwell_epub::Block::Paragraph { spans, .. } = block {
                            for sp in spans {
                                raw.push_str(&sp.text);
                            }
                            raw.push(' ');
                            if raw.chars().count() >= 220 {
                                break;
                            }
                        }
                    }
                    let collapsed: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
                    if collapsed.is_empty() {
                        None
                    } else if collapsed.chars().count() <= 180 {
                        Some(collapsed)
                    } else {
                        let cut: String = collapsed.chars().take(179).collect();
                        let cut = cut
                            .rfind(' ')
                            .map(|i| &cut[..i])
                            .unwrap_or(cut.as_str())
                            .trim_end();
                        Some(format!("{cut}…"))
                    }
                })
                .unwrap_or_default();
            let time_read_mins = (prev_total_secs / 60) as u32;
            Some((
                book_title,
                ch_title,
                snippet,
                prev_progress_pct,
                days_ago,
                time_read_mins,
            ))
        } else {
            None
        };

        self.active_book = Some(ActiveBook {
            entry,
            epub,
            chapter_index: ch_idx,
            page_index: pg_idx,
            pages,
            chapter_stats,
            chapter_exact_pages,
        });
        self.screen = ActiveScreen::Reader;
        self.hud_visible = false;
        self.hud_show_author = false;
        self.show_colophon = false;
        self.settings_open = false;
        self.show_toc = false;
        self.toc_tab = TocTab::Chapters;
        self.toc_page = 0;
        self.ribbon_pos = None;
        self.book_detail_idx = None;
        self.book_detail_description = None;
        self.book_search_mode = false;
        self.active_fictionary = None;
        self.active_footnote = None;
        self.ref_peek = None;
        self.previously_card = previously_card;
        self.active_zoom_image = None;
        self.last_page_turn = Instant::now();
        self.last_reading_tick = Some(Instant::now());
        self.invalidate_page_cache();
        self.overlay_backdrop = None;
        self.last_overlay_rect = None;
        self.reader_turn_count = 0;
        self.persist_state();
        if let (Some(token), Some(hc_id)) = (self.hardcover_token.clone(), sync_hc_id) {
            if self.wifi_enabled {
                spawn_sync_hardcover_book(token, hc_id, 2, None);
            }
        }
        Ok(())
    }

    fn estimate_chapter_pages(&self, book: &ActiveBook) -> (Vec<usize>, usize) {
        let ch_count = book.epub.chapters.len().max(1);
        let pages_in_cur = book.pages.len().max(1);
        let content_w = (self.width.saturating_sub(2 * self.settings.margin_x)).max(120) as f32;
        let content_h = (self.height.saturating_sub(2 * self.settings.margin_y)).max(120) as f32;
        let font_px = self.settings.font_size_px.max(12.0);
        let line_h = font_px * self.settings.line_height.max(1.0);
        let est_lines = (content_h / line_h).max(4.0);
        let est_chars_per_line = (content_w / (font_px * 0.48)).max(12.0);
        let mut chars_per_page = (est_lines * est_chars_per_line * 0.88).max(160.0);

        let mut measured_chars = 0usize;
        let mut measured_pages = 0usize;
        for (idx, exact_opt) in book.chapter_exact_pages.iter().enumerate() {
            if let Some(exact_pgs) = exact_opt {
                if *exact_pgs >= 3 {
                    if let Some(&(ch_chars, _)) = book.chapter_stats.get(idx) {
                        if ch_chars >= 1200 {
                            measured_chars += ch_chars;
                            measured_pages += *exact_pgs;
                        }
                    }
                }
            }
        }
        if measured_pages >= 3 {
            let measured_cpp = (measured_chars as f32 / measured_pages as f32).clamp(160.0, 5000.0);
            chars_per_page = measured_cpp * 0.75 + chars_per_page * 0.25;
        }

        let mut starts = Vec::with_capacity(ch_count);
        let mut total = 0usize;
        for idx in 0..ch_count {
            starts.push(total + 1);
            let ch_pages = if idx == book.chapter_index {
                pages_in_cur
            } else if let Some(Some(exact)) = book.chapter_exact_pages.get(idx) {
                (*exact).max(1)
            } else if let Some(&(ch_chars, ch_imgs)) = book.chapter_stats.get(idx) {
                if ch_chars == 0 && ch_imgs == 0 {
                    let est_chars = book
                        .epub
                        .chapter_byte_lens
                        .get(idx)
                        .map(|&bytes| ((bytes as f32) * 0.52) as usize)
                        .unwrap_or(0);
                    if est_chars == 0 {
                        1
                    } else {
                        ((est_chars as f32) / chars_per_page).ceil().max(1.0) as usize
                    }
                } else {
                    let text_pgs = if ch_chars == 0 {
                        0
                    } else {
                        ((ch_chars as f32) / chars_per_page).ceil() as usize
                    };
                    (text_pgs + ch_imgs).max(1)
                }
            } else {
                1
            };
            total += ch_pages;
        }
        (starts, total.max(1))
    }

    fn toc_rows(&self) -> Vec<TocRow> {
        let Some(book) = &self.active_book else {
            return Vec::new();
        };
        let (starts, _) = self.estimate_chapter_pages(book);
        if !book.epub.toc.is_empty() {
            return book
                .epub
                .toc
                .iter()
                .map(|item| TocRow {
                    label: item.label.clone(),
                    chapter_index: item.chapter_index,
                    start_page: starts.get(item.chapter_index).copied().unwrap_or(1),
                })
                .collect();
        }
        let rows: Vec<TocRow> = book
            .epub
            .chapters
            .iter()
            .enumerate()
            .filter(|(_, ch)| !ch.title.trim().is_empty())
            .map(|(i, ch)| TocRow {
                label: ch.title.clone(),
                chapter_index: i,
                start_page: starts.get(i).copied().unwrap_or(1),
            })
            .collect();
        if !rows.is_empty() {
            return rows;
        }
        book.epub
            .chapters
            .iter()
            .enumerate()
            .map(|(i, _)| TocRow {
                label: format!("Chapter {}", i + 1),
                chapter_index: i,
                start_page: starts.get(i).copied().unwrap_or(1),
            })
            .collect()
    }

    fn ref_rows(&self) -> Vec<TocRow> {
        const KEYWORDS: &[&str] = &[
            "map",
            "timeline",
            "chronolog",
            "dramatis personae",
            "appendix",
            "glossary",
            "cast of characters",
        ];
        let is_ref_label = |label: &str| -> bool {
            let lower = label.to_ascii_lowercase();
            KEYWORDS.iter().any(|kw| lower.contains(kw))
        };

        let mut seen = std::collections::HashSet::new();
        let mut refs = Vec::new();
        for row in self.toc_rows() {
            if is_ref_label(&row.label) && seen.insert(row.chapter_index) {
                refs.push(row);
            }
        }
        if let Some(book) = &self.active_book {
            let (starts, _) = self.estimate_chapter_pages(book);
            for (idx, ch) in book.epub.chapters.iter().enumerate() {
                if !ch.title.trim().is_empty() && is_ref_label(&ch.title) && seen.insert(idx) {
                    refs.push(TocRow {
                        label: ch.title.clone(),
                        chapter_index: idx,
                        start_page: starts.get(idx).copied().unwrap_or(1),
                    });
                }
            }
        }
        refs.sort_by_key(|r| r.chapter_index);
        refs
    }

    fn first_paragraph_snippet(book: &ActiveBook, chapter_index: usize) -> Option<String> {
        let ch = book.epub.chapters.get(chapter_index)?;
        let mut raw = String::new();
        for block in &ch.blocks {
            if let inkwell_epub::Block::Paragraph { spans, .. } = block {
                let mut para = String::new();
                for sp in spans {
                    para.push_str(&sp.text);
                }
                let collapsed: String = para.split_whitespace().collect::<Vec<_>>().join(" ");
                if !collapsed.is_empty() {
                    raw = collapsed;
                    break;
                }
            }
        }
        if raw.is_empty() {
            return None;
        }
        let max_chars = 95usize;
        if raw.chars().count() <= max_chars {
            Some(raw)
        } else {
            let truncated: String = raw.chars().take(max_chars.saturating_sub(1)).collect();
            Some(format!("{}…", truncated.trim_end()))
        }
    }

    fn next_book_in_series(&self, cur: &BookEntry) -> Option<BookEntry> {
        let cur_series = cur.series.as_deref()?.trim();
        if cur_series.is_empty() {
            return None;
        }
        let mut peers: Vec<&BookEntry> = self
            .books
            .iter()
            .filter(|b| {
                b.series
                    .as_deref()
                    .map(str::trim)
                    .map(|s| s.eq_ignore_ascii_case(cur_series))
                    .unwrap_or(false)
            })
            .collect();
        peers.sort_by(|a, b| {
            a.series_index
                .unwrap_or(f32::MAX)
                .partial_cmp(&b.series_index.unwrap_or(f32::MAX))
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
        });

        let found = if let Some(cur_idx) = cur.series_index {
            peers
                .iter()
                .find(|b| b.path != cur.path && b.series_index.map(|i| i > cur_idx).unwrap_or(false))
                .copied()
        } else {
            peers
                .iter()
                .position(|b| b.path == cur.path)
                .and_then(|pos| peers.get(pos + 1).copied())
        };
        found.cloned()
    }

    fn current_bookmark_rows(&self) -> Vec<BookmarkRow> {
        let Some(book) = &self.active_book else {
            return Vec::new();
        };
        let key = book.entry.path.to_string_lossy();
        self.book_bookmarks
            .get(key.as_ref())
            .map(|list| {
                list.iter()
                    .map(|(ch, pg, label)| BookmarkRow {
                        chapter_index: *ch,
                        page_index: *pg,
                        label: label.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn current_highlight_rows(&self) -> Vec<HighlightRow> {
        let Some(book) = &self.active_book else {
            return Vec::new();
        };
        let key = book.entry.path.to_string_lossy();
        self.book_stats
            .get(key.as_ref())
            .map(|st| {
                st.highlights
                    .iter()
                    .map(|h| HighlightRow {
                        chapter_index: h.chapter_index,
                        page_index: h.page_index,
                        text: h.text.clone(),
                        note: h.note.clone(),
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn current_page_highlight_excerpt(&self) -> Option<String> {
        let book = self.active_book.as_ref()?;
        let ch = book.epub.chapters.get(book.chapter_index)?;
        let mut all_text = String::new();
        for block in &ch.blocks {
            match block {
                inkwell_epub::Block::Paragraph { spans, .. }
                | inkwell_epub::Block::Heading { spans, .. } => {
                    let mut para = String::new();
                    for sp in spans {
                        para.push_str(&sp.text);
                    }
                    let collapsed: String = para.split_whitespace().collect::<Vec<_>>().join(" ");
                    if !collapsed.is_empty() {
                        if !all_text.is_empty() {
                            all_text.push(' ');
                        }
                        all_text.push_str(&collapsed);
                    }
                }
                _ => {}
            }
        }
        let chars: Vec<char> = all_text.chars().collect();
        if chars.is_empty() {
            return None;
        }
        let total_pages = book.pages.len().max(1);
        let approx_start = (book.page_index * chars.len()) / total_pages;
        // Snap forward slightly to a word boundary if in the middle of a word.
        let mut start = approx_start.min(chars.len().saturating_sub(1));
        if start > 0 && !chars[start - 1].is_whitespace() {
            if let Some(ws) = chars[start..].iter().position(|c| c.is_whitespace()) {
                start = (start + ws + 1).min(chars.len().saturating_sub(1));
            }
        }
        let max_len = 160usize;
        let end = (start + max_len).min(chars.len());
        let slice: String = chars[start..end].iter().collect();
        if end < chars.len() {
            let trimmed = slice
                .rfind(' ')
                .map(|i| &slice[..i])
                .unwrap_or(slice.as_str())
                .trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(format!("{trimmed}…"))
            }
        } else {
            let trimmed = slice.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
    }

    fn is_page_bookmarked(&self, chapter_index: usize, page_index: usize) -> bool {
        let Some(book) = &self.active_book else {
            return false;
        };
        let key = book.entry.path.to_string_lossy();
        self.book_bookmarks
            .get(key.as_ref())
            .map(|list| {
                list.iter()
                    .any(|(ch, pg, _)| *ch == chapter_index && *pg == page_index)
            })
            .unwrap_or(false)
    }

    fn toggle_current_bookmark(&mut self) {
        let Some(book) = &self.active_book else {
            return;
        };
        let key = book.entry.path.to_string_lossy().into_owned();
        let ch = book.chapter_index;
        let pg = book.page_index;
        let ch_title = book
            .epub
            .chapters
            .get(ch)
            .map(|c| c.title.trim())
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("Chapter {}", ch + 1));

        let list = self.book_bookmarks.entry(key).or_default();
        if let Some(pos) = list.iter().position(|(c, p, _)| *c == ch && *p == pg) {
            list.remove(pos);
        } else {
            list.push((ch, pg, format!("{ch_title} · p.{}", pg + 1)));
            list.sort_by_key(|(c, p, _)| (*c, *p));
        }
        self.invalidate_page_cache();
        self.persist_state();
    }

    fn repaginate_current_chapter(
        &mut self,
        keep_fraction: bool,
        mut hw: Option<&mut dyn HardwareBackend>,
    ) {
        self.invalidate_page_cache();
        self.overlay_backdrop = None;
        let Some(book) = &mut self.active_book else {
            return;
        };
        let old_pages = book.pages.len().max(1);
        let frac = (book.page_index as f32) / (old_pages as f32);
        let ch_idx = book.chapter_index;
        if let Some(ref mut h) = hw {
            h.set_cpu_boost(true);
        }
        let _ = book.epub.ensure_chapter_loaded(ch_idx);
        if let Some(ch) = book.epub.chapters.get(ch_idx) {
            if let Some(stat) = book.chapter_stats.get_mut(ch_idx) {
                *stat = compute_single_chapter_stats(ch);
            }
            book.pages = paginate_chapter(
                ch,
                ch_idx,
                &self.active_fonts,
                &self.settings,
                self.width,
                self.height,
                &book.epub.language,
            );
            if keep_fraction {
                let new_pages = book.pages.len().max(1);
                book.page_index = ((frac * new_pages as f32).floor() as usize)
                    .min(book.pages.len().saturating_sub(1));
            } else {
                book.page_index = book.page_index.min(book.pages.len().saturating_sub(1));
            }
            book.chapter_exact_pages.fill(None);
            if let Some(slot) = book.chapter_exact_pages.get_mut(ch_idx) {
                *slot = Some(book.pages.len().max(1));
            }
        }
        if let Some(ref mut h) = hw {
            h.set_cpu_boost(false);
        }
    }

    fn goto_chapter(
        &mut self,
        chapter_index: usize,
        go_to_last_page: bool,
        mut hw: Option<&mut dyn HardwareBackend>,
    ) {
        let Some(book) = &mut self.active_book else {
            return;
        };
        if chapter_index >= book.epub.chapters.len() {
            return;
        }
        if let Some(ref mut h) = hw {
            h.set_cpu_boost(true);
        }
        let _ = book.epub.ensure_chapter_loaded(chapter_index);
        book.chapter_index = chapter_index;
        let ch = &book.epub.chapters[chapter_index];
        if let Some(stat) = book.chapter_stats.get_mut(chapter_index) {
            *stat = compute_single_chapter_stats(ch);
        }
        book.pages = paginate_chapter(
            ch,
            chapter_index,
            &self.active_fonts,
            &self.settings,
            self.width,
            self.height,
            &book.epub.language,
        );
        if let Some(ref mut h) = hw {
            h.set_cpu_boost(false);
        }
        if let Some(slot) = book.chapter_exact_pages.get_mut(chapter_index) {
            *slot = Some(book.pages.len().max(1));
        }
        book.page_index = if go_to_last_page {
            book.pages.len().saturating_sub(1)
        } else {
            0
        };
        self.last_page_turn = Instant::now();
        self.persist_state();
    }

    fn next_page(&mut self, hw: Option<&mut dyn HardwareBackend>) {
        if self.show_colophon {
            return;
        }
        self.record_page_turn_timing();
        self.record_reading_session(true);
        let mut advanced_in_chapter = false;
        let mut next_ch = None;
        let mut reached_end = false;
        if let Some(book) = &mut self.active_book {
            if book.page_index + 1 < book.pages.len() {
                book.page_index += 1;
                advanced_in_chapter = true;
            } else if book.chapter_index + 1 < book.epub.chapters.len() {
                next_ch = Some(book.chapter_index + 1);
            } else {
                reached_end = true;
            }
        }
        if let Some(ch) = next_ch {
            self.goto_chapter(ch, false, hw);
        } else if advanced_in_chapter {
            self.persist_state();
        } else if reached_end {
            self.show_colophon = true;
            let mut sync_args = None;
            if let Some(book) = &mut self.active_book {
                let key = book.entry.path.to_string_lossy().into_owned();
                let now = now_unix();
                let prog = self.book_stats.entry(key).or_default();
                prog.finished = true;
                prog.progress_percent = 100;
                if prog.finished_unix == 0 {
                    prog.finished_unix = now;
                }
                prog.last_opened_unix = now;
                book.entry.finished = true;
                book.entry.progress_percent = 100;
                book.entry.last_opened_unix = now;
                let existing_rating = if prog.my_rating > 0 {
                    Some(prog.my_rating)
                } else {
                    None
                };
                if let Some(hc_id) = book
                    .entry
                    .path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .and_then(|st| self.book_metadata.get(st))
                    .and_then(|m| m.hc_id)
                {
                    sync_args = Some((hc_id, existing_rating));
                }
            }
            self.persist_state();
            self.refresh_web_bridge();
            if let (Some(token), Some((hc_id, existing_rating))) =
                (self.hardcover_token.clone(), sync_args)
            {
                if self.wifi_enabled {
                    spawn_sync_hardcover_book(token, hc_id, 3, existing_rating);
                }
            }
        }
    }

    fn prev_page(&mut self, hw: Option<&mut dyn HardwareBackend>) {
        if self.show_colophon {
            self.show_colophon = false;
            return;
        }
        self.last_page_turn = Instant::now();
        self.record_reading_session(true);
        let mut moved_in_chapter = false;
        let mut prev_ch = None;
        if let Some(book) = &mut self.active_book {
            if book.page_index > 0 {
                book.page_index -= 1;
                moved_in_chapter = true;
            } else if book.chapter_index > 0 {
                prev_ch = Some(book.chapter_index - 1);
            }
        }
        if let Some(ch) = prev_ch {
            self.goto_chapter(ch, true, hw);
        } else if moved_in_chapter {
            self.persist_state();
        }
    }

    fn cycle_ui_font(&mut self, delta: isize) {
        let families = self.base_fonts.available_families();
        if families.is_empty() {
            return;
        }
        let cur_idx = self
            .settings
            .ui_font_family
            .as_deref()
            .and_then(|cur| families.iter().position(|f| f.eq_ignore_ascii_case(cur)))
            .unwrap_or(0);
        let len = families.len() as isize;
        let next_idx = (cur_idx as isize + delta).rem_euclid(len) as usize;
        let chosen = families[next_idx].clone();
        if let Some(loaded) = load_ui_font_for_family(&self.base_fonts, &chosen) {
            self.ui_font = Some(loaded);
            self.settings.ui_font_family = Some(chosen);
        }
    }

    fn cycle_font(&mut self, delta: isize, hw: Option<&mut dyn HardwareBackend>) {
        if self.font_families.is_empty() {
            return;
        }
        let cur = self
            .font_families
            .iter()
            .position(|f| f.eq_ignore_ascii_case(&self.settings.font_family))
            .unwrap_or(0);
        let len = self.font_families.len() as isize;
        let next = ((cur as isize + delta).rem_euclid(len)) as usize;
        self.settings.font_family = self.font_families[next].clone();
        self.repaginate_current_chapter(true, hw);
    }

    fn invalidate_page_cache(&mut self) {
        self.page_cache_gen.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut c) = self.page_cache.lock() {
            c.clear();
        }
        if let Ok(mut ord) = self.page_cache_order.lock() {
            ord.clear();
        }
    }

    fn cache_insert_page(&self, key: (usize, usize, bool), buf: GrayBuffer) {
        if let (Ok(mut c), Ok(mut ord)) = (self.page_cache.lock(), self.page_cache_order.lock()) {
            if let Some(pos) = ord.iter().position(|k| *k == key) {
                ord.remove(pos);
            } else {
                while ord.len() >= MAX_PAGE_CACHE {
                    let oldest = ord.remove(0);
                    c.remove(&oldest);
                }
            }
            ord.push(key);
            c.insert(key, buf);
        }
    }

    fn has_modal_overlay(&self) -> bool {
        self.hud_visible
            || self.settings_open
            || self.show_toc
            || self.book_detail_idx.is_some()
            || self.filter_picker.is_some()
            || self.keyboard_open
            || self.stats_open
            || self.wifi_open
            || self.active_fictionary.is_some()
            || self.active_footnote.is_some()
            || self.ref_peek.is_some()
            || self.previously_card.is_some()
    }

    fn current_overlay_rect(&self) -> Option<Rect> {
        let w = self.width;
        let h = self.height;
        let mut union: Option<Rect> = None;
        let mut add = |r: Rect| {
            union = Some(match union {
                Some(existing) => existing.union(r),
                None => r,
            });
        };

        if self.hud_visible && self.screen == ActiveScreen::Reader {
            add(Rect::full(w, h));
        }
        if self.book_detail_idx.is_some()
            || self.ref_peek.is_some()
            || self.previously_card.is_some()
        {
            add(Rect::full(w, h));
        }
        if self.active_fictionary.is_some() || self.active_footnote.is_some() {
            let top = h.saturating_sub(330);
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        if self.show_toc {
            let top = if w > h {
                48u32.min(h)
            } else {
                136u32.min(h.saturating_sub(320))
            };
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        if self.filter_picker.is_some() {
            let top = (if w > h { 40u32 } else { 106u32 }).min(h);
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        if self.stats_open {
            let top = (if h < 1200 { 44u32 } else { 88u32 }).min(h);
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        if self.wifi_open {
            let top = (if h < 1200 { 44u32 } else { 96u32 }).min(h);
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        if self.keyboard_open {
            let top = h.saturating_sub(528).max(36).min(h);
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        if self.settings_open {
            let sheet_h = if self.screen == ActiveScreen::Shelf { 568 } else { 608 };
            let top = h.saturating_sub(sheet_h).max(36).min(h);
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        union
    }

    fn current_page_has_images(&self) -> bool {
        self.active_book
            .as_ref()
            .and_then(|b| b.pages.get(b.page_index))
            .map(|p| !p.images.is_empty())
            .unwrap_or(false)
    }

    fn hud_state_for_page(
        &self,
        chapter_index: usize,
        page_index: usize,
        battery_percent: u8,
        hud_visible: bool,
    ) -> ReaderHudState {
        let Some(book) = &self.active_book else {
            return ReaderHudState::default();
        };
        let ch_count = book.epub.chapters.len().max(1);
        let pages_in_ch = book.pages.len().max(1);
        let ch_title = book
            .epub
            .chapters
            .get(chapter_index)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| format!("Chapter {}", chapter_index + 1));

        let content_w = (self.width.saturating_sub(2 * self.settings.margin_x)).max(120) as f32;
        let content_h = (self.height.saturating_sub(2 * self.settings.margin_y)).max(120) as f32;
        let font_px = self.settings.font_size_px.max(12.0);
        let line_h = font_px * self.settings.line_height.max(1.0);
        let est_lines = (content_h / line_h).max(4.0);
        let est_chars_per_line = (content_w / (font_px * 0.48)).max(12.0);
        let mut chars_per_page = (est_lines * est_chars_per_line * 0.88).max(160.0);

        // Calibrate chars_per_page from actual paginated chapters (>= 3 pages) for high accuracy.
        let mut measured_chars = 0usize;
        let mut measured_pages = 0usize;
        for (idx, exact_opt) in book.chapter_exact_pages.iter().enumerate() {
            if let Some(exact_pgs) = exact_opt {
                if *exact_pgs >= 3 {
                    if let Some(&(ch_chars, _)) = book.chapter_stats.get(idx) {
                        if ch_chars >= 1200 {
                            measured_chars += ch_chars;
                            measured_pages += *exact_pgs;
                        }
                    }
                }
            }
        }
        if measured_pages >= 3 {
            let measured_cpp = (measured_chars as f32 / measured_pages as f32).clamp(160.0, 5000.0);
            chars_per_page = measured_cpp * 0.75 + chars_per_page * 0.25;
        }

        let mut pages_before = 0usize;
        let mut total_book_pages = 0usize;
        for idx in 0..ch_count {
            let ch_pages = if idx == chapter_index {
                pages_in_ch
            } else if let Some(Some(exact)) = book.chapter_exact_pages.get(idx) {
                (*exact).max(1)
            } else if let Some(&(ch_chars, ch_imgs)) = book.chapter_stats.get(idx) {
                if ch_chars == 0 && ch_imgs == 0 {
                    // Lazy unloaded chapter: estimate from uncompressed XHTML byte length (~52% text).
                    let est_chars = book
                        .epub
                        .chapter_byte_lens
                        .get(idx)
                        .map(|&bytes| ((bytes as f32) * 0.52) as usize)
                        .unwrap_or(0);
                    if est_chars == 0 {
                        1
                    } else {
                        ((est_chars as f32) / chars_per_page).ceil().max(1.0) as usize
                    }
                } else {
                    let text_pgs = if ch_chars == 0 {
                        0
                    } else {
                        ((ch_chars as f32) / chars_per_page).ceil() as usize
                    };
                    (text_pgs + ch_imgs).max(1)
                }
            } else {
                1
            };
            if idx < chapter_index {
                pages_before += ch_pages;
            }
            total_book_pages += ch_pages;
        }

        let page_in_book = (pages_before + page_index + 1).min(total_book_pages.max(1));
        let pages_in_book = total_book_pages.max(page_in_book);
        let book_pct = (((page_in_book as f32) / (pages_in_book as f32)) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8;

        let footer_mode = self.settings.footer_mode % 5;
        let footer_hairline = footer_mode == 4;
        let footer_override = match footer_mode {
            0 => None,
            1 => {
                let rem_pages = pages_in_ch.saturating_sub(page_index + 1);
                let mins = if rem_pages == 0 {
                    0u32
                } else {
                    ((rem_pages as f32 * self.secs_per_page_ema) / 60.0)
                        .round()
                        .max(1.0) as u32
                };
                Some(format!(
                    "Page {page_in_book} / {pages_in_book} · ~{mins}m left in ch"
                ))
            }
            2 => {
                let rem_pages = pages_in_book.saturating_sub(page_in_book);
                let total_mins =
                    ((rem_pages as f32 * self.secs_per_page_ema) / 60.0).round() as u32;
                let h = total_mins / 60;
                let m = total_mins % 60;
                if h > 0 {
                    Some(format!(
                        "Page {page_in_book} / {pages_in_book} · ~{h}h {m}m left in book"
                    ))
                } else {
                    Some(format!(
                        "Page {page_in_book} / {pages_in_book} · ~{m}m left in book"
                    ))
                }
            }
            _ => Some(String::new()),
        };

        let (ch_starts, total_book_pages) = self.estimate_chapter_pages(book);
        let chapter_tick_fracs: Vec<f32> = if hud_visible && ch_starts.len() > 1 {
            let denom = total_book_pages.max(1) as f32;
            ch_starts
                .iter()
                .skip(1)
                .map(|&start_pg| ((start_pg.saturating_sub(1)) as f32 / denom).clamp(0.0, 1.0))
                .collect()
        } else {
            Vec::new()
        };

        let pages_left_in_ch = pages_in_ch.saturating_sub(page_index + 1);
        let est_chapter_minutes = if pages_left_in_ch == 0 {
            None
        } else {
            let total_secs: u64 = self.daily_stats.values().map(|d| d.seconds).sum();
            let total_pgs: u64 = self.daily_stats.values().map(|d| d.pages as u64).sum();
            let pace_pph = if total_secs >= 300 && total_pgs > 0 {
                ((total_pgs as f64) * 3600.0 / (total_secs as f64)).clamp(20.0, 120.0)
            } else {
                45.0
            };
            Some(((pages_left_in_ch as f64 / pace_pph) * 60.0).ceil().max(1.0) as u32)
        };

        let scrubber_snippet = if hud_visible && self.scrubber_preview.is_some() {
            Self::first_paragraph_snippet(book, chapter_index)
        } else {
            None
        };
        let has_refs = if hud_visible {
            !self.ref_rows().is_empty()
        } else {
            false
        };
        let ribbon_active = self.ribbon_pos.is_some();
        let cur_pos = self
            .active_book
            .as_ref()
            .map(|b| (b.chapter_index, b.page_index));
        let is_ribbon_page = ribbon_active && self.ribbon_pos == cur_pos;
        let ribbon_label = if hud_visible {
            self.ribbon_pos
                .filter(|&pos| Some(pos) != cur_pos)
                .map(|(rc, rp)| format!("Ch.{} · p.{}", rc + 1, rp + 1))
        } else {
            None
        };

        ReaderHudState {
            book_title: clean_display_title(&book.epub.title).to_string(),
            book_author: normalize_author(&book.epub.author),
            chapter_title: ch_title,
            chapter_index,
            chapter_count: ch_count,
            page_in_chapter: page_index,
            pages_in_chapter: pages_in_ch,
            page_in_book,
            pages_in_book,
            book_percent: book_pct,
            battery_percent,
            hud_visible,
            dark_mode: self.settings.dark_mode,
            footer_override,
            is_bookmarked: self.is_page_bookmarked(chapter_index, page_index),
            is_charging: self.is_charging,
            wifi_enabled: self.wifi_enabled,
            clock_text: self.cached_clock_text.clone(),
            show_author_in_header: self.hud_show_author,
            book_paper_mode: self.settings.book_paper_mode,
            chapter_tick_fracs,
            jump_back_label: self
                .jump_back_stack
                .last()
                .map(|&(_, _, bp)| format!("p. {}", bp.max(1))),
            scrubber_preview: self.scrubber_preview.clone(),
            est_chapter_minutes,
            footer_hairline,
            scrubber_snippet,
            has_refs,
            ribbon_active,
            is_ribbon_page,
            ribbon_label,
        }
    }

    fn push_jump_back(&mut self) {
        let Some(book) = &self.active_book else {
            return;
        };
        let ch = book.chapter_index;
        let pg = book.page_index;
        let bp = self.book_page_number_for(ch, pg).max(1);
        if self.jump_back_stack.last().copied() != Some((ch, pg, bp)) {
            self.jump_back_stack.push((ch, pg, bp));
            if self.jump_back_stack.len() > 16 {
                self.jump_back_stack.remove(0);
            }
        }
    }

    fn book_page_number_for(&self, chapter_index: usize, page_index: usize) -> usize {
        let Some(book) = &self.active_book else {
            return 1;
        };
        let (ch_starts, total_book_pages) = self.estimate_chapter_pages(book);
        let ch_start = ch_starts.get(chapter_index).copied().unwrap_or(1);
        ch_start
            .saturating_add(page_index)
            .clamp(1, total_book_pages.max(1))
    }

    fn hud_state(&self, battery_percent: u8) -> ReaderHudState {
        let Some(book) = &self.active_book else {
            return ReaderHudState::default();
        };
        self.hud_state_for_page(book.chapter_index, book.page_index, battery_percent, self.hud_visible)
    }

    /// Look up an optional pre-generated 1448x1072 landscape sleep cover for `book_path`
    /// in `<state_dir>/landscape_covers/<stem>.{jpg,jpeg,png}` or `<library_dir>/landscape_covers/`.
    fn load_landscape_sleep_cover(&self, book_path: &Path) -> Option<Vec<u8>> {
        let stem = book_path.file_stem()?.to_str()?;
        let mut dirs = Vec::new();
        if let Some(state_dir) = self.state_path.as_deref().and_then(|p| p.parent()) {
            dirs.push(state_dir.join("landscape_covers"));
        }
        if let Some(lib_dir) = self.library_dir.as_deref() {
            dirs.push(lib_dir.join("landscape_covers"));
        }

        for dir in dirs {
            for ext in ["jpg", "jpeg", "png"] {
                let candidate = dir.join(format!("{stem}.{ext}"));
                if let Ok(bytes) = std::fs::read(&candidate) {
                    if !bytes.is_empty() {
                        return Some(bytes);
                    }
                }
            }
        }
        None
    }

    /// Render only the clean base screen (Sleep Cover, Zoomed Image, Shelf, or Reader page + minimalist footer),
    /// using the speculative `N±1` page cache on hits.
    fn render_base(&mut self, buf: &mut GrayBuffer, battery_percent: u8) {
        if self.sleeping {
            if self.settings.display_cover_on_sleep {
                let is_landscape = self.settings.landscape || buf.width > buf.height;
                if let Some(book) = &self.active_book {
                    if is_landscape {
                        if let Some(lcover) = self.load_landscape_sleep_cover(&book.entry.path) {
                            if render_cover_fullscreen(&lcover, buf).is_ok() {
                                return;
                            }
                        }
                        let ch_title = book
                            .epub
                            .chapters
                            .get(book.chapter_index)
                            .map(|c| c.title.as_str())
                            .unwrap_or("");
                        let pct = self
                            .active_book_percent()
                            .unwrap_or(book.entry.progress_percent);
                        let secs = self
                            .book_stats
                            .get(book.entry.path.to_string_lossy().as_ref())
                            .map(|s| s.total_seconds_read)
                            .unwrap_or(book.entry.total_seconds_read);
                        render_landscape_sleep_spread(
                            buf,
                            book.epub.cover.as_deref(),
                            clean_display_title(&book.epub.title),
                            &normalize_author(&book.epub.author),
                            book.entry.series.as_deref(),
                            ch_title,
                            pct,
                            secs,
                            self.ui_font.as_ref(),
                        );
                        return;
                    }
                    if let Some(cover) = book.epub.cover.as_deref() {
                        if render_cover_fullscreen(cover, buf).is_ok() {
                            return;
                        }
                    }
                } else if let Some(last) = self.last_read_entry() {
                    if is_landscape {
                        if let Some(lcover) = self.load_landscape_sleep_cover(&last.path) {
                            if render_cover_fullscreen(&lcover, buf).is_ok() {
                                return;
                            }
                        }
                        let cover_bytes = last
                            .cover_bytes
                            .or_else(|| EpubBook::load_cover(&last.path));
                        render_landscape_sleep_spread(
                            buf,
                            cover_bytes.as_deref(),
                            clean_display_title(&last.title),
                            &normalize_author(&last.author),
                            last.series.as_deref(),
                            "",
                            last.progress_percent,
                            last.total_seconds_read,
                            self.ui_font.as_ref(),
                        );
                        return;
                    }
                    let cover_bytes = last
                        .cover_bytes
                        .or_else(|| EpubBook::load_cover(&last.path));
                    if let Some(cover) = cover_bytes.as_deref() {
                        if render_cover_fullscreen(cover, buf).is_ok() {
                            return;
                        }
                    }
                }
            }
            if let Some(book) = &self.active_book {
                render_editorial_sleep(
                    buf,
                    clean_display_title(&book.epub.title),
                    &book.epub.author,
                    self.ui_font.as_ref(),
                );
            } else if let Some(last) = self.last_read_entry() {
                render_editorial_sleep(
                    buf,
                    clean_display_title(&last.title),
                    &last.author,
                    self.ui_font.as_ref(),
                );
            } else {
                render_editorial_sleep(
                    buf,
                    "Inkwell",
                    "Native E-Ink Reader",
                    self.ui_font.as_ref(),
                );
            }
            return;
        }

        if let Some(ref mut iv) = self.active_zoom_image {
            if let Ok(vp) = render_image_viewer(
                &iv.bytes,
                buf,
                iv.zoom,
                iv.pan_x,
                iv.pan_y,
                iv.rotated_90,
                true,
            ) {
                iv.pan_x = vp.clamped_pan_x;
                iv.pan_y = vp.clamped_pan_y;
                iv.last_viewport = Some(vp);
                render_image_viewer_hud(
                    buf,
                    iv.zoom,
                    iv.rotated_90,
                    iv.show_controls,
                    self.ui_font.as_ref(),
                );
                return;
            }
        }

        self.shelf_state.battery_percent = battery_percent;
        self.shelf_state.is_charging = self.is_charging;
        self.shelf_state.clock_text = self.cached_clock_text.clone();

        match self.screen {
            ActiveScreen::Shelf => {
                let last_read = self.last_read_entry();
                render_shelf(
                    buf,
                    &self.visible_books,
                    &self.shelf_state,
                    last_read.as_ref(),
                    self.settings.dark_mode,
                    self.ui_font.as_ref(),
                );
            }
            ActiveScreen::Reader => {
                if let Some(book) = &self.active_book {
                    if self.show_colophon {
                        let (_, total_pages) = self.estimate_chapter_pages(book);
                        let tracked_secs = self
                            .book_stats
                            .get(book.entry.path.to_string_lossy().as_ref())
                            .map(|s| s.total_seconds_read)
                            .unwrap_or(book.entry.total_seconds_read);
                        let display_mins = if tracked_secs >= 60 {
                            (tracked_secs / 60) as u32
                        } else {
                            ((total_pages as f32 * self.secs_per_page_ema) / 60.0)
                                .round()
                                .max(1.0) as u32
                        };
                        let next_in_series = self.next_book_in_series(&book.entry);
                        let next_cover: Option<Vec<u8>> = next_in_series.as_ref().and_then(|nb| {
                            nb.cover_bytes
                                .clone()
                                .or_else(|| self.cover_cache.get(&nb.path).cloned().flatten())
                                .or_else(|| EpubBook::load_cover(&nb.path))
                        });
                        let next_title = next_in_series
                            .as_ref()
                            .map(|nb| clean_display_title(&nb.title).to_string());
                        let next_arg = next_title
                            .as_deref()
                            .map(|t| (t, next_cover.as_deref()));
                        render_book_colophon_ex(
                            buf,
                            clean_display_title(&book.epub.title),
                            &normalize_author(&book.epub.author),
                            total_pages,
                            display_mins,
                            book.entry.my_rating,
                            book.entry.community_rating,
                            next_arg,
                            &self.settings.ex_libris_name,
                            self.ui_font.as_ref(),
                        );
                        return;
                    }
                    let key = (book.chapter_index, book.page_index, self.settings.dark_mode);
                    let mut cache_hit = false;
                    if let Ok(cache) = self.page_cache.lock() {
                        if let Some(cached) = cache.get(&key) {
                            if cached.width == buf.width
                                && cached.height == buf.height
                                && cached.pixels.len() == buf.pixels.len()
                            {
                                buf.pixels.copy_from_slice(&cached.pixels);
                                cache_hit = true;
                            }
                        }
                    }
                    if cache_hit {
                        return;
                    }

                    if let Some(page) = book.pages.get(book.page_index) {
                        render_page(page, &self.active_fonts, &self.settings, buf);
                    } else {
                        buf.fill(255);
                    }
                    let footer_hud = self.hud_state_for_page(
                        book.chapter_index,
                        book.page_index,
                        battery_percent,
                        false,
                    );
                    render_reader_hud(buf, &footer_hud, self.ui_font.as_ref());
                    let snapshot = buf.clone();
                    self.cache_insert_page(key, snapshot);
                } else {
                    let last_read = self.last_read_entry();
                    render_shelf(
                        buf,
                        &self.visible_books,
                        &self.shelf_state,
                        last_read.as_ref(),
                        self.settings.dark_mode,
                        self.ui_font.as_ref(),
                    );
                }
            }
        }
    }

    /// Render only active modal overlays on top of an already-populated base buffer.
    fn render_overlays(&self, buf: &mut GrayBuffer, battery_percent: u8) {
        if self.sleeping || self.active_zoom_image.is_some() {
            return;
        }

        if self.screen == ActiveScreen::Reader && self.hud_visible && self.active_book.is_some() {
            let hud = self.hud_state(battery_percent);
            render_reader_hud(buf, &hud, self.ui_font.as_ref());
        }

        if let Some(entry) = &self.active_fictionary {
            render_fictionary_card(buf, entry, self.ui_font.as_ref());
        }

        if let Some((title, body)) = &self.active_footnote {
            render_footnote_card(buf, title, body, self.ui_font.as_ref());
        }

        if let Some((_, ref title, ref body, page, _)) = self.ref_peek {
            render_ref_peek_card(buf, title, body, page, self.ui_font.as_ref());
        }

        if let Some((ref bt, ref ct, ref sn, pct, days, mins)) = self.previously_card {
            render_previously_card(buf, bt, ct, sn, pct, days, mins, self.ui_font.as_ref());
        }

        if self.show_toc {
            if let Some(book) = &self.active_book {
                let refs = self.ref_rows();
                let has_refs = !refs.is_empty();
                match self.toc_tab {
                    TocTab::Bookmarks => {
                        let bms = self.current_bookmark_rows();
                        let hls = self.current_highlight_rows();
                        render_notebook_sheet(
                            buf,
                            self.ui_font.as_ref(),
                            &bms,
                            &hls,
                            self.toc_page,
                            has_refs,
                        );
                    }
                    TocTab::Refs => {
                        render_refs_sheet(
                            buf,
                            self.ui_font.as_ref(),
                            &refs,
                            book.chapter_index,
                            self.toc_page,
                        );
                    }
                    TocTab::Chapters => {
                        let rows = self.toc_rows();
                        render_toc_sheet_ex(
                            buf,
                            self.ui_font.as_ref(),
                            &rows,
                            book.chapter_index,
                            self.toc_page,
                            has_refs,
                        );
                    }
                }
            }
        }

        if let Some(lib_idx) = self.book_detail_idx {
            if let Some(book) = self.books.get(lib_idx) {
                let mut view_book = book.clone();
                if view_book.cover_bytes.is_none() {
                    view_book.cover_bytes = self
                        .cover_cache
                        .get(&view_book.path)
                        .cloned()
                        .flatten()
                        .or_else(|| EpubBook::load_cover(&view_book.path));
                }
                let view = BookDetailView {
                    book: &view_book,
                    description: self.book_detail_description.as_deref(),
                };
                render_book_detail_sheet(buf, &view, self.ui_font.as_ref());
            }
        }

        if let Some(kind) = self.filter_picker {
            let active_val = if self.book_search_mode {
                None
            } else {
                match (&self.shelf_state.filter, kind) {
                    (ShelfFilter::Author(a), FilterKind::Author) => Some(a.as_str()),
                    (ShelfFilter::Series(s), FilterKind::Series) => Some(s.as_str()),
                    _ => None,
                }
            };
            render_filter_sheet(
                buf,
                kind,
                &self.filter_options,
                active_val,
                &self.filter_search_query,
                self.filter_page,
                self.ui_font.as_ref(),
            );
        }

        if self.stats_open {
            let view = self.build_reading_stats_view();
            render_stats_sheet(buf, &view, self.ui_font.as_ref());
        }

        if self.wifi_open {
            let rows: Vec<WifiRow> = self
                .wifi_status
                .networks
                .iter()
                .map(|n| WifiRow {
                    ssid: n.ssid.clone(),
                    signal: n.signal,
                    secured: n.secured,
                    connected: n.connected,
                    saved: n.saved_id.is_some(),
                })
                .collect();
            render_wifi_sheet(
                buf,
                self.wifi_status.enabled,
                self.wifi_status.connected_ssid.as_deref(),
                self.wifi_status.ip_addr.as_deref(),
                self.wifi_status.status_message.as_deref(),
                &rows,
                self.wifi_page,
                self.ui_font.as_ref(),
            );
        }

        if self.keyboard_open {
            if self.wifi_password_target.is_some() {
                render_keyboard(buf, &self.wifi_password_input, 0, self.ui_font.as_ref());
            } else if self.book_search_mode {
                render_keyboard(
                    buf,
                    &self.book_search_query,
                    self.book_search_results.len(),
                    self.ui_font.as_ref(),
                );
            } else if self.filter_picker.is_some() {
                render_keyboard(
                    buf,
                    &self.filter_search_query,
                    self.filter_options.len(),
                    self.ui_font.as_ref(),
                );
            } else {
                render_keyboard(
                    buf,
                    &self.shelf_state.search_query,
                    self.visible_books.len(),
                    self.ui_font.as_ref(),
                );
            }
        }

        if self.settings_open {
            if self.screen == ActiveScreen::Shelf {
                let ui_label = self
                    .settings
                    .ui_font_family
                    .as_deref()
                    .unwrap_or("Default UI");
                let upload_addr = self.upload_server.as_ref().map(|s| s.url());
                render_shelf_settings_sheet(
                    buf,
                    &self.settings,
                    ui_label,
                    self.wifi_enabled,
                    upload_addr,
                    self.ui_font.as_ref(),
                );
            } else {
                render_settings_sheet_ex(
                    buf,
                    &self.settings,
                    self.settings_tab,
                    self.supports_warmth,
                    self.settings.landscape,
                    self.wifi_enabled,
                    self.ui_font.as_ref(),
                );
            }
        }
    }

    fn render(&mut self, buf: &mut GrayBuffer, battery_percent: u8) {
        self.render_base(buf, battery_percent);
        self.render_overlays(buf, battery_percent);
    }

    /// Enqueue `N+1` and `N-1` pages onto the Core 1 background pre-rasterizer thread
    /// without blocking the main UI thread so `/dev/fb0` flushes immediately.
    fn schedule_prerender_neighbors(&self, battery_percent: u8) {
        if self.sleeping
            || self.screen != ActiveScreen::Reader
            || self.has_modal_overlay()
            || self.active_zoom_image.is_some()
        {
            return;
        }
        let Some(tx) = &self.prerender_tx else {
            return;
        };
        let Some(book) = &self.active_book else {
            return;
        };
        let dark = self.settings.dark_mode;
        let gen = self.page_cache_gen.load(Ordering::Acquire);

        let mut targets: Vec<(usize, usize)> = Vec::with_capacity(2);
        if let Ok(cache) = self.page_cache.lock() {
            if book.page_index + 1 < book.pages.len() {
                let k = (book.chapter_index, book.page_index + 1, dark);
                if !cache.contains_key(&k) {
                    targets.push((book.chapter_index, book.page_index + 1));
                }
            }
            if book.page_index > 0 {
                let k = (book.chapter_index, book.page_index - 1, dark);
                if !cache.contains_key(&k) {
                    targets.push((book.chapter_index, book.page_index - 1));
                }
            }
        }

        for (ch_idx, pg_idx) in targets {
            if let Some(page) = book.pages.get(pg_idx) {
                let footer_hud = self.hud_state_for_page(ch_idx, pg_idx, battery_percent, false);
                let job = PreRenderJob {
                    generation: gen,
                    key: (ch_idx, pg_idx, dark),
                    page: page.clone(),
                    fonts: self.active_fonts.clone(),
                    settings: self.settings.clone(),
                    width: self.width,
                    height: self.height,
                    hud: footer_hud,
                    ui_font: self.ui_font.clone(),
                };
                let _ = tx.try_send(job);
            }
        }
    }

    fn handle_event(
        &mut self,
        event: Option<InputEvent>,
        buf: &mut GrayBuffer,
        hw: &mut dyn HardwareBackend,
    ) -> SimFrameState {
        self.supports_warmth = hw.supports_warmth();
        let prev_charging = self.is_charging;
        self.is_charging = hw.is_charging();
        if self.is_charging != prev_charging {
            self.invalidate_page_cache();
        }
        self.wifi_enabled = hw.wifi_enabled();
        self.refresh_clock_if_needed();

        let had_overlay = self.has_modal_overlay();
        let prev_overlay_rect = self.last_overlay_rect;
        let prev_screen = self.screen;
        let prev_sleeping = self.sleeping;
        let prev_dark = self.settings.dark_mode;
        let prev_zoom = self.active_zoom_image.is_some();
        let prev_book_pos = self
            .active_book
            .as_ref()
            .map(|b| (b.chapter_index, b.page_index));

        let mut dirty = event.is_none();
        let mut base_dirty = event.is_none();
        let mut quit = false;
        let mut frontlight_only = false;

        let mut token_fetch: Option<(Option<String>, bool)> = None;
        let mut ex_libris_update: Option<String> = None;
        if let Ok(mut g) = self.web_bridge.lock() {
            if g.token_updated {
                g.token_updated = false;
                let fetch = g.fetch_ratings_requested;
                g.fetch_ratings_requested = false;
                token_fetch = Some((g.hardcover_token.clone(), fetch));
            }
            if g.ex_libris_updated {
                g.ex_libris_updated = false;
                ex_libris_update = Some(g.ex_libris_name.clone());
            }
        }
        if let Some((tok, fetch)) = token_fetch {
            self.hardcover_token = tok.clone();
            self.persist_state();
            if fetch {
                if let Some(t) = tok {
                    self.spawn_fetch_all_community_ratings(t);
                }
            }
        }
        if let Some(name) = ex_libris_update {
            self.settings.ex_libris_name = name;
            self.persist_state();
            if self.show_colophon || self.sleeping {
                dirty = true;
                base_dirty = true;
            }
        }

        let arrived_ratings = self
            .pending_hc_ratings
            .lock()
            .ok()
            .and_then(|mut slot| slot.take());
        if let Some(ratings) = arrived_ratings {
            let mut updated = 0usize;
            for entry in self.book_metadata.values_mut() {
                if let Some(id) = entry.hc_id {
                    if let Some(&r) = ratings.get(&id) {
                        entry.community_rating = Some(r);
                        updated += 1;
                    }
                }
            }
            if updated > 0 {
                if let Some(meta_path) = &self.book_metadata_path {
                    save_book_metadata(meta_path, &self.book_metadata);
                }
                for b in &mut self.books {
                    if let Some(stem) = b.path.file_stem().and_then(|s| s.to_str()) {
                        if let Some(r) = self.book_metadata.get(stem).and_then(|m| m.community_rating)
                        {
                            b.community_rating = Some(r);
                        }
                    }
                }
                if let Some(active) = &mut self.active_book {
                    if let Some(stem) = active.entry.path.file_stem().and_then(|s| s.to_str()) {
                        if let Some(r) = self.book_metadata.get(stem).and_then(|m| m.community_rating)
                        {
                            active.entry.community_rating = Some(r);
                        }
                    }
                }
                self.rebuild_visible_books();
                dirty = true;
                base_dirty = true;
            }
        }

        // Auto-detect newly uploaded / USB-transferred EPUBs via Linux inotify
        if self.screen == ActiveScreen::Shelf && !self.sleeping {
            let changed = self
                .library_watcher
                .as_mut()
                .map(|w| w.poll_changed())
                .unwrap_or(false);
            if changed {
                self.rescan_library();
                dirty = true;
                base_dirty = true;
            }
        }

        if buf.width != self.width || buf.height != self.height {
            self.width = buf.width;
            self.height = buf.height;
            self.invalidate_page_cache();
            self.overlay_backdrop = None;
            self.repaginate_current_chapter(true, Some(hw));
            if self.screen == ActiveScreen::Shelf {
                self.ensure_visible_covers();
            }
            dirty = true;
            base_dirty = true;
        }

        let mut feedback_rect: Option<Rect> = None;
        if let Some(ev) = event {
            // Touch-locked sleep: ONLY Power button / magnetic Hall cover (ToggleSleepCover) wakes!
            if self.sleeping {
                match ev {
                    InputEvent::Quit => {
                        self.persist_state();
                        quit = true;
                    }
                    InputEvent::ToggleSleepCover => {
                        self.sleeping = false;
                        self.last_page_turn = Instant::now();
                        if self.screen == ActiveScreen::Reader && self.active_book.is_some() {
                            self.last_reading_tick = Some(Instant::now());
                        }
                        hw.wake();
                        dirty = true;
                        base_dirty = true;
                    }
                    _ => {}
                }
            } else {
                match ev {
                    InputEvent::Quit => {
                        if self.screen == ActiveScreen::Reader && self.active_book.is_some() {
                            self.record_reading_session(false);
                        }
                        self.persist_state();
                        quit = true;
                    }
                    InputEvent::ToggleDarkMode => {
                        self.settings.dark_mode = !self.settings.dark_mode;
                        self.invalidate_page_cache();
                        self.overlay_backdrop = None;
                        self.persist_state();
                        dirty = true;
                        base_dirty = true;
                    }
                    InputEvent::ToggleSleepCover => {
                        if self.screen == ActiveScreen::Reader && self.active_book.is_some() {
                            self.record_reading_session(false);
                        }
                        self.last_reading_tick = None;
                        self.sleeping = true;
                        self.settings_open = false;
                        self.show_toc = false;
                        self.hud_visible = false;
                        self.book_detail_idx = None;
                        self.book_detail_description = None;
                        self.keyboard_open = false;
                        self.stats_open = false;
                        self.wifi_open = false;
                        self.wifi_password_target = None;
                        self.filter_picker = None;
                        self.book_search_mode = false;
                        self.active_fictionary = None;
                        self.active_footnote = None;
                        self.active_zoom_image = None;
                        self.overlay_backdrop = None;
                        self.last_overlay_rect = None;
                        self.persist_state();
                        hw.enter_sleep();
                        dirty = true;
                        base_dirty = true;
                    }
                    InputEvent::BrightnessDelta(delta) => {
                        let next = (self.settings.brightness as i16 + delta as i16).clamp(0, 24) as u8;
                        self.settings.brightness = next;
                        hw.set_brightness(next);
                        self.persist_state();
                        dirty = true;
                        frontlight_only = !self.settings_open;
                    }
                    InputEvent::WarmthDelta(delta) => {
                        let next = (self.settings.warmth as i16 + delta as i16).clamp(0, 24) as u8;
                        self.settings.warmth = next;
                        hw.set_warmth(next);
                        self.persist_state();
                        dirty = true;
                        frontlight_only = !self.settings_open;
                    }
                    InputEvent::ToggleMenu => {
                        if self.active_zoom_image.is_some() {
                            self.active_zoom_image = None;
                            base_dirty = true;
                        } else if self.wifi_open {
                            self.wifi_open = false;
                            self.wifi_password_target = None;
                            self.keyboard_open = false;
                        } else if self.stats_open {
                            self.stats_open = false;
                        } else if self.book_detail_idx.is_some() {
                            self.book_detail_idx = None;
                            self.book_detail_description = None;
                        } else if self.show_toc {
                            self.show_toc = false;
                        } else if self.settings_open {
                            self.settings_open = false;
                        } else if self.screen == ActiveScreen::Reader {
                            self.hud_visible = !self.hud_visible;
                        } else {
                            self.settings_open = true;
                        }
                        dirty = true;
                    }
                    InputEvent::NextPage | InputEvent::SwipeLeft => {
                        if let Some(ref mut iv) = self.active_zoom_image {
                            if iv.zoom > 1.05 {
                                iv.pan_x += (self.width as i32) / 2;
                            } else {
                                self.active_zoom_image = None;
                            }
                            dirty = true;
                            base_dirty = true;
                        } else if self.filter_picker.is_some() {
                            let total_pages = self
                                .filter_options
                                .len()
                                .div_ceil(FILTER_ROWS_PER_PAGE)
                                .max(1);
                            if self.filter_page + 1 < total_pages {
                                self.filter_page += 1;
                                dirty = true;
                            }
                        } else if self.show_toc {
                            let count = match self.toc_tab {
                                TocTab::Bookmarks => self.current_bookmark_rows().len(),
                                TocTab::Refs => self.ref_rows().len(),
                                TocTab::Chapters => self.toc_rows().len(),
                            };
                            let total_pages = count.div_ceil(TOC_ROWS_PER_PAGE).max(1);
                            if self.toc_page + 1 < total_pages {
                                self.toc_page += 1;
                                dirty = true;
                            }
                        } else if self.screen == ActiveScreen::Reader && !self.settings_open {
                            self.hud_visible = false;
                            self.active_fictionary = None;
                            self.active_footnote = None;
                            self.next_page(Some(hw));
                            dirty = true;
                            base_dirty = true;
                        } else if self.screen == ActiveScreen::Shelf
                            && !self.settings_open
                            && !self.keyboard_open
                            && !self.stats_open
                            && !self.wifi_open
                            && self.book_detail_idx.is_none()
                        {
                            let per_page = self.shelf_items_per_page();
                            let total_pages = self.visible_books.len().div_ceil(per_page).max(1);
                            if self.shelf_state.page + 1 < total_pages {
                                self.shelf_state.page += 1;
                                self.ensure_visible_covers();
                                dirty = true;
                                base_dirty = true;
                            }
                        }
                    }
                    InputEvent::PrevPage | InputEvent::SwipeRight => {
                        if let Some(ref mut iv) = self.active_zoom_image {
                            if iv.zoom > 1.05 {
                                iv.pan_x -= (self.width as i32) / 2;
                            } else {
                                self.active_zoom_image = None;
                            }
                            dirty = true;
                            base_dirty = true;
                        } else if self.filter_picker.is_some() {
                            if self.filter_page > 0 {
                                self.filter_page -= 1;
                                dirty = true;
                            }
                        } else if self.show_toc {
                            if self.toc_page > 0 {
                                self.toc_page -= 1;
                                dirty = true;
                            }
                        } else if self.screen == ActiveScreen::Reader && !self.settings_open {
                            self.hud_visible = false;
                            self.active_fictionary = None;
                            self.active_footnote = None;
                            self.prev_page(Some(hw));
                            dirty = true;
                            base_dirty = true;
                        } else if self.screen == ActiveScreen::Shelf
                            && !self.settings_open
                            && !self.keyboard_open
                            && !self.stats_open
                            && !self.wifi_open
                            && self.book_detail_idx.is_none()
                        {
                            if self.shelf_state.page > 0 {
                                self.shelf_state.page -= 1;
                                self.ensure_visible_covers();
                                dirty = true;
                                base_dirty = true;
                            }
                        }
                    }
                    InputEvent::LongPress { x, y } => {
                        if self.screen == ActiveScreen::Shelf && !self.has_modal_overlay() {
                            let has_last_read = self.last_read_entry().is_some();
                            if let Some(ShelfAction::OpenBook(idx)) = shelf_hit_test(
                                self.width,
                                self.height,
                                self.visible_books.len(),
                                &self.shelf_state,
                                has_last_read,
                                x,
                                y,
                            ) {
                                if let Some(book) = self.visible_books.get(idx).cloned() {
                                    if book.stack_count <= 1 {
                                        if let Some(lib_idx) =
                                            self.books.iter().position(|b| b.path == book.path)
                                        {
                                            self.cover_cache
                                                .entry(book.path.clone())
                                                .or_insert_with(|| {
                                                    book.cover_bytes
                                                        .clone()
                                                        .or_else(|| EpubBook::load_cover(&book.path))
                                                });
                                            let desc = EpubBook::open_metadata(&book.path)
                                                .ok()
                                                .and_then(|m| m.description);
                                            self.book_detail_idx = Some(lib_idx);
                                            self.book_detail_description = desc;
                                            dirty = true;
                                        }
                                    }
                                }
                            }
                        } else if self.screen == ActiveScreen::Reader
                            && !self.settings_open
                            && !self.show_toc
                            && self.ref_peek.is_none()
                            && self.previously_card.is_none()
                            && self.active_zoom_image.is_none()
                        {
                            let mut matched_fictionary = false;
                            if let Some(db) = &self.fictionary_db {
                                let series = self
                                    .active_book
                                    .as_ref()
                                    .and_then(|b| b.entry.series.as_deref());
                                let probe_terms = ["Palatine", "Cielcin", "Sollan", "Imperator"];
                                for term in &probe_terms {
                                    if let Some(hit) = db.lookup(term, series) {
                                        self.active_fictionary = Some(hit);
                                        matched_fictionary = true;
                                        dirty = true;
                                        break;
                                    }
                                }
                            }
                            if !matched_fictionary {
                                if let Some(excerpt) = self.current_page_highlight_excerpt() {
                                    if let Some(book) = &self.active_book {
                                        let key = book.entry.path.to_string_lossy().into_owned();
                                        let ch = book.chapter_index;
                                        let pg = book.page_index;
                                        let st = self.book_stats.entry(key).or_default();
                                        if !st
                                            .highlights
                                            .iter()
                                            .any(|h| h.chapter_index == ch && h.page_index == pg)
                                        {
                                            st.highlights.push(HighlightEntry {
                                                chapter_index: ch,
                                                page_index: pg,
                                                text: excerpt,
                                                note: None,
                                                created_unix: now_unix(),
                                            });
                                            self.persist_state();
                                            info!("Saved highlight to Notebook: Ch.{} p.{}", ch + 1, pg + 1);
                                            dirty = true;
                                            base_dirty = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    InputEvent::FontSizeDelta(delta) => {
                        if self.screen == ActiveScreen::Reader
                            && !self.has_modal_overlay()
                            && self.active_zoom_image.is_none()
                        {
                            let new_size =
                                (self.settings.font_size_px + delta as f32).clamp(18.0, 64.0);
                            if (new_size - self.settings.font_size_px).abs() >= 0.5 {
                                self.settings.font_size_px = new_size;
                                self.settings.reading_profile = 0;
                                self.repaginate_current_chapter(true, Some(hw));
                                self.persist_state();
                                dirty = true;
                                base_dirty = true;
                            }
                        }
                    }
                    InputEvent::Tap { x, y } => {
                        let outcome = self.handle_tap(x, y, hw);
                        dirty = outcome.dirty;
                        base_dirty = base_dirty || outcome.base_dirty;
                        feedback_rect = outcome.feedback_rect;
                    }
                }
            }
        }

        let has_overlay = self.has_modal_overlay();
        let cur_overlay_rect = self.current_overlay_rect();
        let cur_zoom = self.active_zoom_image.is_some();
        let cur_book_pos = self
            .active_book
            .as_ref()
            .map(|b| (b.chapter_index, b.page_index));

        if self.sleeping != prev_sleeping
            || self.settings.dark_mode != prev_dark
            || self.screen != prev_screen
            || cur_zoom != prev_zoom
            || cur_book_pos != prev_book_pos
        {
            base_dirty = true;
        }

        let mut damage_rect: Option<Rect> = None;
        let mut refresh_mode = RefreshMode::PartialGc16;
        let battery = hw.battery_percent();

        if dirty {
            if self.sleeping {
                self.overlay_backdrop = None;
                self.last_overlay_rect = None;
                self.render_base(buf, battery);
                damage_rect = None;
                refresh_mode = RefreshMode::FullGc16;
            } else if cur_zoom {
                self.overlay_backdrop = None;
                self.last_overlay_rect = None;
                self.render_base(buf, battery);
                damage_rect = None;
                refresh_mode = RefreshMode::FullGc16;
            } else if frontlight_only && !base_dirty && !has_overlay && !had_overlay {
                damage_rect = Some(Rect {
                    x: 0,
                    y: 0,
                    w: 0,
                    h: 0,
                });
                refresh_mode = RefreshMode::FastDu;
            } else if !base_dirty && has_overlay {
                let backdrop_valid = self
                    .overlay_backdrop
                    .as_ref()
                    .map(|b| b.width == buf.width && b.height == buf.height)
                    .unwrap_or(false);
                if !had_overlay || !backdrop_valid {
                    if event.is_some() && !had_overlay {
                        self.overlay_backdrop = Some(buf.clone());
                    } else {
                        self.render_base(buf, battery);
                        self.overlay_backdrop = Some(buf.clone());
                    }
                } else if let Some(backdrop) = &self.overlay_backdrop {
                    buf.pixels.copy_from_slice(&backdrop.pixels);
                }
                self.render_overlays(buf, battery);
                damage_rect = match (prev_overlay_rect, cur_overlay_rect) {
                    (Some(a), Some(b)) => Some(a.union(b)),
                    (a, b) => b.or(a),
                };
                refresh_mode = RefreshMode::PartialGc16;
                self.last_overlay_rect = cur_overlay_rect;
            } else if !base_dirty && !has_overlay && had_overlay {
                if let Some(backdrop) = self.overlay_backdrop.take() {
                    if backdrop.width == buf.width && backdrop.height == buf.height {
                        buf.pixels.copy_from_slice(&backdrop.pixels);
                    } else {
                        self.render_base(buf, battery);
                    }
                } else {
                    self.render_base(buf, battery);
                }
                self.last_overlay_rect = None;
                damage_rect = prev_overlay_rect;
                refresh_mode = if self.screen == ActiveScreen::Reader {
                    RefreshMode::Reagl
                } else {
                    RefreshMode::PartialGc16
                };
            } else {
                self.overlay_backdrop = None;
                self.render_base(buf, battery);
                if has_overlay {
                    self.overlay_backdrop = Some(buf.clone());
                    self.render_overlays(buf, battery);
                }
                self.last_overlay_rect = cur_overlay_rect;
                damage_rect = None;

                if event.is_none()
                    || self.settings.dark_mode != prev_dark
                    || self.sleeping != prev_sleeping
                    || self.screen != prev_screen
                    || prev_zoom
                {
                    self.reader_turn_count = 0;
                    refresh_mode = RefreshMode::FullGc16;
                } else if self.screen == ActiveScreen::Reader && !has_overlay {
                    let chapter_changed = prev_book_pos.map(|p| p.0) != cur_book_pos.map(|p| p.0);
                    if chapter_changed || self.current_page_has_images() {
                        self.reader_turn_count = 0;
                        refresh_mode = RefreshMode::FullGc16;
                    } else {
                        self.reader_turn_count = self.reader_turn_count.saturating_add(1);
                        if self.reader_turn_count >= READER_FULL_REFRESH_EVERY {
                            self.reader_turn_count = 0;
                            refresh_mode = RefreshMode::FullGc16;
                        } else {
                            refresh_mode = RefreshMode::Reagl;
                        }
                    }
                } else {
                    refresh_mode = RefreshMode::PartialGc16;
                }
            }

            // Enqueue N+1 / N-1 pre-rasterization on Core 1 without blocking framebuffer flush!
            self.schedule_prerender_neighbors(battery);
        }

        SimFrameState {
            dirty,
            dark_mode: self.settings.dark_mode && !self.sleeping,
            sleeping: self.sleeping,
            quit,
            damage_rect,
            refresh_mode,
            feedback_rect: if !self.sleeping
                && !cur_zoom
                && self.screen == prev_screen
                && has_overlay == had_overlay
            {
                feedback_rect
            } else {
                None
            },
            landscape: self.settings.landscape,
        }
    }

    fn handle_tap(&mut self, x: u32, y: u32, hw: &mut dyn HardwareBackend) -> TapOutcome {
        // 0. Full-screen zoomed map / illustration viewer takes top priority (stock Kindle parity)
        if let Some(ref mut iv) = self.active_zoom_image {
            // 0a. HUD control pills (top-right Close, bottom - / Fit / + / Rotate / Close)
            if let Some(act) =
                image_viewer_hud_hit_test(self.width, self.height, iv.show_controls, x, y)
            {
                match act {
                    ImageViewerAction::Close => {
                        self.active_zoom_image = None;
                    }
                    ImageViewerAction::ZoomIn => {
                        iv.zoom = next_zoom_step(iv.zoom, true);
                    }
                    ImageViewerAction::ZoomOut => {
                        iv.zoom = next_zoom_step(iv.zoom, false);
                        if iv.zoom <= 1.05 {
                            iv.pan_x = 0;
                            iv.pan_y = 0;
                        }
                    }
                    ImageViewerAction::ZoomReset => {
                        if iv.zoom > 1.05 {
                            iv.zoom = 1.0;
                        } else {
                            iv.zoom = 2.0;
                        }
                        iv.pan_x = 0;
                        iv.pan_y = 0;
                    }
                    ImageViewerAction::Rotate => {
                        iv.rotated_90 = !iv.rotated_90;
                        iv.pan_x = 0;
                        iv.pan_y = 0;
                    }
                }
                return TapOutcome {
                    dirty: true,
                    base_dirty: true,
                    feedback_rect: None,
                };
            }

            // 0b. Tap inside Picture-in-Picture Minimap -> jump directly to that region!
            if let Some(vp) = iv.last_viewport {
                if let Some(mm) = vp.minimap_rect {
                    if x >= mm.x && x < mm.x + mm.w && y >= mm.y && y < mm.y + mm.h {
                        let fx = ((x - mm.x) as f32 / mm.w.max(1) as f32).clamp(0.0, 1.0);
                        let fy = ((y - mm.y) as f32 / mm.h.max(1) as f32).clamp(0.0, 1.0);
                        iv.pan_x = ((fx - 0.5) * 2.0 * vp.max_pan_x as f32).round() as i32;
                        iv.pan_y = ((fy - 0.5) * 2.0 * vp.max_pan_y as f32).round() as i32;
                        return TapOutcome {
                            dirty: true,
                            base_dirty: true,
                            feedback_rect: None,
                        };
                    }
                }

                // 0c. At 1× fit, tapping outside the image matte exits cleanly.
                if iv.zoom <= 1.05 {
                    let r = vp.image_rect;
                    let inside = x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
                    if !inside {
                        self.active_zoom_image = None;
                        return TapOutcome {
                            dirty: true,
                            base_dirty: true,
                            feedback_rect: None,
                        };
                    }
                }
            }

            if iv.zoom > 1.05 {
                let left_edge = (self.width * 26) / 100;
                let right_edge = (self.width * 74) / 100;
                let top_edge = (self.height * 24) / 100;
                let bottom_edge = (self.height * 76) / 100;
                let step_x = (self.width as i32) / 3;
                let step_y = (self.height as i32) / 3;
                if x < left_edge {
                    iv.pan_x -= step_x;
                } else if x > right_edge {
                    iv.pan_x += step_x;
                } else if y < top_edge {
                    iv.pan_y -= step_y;
                } else if y > bottom_edge {
                    iv.pan_y += step_y;
                } else {
                    iv.show_controls = !iv.show_controls;
                }
            } else {
                // Tap inside 1× image -> zoom to 2.0× focused near the tapped point
                let fx = (x as f32 / self.width.max(1) as f32) - 0.5;
                let fy = (y as f32 / self.height.max(1) as f32) - 0.5;
                iv.zoom = 2.0;
                iv.pan_x = (fx * self.width as f32).round() as i32;
                iv.pan_y = (fy * self.height as f32).round() as i32;
            }
            return TapOutcome {
                dirty: true,
                base_dirty: true,
                feedback_rect: None,
            };
        }

        // 1. Settings bottom sheet takes priority
        if self.settings_open {
            let (act, fb_rect) = if self.screen == ActiveScreen::Shelf {
                (
                    shelf_settings_hit_test(
                        self.width,
                        self.height,
                        self.settings.shelf_list_view,
                        x,
                        y,
                    ),
                    shelf_settings_hit_rect(
                        self.width,
                        self.height,
                        self.settings.shelf_list_view,
                        x,
                        y,
                    ),
                )
            } else {
                (
                    settings_hit_test(
                        self.width,
                        self.height,
                        self.settings_tab,
                        self.supports_warmth,
                        x,
                        y,
                    ),
                    settings_hit_rect(
                        self.width,
                        self.height,
                        self.settings_tab,
                        self.supports_warmth,
                        x,
                        y,
                    ),
                )
            };
            if let Some(action) = act {
                let base_dirty = self.apply_settings_action(action, hw);
                return TapOutcome {
                    dirty: true,
                    base_dirty,
                    feedback_rect: fb_rect,
                };
            }
            return TapOutcome::default();
        }

        // 1b. On-screen search/password keyboard overlay (Wi-Fi Password, In-Book Search, Filter Picker, or Library Shelf)
        if self.keyboard_open {
            let fb_rect = keyboard_hit_rect(self.width, self.height, x, y);
            if let Some(action) = keyboard_hit_test(self.width, self.height, x, y) {
                let mut base_dirty = false;
                if self.wifi_password_target.is_some() {
                    match action {
                        KeyboardAction::Char(ch) => {
                            if self.wifi_password_input.len() < 64 {
                                self.wifi_password_input.push(ch);
                            }
                        }
                        KeyboardAction::Backspace => {
                            self.wifi_password_input.pop();
                        }
                        KeyboardAction::Clear => {
                            self.wifi_password_input.clear();
                        }
                        KeyboardAction::Close => {
                            self.keyboard_open = false;
                            if let Some(ssid) = self.wifi_password_target.take() {
                                let pw = self.wifi_password_input.clone();
                                self.wifi_password_input.clear();
                                let msg = match connect_wifi_network(&ssid, Some(&pw), None) {
                                    Ok(m) | Err(m) => m,
                                };
                                self.wifi_status = query_wifi_status(hw.wifi_enabled(), false);
                                self.wifi_status.status_message = Some(msg);
                                spawn_tz_sync(Arc::clone(&self.tz_offset_atomic));
                            }
                        }
                    }
                } else if self.book_search_mode {
                    match action {
                        KeyboardAction::Char(ch) => {
                            if self.book_search_query.len() < 40 {
                                self.book_search_query.push(ch);
                            }
                        }
                        KeyboardAction::Backspace => {
                            self.book_search_query.pop();
                        }
                        KeyboardAction::Clear => {
                            self.book_search_query.clear();
                            self.book_search_results.clear();
                        }
                        KeyboardAction::Close => {
                            self.keyboard_open = false;
                            let query = self.book_search_query.trim().to_string();
                            if !query.is_empty() {
                                let hits = if let Some(book) = &mut self.active_book {
                                    hw.set_cpu_boost(true);
                                    let res = book.epub.search_text(&query, 24);
                                    hw.set_cpu_boost(false);
                                    res
                                } else {
                                    Vec::new()
                                };
                                self.book_search_results = hits;
                                if !self.book_search_results.is_empty() {
                                    self.filter_options = self
                                        .book_search_results
                                        .iter()
                                        .map(|(ch, snippet)| FilterOption {
                                            label: format!("{ch}::{snippet}"),
                                            count: ch + 1,
                                        })
                                        .collect();
                                    self.filter_search_query = query;
                                    self.filter_page = 0;
                                    self.filter_picker = Some(FilterKind::Series);
                                } else {
                                    self.book_search_mode = false;
                                }
                            } else {
                                self.book_search_mode = false;
                            }
                        }
                    }
                } else if let Some(kind) = self.filter_picker {
                    match action {
                        KeyboardAction::Char(ch) => {
                            if self.filter_search_query.len() < 40 {
                                self.filter_search_query.push(ch);
                                self.filter_page = 0;
                                self.filter_options =
                                    self.build_filter_options(kind, &self.filter_search_query);
                            }
                        }
                        KeyboardAction::Backspace => {
                            self.filter_search_query.pop();
                            self.filter_page = 0;
                            self.filter_options =
                                self.build_filter_options(kind, &self.filter_search_query);
                        }
                        KeyboardAction::Clear => {
                            self.filter_search_query.clear();
                            self.filter_page = 0;
                            self.filter_options =
                                self.build_filter_options(kind, &self.filter_search_query);
                        }
                        KeyboardAction::Close => {
                            self.keyboard_open = false;
                        }
                    }
                } else {
                    match action {
                        KeyboardAction::Char(ch) => {
                            if self.shelf_state.search_query.len() < 40 {
                                self.shelf_state.search_query.push(ch);
                                self.shelf_state.page = 0;
                                self.rebuild_visible_books();
                                base_dirty = true;
                            }
                        }
                        KeyboardAction::Backspace => {
                            self.shelf_state.search_query.pop();
                            self.shelf_state.page = 0;
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        KeyboardAction::Clear => {
                            self.shelf_state.search_query.clear();
                            self.shelf_state.page = 0;
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        KeyboardAction::Close => {
                            self.keyboard_open = false;
                        }
                    }
                }
                return TapOutcome {
                    dirty: true,
                    base_dirty,
                    feedback_rect: fb_rect,
                };
            }
            return TapOutcome::default();
        }

        // 1c. Interactive Wi-Fi Networks modal sheet
        if self.wifi_open {
            let net_len = self.wifi_status.networks.len();
            let fb_rect = wifi_hit_rect(self.width, self.height, net_len, self.wifi_page, x, y);
            if let Some(action) =
                wifi_hit_test(self.width, self.height, net_len, self.wifi_page, x, y)
            {
                match action {
                    WifiSheetAction::Close => {
                        self.wifi_open = false;
                        self.wifi_password_target = None;
                    }
                    WifiSheetAction::TogglePower => {
                        let next_wifi = !hw.wifi_enabled();
                        hw.set_wifi_enabled(next_wifi);
                        self.settings.wifi_enabled = next_wifi;
                        self.wifi_enabled = next_wifi;
                        self.wifi_page = 0;
                        self.wifi_status = query_wifi_status(next_wifi, next_wifi);
                        if next_wifi {
                            spawn_tz_sync(Arc::clone(&self.tz_offset_atomic));
                        }
                        self.persist_state();
                    }
                    WifiSheetAction::Rescan => {
                        self.wifi_page = 0;
                        self.wifi_status = query_wifi_status(hw.wifi_enabled(), true);
                    }
                    WifiSheetAction::PrevPage => {
                        self.wifi_page = self.wifi_page.saturating_sub(1);
                    }
                    WifiSheetAction::NextPage => {
                        let total = net_len.div_ceil(WIFI_ROWS_PER_PAGE).max(1);
                        if self.wifi_page + 1 < total {
                            self.wifi_page += 1;
                        }
                    }
                    WifiSheetAction::SelectNetwork(idx) => {
                        if let Some(net) = self.wifi_status.networks.get(idx).cloned() {
                            if !net.secured || net.saved_id.is_some() {
                                let msg = match connect_wifi_network(&net.ssid, None, net.saved_id)
                                {
                                    Ok(m) | Err(m) => m,
                                };
                                self.wifi_status = query_wifi_status(hw.wifi_enabled(), false);
                                self.wifi_status.status_message = Some(msg);
                                spawn_tz_sync(Arc::clone(&self.tz_offset_atomic));
                            } else {
                                self.wifi_password_target = Some(net.ssid);
                                self.wifi_password_input.clear();
                                self.keyboard_open = true;
                            }
                        }
                    }
                }
                return TapOutcome {
                    dirty: true,
                    base_dirty: false,
                    feedback_rect: fb_rect,
                };
            }
            return TapOutcome::default();
        }

        // 1d. Reading Journal / Stats modal sheet
        if self.stats_open {
            let fb_rect = stats_hit_rect(self.width, self.height, x, y);
            if let Some(action) = stats_hit_test(self.width, self.height, x, y) {
                match action {
                    StatsAction::Close => {
                        self.stats_open = false;
                    }
                }
                return TapOutcome {
                    dirty: true,
                    base_dirty: false,
                    feedback_rect: fb_rect,
                };
            }
            return TapOutcome::default();
        }

        // 1d2. Long-Press "Book Jacket" Details modal sheet on Shelf
        if let Some(lib_idx) = self.book_detail_idx {
            let fb_rect = book_detail_hit_rect(self.width, self.height, x, y);
            if let Some(action) = book_detail_hit_test(self.width, self.height, x, y) {
                let mut base_dirty = false;
                match action {
                    BookDetailAction::ReadBook => {
                        self.book_detail_idx = None;
                        self.book_detail_description = None;
                        if let Some(entry) = self.books.get(lib_idx).cloned() {
                            if let Err(err) = self.open_book_entry(entry, Some(hw)) {
                                warn!("Failed to open book from detail sheet: {err}");
                            }
                        }
                        base_dirty = true;
                    }
                    BookDetailAction::ToggleFinished => {
                        if let Some(book) = self.books.get_mut(lib_idx) {
                            let new_finished = !book.finished;
                            let new_pct = if new_finished { 100 } else { 0 };
                            let path = book.path.clone();
                            let key = path.to_string_lossy().into_owned();
                            book.finished = new_finished;
                            book.progress_percent = new_pct;
                            let prog = self.book_stats.entry(key).or_default();
                            prog.finished = new_finished;
                            prog.progress_percent = new_pct;
                            if new_finished && prog.finished_unix == 0 {
                                prog.finished_unix = now_unix();
                            }
                            if let Some(active) = &mut self.active_book {
                                if active.entry.path == path {
                                    active.entry.finished = new_finished;
                                    active.entry.progress_percent = new_pct;
                                }
                            }
                            self.persist_state();
                            self.rebuild_visible_books();
                            self.refresh_web_bridge();
                            base_dirty = true;
                        }
                    }
                    BookDetailAction::ResetProgress => {
                        if let Some(book) = self.books.get_mut(lib_idx) {
                            let path = book.path.clone();
                            let key = path.to_string_lossy().into_owned();
                            book.last_chapter = 0;
                            book.last_page = 0;
                            book.progress_percent = 0;
                            book.finished = false;
                            self.book_progress.insert(key.clone(), (0, 0));
                            let prog = self.book_stats.entry(key).or_default();
                            prog.progress_percent = 0;
                            prog.finished = false;
                            prog.finished_unix = 0;
                            if let Some(active) = &mut self.active_book {
                                if active.entry.path == path {
                                    active.entry.last_chapter = 0;
                                    active.entry.last_page = 0;
                                    active.entry.progress_percent = 0;
                                    active.entry.finished = false;
                                }
                            }
                            self.persist_state();
                            self.rebuild_visible_books();
                            self.refresh_web_bridge();
                            base_dirty = true;
                        }
                    }
                    BookDetailAction::SetRating(stars) => {
                        let mut sync_args: Option<(u64, u8, Option<u8>)> = None;
                        if let Some(book) = self.books.get_mut(lib_idx) {
                            let new_rating = if book.my_rating == stars { 0 } else { stars };
                            let path = book.path.clone();
                            let key = path.to_string_lossy().into_owned();
                            let is_finished = book.finished;
                            book.my_rating = new_rating;
                            let prog = self.book_stats.entry(key).or_default();
                            prog.my_rating = new_rating;
                            if let Some(active) = &mut self.active_book {
                                if active.entry.path == path {
                                    active.entry.my_rating = new_rating;
                                }
                            }
                            if let Some(hc_id) = path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .and_then(|st| self.book_metadata.get(st))
                                .and_then(|m| m.hc_id)
                            {
                                let status_id = if is_finished { 3 } else { 2 };
                                let rating_opt = if new_rating > 0 { Some(new_rating) } else { None };
                                sync_args = Some((hc_id, status_id, rating_opt));
                            }
                            self.persist_state();
                            self.rebuild_visible_books();
                            self.refresh_web_bridge();
                            base_dirty = true;
                        }
                        if let (Some(token), Some((hc_id, status_id, rating_opt))) =
                            (self.hardcover_token.clone(), sync_args)
                        {
                            if self.wifi_enabled {
                                spawn_sync_hardcover_book(token, hc_id, status_id, rating_opt);
                            }
                        }
                    }
                    BookDetailAction::Close => {
                        self.book_detail_idx = None;
                        self.book_detail_description = None;
                    }
                }
                return TapOutcome {
                    dirty: true,
                    base_dirty,
                    feedback_rect: fb_rect,
                };
            }
            return TapOutcome::default();
        }

        // 1e. Author / Series filter picker (or In-Book Search results) overlay
        if let Some(kind) = self.filter_picker {
            let fb_rect = filter_hit_rect(
                self.width,
                self.height,
                &self.filter_options,
                &self.filter_search_query,
                self.filter_page,
                x,
                y,
            );
            if let Some(action) = filter_hit_test(
                self.width,
                self.height,
                &self.filter_options,
                &self.filter_search_query,
                self.filter_page,
                x,
                y,
            ) {
                let mut base_dirty = false;
                if self.book_search_mode {
                    match action {
                        FilterSheetAction::SelectValue(val) => {
                            if let Some((ch_str, _)) = val.split_once("::") {
                                if let Ok(ch_idx) = ch_str.parse::<usize>() {
                                    self.goto_chapter(ch_idx, false, Some(hw));
                                    base_dirty = true;
                                }
                            }
                            self.filter_picker = None;
                            self.book_search_mode = false;
                            self.filter_search_query.clear();
                        }
                        FilterSheetAction::OpenSearch => {
                            self.keyboard_open = true;
                        }
                        FilterSheetAction::ClearSearch => {
                            self.book_search_query.clear();
                            self.book_search_results.clear();
                            self.filter_options.clear();
                            self.filter_search_query.clear();
                            self.filter_page = 0;
                        }
                        FilterSheetAction::PrevPage => {
                            self.filter_page = self.filter_page.saturating_sub(1);
                        }
                        FilterSheetAction::NextPage => {
                            let total = self
                                .filter_options
                                .len()
                                .div_ceil(FILTER_ROWS_PER_PAGE)
                                .max(1);
                            if self.filter_page + 1 < total {
                                self.filter_page += 1;
                            }
                        }
                        FilterSheetAction::SelectAll | FilterSheetAction::Close => {
                            self.filter_picker = None;
                            self.book_search_mode = false;
                            self.filter_search_query.clear();
                        }
                    }
                } else {
                    match action {
                        FilterSheetAction::SelectAll => {
                            self.shelf_state.filter = ShelfFilter::All;
                            self.shelf_state.page = self.pre_filter_page;
                            self.filter_picker = None;
                            self.filter_search_query.clear();
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        FilterSheetAction::SelectValue(val) => {
                            if matches!(self.shelf_state.filter, ShelfFilter::All) {
                                self.pre_filter_page = self.shelf_state.page;
                            }
                            self.shelf_state.filter = match kind {
                                FilterKind::Author => ShelfFilter::Author(val),
                                FilterKind::Series => ShelfFilter::Series(val),
                            };
                            self.shelf_state.page = 0;
                            self.filter_picker = None;
                            self.filter_search_query.clear();
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        FilterSheetAction::OpenSearch => {
                            self.keyboard_open = true;
                        }
                        FilterSheetAction::ClearSearch => {
                            self.filter_search_query.clear();
                            self.filter_page = 0;
                            self.filter_options = self.build_filter_options(kind, "");
                        }
                        FilterSheetAction::PrevPage => {
                            self.filter_page = self.filter_page.saturating_sub(1);
                        }
                        FilterSheetAction::NextPage => {
                            let total = self
                                .filter_options
                                .len()
                                .div_ceil(FILTER_ROWS_PER_PAGE)
                                .max(1);
                            if self.filter_page + 1 < total {
                                self.filter_page += 1;
                            }
                        }
                        FilterSheetAction::Close => {
                            self.filter_picker = None;
                            self.filter_search_query.clear();
                        }
                    }
                }
                return TapOutcome {
                    dirty: true,
                    base_dirty,
                    feedback_rect: fb_rect,
                };
            }
            return TapOutcome::default();
        }

        // 2. Table of Contents / Notebook / Refs drawer
        if self.show_toc {
            let refs = self.ref_rows();
            let has_refs = !refs.is_empty();
            let (act, fb_rect, total_items) = match self.toc_tab {
                TocTab::Bookmarks => {
                    let bms = self.current_bookmark_rows();
                    let hls = self.current_highlight_rows();
                    (
                        notebook_hit_test(
                            self.width,
                            self.height,
                            x,
                            y,
                            &bms,
                            &hls,
                            self.toc_page,
                            has_refs,
                        ),
                        notebook_hit_rect(
                            self.width,
                            self.height,
                            x,
                            y,
                            &bms,
                            &hls,
                            self.toc_page,
                            has_refs,
                        ),
                        bms.len() + hls.len(),
                    )
                }
                TocTab::Refs => (
                    refs_hit_test(self.width, self.height, x, y, &refs, self.toc_page),
                    refs_hit_rect(self.width, self.height, x, y, &refs, self.toc_page),
                    refs.len(),
                ),
                TocTab::Chapters => {
                    let rows = self.toc_rows();
                    (
                        toc_hit_test_ex(
                            self.width,
                            self.height,
                            x,
                            y,
                            &rows,
                            self.toc_page,
                            has_refs,
                        ),
                        toc_hit_rect_ex(
                            self.width,
                            self.height,
                            x,
                            y,
                            &rows,
                            self.toc_page,
                            has_refs,
                        ),
                        rows.len(),
                    )
                }
            };
            if let Some(action) = act {
                let mut base_dirty = false;
                match action {
                    TocAction::SelectChapter(ch) => {
                        self.push_jump_back();
                        self.goto_chapter(ch, false, Some(hw));
                        self.show_toc = false;
                        self.scrubber_preview = None;
                        base_dirty = true;
                    }
                    TocAction::SelectBookmark(ch, pg) => {
                        self.push_jump_back();
                        self.goto_chapter(ch, false, Some(hw));
                        if let Some(book) = &mut self.active_book {
                            book.page_index = pg.min(book.pages.len().saturating_sub(1));
                        }
                        self.show_toc = false;
                        self.scrubber_preview = None;
                        self.persist_state();
                        base_dirty = true;
                    }
                    TocAction::SelectHighlight(idx) => {
                        let target = self.active_book.as_ref().and_then(|book| {
                            let key = book.entry.path.to_string_lossy();
                            self.book_stats
                                .get(key.as_ref())
                                .and_then(|st| st.highlights.get(idx))
                                .map(|h| (h.chapter_index, h.page_index))
                        });
                        if let Some((ch, pg)) = target {
                            self.push_jump_back();
                            self.goto_chapter(ch, false, Some(hw));
                            if let Some(book) = &mut self.active_book {
                                book.page_index = pg.min(book.pages.len().saturating_sub(1));
                            }
                            self.show_toc = false;
                            self.scrubber_preview = None;
                            self.persist_state();
                            base_dirty = true;
                        }
                    }
                    TocAction::DeleteHighlight(idx) => {
                        if let Some(book) = &self.active_book {
                            let key = book.entry.path.to_string_lossy().into_owned();
                            if let Some(st) = self.book_stats.get_mut(&key) {
                                if idx < st.highlights.len() {
                                    st.highlights.remove(idx);
                                    self.persist_state();
                                }
                            }
                        }
                    }
                    TocAction::SelectRef(ch) => {
                        let mut ref_title = format!("Reference {}", ch + 1);
                        let mut ref_body = String::new();
                        let map_image: Option<Vec<u8>> = if let Some(book) = &mut self.active_book {
                            let _ = book.epub.ensure_chapter_loaded(ch);
                            if let Some(chapter) = book.epub.chapters.get(ch) {
                                let t = chapter.title.trim();
                                if !t.is_empty() {
                                    ref_title = t.to_string();
                                }
                                let mut first_img: Option<Vec<u8>> = None;
                                let mut text_chars = 0usize;
                                for block in &chapter.blocks {
                                    match block {
                                        inkwell_epub::Block::Image { bytes, .. } => {
                                            if first_img.is_none() && !bytes.is_empty() {
                                                first_img = Some(bytes.clone());
                                            }
                                        }
                                        inkwell_epub::Block::Paragraph { spans, .. }
                                        | inkwell_epub::Block::Heading { spans, .. } => {
                                            let mut para = String::new();
                                            for sp in spans {
                                                para.push_str(&sp.text);
                                            }
                                            let collapsed: String = para
                                                .split_whitespace()
                                                .collect::<Vec<_>>()
                                                .join(" ");
                                            if !collapsed.is_empty() {
                                                text_chars += collapsed.chars().count();
                                                if !ref_body.is_empty() {
                                                    ref_body.push('\n');
                                                }
                                                ref_body.push_str(&collapsed);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                if text_chars < 120 {
                                    first_img
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        };
                        self.show_toc = false;
                        self.scrubber_preview = None;
                        if let Some(bytes) = map_image {
                            self.push_jump_back();
                            self.active_zoom_image = Some(ImageViewerState {
                                bytes,
                                zoom: 1.0,
                                pan_x: 0,
                                pan_y: 0,
                                rotated_90: false,
                                show_controls: true,
                                last_viewport: None,
                            });
                        } else {
                            let mut scratch = GrayBuffer::new(self.width, self.height, 255);
                            let total_pages = render_ref_peek_card(
                                &mut scratch,
                                &ref_title,
                                &ref_body,
                                0,
                                self.ui_font.as_ref(),
                            );
                            self.ref_peek = Some((ch, ref_title, ref_body, 0, total_pages.max(1)));
                        }
                        base_dirty = true;
                    }
                    TocAction::SwitchTab(show_bm) => {
                        self.toc_tab = if show_bm {
                            TocTab::Bookmarks
                        } else {
                            TocTab::Chapters
                        };
                        self.toc_page = 0;
                    }
                    TocAction::SwitchTabMode(tab) => {
                        self.toc_tab = tab;
                        self.toc_page = 0;
                    }
                    TocAction::PrevPage => {
                        self.toc_page = self.toc_page.saturating_sub(1);
                    }
                    TocAction::NextPage => {
                        let total_pages = total_items.div_ceil(TOC_ROWS_PER_PAGE).max(1);
                        if self.toc_page + 1 < total_pages {
                            self.toc_page += 1;
                        }
                    }
                    TocAction::Close => {
                        self.show_toc = false;
                    }
                }
                return TapOutcome {
                    dirty: true,
                    base_dirty,
                    feedback_rect: fb_rect,
                };
            }
            return TapOutcome::default();
        }

        // 3. Previously / Ref Peek / Fictionary / Footnote card handling
        if self.previously_card.is_some() {
            self.previously_card = None;
            return TapOutcome {
                dirty: true,
                base_dirty: true,
                feedback_rect: None,
            };
        }
        if let Some((ch_idx, _, _, page, total_pages)) = self.ref_peek.as_ref().map(|(c, t, b, p, tp)| (*c, t.clone(), b.clone(), *p, *tp)) {
            if let Some(action) = ref_peek_hit_test(self.width, self.height, total_pages, x, y) {
                match action {
                    RefPeekAction::PrevPage => {
                        if let Some((_, _, _, ref mut p, _)) = self.ref_peek {
                            *p = page.saturating_sub(1);
                        }
                        return TapOutcome {
                            dirty: true,
                            base_dirty: false,
                            feedback_rect: None,
                        };
                    }
                    RefPeekAction::NextPage => {
                        if let Some((_, _, _, ref mut p, tp)) = self.ref_peek {
                            if page + 1 < tp {
                                *p = page + 1;
                            }
                        }
                        return TapOutcome {
                            dirty: true,
                            base_dirty: false,
                            feedback_rect: None,
                        };
                    }
                    RefPeekAction::OpenFullChapter => {
                        self.ref_peek = None;
                        self.push_jump_back();
                        self.goto_chapter(ch_idx, false, Some(hw));
                        return TapOutcome {
                            dirty: true,
                            base_dirty: true,
                            feedback_rect: None,
                        };
                    }
                    RefPeekAction::Close => {
                        self.ref_peek = None;
                        return TapOutcome {
                            dirty: true,
                            base_dirty: true,
                            feedback_rect: None,
                        };
                    }
                }
            }
            return TapOutcome::default();
        }
        if self.active_fictionary.is_some() {
            if hit_test_dismiss(self.width, self.height, x, y) {
                self.active_fictionary = None;
                return TapOutcome {
                    dirty: true,
                    base_dirty: false,
                    feedback_rect: None,
                };
            }
            return TapOutcome::default();
        }
        if self.active_footnote.is_some() {
            if hit_test_dismiss(self.width, self.height, x, y) {
                self.active_footnote = None;
                return TapOutcome {
                    dirty: true,
                    base_dirty: false,
                    feedback_rect: None,
                };
            }
            return TapOutcome::default();
        }

        // 4. Active screen hit-testing
        match self.screen {
            ActiveScreen::Shelf => {
                let has_last_read = self.last_read_entry().is_some();
                let fb_rect = shelf_hit_rect(
                    self.width,
                    self.height,
                    self.visible_books.len(),
                    &self.shelf_state,
                    has_last_read,
                    x,
                    y,
                );
                if let Some(action) = shelf_hit_test(
                    self.width,
                    self.height,
                    self.visible_books.len(),
                    &self.shelf_state,
                    has_last_read,
                    x,
                    y,
                ) {
                    let mut base_dirty = false;
                    match action {
                        ShelfAction::OpenBook(idx) => {
                            let stack_series = self.visible_books.get(idx).and_then(|b| {
                                if b.stack_count >= 2 {
                                    b.series.clone()
                                } else {
                                    None
                                }
                            });
                            if let Some(series_name) = stack_series {
                                if matches!(self.shelf_state.filter, ShelfFilter::All) {
                                    self.pre_filter_page = self.shelf_state.page;
                                }
                                self.shelf_state.filter = ShelfFilter::Series(series_name);
                                self.shelf_state.page = 0;
                                self.rebuild_visible_books();
                                base_dirty = true;
                            } else {
                                self.open_book_by_index(idx, Some(hw));
                                base_dirty = true;
                            }
                        }
                        ShelfAction::ResumeLastBook => {
                            self.resume_last_book(Some(hw));
                            base_dirty = true;
                        }
                        ShelfAction::OpenSearch => {
                            self.book_search_mode = false;
                            self.keyboard_open = true;
                            self.filter_picker = None;
                        }
                        ShelfAction::ClearSearch => {
                            self.shelf_state.search_query.clear();
                            self.shelf_state.page = 0;
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        ShelfAction::ClearFilter => {
                            self.shelf_state.filter = ShelfFilter::All;
                            self.shelf_state.page = self.pre_filter_page;
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        ShelfAction::OpenStats => {
                            self.stats_open = true;
                        }
                        ShelfAction::ToggleReadingFilter => {
                            if self.shelf_state.filter == ShelfFilter::Reading {
                                self.shelf_state.filter = ShelfFilter::All;
                                self.shelf_state.page = self.pre_filter_page;
                            } else {
                                if matches!(self.shelf_state.filter, ShelfFilter::All) {
                                    self.pre_filter_page = self.shelf_state.page;
                                }
                                self.shelf_state.filter = ShelfFilter::Reading;
                                self.shelf_state.page = 0;
                            }
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        ShelfAction::ToggleFinishedFilter => {
                            if self.shelf_state.filter == ShelfFilter::Finished {
                                self.shelf_state.filter = ShelfFilter::All;
                                self.shelf_state.page = self.pre_filter_page;
                            } else {
                                if matches!(self.shelf_state.filter, ShelfFilter::All) {
                                    self.pre_filter_page = self.shelf_state.page;
                                }
                                self.shelf_state.filter = ShelfFilter::Finished;
                                self.shelf_state.page = 0;
                            }
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        ShelfAction::OpenAuthorFilter => {
                            self.book_search_mode = false;
                            self.filter_search_query.clear();
                            self.filter_options = self.build_filter_options(FilterKind::Author, "");
                            self.filter_page = 0;
                            self.filter_picker = Some(FilterKind::Author);
                            self.keyboard_open = false;
                        }
                        ShelfAction::OpenSeriesFilter => {
                            self.book_search_mode = false;
                            self.filter_search_query.clear();
                            self.filter_options = self.build_filter_options(FilterKind::Series, "");
                            self.filter_page = 0;
                            self.filter_picker = Some(FilterKind::Series);
                            self.keyboard_open = false;
                        }
                        ShelfAction::CycleSort => {
                            self.shelf_state.sort = self.shelf_state.sort.next();
                            self.shelf_state.page = 0;
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        ShelfAction::JumpToLetter(ch) => {
                            let target = ch.to_ascii_uppercase();
                            let per_page = self.shelf_items_per_page();
                            let sort_mode = self.shelf_state.sort;
                            if let Some(idx) = self.visible_books.iter().position(|b| {
                                let key = match sort_mode {
                                    ShelfSort::Series => b
                                        .series
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or_else(|| clean_display_title(&b.title))
                                        .to_string(),
                                    ShelfSort::Title => clean_display_title(&b.title).to_string(),
                                    ShelfSort::Author => normalize_author(&b.author),
                                    ShelfSort::Reading => clean_display_title(&b.title).to_string(),
                                };
                                let first = key
                                    .chars()
                                    .find(|c| c.is_ascii_alphanumeric())
                                    .map(|c| c.to_ascii_uppercase())
                                    .unwrap_or('A');
                                first >= target
                            }) {
                                self.shelf_state.page = idx / per_page;
                                self.ensure_visible_covers();
                                base_dirty = true;
                            }
                        }
                        ShelfAction::RefreshLibrary => {
                            self.rescan_library();
                            base_dirty = true;
                        }
                        ShelfAction::ToggleDarkMode => {
                            self.settings.dark_mode = !self.settings.dark_mode;
                            self.invalidate_page_cache();
                            self.persist_state();
                            base_dirty = true;
                        }
                        ShelfAction::OpenSettings => {
                            self.settings_open = true;
                        }
                        ShelfAction::PrevPage => {
                            self.shelf_state.page = self.shelf_state.page.saturating_sub(1);
                            self.ensure_visible_covers();
                            base_dirty = true;
                        }
                        ShelfAction::NextPage => {
                            let per_page = self.shelf_items_per_page();
                            let total = self.visible_books.len().div_ceil(per_page).max(1);
                            if self.shelf_state.page + 1 < total {
                                self.shelf_state.page += 1;
                                self.ensure_visible_covers();
                                base_dirty = true;
                            }
                        }
                    }
                    return TapOutcome {
                        dirty: true,
                        base_dirty,
                        feedback_rect: fb_rect,
                    };
                }
                TapOutcome::default()
            }
            ActiveScreen::Reader => {
                if self.show_colophon {
                    let next_in_series = self
                        .active_book
                        .as_ref()
                        .and_then(|b| self.next_book_in_series(&b.entry));
                    let has_next = next_in_series.is_some();
                    let fb_rect = colophon_hit_rect_ex(self.width, self.height, has_next, x, y);
                    if let Some(action) =
                        colophon_hit_test_ex(self.width, self.height, has_next, x, y)
                    {
                        match action {
                            ColophonAction::SetRating(rating) => {
                                let mut sync_hc_id = None;
                                if let Some(book) = &mut self.active_book {
                                    let key = book.entry.path.to_string_lossy().into_owned();
                                    let prog = self.book_stats.entry(key).or_default();
                                    prog.my_rating = rating;
                                    prog.finished = true;
                                    prog.progress_percent = 100;
                                    book.entry.my_rating = rating;
                                    book.entry.finished = true;
                                    book.entry.progress_percent = 100;
                                    sync_hc_id = book
                                        .entry
                                        .path
                                        .file_stem()
                                        .and_then(|s| s.to_str())
                                        .and_then(|st| self.book_metadata.get(st))
                                        .and_then(|m| m.hc_id);
                                }
                                self.persist_state();
                                self.refresh_web_bridge();
                                if let (Some(token), Some(hc_id)) =
                                    (self.hardcover_token.clone(), sync_hc_id)
                                {
                                    if self.wifi_enabled {
                                        spawn_sync_hardcover_book(token, hc_id, 3, Some(rating));
                                    }
                                }
                            }
                            ColophonAction::OpenNextInSeries => {
                                self.record_reading_session(false);
                                self.show_colophon = false;
                                if let Some(next_entry) = next_in_series {
                                    if let Err(err) = self.open_book_entry(next_entry, Some(hw)) {
                                        warn!("Failed to open next book in series: {err}");
                                    }
                                }
                            }
                            ColophonAction::BackToPage => {
                                self.show_colophon = false;
                            }
                            ColophonAction::ReturnToLibrary => {
                                self.record_reading_session(false);
                                self.last_reading_tick = None;
                                self.show_colophon = false;
                                self.hud_visible = false;
                                self.persist_state();
                                self.rebuild_visible_books();
                                self.screen = ActiveScreen::Shelf;
                            }
                        }
                        return TapOutcome {
                            dirty: true,
                            base_dirty: true,
                            feedback_rect: fb_rect,
                        };
                    }
                    return TapOutcome::default();
                }
                if self.hud_visible {
                    let hud = self.hud_state(hw.battery_percent());
                    let fb_rect = hud_hit_rect(self.width, self.height, &hud, x, y);
                    if let Some(action) = hud_hit_test(self.width, self.height, &hud, x, y) {
                        let mut base_dirty = false;
                        match action {
                            HudAction::BackToLibrary => {
                                self.record_reading_session(false);
                                self.last_reading_tick = None;
                                self.hud_visible = false;
                                self.persist_state();
                                self.rebuild_visible_books();
                                self.screen = ActiveScreen::Shelf;
                                base_dirty = true;
                            }
                            HudAction::OpenSearch => {
                                self.hud_visible = false;
                                self.book_search_mode = true;
                                self.keyboard_open = true;
                                self.filter_picker = None;
                                self.book_search_query.clear();
                                self.book_search_results.clear();
                            }
                            HudAction::ToggleBookmark => {
                                self.toggle_current_bookmark();
                                base_dirty = true;
                            }
                            HudAction::ToggleHeaderTitleAuthor => {
                                self.hud_show_author = !self.hud_show_author;
                            }
                            HudAction::OpenToc => {
                                let rows = self.toc_rows();
                                let cur_ch = self
                                    .active_book
                                    .as_ref()
                                    .map(|b| b.chapter_index)
                                    .unwrap_or(0);
                                self.toc_tab = TocTab::Chapters;
                                self.toc_page = page_for_chapter(&rows, cur_ch);
                                self.show_toc = true;
                                self.settings_open = false;
                                self.hud_visible = false;
                            }
                            HudAction::OpenRefs => {
                                self.toc_tab = TocTab::Refs;
                                self.toc_page = 0;
                                self.show_toc = true;
                                self.settings_open = false;
                                self.hud_visible = false;
                            }
                            HudAction::ToggleRibbon => {
                                let cur = self
                                    .active_book
                                    .as_ref()
                                    .map(|b| (b.chapter_index, b.page_index));
                                if self.ribbon_pos == cur {
                                    self.ribbon_pos = None;
                                } else {
                                    self.ribbon_pos = cur;
                                }
                                base_dirty = true;
                            }
                            HudAction::JumpToRibbon => {
                                if let (Some((rc, rp)), Some((cur_ch, cur_pg))) = (
                                    self.ribbon_pos,
                                    self.active_book
                                        .as_ref()
                                        .map(|b| (b.chapter_index, b.page_index)),
                                ) {
                                    self.push_jump_back();
                                    self.goto_chapter(rc, false, Some(hw));
                                    if let Some(book) = &mut self.active_book {
                                        book.page_index = rp.min(book.pages.len().saturating_sub(1));
                                    }
                                    self.ribbon_pos = Some((cur_ch, cur_pg));
                                    self.scrubber_preview = None;
                                    self.persist_state();
                                    base_dirty = true;
                                }
                            }
                            HudAction::ToggleDarkMode => {
                                self.settings.dark_mode = !self.settings.dark_mode;
                                self.invalidate_page_cache();
                                self.persist_state();
                                base_dirty = true;
                            }
                            HudAction::ShowSleepCover => {
                                self.record_reading_session(false);
                                self.last_reading_tick = None;
                                self.hud_visible = false;
                                self.sleeping = true;
                                self.persist_state();
                                hw.enter_sleep();
                                base_dirty = true;
                            }
                            HudAction::OpenSettings => {
                                self.hud_visible = false;
                                self.settings_open = true;
                            }
                            HudAction::PrevChapter => {
                                if let Some(ch) =
                                    self.active_book.as_ref().map(|b| b.chapter_index)
                                {
                                    if ch > 0 {
                                        self.push_jump_back();
                                        self.goto_chapter(ch - 1, false, Some(hw));
                                        self.scrubber_preview = None;
                                        base_dirty = true;
                                    }
                                }
                            }
                            HudAction::NextChapter => {
                                if let Some((ch, total)) = self
                                    .active_book
                                    .as_ref()
                                    .map(|b| (b.chapter_index, b.epub.chapters.len()))
                                {
                                    if ch + 1 < total {
                                        self.push_jump_back();
                                        self.goto_chapter(ch + 1, false, Some(hw));
                                        self.scrubber_preview = None;
                                        base_dirty = true;
                                    }
                                }
                            }
                            HudAction::ScrubPage(target_book_pg) => {
                                self.push_jump_back();
                                let resolved = self.active_book.as_ref().map(|book| {
                                    let (ch_starts, _total) = self.estimate_chapter_pages(book);
                                    let target_1based = target_book_pg + 1;
                                    let mut target_ch = 0usize;
                                    for (idx, &start_pg) in ch_starts.iter().enumerate() {
                                        if start_pg <= target_1based {
                                            target_ch = idx;
                                        } else {
                                            break;
                                        }
                                    }
                                    let offset = target_1based
                                        .saturating_sub(ch_starts.get(target_ch).copied().unwrap_or(1));
                                    (target_ch, offset, book.chapter_index)
                                });
                                if let Some((target_ch, offset, cur_ch)) = resolved {
                                    if target_ch != cur_ch {
                                        self.goto_chapter(target_ch, false, Some(hw));
                                    }
                                    let preview = if let Some(book) = &mut self.active_book {
                                        let clamped = offset.min(book.pages.len().saturating_sub(1));
                                        book.page_index = clamped;
                                        let ch_idx = book.chapter_index;
                                        let ch_label = book
                                            .epub
                                            .chapters
                                            .get(ch_idx)
                                            .map(|c| c.title.trim())
                                            .filter(|t| !t.is_empty())
                                            .map(|t| t.to_string())
                                            .unwrap_or_else(|| format!("Ch. {}", ch_idx + 1));
                                        Some((ch_idx, clamped, ch_label))
                                    } else {
                                        None
                                    };
                                    if let Some((ch_idx, clamped, ch_label)) = preview {
                                        let bp = self.book_page_number_for(ch_idx, clamped);
                                        self.scrubber_preview = Some(format!("{} · p. {}", ch_label, bp));
                                    }
                                    self.persist_state();
                                    base_dirty = true;
                                }
                            }
                            HudAction::JumpBack => {
                                if let Some((ch, pg, _)) = self.jump_back_stack.pop() {
                                    self.goto_chapter(ch, false, Some(hw));
                                    if let Some(book) = &mut self.active_book {
                                        book.page_index = pg.min(book.pages.len().saturating_sub(1));
                                    }
                                    self.scrubber_preview = None;
                                    self.persist_state();
                                    base_dirty = true;
                                }
                            }
                            HudAction::CycleFooter => {
                                self.settings.footer_mode = (self.settings.footer_mode + 1) % 5;
                                self.invalidate_page_cache();
                                self.persist_state();
                                base_dirty = true;
                            }
                            HudAction::DismissHud => {
                                self.hud_visible = false;
                                self.scrubber_preview = None;
                            }
                        }
                        return TapOutcome {
                            dirty: true,
                            base_dirty,
                            feedback_rect: fb_rect,
                        };
                    }
                    return TapOutcome::default();
                }

                // Direct Top-Right Corner Dog-Ear bookmark toggle (120×120 target)
                if x >= self.width.saturating_sub(120) && y <= 120 {
                    self.toggle_current_bookmark();
                    return TapOutcome {
                        dirty: true,
                        base_dirty: true,
                        feedback_rect: None,
                    };
                }

                // Bottom footer tap zone: cycles Page / Ch time left / Book time left / Hidden / Hairline.
                // In Paper view the folio is centered, so cover both bottom-center and bottom-right
                // with a generous 96px bezel-friendly height.
                let footer_min_x = if self.settings.book_paper_mode {
                    self.width / 4
                } else {
                    self.width / 2
                };
                if y >= self.height.saturating_sub(96) && x >= footer_min_x {
                    self.settings.footer_mode = (self.settings.footer_mode + 1) % 5;
                    self.invalidate_page_cache();
                    self.persist_state();
                    return TapOutcome {
                        dirty: true,
                        base_dirty: true,
                        feedback_rect: None,
                    };
                }

                // Footnote superscript anchor hit-test (with ±12px touch slop)
                if let Some(book) = &self.active_book {
                    if let Some(page) = book.pages.get(book.page_index) {
                        let slop = 12u32;
                        for anchor in &page.footnotes {
                            let r = anchor.rect;
                            if x >= r.x.saturating_sub(slop)
                                && x <= r.x.saturating_add(r.w).saturating_add(slop)
                                && y >= r.y.saturating_sub(slop)
                                && y <= r.y.saturating_add(r.h).saturating_add(slop)
                            {
                                self.active_footnote =
                                    Some((format!("Note {}", anchor.id), anchor.text.clone()));
                                return TapOutcome {
                                    dirty: true,
                                    base_dirty: false,
                                    feedback_rect: None,
                                };
                            }
                        }

                        // Clickable in-book HTML TOC & internal hyperlinks
                        let link_target: Option<(usize, Rect)> =
                            book.pages.get(book.page_index).and_then(|page| {
                                let cur_ch = book.chapter_index;
                                let lslop = 8u32;
                                page.link_anchors.iter().find_map(|anchor| {
                                    let r = anchor.rect;
                                    if x >= r.x.saturating_sub(lslop)
                                        && x <= r.x.saturating_add(r.w).saturating_add(lslop)
                                        && y >= r.y.saturating_sub(lslop)
                                        && y <= r.y.saturating_add(r.h).saturating_add(lslop)
                                    {
                                        book.epub
                                            .resolve_internal_link_chapter(cur_ch, &anchor.href)
                                            .filter(|&tch| tch < book.epub.chapters.len())
                                            .map(|tch| (tch, r))
                                    } else {
                                        None
                                    }
                                })
                            });
                        if let Some((target_ch, anchor_rect)) = link_target {
                            self.push_jump_back();
                            self.goto_chapter(target_ch, false, Some(hw));
                            self.persist_state();
                            return TapOutcome {
                                dirty: true,
                                base_dirty: true,
                                feedback_rect: Some(anchor_rect),
                            };
                        }

                        // In-book map / illustration tap-to-zoom hit-test
                        let ix = x as i32;
                        let iy = y as i32;
                        for img in &page.images {
                            if ix >= img.x
                                && ix < img.x + img.width as i32
                                && iy >= img.y
                                && iy < img.y + img.height as i32
                            {
                                self.active_zoom_image = Some(ImageViewerState {
                                    bytes: img.bytes.clone(),
                                    zoom: 1.0,
                                    pan_x: 0,
                                    pan_y: 0,
                                    rotated_90: false,
                                    show_controls: true,
                                    last_viewport: None,
                                });
                                return TapOutcome {
                                    dirty: true,
                                    base_dirty: true,
                                    feedback_rect: None,
                                };
                            }
                        }
                    }
                }

                // One-handed & ergonomic reader tap-zone profiles (`settings.tap_profile`)
                match resolve_reader_tap_zone(
                    self.settings.tap_profile,
                    self.width,
                    self.height,
                    x,
                    y,
                ) {
                    ReaderTapZone::PrevPage => {
                        self.prev_page(Some(hw));
                        TapOutcome {
                            dirty: true,
                            base_dirty: true,
                            feedback_rect: None,
                        }
                    }
                    ReaderTapZone::NextPage => {
                        self.next_page(Some(hw));
                        TapOutcome {
                            dirty: true,
                            base_dirty: true,
                            feedback_rect: None,
                        }
                    }
                    ReaderTapZone::ToggleHud => {
                        self.hud_visible = true;
                        TapOutcome {
                            dirty: true,
                            base_dirty: false,
                            feedback_rect: None,
                        }
                    }
                }
            }
        }
    }

    /// Apply a settings sheet action and return `true` if the underlying base screen changed.
    fn apply_settings_action(&mut self, action: SettingsAction, hw: &mut dyn HardwareBackend) -> bool {
        let mut settings_changed = true;
        let mut base_dirty = false;
        match action {
            SettingsAction::SwitchTab(tab) => {
                self.settings_tab = tab;
                settings_changed = false;
            }
            SettingsAction::PrevFont => {
                self.cycle_font(-1, Some(hw));
                base_dirty = true;
            }
            SettingsAction::NextFont => {
                self.cycle_font(1, Some(hw));
                base_dirty = true;
            }
            SettingsAction::PrevUiFont => {
                self.cycle_ui_font(-1);
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::NextUiFont => {
                self.cycle_ui_font(1);
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::SetShelfListView(list) => {
                self.settings.shelf_list_view = list;
                self.shelf_state.view_mode = if list {
                    ShelfViewMode::List
                } else {
                    ShelfViewMode::Grid
                };
                self.shelf_state.page = 0;
                self.ensure_visible_covers();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::SetShelfGrid(n) => {
                self.settings.shelf_list_view = false;
                self.settings.shelf_grid = n;
                self.shelf_state.view_mode = ShelfViewMode::Grid;
                self.shelf_state.grid = ShelfGrid::from_count(n);
                self.shelf_state.page = 0;
                self.ensure_visible_covers();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::SetShelfListRows(n) => {
                self.settings.shelf_list_view = true;
                self.settings.shelf_list_rows = n;
                self.shelf_state.view_mode = ShelfViewMode::List;
                self.shelf_state.list_rows = n as usize;
                self.shelf_state.page = 0;
                self.ensure_visible_covers();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::DecreaseFontSize => {
                self.settings.font_size_px = (self.settings.font_size_px - 2.0).clamp(18.0, 64.0);
                self.settings.reading_profile = 0;
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::IncreaseFontSize => {
                self.settings.font_size_px = (self.settings.font_size_px + 2.0).clamp(18.0, 64.0);
                self.settings.reading_profile = 0;
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::DecreaseBold => {
                self.settings.bold_level = self.settings.bold_level.saturating_sub(1);
                self.settings.reading_profile = 0;
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::IncreaseBold => {
                self.settings.bold_level = (self.settings.bold_level + 1).min(5);
                self.settings.reading_profile = 0;
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::DecreaseLineHeight => {
                self.settings.line_height =
                    ((self.settings.line_height - 0.06) * 100.0).round() / 100.0;
                self.settings.line_height = self.settings.line_height.clamp(1.10, 2.00);
                self.settings.reading_profile = 0;
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::IncreaseLineHeight => {
                self.settings.line_height =
                    ((self.settings.line_height + 0.06) * 100.0).round() / 100.0;
                self.settings.line_height = self.settings.line_height.clamp(1.10, 2.00);
                self.settings.reading_profile = 0;
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::SetMargins(preset) => {
                let (mx, my) = preset.to_margins();
                self.settings.margin_x = mx;
                self.settings.margin_y = my;
                self.settings.reading_profile = 0;
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::ToggleJustify => {
                self.settings.justify = !self.settings.justify;
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::ToggleHyphenate => {
                self.settings.hyphenate = !self.settings.hyphenate;
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::SetBrightness(level) => {
                let v = level.min(24);
                self.settings.brightness = v;
                hw.set_brightness(v);
            }
            SettingsAction::SetWarmth(level) => {
                let v = level.min(24);
                self.settings.warmth = v;
                hw.set_warmth(v);
            }
            SettingsAction::ToggleDarkMode => {
                self.settings.dark_mode = !self.settings.dark_mode;
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::ToggleLandscape => {
                self.settings.landscape = !self.settings.landscape;
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                if self.screen == ActiveScreen::Shelf {
                    self.ensure_visible_covers();
                }
                base_dirty = true;
            }
            SettingsAction::ToggleLandscapeColumns => {
                self.settings.landscape_two_column = !self.settings.landscape_two_column;
                self.repaginate_current_chapter(true, Some(hw));
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::ToggleBookPaperMode => {
                self.settings.book_paper_mode = !self.settings.book_paper_mode;
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::ToggleSeriesStacks => {
                self.settings.shelf_stack_series = !self.settings.shelf_stack_series;
                self.shelf_state.page = 0;
                self.rebuild_visible_books();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::ApplyReadingProfile(p) => {
                match p {
                    1 => {
                        self.settings.font_size_px = 34.0;
                        self.settings.line_height = 1.40;
                        self.settings.margin_x = 72;
                        self.settings.margin_y = 84;
                        self.settings.bold_level = 1;
                        self.settings.dark_mode = false;
                        self.settings.reading_profile = 1;
                    }
                    2 => {
                        self.settings.font_size_px = 38.0;
                        self.settings.line_height = 1.48;
                        self.settings.margin_x = 64;
                        self.settings.margin_y = 78;
                        self.settings.bold_level = 2;
                        self.settings.reading_profile = 2;
                    }
                    3 => {
                        self.settings.font_size_px = 30.0;
                        self.settings.line_height = 1.32;
                        self.settings.margin_x = 48;
                        self.settings.margin_y = 64;
                        self.settings.bold_level = 1;
                        self.settings.reading_profile = 3;
                    }
                    _ => {
                        self.settings.reading_profile = 0;
                    }
                }
                self.repaginate_current_chapter(true, Some(hw));
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::CycleTapProfile => {
                self.settings.tap_profile = (self.settings.tap_profile + 1) % 4;
            }
            SettingsAction::CycleFooterMode => {
                self.settings.footer_mode = (self.settings.footer_mode + 1) % 5;
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::ToggleWifi => {
                self.settings_open = false;
                self.wifi_open = true;
                self.wifi_page = 0;
                self.wifi_status = query_wifi_status(hw.wifi_enabled(), true);
                settings_changed = false;
            }
            SettingsAction::ToggleUploadServer => {
                if self.upload_server.is_some() {
                    self.upload_server = None;
                } else {
                    let dir = self
                        .library_dir
                        .clone()
                        .or_else(default_library_dir)
                        .unwrap_or_else(|| PathBuf::from("."));
                    self.refresh_web_bridge();
                    match UploadServer::start(dir, Arc::clone(&self.web_bridge)) {
                        Ok(server) => self.upload_server = Some(server),
                        Err(err) => warn!("Failed to start WiFi upload server: {err}"),
                    }
                }
                settings_changed = false;
            }
            SettingsAction::TriggerSleepCover => {
                if self.screen == ActiveScreen::Reader && self.active_book.is_some() {
                    self.record_reading_session(false);
                }
                self.last_reading_tick = None;
                self.settings_open = false;
                self.hud_visible = false;
                self.sleeping = true;
                self.overlay_backdrop = None;
                hw.enter_sleep();
                base_dirty = true;
            }
            SettingsAction::Close => {
                self.settings_open = false;
                settings_changed = false;
            }
        }
        if settings_changed {
            self.persist_state();
        }
        base_dirty
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReaderTapZone {
    PrevPage,
    NextPage,
    ToggleHud,
}

fn resolve_reader_tap_zone(profile: u8, w: u32, h: u32, x: u32, y: u32) -> ReaderTapZone {
    let w = w.max(1);
    let h = h.max(1);
    match profile % 4 {
        // 1: Right-Hand — right 45% = NextPage, left 20% = PrevPage,
        //    bottom-right thumb back (y > 75% && 50% < x < 75%) = PrevPage, center = ToggleHud.
        1 => {
            if y > (h * 75) / 100 && x > (w * 50) / 100 && x < (w * 75) / 100 {
                ReaderTapZone::PrevPage
            } else if x < (w * 20) / 100 {
                ReaderTapZone::PrevPage
            } else if x >= (w * 55) / 100 {
                ReaderTapZone::NextPage
            } else {
                ReaderTapZone::ToggleHud
            }
        }
        // 2: Left-Hand — left 45% = NextPage, right 20% = PrevPage,
        //    bottom-left thumb back (y > 75% && 25% < x < 50%) = PrevPage, center = ToggleHud.
        2 => {
            if y > (h * 75) / 100 && x > (w * 25) / 100 && x < (w * 50) / 100 {
                ReaderTapZone::PrevPage
            } else if x >= (w * 80) / 100 {
                ReaderTapZone::PrevPage
            } else if x < (w * 45) / 100 {
                ReaderTapZone::NextPage
            } else {
                ReaderTapZone::ToggleHud
            }
        }
        // 3: Bottom-Thumb — bottom 35% right half = NextPage, bottom 35% left half = PrevPage,
        //    upper-right 25% = NextPage, upper-left 25% = PrevPage, upper-center = ToggleHud.
        3 => {
            if y >= (h * 65) / 100 {
                if x >= w / 2 {
                    ReaderTapZone::NextPage
                } else {
                    ReaderTapZone::PrevPage
                }
            } else if x >= (w * 75) / 100 {
                ReaderTapZone::NextPage
            } else if x < (w * 25) / 100 {
                ReaderTapZone::PrevPage
            } else {
                ReaderTapZone::ToggleHud
            }
        }
        // 0: Standard — left 28% = PrevPage, right 28% = NextPage, center = ToggleHud.
        _ => {
            let frac_x = (x as f32) / (w as f32);
            if frac_x < 0.28 {
                ReaderTapZone::PrevPage
            } else if frac_x > 0.72 {
                ReaderTapZone::NextPage
            } else {
                ReaderTapZone::ToggleHud
            }
        }
    }
}

fn default_fonts_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        PathBuf::from(r"C:\Users\aster\Downloads\fonts")
    }
    #[cfg(not(target_os = "windows"))]
    {
        PathBuf::from("/mnt/us/fonts")
    }
}

fn default_library_dir() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    {
        Some(PathBuf::from("/mnt/us/inkwell_books"))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let candidate = PathBuf::from(r"D:\Books_work\sun_eater_rebuild\clean_epub");
        if candidate.is_dir() {
            Some(candidate)
        } else {
            None
        }
    }
}

fn default_state_path() -> PathBuf {
    #[cfg(target_os = "linux")]
    {
        PathBuf::from("/mnt/us/extensions/inkwell/state.json")
    }
    #[cfg(not(target_os = "linux"))]
    {
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            if !local_app_data.is_empty() {
                return PathBuf::from(local_app_data)
                    .join("inkwell")
                    .join("state.json");
            }
        }
        PathBuf::from("inkwell_state.json")
    }
}

fn parse_series_from_filename(path: &Path) -> (Option<String>, Option<f32>) {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return (None, None);
    };
    let trimmed = stem.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let tag = rest[..end].trim();
            if tag.is_empty() {
                return (None, None);
            }
            if let Some((series_part, idx_part)) = tag.rsplit_once(char::is_whitespace) {
                if let Ok(idx) = idx_part.trim().parse::<f32>() {
                    let s = series_part.trim();
                    if !s.is_empty() {
                        return (Some(s.to_string()), Some(idx));
                    }
                }
            }
            return (Some(tag.to_string()), None);
        }
    }
    (None, None)
}

fn scan_library_cached(dir: &Path, index_path: &Path) -> Vec<BookEntry> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("epub"))
                    .unwrap_or(false)
            {
                paths.push(p);
            }
        }
    }
    paths.sort();

    let prev_index = load_library_index(index_path);
    let mut next_index: HashMap<String, CachedBookRecord> = HashMap::with_capacity(paths.len());
    let mut index_dirty = false;
    let mut books = Vec::with_capacity(paths.len());

    for (i, path) in paths.into_iter().enumerate() {
        let key = path.to_string_lossy().into_owned();
        let (mtime_secs, size) = match std::fs::metadata(&path) {
            Ok(meta) => {
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                (mtime, meta.len())
            }
            Err(_) => (0, 0),
        };

        if let Some(cached) = prev_index.get(&key) {
            if cached.mtime_secs == mtime_secs && cached.size == size {
                let mut entry = cached.entry.clone();
                entry.id = format!("book-{i}");
                entry.path = path;
                entry.cover_bytes = None;
                entry.last_chapter = 0;
                entry.last_page = 0;
                entry.progress_percent = 0;
                entry.finished = false;
                entry.total_seconds_read = 0;
                entry.last_opened_unix = 0;
                next_index.insert(
                    key,
                    CachedBookRecord {
                        mtime_secs,
                        size,
                        entry: entry.clone(),
                    },
                );
                books.push(entry);
                continue;
            }
        }

        index_dirty = true;
        match EpubBook::open_metadata(&path) {
            Ok(meta) => {
                let (fn_series, fn_idx) = parse_series_from_filename(&path);
                let series = meta.series.or(fn_series);
                let series_index = meta.series_index.or(fn_idx);
                let entry = BookEntry {
                    id: format!("book-{i}"),
                    title: meta.title,
                    author: meta.author,
                    series,
                    series_index,
                    language: meta.language,
                    path,
                    cover_bytes: None,
                    last_chapter: 0,
                    last_page: 0,
                    stack_count: 0,
                    stack_finished_count: 0,
                    is_up_next: false,
                    progress_percent: 0,
                    finished: false,
                    total_seconds_read: 0,
                    last_opened_unix: 0,
                    my_rating: 0,
                    community_rating: None,
                };
                next_index.insert(
                    key,
                    CachedBookRecord {
                        mtime_secs,
                        size,
                        entry: entry.clone(),
                    },
                );
                books.push(entry);
            }
            Err(err) => {
                warn!("Skipping unreadable EPUB {}: {err}", path.display());
            }
        }
    }

    if index_dirty || next_index.len() != prev_index.len() {
        save_library_index(index_path, &next_index);
    }

    // Sort cleanly by (series, series_index, title)
    books.sort_by(|a, b| {
        let sa = a.series.as_deref().unwrap_or("").to_ascii_lowercase();
        let sb = b.series.as_deref().unwrap_or("").to_ascii_lowercase();
        sa.cmp(&sb)
            .then_with(|| {
                a.series_index
                    .unwrap_or(f32::MAX)
                    .partial_cmp(&b.series_index.unwrap_or(f32::MAX))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase()))
    });

    books
}

fn book_entry_from_path(path: &Path) -> Result<BookEntry> {
    let meta = EpubBook::open_metadata(path)?;
    let (fn_series, fn_idx) = parse_series_from_filename(path);
    Ok(BookEntry {
        id: "cli-book".to_string(),
        title: meta.title,
        author: meta.author,
        series: meta.series.or(fn_series),
        series_index: meta.series_index.or(fn_idx),
        language: meta.language,
        path: path.to_path_buf(),
        cover_bytes: None,
        last_chapter: 0,
        last_page: 0,
        stack_count: 0,
        stack_finished_count: 0,
        is_up_next: false,
        progress_percent: 0,
        finished: false,
        total_seconds_read: 0,
        last_opened_unix: 0,
        my_rating: 0,
        community_rating: None,
    })
}

fn save_gray_png(buf: &GrayBuffer, out_path: &Path) -> Result<()> {
    let img = GrayImage::from_raw(buf.width, buf.height, buf.pixels.clone())
        .ok_or_else(|| anyhow!("GrayBuffer dimensions do not match pixel count"))?;
    if let Some(parent) = out_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    img.save(out_path)
        .with_context(|| format!("Failed to save PNG to {}", out_path.display()))?;
    Ok(())
}

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let cli = Cli::parse();

    let fonts_dir = cli.fonts.clone().unwrap_or_else(default_fonts_dir);
    let mut base_fonts = FontStore::new();
    let loaded_fonts = base_fonts.load_dir(&fonts_dir);
    info!(
        "Loaded {} font files from {} ({} families)",
        loaded_fonts,
        fonts_dir.display(),
        base_fonts.available_families().len()
    );

    let ui_font = UiFont::discover(Some(&fonts_dir));

    let fictionary_db = match cli.fictionary.as_deref() {
        Some(path) => match FictionaryDb::open(path) {
            Ok(db) => {
                info!("Opened Fictionary DB: {}", path.display());
                Some(db)
            }
            Err(err) => {
                warn!("Could not open Fictionary DB: {err}");
                None
            }
        },
        None => None,
    };

    let is_headless = cli.render_png.is_some();
    let state_path = if is_headless {
        None
    } else {
        Some(cli.state.clone().unwrap_or_else(default_state_path))
    };
    let library_index_path = library_index_path_for(state_path.as_deref());

    let persisted = match &state_path {
        Some(path) => load_persisted_state(path),
        None => PersistedState::default(),
    };

    let library_dir = cli.library.clone().or_else(default_library_dir);
    let mut books = match library_dir.as_deref() {
        Some(dir) if !is_headless || cli.show_shelf || cli.book.is_none() => {
            let scanned = scan_library_cached(dir, &library_index_path);
            info!("Scanned {} EPUB books from {}", scanned.len(), dir.display());
            scanned
        }
        _ => Vec::new(),
    };

    let book_metadata_path = state_path
        .as_deref()
        .and_then(|p| p.parent())
        .map(|d| d.join("book_metadata.json"));
    let book_metadata = book_metadata_path
        .as_deref()
        .map(load_book_metadata)
        .unwrap_or_default();

    for entry in &mut books {
        let key = entry.path.to_string_lossy();
        if let Some(&(ch, pg)) = persisted.book_progress.get(key.as_ref()) {
            entry.last_chapter = ch;
            entry.last_page = pg;
        }
        if let Some(st) = persisted.book_stats.get(key.as_ref()) {
            entry.progress_percent = st.progress_percent;
            entry.finished = st.finished;
            entry.total_seconds_read = st.total_seconds_read;
            entry.last_opened_unix = st.last_opened_unix;
            entry.my_rating = st.my_rating;
        }
        if let Some(stem) = entry.path.file_stem().and_then(|s| s.to_str()) {
            if let Some(meta) = book_metadata.get(stem) {
                if let Some(r) = meta.community_rating.filter(|&v| v > 0.0) {
                    entry.community_rating = Some(r);
                }
            }
        }
    }

    let mut settings = persisted.settings;
    if cli.dark {
        settings.dark_mode = true;
    }

    let ui_font = settings
        .ui_font_family
        .as_deref()
        .and_then(|fam| load_ui_font_for_family(&base_fonts, fam))
        .or(ui_font);

    let settings_tab = match cli.settings_tab.trim().to_ascii_lowercase().as_str() {
        "display" => SettingsTab::Display,
        _ => SettingsTab::Type,
    };

    let last_book_path = persisted.last_book_path;
    let library_watcher = if !is_headless {
        library_dir.as_deref().map(LibraryWatcher::new)
    } else {
        None
    };

    let page_cache = Arc::new(Mutex::new(HashMap::new()));
    let page_cache_order = Arc::new(Mutex::new(Vec::new()));
    let page_cache_gen = Arc::new(AtomicU64::new(1));
    let prerender_tx = if !is_headless {
        spawn_prerender_worker(
            Arc::clone(&page_cache),
            Arc::clone(&page_cache_order),
            Arc::clone(&page_cache_gen),
        )
    } else {
        None
    };

    let init_wifi = settings.wifi_enabled;
    let init_ex_libris = settings.ex_libris_name.clone();
    let init_w = if settings.landscape && is_headless {
        DEFAULT_HEIGHT
    } else {
        DEFAULT_WIDTH
    };
    let init_h = if settings.landscape && is_headless {
        DEFAULT_WIDTH
    } else {
        DEFAULT_HEIGHT
    };

    let mut app = AppState {
        width: init_w,
        height: init_h,
        screen: ActiveScreen::Shelf,
        library_dir,
        library_index_path,
        library_watcher,
        upload_server: None,
        books,
        visible_books: Vec::new(),
        cover_cache: HashMap::new(),
        shelf_state: ShelfState {
            view_mode: if settings.shelf_list_view {
                ShelfViewMode::List
            } else {
                ShelfViewMode::Grid
            },
            grid: ShelfGrid::from_count(settings.shelf_grid),
            list_rows: (settings.shelf_list_rows as usize).clamp(4, 12),
            ..ShelfState::default()
        },
        pre_filter_page: 0,
        keyboard_open: false,
        filter_picker: None,
        filter_page: 0,
        filter_search_query: String::new(),
        filter_options: Vec::new(),
        book_search_mode: false,
        book_search_query: String::new(),
        book_search_results: Vec::new(),
        active_book: None,
        active_fonts: base_fonts.clone(),
        font_families: base_fonts.available_families(),
        base_fonts,
        ui_font,
        settings,
        supports_warmth: true,
        is_charging: false,
        wifi_enabled: init_wifi,
        wifi_open: false,
        wifi_status: WifiStatus::default(),
        wifi_page: 0,
        wifi_password_target: None,
        wifi_password_input: String::new(),
        stats_open: false,
        cached_clock_text: format_local_clock(persisted.tz_offset_secs),
        cached_clock_at: Instant::now(),
        tz_offset_atomic: {
            let atom = Arc::new(AtomicI64::new(
                persisted.tz_offset_secs.unwrap_or(TZ_OFFSET_UNSET),
            ));
            if init_wifi && cli.render_png.is_none() {
                spawn_tz_sync(Arc::clone(&atom));
            }
            atom
        },
        state_path,
        book_metadata_path,
        book_metadata,
        hardcover_token: persisted.hardcover_token.clone(),
        web_bridge: Arc::new(Mutex::new(WebSyncBridge {
            hardcover_token: persisted.hardcover_token,
            goodreads_csv: String::new(),
            bookmarks_markdown: String::new(),
            ex_libris_name: init_ex_libris,
            ex_libris_updated: false,
            token_updated: false,
            fetch_ratings_requested: false,
        })),
        pending_hc_ratings: Arc::new(Mutex::new(None)),
        book_progress: persisted.book_progress,
        book_stats: persisted.book_stats,
        daily_stats: persisted.daily_stats,
        book_bookmarks: persisted.book_bookmarks,
        last_book_path: last_book_path.clone(),
        last_page_turn: Instant::now(),
        last_reading_tick: None,
        secs_per_page_ema: persisted.secs_per_page_ema.clamp(8.0, 180.0),
        hud_visible: false,
        hud_show_author: false,
        jump_back_stack: Vec::new(),
        ribbon_pos: None,
        scrubber_preview: None,
        show_colophon: false,
        settings_open: cli.show_settings,
        settings_tab,
        show_toc: false,
        toc_tab: TocTab::Chapters,
        toc_page: 0,
        book_detail_idx: None,
        book_detail_description: None,
        sleeping: cli.sleep_cover,
        fictionary_db,
        active_fictionary: None,
        active_footnote: None,
        ref_peek: None,
        previously_card: None,
        active_zoom_image: None,
        page_cache,
        page_cache_order,
        page_cache_gen,
        prerender_tx,
        overlay_backdrop: None,
        last_overlay_rect: None,
        reader_turn_count: 0,
    };
    app.rebuild_visible_books();

    if let Some(book_path) = cli.book.as_deref() {
        let entry = book_entry_from_path(book_path)?;
        app.open_book_entry(entry, None)?;
        if cli.chapter > 0 {
            app.goto_chapter(cli.chapter, false, None);
        }
        if cli.page > 0 || is_headless {
            if let Some(book) = &mut app.active_book {
                book.page_index = cli.page.min(book.pages.len().saturating_sub(1));
            }
        }
        if cli.show_toc {
            let rows = app.toc_rows();
            let cur_ch = app
                .active_book
                .as_ref()
                .map(|b| b.chapter_index)
                .unwrap_or(0);
            app.toc_page = page_for_chapter(&rows, cur_ch);
            app.show_toc = true;
            app.settings_open = false;
            app.hud_visible = false;
        }
    } else if !is_headless {
        if let Some(last_path) = last_book_path.as_deref() {
            let path = Path::new(last_path);
            if path.is_file() {
                if let Ok(entry) = book_entry_from_path(path) {
                    if let Err(err) = app.open_book_entry(entry, None) {
                        warn!("Failed to restore last book {}: {err}", path.display());
                    }
                }
            }
        }
    }

    // --- Headless PNG render mode ---
    if let Some(out_png) = cli.render_png.as_deref() {
        if cli.show_shelf {
            app.screen = ActiveScreen::Shelf;
            app.sleeping = false;
        } else if app.active_book.is_none() {
            if let Some(first) = app.books.first().cloned() {
                app.open_book_entry(first, None)?;
                if cli.chapter > 0 {
                    app.goto_chapter(cli.chapter, false, None);
                }
                if let Some(book) = &mut app.active_book {
                    book.page_index = cli.page.min(book.pages.len().saturating_sub(1));
                }
            } else {
                return Err(anyhow!(
                    "No --book specified and no EPUBs found in library for --render-png"
                ));
            }
        }

        app.sleeping = cli.sleep_cover;
        app.settings_open = cli.show_settings;
        if cli.show_toc && app.active_book.is_some() {
            let rows = app.toc_rows();
            let cur_ch = app
                .active_book
                .as_ref()
                .map(|b| b.chapter_index)
                .unwrap_or(0);
            app.toc_page = page_for_chapter(&rows, cur_ch);
            app.show_toc = true;
            app.settings_open = false;
            app.hud_visible = false;
        }

        let mut buf = GrayBuffer::new(app.width, app.height, 255);
        app.render(&mut buf, 94);
        if cli.dark && !cli.sleep_cover {
            buf.invert();
        }
        buf.quantize_4bit();
        save_gray_png(&buf, out_png)?;
        info!(
            "Rendered {}x{} grayscale PNG to {}",
            buf.width,
            buf.height,
            out_png.display()
        );
        return Ok(());
    }

    // --- Interactive mode (Native Kindle Linux HAL vs. Desktop Simulator) ---
    let init_b = app.settings.brightness;
    let init_warmth = app.settings.warmth;

    #[cfg(target_os = "linux")]
    {
        let full_refresh_every = app.settings.full_refresh_every;
        inkwell_hal::kindle::run_kindle(
            init_b,
            init_warmth,
            full_refresh_every,
            move |event, buf, hw| app.handle_event(event, buf, hw),
        )
    }

    #[cfg(not(target_os = "linux"))]
    {
        inkwell_hal::simulator::run_simulator(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            "Inkwell — Native E-Ink Reader",
            init_b,
            init_warmth,
            move |event, buf, hw| app.handle_event(event, buf, hw),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_state_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "inkwell_state_test_{}",
            std::process::id()
        ));
        let path = dir.join("state.json");
        let _ = std::fs::remove_dir_all(&dir);

        let mut progress = HashMap::new();
        progress.insert("/mnt/us/inkwell_books/sample.epub".to_string(), (3, 12));

        let mut bookmarks = HashMap::new();
        bookmarks.insert(
            "/mnt/us/inkwell_books/sample.epub".to_string(),
            vec![(3, 12, "Chapter 4 · p.13".to_string())],
        );

        let mut settings = ReaderSettings::default();
        settings.font_size_px = 38.0;
        settings.dark_mode = true;
        settings.brightness = 18;
        settings.warmth = 10;
        settings.landscape = true;
        settings.footer_mode = 2;

        let mut book_stats = HashMap::new();
        book_stats.insert(
            "/mnt/us/inkwell_books/sample.epub".to_string(),
            BookProgress {
                progress_percent: 42,
                finished: false,
                total_seconds_read: 1860,
                pages_read: 28,
                finished_unix: 0,
                last_opened_unix: 1_700_000_000,
                my_rating: 5,
                highlights: Vec::new(),
            },
        );
        let mut daily_stats = BTreeMap::new();
        daily_stats.insert(
            "2026-12-07".to_string(),
            DailyReadingStat {
                seconds: 1860,
                pages: 28,
            },
        );

        let original = PersistedState {
            settings,
            book_progress: progress,
            book_stats,
            last_book_path: Some("/mnt/us/inkwell_books/sample.epub".to_string()),
            book_bookmarks: bookmarks,
            secs_per_page_ema: 38.5,
            tz_offset_secs: Some(-21_600),
            daily_stats,
            hardcover_token: None,
        };

        save_persisted_state(&path, &original);
        let loaded = load_persisted_state(&path);

        assert_eq!(loaded.settings.font_size_px, 38.0);
        assert!(loaded.settings.dark_mode);
        assert!(loaded.settings.landscape);
        assert_eq!(loaded.settings.footer_mode, 2);
        assert_eq!(loaded.settings.brightness, 18);
        assert_eq!(loaded.settings.warmth, 10);
        assert_eq!(loaded.secs_per_page_ema, 38.5);
        assert_eq!(
            loaded
                .book_progress
                .get("/mnt/us/inkwell_books/sample.epub")
                .copied(),
            Some((3, 12))
        );
        assert_eq!(
            loaded
                .book_stats
                .get("/mnt/us/inkwell_books/sample.epub")
                .map(|s| (s.progress_percent, s.total_seconds_read, s.pages_read)),
            Some((42, 1860, 28))
        );
        assert_eq!(
            loaded.daily_stats.get("2026-12-07").copied(),
            Some(DailyReadingStat {
                seconds: 1860,
                pages: 28
            })
        );
        assert_eq!(
            loaded
                .book_bookmarks
                .get("/mnt/us/inkwell_books/sample.epub")
                .map(|v| v.len()),
            Some(1)
        );
        assert_eq!(
            loaded.last_book_path.as_deref(),
            Some("/mnt/us/inkwell_books/sample.epub")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn one_handed_tap_zone_profiles() {
        let w = 1000u32;
        let h = 1400u32;

        // Profile 0: Standard (left 28% prev, right 28% next, center HUD)
        assert_eq!(resolve_reader_tap_zone(0, w, h, 100, 700), ReaderTapZone::PrevPage);
        assert_eq!(resolve_reader_tap_zone(0, w, h, 500, 700), ReaderTapZone::ToggleHud);
        assert_eq!(resolve_reader_tap_zone(0, w, h, 850, 700), ReaderTapZone::NextPage);

        // Profile 1: Right-Hand
        assert_eq!(resolve_reader_tap_zone(1, w, h, 150, 700), ReaderTapZone::PrevPage);
        assert_eq!(resolve_reader_tap_zone(1, w, h, 400, 700), ReaderTapZone::ToggleHud);
        assert_eq!(resolve_reader_tap_zone(1, w, h, 650, 700), ReaderTapZone::NextPage);
        assert_eq!(resolve_reader_tap_zone(1, w, h, 620, 1200), ReaderTapZone::PrevPage);

        // Profile 2: Left-Hand
        assert_eq!(resolve_reader_tap_zone(2, w, h, 300, 700), ReaderTapZone::NextPage);
        assert_eq!(resolve_reader_tap_zone(2, w, h, 600, 700), ReaderTapZone::ToggleHud);
        assert_eq!(resolve_reader_tap_zone(2, w, h, 850, 700), ReaderTapZone::PrevPage);
        assert_eq!(resolve_reader_tap_zone(2, w, h, 380, 1200), ReaderTapZone::PrevPage);

        // Profile 3: Bottom-Thumb
        assert_eq!(resolve_reader_tap_zone(3, w, h, 200, 1200), ReaderTapZone::PrevPage);
        assert_eq!(resolve_reader_tap_zone(3, w, h, 800, 1200), ReaderTapZone::NextPage);
        assert_eq!(resolve_reader_tap_zone(3, w, h, 500, 400), ReaderTapZone::ToggleHud);
        assert_eq!(resolve_reader_tap_zone(3, w, h, 100, 400), ReaderTapZone::PrevPage);
        assert_eq!(resolve_reader_tap_zone(3, w, h, 900, 400), ReaderTapZone::NextPage);
    }
}
