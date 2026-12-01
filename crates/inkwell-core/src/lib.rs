//! Shared domain types, traits, and settings for the Inkwell native e-ink reader.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Native Paperwhite 300-PPI default virtual resolution (0.74 aspect ratio).
pub const DEFAULT_WIDTH: u32 = 1072;
pub const DEFAULT_HEIGHT: u32 = 1448;

/// E-ink waveform refresh modes (mirrors Kindle mxcfb / MTK / FBInk modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshMode {
    /// Full 16-level grayscale flash (clears ghosting on chapter/periodic page turns).
    FullGc16,
    /// Partial 16-level grayscale update (normal page turns, crisp text).
    PartialGc16,
    /// Fast 2-level black/white update (snappy UI taps, sliders, highlights).
    FastDu,
}

/// Dirty rectangle in framebuffer pixel coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn full(w: u32, h: u32) -> Self {
        Self { x: 0, y: 0, w, h }
    }
}

/// 8-bit grayscale pixel buffer (0 = black, 255 = white).
/// Quantized to 16 e-ink shades on flush; inverted in Dark Mode.
#[derive(Debug, Clone)]
pub struct GrayBuffer {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl GrayBuffer {
    pub fn new(width: u32, height: u32, fill: u8) -> Self {
        Self {
            width,
            height,
            pixels: vec![fill; (width as usize) * (height as usize)],
        }
    }

    #[inline]
    pub fn fill(&mut self, value: u8) {
        self.pixels.fill(value);
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, val: u8) {
        if x < self.width && y < self.height {
            self.pixels[(y * self.width + x) as usize] = val;
        }
    }

    #[inline]
    pub fn blend_pixel(&mut self, x: u32, y: u32, gray: u8, alpha: u8) {
        if x >= self.width || y >= self.height || alpha == 0 {
            return;
        }
        let idx = (y * self.width + x) as usize;
        if alpha == 255 {
            self.pixels[idx] = gray;
        } else {
            let dst = self.pixels[idx] as u32;
            let src = gray as u32;
            let a = alpha as u32;
            self.pixels[idx] = ((src * a + dst * (255 - a)) / 255) as u8;
        }
    }

    /// Invert all pixels in place for Dark Mode.
    pub fn invert(&mut self) {
        for p in &mut self.pixels {
            *p = 255 - *p;
        }
    }

    /// Quantize to 16 e-ink grayscale levels (0, 17, 34, ..., 255).
    pub fn quantize_4bit(&mut self) {
        for p in &mut self.pixels {
            *p = ((*p as u16 + 8).min(255) as u8 >> 4) * 17;
        }
    }

    /// Floyd-Steinberg 16-level (4-bit) error-diffusion dithering over a rectangular region.
    /// Eliminates posterization/banding on painted book covers and illustrations on 16-shade e-ink!
    pub fn dither_4bit_rect(&mut self, rx: u32, ry: u32, rw: u32, rh: u32) {
        let x0 = rx.min(self.width) as usize;
        let y0 = ry.min(self.height) as usize;
        let x1 = (rx.saturating_add(rw)).min(self.width) as usize;
        let y1 = (ry.saturating_add(rh)).min(self.height) as usize;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let w = x1 - x0;
        let h = y1 - y0;
        let stride = self.width as usize;
        let mut work = vec![0.0f32; w * h];
        for yy in 0..h {
            let row_off = (y0 + yy) * stride + x0;
            for xx in 0..w {
                work[yy * w + xx] = self.pixels[row_off + xx] as f32;
            }
        }
        for yy in 0..h {
            for xx in 0..w {
                let idx = yy * w + xx;
                let old = work[idx].clamp(0.0, 255.0);
                let level = (old / 17.0).round().clamp(0.0, 15.0);
                let new_val = level * 17.0;
                let err = old - new_val;
                self.pixels[(y0 + yy) * stride + (x0 + xx)] = new_val as u8;

                if xx + 1 < w {
                    work[idx + 1] += err * (7.0 / 16.0);
                }
                if yy + 1 < h {
                    let next_row = (yy + 1) * w;
                    if xx > 0 {
                        work[next_row + xx - 1] += err * (3.0 / 16.0);
                    }
                    work[next_row + xx] += err * (5.0 / 16.0);
                    if xx + 1 < w {
                        work[next_row + xx + 1] += err * (1.0 / 16.0);
                    }
                }
            }
        }
    }
}

/// Touch / key input events unified across Windows simulator and Kindle `/dev/input/event*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    Tap { x: u32, y: u32 },
    LongPress { x: u32, y: u32 },
    SwipeLeft,
    SwipeRight,
    NextPage,
    PrevPage,
    ToggleMenu,
    ToggleDarkMode,
    ToggleSleepCover,
    BrightnessDelta(i8),
    WarmthDelta(i8),
    Quit,
}

/// Reader typography & hardware settings (persisted per user / per series).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReaderSettings {
    /// Body font family name (e.g. "IBM Plex Serif", "BitterPro", "Literata", "Alegreya").
    pub font_family: String,
    /// Body font size in pixels at 300 PPI (default ~34.0px ≈ 8.2pt on 300 PPI Paperwhite).
    pub font_size_px: f32,
    /// Stem-darkening / weight boost 0..=5 (mirrors Kindle's Bold slider!).
    pub bold_level: u8,
    /// Line height multiplier (e.g. 1.38).
    pub line_height: f32,
    /// Horizontal page margin in pixels.
    pub margin_x: u32,
    /// Vertical page margin in pixels.
    pub margin_y: u32,
    /// Enable Knuth-Plass full-paragraph justification (false = ragged right).
    pub justify: bool,
    /// Enable TeX hyphenation (EN / ES / DE).
    pub hyphenate: bool,
    /// Frontlight brightness 0..=24 (mirrors Kindle's 0–24 frontlight scale).
    pub brightness: u8,
    /// Frontlight warmth 0..=24 (mirrors Kindle PW5/Oasis warm LED scale).
    pub warmth: u8,
    /// Dark mode (white text on black e-ink background).
    pub dark_mode: bool,
    /// Show current book cover full-screen on sleep/suspend.
    pub display_cover_on_sleep: bool,
    /// Full GC16 flash every N page turns to eliminate ghosting.
    pub full_refresh_every: u8,
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            font_family: "IBM Plex Serif".to_string(),
            font_size_px: 34.0,
            bold_level: 1,
            line_height: 1.40,
            margin_x: 72,
            margin_y: 84,
            justify: true,
            hyphenate: true,
            brightness: 14,
            warmth: 6,
            dark_mode: false,
            display_cover_on_sleep: true,
            full_refresh_every: 6,
        }
    }
}

/// Library book summary for the 0.74 cover shelf UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BookEntry {
    pub id: String,
    pub title: String,
    pub author: String,
    pub series: Option<String>,
    pub series_index: Option<f32>,
    pub language: String,
    pub path: PathBuf,
    pub cover_bytes: Option<Vec<u8>>,
    pub last_chapter: usize,
    pub last_page: usize,
}

/// Hardware abstraction for Kindle frontlight, battery, and sleep state.
pub trait HardwareBackend {
    fn set_brightness(&mut self, level: u8);
    fn brightness(&self) -> u8;
    fn set_warmth(&mut self, level: u8);
    fn warmth(&self) -> u8;
    fn battery_percent(&self) -> u8;
    fn enter_sleep(&mut self);
    fn wake(&mut self);
}

/// Display abstraction for e-ink framebuffer (Kindle FBInk/mxcfb/MTK) or desktop simulator.
pub trait DisplayBackend {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn flush(&mut self, buffer: &GrayBuffer, dirty: Rect, mode: RefreshMode, dark_mode: bool);
}
