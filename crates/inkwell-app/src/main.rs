//! Inkwell — Native E-Ink Reader Application (CLI, Headless PNG Renderer & Interactive Simulator).

mod upload_server;

use anyhow::{anyhow, Context, Result};
use clap::Parser;
use image::GrayImage;
use inkwell_core::{
    BookEntry, GrayBuffer, HardwareBackend, InputEvent, ReaderSettings, Rect, RefreshMode,
    DEFAULT_HEIGHT, DEFAULT_WIDTH,
};
use inkwell_epub::EpubBook;
use inkwell_hal::kindle::LibraryWatcher;
use inkwell_hal::sleep_cover::{render_cover_fullscreen, render_image_zoomed};
use inkwell_hal::SimFrameState;
use inkwell_typeset::{paginate_chapter, render_page, FontStore, RenderedPage};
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
    hit_rect as hud_hit_rect, hit_test as hud_hit_test, render_editorial_sleep, render_reader_hud,
    HudAction, ReaderHudState,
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
use inkwell_ui::toc_sheet::{
    bookmarks_hit_rect, bookmarks_hit_test, hit_rect as toc_hit_rect, hit_test as toc_hit_test,
    page_for_chapter, render_bookmarks_sheet, render_toc_sheet, BookmarkRow, TocAction, TocRow,
    TOC_ROWS_PER_PAGE,
};
use inkwell_ui::UiFont;
use log::{info, warn};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use upload_server::UploadServer;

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

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    settings: ReaderSettings,
    #[serde(default)]
    book_progress: HashMap<String, (usize, usize)>,
    #[serde(default)]
    last_book_path: Option<String>,
    #[serde(default)]
    book_bookmarks: HashMap<String, Vec<(usize, usize, String)>>,
    #[serde(default = "default_secs_per_page")]
    secs_per_page_ema: f32,
    #[serde(default)]
    tz_offset_secs: Option<i64>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            settings: ReaderSettings::default(),
            book_progress: HashMap::new(),
            last_book_path: None,
            book_bookmarks: HashMap::new(),
            secs_per_page_ema: default_secs_per_page(),
            tz_offset_secs: None,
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
    cached_clock_text: String,
    cached_clock_at: Instant,
    tz_offset_atomic: Arc<AtomicI64>,
    state_path: Option<PathBuf>,
    book_progress: HashMap<String, (usize, usize)>,
    book_bookmarks: HashMap<String, Vec<(usize, usize, String)>>,
    last_book_path: Option<String>,
    last_page_turn: Instant,
    secs_per_page_ema: f32,
    hud_visible: bool,
    hud_show_author: bool,
    settings_open: bool,
    settings_tab: SettingsTab,
    show_toc: bool,
    toc_show_bookmarks: bool,
    toc_page: usize,
    sleeping: bool,
    fictionary_db: Option<FictionaryDb>,
    active_fictionary: Option<FictionaryEntry>,
    active_footnote: Option<(String, String)>,
    active_zoom_image: Option<(Vec<u8>, bool, i32, i32)>,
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

    fn persist_state(&mut self) {
        if let Some(book) = &self.active_book {
            let key = book.entry.path.to_string_lossy().into_owned();
            let pos = (book.chapter_index, book.page_index);
            self.book_progress.insert(key.clone(), pos);
            self.last_book_path = Some(key);
            for entry in &mut self.books {
                if entry.path == book.entry.path {
                    entry.last_chapter = pos.0;
                    entry.last_page = pos.1;
                }
            }
        }
        if let Some(path) = &self.state_path {
            let persisted = PersistedState {
                settings: self.settings.clone(),
                book_progress: self.book_progress.clone(),
                last_book_path: self.last_book_path.clone(),
                book_bookmarks: self.book_bookmarks.clone(),
                secs_per_page_ema: self.secs_per_page_ema,
                tz_offset_secs: self.current_tz_offset(),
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
                    ShelfFilter::Reading => b.last_chapter > 0 || b.last_page > 0,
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
                    a.title.to_ascii_lowercase().cmp(&b.title.to_ascii_lowercase())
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

        let per_page = self.shelf_state.items_per_page().max(1);
        let total_pages = filtered.len().div_ceil(per_page).max(1);
        if self.shelf_state.page >= total_pages {
            self.shelf_state.page = 0;
        }
        self.visible_books = filtered;
        self.ensure_visible_covers();
    }

    fn ensure_visible_covers(&mut self) {
        if self.visible_books.is_empty() {
            return;
        }
        let per_page = self.shelf_state.items_per_page().max(1);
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
                let key = entry.path.to_string_lossy();
                if let Some(&(ch, pg)) = self.book_progress.get(key.as_ref()) {
                    entry.last_chapter = ch;
                    entry.last_page = pg;
                }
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
        self.settings_open = false;
        self.show_toc = false;
        self.toc_show_bookmarks = false;
        self.toc_page = 0;
        self.book_search_mode = false;
        self.active_fictionary = None;
        self.active_footnote = None;
        self.active_zoom_image = None;
        self.last_page_turn = Instant::now();
        self.invalidate_page_cache();
        self.overlay_backdrop = None;
        self.last_overlay_rect = None;
        self.reader_turn_count = 0;
        self.persist_state();
        Ok(())
    }

    fn toc_rows(&self) -> Vec<TocRow> {
        let Some(book) = &self.active_book else {
            return Vec::new();
        };
        if !book.epub.toc.is_empty() {
            return book
                .epub
                .toc
                .iter()
                .map(|item| TocRow {
                    label: item.label.clone(),
                    chapter_index: item.chapter_index,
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
            })
            .collect()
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
        self.record_page_turn_timing();
        let mut advanced_in_chapter = false;
        let mut next_ch = None;
        if let Some(book) = &mut self.active_book {
            if book.page_index + 1 < book.pages.len() {
                book.page_index += 1;
                advanced_in_chapter = true;
            } else if book.chapter_index + 1 < book.epub.chapters.len() {
                next_ch = Some(book.chapter_index + 1);
            }
        }
        if let Some(ch) = next_ch {
            self.goto_chapter(ch, false, hw);
        } else if advanced_in_chapter {
            self.persist_state();
        }
    }

    fn prev_page(&mut self, hw: Option<&mut dyn HardwareBackend>) {
        self.last_page_turn = Instant::now();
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
            || self.filter_picker.is_some()
            || self.keyboard_open
            || self.active_fictionary.is_some()
            || self.active_footnote.is_some()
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
            let top = 140u32.min(h.saturating_sub(320));
            add(Rect {
                x: 0,
                y: top,
                w,
                h: h.saturating_sub(top),
            });
        }
        if self.filter_picker.is_some() {
            let top = 106u32.min(h);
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

        let footer_override = match self.settings.footer_mode % 4 {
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
                Some(format!("~{mins}m left in ch"))
            }
            2 => {
                let rem_pages = pages_in_book.saturating_sub(page_in_book);
                let total_mins =
                    ((rem_pages as f32 * self.secs_per_page_ema) / 60.0).round() as u32;
                let h = total_mins / 60;
                let m = total_mins % 60;
                if h > 0 {
                    Some(format!("~{h}h {m}m left in book"))
                } else {
                    Some(format!("~{m}m left in book"))
                }
            }
            _ => Some(String::new()),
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
        }
    }

    fn hud_state(&self, battery_percent: u8) -> ReaderHudState {
        let Some(book) = &self.active_book else {
            return ReaderHudState::default();
        };
        self.hud_state_for_page(book.chapter_index, book.page_index, battery_percent, self.hud_visible)
    }

    /// Render only the clean base screen (Sleep Cover, Zoomed Image, Shelf, or Reader page + minimalist footer),
    /// using the speculative `N±1` page cache on hits.
    fn render_base(&mut self, buf: &mut GrayBuffer, battery_percent: u8) {
        if self.sleeping {
            if self.settings.display_cover_on_sleep {
                if let Some(book) = &self.active_book {
                    if let Some(cover) = book.epub.cover.as_deref() {
                        if render_cover_fullscreen(cover, buf).is_ok() {
                            return;
                        }
                    }
                } else if let Some(last) = self.last_read_entry() {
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

        if let Some((ref bytes, zoom_2x, pan_x, pan_y)) = self.active_zoom_image {
            if render_image_zoomed(bytes, buf, zoom_2x, pan_x, pan_y).is_ok() {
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

        if self.show_toc {
            if let Some(book) = &self.active_book {
                if self.toc_show_bookmarks {
                    let bms = self.current_bookmark_rows();
                    render_bookmarks_sheet(buf, self.ui_font.as_ref(), &bms, self.toc_page);
                } else {
                    let rows = self.toc_rows();
                    render_toc_sheet(
                        buf,
                        self.ui_font.as_ref(),
                        &rows,
                        book.chapter_index,
                        self.toc_page,
                    );
                }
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

        if self.keyboard_open {
            if self.book_search_mode {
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
                        hw.wake();
                        dirty = true;
                        base_dirty = true;
                    }
                    _ => {}
                }
            } else {
                match ev {
                    InputEvent::Quit => {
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
                        self.sleeping = true;
                        self.settings_open = false;
                        self.show_toc = false;
                        self.hud_visible = false;
                        self.keyboard_open = false;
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
                        if self.active_zoom_image.is_some() {
                            self.active_zoom_image = None;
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
                            let count = if self.toc_show_bookmarks {
                                self.current_bookmark_rows().len()
                            } else {
                                self.toc_rows().len()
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
                        {
                            let per_page = self.shelf_state.items_per_page().max(1);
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
                        if self.active_zoom_image.is_some() {
                            self.active_zoom_image = None;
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
                        {
                            if self.shelf_state.page > 0 {
                                self.shelf_state.page -= 1;
                                self.ensure_visible_covers();
                                dirty = true;
                                base_dirty = true;
                            }
                        }
                    }
                    InputEvent::LongPress { .. } => {
                        if self.screen == ActiveScreen::Reader
                            && !self.settings_open
                            && !self.show_toc
                            && self.active_zoom_image.is_none()
                        {
                            if let Some(db) = &self.fictionary_db {
                                let series = self
                                    .active_book
                                    .as_ref()
                                    .and_then(|b| b.entry.series.as_deref());
                                let probe_terms = ["Palatine", "Cielcin", "Sollan", "Imperator"];
                                for term in &probe_terms {
                                    if let Some(hit) = db.lookup(term, series) {
                                        self.active_fictionary = Some(hit);
                                        dirty = true;
                                        break;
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
        // 0. Full-screen zoomed map / illustration viewer takes top priority
        if let Some((_, ref mut zoom_2x, ref mut pan_x, ref mut pan_y)) = self.active_zoom_image {
            if x >= self.width.saturating_sub(120) && y <= 120 {
                self.active_zoom_image = None;
            } else if *zoom_2x {
                let left_edge = self.width / 4;
                let right_edge = (self.width * 3) / 4;
                let top_edge = self.height / 4;
                let bottom_edge = (self.height * 3) / 4;
                if x < left_edge {
                    *pan_x -= 220;
                } else if x > right_edge {
                    *pan_x += 220;
                } else if y < top_edge {
                    *pan_y -= 220;
                } else if y > bottom_edge {
                    *pan_y += 220;
                } else {
                    *zoom_2x = false;
                    *pan_x = 0;
                    *pan_y = 0;
                }
            } else {
                *zoom_2x = true;
                *pan_x = 0;
                *pan_y = 0;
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

        // 1b. On-screen search keyboard overlay (In-Book Search, Filter Picker, or Library Shelf)
        if self.keyboard_open {
            let fb_rect = keyboard_hit_rect(self.width, self.height, x, y);
            if let Some(action) = keyboard_hit_test(self.width, self.height, x, y) {
                let mut base_dirty = false;
                if self.book_search_mode {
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

        // 1c. Author / Series filter picker (or In-Book Search results) overlay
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
                            self.shelf_state.page = 0;
                            self.filter_picker = None;
                            self.filter_search_query.clear();
                            self.rebuild_visible_books();
                            base_dirty = true;
                        }
                        FilterSheetAction::SelectValue(val) => {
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

        // 2. Table of Contents / Bookmarks drawer
        if self.show_toc {
            let (act, fb_rect, total_items) = if self.toc_show_bookmarks {
                let bms = self.current_bookmark_rows();
                (
                    bookmarks_hit_test(self.width, self.height, x, y, &bms, self.toc_page),
                    bookmarks_hit_rect(self.width, self.height, x, y, &bms, self.toc_page),
                    bms.len(),
                )
            } else {
                let rows = self.toc_rows();
                (
                    toc_hit_test(self.width, self.height, x, y, &rows, self.toc_page),
                    toc_hit_rect(self.width, self.height, x, y, &rows, self.toc_page),
                    rows.len(),
                )
            };
            if let Some(action) = act {
                let mut base_dirty = false;
                match action {
                    TocAction::SelectChapter(ch) => {
                        self.goto_chapter(ch, false, Some(hw));
                        self.show_toc = false;
                        base_dirty = true;
                    }
                    TocAction::SelectBookmark(ch, pg) => {
                        self.goto_chapter(ch, false, Some(hw));
                        if let Some(book) = &mut self.active_book {
                            book.page_index = pg.min(book.pages.len().saturating_sub(1));
                        }
                        self.show_toc = false;
                        self.persist_state();
                        base_dirty = true;
                    }
                    TocAction::SwitchTab(show_bm) => {
                        self.toc_show_bookmarks = show_bm;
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

        // 3. Fictionary / Footnote card dismissal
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
                            self.open_book_by_index(idx, Some(hw));
                            base_dirty = true;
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
                        ShelfAction::ToggleReadingFilter => {
                            self.shelf_state.filter =
                                if self.shelf_state.filter == ShelfFilter::Reading {
                                    ShelfFilter::All
                                } else {
                                    ShelfFilter::Reading
                                };
                            self.shelf_state.page = 0;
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
                            let per_page = self.shelf_state.items_per_page().max(1);
                            let sort_mode = self.shelf_state.sort;
                            if let Some(idx) = self.visible_books.iter().position(|b| {
                                let key = match sort_mode {
                                    ShelfSort::Author => normalize_author(&b.author),
                                    _ => b.title.trim().to_string(),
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
                            let per_page = self.shelf_state.items_per_page().max(1);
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
                if self.hud_visible {
                    let hud = self.hud_state(hw.battery_percent());
                    let fb_rect = hud_hit_rect(self.width, self.height, &hud, x, y);
                    if let Some(action) = hud_hit_test(self.width, self.height, &hud, x, y) {
                        let mut base_dirty = false;
                        match action {
                            HudAction::BackToLibrary => {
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
                                self.toc_show_bookmarks = false;
                                self.toc_page = page_for_chapter(&rows, cur_ch);
                                self.show_toc = true;
                                self.settings_open = false;
                                self.hud_visible = false;
                            }
                            HudAction::ToggleDarkMode => {
                                self.settings.dark_mode = !self.settings.dark_mode;
                                self.invalidate_page_cache();
                                self.persist_state();
                                base_dirty = true;
                            }
                            HudAction::ShowSleepCover => {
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
                                        self.goto_chapter(ch - 1, false, Some(hw));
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
                                        self.goto_chapter(ch + 1, false, Some(hw));
                                        base_dirty = true;
                                    }
                                }
                            }
                            HudAction::ScrubPage(pg) => {
                                if let Some(book) = &mut self.active_book {
                                    book.page_index = pg.min(book.pages.len().saturating_sub(1));
                                }
                                self.persist_state();
                                base_dirty = true;
                            }
                            HudAction::CycleFooter => {
                                self.settings.footer_mode = (self.settings.footer_mode + 1) % 4;
                                self.invalidate_page_cache();
                                self.persist_state();
                                base_dirty = true;
                            }
                            HudAction::DismissHud => {
                                self.hud_visible = false;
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

                // Top-right corner dog-ear bookmark toggle
                if x >= self.width.saturating_sub(100) && y <= 100 {
                    self.toggle_current_bookmark();
                    return TapOutcome {
                        dirty: true,
                        base_dirty: true,
                        feedback_rect: None,
                    };
                }

                // Bottom-right tappable reading-time-left footer cycle
                if y >= self.height.saturating_sub(68) && x >= self.width / 2 {
                    self.settings.footer_mode = (self.settings.footer_mode + 1) % 4;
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

                        // In-book map / illustration tap-to-zoom hit-test
                        let ix = x as i32;
                        let iy = y as i32;
                        for img in &page.images {
                            if ix >= img.x
                                && ix < img.x + img.width as i32
                                && iy >= img.y
                                && iy < img.y + img.height as i32
                            {
                                self.active_zoom_image = Some((img.bytes.clone(), false, 0, 0));
                                return TapOutcome {
                                    dirty: true,
                                    base_dirty: true,
                                    feedback_rect: None,
                                };
                            }
                        }
                    }
                }

                // Classic e-ink reading touch zones: Left 28% prev, Right 28% next, Center 44% HUD
                let frac_x = (x as f32) / (self.width.max(1) as f32);
                if frac_x < 0.28 {
                    self.prev_page(Some(hw));
                    TapOutcome {
                        dirty: true,
                        base_dirty: true,
                        feedback_rect: None,
                    }
                } else if frac_x > 0.72 {
                    self.next_page(Some(hw));
                    TapOutcome {
                        dirty: true,
                        base_dirty: true,
                        feedback_rect: None,
                    }
                } else {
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
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::IncreaseFontSize => {
                self.settings.font_size_px = (self.settings.font_size_px + 2.0).clamp(18.0, 64.0);
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::DecreaseBold => {
                self.settings.bold_level = self.settings.bold_level.saturating_sub(1);
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::IncreaseBold => {
                self.settings.bold_level = (self.settings.bold_level + 1).min(5);
                self.invalidate_page_cache();
                self.overlay_backdrop = None;
                base_dirty = true;
            }
            SettingsAction::DecreaseLineHeight => {
                self.settings.line_height =
                    ((self.settings.line_height - 0.06) * 100.0).round() / 100.0;
                self.settings.line_height = self.settings.line_height.clamp(1.10, 2.00);
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::IncreaseLineHeight => {
                self.settings.line_height =
                    ((self.settings.line_height + 0.06) * 100.0).round() / 100.0;
                self.settings.line_height = self.settings.line_height.clamp(1.10, 2.00);
                self.repaginate_current_chapter(true, Some(hw));
                base_dirty = true;
            }
            SettingsAction::SetMargins(preset) => {
                let (mx, my) = preset.to_margins();
                self.settings.margin_x = mx;
                self.settings.margin_y = my;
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
                base_dirty = true;
            }
            SettingsAction::ToggleWifi => {
                let next_wifi = !hw.wifi_enabled();
                self.settings.wifi_enabled = next_wifi;
                self.wifi_enabled = next_wifi;
                hw.set_wifi_enabled(next_wifi);
                if next_wifi {
                    spawn_tz_sync(Arc::clone(&self.tz_offset_atomic));
                }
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
                    match UploadServer::start(dir) {
                        Ok(server) => self.upload_server = Some(server),
                        Err(err) => warn!("Failed to start WiFi upload server: {err}"),
                    }
                }
                settings_changed = false;
            }
            SettingsAction::TriggerSleepCover => {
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

    for entry in &mut books {
        let key = entry.path.to_string_lossy();
        if let Some(&(ch, pg)) = persisted.book_progress.get(key.as_ref()) {
            entry.last_chapter = ch;
            entry.last_page = pg;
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
        book_progress: persisted.book_progress,
        book_bookmarks: persisted.book_bookmarks,
        last_book_path: last_book_path.clone(),
        last_page_turn: Instant::now(),
        secs_per_page_ema: persisted.secs_per_page_ema.clamp(8.0, 180.0),
        hud_visible: false,
        hud_show_author: false,
        settings_open: cli.show_settings,
        settings_tab,
        show_toc: false,
        toc_show_bookmarks: false,
        toc_page: 0,
        sleeping: cli.sleep_cover,
        fictionary_db,
        active_fictionary: None,
        active_footnote: None,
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

        let original = PersistedState {
            settings,
            book_progress: progress,
            last_book_path: Some("/mnt/us/inkwell_books/sample.epub".to_string()),
            book_bookmarks: bookmarks,
            secs_per_page_ema: 38.5,
            tz_offset_secs: Some(-21_600),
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
}
