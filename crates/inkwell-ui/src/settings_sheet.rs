//! Brutalist × Bauhaus Tabbed Bottom-Sheet (`01 / TYPE` & `02 / DISPLAY`).

use crate::draw::{
    draw_bauhaus_close_icon, draw_bauhaus_slider, draw_bauhaus_toggle, draw_hline, draw_ui_text,
    draw_ui_text_centered, draw_ui_text_right, draw_vline, fill_rect, stroke_rect, UiFont,
};
use inkwell_core::{GrayBuffer, ReaderSettings};

const SHEET_H: i32 = 460;
const TOP_BORDER_H: i32 = 3;
const TAB_RAIL_H: i32 = 68;
const PAD_X: i32 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Type,
    Display,
}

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
    SwitchTab(SettingsTab),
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
    content_top: i32,
    mid_x: i32,
    tab_type: (i32, i32, i32, i32),
    tab_display: (i32, i32, i32, i32),
    close_btn: (i32, i32, i32, i32),
    // Type tab rows
    type_row_y: [i32; 4],
    type_row_h: [i32; 4],
    font_prev: (i32, i32, i32, i32),
    font_box: (i32, i32, i32, i32),
    font_next: (i32, i32, i32, i32),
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
    // Display tab rows
    disp_row_y: [i32; 3],
    disp_row_h: [i32; 3],
    brightness_slider: (i32, i32, i32), // x, cy, w
    warmth_slider: (i32, i32, i32),     // x, cy, w
    dark_btn: (i32, i32, i32, i32),
    sleep_cover_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32) -> SheetLayout {
    let w = width as i32;
    let h = height as i32;
    let top = (h - SHEET_H).max(40);
    let mid_x = w / 2;

    // Top tab rail
    let rail_y = top + TOP_BORDER_H;
    let close_w = 84;
    let tabs_w = w - close_w;
    let tab1_w = tabs_w / 2;
    let tab2_w = tabs_w - tab1_w;
    let tab_type = (0, rail_y, tab1_w, TAB_RAIL_H);
    let tab_display = (tab1_w, rail_y, tab2_w, TAB_RAIL_H);
    let close_btn = (w - close_w, rail_y, close_w, TAB_RAIL_H);

    // Content area below 2px tab rail bottom border
    let content_top = rail_y + TAB_RAIL_H + 2;
    let content_h = (h - content_top).max(200);

    // --- Tab 01 / TYPE: 4 rows separated by 2px horizontal hairlines ---
    let r_base = (content_h - 6) / 4;
    let r3_h = content_h - 6 - 3 * r_base;
    let type_row_h = [r_base, r_base, r_base, r3_h];
    let type_row_y = [
        content_top,
        content_top + r_base + 2,
        content_top + 2 * (r_base + 2),
        content_top + 3 * (r_base + 2),
    ];

    let ctrl_h = 52;
    // Row 1: FONT
    let f_y = type_row_y[0] + (type_row_h[0] - ctrl_h) / 2;
    let font_step_w = 64;
    let font_ctrl_x = 240;
    let font_ctrl_w = (w - PAD_X - font_ctrl_x).max(280);
    let font_prev = (font_ctrl_x, f_y, font_step_w, ctrl_h);
    let font_next = (font_ctrl_x + font_ctrl_w - font_step_w, f_y, font_step_w, ctrl_h);
    let font_box = (
        font_prev.0 + font_step_w - 2,
        f_y,
        font_next.0 - (font_prev.0 + font_step_w) + 4,
        ctrl_h,
    );

    // Row 2: SIZE | WEIGHT
    let r2_y = type_row_y[1] + (type_row_h[1] - ctrl_h) / 2;
    let step_w = 54;
    let left_right = mid_x - PAD_X;
    let right_right = w - PAD_X;

    let size_inc = (left_right - step_w, r2_y, step_w, ctrl_h);
    let size_dec = (size_inc.0 - 124 - step_w, r2_y, step_w, ctrl_h);

    let bold_inc = (right_right - step_w, r2_y, step_w, ctrl_h);
    let bold_dec = (bold_inc.0 - 134 - step_w, r2_y, step_w, ctrl_h);

    // Row 3: LEADING | MARGINS
    let r3_y = type_row_y[2] + (type_row_h[2] - ctrl_h) / 2;
    let lh_inc = (left_right - step_w, r3_y, step_w, ctrl_h);
    let lh_dec = (lh_inc.0 - 124 - step_w, r3_y, step_w, ctrl_h);

    let seg_w = 68;
    let seg_x = right_right - 3 * seg_w;
    let margin_narrow = (seg_x, r3_y, seg_w, ctrl_h);
    let margin_normal = (seg_x + seg_w, r3_y, seg_w, ctrl_h);
    let margin_wide = (seg_x + 2 * seg_w, r3_y, seg_w, ctrl_h);

    // Row 4: JUSTIFY | HYPHEN
    let tog_w = 116;
    let tog_h = 50;
    let r4_y = type_row_y[3] + (type_row_h[3] - tog_h) / 2;
    let justify_toggle = (left_right - tog_w, r4_y, tog_w, tog_h);
    let hyphen_toggle = (right_right - tog_w, r4_y, tog_w, tog_h);

    // --- Tab 02 / DISPLAY: 3 rows separated by 2px horizontal hairlines ---
    let d_base = (content_h - 4) / 3;
    let d2_h = content_h - 4 - 2 * d_base;
    let disp_row_h = [d_base, d_base, d2_h];
    let disp_row_y = [
        content_top,
        content_top + d_base + 2,
        content_top + 2 * (d_base + 2),
    ];

    let slider_x = PAD_X;
    let slider_w = w - 2 * PAD_X;
    let brightness_slider = (slider_x, disp_row_y[0] + 82, slider_w);
    let warmth_slider = (slider_x, disp_row_y[1] + 82, slider_w);

    let act_h = 60;
    let act_y = disp_row_y[2] + (disp_row_h[2] - act_h) / 2;
    let dark_btn = (PAD_X, act_y, mid_x - 2 * PAD_X, act_h);
    let sleep_cover_btn = (mid_x + PAD_X, act_y, w - mid_x - 2 * PAD_X, act_h);

    SheetLayout {
        top,
        content_top,
        mid_x,
        tab_type,
        tab_display,
        close_btn,
        type_row_y,
        type_row_h,
        font_prev,
        font_box,
        font_next,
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
        disp_row_y,
        disp_row_h,
        brightness_slider,
        warmth_slider,
        dark_btn,
        sleep_cover_btn,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Render the Brutalist × Bauhaus tabbed bottom-sheet (`01 / TYPE` or `02 / DISPLAY`) over `buf`.
pub fn render_settings_sheet(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    tab: SettingsTab,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let l = compute_layout(buf.width, buf.height);

    // 0px sharp sheet background + 3px solid black top border
    fill_rect(buf, 0, l.top, w, h - l.top, 255);
    draw_hline(buf, 0, l.top, w, TOP_BORDER_H, 0);

    // --- Top Tab Rail (68px, 2px bottom border) ---
    draw_tab_cell(buf, l.tab_type, "01 / TYPE", tab == SettingsTab::Type, font);
    draw_tab_cell(
        buf,
        l.tab_display,
        "02 / DISPLAY",
        tab == SettingsTab::Display,
        font,
    );

    // Vertical hairlines separating tabs and close cell
    draw_vline(buf, l.tab_display.0, l.tab_display.1, l.tab_display.3, 2, 0);
    draw_vline(buf, l.close_btn.0, l.close_btn.1, l.close_btn.3, 2, 0);

    // Close cell [ X ] with crisp vector diagonal strokes
    let (cx, cy, cw, ch) = l.close_btn;
    fill_rect(buf, cx + 2, cy, cw - 2, ch, 255);
    draw_bauhaus_close_icon(
        buf,
        (cx + cw / 2) as f32,
        (cy + ch / 2) as f32,
        12.0,
        2.6,
        0,
    );

    // 2px horizontal hairline below tab rail
    draw_hline(buf, 0, l.content_top - 2, w, 2, 0);

    match tab {
        SettingsTab::Type => render_type_tab(buf, settings, &l, font),
        SettingsTab::Display => render_display_tab(buf, settings, &l, font),
    }
}

fn render_type_tab(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    l: &SheetLayout,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;

    // Horizontal 2px hairlines between rows
    for i in 0..3 {
        let hy = l.type_row_y[i] + l.type_row_h[i];
        draw_hline(buf, 0, hy, w, 2, 0);
    }

    // Center 2px vertical hairline splitting rows 2, 3, and 4 into 2 equal columns
    draw_vline(buf, l.mid_x, l.type_row_y[1], h - l.type_row_y[1], 2, 0);

    // --- Row 1: FONT ---
    let r1_label_y = l.type_row_y[0] + (l.type_row_h[0] - 20) / 2;
    draw_ui_text(buf, font, "FONT", PAD_X, r1_label_y, 20.0, 0, None);
    draw_step_cell(buf, l.font_prev, "<", font);
    let (fx, fy, fw, fh) = l.font_box;
    fill_rect(buf, fx, fy, fw, fh, 255);
    stroke_rect(buf, fx, fy, fw, fh, 2, 0);
    let font_upper = settings.font_family.to_uppercase();
    draw_ui_text_centered(
        buf,
        font,
        &font_upper,
        fx + fw / 2,
        fy + (fh - 20) / 2,
        20.0,
        0,
        Some(fw - 20),
    );
    draw_step_cell(buf, l.font_next, ">", font);

    // --- Row 2: SIZE | WEIGHT ---
    let r2_label_y = l.type_row_y[1] + (l.type_row_h[1] - 20) / 2;
    draw_ui_text(buf, font, "SIZE", PAD_X, r2_label_y, 20.0, 0, None);
    draw_step_cell(buf, l.size_dec, "-", font);
    let size_cx = (l.size_dec.0 + l.size_dec.2 + l.size_inc.0) / 2;
    draw_ui_text_centered(
        buf,
        font,
        &format!("{} PX", settings.font_size_px.round() as i32),
        size_cx,
        l.size_dec.1 + (l.size_dec.3 - 20) / 2,
        20.0,
        0,
        None,
    );
    draw_step_cell(buf, l.size_inc, "+", font);

    let right_label_x = l.mid_x + PAD_X;
    draw_ui_text(buf, font, "WEIGHT", right_label_x, r2_label_y, 20.0, 0, None);
    draw_step_cell(buf, l.bold_dec, "-", font);
    let bold_cx = (l.bold_dec.0 + l.bold_dec.2 + l.bold_inc.0) / 2;
    draw_ui_text_centered(
        buf,
        font,
        &format!("{} / 5", settings.bold_level.min(5)),
        bold_cx,
        l.bold_dec.1 + 4,
        18.0,
        0,
        None,
    );
    // 5 crisp Bauhaus square blocks (■ □ □ □ □)
    let sq = 11;
    let sq_gap = 6;
    let total_sq_w = 5 * sq + 4 * sq_gap;
    let sq_start_x = bold_cx - total_sq_w / 2;
    let sq_y = l.bold_dec.1 + 33;
    for i in 0..5u8 {
        let sx = sq_start_x + (i as i32) * (sq + sq_gap);
        if i < settings.bold_level {
            fill_rect(buf, sx, sq_y, sq, sq, 0);
        } else {
            fill_rect(buf, sx, sq_y, sq, sq, 255);
            stroke_rect(buf, sx, sq_y, sq, sq, 2, 0);
        }
    }
    draw_step_cell(buf, l.bold_inc, "+", font);

    // --- Row 3: LEADING | MARGINS ---
    let r3_label_y = l.type_row_y[2] + (l.type_row_h[2] - 20) / 2;
    draw_ui_text(buf, font, "LEADING", PAD_X, r3_label_y, 20.0, 0, None);
    draw_step_cell(buf, l.lh_dec, "-", font);
    let lh_cx = (l.lh_dec.0 + l.lh_dec.2 + l.lh_inc.0) / 2;
    draw_ui_text_centered(
        buf,
        font,
        &format!("{:.2}", settings.line_height),
        lh_cx,
        l.lh_dec.1 + (l.lh_dec.3 - 20) / 2,
        20.0,
        0,
        None,
    );
    draw_step_cell(buf, l.lh_inc, "+", font);

    draw_ui_text(buf, font, "MARGINS", right_label_x, r3_label_y, 20.0, 0, None);
    let cur_margin = MarginPreset::from_margin_x(settings.margin_x);
    draw_segment_cell(
        buf,
        l.margin_narrow,
        "N",
        cur_margin == MarginPreset::Narrow,
        font,
    );
    draw_segment_cell(
        buf,
        l.margin_normal,
        "M",
        cur_margin == MarginPreset::Normal,
        font,
    );
    draw_segment_cell(
        buf,
        l.margin_wide,
        "W",
        cur_margin == MarginPreset::Wide,
        font,
    );

    // --- Row 4: JUSTIFY | HYPHEN ---
    let r4_label_y = l.type_row_y[3] + (l.type_row_h[3] - 20) / 2;
    draw_ui_text(buf, font, "JUSTIFY", PAD_X, r4_label_y, 20.0, 0, None);
    draw_bauhaus_toggle(
        buf,
        l.justify_toggle.0,
        l.justify_toggle.1,
        l.justify_toggle.2,
        l.justify_toggle.3,
        settings.justify,
        font,
    );

    draw_ui_text(buf, font, "HYPHEN", right_label_x, r4_label_y, 20.0, 0, None);
    draw_bauhaus_toggle(
        buf,
        l.hyphen_toggle.0,
        l.hyphen_toggle.1,
        l.hyphen_toggle.2,
        l.hyphen_toggle.3,
        settings.hyphenate,
        font,
    );
}

fn render_display_tab(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    l: &SheetLayout,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;

    // Horizontal 2px hairlines between rows
    for i in 0..2 {
        let hy = l.disp_row_y[i] + l.disp_row_h[i];
        draw_hline(buf, 0, hy, w, 2, 0);
    }

    // --- Row 1: BRIGHTNESS ---
    let b_val = settings.brightness.min(24);
    draw_ui_text(buf, font, "BRIGHTNESS", PAD_X, l.disp_row_y[0] + 22, 20.0, 0, None);
    draw_ui_text_right(
        buf,
        font,
        &format!("{:02} / 24", b_val),
        w - PAD_X,
        l.disp_row_y[0] + 22,
        20.0,
        0,
        None,
    );
    draw_bauhaus_slider(
        buf,
        l.brightness_slider.0,
        l.brightness_slider.1,
        l.brightness_slider.2,
        22,
        b_val,
        24,
    );

    // --- Row 2: WARMTH ---
    let w_val = settings.warmth.min(24);
    draw_ui_text(buf, font, "WARMTH", PAD_X, l.disp_row_y[1] + 22, 20.0, 0, None);
    draw_ui_text_right(
        buf,
        font,
        &format!("{:02} / 24", w_val),
        w - PAD_X,
        l.disp_row_y[1] + 22,
        20.0,
        0,
        None,
    );
    draw_bauhaus_slider(
        buf,
        l.warmth_slider.0,
        l.warmth_slider.1,
        l.warmth_slider.2,
        22,
        w_val,
        24,
    );

    // --- Row 3: DARK MODE | DISPLAY SLEEP COVER ---
    draw_vline(buf, l.mid_x, l.disp_row_y[2], h - l.disp_row_y[2], 2, 0);

    let (dx, dy, dw, dh) = l.dark_btn;
    if settings.dark_mode {
        fill_rect(buf, dx, dy, dw, dh, 0);
        draw_ui_text_centered(
            buf,
            font,
            "DARK MODE : ON",
            dx + dw / 2,
            dy + (dh - 20) / 2,
            20.0,
            255,
            Some(dw - 20),
        );
    } else {
        fill_rect(buf, dx, dy, dw, dh, 255);
        stroke_rect(buf, dx, dy, dw, dh, 2, 0);
        draw_ui_text_centered(
            buf,
            font,
            "DARK MODE : OFF",
            dx + dw / 2,
            dy + (dh - 20) / 2,
            20.0,
            0,
            Some(dw - 20),
        );
    }

    // Solid black primary action cell
    let (sx, sy, sw, sh) = l.sleep_cover_btn;
    fill_rect(buf, sx, sy, sw, sh, 0);
    draw_ui_text_centered(
        buf,
        font,
        "DISPLAY SLEEP COVER",
        sx + sw / 2,
        sy + (sh - 20) / 2,
        20.0,
        255,
        Some(sw - 20),
    );
}

fn draw_tab_cell(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - 21) / 2;
    if active {
        fill_rect(buf, x, y, w, h, 0);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 21.0, 255, Some(w - 16));
    } else {
        fill_rect(buf, x, y, w, h, 255);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 21.0, 0, Some(w - 16));
    }
}

fn draw_step_cell(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    fill_rect(buf, x, y, w, h, 255);
    stroke_rect(buf, x, y, w, h, 2, 0);
    draw_ui_text_centered(buf, font, label, x + w / 2, y + (h - 22) / 2, 23.0, 0, None);
}

fn draw_segment_cell(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    selected: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - 20) / 2;
    if selected {
        fill_rect(buf, x, y, w, h, 0);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 20.0, 255, Some(w - 8));
    } else {
        fill_rect(buf, x, y, w, h, 255);
        stroke_rect(buf, x, y, w, h, 2, 0);
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 20.0, 0, Some(w - 8));
    }
}

/// Hit-test a tap at `(x, y)` on the tabbed Bauhaus bottom-sheet.
pub fn hit_test(
    width: u32,
    height: u32,
    tab: SettingsTab,
    x: u32,
    y: u32,
) -> Option<SettingsAction> {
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
    if in_rect(l.tab_type, ix, iy) {
        return Some(SettingsAction::SwitchTab(SettingsTab::Type));
    }
    if in_rect(l.tab_display, ix, iy) {
        return Some(SettingsAction::SwitchTab(SettingsTab::Display));
    }

    match tab {
        SettingsTab::Type => {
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
        }
        SettingsTab::Display => {
            // Brightness slider (0..=24)
            let (bx, bcy, bw) = l.brightness_slider;
            if ix >= bx - 16 && ix <= bx + bw + 16 && (iy - bcy).abs() <= 32 {
                let frac = ((ix - bx) as f32 / (bw as f32)).clamp(0.0, 1.0);
                let level = (frac * 24.0).round() as u8;
                return Some(SettingsAction::SetBrightness(level));
            }

            // Warmth slider (0..=24)
            let (wx, wcy, ww) = l.warmth_slider;
            if ix >= wx - 16 && ix <= wx + ww + 16 && (iy - wcy).abs() <= 32 {
                let frac = ((ix - wx) as f32 / (ww as f32)).clamp(0.0, 1.0);
                let level = (frac * 24.0).round() as u8;
                return Some(SettingsAction::SetWarmth(level));
            }

            if in_rect(l.dark_btn, ix, iy) {
                return Some(SettingsAction::ToggleDarkMode);
            }
            if in_rect(l.sleep_cover_btn, ix, iy) {
                return Some(SettingsAction::TriggerSleepCover);
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

    #[test]
    fn tab_switching_and_rendering_smoke_test() {
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        let settings = ReaderSettings::default();
        render_settings_sheet(&mut buf, &settings, SettingsTab::Type, None);
        render_settings_sheet(&mut buf, &settings, SettingsTab::Display, None);

        let l = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT);
        let act_disp = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            SettingsTab::Type,
            (l.tab_display.0 + 20) as u32,
            (l.tab_display.1 + 20) as u32,
        );
        assert_eq!(act_disp, Some(SettingsAction::SwitchTab(SettingsTab::Display)));

        let act_type = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            SettingsTab::Display,
            (l.tab_type.0 + 20) as u32,
            (l.tab_type.1 + 20) as u32,
        );
        assert_eq!(act_type, Some(SettingsAction::SwitchTab(SettingsTab::Type)));

        let act_close = hit_test(
            DEFAULT_WIDTH,
            DEFAULT_HEIGHT,
            SettingsTab::Type,
            (l.close_btn.0 + 20) as u32,
            (l.close_btn.1 + 20) as u32,
        );
        assert_eq!(act_close, Some(SettingsAction::Close));
    }
}
