//! Hardware Abstraction Layer (HAL) for the Inkwell e-ink reader.
//!
//! Provides:
//! - [`sleep_cover`]: Full-screen aspect-fill book cover sleep screen renderer and minimalist fallback.
//! - [`simulator`]: Desktop e-ink simulator (`winit` 0.30 + `softbuffer` 0.4) with 4-bit quantization,
//!   Dark Mode inversion, and frontlight brightness/warmth simulation.
//! - `kindle` (Linux only): Native Kindle `/dev/fb0` + `mxcfb` display backend and sysfs hardware backend.

pub mod simulator;
pub mod sleep_cover;

#[cfg(target_os = "linux")]
pub mod kindle;
