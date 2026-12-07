//! Hardware Abstraction Layer (HAL) for the Inkwell e-ink reader.
//!
//! Provides:
//! - [`SimFrameState`]: Shared frame presentation & lifecycle state returned by display/input callbacks.
//! - [`sleep_cover`]: Full-screen aspect-fill book cover sleep screen renderer and minimalist fallback.
//! - `simulator` (non-Linux): Desktop e-ink simulator (`winit` 0.30 + `softbuffer` 0.4) with 4-bit
//!   quantization, Dark Mode inversion, and frontlight brightness/warmth simulation.
//! - [`kindle`]: Native Kindle Linux `/dev/fb0` + `mxcfb` display backend, sysfs hardware backend,
//!   `/dev/input/event*` `evdev` touchscreen driver, and cross-platform [`kindle::touch_logic`]
//!   calibration & gesture recognition state machine.

/// Frame presentation & lifecycle state returned by the display/input event callback.
///
/// Shared by both the desktop simulator (`not(target_os = "linux")`) and the native
/// Kindle event loop (`target_os = "linux"`).
#[derive(Debug, Clone, Copy)]
pub struct SimFrameState {
    pub dirty: bool,
    pub dark_mode: bool,
    pub sleeping: bool,
    pub quit: bool,
    pub damage_rect: Option<inkwell_core::Rect>,
    pub refresh_mode: inkwell_core::RefreshMode,
    pub feedback_rect: Option<inkwell_core::Rect>,
    pub landscape: bool,
}

impl Default for SimFrameState {
    fn default() -> Self {
        Self {
            dirty: false,
            dark_mode: false,
            sleeping: false,
            quit: false,
            damage_rect: None,
            refresh_mode: inkwell_core::RefreshMode::PartialGc16,
            feedback_rect: None,
            landscape: false,
        }
    }
}

pub mod kindle;
#[cfg(not(target_os = "linux"))]
pub mod simulator;
pub mod sleep_cover;
pub mod wifi;
