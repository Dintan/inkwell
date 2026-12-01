//! Modern Bottom-Sheet `Aa` Typography & Kindle Display Drawer.

use crate::draw::{
    draw_hline, draw_slider, draw_toggle, draw_ui_text, draw_ui_text_centered, draw_ui_text_right,
    fill_circle, fill_rounded_rect, fill_top_rounded_rect, stroke_circle, stroke_rounded_rect,
    stroke_top_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, ReaderSettings};

const SHEET_H: i32 = 668; // ~46% of 1448px Paperwhite height
const PAD_X: i32 = 48;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarginPreset {
    Narrow,
    Normal,
    Wide,
}

impl MarginPreset {
    pub fn from_margin_x(margin_x: u32) -> Self {
        if margin_x <= 54 {
            Self::Narrow
        } else if margin_x >= 96 {
            Self::Wide
        } else {
            Self::Normal
        }
    }

    pub fn to_margins(self) -> (u32, u32) {
        match self {
            Self::Narrow => (48, 64),
            Self::Normal => (72, 84),
            Self::Wide => (108, 102),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsAction {
    PrevFont,
    NextFont,
    DecreaseFontSize,
    IncreaseFontSize,
    DecreaseBold,
    IncreaseBold,
    DecreaseLineHeight,
    IncreaseLineHeight,
    SetMargins(MarginPreset),
    ToggleJustify,
    ToggleHyphenate,
    SetBrightness(u8),
    SetWarmth(u8),
    ToggleDarkMode,
    TriggerSleepCover,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct SheetLayout {
    top: i32,
    close_btn: (i32, i32, i32, i32),
    font_prev: (i32, i32, i32, i32),
    font_next: (i32, i32, i32, i32),
    font_label_box: (i32, i32, i32, i32),
    size_dec: (i32, i32, i32, i32),
    size_inc: (i32, i32, i32, i32),
    bold_dec: (i32, i32, i32, i32),
    bold_inc: (i32, i32, i32, i32),
    lh_dec: (i32, i32, i32, i32),
    lh_inc: (i32, i32, i32, i32),
    margin_narrow: (i32, i32, i32, i32),
    margin_normal: (i32, i32, i32, i32),
    margin_wide: (i32, i32, i32, i32),
    justify_toggle: (i32, i32, i32, i32),
    hyphen_toggle: (i32, i32, i32, i32),
    brightness_slider: (i32, i32, i32), // x, cy, w
    warmth_slider: (i32, i32, i32),     // x, cy, w
    dark_toggle: (i32, i32, i32, i32),
    sleep_cover_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32) -> SheetLayout {
    let w = width as i32;
    let h = height as i32;
    let top = (h - SHEET_H).max(40);
    let right_x = w - PAD_X;

    let close_btn = (right_x - 44, top + 28, 44, 44);

    // Row 1: Font family selector (< Font Name >)
    let r1_y = top + 92;
    let ctrl_w = 500;
    let ctrl_x = right_x - ctrl_w;
    let step_w = 56;
    let row_h = 44;
    let font_prev = (ctrl_x, r1_y, step_w, row_h);
    let font_next = (right_x - step_w, r1_y, step_w, row_h);
    let font_label_box = (ctrl_x + step_w + 8, r1_y, ctrl_w - 2 * step_w - 16, row_h);

    // Row 2: Size (-) / (+)  |  Bold 0-5 (-) / (+)
    let r2_y = r1_y + 62;
    let half_gap = 36;
    let half_w = (w - 2 * PAD_X - half_gap) / 2;
    let left_col_right = PAD_X + half_w;
    let right_col_x = left_col_right + half_gap;

    let small_step_w = 54;
    let size_inc = (left_col_right - small_step_w, r2_y, small_step_w, row_h);
    let size_dec = (size_inc.0 - 110 - small_step_w, r2_y, small_step_w, row_h);

    let bold_inc = (right_x - small_step_w, r2_y, small_step_w, row_h);
    let bold_dec = (bold_inc.0 - 122 - small_step_w, r2_y, small_step_w, row_h);

    // Row 3: Line spacing (-) / (+)  |  Margins Narrow/Normal/Wide
    let r3_y = r2_y + 62;
    let lh_inc = (left_col_right - small_step_w, r3_y, small_step_w, row_h);
    let lh_dec = (lh_inc.0 - 110 - small_step_w, r3_y, small_step_w, row_h);

    let seg_total_w = 324;
    let seg_x = right_x - seg_total_w;
    let seg_w = seg_total_w / 3;
    let margin_narrow = (seg_x, r3_y, seg_w, row_h);
    let margin_normal = (seg_x + seg_w, r3_y, seg_w, row_h);
    let margin_wide = (seg_x + 2 * seg_w, r3_y, seg_w, row_h);

    // Row 4: Justify toggle  |  Hyphenation toggle
    let r4_y = r3_y + 62;
    let tog_w = 68;
    let tog_h = 38;
    let justify_toggle = (left_col_right - tog_w, r4_y + 3, tog_w, tog_h);
    let hyphen_toggle = (right_x - tog_w, r4_y + 3, tog_w, tog_h);

    // Divider at r4_y + 64
    // Row 5: Brightness slider (0-24)
    let r5_y = r4_y + 94;
    let slider_x = PAD_X + 188;
    let slider_w = right_x - 68 - slider_x;
    let brightness_slider = (slider_x, r5_y + 20, slider_w);

    // Row 6: Warmth slider (0-24)
    let r6_y = r5_y + 64;
    let warmth_slider = (slider_x, r6_y + 20, slider_w);

    // Row 7: Dark Mode toggle  |  Sleep Cover button
    let r7_y = r6_y + 68;
    let dark_toggle = (left_col_right - tog_w, r7_y + 4, tog_w, tog_h);
    let sleep_cover_btn = (right_col_x, r7_y, right_x - right_col_x, 48);

    SheetLayout {
        top,
        close_btn,
        font_prev,
        font_next,
        font_label_box,
        size_dec,
        size_inc,
        bold_dec,
        bold_inc,
        lh_dec,
        lh_inc,
        margin_narrow,
        margin_normal,
        margin_wide,
        justify_toggle,
        hyphen_toggle,
        brightness_slider,
        warmth_slider,
        dark_toggle,
        sleep_cover_btn,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Render the modern bottom-sheet `Aa` & Display drawer over `buf`.
pub fn render_settings_sheet(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let l = compute_layout(buf.width, buf.height);

    // Sheet container with rounded top corners and crisp 2px border
    fill_top_rounded_rect(
        buf,
        0.0,
        l.top as f32,
        w as f32,
        (h - l.top) as f32,
        28.0,
        255,
    );
    stroke_top_rounded_rect(
        buf,
        1.0,
        (l.top + 1) as f32,
        (w - 2) as f32,
        (h - l.top) as f32,
        28.0,
        2.0,
        40,
    );

    // Subtle top drag handle pill
    fill_rounded_rect(buf, (w / 2 - 34) as f32, (l.top + 12) as f32, 68.0, 5.0, 2.5, 195);

    // Header title + Close button
    draw_ui_text(
        buf,
        font,
        "Display & Typography",
        PAD_X,
        l.top + 36,
        25.0,
        16,
        None,
    );
    draw_step_button(buf, l.close_btn, "x", font);
    draw_hline(buf, PAD_X, l.top + 78, w - 2 * PAD_X, 1, 220);

    // --- Row 1: Font family ---
    draw_ui_text(buf, font, "Font", PAD_X, l.font_prev.1 + 10, 22.0, 40, None);
    draw_step_button(buf, l.font_prev, "<", font);
    let (fx, fy, fw, fh) = l.font_label_box;
    fill_rounded_rect(buf, fx as f32, fy as f32, fw as f32, fh as f32, 12.0, 246);
    stroke_rounded_rect(buf, fx as f32, fy as f32, fw as f32, fh as f32, 12.0, 1.0, 190);
    draw_ui_text_centered(
        buf,
        font,
        &settings.font_family,
        fx + fw / 2,
        fy + 10,
        21.0,
        18,
        Some(fw - 18),
    );
    draw_step_button(buf, l.font_next, ">", font);

    // --- Row 2: Font Size & Bold (0-5) ---
    draw_ui_text(buf, font, "Size", PAD_X, l.size_dec.1 + 10, 22.0, 40, None);
    draw_step_button(buf, l.size_dec, "-", font);
    let size_cx = (l.size_dec.0 + l.size_dec.2 + l.size_inc.0) / 2;
    draw_ui_text_centered(
        buf,
        font,
        &format!("{} px", settings.font_size_px.round() as i32),
        size_cx,
        l.size_dec.1 + 10,
        21.0,
        20,
        None,
    );
    draw_step_button(buf, l.size_inc, "+", font);

    let right_col_x = l.sleep_cover_btn.0;
    draw_ui_text(buf, font, "Bold", right_col_x, l.bold_dec.1 + 10, 22.0, 40, None);
    draw_step_button(buf, l.bold_dec, "-", font);
    let bold_cx = (l.bold_dec.0 + l.bold_dec.2 + l.bold_inc.0) / 2;
    draw_ui_text_centered(
        buf,
        font,
        &format!("{}/5", settings.bold_level.min(5)),
        bold_cx,
        l.bold_dec.1 + 4,
        19.0,
        20,
        None,
    );
    // 5 crisp dots under Bold value
    let dots_start_x = bold_cx - 32;
    let dots_y = (l.bold_dec.1 + 34) as f32;
    for i in 0..5u8 {
        let cx = (dots_start_x + (i as i32) * 16) as f32;
        if i < settings.bold_level {
            fill_circle(buf, cx, dots_y, 4.5, 20);
        } else {
            stroke_circle(buf, cx, dots_y, 4.5, 1.5, 150);
        }
    }
    draw_step_button(buf, l.bold_inc, "+", font);

    // --- Row 3: Line Spacing & Margins ---
    draw_ui_text(buf, font, "Spacing", PAD_X, l.lh_dec.1 + 10, 22.0, 40, None);
    draw_step_button(buf, l.lh_dec, "-", font);
    let lh_cx = (l.lh_dec.0 + l.lh_dec.2 + l.lh_inc.0) / 2;
    draw_ui_text_centered(
        buf,
        font,
        &format!("{:.2}x", settings.line_height),
        lh_cx,
        l.lh_dec.1 + 10,
        21.0,
        20,
        None,
    );
    draw_step_button(buf, l.lh_inc, "+", font);

    draw_ui_text(buf, font, "Margins", right_col_x, l.margin_narrow.1 + 10, 22.0, 40, None);
    let cur_margin = MarginPreset::from_margin_x(settings.margin_x);
    draw_segment_button(
        buf,
        l.margin_narrow,
        "Narrow",
        cur_margin == MarginPreset::Narrow,
        font,
    );
    draw_segment_button(
        buf,
        l.margin_normal,
        "Normal",
        cur_margin == MarginPreset::Normal,
        font,
    );
    draw_segment_button(
        buf,
        l.margin_wide,
        "Wide",
        cur_margin == MarginPreset::Wide,
        font,
    );

    // --- Row 4: Justify & Hyphenation toggles ---
    draw_ui_text(buf, font, "Justify", PAD_X, l.justify_toggle.1 + 7, 22.0, 40, None);
    draw_toggle(
        buf,
        l.justify_toggle.0,
        l.justify_toggle.1,
        l.justify_toggle.2,
        l.justify_toggle.3,
        settings.justify,
    );

    draw_ui_text(buf, font, "Hyphenation", right_col_x, l.hyphen_toggle.1 + 7, 22.0, 40, None);
    draw_toggle(
        buf,
        l.hyphen_toggle.0,
        l.hyphen_toggle.1,
        l.hyphen_toggle.2,
        l.hyphen_toggle.3,
        settings.hyphenate,
    );

    // --- Section Divider (Hardware & Display) ---
    draw_hline(buf, PAD_X, l.justify_toggle.1 + 60, w - 2 * PAD_X, 1, 215);

    // --- Row 5: Brightness slider (0-24) ---
    draw_ui_text(
        buf,
        font,
        "Brightness",
        PAD_X,
        l.brightness_slider.1 - 12,
        22.0,
        40,
        None,
    );
    draw_slider(
        buf,
        l.brightness_slider.0,
        l.brightness_slider.1,
        l.brightness_slider.2,
        settings.brightness.min(24),
        24,
    );
    draw_ui_text_right(
        buf,
        font,
        &format!("{}", settings.brightness.min(24)),
        w - PAD_X,
        l.brightness_slider.1 - 11,
        22.0,
        20,
        None,
    );

    // --- Row 6: Warmth slider (0-24) ---
    draw_ui_text(
        buf,
        font,
        "Warmth",
        PAD_X,
        l.warmth_slider.1 - 12,
        22.0,
        40,
        None,
    );
    draw_slider(
        buf,
        l.warmth_slider.0,
        l.warmth_slider.1,
        l.warmth_slider.2,
        settings.warmth.min(24),
        24,
    );
    draw_ui_text_right(
        buf,
        font,
        &format!("{}", settings.warmth.min(24)),
        w - PAD_X,
        l.warmth_slider.1 - 11,
        22.0,
        20,
        None,
    );

    // --- Row 7: Dark Mode toggle & Sleep Cover button ---
    draw_ui_text(buf, font, "Dark Mode", PAD_X, l.dark_toggle.1 + 7, 22.0, 40, None);
    draw_toggle(
        buf,
        l.dark_toggle.0,
        l.dark_toggle.1,
        l.dark_toggle.2,
        l.dark_toggle.3,
        settings.dark_mode,
    );

    let (sx, sy, sw, sh) = l.sleep_cover_btn;
    fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, 24.0, 244);
    stroke_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, 24.0, 1.5, 45);
    draw_ui_text_centered(
        buf,
        font,
        "Sleep Cover",
        sx + sw / 2,
        sy + 12,
        21.0,
        20,
        Some(sw - 20),
    );
}

fn draw_step_button(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, 12.0, 246);
    stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, 12.0, 1.5, 130);
    draw_ui_text_centered(buf, font, label, x + w / 2, y + 9, 24.0, 20, None);
}

fn draw_segment_button(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    selected: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    if selected {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, 10.0, 24);
        draw_ui_text_centered(buf, font, label, x + w / 2, y + 11, 19.0, 255, Some(w - 8));
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, 10.0, 246);
        stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, 10.0, 1.0, 165);
        draw_ui_text_centered(buf, font, label, x + w / 2, y + 11, 19.0, 40, Some(w - 8));
    }
}

/// Hit-test a tap at `(x, y)` on the bottom-sheet `Aa` & Display drawer.
pub fn hit_test(width: u32, height: u32, x: u32, y: u32) -> Option<SettingsAction> {
    let l = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    // Tapping above the sheet closes it
    if iy < l.top {
        return Some(SettingsAction::Close);
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some(SettingsAction::Close);
    }
    if in_rect(l.font_prev, ix, iy) {
        return Some(SettingsAction::PrevFont);
    }
    if in_rect(l.font_next, ix, iy) {
        return Some(SettingsAction::NextFont);
    }
    if in_rect(l.size_dec, ix, iy) {
        return Some(SettingsAction::DecreaseFontSize);
    }
    if in_rect(l.size_inc, ix, iy) {
        return Some(SettingsAction::IncreaseFontSize);
    }
    if in_rect(l.bold_dec, ix, iy) {
        return Some(SettingsAction::DecreaseBold);
    }
    if in_rect(l.bold_inc, ix, iy) {
        return Some(SettingsAction::IncreaseBold);
    }
    if in_rect(l.lh_dec, ix, iy) {
        return Some(SettingsAction::DecreaseLineHeight);
    }
    if in_rect(l.lh_inc, ix, iy) {
        return Some(SettingsAction::IncreaseLineHeight);
    }
    if in_rect(l.margin_narrow, ix, iy) {
        return Some(SettingsAction::SetMargins(MarginPreset::Narrow));
    }
    if in_rect(l.margin_normal, ix, iy) {
        return Some(SettingsAction::SetMargins(MarginPreset::Normal));
    }
    if in_rect(l.margin_wide, ix, iy) {
        return Some(SettingsAction::SetMargins(MarginPreset::Wide));
    }
    if in_rect(l.justify_toggle, ix, iy) {
        return Some(SettingsAction::ToggleJustify);
    }
    if in_rect(l.hyphen_toggle, ix, iy) {
        return Some(SettingsAction::ToggleHyphenate);
    }
    if in_rect(l.dark_toggle, ix, iy) {
        return Some(SettingsAction::ToggleDarkMode);
    }
    if in_rect(l.sleep_cover_btn, ix, iy) {
        return Some(SettingsAction::TriggerSleepCover);
    }

    // Brightness slider (0..=24)
    let (bx, bcy, bw) = l.brightness_slider;
    if ix >= bx - 16 && ix <= bx + bw + 16 && (iy - bcy).abs() <= 28 {
        let frac = ((ix - bx) as f32 / (bw as f32)).clamp(0.0, 1.0);
        let level = (frac * 24.0).round() as u8;
        return Some(SettingsAction::SetBrightness(level));
    }

    // Warmth slider (0..=24)
    let (wx, wcy, ww) = l.warmth_slider;
    if ix >= wx - 16 && ix <= wx + ww + 16 && (iy - wcy).abs() <= 28 {
        let frac = ((ix - wx) as f32 / (ww as f32)).clamp(0.0, 1.0);
        let level = (frac * 24.0).round() as u8;
        return Some(SettingsAction::SetWarmth(level));
    }

    None
}
