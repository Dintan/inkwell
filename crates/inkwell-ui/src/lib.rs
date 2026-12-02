//! Minimalist 2D grayscale e-ink UI kit for Inkwell.

pub mod draw;
pub mod fictionary;
pub mod filter_sheet;
pub mod keyboard;
pub mod reader_hud;
pub mod settings_sheet;
pub mod shelf;
pub mod toc_sheet;

pub use draw::UiFont;
pub use fictionary::{FictionaryDb, FictionaryEntry};
pub use filter_sheet::{FilterKind, FilterOption, FilterSheetAction, FILTER_ROWS_PER_PAGE};
pub use keyboard::KeyboardAction;
pub use reader_hud::{HudAction, ReaderHudState};
pub use settings_sheet::{MarginPreset, SettingsAction, SettingsTab};
pub use shelf::{ShelfAction, ShelfFilter, ShelfGrid, ShelfSort, ShelfState, ShelfViewMode};
pub use toc_sheet::{BookmarkRow, TocAction, TocRow, TOC_ROWS_PER_PAGE};
