//! Shared domain types, traits, and settings for the Inkwell native e-ink reader.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::OnceLock;

/// Native Paperwhite 300-PPI default virtual resolution (0.74 aspect ratio).
pub const DEFAULT_WIDTH: u32 = 1072;
pub const DEFAULT_HEIGHT: u32 = 1448;

/// E-ink waveform refresh modes (mirrors Kindle mxcfb / MTK / FBInk modes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RefreshMode {
    /// Full 16-level grayscale flash (clears ghosting on chapter/periodic page turns).
    FullGc16,
    /// Partial 16-level grayscale update (normal page turns, crisp text).
    #[default]
    PartialGc16,
    /// Fast 2-level black/white update (snappy UI taps, sliders, highlights).
    FastDu,
    /// Flash-free 16-level grayscale text update (MediaTek/E-Ink GL16).
    Gl16,
    /// MediaTek/E-Ink Regal ghost-reducing flash-free text update (REAGL / GLR16).
    Reagl,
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

    /// Return the smallest rectangle containing both `self` and `other`.
    pub fn union(self, other: Rect) -> Rect {
        if self.w == 0 || self.h == 0 {
            return other;
        }
        if other.w == 0 || other.h == 0 {
            return self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self
            .x
            .saturating_add(self.w)
            .max(other.x.saturating_add(other.w));
        let y1 = self
            .y
            .saturating_add(self.h)
            .max(other.y.saturating_add(other.h));
        Self {
            x: x0,
            y: y0,
            w: x1.saturating_sub(x0),
            h: y1.saturating_sub(y0),
        }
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

    /// Invert pixels in place within `rect` (clamped safely to buffer bounds).
    pub fn invert_rect(&mut self, rect: Rect) {
        let x0 = rect.x.min(self.width) as usize;
        let y0 = rect.y.min(self.height) as usize;
        let x1 = rect.x.saturating_add(rect.w).min(self.width) as usize;
        let y1 = rect.y.saturating_add(rect.h).min(self.height) as usize;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let stride = self.width as usize;
        for y in y0..y1 {
            let row = y * stride;
            for p in &mut self.pixels[row + x0..row + x1] {
                *p = 255 - *p;
            }
        }
    }

    /// Invert pixels in place inside a rounded rectangle (circle/pill when `radius >= min(w,h)/2`).
    /// Calling twice restores the exact original pixels.
    pub fn invert_rounded_rect(&mut self, rect: Rect, radius: u32) {
        if rect.w <= 2 || rect.h <= 2 {
            self.invert_rect(rect);
            return;
        }
        // Inset by 1px so the invert flash stays strictly inside rounded borders.
        let ix = rect.x.saturating_add(1);
        let iy = rect.y.saturating_add(1);
        let iw = rect.w.saturating_sub(2);
        let ih = rect.h.saturating_sub(2);

        let x0 = ix.min(self.width) as i32;
        let y0 = iy.min(self.height) as i32;
        let x1 = ix.saturating_add(iw).min(self.width) as i32;
        let y1 = iy.saturating_add(ih).min(self.height) as i32;
        if x1 <= x0 || y1 <= y0 {
            return;
        }

        let r = (radius as i32).min(iw as i32 / 2).min(ih as i32 / 2);
        let r_sq = r * r;
        let left_cx = x0 + r;
        let right_cx = x1 - 1 - r;
        let top_cy = y0 + r;
        let bot_cy = y1 - 1 - r;
        let stride = self.width as usize;

        for y in y0..y1 {
            let dy = if y < top_cy {
                top_cy - y
            } else if y > bot_cy {
                y - bot_cy
            } else {
                0
            };
            let dy_sq = dy * dy;
            let row = (y as usize) * stride;
            for x in x0..x1 {
                if dy != 0 {
                    let dx = if x < left_cx {
                        left_cx - x
                    } else if x > right_cx {
                        x - right_cx
                    } else {
                        0
                    };
                    if dx != 0 && dx * dx + dy_sq > r_sq {
                        continue;
                    }
                }
                let idx = row + (x as usize);
                self.pixels[idx] = 255 - self.pixels[idx];
            }
        }
    }

    /// Copy pixels within `rect` from `src` into `self` (clamped safely to both buffers).
    pub fn blit_rect_from(&mut self, src: &GrayBuffer, rect: Rect) {
        let max_w = self.width.min(src.width);
        let max_h = self.height.min(src.height);
        let x0 = rect.x.min(max_w) as usize;
        let y0 = rect.y.min(max_h) as usize;
        let x1 = rect.x.saturating_add(rect.w).min(max_w) as usize;
        let y1 = rect.y.saturating_add(rect.h).min(max_h) as usize;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let dst_stride = self.width as usize;
        let src_stride = src.width as usize;
        for y in y0..y1 {
            let dst_off = y * dst_stride;
            let src_off = y * src_stride;
            self.pixels[dst_off + x0..dst_off + x1]
                .copy_from_slice(&src.pixels[src_off + x0..src_off + x1]);
        }
    }

    /// Quantize to 16 e-ink grayscale levels (0, 17, 34, ..., 255).
    pub fn quantize_4bit(&mut self) {
        for p in &mut self.pixels {
            *p = ((*p as u16 + 8).min(255) as u8 >> 4) * 17;
        }
    }

    /// Fast `O(1)`-per-pixel 64×64 Blue-Noise 16-level (4-bit) halftoning over a rectangular region.
    /// Uses a rank-equalized 64×64 Interleaved Gradient Noise (isotropic blue-noise) threshold
    /// matrix so sleep covers and in-book illustrations/maps are worm-free, banding-free, and
    /// preserve exact pure black (`0`) and pure white (`255`) with zero DC brightness shift.
    pub fn dither_4bit_rect(&mut self, rx: u32, ry: u32, rw: u32, rh: u32) {
        let x0 = rx.min(self.width) as usize;
        let y0 = ry.min(self.height) as usize;
        let x1 = (rx.saturating_add(rw)).min(self.width) as usize;
        let y1 = (ry.saturating_add(rh)).min(self.height) as usize;
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let lut = blue_noise_64x64();
        let stride = self.width as usize;
        for y in y0..y1 {
            let row_off = y * stride;
            let noise_row = (y & 63) << 6;
            for x in x0..x1 {
                let idx = row_off + x;
                let v = self.pixels[idx];
                let q_lo = v / 17;
                let rem = v % 17;
                if rem == 0 {
                    self.pixels[idx] = q_lo * 17;
                } else {
                    let threshold = lut[noise_row | (x & 63)] as u32;
                    let q = if (rem as u32) * 256 > threshold * 17 + 8 {
                        (q_lo + 1).min(15)
                    } else {
                        q_lo
                    };
                    self.pixels[idx] = q * 17;
                }
            }
        }
    }

    /// Rotate this `W×H` buffer 90° clockwise into an `H×W` buffer
    /// (e.g. `1448×1072` landscape -> `1072×1448` portrait physical framebuffer).
    ///
    /// Pixel `(x, y)` maps to `(H - 1 - y, x)`. Uses 32×32 cache-blocked tiling for fast
    /// L1-friendly memory access on ARM Cortex-A53.
    pub fn rotate_90_cw(&self) -> GrayBuffer {
        let src_w = self.width as usize;
        let src_h = self.height as usize;
        let mut out = GrayBuffer::new(self.height, self.width, 255);
        if src_w == 0 || src_h == 0 {
            return out;
        }
        let dst_w = src_h;
        const TILE: usize = 32;
        let mut ty = 0;
        while ty < src_h {
            let ty_end = (ty + TILE).min(src_h);
            let mut tx = 0;
            while tx < src_w {
                let tx_end = (tx + TILE).min(src_w);
                for y in ty..ty_end {
                    let src_row = y * src_w;
                    let dst_x = src_h - 1 - y;
                    for x in tx..tx_end {
                        out.pixels[x * dst_w + dst_x] = self.pixels[src_row + x];
                    }
                }
                tx += TILE;
            }
            ty += TILE;
        }
        out
    }
}

/// Lazily initialized 64×64 rank-equalized Interleaved Gradient Noise (isotropic blue-noise)
/// threshold matrix with uniform `[0..=255]` distribution across all 4096 cells.
fn blue_noise_64x64() -> &'static [u8; 4096] {
    static MATRIX: OnceLock<[u8; 4096]> = OnceLock::new();
    MATRIX.get_or_init(|| {
        // Compute Jimenez Interleaved Gradient Noise across 64x64 and rank-equalize to [0..=255]
        // so every threshold bucket has exact uniform density (zero DC bias, no directional worms).
        let mut pairs: [(f64, usize); 4096] = [(0.0, 0); 4096];
        for y in 0..64usize {
            let fy = y as f64;
            for x in 0..64usize {
                let fx = x as f64;
                let inner = (0.06711056 * fx + 0.00583715 * fy).fract();
                let val = (52.9829189 * inner).fract();
                let idx = (y << 6) | x;
                pairs[idx] = (val, idx);
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut table = [0u8; 4096];
        for (rank, &(_, idx)) in pairs.iter().enumerate() {
            // Map rank 0..4095 uniformly to 0..255 (16 entries per value).
            table[idx] = (rank >> 4) as u8;
        }
        table
    })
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
    FontSizeDelta(i8),
    Quit,
}

/// Reader typography & hardware settings (persisted per user / per series).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReaderSettings {
    /// Body font family name (e.g. "IBM Plex Serif", "BitterPro", "Literata", "Alegreya").
    pub font_family: String,
    /// Separate UI / Shelf font family name (when `None`, uses auto-discovered UI sans font).
    #[serde(default)]
    pub ui_font_family: Option<String>,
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
    /// Library shelf view mode (`false` = Grid, `true` = List).
    #[serde(default)]
    pub shelf_list_view: bool,
    /// Library shelf grid items per page (`4` = 2x2, `6` = 3x2, `9` = 3x3).
    #[serde(default = "default_shelf_grid")]
    pub shelf_grid: u8,
    /// Library shelf list rows per page (`6` = spacious, `8` = comfortable, `10` = compact).
    #[serde(default = "default_shelf_list_rows")]
    pub shelf_list_rows: u8,
    /// Landscape reading & UI orientation (`false` = portrait, `true` = landscape rotated 90° CW).
    #[serde(default)]
    pub landscape: bool,
    /// In landscape reading mode, render a 2-page open-book spread (`true`) or a single full-width page (`false`).
    #[serde(default = "default_true")]
    pub landscape_two_column: bool,
    /// Reader footer display mode (`0` = Pages+%, `1` = Ch time left, `2` = Book time left, `3` = Hidden, `4` = Hairline).
    #[serde(default)]
    pub footer_mode: u8,
    /// One-handed reader tap-zone profile (`0` = Standard, `1` = Right-Hand, `2` = Left-Hand, `3` = Bottom-Thumb).
    #[serde(default)]
    pub tap_profile: u8,
    /// Active 1-tap reading typography preset (`0` = Custom, `1` = Daylight, `2` = Bedtime, `3` = Compact).
    #[serde(default)]
    pub reading_profile: u8,
    /// Custom monochrome Ex Libris bookplate name shown on Sleep Spread & Colophon.
    #[serde(default = "default_ex_libris")]
    pub ex_libris_name: String,
    /// Kindle WiFi radio state (`true` by default).
    #[serde(default = "default_wifi_enabled")]
    pub wifi_enabled: bool,
    /// Printed-book paper chrome (alternating running header + quiet centered folio footer).
    #[serde(default = "default_true")]
    pub book_paper_mode: bool,
    /// Show optional "Currently Reading" hero card at the top of the shelf.
    #[serde(default = "default_true")]
    pub shelf_show_hero: bool,
    /// Group multi-book series into interactive layered book stacks on the library shelf.
    #[serde(default = "default_true")]
    pub shelf_stack_series: bool,
}

fn default_shelf_grid() -> u8 {
    6
}

fn default_shelf_list_rows() -> u8 {
    8
}

fn default_wifi_enabled() -> bool {
    true
}

fn default_true() -> bool {
    true
}

fn default_ex_libris() -> String {
    "INKWELL EDITION".to_string()
}

impl Default for ReaderSettings {
    fn default() -> Self {
        Self {
            font_family: "IBM Plex Serif".to_string(),
            ui_font_family: None,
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
            shelf_list_view: false,
            shelf_grid: 6,
            shelf_list_rows: 8,
            landscape: false,
            landscape_two_column: true,
            footer_mode: 0,
            tap_profile: 0,
            reading_profile: 0,
            ex_libris_name: default_ex_libris(),
            wifi_enabled: true,
            book_paper_mode: true,
            shelf_show_hero: true,
            shelf_stack_series: true,
        }
    }
}

/// Daily reading ledger entry persisted in `state.json` (keyed by `"YYYY-MM-DD"`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyReadingStat {
    #[serde(default)]
    pub seconds: u64,
    #[serde(default)]
    pub pages: u32,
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
    /// `0` or `1` = regular single book; `>= 2` = collapsed Series Stack card representing `stack_count` books in `series`.
    #[serde(default)]
    pub stack_count: usize,
    /// For collapsed Series Stacks (`stack_count >= 2`): number of finished books in this series.
    #[serde(default)]
    pub stack_finished_count: usize,
    /// `true` when inside a series view and this book is the first unread volume after the last finished/in-progress book.
    #[serde(default)]
    pub is_up_next: bool,
    /// Real whole-book reading progress percentage (`0..=100`).
    #[serde(default)]
    pub progress_percent: u8,
    /// `true` once the reader has reached the end of the book.
    #[serde(default)]
    pub finished: bool,
    /// Total tracked reading time for this book in seconds.
    #[serde(default)]
    pub total_seconds_read: u64,
    /// Unix timestamp when this book was last opened (for sorting / Series Stack cover selection).
    #[serde(default)]
    pub last_opened_unix: u64,
    /// User's personal star rating (`0` = unrated, `1..=5` = stars).
    #[serde(default)]
    pub my_rating: u8,
    /// Community average rating (e.g. from Hardcover, `0.0..=5.0`).
    #[serde(default)]
    pub community_rating: Option<f32>,
}

/// Hardware abstraction for Kindle frontlight, battery, and sleep state.
pub trait HardwareBackend {
    fn set_brightness(&mut self, level: u8);
    fn brightness(&self) -> u8;
    fn set_warmth(&mut self, level: u8);
    fn warmth(&self) -> u8;
    /// Returns `true` if the device has dedicated warm-light LED hardware.
    fn supports_warmth(&self) -> bool {
        true
    }
    fn battery_percent(&self) -> u8;
    fn is_charging(&self) -> bool {
        false
    }
    fn current_ma(&self) -> Option<i32> {
        None
    }
    fn wifi_enabled(&self) -> bool {
        true
    }
    fn set_wifi_enabled(&mut self, _enabled: bool) {}
    fn set_cpu_boost(&mut self, _boost: bool) {}
    fn enter_sleep(&mut self);
    fn wake(&mut self);
}

/// Display abstraction for e-ink framebuffer (Kindle FBInk/mxcfb/MTK) or desktop simulator.
pub trait DisplayBackend {
    fn width(&self) -> u32;
    fn height(&self) -> u32;
    fn flush(&mut self, buffer: &GrayBuffer, dirty: Rect, mode: RefreshMode, dark_mode: bool);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_union_handles_normal_and_empty() {
        let a = Rect { x: 10, y: 20, w: 30, h: 40 };
        let b = Rect { x: 25, y: 5, w: 50, h: 20 };
        assert_eq!(a.union(b), Rect { x: 10, y: 5, w: 65, h: 55 });

        let empty = Rect { x: 0, y: 0, w: 0, h: 0 };
        assert_eq!(a.union(empty), a);
        assert_eq!(empty.union(b), b);
    }

    #[test]
    fn invert_rect_and_blit_rect_clamp_safely() {
        let mut dst = GrayBuffer::new(10, 10, 200);
        dst.invert_rect(Rect { x: 8, y: 8, w: 10, h: 10 });
        assert_eq!(dst.pixels[7 * 10 + 7], 200);
        assert_eq!(dst.pixels[8 * 10 + 8], 55);
        assert_eq!(dst.pixels[9 * 10 + 9], 55);

        let src = GrayBuffer::new(10, 10, 42);
        dst.blit_rect_from(&src, Rect { x: 8, y: 8, w: 20, h: 20 });
        assert_eq!(dst.pixels[7 * 10 + 7], 200);
        assert_eq!(dst.pixels[8 * 10 + 8], 42);
        assert_eq!(dst.pixels[9 * 10 + 9], 42);
    }

    #[test]
    fn blue_noise_dither_preserves_extremes_and_4bit_levels() {
        let mut buf = GrayBuffer::new(64, 64, 128);
        buf.set_pixel(0, 0, 0);
        buf.set_pixel(1, 0, 255);
        buf.dither_4bit_rect(0, 0, 64, 64);

        assert_eq!(buf.pixels[0], 0);
        assert_eq!(buf.pixels[1], 255);
        for &p in &buf.pixels {
            assert_eq!(p % 17, 0, "expected 4-bit quantized value, got {p}");
        }
        // Mean of dithered 128 across 64x64 should be close to 128.
        let sum: u64 = buf.pixels[2..].iter().map(|&p| p as u64).sum();
        let mean = (sum as f64) / ((buf.pixels.len() - 2) as f64);
        assert!((mean - 128.0).abs() < 2.0, "unexpected dither mean: {mean}");
    }

    #[test]
    fn rotate_90_cw_maps_coordinates_and_roundtrips() {
        // 4x2 landscape buffer -> 2x4 portrait buffer.
        let mut buf = GrayBuffer::new(4, 2, 0);
        for y in 0..2u32 {
            for x in 0..4u32 {
                buf.set_pixel(x, y, (y * 10 + x + 1) as u8);
            }
        }
        let rot = buf.rotate_90_cw();
        assert_eq!(rot.width, 2);
        assert_eq!(rot.height, 4);
        // Pixel (x, y) -> (H - 1 - y, x) = (1 - y, x).
        assert_eq!(rot.pixels[0 * 2 + 1], 1); // (0,0) -> (1,0)
        assert_eq!(rot.pixels[3 * 2 + 1], 4); // (3,0) -> (1,3)
        assert_eq!(rot.pixels[0 * 2 + 0], 11); // (0,1) -> (0,0)
        assert_eq!(rot.pixels[3 * 2 + 0], 14); // (3,1) -> (0,3)

        // Four 90-degree clockwise rotations restore the original buffer.
        let full = rot.rotate_90_cw().rotate_90_cw().rotate_90_cw();
        assert_eq!(full.width, buf.width);
        assert_eq!(full.height, buf.height);
        assert_eq!(full.pixels, buf.pixels);
    }

    #[test]
    fn reader_settings_and_hardware_backend_defaults() {
        let s = ReaderSettings::default();
        assert!(!s.landscape);
        assert_eq!(s.footer_mode, 0);
        assert!(s.wifi_enabled);
        assert!(s.book_paper_mode);
        assert!(s.shelf_stack_series);
        assert!(default_wifi_enabled());
        assert!(default_true());

        struct MinimalHw;
        impl HardwareBackend for MinimalHw {
            fn set_brightness(&mut self, _level: u8) {}
            fn brightness(&self) -> u8 { 12 }
            fn set_warmth(&mut self, _level: u8) {}
            fn warmth(&self) -> u8 { 0 }
            fn battery_percent(&self) -> u8 { 80 }
            fn enter_sleep(&mut self) {}
            fn wake(&mut self) {}
        }

        let mut hw = MinimalHw;
        assert!(!hw.is_charging());
        assert_eq!(hw.current_ma(), None);
        assert!(hw.wifi_enabled());
        hw.set_wifi_enabled(false);
        hw.set_cpu_boost(true);
    }
}
