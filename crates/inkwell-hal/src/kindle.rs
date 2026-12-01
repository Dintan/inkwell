//! Native Kindle Linux HAL: `/dev/fb0` e-ink framebuffer + `mxcfb` / MTK refresh ioctls
//! and Kindle sysfs frontlight, warmth, battery, and sleep/wake controls.

#![cfg(target_os = "linux")]

use anyhow::{bail, Context, Result};
use inkwell_core::{DisplayBackend, GrayBuffer, HardwareBackend, Rect, RefreshMode};
use log::{debug, warn};
use std::fs::{self, File, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::ptr;

const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;

// Standard mxcfb waveform and update mode constants.
const WAVEFORM_MODE_DU: u32 = 1;
const WAVEFORM_MODE_GC16: u32 = 2;
const UPDATE_MODE_PARTIAL: u32 = 0;
const UPDATE_MODE_FULL: u32 = 1;
const TEMP_USE_AMBIENT: i32 = 0x1000;

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FbBitfield {
    offset: u32,
    length: u32,
    msb_right: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct FbVarScreenInfo {
    xres: u32,
    yres: u32,
    xres_virtual: u32,
    yres_virtual: u32,
    xoffset: u32,
    yoffset: u32,
    bits_per_pixel: u32,
    grayscale: u32,
    red: FbBitfield,
    green: FbBitfield,
    blue: FbBitfield,
    transp: FbBitfield,
    nonstd: u32,
    activate: u32,
    height: u32,
    width: u32,
    accel_flags: u32,
    pixclock: u32,
    left_margin: u32,
    right_margin: u32,
    upper_margin: u32,
    lower_margin: u32,
    hsync_len: u32,
    vsync_len: u32,
    sync: u32,
    vmode: u32,
    rotate: u32,
    colorspace: u32,
    reserved: [u32; 4],
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MxcfbRect {
    top: u32,
    left: u32,
    width: u32,
    height: u32,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MxcfbAltBufferData {
    phys_addr: u32,
    width: u32,
    height: u32,
    alt_update_region: MxcfbRect,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MxcfbUpdateData {
    update_region: MxcfbRect,
    waveform_mode: u32,
    update_mode: u32,
    update_marker: u32,
    temp: i32,
    flags: u32,
    alt_buffer_data: MxcfbAltBufferData,
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
struct MxcfbUpdateDataV2 {
    update_region: MxcfbRect,
    waveform_mode: u32,
    update_mode: u32,
    update_marker: u32,
    temp: i32,
    flags: u32,
    dither_mode: i32,
    quant_bit: i32,
    alt_buffer_data: MxcfbAltBufferData,
}

const fn iow_fb(nr: u32, size: usize) -> libc::c_ulong {
    ((1u32 << 30) | ((size as u32) << 16) | ((b'F' as u32) << 8) | nr) as libc::c_ulong
}

const MXCFB_SEND_UPDATE_V1: libc::c_ulong = iow_fb(0x2E, std::mem::size_of::<MxcfbUpdateData>());
const MXCFB_SEND_UPDATE_V2: libc::c_ulong = iow_fb(0x2E, std::mem::size_of::<MxcfbUpdateDataV2>());

/// Native Kindle `/dev/fb0` display backend with `mxcfb` / MTK e-ink waveform updates.
pub struct KindleDisplay {
    file: File,
    mmap_ptr: *mut u8,
    mmap_len: usize,
    width: u32,
    height: u32,
    stride_px: u32,
    bpp: u32,
    marker: u32,
}

impl KindleDisplay {
    /// Open `/dev/fb0`, query `FBIOGET_VSCREENINFO`, and `mmap` the framebuffer.
    pub fn open() -> Result<Self> {
        Self::open_path("/dev/fb0")
    }

    /// Open a specific framebuffer device path (e.g. `/dev/fb0`).
    pub fn open_path(path: &str) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .with_context(|| format!("failed to open framebuffer device {path}"))?;

        let mut vinfo = FbVarScreenInfo::default();
        let ret = unsafe { libc::ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO as _, &mut vinfo) };
        if ret < 0 {
            bail!(
                "FBIOGET_VSCREENINFO ioctl failed on {path}: {}",
                std::io::Error::last_os_error()
            );
        }

        let width = vinfo.xres;
        let height = vinfo.yres;
        let stride_px = if vinfo.xres_virtual >= width {
            vinfo.xres_virtual
        } else {
            width
        };
        let bpp = vinfo.bits_per_pixel;
        let bytes_per_pixel = ((bpp + 7) / 8) as usize;
        let mmap_len = (stride_px as usize) * (height as usize) * bytes_per_pixel;
        if mmap_len == 0 {
            bail!("framebuffer {path} reported zero size ({width}x{height} @ {bpp}bpp)");
        }

        let ptr = unsafe {
            libc::mmap(
                ptr::null_mut(),
                mmap_len,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            bail!(
                "mmap failed for {path} ({mmap_len} bytes): {}",
                std::io::Error::last_os_error()
            );
        }

        debug!("Opened Kindle framebuffer {path}: {width}x{height} (stride={stride_px}, bpp={bpp})");

        Ok(Self {
            file,
            mmap_ptr: ptr as *mut u8,
            mmap_len,
            width,
            height,
            stride_px,
            bpp,
            marker: 1,
        })
    }

    fn send_mxcfb_update(&mut self, region: MxcfbRect, mode: RefreshMode) {
        let (waveform_mode, update_mode) = match mode {
            RefreshMode::FullGc16 => (WAVEFORM_MODE_GC16, UPDATE_MODE_FULL),
            RefreshMode::PartialGc16 => (WAVEFORM_MODE_GC16, UPDATE_MODE_PARTIAL),
            RefreshMode::FastDu => (WAVEFORM_MODE_DU, UPDATE_MODE_PARTIAL),
        };

        self.marker = self.marker.wrapping_add(1).max(1);

        let data_v1 = MxcfbUpdateData {
            update_region: region,
            waveform_mode,
            update_mode,
            update_marker: self.marker,
            temp: TEMP_USE_AMBIENT,
            flags: 0,
            alt_buffer_data: MxcfbAltBufferData::default(),
        };

        let ret = unsafe { libc::ioctl(self.file.as_raw_fd(), MXCFB_SEND_UPDATE_V1 as _, &data_v1) };
        if ret < 0 {
            // Fall back to v2 struct layout used on newer Kindle/MTK kernels.
            let data_v2 = MxcfbUpdateDataV2 {
                update_region: region,
                waveform_mode,
                update_mode,
                update_marker: self.marker,
                temp: TEMP_USE_AMBIENT,
                flags: 0,
                dither_mode: 0,
                quant_bit: 0,
                alt_buffer_data: MxcfbAltBufferData::default(),
            };
            let ret2 =
                unsafe { libc::ioctl(self.file.as_raw_fd(), MXCFB_SEND_UPDATE_V2 as _, &data_v2) };
            if ret2 < 0 {
                warn!(
                    "MXCFB_SEND_UPDATE ioctl failed (v1 & v2): {}",
                    std::io::Error::last_os_error()
                );
            }
        }
    }
}

impl Drop for KindleDisplay {
    fn drop(&mut self) {
        if !self.mmap_ptr.is_null() && self.mmap_len > 0 {
            unsafe {
                libc::munmap(self.mmap_ptr as *mut libc::c_void, self.mmap_len);
            }
            self.mmap_ptr = ptr::null_mut();
        }
    }
}

impl DisplayBackend for KindleDisplay {
    fn width(&self) -> u32 {
        self.width
    }

    fn height(&self) -> u32 {
        self.height
    }

    fn flush(&mut self, buffer: &GrayBuffer, dirty: Rect, mode: RefreshMode, dark_mode: bool) {
        let max_w = self.width.min(buffer.width);
        let max_h = self.height.min(buffer.height);
        if max_w == 0 || max_h == 0 {
            return;
        }

        let x0 = dirty.x.min(max_w);
        let y0 = dirty.y.min(max_h);
        let x1 = dirty.x.saturating_add(dirty.w).min(max_w);
        let y1 = dirty.y.saturating_add(dirty.h).min(max_h);
        if x1 <= x0 || y1 <= y0 {
            return;
        }

        let fb_slice = unsafe { std::slice::from_raw_parts_mut(self.mmap_ptr, self.mmap_len) };
        let src_stride = buffer.width as usize;
        let dst_stride = self.stride_px as usize;

        for y in y0..y1 {
            let src_row = (y as usize) * src_stride;
            let dst_row = (y as usize) * dst_stride;

            for x in x0..x1 {
                let mut g = buffer.pixels[src_row + (x as usize)];
                if dark_mode {
                    g = 255 - g;
                }
                // 4-bit (16-shade) e-ink quantization.
                let q = (g >> 4) * 17;

                let dst_px = dst_row + (x as usize);
                match self.bpp {
                    8 => {
                        if dst_px < fb_slice.len() {
                            fb_slice[dst_px] = q;
                        }
                    }
                    16 => {
                        let off = dst_px * 2;
                        if off + 1 < fb_slice.len() {
                            let r5 = (q as u16) >> 3;
                            let g6 = (q as u16) >> 2;
                            let b5 = (q as u16) >> 3;
                            let rgb565 = (r5 << 11) | (g6 << 5) | b5;
                            let bytes = rgb565.to_le_bytes();
                            fb_slice[off] = bytes[0];
                            fb_slice[off + 1] = bytes[1];
                        }
                    }
                    32 => {
                        let off = dst_px * 4;
                        if off + 3 < fb_slice.len() {
                            fb_slice[off] = q;
                            fb_slice[off + 1] = q;
                            fb_slice[off + 2] = q;
                            fb_slice[off + 3] = 0xFF;
                        }
                    }
                    _ => {}
                }
            }
        }

        let region = MxcfbRect {
            top: y0,
            left: x0,
            width: x1 - x0,
            height: y1 - y0,
        };
        self.send_mxcfb_update(region, mode);
    }
}

/// Native Kindle sysfs hardware backend (frontlight brightness, warmth, battery, sleep/wake).
pub struct KindleHardware {
    brightness_path: Option<PathBuf>,
    brightness_max: u32,
    warmth_path: Option<PathBuf>,
    warmth_max: u32,
    battery_path: Option<PathBuf>,
    brightness: u8,
    saved_brightness: u8,
    warmth: u8,
    sleeping: bool,
}

impl KindleHardware {
    const BRIGHTNESS_CANDIDATES: &'static [&'static str] = &[
        "/sys/class/backlight/max77696-bl/brightness",
        "/sys/class/backlight/mxc_msp430.0/brightness",
        "/sys/class/backlight/bl/brightness",
    ];

    const WARMTH_CANDIDATES: &'static [&'static str] = &[
        "/sys/class/backlight/max77696-warm/brightness",
        "/sys/class/backlight/amber/brightness",
    ];

    const BATTERY_CANDIDATES: &'static [&'static str] = &[
        "/sys/class/power_supply/max77696-battery/capacity",
        "/sys/class/power_supply/bd71827_bat/capacity",
        "/sys/class/power_supply/battery/capacity",
    ];

    /// Probe Kindle sysfs nodes and initialize hardware state.
    pub fn new() -> Self {
        let brightness_path = first_existing(Self::BRIGHTNESS_CANDIDATES);
        let brightness_max = brightness_path
            .as_deref()
            .and_then(read_sibling_max_brightness)
            .unwrap_or(24);
        let brightness = brightness_path
            .as_deref()
            .and_then(read_u32_sysfs)
            .map(|raw| scale_from_hw(raw, brightness_max))
            .unwrap_or(12);

        let warmth_path = first_existing(Self::WARMTH_CANDIDATES);
        let warmth_max = warmth_path
            .as_deref()
            .and_then(read_sibling_max_brightness)
            .unwrap_or(24);
        let warmth = warmth_path
            .as_deref()
            .and_then(read_u32_sysfs)
            .map(|raw| scale_from_hw(raw, warmth_max))
            .unwrap_or(0);

        let battery_path = first_existing(Self::BATTERY_CANDIDATES);

        Self {
            brightness_path,
            brightness_max,
            warmth_path,
            warmth_max,
            battery_path,
            brightness,
            saved_brightness: brightness,
            warmth,
            sleeping: false,
        }
    }

    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    fn write_brightness_raw(&self, level: u8) {
        if let Some(path) = &self.brightness_path {
            let raw = scale_to_hw(level, self.brightness_max);
            if let Err(err) = fs::write(path, raw.to_string()) {
                warn!("failed to write Kindle brightness to {}: {err}", path.display());
            }
        }
    }

    fn write_warmth_raw(&self, level: u8) {
        if let Some(path) = &self.warmth_path {
            let raw = scale_to_hw(level, self.warmth_max);
            if let Err(err) = fs::write(path, raw.to_string()) {
                warn!("failed to write Kindle warmth to {}: {err}", path.display());
            }
        }
    }
}

impl Default for KindleHardware {
    fn default() -> Self {
        Self::new()
    }
}

impl HardwareBackend for KindleHardware {
    fn set_brightness(&mut self, level: u8) {
        let clamped = level.min(24);
        self.brightness = clamped;
        if !self.sleeping {
            self.write_brightness_raw(clamped);
        }
    }

    fn brightness(&self) -> u8 {
        self.brightness
    }

    fn set_warmth(&mut self, level: u8) {
        let clamped = level.min(24);
        self.warmth = clamped;
        if !self.sleeping {
            self.write_warmth_raw(clamped);
        }
    }

    fn warmth(&self) -> u8 {
        self.warmth
    }

    fn battery_percent(&self) -> u8 {
        self.battery_path
            .as_deref()
            .and_then(read_u32_sysfs)
            .map(|v| v.min(100) as u8)
            .unwrap_or(100)
    }

    fn enter_sleep(&mut self) {
        if !self.sleeping {
            self.saved_brightness = self.brightness;
            self.sleeping = true;
            self.write_brightness_raw(0);
            debug!("KindleHardware entered sleep (frontlight off)");
        }
    }

    fn wake(&mut self) {
        if self.sleeping {
            self.sleeping = false;
            self.brightness = self.saved_brightness;
            self.write_brightness_raw(self.brightness);
            self.write_warmth_raw(self.warmth);
            debug!("KindleHardware woke up (brightness={})", self.brightness);
        }
    }
}

fn first_existing(candidates: &[&str]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|p| p.exists())
}

fn read_u32_sysfs(path: &Path) -> Option<u32> {
    fs::read_to_string(path).ok()?.trim().parse::<u32>().ok()
}

fn read_sibling_max_brightness(brightness_path: &Path) -> Option<u32> {
    let max_path = brightness_path.parent()?.join("max_brightness");
    read_u32_sysfs(&max_path).filter(|&v| v > 0)
}

fn scale_to_hw(level: u8, max_hw: u32) -> u32 {
    let clamped = (level.min(24)) as u32;
    (clamped * max_hw + 12) / 24
}

fn scale_from_hw(raw: u32, max_hw: u32) -> u8 {
    if max_hw == 0 {
        return 0;
    }
    (((raw.min(max_hw) * 24) + (max_hw / 2)) / max_hw).min(24) as u8
}
