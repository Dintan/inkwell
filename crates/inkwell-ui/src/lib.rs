//! Minimalist 2D grayscale e-ink UI kit for Inkwell.

pub mod draw;
pub mod fictionary;
pub mod reader_hud;
pub mod settings_sheet;
pub mod shelf;

pub use draw::UiFont;
pub use fictionary::{FictionaryDb, FictionaryEntry};
pub use reader_hud::{HudAction, ReaderHudState};
pub use settings_sheet::{MarginPreset, SettingsAction, SettingsTab};
pub use shelf::{ShelfAction, ShelfState};
