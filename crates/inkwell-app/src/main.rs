//! Inkwell — Native E-Ink Reader Application (CLI, Headless PNG Renderer & Interactive Simulator).

use anyhow::{anyhow, Context, Result};
use clap::Parser;
use image::GrayImage;
use inkwell_core::{
    BookEntry, GrayBuffer, HardwareBackend, InputEvent, ReaderSettings, DEFAULT_HEIGHT,
    DEFAULT_WIDTH,
};
use inkwell_epub::EpubBook;
use inkwell_hal::sleep_cover::{render_cover_fullscreen, render_fallback_sleep};
use inkwell_hal::SimFrameState;
use inkwell_typeset::{paginate_chapter, render_page, FontStore, RenderedPage};
use inkwell_ui::fictionary::{hit_test_dismiss, render_fictionary_card, FictionaryDb, FictionaryEntry};
use inkwell_ui::reader_hud::{
    hit_test as hud_hit_test, render_reader_hud, HudAction, ReaderHudState,
};
use inkwell_ui::settings_sheet::{
    hit_test as settings_hit_test, render_settings_sheet, SettingsAction, SettingsTab,
};
use inkwell_ui::shelf::{
    hit_test as shelf_hit_test, render_shelf, ShelfAction, ShelfState, BOOKS_PER_PAGE,
};
use inkwell_ui::toc_sheet::{
    hit_test as toc_hit_test, page_for_chapter, render_toc_sheet, TocAction, TocRow,
    TOC_ROWS_PER_PAGE,
};
use inkwell_ui::UiFont;
use log::{info, warn};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PersistedState {
    #[serde(default)]
    settings: ReaderSettings,
    #[serde(default)]
    book_progress: HashMap<String, (usize, usize)>,
    #[serde(default)]
    last_book_path: Option<String>,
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
}

struct AppState {
    width: u32,
    height: u32,
    screen: ActiveScreen,
    books: Vec<BookEntry>,
    shelf_state: ShelfState,
    active_book: Option<ActiveBook>,
    base_fonts: FontStore,
    active_fonts: FontStore,
    font_families: Vec<String>,
    ui_font: Option<UiFont>,
    settings: ReaderSettings,
    state_path: Option<PathBuf>,
    book_progress: HashMap<String, (usize, usize)>,
    last_book_path: Option<String>,
    hud_visible: bool,
    settings_open: bool,
    settings_tab: SettingsTab,
    show_toc: bool,
    toc_page: usize,
    sleeping: bool,
    fictionary_db: Option<FictionaryDb>,
    active_fictionary: Option<FictionaryEntry>,
}

impl Drop for AppState {
    fn drop(&mut self) {
        self.persist_state();
    }
}

impl AppState {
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
            };
            save_persisted_state(path, &persisted);
        }
    }

    fn open_book_by_index(&mut self, idx: usize) {
        if let Some(entry) = self.books.get(idx).cloned() {
            if let Err(err) = self.open_book_entry(entry) {
                warn!("Failed to open book at index {idx}: {err}");
            }
        }
    }

    fn open_book_entry(&mut self, mut entry: BookEntry) -> Result<()> {
        info!("Opening EPUB: {}", entry.path.display());
        let epub = EpubBook::open(&entry.path)?;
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
        let pg_idx = entry.last_page.min(pages.len().saturating_sub(1));

        self.active_book = Some(ActiveBook {
            entry,
            epub,
            chapter_index: ch_idx,
            page_index: pg_idx,
            pages,
        });
        self.screen = ActiveScreen::Reader;
        self.hud_visible = false;
        self.settings_open = false;
        self.show_toc = false;
        self.toc_page = 0;
        self.active_fictionary = None;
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

    fn repaginate_current_chapter(&mut self, keep_fraction: bool) {
        let Some(book) = &mut self.active_book else {
            return;
        };
        let old_pages = book.pages.len().max(1);
        let frac = (book.page_index as f32) / (old_pages as f32);
        if let Some(ch) = book.epub.chapters.get(book.chapter_index) {
            book.pages = paginate_chapter(
                ch,
                book.chapter_index,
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
        }
    }

    fn goto_chapter(&mut self, chapter_index: usize, go_to_last_page: bool) {
        let Some(book) = &mut self.active_book else {
            return;
        };
        if chapter_index >= book.epub.chapters.len() {
            return;
        }
        book.chapter_index = chapter_index;
        let ch = &book.epub.chapters[chapter_index];
        book.pages = paginate_chapter(
            ch,
            chapter_index,
            &self.active_fonts,
            &self.settings,
            self.width,
            self.height,
            &book.epub.language,
        );
        book.page_index = if go_to_last_page {
            book.pages.len().saturating_sub(1)
        } else {
            0
        };
        self.persist_state();
    }

    fn next_page(&mut self) {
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
            self.goto_chapter(ch, false);
        } else if advanced_in_chapter {
            self.persist_state();
        }
    }

    fn prev_page(&mut self) {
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
            self.goto_chapter(ch, true);
        } else if moved_in_chapter {
            self.persist_state();
        }
    }

    fn cycle_font(&mut self, delta: isize) {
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
        self.repaginate_current_chapter(true);
    }

    fn hud_state(&self, battery_percent: u8) -> ReaderHudState {
        let Some(book) = &self.active_book else {
            return ReaderHudState::default();
        };
        let ch_count = book.epub.chapters.len().max(1);
        let pages_in_ch = book.pages.len().max(1);
        let ch_title = book
            .epub
            .chapters
            .get(book.chapter_index)
            .map(|c| c.title.clone())
            .unwrap_or_else(|| format!("Chapter {}", book.chapter_index + 1));

        let chapter_frac = (book.page_index as f32 + 1.0) / (pages_in_ch as f32);
        let book_pct = (((book.chapter_index as f32 + chapter_frac) / (ch_count as f32)) * 100.0)
            .round()
            .clamp(0.0, 100.0) as u8;

        ReaderHudState {
            book_title: book.epub.title.clone(),
            chapter_title: ch_title,
            chapter_index: book.chapter_index,
            chapter_count: ch_count,
            page_in_chapter: book.page_index,
            pages_in_chapter: pages_in_ch,
            book_percent: book_pct,
            battery_percent,
            hud_visible: self.hud_visible,
            dark_mode: self.settings.dark_mode,
        }
    }

    fn render(&self, buf: &mut GrayBuffer, battery_percent: u8) {
        if self.sleeping {
            if let Some(book) = &self.active_book {
                if self.settings.display_cover_on_sleep {
                    if let Some(cover) = book.epub.cover.as_deref() {
                        if render_cover_fullscreen(cover, buf).is_ok() {
                            return;
                        }
                    }
                }
                render_fallback_sleep(&book.epub.title, &book.epub.author, buf);
            } else {
                render_fallback_sleep("Inkwell", "Native E-Ink Reader", buf);
            }
            return;
        }

        match self.screen {
            ActiveScreen::Shelf => {
                render_shelf(
                    buf,
                    &self.books,
                    &self.shelf_state,
                    self.settings.dark_mode,
                    self.ui_font.as_ref(),
                );
            }
            ActiveScreen::Reader => {
                if let Some(book) = &self.active_book {
                    if let Some(page) = book.pages.get(book.page_index) {
                        render_page(page, &self.active_fonts, &self.settings, buf);
                    } else {
                        buf.fill(255);
                    }
                    let hud = self.hud_state(battery_percent);
                    render_reader_hud(buf, &hud, self.ui_font.as_ref());
                } else {
                    render_shelf(
                        buf,
                        &self.books,
                        &self.shelf_state,
                        self.settings.dark_mode,
                        self.ui_font.as_ref(),
                    );
                }
            }
        }

        if let Some(entry) = &self.active_fictionary {
            render_fictionary_card(buf, entry, self.ui_font.as_ref());
        }

        if self.show_toc {
            if let Some(book) = &self.active_book {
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

        if self.settings_open {
            render_settings_sheet(buf, &self.settings, self.settings_tab, self.ui_font.as_ref());
        }
    }

    fn handle_event(
        &mut self,
        event: Option<InputEvent>,
        buf: &mut GrayBuffer,
        hw: &mut dyn HardwareBackend,
    ) -> SimFrameState {
        let mut dirty = event.is_none();
        let mut quit = false;

        if buf.width != self.width || buf.height != self.height {
            self.width = buf.width;
            self.height = buf.height;
            self.repaginate_current_chapter(true);
            dirty = true;
        }

        if let Some(ev) = event {
            // Wake from sleep cover on any non-Quit input
            if self.sleeping {
                match ev {
                    InputEvent::Quit => {
                        self.persist_state();
                        quit = true;
                    }
                    _ => {
                        self.sleeping = false;
                        hw.wake();
                        dirty = true;
                    }
                }
            } else {
                match ev {
                    InputEvent::Quit => {
                        self.persist_state();
                        quit = true;
                    }
                    InputEvent::ToggleDarkMode => {
                        self.settings.dark_mode = !self.settings.dark_mode;
                        self.persist_state();
                        dirty = true;
                    }
                    InputEvent::ToggleSleepCover => {
                        self.sleeping = true;
                        self.settings_open = false;
                        self.show_toc = false;
                        self.hud_visible = false;
                        self.persist_state();
                        hw.enter_sleep();
                        dirty = true;
                    }
                    InputEvent::BrightnessDelta(delta) => {
                        let next = (self.settings.brightness as i16 + delta as i16).clamp(0, 24) as u8;
                        self.settings.brightness = next;
                        hw.set_brightness(next);
                        self.persist_state();
                        dirty = true;
                    }
                    InputEvent::WarmthDelta(delta) => {
                        let next = (self.settings.warmth as i16 + delta as i16).clamp(0, 24) as u8;
                        self.settings.warmth = next;
                        hw.set_warmth(next);
                        self.persist_state();
                        dirty = true;
                    }
                    InputEvent::ToggleMenu => {
                        if self.show_toc {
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
                        if self.show_toc {
                            let total_pages =
                                self.toc_rows().len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
                            if self.toc_page + 1 < total_pages {
                                self.toc_page += 1;
                                dirty = true;
                            }
                        } else if self.screen == ActiveScreen::Reader && !self.settings_open {
                            self.hud_visible = false;
                            self.active_fictionary = None;
                            self.next_page();
                            dirty = true;
                        } else if self.screen == ActiveScreen::Shelf && !self.settings_open {
                            let total_pages = self.books.len().div_ceil(BOOKS_PER_PAGE).max(1);
                            if self.shelf_state.page + 1 < total_pages {
                                self.shelf_state.page += 1;
                                dirty = true;
                            }
                        }
                    }
                    InputEvent::PrevPage | InputEvent::SwipeRight => {
                        if self.show_toc {
                            if self.toc_page > 0 {
                                self.toc_page -= 1;
                                dirty = true;
                            }
                        } else if self.screen == ActiveScreen::Reader && !self.settings_open {
                            self.hud_visible = false;
                            self.active_fictionary = None;
                            self.prev_page();
                            dirty = true;
                        } else if self.screen == ActiveScreen::Shelf && !self.settings_open {
                            if self.shelf_state.page > 0 {
                                self.shelf_state.page -= 1;
                                dirty = true;
                            }
                        }
                    }
                    InputEvent::LongPress { .. } => {
                        if self.screen == ActiveScreen::Reader
                            && !self.settings_open
                            && !self.show_toc
                        {
                            if let Some(db) = &self.fictionary_db {
                                let series = self
                                    .active_book
                                    .as_ref()
                                    .and_then(|b| b.entry.series.as_deref());
                                // Sample lookup for interactive testing when long-pressing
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
                    InputEvent::Tap { x, y } => {
                        dirty = self.handle_tap(x, y, hw);
                    }
                }
            }
        }

        if dirty {
            self.render(buf, hw.battery_percent());
        }

        SimFrameState {
            dirty,
            dark_mode: self.settings.dark_mode && !self.sleeping,
            sleeping: self.sleeping,
            quit,
        }
    }

    fn handle_tap(&mut self, x: u32, y: u32, hw: &mut dyn HardwareBackend) -> bool {
        // 1. Settings bottom sheet takes priority
        if self.settings_open {
            if let Some(action) =
                settings_hit_test(self.width, self.height, self.settings_tab, x, y)
            {
                self.apply_settings_action(action, hw);
                return true;
            }
            return false;
        }

        // 2. Table of Contents drawer
        if self.show_toc {
            let rows = self.toc_rows();
            if let Some(action) =
                toc_hit_test(self.width, self.height, x, y, &rows, self.toc_page)
            {
                match action {
                    TocAction::SelectChapter(ch) => {
                        self.goto_chapter(ch, false);
                        self.show_toc = false;
                    }
                    TocAction::PrevPage => {
                        self.toc_page = self.toc_page.saturating_sub(1);
                    }
                    TocAction::NextPage => {
                        let total_pages = rows.len().div_ceil(TOC_ROWS_PER_PAGE).max(1);
                        if self.toc_page + 1 < total_pages {
                            self.toc_page += 1;
                        }
                    }
                    TocAction::Close => {
                        self.show_toc = false;
                    }
                }
                return true;
            }
            return false;
        }

        // 3. Fictionary card dismissal
        if self.active_fictionary.is_some() {
            if hit_test_dismiss(self.width, self.height, x, y) {
                self.active_fictionary = None;
                return true;
            }
            return false;
        }

        // 3. Active screen hit-testing
        match self.screen {
            ActiveScreen::Shelf => {
                if let Some(action) = shelf_hit_test(
                    self.width,
                    self.height,
                    self.books.len(),
                    &self.shelf_state,
                    x,
                    y,
                ) {
                    match action {
                        ShelfAction::OpenBook(idx) => self.open_book_by_index(idx),
                        ShelfAction::ToggleDarkMode => {
                            self.settings.dark_mode = !self.settings.dark_mode;
                            self.persist_state();
                        }
                        ShelfAction::OpenSettings => {
                            self.settings_open = true;
                        }
                        ShelfAction::PrevPage => {
                            self.shelf_state.page = self.shelf_state.page.saturating_sub(1);
                        }
                        ShelfAction::NextPage => {
                            let total = self.books.len().div_ceil(BOOKS_PER_PAGE).max(1);
                            if self.shelf_state.page + 1 < total {
                                self.shelf_state.page += 1;
                            }
                        }
                    }
                    return true;
                }
                false
            }
            ActiveScreen::Reader => {
                if self.hud_visible {
                    let hud = self.hud_state(hw.battery_percent());
                    if let Some(action) = hud_hit_test(self.width, self.height, &hud, x, y) {
                        match action {
                            HudAction::BackToLibrary => {
                                self.hud_visible = false;
                                self.screen = ActiveScreen::Shelf;
                            }
                            HudAction::OpenToc => {
                                let rows = self.toc_rows();
                                let cur_ch = self
                                    .active_book
                                    .as_ref()
                                    .map(|b| b.chapter_index)
                                    .unwrap_or(0);
                                self.toc_page = page_for_chapter(&rows, cur_ch);
                                self.show_toc = true;
                                self.settings_open = false;
                                self.hud_visible = false;
                            }
                            HudAction::ToggleDarkMode => {
                                self.settings.dark_mode = !self.settings.dark_mode;
                                self.persist_state();
                            }
                            HudAction::ShowSleepCover => {
                                self.hud_visible = false;
                                self.sleeping = true;
                                self.persist_state();
                                hw.enter_sleep();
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
                                        self.goto_chapter(ch - 1, false);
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
                                        self.goto_chapter(ch + 1, false);
                                    }
                                }
                            }
                            HudAction::ScrubPage(pg) => {
                                if let Some(book) = &mut self.active_book {
                                    book.page_index = pg.min(book.pages.len().saturating_sub(1));
                                }
                                self.persist_state();
                            }
                            HudAction::DismissHud => {
                                self.hud_visible = false;
                            }
                        }
                        return true;
                    }
                    return false;
                }

                // Classic e-ink reading touch zones: Left 28% prev, Right 28% next, Center 44% HUD
                let frac_x = (x as f32) / (self.width.max(1) as f32);
                if frac_x < 0.28 {
                    self.prev_page();
                } else if frac_x > 0.72 {
                    self.next_page();
                } else {
                    self.hud_visible = true;
                }
                true
            }
        }
    }

    fn apply_settings_action(&mut self, action: SettingsAction, hw: &mut dyn HardwareBackend) {
        let mut settings_changed = true;
        match action {
            SettingsAction::SwitchTab(tab) => {
                self.settings_tab = tab;
                settings_changed = false;
            }
            SettingsAction::PrevFont => self.cycle_font(-1),
            SettingsAction::NextFont => self.cycle_font(1),
            SettingsAction::DecreaseFontSize => {
                self.settings.font_size_px = (self.settings.font_size_px - 2.0).clamp(18.0, 64.0);
                self.repaginate_current_chapter(true);
            }
            SettingsAction::IncreaseFontSize => {
                self.settings.font_size_px = (self.settings.font_size_px + 2.0).clamp(18.0, 64.0);
                self.repaginate_current_chapter(true);
            }
            SettingsAction::DecreaseBold => {
                self.settings.bold_level = self.settings.bold_level.saturating_sub(1);
            }
            SettingsAction::IncreaseBold => {
                self.settings.bold_level = (self.settings.bold_level + 1).min(5);
            }
            SettingsAction::DecreaseLineHeight => {
                self.settings.line_height =
                    ((self.settings.line_height - 0.06) * 100.0).round() / 100.0;
                self.settings.line_height = self.settings.line_height.clamp(1.10, 2.00);
                self.repaginate_current_chapter(true);
            }
            SettingsAction::IncreaseLineHeight => {
                self.settings.line_height =
                    ((self.settings.line_height + 0.06) * 100.0).round() / 100.0;
                self.settings.line_height = self.settings.line_height.clamp(1.10, 2.00);
                self.repaginate_current_chapter(true);
            }
            SettingsAction::SetMargins(preset) => {
                let (mx, my) = preset.to_margins();
                self.settings.margin_x = mx;
                self.settings.margin_y = my;
                self.repaginate_current_chapter(true);
            }
            SettingsAction::ToggleJustify => {
                self.settings.justify = !self.settings.justify;
                self.repaginate_current_chapter(true);
            }
            SettingsAction::ToggleHyphenate => {
                self.settings.hyphenate = !self.settings.hyphenate;
                self.repaginate_current_chapter(true);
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
            }
            SettingsAction::TriggerSleepCover => {
                self.settings_open = false;
                self.hud_visible = false;
                self.sleeping = true;
                hw.enter_sleep();
            }
            SettingsAction::Close => {
                self.settings_open = false;
                settings_changed = false;
            }
        }
        if settings_changed {
            self.persist_state();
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

fn scan_library(dir: &Path) -> Vec<BookEntry> {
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

    let mut books = Vec::new();
    for (i, path) in paths.into_iter().enumerate() {
        match EpubBook::open(&path) {
            Ok(epub) => {
                books.push(BookEntry {
                    id: format!("book-{i}"),
                    title: epub.title,
                    author: epub.author,
                    series: None,
                    series_index: None,
                    language: epub.language,
                    path,
                    cover_bytes: epub.cover,
                    last_chapter: 0,
                    last_page: 0,
                });
            }
            Err(err) => {
                warn!("Skipping unreadable EPUB {}: {err}", path.display());
            }
        }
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
    let epub = EpubBook::open(path)?;
    Ok(BookEntry {
        id: "cli-book".to_string(),
        title: epub.title,
        author: epub.author,
        series: None,
        series_index: None,
        language: epub.language,
        path: path.to_path_buf(),
        cover_bytes: epub.cover,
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

    let persisted = match &state_path {
        Some(path) => load_persisted_state(path),
        None => PersistedState::default(),
    };

    let library_dir = cli.library.clone().or_else(default_library_dir);
    let mut books = match library_dir.as_deref() {
        Some(dir) if !is_headless || cli.show_shelf || cli.book.is_none() => {
            let scanned = scan_library(dir);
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

    let settings_tab = match cli.settings_tab.trim().to_ascii_lowercase().as_str() {
        "display" => SettingsTab::Display,
        _ => SettingsTab::Type,
    };

    let last_book_path = persisted.last_book_path;

    let mut app = AppState {
        width: DEFAULT_WIDTH,
        height: DEFAULT_HEIGHT,
        screen: ActiveScreen::Shelf,
        books,
        shelf_state: ShelfState::default(),
        active_book: None,
        active_fonts: base_fonts.clone(),
        font_families: base_fonts.available_families(),
        base_fonts,
        ui_font,
        settings,
        state_path,
        book_progress: persisted.book_progress,
        last_book_path: last_book_path.clone(),
        hud_visible: false,
        settings_open: cli.show_settings,
        settings_tab,
        show_toc: false,
        toc_page: 0,
        sleeping: cli.sleep_cover,
        fictionary_db,
        active_fictionary: None,
    };

    if let Some(book_path) = cli.book.as_deref() {
        let entry = book_entry_from_path(book_path)?;
        app.open_book_entry(entry)?;
        if cli.chapter > 0 {
            app.goto_chapter(cli.chapter, false);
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
                    if let Err(err) = app.open_book_entry(entry) {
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
                app.open_book_entry(first)?;
                if cli.chapter > 0 {
                    app.goto_chapter(cli.chapter, false);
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
    let init_w = app.settings.warmth;

    #[cfg(target_os = "linux")]
    {
        let full_refresh_every = app.settings.full_refresh_every;
        inkwell_hal::kindle::run_kindle(
            init_b,
            init_w,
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
            init_w,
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

        let mut settings = ReaderSettings::default();
        settings.font_size_px = 38.0;
        settings.dark_mode = true;
        settings.brightness = 18;
        settings.warmth = 10;

        let original = PersistedState {
            settings,
            book_progress: progress,
            last_book_path: Some("/mnt/us/inkwell_books/sample.epub".to_string()),
        };

        save_persisted_state(&path, &original);
        let loaded = load_persisted_state(&path);

        assert_eq!(loaded.settings.font_size_px, 38.0);
        assert!(loaded.settings.dark_mode);
        assert_eq!(loaded.settings.brightness, 18);
        assert_eq!(loaded.settings.warmth, 10);
        assert_eq!(
            loaded
                .book_progress
                .get("/mnt/us/inkwell_books/sample.epub")
                .copied(),
            Some((3, 12))
        );
        assert_eq!(
            loaded.last_book_path.as_deref(),
            Some("/mnt/us/inkwell_books/sample.epub")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
