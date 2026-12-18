//! Minimalist 2D grayscale e-ink UI kit for Inkwell.

pub mod book_detail_sheet;
pub mod draw;
pub mod fictionary;
pub mod filter_sheet;
pub mod keyboard;
pub mod reader_hud;
pub mod settings_sheet;
pub mod shelf;
pub mod stats_sheet;
pub mod theme;
pub mod toc_sheet;
pub mod wifi_sheet;

pub use book_detail_sheet::{BookDetailAction, BookDetailView};
pub use draw::UiFont;
pub use fictionary::{FictionaryDb, FictionaryEntry};
pub use filter_sheet::{FilterKind, FilterOption, FilterSheetAction, FILTER_ROWS_PER_PAGE};
pub use keyboard::KeyboardAction;
pub use reader_hud::{
    image_viewer_hud_hit_test, previously_hit_test, ref_peek_hit_test, render_image_viewer_hud,
    render_previously_card, render_ref_peek_card, ColophonAction, HudAction, ImageViewerAction,
    PreviouslyAction, ReaderHudState, RefPeekAction,
};
pub use settings_sheet::{MarginPreset, SettingsAction, SettingsTab};
pub use shelf::{ShelfAction, ShelfFilter, ShelfGrid, ShelfSort, ShelfState, ShelfViewMode};
pub use stats_sheet::{DayBar, ReadingStatsView, StatsAction, StatsBookRow};
pub use toc_sheet::{
    notebook_hit_rect, notebook_hit_test, render_notebook_sheet, BookmarkRow, HighlightRow,
    TocAction, TocRow, TOC_ROWS_PER_PAGE,
};
pub use wifi_sheet::{WifiRow, WifiSheetAction, WIFI_ROWS_PER_PAGE};
