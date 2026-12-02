//! Desktop e-ink simulator powered by `winit` 0.30 and `softbuffer` 0.4.
//!
//! Renders an 8-bit `GrayBuffer` with 4-bit (16-shade) e-ink quantization, Dark Mode
//! inversion, and simulated Kindle frontlight brightness (0..=24) + warm-amber LED
//! tint (0..=24).

use anyhow::{Context, Result};
use inkwell_core::{GrayBuffer, HardwareBackend, InputEvent};
use log::warn;
use softbuffer::{Context as SoftContext, Surface};
use std::num::NonZeroU32;
use std::sync::Arc;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

/// Simulated Kindle hardware backend for desktop testing.
#[derive(Debug, Clone)]
pub struct SimulatorHardware {
    brightness: u8,
    warmth: u8,
    sleeping: bool,
    battery: u8,
    wifi_enabled: bool,
}

impl SimulatorHardware {
    pub fn new(brightness: u8, warmth: u8) -> Self {
        Self {
            brightness: brightness.min(24),
            warmth: warmth.min(24),
            sleeping: false,
            battery: 94,
            wifi_enabled: true,
        }
    }

    pub fn is_sleeping(&self) -> bool {
        self.sleeping
    }

    pub fn set_battery(&mut self, percent: u8) {
        self.battery = percent.min(100);
    }
}

impl HardwareBackend for SimulatorHardware {
    fn set_brightness(&mut self, level: u8) {
        self.brightness = level.min(24);
    }

    fn brightness(&self) -> u8 {
        self.brightness
    }

    fn set_warmth(&mut self, level: u8) {
        self.warmth = level.min(24);
    }

    fn warmth(&self) -> u8 {
        self.warmth
    }

    fn battery_percent(&self) -> u8 {
        self.battery
    }

    fn wifi_enabled(&self) -> bool {
        self.wifi_enabled
    }

    fn set_wifi_enabled(&mut self, enabled: bool) {
        self.wifi_enabled = enabled;
    }

    fn enter_sleep(&mut self) {
        self.sleeping = true;
    }

    fn wake(&mut self) {
        self.sleeping = false;
    }
}

pub use crate::SimFrameState;

/// Aspect-preserving viewport rectangle inside the physical window surface.
#[derive(Debug, Clone, Copy)]
struct Viewport {
    x: u32,
    y: u32,
    w: u32,
    h: u32,
}

impl Viewport {
    fn fit(win_w: u32, win_h: u32, buf_w: u32, buf_h: u32) -> Self {
        if win_w == 0 || win_h == 0 || buf_w == 0 || buf_h == 0 {
            return Self { x: 0, y: 0, w: 0, h: 0 };
        }
        let target_aspect = (buf_w as f64) / (buf_h as f64);
        let win_aspect = (win_w as f64) / (win_h as f64);

        let (w, h) = if win_aspect > target_aspect {
            let h = win_h;
            let w = ((h as f64) * target_aspect).round().max(1.0) as u32;
            (w.min(win_w), h)
        } else {
            let w = win_w;
            let h = ((w as f64) / target_aspect).round().max(1.0) as u32;
            (w, h.min(win_h))
        };

        let x = (win_w.saturating_sub(w)) / 2;
        let y = (win_h.saturating_sub(h)) / 2;
        Self { x, y, w, h }
    }

    fn map_point(&self, px: f64, py: f64, buf_w: u32, buf_h: u32) -> Option<(u32, u32)> {
        if self.w == 0 || self.h == 0 {
            return None;
        }
        let rx = px - (self.x as f64);
        let ry = py - (self.y as f64);
        if rx < 0.0 || ry < 0.0 || rx >= (self.w as f64) || ry >= (self.h as f64) {
            return None;
        }
        let bx = ((rx / (self.w as f64)) * (buf_w as f64))
            .floor()
            .clamp(0.0, (buf_w.saturating_sub(1)) as f64) as u32;
        let by = ((ry / (self.h as f64)) * (buf_h as f64))
            .floor()
            .clamp(0.0, (buf_h.saturating_sub(1)) as f64) as u32;
        Some((bx, by))
    }
}

struct SimulatorApp<F> {
    title: String,
    portrait_w: u32,
    portrait_h: u32,
    buffer: GrayBuffer,
    hw: SimulatorHardware,
    on_event: F,
    frame_state: SimFrameState,
    window: Option<Arc<Window>>,
    _context: Option<SoftContext<Arc<Window>>>,
    surface: Option<Surface<Arc<Window>, Arc<Window>>>,
    cursor_pos: (f64, f64),
    initialized: bool,
}

impl<F> SimulatorApp<F>
where
    F: FnMut(Option<InputEvent>, &mut GrayBuffer, &mut SimulatorHardware) -> SimFrameState + 'static,
{
    fn dispatch_event(&mut self, event: Option<InputEvent>, event_loop: &ActiveEventLoop) {
        let mut state = (self.on_event)(event, &mut self.buffer, &mut self.hw);
        let target_w = if state.landscape { self.portrait_h } else { self.portrait_w };
        let target_h = if state.landscape { self.portrait_w } else { self.portrait_h };
        let landscape_changed =
            self.buffer.width != target_w || self.buffer.height != target_h;
        if landscape_changed {
            self.buffer = GrayBuffer::new(target_w, target_h, 255);
            state = (self.on_event)(None, &mut self.buffer, &mut self.hw);
            state.dirty = true;
        }
        let appearance_changed = landscape_changed
            || state.dark_mode != self.frame_state.dark_mode
            || state.sleeping != self.frame_state.sleeping;
        self.frame_state = state;

        if state.quit {
            event_loop.exit();
            return;
        }

        if state.dirty || appearance_changed {
            if let Some(win) = &self.window {
                win.request_redraw();
            }
        }
    }

    fn present(&mut self) {
        let (Some(win), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = win.inner_size();
        let (Some(nw), Some(nh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };

        if let Err(err) = surface.resize(nw, nh) {
            warn!("softbuffer resize failed: {err}");
            return;
        }

        let Ok(mut fb) = surface.buffer_mut() else {
            warn!("softbuffer buffer_mut failed");
            return;
        };

        let win_w = size.width;
        let win_h = size.height;
        let buf_w = self.buffer.width;
        let buf_h = self.buffer.height;
        let vp = Viewport::fit(win_w, win_h, buf_w, buf_h);

        // Dark charcoal bezel around letterboxed e-ink display.
        const BEZEL_RGB: u32 = 0x0018_1818;
        fb.fill(BEZEL_RGB);

        if vp.w == 0 || vp.h == 0 || buf_w == 0 || buf_h == 0 {
            let _ = fb.present();
            return;
        }

        // Frontlight brightness (0..=24) & warm-amber LED tint (0..=24).
        // When sleeping, dim slightly as if frontlight is off (ambient light only).
        let eff_brightness = if self.frame_state.sleeping || self.hw.is_sleeping() {
            0u8
        } else {
            self.hw.brightness()
        };
        let eff_warmth = if self.frame_state.sleeping || self.hw.is_sleeping() {
            0u8
        } else {
            self.hw.warmth()
        };

        let b_norm = (eff_brightness.min(24) as f32) / 24.0;
        let w_norm = (eff_warmth.min(24) as f32) / 24.0;

        // Ambient daylight paper reflectance (~0.62) up to full frontlit brilliance (1.00).
        let b_factor = 0.62 + 0.38 * b_norm;
        // Cool neutral paper at warmth=0 -> warm amber Kindle LED at warmth=24.
        let r_mul = b_factor * 1.00;
        let g_mul = b_factor * (1.00 - 0.11 * w_norm);
        let b_mul = b_factor * (0.98 - 0.26 * w_norm);

        // Precompute 256-entry lookup table: optional Dark Mode inversion + 4-bit (16-shade)
        // e-ink quantization + e-ink reflectance curve + frontlight brightness/warmth.
        let dark_mode = self.frame_state.dark_mode;
        let mut lut = [0u32; 256];
        for (i, entry) in lut.iter_mut().enumerate() {
            let mut g = i as u8;
            if dark_mode {
                g = 255 - g;
            }
            // 4-bit (16-shade) e-ink quantization: 0, 17, 34, ..., 255.
            // Preserve smooth 8-bit optical average of 300-PPI 4-bit Floyd-Steinberg dithered pixels
            // when downscaling to desktop window sizes (re-quantizing after bilinear averaging causes banding).
            let luma = 18.0 + ((g as f32) / 255.0) * 232.0;
            let r = (luma * r_mul).round().clamp(0.0, 255.0) as u32;
            let gr = (luma * g_mul).round().clamp(0.0, 255.0) as u32;
            let b = (luma * b_mul).round().clamp(0.0, 255.0) as u32;
            *entry = (r << 16) | (gr << 8) | b;
        }

        let src = &self.buffer.pixels;
        let scale_x = (buf_w as f32) / (vp.w as f32);
        let scale_y = (buf_h as f32) / (vp.h as f32);
        let max_sx = (buf_w - 1) as usize;
        let max_sy = (buf_h - 1) as usize;
        let stride = buf_w as usize;

        // Bilinear sampling keeps 300-PPI glyphs crisp when scaled to desktop window sizes.
        for dy in 0..vp.h {
            let fy = ((dy as f32) + 0.5) * scale_y - 0.5;
            let y0 = (fy.floor().max(0.0) as usize).min(max_sy);
            let y1 = (y0 + 1).min(max_sy);
            let wy = (fy - (y0 as f32)).clamp(0.0, 1.0);
            let wy0 = 1.0 - wy;

            let row0 = y0 * stride;
            let row1 = y1 * stride;
            let dst_row = ((vp.y + dy) * win_w + vp.x) as usize;

            for dx in 0..vp.w {
                let fx = ((dx as f32) + 0.5) * scale_x - 0.5;
                let x0 = (fx.floor().max(0.0) as usize).min(max_sx);
                let x1 = (x0 + 1).min(max_sx);
                let wx = (fx - (x0 as f32)).clamp(0.0, 1.0);
                let wx0 = 1.0 - wx;

                let p00 = src[row0 + x0] as f32;
                let p10 = src[row0 + x1] as f32;
                let p01 = src[row1 + x0] as f32;
                let p11 = src[row1 + x1] as f32;

                let top = p00 * wx0 + p10 * wx;
                let bot = p01 * wx0 + p11 * wx;
                let gray = (top * wy0 + bot * wy).round().clamp(0.0, 255.0) as usize;

                fb[dst_row + (dx as usize)] = lut[gray];
            }
        }

        if let Err(err) = fb.present() {
            warn!("softbuffer present failed: {err}");
        }
    }
}

impl<F> ApplicationHandler for SimulatorApp<F>
where
    F: FnMut(Option<InputEvent>, &mut GrayBuffer, &mut SimulatorHardware) -> SimFrameState + 'static,
{
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        let init_w = ((self.buffer.width as f64) * 0.5).round().max(320.0);
        let init_h = ((self.buffer.height as f64) * 0.5).round().max(400.0);

        let attrs = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(LogicalSize::new(init_w, init_h))
            .with_resizable(true);

        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(err) => {
                warn!("failed to create simulator window: {err}");
                event_loop.exit();
                return;
            }
        };

        let context = match SoftContext::new(window.clone()) {
            Ok(c) => c,
            Err(err) => {
                warn!("failed to create softbuffer context: {err}");
                event_loop.exit();
                return;
            }
        };

        let surface = match Surface::new(&context, window.clone()) {
            Ok(s) => s,
            Err(err) => {
                warn!("failed to create softbuffer surface: {err}");
                event_loop.exit();
                return;
            }
        };

        self.window = Some(window.clone());
        self._context = Some(context);
        self.surface = Some(surface);

        if !self.initialized {
            self.initialized = true;
            self.dispatch_event(None, event_loop);
            window.request_redraw();
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                self.dispatch_event(Some(InputEvent::Quit), event_loop);
                event_loop.exit();
            }
            WindowEvent::Resized(_) => {
                if let Some(win) = &self.window {
                    win.request_redraw();
                }
            }
            WindowEvent::RedrawRequested => {
                self.present();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_pos = (position.x, position.y);
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button,
                ..
            } => {
                if let Some(win) = &self.window {
                    let size = win.inner_size();
                    let vp = Viewport::fit(
                        size.width,
                        size.height,
                        self.buffer.width,
                        self.buffer.height,
                    );
                    if let Some((x, y)) = vp.map_point(
                        self.cursor_pos.0,
                        self.cursor_pos.1,
                        self.buffer.width,
                        self.buffer.height,
                    ) {
                        let mapped = match button {
                            MouseButton::Left => Some(InputEvent::Tap { x, y }),
                            MouseButton::Right => Some(InputEvent::LongPress { x, y }),
                            _ => None,
                        };
                        if let Some(ev) = mapped {
                            self.dispatch_event(Some(ev), event_loop);
                        }
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }
                let mapped = match event.logical_key {
                    Key::Named(NamedKey::ArrowRight | NamedKey::Space | NamedKey::PageDown) => {
                        Some(InputEvent::NextPage)
                    }
                    Key::Named(NamedKey::ArrowLeft | NamedKey::PageUp) => {
                        Some(InputEvent::PrevPage)
                    }
                    Key::Named(NamedKey::Tab) => Some(InputEvent::ToggleMenu),
                    Key::Named(NamedKey::ArrowUp) => Some(InputEvent::BrightnessDelta(2)),
                    Key::Named(NamedKey::ArrowDown) => Some(InputEvent::BrightnessDelta(-2)),
                    Key::Named(NamedKey::Escape) => Some(InputEvent::Quit),
                    Key::Character(ref s) => match s.as_str() {
                        "m" | "M" => Some(InputEvent::ToggleMenu),
                        "d" | "D" => Some(InputEvent::ToggleDarkMode),
                        "s" | "S" => Some(InputEvent::ToggleSleepCover),
                        "]" => Some(InputEvent::WarmthDelta(2)),
                        "[" => Some(InputEvent::WarmthDelta(-2)),
                        "q" | "Q" => Some(InputEvent::Quit),
                        _ => None,
                    },
                    _ => None,
                };

                if let Some(ev) = mapped {
                    self.dispatch_event(Some(ev), event_loop);
                }
            }
            _ => {}
        }
    }
}

/// Launch the interactive desktop e-ink simulator window.
///
/// Opens a resizable window initially sized to `0.5x` of `width × height` (e.g., `536×724`
/// for `1072×1448`), preserves the display aspect ratio on resize, and invokes `on_event`
/// once on startup (`None`) and on every mapped pointer/keyboard `InputEvent`.
pub fn run_simulator<F>(
    width: u32,
    height: u32,
    title: &str,
    initial_brightness: u8,
    initial_warmth: u8,
    on_event: F,
) -> Result<()>
where
    F: FnMut(Option<InputEvent>, &mut GrayBuffer, &mut SimulatorHardware) -> SimFrameState + 'static,
{
    let event_loop = EventLoop::new().context("failed to initialize winit event loop")?;
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = SimulatorApp {
        title: title.to_string(),
        portrait_w: width,
        portrait_h: height,
        buffer: GrayBuffer::new(width, height, 255),
        hw: SimulatorHardware::new(initial_brightness, initial_warmth),
        on_event,
        frame_state: SimFrameState::default(),
        window: None,
        _context: None,
        surface: None,
        cursor_pos: (0.0, 0.0),
        initialized: false,
    };

    event_loop
        .run_app(&mut app)
        .context("winit simulator event loop exited with error")?;
    Ok(())
}
