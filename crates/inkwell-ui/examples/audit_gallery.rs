use inkwell_core::{BookEntry, GrayBuffer, ReaderSettings, DEFAULT_HEIGHT, DEFAULT_WIDTH};
use inkwell_ui::book_detail_sheet::{render_book_detail_sheet, BookDetailView};
use inkwell_ui::fictionary::{render_fictionary_card, render_footnote_card, FictionaryEntry};
use inkwell_ui::filter_sheet::{render_filter_sheet, FilterKind, FilterOption};
use inkwell_ui::keyboard::render_keyboard;
use inkwell_ui::reader_hud::{
    render_book_colophon, render_book_colophon_ex, render_previously_card, render_reader_hud,
    render_ref_peek_card, render_status_bar, ReaderHudState,
};
use inkwell_ui::settings_sheet::{
    render_settings_sheet_ex, render_shelf_settings_sheet, SettingsTab,
};
use inkwell_ui::shelf::{render_shelf, ShelfFilter, ShelfGrid, ShelfSort, ShelfState, ShelfViewMode};
use inkwell_ui::stats_sheet::{render_stats_sheet, DayBar, ReadingStatsView, StatsBookRow};
use inkwell_ui::toc_sheet::{
    render_notebook_sheet, render_toc_sheet, BookmarkRow, HighlightRow, TocRow,
};
use inkwell_ui::wifi_sheet::{render_wifi_sheet, WifiRow};
use inkwell_ui::UiFont;
use std::path::PathBuf;

fn save_png(buf: &GrayBuffer, path: &std::path::Path) {
    let img = image::GrayImage::from_raw(buf.width, buf.height, buf.pixels.clone())
        .expect("valid gray buffer");
    img.save(path).expect("save png");
}

fn load_font() -> Option<UiFont> {
    let dir = PathBuf::from(r"C:\Users\aster\Downloads\fonts");
    let reg = std::fs::read(dir.join("IBMPlexSans-Regular.ttf"))
        .or_else(|_| std::fs::read(dir.join("BitterPro-Regular.ttf")))
        .or_else(|_| std::fs::read(dir.join("Alegreya-Regular.ttf")))
        .ok()?;
    UiFont::from_bytes(reg, 0).ok()
}

fn make_book(
    id: &str,
    title: &str,
    author: &str,
    series: &str,
    idx: f32,
    pct: u8,
    finished: bool,
    stack_count: usize,
    comm: Option<f32>,
    mine: Option<u8>,
) -> BookEntry {
    BookEntry {
        id: id.into(),
        path: PathBuf::from(format!("{id}.epub")),
        title: title.into(),
        author: author.into(),
        language: "en".into(),
        series: Some(series.into()),
        series_index: Some(idx),
        cover_bytes: None,
        last_chapter: if pct > 0 { 12 } else { 0 },
        last_page: if pct > 0 { 4 } else { 0 },
        last_opened_unix: 1000,
        progress_percent: pct,
        finished,
        total_seconds_read: 7200,
        stack_count,
        stack_finished_count: 0,
        is_up_next: false,
        community_rating: comm,
        my_rating: mine.unwrap_or(0),
    }
}

fn sample_books() -> Vec<BookEntry> {
    vec![
        make_book("1", "[The Sun Eater 01] Empire of Silence", "Ruocchio, Christopher", "The Sun Eater", 1.0, 42, false, 1, Some(4.32), Some(5)),
        make_book("2", "[The Sun Eater 02] Howling Dark", "Ruocchio, Christopher", "The Sun Eater", 2.0, 100, true, 1, Some(4.58), Some(5)),
        make_book("3", "[The Sun Eater 03] Demon in White", "Ruocchio, Christopher", "The Sun Eater", 3.0, 0, false, 1, Some(4.65), None),
        make_book("4", "A Song of Ice and Fire", "George R. R. Martin", "A Song of Ice and Fire", 1.0, 18, false, 5, Some(4.45), Some(5)),
        make_book("5", "Dune Chronicles", "Frank Herbert", "Dune", 1.0, 0, false, 6, Some(4.28), None),
    ]
}

fn main() {
    let out_dir = PathBuf::from(
        r"C:\Users\aster\.gemini\antigravity\brain\24cc043d-0c25-49f4-b956-e76561400cf2\ui_audit",
    );
    std::fs::create_dir_all(&out_dir).unwrap();
    let font = load_font();
    let f = font.as_ref();
    let books = sample_books();

    // 1. Inside a Series (Portrait)
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let state = ShelfState {
            filter: ShelfFilter::Series("A Song of Ice and Fire".into()),
            sort: ShelfSort::Series,
            grid: ShelfGrid::default(),
            clock_text: "12:27".into(),
            battery_percent: 94,
            ..Default::default()
        };
        render_shelf(&mut buf, &books[..3], &state, Some(&books[0]), false, f);
        save_png(&buf, &out_dir.join("01_inside_series_portrait.png"));
    }

    // 2. Inside a Series (Landscape)
    {
        let mut buf = GrayBuffer::new(DEFAULT_HEIGHT, DEFAULT_WIDTH, 255);
        let state = ShelfState {
            filter: ShelfFilter::Series("The Sun Eater".into()),
            sort: ShelfSort::Series,
            grid: ShelfGrid::default(),
            clock_text: "12:27".into(),
            battery_percent: 94,
            ..Default::default()
        };
        render_shelf(&mut buf, &books[..3], &state, Some(&books[0]), false, f);
        save_png(&buf, &out_dir.join("02_inside_series_landscape.png"));
    }

    // 3. Shelf List View with Series Stacks
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let state = ShelfState {
            view_mode: ShelfViewMode::List,
            clock_text: "12:27".into(),
            battery_percent: 94,
            ..Default::default()
        };
        render_shelf(&mut buf, &books, &state, Some(&books[0]), false, f);
        save_png(&buf, &out_dir.join("03_shelf_list_stacks.png"));
    }

    // 4. Series Filter Sheet
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let opts = vec![
            FilterOption { label: "A Song of Ice and Fire".into(), count: 5 },
            FilterOption { label: "Dune".into(), count: 6 },
            FilterOption { label: "Red Rising Saga".into(), count: 6 },
            FilterOption { label: "Star Wars: Fate of the Jedi".into(), count: 9 },
            FilterOption { label: "The Cosmere / Stormlight Archive".into(), count: 5 },
            FilterOption { label: "The Expanse".into(), count: 9 },
            FilterOption { label: "The Lord of the Rings".into(), count: 4 },
            FilterOption { label: "The Sun Eater".into(), count: 7 },
        ];
        render_filter_sheet(&mut buf, FilterKind::Series, &opts, Some("The Sun Eater"), "", 0, f);
        save_png(&buf, &out_dir.join("04_series_filter_sheet.png"));
    }

    // 5. Reader HUD (with page + time estimate + Jump-Back + Scrubber Preview)
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let hud = ReaderHudState {
            book_title: "Empire of Silence".into(),
            book_author: "Christopher Ruocchio".into(),
            chapter_title: "Chapter 14: The Quiet of Emesh".into(),
            chapter_index: 13,
            chapter_count: 58,
            page_in_chapter: 4,
            pages_in_chapter: 18,
            page_in_book: 214,
            pages_in_book: 612,
            book_percent: 35,
            battery_percent: 94,
            hud_visible: true,
            is_bookmarked: true,
            clock_text: "12:27".into(),
            chapter_tick_fracs: vec![0.12, 0.28, 0.45, 0.62, 0.78, 0.91],
            jump_back_label: Some("p. 198".into()),
            scrubber_preview: Some("Ch 14 · p. 214".into()),
            est_chapter_minutes: Some(19),
            ..Default::default()
        };
        render_reader_hud(&mut buf, &hud, f);
        save_png(&buf, &out_dir.join("05_reader_hud.png"));
    }

    // 6. Shelf Settings Sheet
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let settings = ReaderSettings::default();
        render_shelf_settings_sheet(&mut buf, &settings, "IBM Plex Sans", true, Some("http://192.168.3.139:8000"), f);
        save_png(&buf, &out_dir.join("06_shelf_settings.png"));
    }

    // 7. Reading Journal / Stats Sheet
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let view = ReadingStatsView {
            today_minutes: 48,
            today_pages: 34,
            streak_days: 12,
            books_finished: 18,
            total_minutes_all_time: 4260,
            pages_per_hour: 44,
            last_7_days: vec![
                DayBar { label: "Mon".into(), minutes: 35, pages: 24 },
                DayBar { label: "Tue".into(), minutes: 62, pages: 44 },
                DayBar { label: "Wed".into(), minutes: 0, pages: 0 },
                DayBar { label: "Thu".into(), minutes: 45, pages: 31 },
                DayBar { label: "Fri".into(), minutes: 80, pages: 58 },
                DayBar { label: "Sat".into(), minutes: 52, pages: 37 },
                DayBar { label: "Today".into(), minutes: 48, pages: 34 },
            ],
            recent_books: vec![
                StatsBookRow { title: "Empire of Silence".into(), author: "Christopher Ruocchio".into(), progress_percent: 42, total_seconds_read: 14400, finished: false },
                StatsBookRow { title: "Howling Dark".into(), author: "Christopher Ruocchio".into(), progress_percent: 100, total_seconds_read: 43200, finished: true },
                StatsBookRow { title: "Outcast".into(), author: "Aaron Allston".into(), progress_percent: 18, total_seconds_read: 5400, finished: false },
            ],
        };
        render_stats_sheet(&mut buf, &view, f);
        save_png(&buf, &out_dir.join("07_stats_sheet.png"));
    }

    // 8. Wi-Fi Sheet
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let nets = vec![
            WifiRow { ssid: "Home_5G".into(), signal: -52, secured: true, connected: true, saved: true },
            WifiRow { ssid: "Guest_Network".into(), signal: -68, secured: true, connected: false, saved: true },
            WifiRow { ssid: "CoffeeShop_Free".into(), signal: -80, secured: false, connected: false, saved: false },
        ];
        render_wifi_sheet(&mut buf, true, Some("Home_5G"), Some("192.168.3.139"), None, &nets, 0, f);
        save_png(&buf, &out_dir.join("08_wifi_sheet.png"));
    }

    // 9. Fictionary Card & Footnote Card
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let entry = FictionaryEntry {
            term: "Sollan Empire".into(),
            series: Some("The Sun Eater".into()),
            definition: "The vast interstellar human polity ruled by the Emperor from Forum, spanning half a billion worlds across the Orion Arm.".into(),
        };
        render_fictionary_card(&mut buf, &entry, f);
        save_png(&buf, &out_dir.join("09_fictionary_card.png"));
    }
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_footnote_card(&mut buf, "Note 14", "Cf. Appendix B, Tale of Years: the forging of the Rings of Power in Eregion began around S.A. 1500.", f);
        save_png(&buf, &out_dir.join("10_footnote_card.png"));
    }

    // 11. On-Screen Keyboard
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_keyboard(&mut buf, "Sun Eater", 7, f);
        save_png(&buf, &out_dir.join("11_keyboard.png"));
    }

    // 12. End-of-Book Colophon
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_book_colophon(&mut buf, "Empire of Silence", "Christopher Ruocchio", 612, 744, 5, Some(4.4), f);
        save_png(&buf, &out_dir.join("12_colophon.png"));
    }

    // 13. Book Jacket Detail Sheet (Portrait)
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 240);
        let view = BookDetailView {
            book: &books[0],
            description: Some(
                "Hadrian Marlowe, a man revered as a hero and despised as a murderer, chronicles \
                his journey from aristocratic exile on Delos to the far reaches of the Sollan Empire \
                and the alien war that reshaped humanity."
            ),
        };
        render_book_detail_sheet(&mut buf, &view, f);
        save_png(&buf, &out_dir.join("13_book_jacket.png"));
    }

    // 14. Reader Ribbon & Refs HUD
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let hud = ReaderHudState {
            book_title: "Empire of Silence".into(),
            book_author: "Christopher Ruocchio".into(),
            chapter_title: "Chapter 14: The Quiet of Emesh".into(),
            chapter_index: 13,
            chapter_count: 58,
            page_in_chapter: 4,
            pages_in_chapter: 18,
            page_in_book: 214,
            pages_in_book: 612,
            book_percent: 35,
            battery_percent: 94,
            hud_visible: true,
            is_bookmarked: false,
            clock_text: "12:35".into(),
            chapter_tick_fracs: vec![0.12, 0.28, 0.45, 0.62, 0.78, 0.91],
            jump_back_label: Some("p. 198".into()),
            scrubber_preview: Some("Ch 14 · p. 214".into()),
            scrubber_snippet: Some("The rain over Emesh smelled of copper and old stone as the carriage turned toward the citadel.".into()),
            est_chapter_minutes: Some(19),
            has_refs: true,
            ribbon_active: true,
            is_ribbon_page: true,
            ribbon_label: Some("Ch.11 · p.3".into()),
            ..Default::default()
        };
        render_status_bar(&mut buf, &hud, f);
        render_reader_hud(&mut buf, &hud, f);
        save_png(&buf, &out_dir.join("14_reader_ribbon_hud.png"));
    }

    // 15. TOC Unified Notebook Tab
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let bms = vec![
            BookmarkRow { chapter_index: 2, page_index: 7, label: "Arrival on Emesh".into() },
            BookmarkRow { chapter_index: 13, page_index: 4, label: "Chapter 14: The Quiet of Emesh".into() },
        ];
        let hls = vec![
            HighlightRow {
                chapter_index: 4,
                page_index: 11,
                text: "We are shaped by the stories we keep quiet, not merely the ones we carve into marble.".into(),
                note: Some("Key thematic motif".into()),
            },
            HighlightRow {
                chapter_index: 9,
                page_index: 2,
                text: "History remembers the flame long after everyone has forgotten who struck the flint.".into(),
                note: None,
            },
        ];
        render_notebook_sheet(&mut buf, f, &bms, &hls, 0, true);
        save_png(&buf, &out_dir.join("15_toc_notebook.png"));
    }

    // 16. Modal Reference Quick-Peek Card
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 240);
        let body = "Dramatis Personae\n\n\
            Hadrian Marlowe — Eldest son of Lord Alistair Marlowe, trained by the Scholiasts of Delos.\n\n\
            Valka Onderra — Xenologist from Tavros assigned to the excavation beyond the Red City.\n\n\
            Countess Sabine — Envoy of the Sollan Empire presiding over trade tariffs in the outer arm.";
        render_ref_peek_card(&mut buf, "Dramatis Personae", body, 0, f);
        save_png(&buf, &out_dir.join("16_ref_peek.png"));
    }

    // 17. "Previously…" Re-Entry Card
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 240);
        render_previously_card(
            &mut buf,
            "Empire of Silence",
            "Chapter 14: The Quiet of Emesh",
            "The rain over Emesh smelled of copper and old stone as the carriage turned toward the citadel gates.",
            42,
            6,
            245,
            f,
        );
        save_png(&buf, &out_dir.join("17_previously_card.png"));
    }

    // 18. End-of-Book Colophon with Up Next & Ex Libris
    {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_book_colophon_ex(
            &mut buf,
            "Empire of Silence",
            "Christopher Ruocchio",
            612,
            744,
            5,
            Some(4.4),
            Some(("Howling Dark", None)),
            "EX LIBRIS · INKWELL",
            f,
        );
        save_png(&buf, &out_dir.join("18_colophon_next.png"));
    }

    // 19. Shelf with Currently Reading Hero Banner & Series Progress / Up Next
    {
        let mut hero_books = sample_books();
        hero_books[2].is_up_next = true;
        hero_books[3].stack_finished_count = 3;
        hero_books[4].stack_finished_count = 2;
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let state = ShelfState {
            clock_text: "12:36".into(),
            battery_percent: 94,
            show_hero: true,
            hero_book_index: Some(0),
            hero_chapter_label: Some("Ch. 13 · 42%".into()),
            hero_est_minutes: Some(48),
            ..Default::default()
        };
        render_shelf(&mut buf, &hero_books, &state, Some(&hero_books[0]), false, f);
        save_png(&buf, &out_dir.join("19_shelf_hero.png"));
    }

    // === LANDSCAPE (1448 x 1072) GALLERY ===
    let lw = DEFAULT_HEIGHT; // 1448
    let lh = DEFAULT_WIDTH;  // 1072

    // LS-01. Shelf Grid (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let state = ShelfState {
            clock_text: "12:31".into(),
            battery_percent: 94,
            ..Default::default()
        };
        render_shelf(&mut buf, &books, &state, Some(&books[0]), false, f);
        save_png(&buf, &out_dir.join("ls_01_shelf_grid.png"));
    }

    // LS-02. Shelf List with Series Stacks (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let state = ShelfState {
            view_mode: ShelfViewMode::List,
            clock_text: "12:31".into(),
            battery_percent: 94,
            ..Default::default()
        };
        render_shelf(&mut buf, &books, &state, Some(&books[0]), false, f);
        save_png(&buf, &out_dir.join("ls_02_shelf_list.png"));
    }

    // LS-03. Series Filter Sheet (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let opts = vec![
            FilterOption { label: "A Song of Ice and Fire".into(), count: 5 },
            FilterOption { label: "Dune".into(), count: 6 },
            FilterOption { label: "Red Rising Saga".into(), count: 6 },
            FilterOption { label: "Star Wars: Fate of the Jedi".into(), count: 9 },
            FilterOption { label: "The Cosmere / Stormlight Archive".into(), count: 5 },
            FilterOption { label: "The Expanse".into(), count: 9 },
            FilterOption { label: "The Lord of the Rings".into(), count: 4 },
            FilterOption { label: "The Sun Eater".into(), count: 7 },
        ];
        render_filter_sheet(&mut buf, FilterKind::Series, &opts, Some("The Sun Eater"), "", 0, f);
        save_png(&buf, &out_dir.join("ls_03_series_filter.png"));
    }

    // LS-04. Reader HUD (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let hud = ReaderHudState {
            book_title: "Empire of Silence".into(),
            book_author: "Christopher Ruocchio".into(),
            chapter_title: "Chapter 14: The Quiet of Emesh".into(),
            chapter_index: 13,
            chapter_count: 58,
            page_in_chapter: 4,
            pages_in_chapter: 18,
            page_in_book: 214,
            pages_in_book: 612,
            book_percent: 35,
            battery_percent: 94,
            hud_visible: true,
            is_bookmarked: true,
            clock_text: "12:31".into(),
            chapter_tick_fracs: vec![0.12, 0.28, 0.45, 0.62, 0.78, 0.91],
            jump_back_label: Some("p. 198".into()),
            scrubber_preview: Some("Ch 14 · p. 214".into()),
            est_chapter_minutes: Some(19),
            ..Default::default()
        };
        render_reader_hud(&mut buf, &hud, f);
        save_png(&buf, &out_dir.join("ls_04_reader_hud.png"));
    }

    // LS-05. TOC Sheet (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let rows: Vec<TocRow> = (0..12)
            .map(|i| TocRow {
                label: format!("Chapter {}: The Quiet of Emesh", i + 1),
                chapter_index: i,
                start_page: i * 18 + 2,
            })
            .collect();
        render_toc_sheet(&mut buf, f, &rows, 3, 0);
        save_png(&buf, &out_dir.join("ls_05_toc.png"));
    }

    // LS-06 & LS-07. Reader Settings Type & Display (Landscape)
    {
        let settings = ReaderSettings::default();
        let mut buf = GrayBuffer::new(lw, lh, 255);
        render_settings_sheet_ex(&mut buf, &settings, SettingsTab::Type, true, true, true, f);
        save_png(&buf, &out_dir.join("ls_06_settings_type.png"));

        let mut buf2 = GrayBuffer::new(lw, lh, 255);
        render_settings_sheet_ex(&mut buf2, &settings, SettingsTab::Display, true, true, true, f);
        save_png(&buf2, &out_dir.join("ls_07_settings_display.png"));
    }

    // LS-08. Shelf Settings (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let settings = ReaderSettings::default();
        render_shelf_settings_sheet(&mut buf, &settings, "IBM Plex Sans", true, Some("http://192.168.3.139:8000"), f);
        save_png(&buf, &out_dir.join("ls_08_shelf_settings.png"));
    }

    // LS-09. Reading Journal / Stats (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let view = ReadingStatsView {
            today_minutes: 48,
            today_pages: 34,
            streak_days: 12,
            books_finished: 18,
            total_minutes_all_time: 4260,
            pages_per_hour: 44,
            last_7_days: vec![
                DayBar { label: "Mon".into(), minutes: 35, pages: 24 },
                DayBar { label: "Tue".into(), minutes: 62, pages: 44 },
                DayBar { label: "Wed".into(), minutes: 0, pages: 0 },
                DayBar { label: "Thu".into(), minutes: 45, pages: 31 },
                DayBar { label: "Fri".into(), minutes: 80, pages: 58 },
                DayBar { label: "Sat".into(), minutes: 52, pages: 37 },
                DayBar { label: "Today".into(), minutes: 48, pages: 34 },
            ],
            recent_books: vec![
                StatsBookRow { title: "Empire of Silence".into(), author: "Christopher Ruocchio".into(), progress_percent: 42, total_seconds_read: 14400, finished: false },
                StatsBookRow { title: "Howling Dark".into(), author: "Christopher Ruocchio".into(), progress_percent: 100, total_seconds_read: 43200, finished: true },
                StatsBookRow { title: "Outcast".into(), author: "Aaron Allston".into(), progress_percent: 18, total_seconds_read: 5400, finished: false },
            ],
        };
        render_stats_sheet(&mut buf, &view, f);
        save_png(&buf, &out_dir.join("ls_09_stats_sheet.png"));
    }

    // LS-10. Wi-Fi Sheet (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        let nets = vec![
            WifiRow { ssid: "Home_5G".into(), signal: -52, secured: true, connected: true, saved: true },
            WifiRow { ssid: "Guest_Network".into(), signal: -68, secured: true, connected: false, saved: true },
            WifiRow { ssid: "CoffeeShop_Free".into(), signal: -80, secured: false, connected: false, saved: false },
        ];
        render_wifi_sheet(&mut buf, true, Some("Home_5G"), Some("192.168.3.139"), None, &nets, 0, f);
        save_png(&buf, &out_dir.join("ls_10_wifi_sheet.png"));
    }

    // LS-11. Keyboard (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        render_keyboard(&mut buf, "Sun Eater", 7, f);
        save_png(&buf, &out_dir.join("ls_11_keyboard.png"));
    }

    // LS-12. Colophon (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 255);
        render_book_colophon(&mut buf, "Empire of Silence", "Christopher Ruocchio", 612, 744, 5, Some(4.4), f);
        save_png(&buf, &out_dir.join("ls_12_colophon.png"));
    }

    // LS-13. Book Jacket Detail Sheet (Landscape)
    {
        let mut buf = GrayBuffer::new(lw, lh, 240);
        let view = BookDetailView {
            book: &books[0],
            description: Some(
                "Hadrian Marlowe, a man revered as a hero and despised as a murderer, chronicles \
                his journey from aristocratic exile on Delos to the far reaches of the Sollan Empire \
                and the alien war that reshaped humanity."
            ),
        };
        render_book_detail_sheet(&mut buf, &view, f);
        save_png(&buf, &out_dir.join("ls_13_book_jacket.png"));
    }

    println!("Rendered 32 UI audit screenshots (19 Portrait + 13 Landscape) to {}", out_dir.display());
}
