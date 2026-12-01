//! Hardware Abstraction Layer (HAL) for the Inkwell e-ink reader.
//!
//! Provides:
//! - [`sleep_cover`]: Full-screen aspect-fill book cover sleep screen renderer and minimalist fallback.
//! - [`simulator`]: Desktop e-ink simulator (`winit` 0.30 + `softbuffer` 0.4) with 4-bit quantization,
//!   Dark Mode inversion, and frontlight brightness/warmth simulation.
//! - [`kindle`]: Native Kindle Linux `/dev/fb0` + `mxcfb` display backend, sysfs hardware backend,
//!   `/dev/input/event*` `evdev` touchscreen driver, and cross-platform [`kindle::touch_logic`]
//!   calibration & gesture recognition state machine.

pub mod kindle;
pub mod simulator;
pub mod sleep_cover;
