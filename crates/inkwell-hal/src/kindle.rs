//! Native Kindle Linux HAL: `/dev/fb0` e-ink framebuffer + `mxcfb` / MTK refresh ioctls,
//! Kindle sysfs frontlight/warmth/battery/sleep controls, `/dev/input/event*` `evdev`
//! touchscreen driver, and cross-platform [`touch_logic`] calibration & gesture recognition.

/// Cross-platform touchscreen coordinate calibration and `evdev` gesture state machine.
///
/// Kept platform-independent so all calibration and gesture logic is unit-testable on
/// Windows/macOS as well as Linux/Kindle.
pub mod touch_logic {
    use inkwell_core::{InputEvent, Rect};

    // Linux input_event types (<linux/input-event-codes.h>).
    pub const EV_SYN: u16 = 0x00;
    pub const EV_KEY: u16 = 0x01;
    pub const EV_ABS: u16 = 0x03;
    pub const EV_SW: u16 = 0x05;

    // Synchronization codes.
    pub const SYN_REPORT: u16 = 0x00;
    pub const SYN_MT_REPORT: u16 = 0x02;

    // Switch & key / button codes.
    pub const SW_LID: u16 = 0x00;
    pub const KEY_POWER: u16 = 116;
    pub const BTN_TOUCH: u16 = 0x14a;

    // Single-touch & multitouch absolute axis codes.
    pub const ABS_X: u16 = 0x00;
    pub const ABS_Y: u16 = 0x01;
    pub const ABS_MT_SLOT: u16 = 0x2f;
    pub const ABS_MT_POSITION_X: u16 = 0x35;
    pub const ABS_MT_POSITION_Y: u16 = 0x36;
    pub const ABS_MT_TRACKING_ID: u16 = 0x39;

    // Gesture recognition thresholds.
    pub const SWIPE_MIN_DX_PX: i64 = 60;
    pub const BRIGHTNESS_EDGE_MAX_X_PX: u32 = 60;
    pub const BRIGHTNESS_SWIPE_MIN_DY_PX: i64 = 90;
    pub const LONG_PRESS_MS: u64 = 500;
    pub const LONG_PRESS_MAX_MOVE_PX: i64 = 24;

    /// Known Kindle touchscreen kernel driver name substrings (matched case-insensitively).
    pub const KINDLE_TOUCH_DRIVER_PATTERNS: &[&str] = &[
        "pt_mt", "zforce", "cyttsp", "elan", "goodix", "ft5x", "touch",
    ];

    /// Returns `true` if a Linux `evdev` device name matches common Kindle touch controllers.
    pub fn matches_kindle_touch_name(name: &str) -> bool {
        let lower = name.to_ascii_lowercase();
        KINDLE_TOUCH_DRIVER_PATTERNS
            .iter()
            .any(|pat| lower.contains(pat))
    }

    /// Raw axis `[min, max]` range reported by `EVIOCGABS`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct AxisRange {
        pub min: i32,
        pub max: i32,
    }

    impl AxisRange {
        pub const fn new(min: i32, max: i32) -> Self {
            Self { min, max }
        }
    }

    /// Maps raw touchscreen axis coordinates into display pixel coordinates `(0..screen_w, 0..screen_h)`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TouchCalibration {
        pub x: AxisRange,
        pub y: AxisRange,
        pub screen_w: u32,
        pub screen_h: u32,
    }

    impl TouchCalibration {
        pub const fn new(x: AxisRange, y: AxisRange, screen_w: u32, screen_h: u32) -> Self {
            Self {
                x,
                y,
                screen_w,
                screen_h,
            }
        }

        /// Scale a raw `(raw_x, raw_y)` coordinate pair into clamped pixel coordinates.
        pub fn map(&self, raw_x: i32, raw_y: i32) -> (u32, u32) {
            (
                Self::scale_axis(raw_x, self.x, self.screen_w),
                Self::scale_axis(raw_y, self.y, self.screen_h),
            )
        }

        fn scale_axis(raw: i32, range: AxisRange, screen_dim: u32) -> u32 {
            if screen_dim <= 1 {
                return 0;
            }
            let max_px = (screen_dim - 1) as i64;
            let span = (range.max as i64) - (range.min as i64);
            if span <= 0 {
                return (raw as i64).clamp(0, max_px) as u32;
            }
            let clamped = (raw as i64).clamp(range.min as i64, range.max as i64) - (range.min as i64);
            ((clamped * max_px + span / 2) / span).clamp(0, max_px) as u32
        }
    }

    /// Platform-independent representation of a Linux `struct input_event`.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct RawInputEvent {
        pub time_ms: u64,
        pub ev_type: u16,
        pub code: u16,
        pub value: i32,
    }

    /// Stateful `evdev` touch & power-key decoder supporting both Multitouch Type B
    /// (`ABS_MT_TRACKING_ID` / `ABS_MT_POSITION_X/Y`) and Single-Touch / Type A
    /// (`BTN_TOUCH` / `ABS_X/Y`) protocols.
    #[derive(Debug, Clone)]
    pub struct TouchStateMachine {
        calibration: TouchCalibration,
        landscape: bool,
        active_slot: i32,
        seen_mt_tracking: bool,

        // Pending values accumulated before SYN_REPORT.
        pending_mt_down: Option<bool>,
        pending_mt1_down: Option<bool>,
        pending_st_down: Option<bool>,
        pending_mt_x: Option<i32>,
        pending_mt_y: Option<i32>,
        pending_mt1_x: Option<i32>,
        pending_mt1_y: Option<i32>,
        pending_st_x: Option<i32>,
        pending_st_y: Option<i32>,

        // Last raw coordinates (for events that only update one axis).
        last_raw_x: i32,
        last_raw_y: i32,
        last_raw1_x: i32,
        last_raw1_y: i32,

        // Active finger gesture state (slot 0 + slot 1 pinch-to-zoom).
        touching: bool,
        slot1_down: bool,
        start_x: u32,
        start_y: u32,
        cur_x: u32,
        cur_y: u32,
        slot1_x: u32,
        slot1_y: u32,
        start_time_ms: u64,
        max_move_sq: i64,
        long_press_fired: bool,
        pinch_active: bool,
        pinch_suppress_single: bool,
        pinch_start_dist: f32,
        pinch_last_dist: f32,
    }

    impl TouchStateMachine {
        pub fn new(calibration: TouchCalibration) -> Self {
            Self {
                calibration,
                landscape: false,
                active_slot: 0,
                seen_mt_tracking: false,
                pending_mt_down: None,
                pending_mt1_down: None,
                pending_st_down: None,
                pending_mt_x: None,
                pending_mt_y: None,
                pending_mt1_x: None,
                pending_mt1_y: None,
                pending_st_x: None,
                pending_st_y: None,
                last_raw_x: calibration.x.min,
                last_raw_y: calibration.y.min,
                last_raw1_x: calibration.x.min,
                last_raw1_y: calibration.y.min,
                touching: false,
                slot1_down: false,
                start_x: 0,
                start_y: 0,
                cur_x: 0,
                cur_y: 0,
                slot1_x: 0,
                slot1_y: 0,
                start_time_ms: 0,
                max_move_sq: 0,
                long_press_fired: false,
                pinch_active: false,
                pinch_suppress_single: false,
                pinch_start_dist: 0.0,
                pinch_last_dist: 0.0,
            }
        }

        pub fn calibration(&self) -> TouchCalibration {
            self.calibration
        }

        pub fn set_landscape(&mut self, landscape: bool) {
            self.landscape = landscape;
        }

        pub fn is_touching(&self) -> bool {
            self.touching
        }

        /// Remaining milliseconds before an active stationary touch triggers `LongPress`.
        pub fn time_until_long_press(&self, now_ms: u64) -> Option<u64> {
            if !self.touching || self.long_press_fired {
                return None;
            }
            if self.max_move_sq >= LONG_PRESS_MAX_MOVE_PX * LONG_PRESS_MAX_MOVE_PX {
                return None;
            }
            let elapsed = now_ms.saturating_sub(self.start_time_ms);
            Some(LONG_PRESS_MS.saturating_sub(elapsed))
        }

        /// Check if an ongoing stationary touch has crossed the 500ms long-press threshold.
        pub fn poll_long_press(&mut self, now_ms: u64) -> Option<InputEvent> {
            if !self.touching || self.long_press_fired {
                return None;
            }
            let elapsed = now_ms.saturating_sub(self.start_time_ms);
            if elapsed >= LONG_PRESS_MS
                && self.max_move_sq < LONG_PRESS_MAX_MOVE_PX * LONG_PRESS_MAX_MOVE_PX
            {
                self.long_press_fired = true;
                return Some(InputEvent::LongPress {
                    x: self.start_x,
                    y: self.start_y,
                });
            }
            None
        }

        /// Feed a single raw `evdev` event and return a recognized [`InputEvent`] if one completed.
        pub fn process_event(&mut self, ev: RawInputEvent) -> Option<InputEvent> {
            match ev.ev_type {
                EV_KEY => match ev.code {
                    KEY_POWER => {
                        if ev.value == 1 {
                            return Some(InputEvent::ToggleSleepCover);
                        }
                    }
                    BTN_TOUCH => {
                        self.pending_st_down = Some(ev.value != 0);
                    }
                    _ => {}
                },
                EV_SW => {
                    if ev.code == SW_LID {
                        return Some(InputEvent::ToggleSleepCover);
                    }
                }
                EV_ABS => match ev.code {
                    ABS_MT_SLOT => {
                        self.active_slot = ev.value;
                    }
                    ABS_MT_TRACKING_ID => {
                        if self.active_slot == 0 {
                            self.seen_mt_tracking = true;
                            self.pending_mt_down = Some(ev.value >= 0);
                        } else if self.active_slot == 1 {
                            self.seen_mt_tracking = true;
                            self.pending_mt1_down = Some(ev.value >= 0);
                        }
                    }
                    ABS_MT_POSITION_X => {
                        if self.active_slot == 0 {
                            self.pending_mt_x = Some(ev.value);
                        } else if self.active_slot == 1 {
                            self.pending_mt1_x = Some(ev.value);
                        }
                    }
                    ABS_MT_POSITION_Y => {
                        if self.active_slot == 0 {
                            self.pending_mt_y = Some(ev.value);
                        } else if self.active_slot == 1 {
                            self.pending_mt1_y = Some(ev.value);
                        }
                    }
                    ABS_X => {
                        self.pending_st_x = Some(ev.value);
                    }
                    ABS_Y => {
                        self.pending_st_y = Some(ev.value);
                    }
                    _ => {}
                },
                EV_SYN => {
                    if ev.code == SYN_REPORT {
                        return self.commit_frame(ev.time_ms);
                    }
                }
                _ => {}
            }
            None
        }

        fn commit_frame(&mut self, time_ms: u64) -> Option<InputEvent> {
            let new_x = self.pending_mt_x.take().or(self.pending_st_x.take());
            let new_y = self.pending_mt_y.take().or(self.pending_st_y.take());
            let new1_x = self.pending_mt1_x.take();
            let new1_y = self.pending_mt1_y.take();
            // Clear any remaining pending ST coords if MT coords were used.
            self.pending_st_x = None;
            self.pending_st_y = None;

            let mt_down = self.pending_mt_down.take();
            let mt1_down = self.pending_mt1_down.take();
            let st_down = self.pending_st_down.take();
            let down_change = if self.seen_mt_tracking {
                mt_down
            } else {
                mt_down.or(st_down)
            };

            if let Some(rx) = new_x {
                self.last_raw_x = rx;
            }
            if let Some(ry) = new_y {
                self.last_raw_y = ry;
            }
            if let Some(rx1) = new1_x {
                self.last_raw1_x = rx1;
            }
            if let Some(ry1) = new1_y {
                self.last_raw1_y = ry1;
            }

            let (px, py) = self.calibration.map(self.last_raw_x, self.last_raw_y);
            let (p1x, p1y) = self.calibration.map(self.last_raw1_x, self.last_raw1_y);

            // Update slot 1 tracking state for 2-finger pinch-to-zoom.
            if let Some(s1) = mt1_down {
                self.slot1_down = s1;
            }
            if self.slot1_down && (new1_x.is_some() || new1_y.is_some() || mt1_down == Some(true)) {
                self.slot1_x = p1x;
                self.slot1_y = p1y;
            }

            // Update slot 0 down state if we are currently in or entering a 2-finger pinch.
            let slot0_will_be_down = match down_change {
                Some(v) => v,
                None => self.touching,
            };

            if slot0_will_be_down && self.slot1_down {
                if down_change == Some(true) {
                    self.touching = true;
                    self.start_x = px;
                    self.start_y = py;
                    self.cur_x = px;
                    self.cur_y = py;
                    self.start_time_ms = time_ms;
                    self.max_move_sq = 0;
                } else if new_x.is_some() || new_y.is_some() {
                    self.update_position(px, py);
                }
                let dx = (self.cur_x as f32) - (self.slot1_x as f32);
                let dy = (self.cur_y as f32) - (self.slot1_y as f32);
                let dist = dx.hypot(dy);
                if !self.pinch_active {
                    self.pinch_active = true;
                    self.pinch_suppress_single = true;
                    self.pinch_start_dist = dist;
                    self.pinch_last_dist = dist;
                    self.long_press_fired = true;
                } else {
                    self.pinch_last_dist = dist;
                }
                return None;
            }

            // If we were pinching and at least one finger just lifted, emit FontSizeDelta once.
            if self.pinch_active {
                self.pinch_active = false;
                if down_change == Some(false) {
                    self.touching = false;
                }
                if !self.touching && !self.slot1_down {
                    self.pinch_suppress_single = false;
                }
                let delta = self.pinch_last_dist - self.pinch_start_dist;
                if delta.abs() >= 55.0 {
                    let mut steps = (delta / 75.0).round() as i32;
                    if steps == 0 {
                        steps = if delta > 0.0 { 1 } else { -1 };
                    }
                    let steps = steps.clamp(-4, 4);
                    return Some(InputEvent::FontSizeDelta((steps * 2) as i8));
                }
                return None;
            }

            // Suppress stray single-finger lift right after a 2-finger pinch.
            if self.pinch_suppress_single {
                if down_change == Some(false) {
                    self.touching = false;
                } else if down_change == Some(true) {
                    self.touching = true;
                }
                if !self.touching && !self.slot1_down {
                    self.pinch_suppress_single = false;
                }
                return None;
            }

            match down_change {
                Some(true) => {
                    self.touching = true;
                    self.start_x = px;
                    self.start_y = py;
                    self.cur_x = px;
                    self.cur_y = py;
                    self.start_time_ms = time_ms;
                    self.max_move_sq = 0;
                    self.long_press_fired = false;
                    None
                }
                Some(false) => {
                    if !self.touching {
                        return None;
                    }
                    if new_x.is_some() || new_y.is_some() {
                        self.update_position(px, py);
                    }
                    self.touching = false;

                    if self.long_press_fired {
                        self.long_press_fired = false;
                        return None;
                    }

                    let (log_start_x, log_start_y) = self.logical_point(self.start_x, self.start_y);
                    let (log_cur_x, log_cur_y) = self.logical_point(self.cur_x, self.cur_y);
                    let horiz_delta = (log_cur_x as i64) - (log_start_x as i64);
                    let vert_delta = (log_cur_y as i64) - (log_start_y as i64);
                    let abs_h = horiz_delta.abs();
                    let abs_v = vert_delta.abs();

                    // Horizontal drag: |dh| >= 60px and |dh| > |dv| * 1.3
                    if abs_h >= SWIPE_MIN_DX_PX && abs_h * 10 > abs_v * 13 {
                        if horiz_delta < 0 {
                            Some(InputEvent::SwipeLeft)
                        } else {
                            Some(InputEvent::SwipeRight)
                        }
                    } else if log_start_x < BRIGHTNESS_EDGE_MAX_X_PX
                        && abs_v >= BRIGHTNESS_SWIPE_MIN_DY_PX
                        && abs_v * 10 > abs_h * 18
                    {
                        // Left-edge vertical drag: swipe up (dy < 0) brightens, down (dy > 0) dims.
                        let delta = (abs_v / BRIGHTNESS_SWIPE_MIN_DY_PX).clamp(1, 6) as i8;
                        Some(InputEvent::BrightnessDelta(if vert_delta < 0 {
                            delta
                        } else {
                            -delta
                        }))
                    } else {
                        let elapsed = time_ms.saturating_sub(self.start_time_ms);
                        if elapsed >= LONG_PRESS_MS
                            && self.max_move_sq < LONG_PRESS_MAX_MOVE_PX * LONG_PRESS_MAX_MOVE_PX
                        {
                            Some(InputEvent::LongPress {
                                x: self.start_x,
                                y: self.start_y,
                            })
                        } else {
                            Some(InputEvent::Tap {
                                x: self.cur_x,
                                y: self.cur_y,
                            })
                        }
                    }
                }
                None => {
                    if self.touching && (new_x.is_some() || new_y.is_some()) {
                        self.update_position(px, py);
                    }
                    None
                }
            }
        }

        fn logical_point(&self, px: u32, py: u32) -> (u32, u32) {
            if self.landscape {
                map_point_to_landscape(px, py, self.calibration.screen_w, self.calibration.screen_h)
            } else {
                (px, py)
            }
        }

        fn update_position(&mut self, px: u32, py: u32) {
            self.cur_x = px;
            self.cur_y = py;
            let dx = (px as i64) - (self.start_x as i64);
            let dy = (py as i64) - (self.start_y as i64);
            let dist_sq = dx * dx + dy * dy;
            if dist_sq > self.max_move_sq {
                self.max_move_sq = dist_sq;
            }
        }
    }

    #[inline]
    fn map_point_to_landscape(px: u32, py: u32, phys_w: u32, phys_h: u32) -> (u32, u32) {
        let max_px = phys_w.saturating_sub(1);
        let max_py = phys_h.saturating_sub(1);
        let lx = py.min(max_py);
        let ly = max_px.saturating_sub(px.min(max_px));
        (lx, ly)
    }

    /// Map an [`InputEvent`] from physical portrait coordinates `(px, py)` in `phys_w × phys_h`
    /// into landscape coordinates `(lx, ly)` in `phys_h × phys_w`:
    /// `lx = py`, `ly = phys_w - 1 - px` (exact inverse of 90° CW framebuffer rotation).
    pub fn map_event_to_landscape(ev: InputEvent, phys_w: u32, phys_h: u32) -> InputEvent {
        match ev {
            InputEvent::Tap { x, y } => {
                let (lx, ly) = map_point_to_landscape(x, y, phys_w, phys_h);
                InputEvent::Tap { x: lx, y: ly }
            }
            InputEvent::LongPress { x, y } => {
                let (lx, ly) = map_point_to_landscape(x, y, phys_w, phys_h);
                InputEvent::LongPress { x: lx, y: ly }
            }
            other => other,
        }
    }

    /// Rotate a rectangle from a `src_w × src_h` buffer 90° clockwise into `src_h × src_w`
    /// physical framebuffer coordinates (`dst_x = src_h - 1 - src_y`, `dst_y = src_x`).
    pub fn rotate_rect_90_cw(rect: Rect, src_w: u32, src_h: u32) -> Rect {
        let rx0 = rect.x.min(src_w);
        let rx1 = rect.x.saturating_add(rect.w).min(src_w);
        let ry0 = rect.y.min(src_h);
        let ry1 = rect.y.saturating_add(rect.h).min(src_h);
        if rx1 <= rx0 || ry1 <= ry0 {
            return Rect { x: 0, y: 0, w: 0, h: 0 };
        }
        Rect {
            x: src_h.saturating_sub(ry1),
            y: rx0,
            w: ry1 - ry0,
            h: rx1 - rx0,
        }
    }

    /// Case-insensitive check for a `.epub` filename suffix (used by Linux `inotify` watcher).
    pub fn has_epub_extension(name: &[u8]) -> bool {
        name.len() > 5 && name[name.len() - 5..].eq_ignore_ascii_case(b".epub")
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        fn portrait_1to1_cal() -> TouchCalibration {
            TouchCalibration::new(
                AxisRange::new(0, 1071),
                AxisRange::new(0, 1447),
                1072,
                1448,
            )
        }

        fn drag_mt(
            sm: &mut TouchStateMachine,
            start_px: (i32, i32),
            end_px: (i32, i32),
        ) -> Vec<InputEvent> {
            let events = [
                RawInputEvent {
                    time_ms: 100,
                    ev_type: EV_ABS,
                    code: ABS_MT_TRACKING_ID,
                    value: 1,
                },
                RawInputEvent {
                    time_ms: 100,
                    ev_type: EV_ABS,
                    code: ABS_MT_POSITION_X,
                    value: start_px.0,
                },
                RawInputEvent {
                    time_ms: 100,
                    ev_type: EV_ABS,
                    code: ABS_MT_POSITION_Y,
                    value: start_px.1,
                },
                RawInputEvent {
                    time_ms: 100,
                    ev_type: EV_SYN,
                    code: SYN_REPORT,
                    value: 0,
                },
                RawInputEvent {
                    time_ms: 180,
                    ev_type: EV_ABS,
                    code: ABS_MT_POSITION_X,
                    value: end_px.0,
                },
                RawInputEvent {
                    time_ms: 180,
                    ev_type: EV_ABS,
                    code: ABS_MT_POSITION_Y,
                    value: end_px.1,
                },
                RawInputEvent {
                    time_ms: 180,
                    ev_type: EV_SYN,
                    code: SYN_REPORT,
                    value: 0,
                },
                RawInputEvent {
                    time_ms: 210,
                    ev_type: EV_ABS,
                    code: ABS_MT_TRACKING_ID,
                    value: -1,
                },
                RawInputEvent {
                    time_ms: 210,
                    ev_type: EV_SYN,
                    code: SYN_REPORT,
                    value: 0,
                },
            ];
            events
                .iter()
                .filter_map(|&ev| sm.process_event(ev))
                .collect()
        }

        #[test]
        fn left_edge_vertical_swipe_up_increases_brightness() {
            let mut sm = TouchStateMachine::new(portrait_1to1_cal());

            // Minimum threshold: dy = -90 -> +1.
            assert_eq!(
                drag_mt(&mut sm, (20, 800), (20, 710)),
                vec![InputEvent::BrightnessDelta(1)]
            );
            // Multi-step with slight horizontal drift: dx = +20, dy = -270 (270 > 20 * 1.8) -> +3.
            assert_eq!(
                drag_mt(&mut sm, (30, 900), (50, 630)),
                vec![InputEvent::BrightnessDelta(3)]
            );
            // Large drag clamps at +6.
            assert_eq!(
                drag_mt(&mut sm, (10, 1200), (15, 200)),
                vec![InputEvent::BrightnessDelta(6)]
            );
        }

        #[test]
        fn left_edge_vertical_swipe_down_decreases_brightness() {
            let mut sm = TouchStateMachine::new(portrait_1to1_cal());

            // Minimum threshold: dy = +90 -> -1.
            assert_eq!(
                drag_mt(&mut sm, (15, 300), (15, 390)),
                vec![InputEvent::BrightnessDelta(-1)]
            );
            // 180px downward drag -> -2.
            assert_eq!(
                drag_mt(&mut sm, (59, 400), (45, 580)),
                vec![InputEvent::BrightnessDelta(-2)]
            );
            // Large drag clamps at -6.
            assert_eq!(
                drag_mt(&mut sm, (5, 100), (20, 1100)),
                vec![InputEvent::BrightnessDelta(-6)]
            );
        }

        #[test]
        fn center_screen_vertical_drag_does_not_trigger_brightness() {
            let mut sm = TouchStateMachine::new(portrait_1to1_cal());

            // Center-screen vertical drags (up & down) must not emit BrightnessDelta.
            assert_eq!(
                drag_mt(&mut sm, (500, 900), (500, 500)),
                vec![InputEvent::Tap { x: 500, y: 500 }]
            );
            assert_eq!(
                drag_mt(&mut sm, (500, 300), (510, 700)),
                vec![InputEvent::Tap { x: 510, y: 700 }]
            );
            // Exactly at x = 60 (outside start_x < 60 edge band).
            assert_eq!(
                drag_mt(&mut sm, (60, 600), (60, 300)),
                vec![InputEvent::Tap { x: 60, y: 300 }]
            );
            // Normal tap near left edge (|dx| < 40 && |dy| < 40).
            assert_eq!(
                drag_mt(&mut sm, (20, 500), (28, 470)),
                vec![InputEvent::Tap { x: 28, y: 470 }]
            );
            // Diagonal drag failing |dy| > |dx| * 1.8 (90 == 50 * 1.8).
            assert_eq!(
                drag_mt(&mut sm, (20, 500), (70, 410)),
                vec![InputEvent::Tap { x: 70, y: 410 }]
            );
            // Horizontal swipe starting near left edge remains SwipeRight.
            assert_eq!(
                drag_mt(&mut sm, (20, 500), (140, 510)),
                vec![InputEvent::SwipeRight]
            );
        }

        #[test]
        fn landscape_left_edge_brightness_and_pinch_safety() {
            let mut sm = TouchStateMachine::new(portrait_1to1_cal());
            sm.set_landscape(true);

            // Landscape screen is 1448x1072, where lx = py and ly = 1071 - px.
            // Left-edge swipe UP: lx=25 (py=25), ly: 800 -> 530 (px: 271 -> 541), dy = -270 => +3.
            assert_eq!(
                drag_mt(&mut sm, (271, 25), (541, 25)),
                vec![InputEvent::BrightnessDelta(3)]
            );
            // Left-edge swipe DOWN: lx=30 (py=30), ly: 200 -> 380 (px: 871 -> 691), dy = +180 => -2.
            assert_eq!(
                drag_mt(&mut sm, (871, 30), (691, 30)),
                vec![InputEvent::BrightnessDelta(-2)]
            );
            // Landscape center-screen vertical drag (lx=500) must not emit BrightnessDelta.
            assert_eq!(
                drag_mt(&mut sm, (300, 500), (600, 500)),
                vec![InputEvent::Tap { x: 600, y: 500 }]
            );

            // 2-finger pinch starting with slot 0 near left edge must emit FontSizeDelta, not BrightnessDelta.
            let pinch_events = [
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_SLOT, value: 0 },
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 1 },
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 400 },
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 20 },
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_SLOT, value: 1 },
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 2 },
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 400 },
                RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 220 },
                RawInputEvent { time_ms: 100, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
                RawInputEvent { time_ms: 160, ev_type: EV_ABS, code: ABS_MT_SLOT, value: 0 },
                RawInputEvent { time_ms: 160, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 200 },
                RawInputEvent { time_ms: 160, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 20 },
                RawInputEvent { time_ms: 160, ev_type: EV_ABS, code: ABS_MT_SLOT, value: 1 },
                RawInputEvent { time_ms: 160, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 400 },
                RawInputEvent { time_ms: 160, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 420 },
                RawInputEvent { time_ms: 160, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
                RawInputEvent { time_ms: 200, ev_type: EV_ABS, code: ABS_MT_SLOT, value: 0 },
                RawInputEvent { time_ms: 200, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
                RawInputEvent { time_ms: 200, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
                RawInputEvent { time_ms: 210, ev_type: EV_ABS, code: ABS_MT_SLOT, value: 1 },
                RawInputEvent { time_ms: 210, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
                RawInputEvent { time_ms: 210, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            ];
            let out: Vec<InputEvent> = pinch_events
                .iter()
                .filter_map(|&ev| sm.process_event(ev))
                .collect();
            assert_eq!(out.len(), 1);
            assert!(matches!(out[0], InputEvent::FontSizeDelta(d) if d > 0));
        }
    }
}

#[cfg(target_os = "linux")]
mod linux_hal {
    use super::touch_logic::{
        has_epub_extension, map_event_to_landscape, matches_kindle_touch_name, rotate_rect_90_cw,
        AxisRange, RawInputEvent, TouchCalibration, TouchStateMachine, ABS_MT_POSITION_X,
        ABS_MT_POSITION_Y, ABS_X, ABS_Y, EV_ABS, EV_KEY, EV_SW, KEY_POWER,
    };
    use crate::SimFrameState;
    use anyhow::{bail, Context, Result};
    use inkwell_core::{DisplayBackend, GrayBuffer, HardwareBackend, InputEvent, Rect, RefreshMode};
    use log::{debug, info, warn};
    use std::collections::VecDeque;
    use std::ffi::CString;
    use std::fs::{self, File, OpenOptions};
    use std::io::Read;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::OpenOptionsExt;
    use std::os::unix::io::AsRawFd;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::time::{Duration, Instant};

    const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;

    // Standard mxcfb / MediaTek hwtcon waveform and update mode constants.
    const WAVEFORM_MODE_DU: u32 = 1;
    const WAVEFORM_MODE_GC16: u32 = 2;
    const WAVEFORM_MODE_GL16: u32 = 3;
    const WAVEFORM_MODE_REAGL: u32 = 4;
    const UPDATE_MODE_PARTIAL: u32 = 0;
    const UPDATE_MODE_FULL: u32 = 1;
    const TEMP_USE_AMBIENT: i32 = 0x1000;
    const AUTO_SLEEP_SECS: u64 = 600;
    const GL_FULL_REFRESH_EVERY: u8 = 12;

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

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct MxcfbSwipeData {
        direction: u32,
        steps: u32,
    }

    /// Exact 96-byte MediaTek `hwtcon` update struct (`eink/mtk-kindle.h`) for
    /// Kindle 11th/12th Gen Basic, Paperwhite 5/6, Scribe, and Colorsoft.
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct MxcfbUpdateDataMtk {
        update_region: MxcfbRect,
        waveform_mode: u32,
        update_mode: u32,
        update_marker: u32,
        temp: i32,
        flags: u32,
        dither_mode: i32,
        quant_bit: i32,
        alt_buffer_data: MxcfbAltBufferData,
        swipe_data: MxcfbSwipeData,
        hist_bw_waveform_mode: u32,
        hist_gray_waveform_mode: u32,
        ts_pxp: u32,
        ts_epdc: u32,
    }

    const fn iow_fb(nr: u32, size: usize) -> libc::c_ulong {
        ((1u32 << 30) | ((size as u32) << 16) | ((b'F' as u32) << 8) | nr) as libc::c_ulong
    }

    const fn iowr_fb(nr: u32, size: usize) -> libc::c_ulong {
        ((3u32 << 30) | ((size as u32) << 16) | ((b'F' as u32) << 8) | nr) as libc::c_ulong
    }

    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct MxcfbUpdateMarkerData {
        update_marker: u32,
        collision_test: u32,
    }

    const MXCFB_SEND_UPDATE_MTK: libc::c_ulong =
        iow_fb(0x2E, std::mem::size_of::<MxcfbUpdateDataMtk>());
    const MXCFB_SEND_UPDATE_V1: libc::c_ulong =
        iow_fb(0x2E, std::mem::size_of::<MxcfbUpdateData>());
    const MXCFB_SEND_UPDATE_V2: libc::c_ulong =
        iow_fb(0x2E, std::mem::size_of::<MxcfbUpdateDataV2>());
    const MXCFB_WAIT_FOR_UPDATE_COMPLETE_V1: libc::c_ulong =
        iow_fb(0x2F, std::mem::size_of::<u32>());
    const MXCFB_WAIT_FOR_UPDATE_COMPLETE_V2: libc::c_ulong =
        iowr_fb(0x35, std::mem::size_of::<MxcfbUpdateMarkerData>());

    // Linux evdev ioctl encodings (<linux/input.h>).
    const fn ior_ev(nr: u32, size: usize) -> libc::c_ulong {
        ((2u32 << 30) | ((size as u32) << 16) | ((b'E' as u32) << 8) | nr) as libc::c_ulong
    }

    const fn iow_ev(nr: u32, size: usize) -> libc::c_ulong {
        ((1u32 << 30) | ((size as u32) << 16) | ((b'E' as u32) << 8) | nr) as libc::c_ulong
    }

    const fn eviocgname(len: usize) -> libc::c_ulong {
        ior_ev(0x06, len)
    }

    const fn eviocgbit(ev: u16, len: usize) -> libc::c_ulong {
        ior_ev(0x20 + (ev as u32), len)
    }

    const fn eviocgabs(abs: u16) -> libc::c_ulong {
        ior_ev(0x40 + (abs as u32), std::mem::size_of::<InputAbsInfo>())
    }

    const EVIOCSCLOCKID: libc::c_ulong = iow_ev(0xa0, std::mem::size_of::<libc::c_int>());

    #[repr(C)]
    #[derive(Default, Clone, Copy, Debug)]
    struct InputAbsInfo {
        value: i32,
        minimum: i32,
        maximum: i32,
        fuzz: i32,
        flat: i32,
        resolution: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct LinuxInputEvent {
        time: libc::timeval,
        type_: u16,
        code: u16,
        value: i32,
    }

    impl Default for LinuxInputEvent {
        fn default() -> Self {
            Self {
                time: libc::timeval {
                    tv_sec: 0,
                    tv_usec: 0,
                },
                type_: 0,
                code: 0,
                value: 0,
            }
        }
    }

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
        gl_fallback_gc16: bool,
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
            let ret =
                unsafe { libc::ioctl(file.as_raw_fd(), FBIOGET_VSCREENINFO as _, &mut vinfo) };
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

            debug!(
                "Opened Kindle framebuffer {path}: {width}x{height} (stride={stride_px}, bpp={bpp})"
            );

            Ok(Self {
                file,
                mmap_ptr: ptr as *mut u8,
                mmap_len,
                width,
                height,
                stride_px,
                bpp,
                marker: 1,
                gl_fallback_gc16: false,
            })
        }

        fn send_ioctl_with_waveform(
            &mut self,
            region: MxcfbRect,
            waveform_mode: u32,
            update_mode: u32,
        ) -> std::result::Result<(), std::io::Error> {
            self.marker = self.marker.wrapping_add(1).max(1);

            // 1. Try MediaTek hwtcon 96-byte struct first (Kindle 11th/12th Gen Basic, PW5/6, Scribe).
            let data_mtk = MxcfbUpdateDataMtk {
                update_region: region,
                waveform_mode,
                update_mode,
                update_marker: self.marker,
                temp: TEMP_USE_AMBIENT,
                flags: 0,
                dither_mode: 0,
                quant_bit: 0,
                alt_buffer_data: MxcfbAltBufferData::default(),
                swipe_data: MxcfbSwipeData::default(),
                hist_bw_waveform_mode: 0,
                hist_gray_waveform_mode: 0,
                ts_pxp: 0,
                ts_epdc: 0,
            };
            let ret_mtk = unsafe {
                libc::ioctl(self.file.as_raw_fd(), MXCFB_SEND_UPDATE_MTK as _, &data_mtk)
            };
            if ret_mtk >= 0 {
                return Ok(());
            }
            let err_mtk = std::io::Error::last_os_error();
            if err_mtk.raw_os_error() == Some(libc::EINVAL)
                && matches!(waveform_mode, WAVEFORM_MODE_GL16 | WAVEFORM_MODE_REAGL)
            {
                return Err(err_mtk);
            }

            // 2. Fall back to NXP i.MX v1 / v2 structs (PW3/PW4/Oasis).
            let data_v1 = MxcfbUpdateData {
                update_region: region,
                waveform_mode,
                update_mode,
                update_marker: self.marker,
                temp: TEMP_USE_AMBIENT,
                flags: 0,
                alt_buffer_data: MxcfbAltBufferData::default(),
            };
            let ret =
                unsafe { libc::ioctl(self.file.as_raw_fd(), MXCFB_SEND_UPDATE_V1 as _, &data_v1) };
            if ret >= 0 {
                return Ok(());
            }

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
            let ret2 = unsafe {
                libc::ioctl(self.file.as_raw_fd(), MXCFB_SEND_UPDATE_V2 as _, &data_v2)
            };
            if ret2 >= 0 {
                return Ok(());
            }
            Err(std::io::Error::last_os_error())
        }

        fn send_mxcfb_update(&mut self, region: MxcfbRect, mode: RefreshMode) {
            let effective_mode = if self.gl_fallback_gc16
                && matches!(mode, RefreshMode::Gl16 | RefreshMode::Reagl)
            {
                RefreshMode::PartialGc16
            } else {
                mode
            };

            let (waveform_mode, update_mode) = match effective_mode {
                RefreshMode::FullGc16 => (WAVEFORM_MODE_GC16, UPDATE_MODE_FULL),
                RefreshMode::PartialGc16 => (WAVEFORM_MODE_GC16, UPDATE_MODE_PARTIAL),
                RefreshMode::FastDu => (WAVEFORM_MODE_DU, UPDATE_MODE_PARTIAL),
                RefreshMode::Gl16 => (WAVEFORM_MODE_GL16, UPDATE_MODE_PARTIAL),
                RefreshMode::Reagl => (WAVEFORM_MODE_REAGL, UPDATE_MODE_PARTIAL),
            };

            if let Err(err) = self.send_ioctl_with_waveform(region, waveform_mode, update_mode) {
                if err.raw_os_error() == Some(libc::EINVAL)
                    && matches!(effective_mode, RefreshMode::Gl16 | RefreshMode::Reagl)
                {
                    // Remember fallback so we never spam EINVAL on kernels without GL16/REAGL.
                    self.gl_fallback_gc16 = true;
                    info!(
                        "Waveform {:?} returned EINVAL; falling back to PartialGc16 for future updates",
                        effective_mode
                    );
                    if let Err(err2) =
                        self.send_ioctl_with_waveform(region, WAVEFORM_MODE_GC16, UPDATE_MODE_PARTIAL)
                    {
                        warn!("MXCFB_SEND_UPDATE fallback GC16 ioctl failed: {err2}");
                    }
                } else {
                    warn!("MXCFB_SEND_UPDATE ioctl failed (mtk, v1 & v2): {err}");
                }
            }
        }

        /// Last EPDC update marker dispatched by `send_mxcfb_update`.
        pub fn last_marker(&self) -> u32 {
            self.marker
        }

        /// Block until the EPDC finishes painting the update identified by `marker`.
        ///
        /// Tries `MXCFB_WAIT_FOR_UPDATE_COMPLETE` (`IOW(0x2F, 4)`) first, then falls back
        /// to `IOWR(0x35, 8)` (`MxcfbUpdateMarkerData`). Returns `true` if either ioctl succeeded.
        pub fn wait_for_update_complete(&self, marker: u32) -> bool {
            let mut m = marker;
            let ret1 = unsafe {
                libc::ioctl(
                    self.file.as_raw_fd(),
                    MXCFB_WAIT_FOR_UPDATE_COMPLETE_V1 as _,
                    &mut m,
                )
            };
            if ret1 >= 0 {
                return true;
            }

            let mut data = MxcfbUpdateMarkerData {
                update_marker: marker,
                collision_test: 0,
            };
            let ret2 = unsafe {
                libc::ioctl(
                    self.file.as_raw_fd(),
                    MXCFB_WAIT_FOR_UPDATE_COMPLETE_V2 as _,
                    &mut data,
                )
            };
            ret2 >= 0
        }

        /// Copy only the dirty `rect` rows/columns (clamped and 4-pixel aligned safely) into
        /// `/dev/fb0` and dispatch a targeted `mxcfb` / MediaTek `hwtcon` waveform update.
        ///
        /// If `buf` is a landscape buffer (`buf.width == self.height && buf.height == self.width`),
        /// it is automatically rotated 90° clockwise into physical `/dev/fb0` coordinates along
        /// with its dirty `rect`.
        pub fn flush_rect(
            &mut self,
            buf: &GrayBuffer,
            dark_mode: bool,
            rect: Rect,
            mode: RefreshMode,
        ) {
            if buf.width == self.height && buf.height == self.width && self.width != self.height {
                let rotated = buf.rotate_90_cw();
                let rot_rect = rotate_rect_90_cw(rect, buf.width, buf.height);
                self.flush_rect_physical(&rotated, dark_mode, rot_rect, mode);
            } else {
                self.flush_rect_physical(buf, dark_mode, rect, mode);
            }
        }

        fn flush_rect_physical(
            &mut self,
            buf: &GrayBuffer,
            dark_mode: bool,
            rect: Rect,
            mode: RefreshMode,
        ) {
            let max_w = self.width.min(buf.width);
            let max_h = self.height.min(buf.height);
            if max_w == 0 || max_h == 0 || rect.w == 0 || rect.h == 0 {
                return;
            }

            // Clamp and align horizontal bounds to 4-pixel boundaries for EPDC DMA alignment.
            let raw_x0 = rect.x.min(max_w);
            let raw_x1 = rect.x.saturating_add(rect.w).min(max_w);
            let x0 = raw_x0 & !3;
            let x1 = raw_x1.saturating_add(3).min(max_w) & !3;
            let x1 = if x1 <= x0 { raw_x1 } else { x1 };
            let y0 = rect.y.min(max_h);
            let y1 = rect.y.saturating_add(rect.h).min(max_h);
            if x1 <= x0 || y1 <= y0 {
                return;
            }

            let fb_slice = unsafe { std::slice::from_raw_parts_mut(self.mmap_ptr, self.mmap_len) };
            let src_stride = buf.width as usize;
            let dst_stride = self.stride_px as usize;

            for y in y0..y1 {
                let src_row = (y as usize) * src_stride;
                let dst_row = (y as usize) * dst_stride;

                for x in x0..x1 {
                    let mut g = buf.pixels[src_row + (x as usize)];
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
            self.flush_rect(buffer, dark_mode, dirty, mode);
        }
    }

    /// Native Kindle sysfs hardware backend (frontlight brightness, warmth, battery, WiFi, CPU, sleep/wake).
    pub struct KindleHardware {
        brightness_path: Option<PathBuf>,
        brightness_max: u32,
        warmth_path: Option<PathBuf>,
        warmth_max: u32,
        battery_path: Option<PathBuf>,
        battery_status_path: Option<PathBuf>,
        battery_current_path: Option<PathBuf>,
        brightness: u8,
        saved_brightness: u8,
        warmth: u8,
        wifi_enabled: bool,
        sleeping: bool,
    }

    impl KindleHardware {
        const BRIGHTNESS_CANDIDATES: &'static [&'static str] = &[
            "/sys/class/backlight/sgm3756/brightness",
            "/sys/class/backlight/max77696-bl/brightness",
            "/sys/class/backlight/mxc_msp430.0/brightness",
            "/sys/class/backlight/bl/brightness",
        ];

        const WARMTH_CANDIDATES: &'static [&'static str] = &[
            "/sys/class/backlight/max77696-warm/brightness",
            "/sys/class/backlight/amber/brightness",
        ];

        const BATTERY_CANDIDATES: &'static [&'static str] = &[
            "/sys/class/power_supply/bd71828_bat/capacity",
            "/sys/class/power_supply/max77696-battery/capacity",
            "/sys/class/power_supply/bd71827_bat/capacity",
            "/sys/class/power_supply/battery/capacity",
        ];

        const BATTERY_STATUS_CANDIDATES: &'static [&'static str] = &[
            "/sys/class/power_supply/bd71827_bat/status",
            "/sys/class/power_supply/bd71828_bat/status",
            "/sys/class/power_supply/max77696-battery/status",
            "/sys/class/power_supply/battery/status",
        ];

        const BATTERY_CURRENT_CANDIDATES: &'static [&'static str] = &[
            "/sys/class/power_supply/bd71827_bat/current_now",
            "/sys/class/power_supply/bd71828_bat/current_now",
            "/sys/class/power_supply/max77696-battery/current_now",
            "/sys/class/power_supply/battery/current_now",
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
            let battery_status_path = first_existing(Self::BATTERY_STATUS_CANDIDATES);
            let battery_current_path = first_existing(Self::BATTERY_CURRENT_CANDIDATES);
            let wifi_enabled = query_wifi_enabled().unwrap_or(true);

            Self {
                brightness_path,
                brightness_max,
                warmth_path,
                warmth_max,
                battery_path,
                battery_status_path,
                battery_current_path,
                brightness,
                saved_brightness: brightness,
                warmth,
                wifi_enabled,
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
                    warn!(
                        "failed to write Kindle brightness to {}: {err}",
                        path.display()
                    );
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

        fn supports_warmth(&self) -> bool {
            self.warmth_path.is_some()
        }

        fn battery_percent(&self) -> u8 {
            self.battery_path
                .as_deref()
                .and_then(read_u32_sysfs)
                .map(|v| v.min(100) as u8)
                .unwrap_or(100)
        }

        fn is_charging(&self) -> bool {
            self.battery_status_path
                .as_deref()
                .and_then(|p| fs::read_to_string(p).ok())
                .map(|s| {
                    let t = s.trim();
                    t.starts_with("Charging") || t.starts_with("Full")
                })
                .unwrap_or(false)
        }

        fn current_ma(&self) -> Option<i32> {
            self.battery_current_path
                .as_deref()
                .and_then(|p| fs::read_to_string(p).ok())
                .and_then(|s| s.trim().parse::<i64>().ok())
                .map(|ua| (ua / 1000) as i32)
        }

        fn wifi_enabled(&self) -> bool {
            self.wifi_enabled
        }

        fn set_wifi_enabled(&mut self, enabled: bool) {
            self.wifi_enabled = enabled;
            let val = if enabled { "1" } else { "0" };
            if let Err(err) = std::process::Command::new("lipc-set-prop")
                .args(["com.lab126.wifid", "enable", val])
                .status()
            {
                warn!("failed to set Kindle WiFi state via lipc-set-prop: {err}");
            }
        }

        fn set_cpu_boost(&mut self, boost: bool) {
            let gov = if boost { "performance" } else { "ondemand" };
            let _ = fs::write(
                "/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor",
                gov.as_bytes(),
            );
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

    /// Native Kindle Linux `evdev` touchscreen & power-button input driver.
    pub struct KindleTouchInput {
        touch_path: PathBuf,
        touch_file: File,
        power_files: Vec<File>,
        use_monotonic_clock: bool,
        state: TouchStateMachine,
        pending_events: VecDeque<InputEvent>,
    }

    impl KindleTouchInput {
        /// Auto-discover the Kindle touchscreen across `/dev/input/event0`..`event7`
        /// (plus any separate `KEY_POWER` button input node).
        pub fn open(screen_w: u32, screen_h: u32) -> Result<Self> {
            let mut best_touch: Option<(u8, PathBuf, File, TouchCalibration, String)> = None;
            let mut power_candidates: Vec<(PathBuf, File)> = Vec::new();

            for idx in 0..=7 {
                let path = PathBuf::from(format!("/dev/input/event{idx}"));
                let Ok(file) = open_evdev_nonblock(&path) else {
                    continue;
                };
                let fd = file.as_raw_fd();
                let name = query_device_name(fd);

                let ev_bits = query_ev_bits(fd, 0, 4);
                let has_abs = bit_is_set(&ev_bits, EV_ABS as usize);
                let has_key = bit_is_set(&ev_bits, EV_KEY as usize);

                let mut is_touch = false;
                if has_abs {
                    let abs_bits = query_ev_bits(fd, EV_ABS, 8);
                    let has_mt = bit_is_set(&abs_bits, ABS_MT_POSITION_X as usize)
                        && bit_is_set(&abs_bits, ABS_MT_POSITION_Y as usize);
                    let has_st = bit_is_set(&abs_bits, ABS_X as usize)
                        && bit_is_set(&abs_bits, ABS_Y as usize);

                    if has_mt || has_st {
                        is_touch = true;
                        let name_match = matches_kindle_touch_name(&name);
                        let score: u8 = (if name_match { 4 } else { 0 })
                            + (if has_mt { 2 } else { 1 });

                        let cal = calibrate_from_fd(fd, has_mt, screen_w, screen_h);
                        let replace = best_touch
                            .as_ref()
                            .map(|(best_score, _, _, _, _)| score > *best_score)
                            .unwrap_or(true);
                        if replace {
                            best_touch = Some((score, path.clone(), file, cal, name));
                            continue;
                        }
                    }
                }

                if !is_touch && (has_key || bit_is_set(&ev_bits, EV_SW as usize)) {
                    let key_bits = if has_key {
                        query_ev_bits(fd, EV_KEY, 96)
                    } else {
                        Vec::new()
                    };
                    let has_power = bit_is_set(&key_bits, KEY_POWER as usize);
                    let has_sw = bit_is_set(&ev_bits, EV_SW as usize);
                    if has_power || has_sw {
                        debug!(
                            "Discovered Kindle power/lid input {} ({}) power={} sw={}",
                            path.display(),
                            name,
                            has_power,
                            has_sw
                        );
                        power_candidates.push((path, file));
                    }
                }
            }

            let Some((_, touch_path, touch_file, cal, name)) = best_touch else {
                bail!("failed to auto-discover Kindle touchscreen in /dev/input/event0..event7");
            };

            let use_monotonic_clock = try_enable_monotonic_clock(touch_file.as_raw_fd());
            let power_files = power_candidates
                .into_iter()
                .filter(|(p, _)| p != &touch_path)
                .map(|(_, f)| f)
                .collect();

            info!(
                "Opened Kindle touchscreen {} ({}) calibrated X=[{}..{}] Y=[{}..{}] -> {}x{}",
                touch_path.display(),
                name,
                cal.x.min,
                cal.x.max,
                cal.y.min,
                cal.y.max,
                screen_w,
                screen_h
            );

            Ok(Self {
                touch_path,
                touch_file,
                power_files,
                use_monotonic_clock,
                state: TouchStateMachine::new(cal),
                pending_events: VecDeque::new(),
            })
        }

        /// Open an explicit `evdev` device path (e.g. `/dev/input/event1`) and auto-calibrate it.
        pub fn open_path<P: AsRef<Path>>(
            path: P,
            screen_w: u32,
            screen_h: u32,
        ) -> Result<Self> {
            let touch_path = path.as_ref().to_path_buf();
            let touch_file = open_evdev_nonblock(&touch_path).with_context(|| {
                format!("failed to open evdev touch device {}", touch_path.display())
            })?;
            let fd = touch_file.as_raw_fd();
            let abs_bits = query_ev_bits(fd, EV_ABS, 8);
            let has_mt = bit_is_set(&abs_bits, ABS_MT_POSITION_X as usize)
                && bit_is_set(&abs_bits, ABS_MT_POSITION_Y as usize);
            let cal = calibrate_from_fd(fd, has_mt, screen_w, screen_h);
            let use_monotonic_clock = try_enable_monotonic_clock(fd);

            Ok(Self {
                touch_path,
                touch_file,
                power_files: Vec::new(),
                use_monotonic_clock,
                state: TouchStateMachine::new(cal),
                pending_events: VecDeque::new(),
            })
        }

        pub fn device_path(&self) -> &Path {
            &self.touch_path
        }

        pub fn calibration(&self) -> TouchCalibration {
            self.state.calibration()
        }

        pub fn set_landscape(&mut self, landscape: bool) {
            self.state.set_landscape(landscape);
        }

        /// Poll for the next recognized [`InputEvent`].
        ///
        /// `timeout_ms < 0` waits indefinitely (or until an active touch reaches the 500ms
        /// long-press threshold). `timeout_ms == 0` is non-blocking.
        pub fn poll_event(&mut self, timeout_ms: i32) -> Result<Option<InputEvent>> {
            if let Some(ev) = self.pending_events.pop_front() {
                return Ok(Some(ev));
            }

            let now_ms = current_clock_ms(self.use_monotonic_clock);
            if let Some(lp) = self.state.poll_long_press(now_ms) {
                return Ok(Some(lp));
            }

            let eff_timeout = match self.state.time_until_long_press(now_ms) {
                Some(rem) => {
                    let rem_i32 = rem.min(i32::MAX as u64) as i32;
                    if timeout_ms < 0 {
                        rem_i32
                    } else {
                        timeout_ms.min(rem_i32)
                    }
                }
                None => timeout_ms,
            };

            let mut pollfds = Vec::with_capacity(1 + self.power_files.len());
            pollfds.push(libc::pollfd {
                fd: self.touch_file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            });
            for pf in &self.power_files {
                pollfds.push(libc::pollfd {
                    fd: pf.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                });
            }

            let ready = unsafe {
                libc::poll(
                    pollfds.as_mut_ptr(),
                    pollfds.len() as libc::nfds_t,
                    eff_timeout,
                )
            };
            if ready < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    return Ok(None);
                }
                bail!("poll() failed on Kindle evdev devices: {err}");
            }

            if ready > 0 {
                if (pollfds[0].revents & libc::POLLIN) != 0 {
                    let raw_events = read_evdev_events(&mut self.touch_file);
                    for ev in raw_events {
                        let time_ms = timeval_to_ms(ev.time);
                        let raw = RawInputEvent {
                            time_ms,
                            ev_type: ev.type_,
                            code: ev.code,
                            value: ev.value,
                        };
                        if let Some(mapped) = self.state.process_event(raw) {
                            self.pending_events.push_back(mapped);
                        }
                    }
                }

                for (i, pf) in self.power_files.iter_mut().enumerate() {
                    if (pollfds[i + 1].revents & libc::POLLIN) != 0 {
                        for ev in read_evdev_events(pf) {
                            if ev.type_ == EV_KEY && ev.code == KEY_POWER && ev.value == 1 {
                                self.pending_events.push_back(InputEvent::ToggleSleepCover);
                            }
                        }
                    }
                }
            }

            if let Some(ev) = self.pending_events.pop_front() {
                return Ok(Some(ev));
            }

            let after_ms = current_clock_ms(self.use_monotonic_clock);
            Ok(self.state.poll_long_press(after_ms))
        }

        /// Poll ONLY power-button and magnetic Hall-cover `evdev` devices (ignoring touchscreen)
        /// for up to `timeout_ms` milliseconds. Returns `true` if a real user wake key/switch fired.
        pub fn poll_power_wake(&mut self, timeout_ms: i32) -> bool {
            if self.power_files.is_empty() {
                if timeout_ms > 0 {
                    std::thread::sleep(Duration::from_millis(timeout_ms as u64));
                }
                return false;
            }
            let mut pollfds: Vec<libc::pollfd> = self
                .power_files
                .iter()
                .map(|pf| libc::pollfd {
                    fd: pf.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                })
                .collect();
            let ready = unsafe {
                libc::poll(
                    pollfds.as_mut_ptr(),
                    pollfds.len() as libc::nfds_t,
                    timeout_ms,
                )
            };
            if ready <= 0 {
                return false;
            }
            let mut woke = false;
            for (i, pf) in self.power_files.iter_mut().enumerate() {
                if (pollfds[i].revents & libc::POLLIN) != 0 {
                    for ev in read_evdev_events(pf) {
                        if (ev.type_ == EV_KEY && ev.code == KEY_POWER) || ev.type_ == EV_SW {
                            woke = true;
                        }
                    }
                }
            }
            woke
        }

        /// Drain any buffered evdev events (e.g. duplicate wake key press right after kernel suspend).
        pub fn drain_pending(&mut self) {
            self.pending_events.clear();
            let mut raw = [0u8; 64 * std::mem::size_of::<LinuxInputEvent>()];
            loop {
                let n = unsafe {
                    libc::read(
                        self.touch_file.as_raw_fd(),
                        raw.as_mut_ptr() as *mut libc::c_void,
                        raw.len(),
                    )
                };
                if n <= 0 {
                    break;
                }
            }
            for pf in &self.power_files {
                loop {
                    let n = unsafe {
                        libc::read(
                            pf.as_raw_fd(),
                            raw.as_mut_ptr() as *mut libc::c_void,
                            raw.len(),
                        )
                    };
                    if n <= 0 {
                        break;
                    }
                }
            }
        }
    }

    /// RAII guard that prevents Amazon's `powerd` daemon from overwriting `/dev/fb0`
    /// with its stock non-cover screensaver while Inkwell owns the display.
    struct PowerdScreensaverGuard;

    impl PowerdScreensaverGuard {
        fn acquire() -> Self {
            let _ = std::process::Command::new("lipc-set-prop")
                .args(["com.lab126.powerd", "preventScreenSaver", "1"])
                .status();
            info!("Disabled Amazon powerd screensaver hijack (preventScreenSaver=1)");
            Self
        }
    }

    impl Drop for PowerdScreensaverGuard {
        fn drop(&mut self) {
            let _ = std::process::Command::new("lipc-set-prop")
                .args(["com.lab126.powerd", "preventScreenSaver", "0"])
                .status();
        }
    }

    /// Launch the native Kindle e-ink event loop (`/dev/fb0` + sysfs + `/dev/input/event*`).
    ///
    /// Mirrors `simulator::run_simulator` cleanly: invokes `on_event` once on startup
    /// (`None`) and on every recognized touch or power-button [`InputEvent`], manages periodic
    /// `FullGc16` / `PartialGc16` / `FastDu` waveform refreshes, and exits cleanly when
    /// `SimFrameState::quit` is `true`.
    pub fn run_kindle<F>(
        initial_brightness: u8,
        initial_warmth: u8,
        full_refresh_every: u8,
        mut on_event: F,
    ) -> Result<()>
    where
        F: FnMut(Option<InputEvent>, &mut GrayBuffer, &mut KindleHardware) -> SimFrameState,
    {
        let _powerd_guard = PowerdScreensaverGuard::acquire();
        let mut display = KindleDisplay::open()?;
        let mut hw = KindleHardware::new();
        hw.set_brightness(initial_brightness);
        hw.set_warmth(initial_warmth);

        let phys_w = display.width();
        let phys_h = display.height();
        let mut touch = KindleTouchInput::open(phys_w, phys_h)?;
        let mut buffer = GrayBuffer::new(phys_w, phys_h, 255);

        let mut frame_state = on_event(None, &mut buffer, &mut hw);
        if frame_state.quit {
            return Ok(());
        }
        if frame_state.landscape && (buffer.width != phys_h || buffer.height != phys_w) {
            touch.set_landscape(true);
            buffer = GrayBuffer::new(phys_h, phys_w, 255);
            frame_state = on_event(None, &mut buffer, &mut hw);
            if frame_state.quit {
                return Ok(());
            }
        }
        if frame_state.sleeping != hw.is_sleeping() {
            if frame_state.sleeping {
                hw.enter_sleep();
            } else {
                hw.wake();
            }
        }
        let init_full_rect = Rect::full(buffer.width, buffer.height);
        display.flush_rect(
            &buffer,
            frame_state.dark_mode,
            init_full_rect,
            RefreshMode::FullGc16,
        );

        let mut partial_flushes: u8 = 0;
        let mut gl_turn_count: u8 = 0;
        let mut last_activity = Instant::now();
        let mut last_charging = hw.is_charging();
        let mut last_battery = hw.battery_percent();
        let mut last_minute = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() / 60)
            .unwrap_or(0);
        let auto_sleep_dur = Duration::from_secs(AUTO_SLEEP_SECS);

        loop {
            let poll_timeout_ms: i32 = if frame_state.sleeping {
                -1
            } else {
                let elapsed = last_activity.elapsed();
                if elapsed >= auto_sleep_dur {
                    0
                } else {
                    (auto_sleep_dur - elapsed).as_millis().min(2_000) as i32
                }
            };

            let ev = match touch.poll_event(poll_timeout_ms)? {
                Some(ev) => {
                    last_activity = Instant::now();
                    let mapped = if frame_state.landscape {
                        map_event_to_landscape(ev, phys_w, phys_h)
                    } else {
                        ev
                    };
                    Some(mapped)
                }
                None => {
                    if !frame_state.sleeping && last_activity.elapsed() >= auto_sleep_dur {
                        info!("10-minute idle auto-sleep timer triggered; entering sleep cover");
                        last_activity = Instant::now();
                        Some(InputEvent::ToggleSleepCover)
                    } else if !frame_state.sleeping {
                        let cur_charging = hw.is_charging();
                        let cur_battery = hw.battery_percent();
                        let cur_minute = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs() / 60)
                            .unwrap_or(0);
                        if cur_charging != last_charging
                            || cur_battery != last_battery
                            || cur_minute != last_minute
                        {
                            None
                        } else {
                            continue;
                        }
                    } else {
                        continue;
                    }
                }
            };

            let power_poll_refresh = ev.is_none();
            let mut next_state = on_event(ev, &mut buffer, &mut hw);
            last_charging = hw.is_charging();
            last_battery = hw.battery_percent();
            last_minute = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() / 60)
                .unwrap_or(0);
            if power_poll_refresh {
                // Only refresh the top header/status strip where the clock & battery live (no full flash!)
                next_state.damage_rect = Some(Rect {
                    x: 0,
                    y: 0,
                    w: buffer.width,
                    h: 110.min(buffer.height),
                });
                next_state.refresh_mode = RefreshMode::PartialGc16;
            }
            let target_w = if next_state.landscape { phys_h } else { phys_w };
            let target_h = if next_state.landscape { phys_w } else { phys_h };
            let landscape_changed =
                next_state.landscape != frame_state.landscape
                    || buffer.width != target_w
                    || buffer.height != target_h;
            if landscape_changed {
                touch.set_landscape(next_state.landscape);
                buffer = GrayBuffer::new(target_w, target_h, 255);
                next_state = on_event(None, &mut buffer, &mut hw);
                next_state.dirty = true;
            }

            let full_rect = Rect::full(buffer.width, buffer.height);
            let appearance_changed = landscape_changed
                || next_state.dark_mode != frame_state.dark_mode
                || next_state.sleeping != frame_state.sleeping;

            if next_state.sleeping != hw.is_sleeping() {
                if next_state.sleeping {
                    hw.enter_sleep();
                } else {
                    hw.wake();
                }
            }

            if next_state.quit {
                break;
            }

            // Optional crisp rounded button-tap visual feedback flash on the tapped widget rect.
            if let Some(fb_rect) = next_state.feedback_rect {
                if !next_state.sleeping && !landscape_changed {
                    let fb_radius = if fb_rect.h <= 76 && fb_rect.w.abs_diff(fb_rect.h) <= 12 {
                        fb_rect.h / 2
                    } else if fb_rect.h <= 68 {
                        (fb_rect.h / 2).min(28)
                    } else {
                        14
                    };
                    buffer.invert_rounded_rect(fb_rect, fb_radius);
                    display.flush_rect(&buffer, next_state.dark_mode, fb_rect, RefreshMode::FastDu);
                    if !display.wait_for_update_complete(display.last_marker()) {
                        std::thread::sleep(Duration::from_millis(35));
                    }
                    buffer.invert_rounded_rect(fb_rect, fb_radius);
                }
            }

            if next_state.dirty || appearance_changed {
                let mut flush_target = if appearance_changed {
                    full_rect
                } else {
                    next_state.damage_rect.unwrap_or(full_rect)
                };

                let mode = if appearance_changed {
                    partial_flushes = 0;
                    gl_turn_count = 0;
                    RefreshMode::FullGc16
                } else {
                    match next_state.refresh_mode {
                        RefreshMode::FullGc16 => {
                            partial_flushes = 0;
                            gl_turn_count = 0;
                            RefreshMode::FullGc16
                        }
                        RefreshMode::Gl16 | RefreshMode::Reagl => {
                            gl_turn_count = gl_turn_count.saturating_add(1);
                            if gl_turn_count >= GL_FULL_REFRESH_EVERY {
                                gl_turn_count = 0;
                                partial_flushes = 0;
                                flush_target = full_rect;
                                RefreshMode::FullGc16
                            } else {
                                next_state.refresh_mode
                            }
                        }
                        RefreshMode::FastDu => RefreshMode::FastDu,
                        RefreshMode::PartialGc16 => {
                            partial_flushes = partial_flushes.saturating_add(1);
                            if full_refresh_every > 0 && partial_flushes >= full_refresh_every {
                                partial_flushes = 0;
                                gl_turn_count = 0;
                                flush_target = full_rect;
                                RefreshMode::FullGc16
                            } else {
                                RefreshMode::PartialGc16
                            }
                        }
                    }
                };
                display.flush_rect(&buffer, next_state.dark_mode, flush_target, mode);
            }

            let just_entered_sleep = next_state.sleeping && !frame_state.sleeping;
            frame_state = next_state;

            // Enter real Linux kernel suspend (`mem`) once the sleep cover has finished painting
            // so the Kindle draws microamps with Inkwell's cover frozen on screen and zero Amazon
            // screensaver overwrite.
            //
            // Critical power-saving invariants (matching stock Kindle / KOReader):
            // 1. Power down WiFi before `mem` suspend so `WLAN timeout` / `wlan0` IRQ never holds
            //    wakelocks or wakes the SoC overnight (restored on real user wake if it was on).
            // 2. Wait for MediaTek `hwtcon_wakelock` / `cmdq_wakelock` to finish releasing after the
            //    sleep cover flush, and retry automatically if `/sys/power/state` returns `EBUSY`.
            // 3. After `mem` returns `Ok(())`, verify a real user wake (Power button / Hall cover
            //    IRQ counter increment or `evdev` event). Spurious RTC / battery-gauge wakeups
            //    immediately re-enter `mem` suspend without turning on the frontlight or waking UI.
            if just_entered_sleep {
                let wifi_was_enabled = hw.wifi_enabled();
                hw.set_cpu_boost(false);
                if wifi_was_enabled {
                    info!("Disabling WiFi prior to deep sleep (will restore on wake)");
                    hw.set_wifi_enabled(false);
                }
                if !display.wait_for_update_complete(display.last_marker()) {
                    std::thread::sleep(Duration::from_millis(500));
                }
                // Let MediaTek hwtcon_wakelock / cmdq_wakelock and wifid release cleanly
                std::thread::sleep(Duration::from_millis(650));
                touch.drain_pending();

                let mut suspend_attempts = 0u32;
                loop {
                    if touch.poll_power_wake(0) {
                        info!("Power/lid wake detected before suspend; waking Inkwell");
                        break;
                    }
                    let pre_wake_irqs = read_user_wake_irq_count();
                    match fs::write("/sys/power/state", b"mem") {
                        Ok(()) => {
                            suspend_attempts = 0;
                            let evdev_woke = touch.poll_power_wake(160);
                            let post_wake_irqs = read_user_wake_irq_count();
                            let irq_woke = match (pre_wake_irqs, post_wake_irqs) {
                                (Some(before), Some(after)) => after > before,
                                _ => true, // Fallback if /proc/interrupts unavailable
                            };
                            if evdev_woke || irq_woke {
                                info!(
                                    "Resumed from Linux mem suspend via user wake (evdev={}, irq={}); waking Inkwell",
                                    evdev_woke, irq_woke
                                );
                                break;
                            }
                            info!("Spurious kernel wakeup during sleep (RTC/battery/non-user IRQ); re-entering mem suspend");
                            touch.drain_pending();
                            std::thread::sleep(Duration::from_millis(250));
                        }
                        Err(err) => {
                            suspend_attempts = suspend_attempts.saturating_add(1);
                            if suspend_attempts == 1 || suspend_attempts % 10 == 0 {
                                info!(
                                    "Kernel mem suspend busy/deferred (attempt {}, err={}); retrying",
                                    suspend_attempts, err
                                );
                            }
                            if touch.poll_power_wake(500) {
                                info!("Power/lid wake detected while waiting for suspend; waking Inkwell");
                                break;
                            }
                        }
                    }
                }

                std::thread::sleep(Duration::from_millis(80));
                touch.drain_pending();
                if wifi_was_enabled {
                    info!("Restoring WiFi after deep sleep wake");
                    hw.set_wifi_enabled(true);
                }
                last_activity = Instant::now();
                let wake_state =
                    on_event(Some(InputEvent::ToggleSleepCover), &mut buffer, &mut hw);
                if !wake_state.sleeping && hw.is_sleeping() {
                    hw.wake();
                }
                if wake_state.quit {
                    break;
                }
                partial_flushes = 0;
                gl_turn_count = 0;
                let wake_full_rect = Rect::full(buffer.width, buffer.height);
                display.flush_rect(
                    &buffer,
                    wake_state.dark_mode,
                    wake_full_rect,
                    RefreshMode::FullGc16,
                );
                frame_state = wake_state;
            }
        }

        Ok(())
    }

    fn open_evdev_nonblock(path: &Path) -> std::io::Result<File> {
        OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)
    }

    /// Sum hardware interrupt counters for real user-initiated wake sources
    /// (power button push & magnetic Hall-effect cover) from `/proc/interrupts`.
    fn read_user_wake_irq_count() -> Option<u64> {
        let raw = fs::read_to_string("/proc/interrupts").ok()?;
        let mut total = 0u64;
        let mut matched_any = false;
        for line in raw.lines() {
            let lower = line.to_ascii_lowercase();
            let is_user_wake = lower.contains("pwr-shortpush")
                || lower.contains("pwr-midpush")
                || lower.contains("pwr-longpush")
                || lower.contains("pwrkey")
                || lower.contains("gpio_keys")
                || lower.contains("hall_sensor")
                || lower.contains("hall");
            if !is_user_wake {
                continue;
            }
            if let Some((_, rest)) = line.split_once(':') {
                let mut line_sum = 0u64;
                let mut saw_num = false;
                for tok in rest.split_whitespace() {
                    if let Ok(n) = tok.parse::<u64>() {
                        line_sum = line_sum.saturating_add(n);
                        saw_num = true;
                    } else if saw_num {
                        break;
                    }
                }
                if saw_num {
                    matched_any = true;
                    total = total.saturating_add(line_sum);
                }
            }
        }
        if matched_any { Some(total) } else { None }
    }

    fn query_device_name(fd: libc::c_int) -> String {
        let mut buf = [0u8; 256];
        let ret = unsafe { libc::ioctl(fd, eviocgname(buf.len()) as _, buf.as_mut_ptr()) };
        if ret <= 0 {
            return String::new();
        }
        let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        String::from_utf8_lossy(&buf[..end]).into_owned()
    }

    fn query_ev_bits(fd: libc::c_int, ev_type: u16, len: usize) -> Vec<u8> {
        let mut buf = vec![0u8; len];
        let ret = unsafe { libc::ioctl(fd, eviocgbit(ev_type, len) as _, buf.as_mut_ptr()) };
        if ret < 0 {
            buf.fill(0);
        }
        buf
    }

    fn bit_is_set(bits: &[u8], bit: usize) -> bool {
        let byte_idx = bit / 8;
        let bit_idx = bit % 8;
        bits.get(byte_idx)
            .map(|&b| (b & (1u8 << bit_idx)) != 0)
            .unwrap_or(false)
    }

    fn query_abs_info(fd: libc::c_int, axis: u16) -> Option<InputAbsInfo> {
        let mut info = InputAbsInfo::default();
        let ret = unsafe { libc::ioctl(fd, eviocgabs(axis) as _, &mut info) };
        if ret < 0 {
            None
        } else {
            Some(info)
        }
    }

    fn calibrate_from_fd(
        fd: libc::c_int,
        prefer_mt: bool,
        screen_w: u32,
        screen_h: u32,
    ) -> TouchCalibration {
        let (x_axis, y_axis) = if prefer_mt {
            (ABS_MT_POSITION_X, ABS_MT_POSITION_Y)
        } else {
            (ABS_X, ABS_Y)
        };

        let x_info = query_abs_info(fd, x_axis)
            .filter(|i| i.maximum > i.minimum)
            .or_else(|| query_abs_info(fd, ABS_X).filter(|i| i.maximum > i.minimum));
        let y_info = query_abs_info(fd, y_axis)
            .filter(|i| i.maximum > i.minimum)
            .or_else(|| query_abs_info(fd, ABS_Y).filter(|i| i.maximum > i.minimum));

        let x_range = x_info
            .map(|i| AxisRange::new(i.minimum, i.maximum))
            .unwrap_or_else(|| AxisRange::new(0, screen_w.saturating_sub(1) as i32));
        let y_range = y_info
            .map(|i| AxisRange::new(i.minimum, i.maximum))
            .unwrap_or_else(|| AxisRange::new(0, screen_h.saturating_sub(1) as i32));

        TouchCalibration::new(x_range, y_range, screen_w, screen_h)
    }

    fn try_enable_monotonic_clock(fd: libc::c_int) -> bool {
        let clk: libc::c_int = libc::CLOCK_MONOTONIC;
        let ret = unsafe { libc::ioctl(fd, EVIOCSCLOCKID as _, &clk) };
        ret == 0
    }

    fn current_clock_ms(monotonic: bool) -> u64 {
        let clk_id = if monotonic {
            libc::CLOCK_MONOTONIC
        } else {
            libc::CLOCK_REALTIME
        };
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        unsafe {
            libc::clock_gettime(clk_id, &mut ts);
        }
        (ts.tv_sec.max(0) as u64)
            .saturating_mul(1000)
            .saturating_add((ts.tv_nsec.max(0) as u64) / 1_000_000)
    }

    fn timeval_to_ms(tv: libc::timeval) -> u64 {
        (tv.tv_sec.max(0) as u64)
            .saturating_mul(1000)
            .saturating_add((tv.tv_usec.max(0) as u64) / 1000)
    }

    fn read_evdev_events(file: &mut File) -> Vec<LinuxInputEvent> {
        let mut out = Vec::new();
        let ev_size = std::mem::size_of::<LinuxInputEvent>();
        let mut buf = vec![0u8; ev_size * 32];

        loop {
            match file.read(&mut buf) {
                Ok(n) if n >= ev_size => {
                    let count = n / ev_size;
                    for i in 0..count {
                        let offset = i * ev_size;
                        let mut ev = LinuxInputEvent::default();
                        unsafe {
                            ptr::copy_nonoverlapping(
                                buf.as_ptr().add(offset),
                                (&mut ev as *mut LinuxInputEvent) as *mut u8,
                                ev_size,
                            );
                        }
                        out.push(ev);
                    }
                }
                Ok(_) => break,
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(err) => {
                    warn!("evdev read error: {err}");
                    break;
                }
            }
        }
        out
    }

    fn first_existing(candidates: &[&str]) -> Option<PathBuf> {
        candidates.iter().map(PathBuf::from).find(|p| p.exists())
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

    fn query_wifi_enabled() -> Option<bool> {
        let out = std::process::Command::new("lipc-get-prop")
            .args(["com.lab126.wifid", "enable"])
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        match s.trim() {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        }
    }

    /// Non-blocking Linux `inotify` watcher for `.epub` library additions/removals/modifications.
    pub struct LibraryWatcher {
        fd: libc::c_int,
        _wd: libc::c_int,
    }

    impl LibraryWatcher {
        pub fn new(dir: &Path) -> Self {
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            if fd < 0 {
                warn!(
                    "inotify_init1 failed for {}: {}",
                    dir.display(),
                    std::io::Error::last_os_error()
                );
                return Self { fd: -1, _wd: -1 };
            }

            let Ok(c_path) = CString::new(dir.as_os_str().as_bytes()) else {
                unsafe { libc::close(fd) };
                return Self { fd: -1, _wd: -1 };
            };

            let mask = libc::IN_CLOSE_WRITE
                | libc::IN_MOVED_TO
                | libc::IN_DELETE
                | libc::IN_MOVED_FROM;
            let wd = unsafe { libc::inotify_add_watch(fd, c_path.as_ptr(), mask) };
            if wd < 0 {
                warn!(
                    "inotify_add_watch failed for {}: {}",
                    dir.display(),
                    std::io::Error::last_os_error()
                );
                unsafe { libc::close(fd) };
                return Self { fd: -1, _wd: -1 };
            }

            Self { fd, _wd: wd }
        }

        /// Drain all pending `inotify` events without blocking. Returns `true` if any `.epub`
        /// file in the watched directory was added, removed, or modified.
        pub fn poll_changed(&mut self) -> bool {
            if self.fd < 0 {
                return false;
            }
            let mut changed = false;
            let mut buf = [0u8; 4096];
            let header_size = std::mem::size_of::<libc::inotify_event>();

            loop {
                let n = unsafe {
                    libc::read(
                        self.fd,
                        buf.as_mut_ptr() as *mut libc::c_void,
                        buf.len(),
                    )
                };
                if n <= 0 {
                    break;
                }
                let total_bytes = n as usize;
                let mut offset = 0usize;
                while offset + header_size <= total_bytes {
                    let ev = unsafe {
                        ptr::read_unaligned(buf.as_ptr().add(offset) as *const libc::inotify_event)
                    };
                    let name_len = ev.len as usize;
                    let step = header_size.saturating_add(name_len);
                    if offset + step > total_bytes {
                        break;
                    }
                    if name_len > 0 {
                        let name_slice = &buf[offset + header_size..offset + step];
                        let trimmed = match name_slice.iter().position(|&b| b == 0) {
                            Some(pos) => &name_slice[..pos],
                            None => name_slice,
                        };
                        if has_epub_extension(trimmed) {
                            changed = true;
                        }
                    }
                    offset += step;
                }
            }
            changed
        }
    }

    impl Drop for LibraryWatcher {
        fn drop(&mut self) {
            if self.fd >= 0 {
                unsafe {
                    libc::close(self.fd);
                }
                self.fd = -1;
            }
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux_hal::{run_kindle, KindleDisplay, KindleHardware, KindleTouchInput, LibraryWatcher};

#[cfg(not(target_os = "linux"))]
/// Cross-platform no-op stub for the Linux `inotify` library directory watcher.
pub struct LibraryWatcher;

#[cfg(not(target_os = "linux"))]
impl LibraryWatcher {
    pub fn new(_dir: &std::path::Path) -> Self {
        Self
    }

    pub fn poll_changed(&mut self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::touch_logic::*;
    use inkwell_core::InputEvent;

    fn paperwhite_cal() -> TouchCalibration {
        // Simulated 12-bit digitizer (0..4095) mapped to 1072x1448 Paperwhite display.
        TouchCalibration::new(AxisRange::new(0, 4095), AxisRange::new(0, 4095), 1072, 1448)
    }

    fn feed(sm: &mut TouchStateMachine, events: &[RawInputEvent]) -> Vec<InputEvent> {
        events
            .iter()
            .filter_map(|&ev| sm.process_event(ev))
            .collect()
    }

    #[test]
    fn calibration_scales_and_clamps_raw_coordinates() {
        let cal = TouchCalibration::new(
            AxisRange::new(100, 4100),
            AxisRange::new(200, 8200),
            1072,
            1448,
        );

        assert_eq!(cal.map(100, 200), (0, 0));
        assert_eq!(cal.map(4100, 8200), (1071, 1447));
        // Midpoint maps to display center.
        assert_eq!(cal.map(2100, 4200), (536, 724));
        // Out-of-bounds values clamp cleanly.
        assert_eq!(cal.map(-500, 99999), (0, 1447));
    }

    #[test]
    fn mt_type_b_tap_detection() {
        let mut sm = TouchStateMachine::new(paperwhite_cal());
        let events = [
            RawInputEvent { time_ms: 1000, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 1 },
            RawInputEvent { time_ms: 1000, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 2048 },
            RawInputEvent { time_ms: 1000, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 2048 },
            RawInputEvent { time_ms: 1000, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 1080, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
            RawInputEvent { time_ms: 1080, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        let out = feed(&mut sm, &events);
        assert_eq!(out, vec![InputEvent::Tap { x: 536, y: 724 }]);
    }

    #[test]
    fn single_touch_tap_detection() {
        let cal = TouchCalibration::new(AxisRange::new(0, 1071), AxisRange::new(0, 1447), 1072, 1448);
        let mut sm = TouchStateMachine::new(cal);
        let events = [
            RawInputEvent { time_ms: 200, ev_type: EV_ABS, code: ABS_X, value: 900 },
            RawInputEvent { time_ms: 200, ev_type: EV_ABS, code: ABS_Y, value: 600 },
            RawInputEvent { time_ms: 200, ev_type: EV_KEY, code: BTN_TOUCH, value: 1 },
            RawInputEvent { time_ms: 200, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 260, ev_type: EV_KEY, code: BTN_TOUCH, value: 0 },
            RawInputEvent { time_ms: 260, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        let out = feed(&mut sm, &events);
        assert_eq!(out, vec![InputEvent::Tap { x: 900, y: 600 }]);
    }

    #[test]
    fn swipe_left_and_swipe_right_detection() {
        let cal = TouchCalibration::new(AxisRange::new(0, 1071), AxisRange::new(0, 1447), 1072, 1448);
        let mut sm = TouchStateMachine::new(cal);

        // Swipe left: dx = -120, dy = 20 (|dx| >= 60 and 120 > 20 * 1.3).
        let left = [
            RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 1 },
            RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 700 },
            RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 500 },
            RawInputEvent { time_ms: 100, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 180, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 580 },
            RawInputEvent { time_ms: 180, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 520 },
            RawInputEvent { time_ms: 180, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 200, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
            RawInputEvent { time_ms: 200, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        assert_eq!(feed(&mut sm, &left), vec![InputEvent::SwipeLeft]);

        // Swipe right: dx = +90, dy = -15 (|dx| >= 60 and 90 > 15 * 1.3).
        let right = [
            RawInputEvent { time_ms: 300, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 2 },
            RawInputEvent { time_ms: 300, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 300 },
            RawInputEvent { time_ms: 300, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 500 },
            RawInputEvent { time_ms: 300, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 390, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 390 },
            RawInputEvent { time_ms: 390, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 485 },
            RawInputEvent { time_ms: 390, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 410, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
            RawInputEvent { time_ms: 410, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        assert_eq!(feed(&mut sm, &right), vec![InputEvent::SwipeRight]);
    }

    #[test]
    fn long_press_500ms_live_and_on_release() {
        let cal = TouchCalibration::new(AxisRange::new(0, 1071), AxisRange::new(0, 1447), 1072, 1448);
        let mut sm = TouchStateMachine::new(cal);

        // Press down at t=1000ms.
        let down = [
            RawInputEvent { time_ms: 1000, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 1 },
            RawInputEvent { time_ms: 1000, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 420 },
            RawInputEvent { time_ms: 1000, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 640 },
            RawInputEvent { time_ms: 1000, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        assert!(feed(&mut sm, &down).is_empty());

        // Not yet 500ms at t=1499ms.
        assert_eq!(sm.poll_long_press(1499), None);
        assert_eq!(sm.time_until_long_press(1499), Some(1));

        // Fires live at t=1500ms.
        assert_eq!(
            sm.poll_long_press(1500),
            Some(InputEvent::LongPress { x: 420, y: 640 })
        );
        // Does not fire a second time or emit a spurious Tap on lift.
        assert_eq!(sm.poll_long_press(1600), None);
        let up = [
            RawInputEvent { time_ms: 1650, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
            RawInputEvent { time_ms: 1650, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        assert!(feed(&mut sm, &up).is_empty());

        // Also test release-time long-press evaluation (without intermediate poll_long_press).
        let hold_and_release = [
            RawInputEvent { time_ms: 2000, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 2 },
            RawInputEvent { time_ms: 2000, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 300 },
            RawInputEvent { time_ms: 2000, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 400 },
            RawInputEvent { time_ms: 2000, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            // Slight finger jitter (< 24px).
            RawInputEvent { time_ms: 2250, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 310 },
            RawInputEvent { time_ms: 2250, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 408 },
            RawInputEvent { time_ms: 2250, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 2550, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
            RawInputEvent { time_ms: 2550, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        assert_eq!(
            feed(&mut sm, &hold_and_release),
            vec![InputEvent::LongPress { x: 300, y: 400 }]
        );
    }

    #[test]
    fn power_button_and_driver_name_matching() {
        let mut sm = TouchStateMachine::new(paperwhite_cal());
        let events = [
            RawInputEvent { time_ms: 50, ev_type: EV_KEY, code: KEY_POWER, value: 1 },
            RawInputEvent { time_ms: 150, ev_type: EV_KEY, code: KEY_POWER, value: 0 },
        ];
        assert_eq!(feed(&mut sm, &events), vec![InputEvent::ToggleSleepCover]);

        assert!(matches_kindle_touch_name("zforce2"));
        assert!(matches_kindle_touch_name("cyttsp4_mt"));
        assert!(matches_kindle_touch_name("elan-touchscreen"));
        assert!(matches_kindle_touch_name("Goodix Capacitive TouchScreen"));
        assert!(matches_kindle_touch_name("ft5x06_ts"));
        assert!(!matches_kindle_touch_name("max77696-onkey"));
    }

    #[test]
    fn landscape_event_and_rect_rotation_are_exact_inverses() {
        use inkwell_core::Rect;

        // Physical portrait 1072x1448 <-> Landscape 1448x1072.
        // 90° CW maps landscape (lx, ly) -> physical (1071 - ly, lx).
        // Inverse maps physical (px, py) -> landscape (py, 1071 - px).
        let (lx, ly) = (320u32, 180u32);
        let px = 1072 - 1 - ly;
        let py = lx;
        assert_eq!(
            map_event_to_landscape(InputEvent::Tap { x: px, y: py }, 1072, 1448),
            InputEvent::Tap { x: lx, y: ly }
        );
        assert_eq!(
            map_event_to_landscape(InputEvent::LongPress { x: px, y: py }, 1072, 1448),
            InputEvent::LongPress { x: lx, y: ly }
        );

        let full = rotate_rect_90_cw(Rect::full(1448, 1072), 1448, 1072);
        assert_eq!(full, Rect::full(1072, 1448));

        let corner = rotate_rect_90_cw(Rect { x: 0, y: 0, w: 100, h: 50 }, 1448, 1072);
        assert_eq!(corner, Rect { x: 1022, y: 0, w: 50, h: 100 });
    }

    #[test]
    fn landscape_swipe_uses_physical_y_axis() {
        let cal = TouchCalibration::new(AxisRange::new(0, 1071), AxisRange::new(0, 1447), 1072, 1448);
        let mut sm = TouchStateMachine::new(cal);
        sm.set_landscape(true);

        // Decreasing physical Y => decreasing landscape X => SwipeLeft.
        let left = [
            RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: 1 },
            RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 500 },
            RawInputEvent { time_ms: 100, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 900 },
            RawInputEvent { time_ms: 100, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 180, ev_type: EV_ABS, code: ABS_MT_POSITION_X, value: 510 },
            RawInputEvent { time_ms: 180, ev_type: EV_ABS, code: ABS_MT_POSITION_Y, value: 760 },
            RawInputEvent { time_ms: 180, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
            RawInputEvent { time_ms: 200, ev_type: EV_ABS, code: ABS_MT_TRACKING_ID, value: -1 },
            RawInputEvent { time_ms: 200, ev_type: EV_SYN, code: SYN_REPORT, value: 0 },
        ];
        assert_eq!(feed(&mut sm, &left), vec![InputEvent::SwipeLeft]);
    }

    #[test]
    fn epub_extension_and_library_watcher_smoke() {
        assert!(has_epub_extension(b"book.epub"));
        assert!(has_epub_extension(b"My Novel.EPUB"));
        assert!(!has_epub_extension(b".epub"));
        assert!(!has_epub_extension(b"notes.txt"));

        let mut watcher = super::LibraryWatcher::new(std::path::Path::new("."));
        assert!(!watcher.poll_changed());
    }
}
