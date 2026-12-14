//! Modern Paper E-Ink Tabbed Bottom-Sheet (`Typography` & `Display`)
//! with top-rounded sheet geometry, drag handle pill, segmented pill tabs,
//! mist-gray stepper buttons, modern pill toggles, and circular-thumb sliders.

use crate::draw::{
    clamp_rect, draw_bauhaus_close_icon, draw_hline, draw_modern_toggle, draw_slider,
    draw_ui_text, draw_ui_text_centered, draw_ui_text_right, fill_rounded_rect,
    fill_top_rounded_rect, stroke_rounded_rect, stroke_top_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, ReaderSettings, Rect};

const SHEET_H: i32 = 604;
const SHEET_RADIUS: f32 = 28.0;
const PAD_X: i32 = 38;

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
    PrevUiFont,
    NextUiFont,
    SetShelfListView(bool),
    SetShelfGrid(u8),
    SetShelfListRows(u8),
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
    ToggleLandscape,
    ToggleWifi,
    ToggleUploadServer,
    ToggleBookPaperMode,
    ToggleSeriesStacks,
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
    brightness_slider: (i32, i32, i32),
    warmth_slider: (i32, i32, i32),
    paper_btn: (i32, i32, i32, i32),
    dark_btn: (i32, i32, i32, i32),
    rotate_btn: (i32, i32, i32, i32),
    wifi_btn: (i32, i32, i32, i32),
    sleep_cover_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32, supports_warmth: bool) -> SheetLayout {
    let w = width as i32;
    let h = height as i32;
    let sheet_h = if h < 1200 { 520 } else { SHEET_H };
    let top = (h - sheet_h).max(40);
    let mid_x = w / 2;

    // Header row: drag handle + FULL-WIDTH segmented pill tabs + circular close button
    let tab_y = top + 34;
    let tab_h = 60;
    let close_sz = 60;
    let close_btn = (w - PAD_X - close_sz, tab_y, close_sz, close_sz);

    let track_w = (close_btn.0 - 18 - PAD_X).max(320);
    let pad = 5;
    let half_w = (track_w - pad * 2) / 2;
    let tab_type = (PAD_X + pad, tab_y + pad, half_w, tab_h - pad * 2);
    let tab_display = (
        tab_type.0 + half_w,
        tab_y + pad,
        track_w - pad * 2 - half_w,
        tab_h - pad * 2,
    );

    let content_top = tab_y + tab_h + 22;
    let content_h = (h - content_top - 18).max(240);

    // --- Tab 1: Typography (4 airy rows, uniform 56px control height) ---
    let r_base = content_h / 4;
    let r3_h = content_h - 3 * r_base;
    let type_row_h = [r_base, r_base, r_base, r3_h];
    let type_row_y = [
        content_top,
        content_top + r_base,
        content_top + 2 * r_base,
        content_top + 3 * r_base,
    ];

    let ctrl_h = 56;
    // Row 1: Font (unified grouped pill spanning right side)
    let f_y = type_row_y[0] + (type_row_h[0] - ctrl_h) / 2;
    let font_step_w = 66;
    let font_ctrl_x = 200;
    let font_ctrl_w = (w - PAD_X - font_ctrl_x).max(280);
    let font_prev = (font_ctrl_x, f_y, font_step_w, ctrl_h);
    let font_next = (font_ctrl_x + font_ctrl_w - font_step_w, f_y, font_step_w, ctrl_h);

    // Row 2: Size | Weight (unified 240px grouped stepper pills)
    let r2_y = type_row_y[1] + (type_row_h[1] - ctrl_h) / 2;
    let step_w = 64;
    let group_w = 240;
    let left_right = mid_x - 28;
    let right_right = w - PAD_X;

    let size_dec = (left_right - group_w, r2_y, step_w, ctrl_h);
    let size_inc = (left_right - step_w, r2_y, step_w, ctrl_h);

    let bold_dec = (right_right - group_w, r2_y, step_w, ctrl_h);
    let bold_inc = (right_right - step_w, r2_y, step_w, ctrl_h);

    // Row 3: Spacing | Margins (matching 240px grouped pills!)
    let r3_y = type_row_y[2] + (type_row_h[2] - ctrl_h) / 2;
    let lh_dec = (left_right - group_w, r3_y, step_w, ctrl_h);
    let lh_inc = (left_right - step_w, r3_y, step_w, ctrl_h);

    let seg_w = group_w / 3; // 80px each -> exact 240px width matching every other control!
    let seg_x = right_right - group_w;
    let margin_narrow = (seg_x, r3_y, seg_w, ctrl_h);
    let margin_normal = (seg_x + seg_w, r3_y, seg_w, ctrl_h);
    let margin_wide = (seg_x + 2 * seg_w, r3_y, group_w - 2 * seg_w, ctrl_h);

    // Row 4: Justify | Hyphenation (proportional 86x46 pill switches)
    let tog_w = 88;
    let tog_h = 46;
    let r4_y = type_row_y[3] + (type_row_h[3] - tog_h) / 2;
    let justify_toggle = (left_right - tog_w, r4_y, tog_w, tog_h);
    let hyphen_toggle = (right_right - tog_w, r4_y, tog_w, tog_h);

    // --- Tab 2: Display (3 rows with warmth, 2 rows without warmth) ---
    let (disp_row_y, disp_row_h, brightness_slider, warmth_slider, act_row_idx) = if supports_warmth {
        let d_base = content_h / 3;
        let d2_h = content_h - 2 * d_base;
        let ry = [content_top, content_top + d_base, content_top + 2 * d_base];
        let rh = [d_base, d_base, d2_h];
        let slider_x = PAD_X;
        let slider_w = w - 2 * PAD_X;
        (
            ry,
            rh,
            (slider_x, ry[0] + d_base / 2 + 18, slider_w),
            (slider_x, ry[1] + d_base / 2 + 18, slider_w),
            2usize,
        )
    } else {
        let d0_h = content_h / 2;
        let d1_h = content_h - d0_h;
        let ry = [content_top, content_top + d0_h, content_top + d0_h];
        let rh = [d0_h, d1_h, d1_h];
        let slider_x = PAD_X;
        let slider_w = w - 2 * PAD_X;
        (
            ry,
            rh,
            (slider_x, ry[0] + d0_h / 2 + 16, slider_w),
            (slider_x, -1000, slider_w),
            1usize,
        )
    };

    let act_h = 66;
    let act_y = disp_row_y[act_row_idx] + (disp_row_h[act_row_idx] - act_h) / 2;
    let act_gap = 10;
    let act_total_w = w - 2 * PAD_X;
    let act_w = ((act_total_w - 4 * act_gap) / 5).max(96);
    let paper_btn = (PAD_X, act_y, act_w, act_h);
    let dark_btn = (paper_btn.0 + act_w + act_gap, act_y, act_w, act_h);
    let rotate_btn = (dark_btn.0 + act_w + act_gap, act_y, act_w, act_h);
    let wifi_btn = (rotate_btn.0 + act_w + act_gap, act_y, act_w, act_h);
    let sleep_x = wifi_btn.0 + act_w + act_gap;
    let sleep_cover_btn = (sleep_x, act_y, (w - PAD_X - sleep_x).max(act_w), act_h);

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
        paper_btn,
        dark_btn,
        rotate_btn,
        wifi_btn,
        sleep_cover_btn,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

#[derive(Debug, Clone, Copy)]
struct ShelfSettingsLayout {
    top: i32,
    stacks_btn: (i32, i32, i32, i32),
    close_btn: (i32, i32, i32, i32),
    font_prev: (i32, i32, i32, i32),
    font_next: (i32, i32, i32, i32),
    view_grid: (i32, i32, i32, i32),
    view_list: (i32, i32, i32, i32),
    grid_2x2: (i32, i32, i32, i32),
    grid_3x2: (i32, i32, i32, i32),
    grid_3x3: (i32, i32, i32, i32),
    row_y: [i32; 4],
    row_h: [i32; 4],
    brightness_slider: (i32, i32, i32),
    dark_btn: (i32, i32, i32, i32),
    rotate_btn: (i32, i32, i32, i32),
    wifi_btn: (i32, i32, i32, i32),
    upload_btn: (i32, i32, i32, i32),
    sleep_cover_btn: (i32, i32, i32, i32),
}

fn compute_shelf_settings_layout(width: u32, height: u32) -> ShelfSettingsLayout {
    let w = width as i32;
    let h = height as i32;
    let sheet_h = if h < 1200 { 492 } else { 564 };
    let top = (h - sheet_h).max(40);
    let mid_x = w / 2;

    let close_sz = 60;
    let close_btn = (w - PAD_X - close_sz, top + 30, close_sz, close_sz);
    let stacks_w = 186;
    let stacks_h = 52;
    let stacks_btn = (close_btn.0 - 16 - stacks_w, top + 34, stacks_w, stacks_h);

    let content_top = top + 108;
    let content_h = (h - content_top - 20).max(320);
    let r = content_h / 4;
    let r3 = content_h - 3 * r;
    let row_h = [r, r, r, r3];
    let row_y = [content_top, content_top + r, content_top + 2 * r, content_top + 3 * r];

    let ctrl_h = 56;
    // Row 0: Shelf Font
    let f_y = row_y[0] + (row_h[0] - ctrl_h) / 2;
    let font_step_w = 66;
    let font_ctrl_x = 220;
    let font_ctrl_w = (w - PAD_X - font_ctrl_x).max(280);
    let font_prev = (font_ctrl_x, f_y, font_step_w, ctrl_h);
    let font_next = (font_ctrl_x + font_ctrl_w - font_step_w, f_y, font_step_w, ctrl_h);

    // Row 1: View [Grid | List]   [2x2 | 3x2 | 4x3] or [6 | 8 | 10]
    let v_y = row_y[1] + (row_h[1] - ctrl_h) / 2;
    let right_right = w - PAD_X;
    let view_w = 240;
    let view_x = 220;
    let view_grid = (view_x, v_y, view_w / 2, ctrl_h);
    let view_list = (view_x + view_w / 2, v_y, view_w - view_w / 2, ctrl_h);

    let grid_w = 340;
    let grid_x = right_right - grid_w;
    let gw = grid_w / 3;
    let grid_2x2 = (grid_x, v_y, gw, ctrl_h);
    let grid_3x2 = (grid_x + gw, v_y, gw, ctrl_h);
    let grid_3x3 = (grid_x + 2 * gw, v_y, grid_w - 2 * gw, ctrl_h);

    // Row 2: Brightness
    let slider_x = PAD_X;
    let slider_w = w - 2 * PAD_X;
    let brightness_slider = (slider_x, row_y[2] + row_h[2] / 2 + 16, slider_w);

    // Row 3: Dark Mode | Portrait/Landscape | WiFi | Upload | Sleep Cover
    let act_h = 64;
    let act_y = row_y[3] + (row_h[3] - act_h) / 2 - 4;
    let act_gap = 10;
    let act_total_w = w - 2 * PAD_X;
    let act_w = ((act_total_w - 4 * act_gap) / 5).max(96);
    let dark_btn = (PAD_X, act_y, act_w, act_h);
    let rotate_btn = (dark_btn.0 + act_w + act_gap, act_y, act_w, act_h);
    let wifi_btn = (rotate_btn.0 + act_w + act_gap, act_y, act_w, act_h);
    let upload_btn = (wifi_btn.0 + act_w + act_gap, act_y, act_w, act_h);
    let sleep_x = upload_btn.0 + act_w + act_gap;
    let sleep_cover_btn = (sleep_x, act_y, (w - PAD_X - sleep_x).max(act_w), act_h);
    let _ = mid_x;

    ShelfSettingsLayout {
        top,
        stacks_btn,
        close_btn,
        font_prev,
        font_next,
        view_grid,
        view_list,
        grid_2x2,
        grid_3x2,
        grid_3x3,
        row_y,
        row_h,
        brightness_slider,
        dark_btn,
        rotate_btn,
        wifi_btn,
        upload_btn,
        sleep_cover_btn,
    }
}

/// Render a focused Shelf Settings sheet (Shelf Font + View/Grid + Brightness + Dark Mode + WiFi + Upload + Sleep Cover).
pub fn render_shelf_settings_sheet(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    ui_font_label: &str,
    wifi_enabled: bool,
    upload_addr: Option<&str>,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let l = compute_shelf_settings_layout(buf.width, buf.height);

    fill_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 255);
    stroke_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 2.0, 170);

    let handle_w = 76;
    fill_rounded_rect(buf, ((w - handle_w) / 2) as f32, (l.top + 13) as f32, handle_w as f32, 6.0, 3.0, 205);

    draw_ui_text(buf, font, "Settings", PAD_X, l.top + 44, 28.0, 14, None);

    draw_action_pill(
        buf,
        l.stacks_btn,
        if settings.shelf_stack_series { "Stacks: On" } else { "Stacks: Off" },
        settings.shelf_stack_series,
        font,
    );

    let (cx, cy, cw, ch) = l.close_btn;
    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, (ch as f32) * 0.5, 238);
    stroke_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, (ch as f32) * 0.5, 1.5, 184);
    draw_bauhaus_close_icon(buf, (cx + cw / 2) as f32, (cy + ch / 2) as f32, 11.0, 2.6, 28);

    draw_hline(buf, PAD_X, l.row_y[0] - 4, w - 2 * PAD_X, 1, 228);
    draw_hline(buf, PAD_X, l.row_y[1], w - 2 * PAD_X, 1, 232);
    draw_hline(buf, PAD_X, l.row_y[2], w - 2 * PAD_X, 1, 232);
    draw_hline(buf, PAD_X, l.row_y[3], w - 2 * PAD_X, 1, 232);

    // Row 0: Shelf / UI Font
    let r0_label_y = l.row_y[0] + (l.row_h[0] - 24) / 2;
    draw_ui_text(buf, font, "Shelf Font", PAD_X, r0_label_y, 24.0, 20, None);
    draw_grouped_stepper(buf, l.font_prev, l.font_next, "<", ">", ui_font_label, font);

    // Row 1: View [Grid | List]  |  Grid [2x2 | 3x2 | 3x3]
    let r1_label_y = l.row_y[1] + (l.row_h[1] - 24) / 2;
    draw_ui_text(buf, font, "View", PAD_X, r1_label_y, 24.0, 20, None);
    let vx = l.view_grid.0;
    let vy = l.view_grid.1;
    let vw = l.view_list.0 + l.view_list.2 - vx;
    let vh = l.view_grid.3;
    fill_rounded_rect(buf, vx as f32, vy as f32, vw as f32, vh as f32, 14.0, 238);
    stroke_rounded_rect(buf, vx as f32, vy as f32, vw as f32, vh as f32, 14.0, 1.5, 184);
    draw_segment_pill(buf, l.view_grid, "Grid", !settings.shelf_list_view, font);
    draw_segment_pill(buf, l.view_list, "List", settings.shelf_list_view, font);

    // Contextual right-hand control (no duplicate "Grid"/"Rows" label next to View)
    let gx = l.grid_2x2.0;
    let gy = l.grid_2x2.1;
    let gw = l.grid_3x3.0 + l.grid_3x3.2 - gx;
    let gh = l.grid_2x2.3;
    fill_rounded_rect(buf, gx as f32, gy as f32, gw as f32, gh as f32, 14.0, 238);
    stroke_rounded_rect(buf, gx as f32, gy as f32, gw as f32, gh as f32, 14.0, 1.5, 184);
    if settings.shelf_list_view {
        draw_segment_pill(buf, l.grid_2x2, "6", settings.shelf_list_rows == 6, font);
        draw_segment_pill(
            buf,
            l.grid_3x2,
            "8",
            settings.shelf_list_rows != 6 && settings.shelf_list_rows != 10,
            font,
        );
        draw_segment_pill(buf, l.grid_3x3, "10", settings.shelf_list_rows == 10, font);
    } else {
        draw_segment_pill(buf, l.grid_2x2, "2×2", settings.shelf_grid == 4, font);
        draw_segment_pill(
            buf,
            l.grid_3x2,
            "3×2",
            settings.shelf_grid != 4 && settings.shelf_grid != 9 && settings.shelf_grid != 12,
            font,
        );
        draw_segment_pill(
            buf,
            l.grid_3x3,
            "4×3",
            settings.shelf_grid == 9 || settings.shelf_grid == 12,
            font,
        );
    }

    // Row 2: Brightness
    let b_val = settings.brightness.min(24);
    let b_label_y = l.brightness_slider.1 - 52;
    draw_ui_text(buf, font, "Brightness", PAD_X, b_label_y, 24.0, 20, None);
    draw_ui_text_right(buf, font, &format!("{} / 24", b_val), w - PAD_X, b_label_y, 22.0, 90, None);
    draw_slider(buf, l.brightness_slider.0, l.brightness_slider.1, l.brightness_slider.2, b_val, 24);

    // Row 3: Dark Mode | Portrait/Landscape | WiFi | Upload | Sleep Cover
    draw_action_pill(
        buf,
        l.dark_btn,
        if settings.dark_mode { "Dark: On" } else { "Dark: Off" },
        settings.dark_mode,
        font,
    );
    draw_action_pill(
        buf,
        l.rotate_btn,
        if settings.landscape { "Landscape" } else { "Portrait" },
        settings.landscape,
        font,
    );
    draw_action_pill(
        buf,
        l.wifi_btn,
        if wifi_enabled { "WiFi: On" } else { "WiFi: Off" },
        wifi_enabled,
        font,
    );
    draw_action_pill(
        buf,
        l.upload_btn,
        if upload_addr.is_some() { "Upload: On" } else { "Upload" },
        upload_addr.is_some(),
        font,
    );
    draw_action_pill(buf, l.sleep_cover_btn, "Sleep", true, font);

    if let Some(addr) = upload_addr {
        let info_y = l.dark_btn.1 + l.dark_btn.3 + 6;
        let info = format!("Upload server: {addr}");
        draw_ui_text_centered(buf, font, &info, w / 2, info_y, 17.0, 80, Some(w - 2 * PAD_X));
    }
}

fn shelf_settings_hit_test_with_rect(
    width: u32,
    height: u32,
    is_list_view: bool,
    x: u32,
    y: u32,
) -> Option<(SettingsAction, Option<Rect>)> {
    let l = compute_shelf_settings_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.top {
        return Some((SettingsAction::Close, None));
    }
    if in_rect(l.stacks_btn, ix, iy) {
        return Some((
            SettingsAction::ToggleSeriesStacks,
            clamp_rect(l.stacks_btn, width, height),
        ));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((
            SettingsAction::Close,
            clamp_rect(l.close_btn, width, height),
        ));
    }
    if in_rect(l.font_prev, ix, iy) {
        return Some((
            SettingsAction::PrevUiFont,
            clamp_rect(l.font_prev, width, height),
        ));
    }
    if in_rect(l.font_next, ix, iy) {
        return Some((
            SettingsAction::NextUiFont,
            clamp_rect(l.font_next, width, height),
        ));
    }
    if in_rect(l.view_grid, ix, iy) {
        return Some((
            SettingsAction::SetShelfListView(false),
            clamp_rect(l.view_grid, width, height),
        ));
    }
    if in_rect(l.view_list, ix, iy) {
        return Some((
            SettingsAction::SetShelfListView(true),
            clamp_rect(l.view_list, width, height),
        ));
    }
    if in_rect(l.grid_2x2, ix, iy) {
        let act = if is_list_view {
            SettingsAction::SetShelfListRows(6)
        } else {
            SettingsAction::SetShelfGrid(4)
        };
        return Some((act, clamp_rect(l.grid_2x2, width, height)));
    }
    if in_rect(l.grid_3x2, ix, iy) {
        let act = if is_list_view {
            SettingsAction::SetShelfListRows(8)
        } else {
            SettingsAction::SetShelfGrid(6)
        };
        return Some((act, clamp_rect(l.grid_3x2, width, height)));
    }
    if in_rect(l.grid_3x3, ix, iy) {
        let act = if is_list_view {
            SettingsAction::SetShelfListRows(10)
        } else {
            SettingsAction::SetShelfGrid(12)
        };
        return Some((act, clamp_rect(l.grid_3x3, width, height)));
    }
    let (bx, bcy, bw) = l.brightness_slider;
    if ix >= bx - 20 && ix <= bx + bw + 20 && (iy - bcy).abs() <= 44 {
        let frac = ((ix - bx) as f32 / (bw as f32)).clamp(0.0, 1.0);
        return Some((
            SettingsAction::SetBrightness((frac * 24.0).round() as u8),
            clamp_rect((bx, bcy - 20, bw, 40), width, height),
        ));
    }
    if in_rect(l.dark_btn, ix, iy) {
        return Some((
            SettingsAction::ToggleDarkMode,
            clamp_rect(l.dark_btn, width, height),
        ));
    }
    if in_rect(l.rotate_btn, ix, iy) {
        return Some((
            SettingsAction::ToggleLandscape,
            clamp_rect(l.rotate_btn, width, height),
        ));
    }
    if in_rect(l.wifi_btn, ix, iy) {
        return Some((
            SettingsAction::ToggleWifi,
            clamp_rect(l.wifi_btn, width, height),
        ));
    }
    if in_rect(l.upload_btn, ix, iy) {
        return Some((
            SettingsAction::ToggleUploadServer,
            clamp_rect(l.upload_btn, width, height),
        ));
    }
    if in_rect(l.sleep_cover_btn, ix, iy) {
        return Some((
            SettingsAction::TriggerSleepCover,
            clamp_rect(l.sleep_cover_btn, width, height),
        ));
    }
    None
}

/// Hit-test a tap on the focused Shelf Settings sheet.
pub fn shelf_settings_hit_test(
    width: u32,
    height: u32,
    is_list_view: bool,
    x: u32,
    y: u32,
) -> Option<SettingsAction> {
    shelf_settings_hit_test_with_rect(width, height, is_list_view, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped widget on the Shelf Settings sheet.
pub fn shelf_settings_hit_rect(
    width: u32,
    height: u32,
    is_list_view: bool,
    x: u32,
    y: u32,
) -> Option<Rect> {
    shelf_settings_hit_test_with_rect(width, height, is_list_view, x, y).and_then(|(_, r)| r)
}

/// Render the modern top-rounded Settings bottom-sheet (`Typography` or `Display`).
pub fn render_settings_sheet(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    tab: SettingsTab,
    supports_warmth: bool,
    font: Option<&UiFont>,
) {
    render_settings_sheet_ex(buf, settings, tab, supports_warmth, false, false, font);
}

/// Extended Settings bottom-sheet renderer that also reflects live `is_landscape` and `wifi_enabled` states.
pub fn render_settings_sheet_ex(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    tab: SettingsTab,
    supports_warmth: bool,
    is_landscape: bool,
    wifi_enabled: bool,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let l = compute_layout(buf.width, buf.height, supports_warmth);

    // Top-rounded floating white sheet + crisp subtle border
    fill_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 255);
    stroke_top_rounded_rect(buf, 0.0, l.top as f32, w as f32, (h - l.top) as f32, SHEET_RADIUS, 2.0, 170);

    // Centered drag handle pill
    let handle_w = 76;
    fill_rounded_rect(
        buf,
        ((w - handle_w) / 2) as f32,
        (l.top + 13) as f32,
        handle_w as f32,
        6.0,
        3.0,
        205,
    );

    // Architectural underlined tabs (matching Contents & Bookmarks sheet)
    draw_editorial_tab(buf, l.tab_type, "Typography", tab == SettingsTab::Type, font);
    draw_editorial_tab(buf, l.tab_display, "Display", tab == SettingsTab::Display, font);

    // Refined rounded-square close button
    let (cx, cy, cw, ch) = l.close_btn;
    fill_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 12.0, 242);
    stroke_rounded_rect(buf, cx as f32, cy as f32, cw as f32, ch as f32, 12.0, 1.2, 196);
    draw_bauhaus_close_icon(
        buf,
        (cx + cw / 2) as f32,
        (cy + ch / 2) as f32,
        10.0,
        2.4,
        24,
    );

    // Subtle whisper divider below header
    draw_hline(buf, PAD_X, l.content_top - 4, w - 2 * PAD_X, 1, 218);

    match tab {
        SettingsTab::Type => render_type_tab(buf, settings, &l, font),
        SettingsTab::Display => {
            render_display_tab(buf, settings, &l, supports_warmth, is_landscape, wifi_enabled, font)
        }
    }
}

fn render_type_tab(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    l: &SheetLayout,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let right_label_x = l.mid_x + 28;

    // Subtle horizontal hairlines between rows (no heavy black grid!)
    for i in 0..3 {
        let hy = l.type_row_y[i] + l.type_row_h[i];
        draw_hline(buf, PAD_X, hy, w - 2 * PAD_X, 1, 232);
    }

    // --- Row 1: Font (unified grouped capsule) ---
    let r1_label_y = l.type_row_y[0] + (l.type_row_h[0] - 24) / 2;
    draw_ui_text(buf, font, "Font", PAD_X, r1_label_y, 24.0, 20, None);
    draw_grouped_stepper(
        buf,
        l.font_prev,
        l.font_next,
        "‹",
        "›",
        &settings.font_family,
        font,
    );

    // --- Row 2: Size | Weight (unified architectural steppers) ---
    let r2_label_y = l.type_row_y[1] + (l.type_row_h[1] - 24) / 2;
    draw_ui_text(buf, font, "Size", PAD_X, r2_label_y, 24.0, 20, None);
    draw_grouped_stepper(
        buf,
        l.size_dec,
        l.size_inc,
        "−",
        "+",
        &format!("{} pt", settings.font_size_px.round() as i32),
        font,
    );

    draw_ui_text(buf, font, "Weight", right_label_x, r2_label_y, 24.0, 20, None);
    draw_grouped_stepper(
        buf,
        l.bold_dec,
        l.bold_inc,
        "−",
        "+",
        &format!("{}/5", settings.bold_level.min(5)),
        font,
    );

    // --- Row 3: Spacing | Margins ---
    let r3_label_y = l.type_row_y[2] + (l.type_row_h[2] - 24) / 2;
    draw_ui_text(buf, font, "Spacing", PAD_X, r3_label_y, 24.0, 20, None);
    draw_grouped_stepper(
        buf,
        l.lh_dec,
        l.lh_inc,
        "−",
        "+",
        &format!("{:.2}×", settings.line_height),
        font,
    );

    draw_ui_text(buf, font, "Margins", right_label_x, r3_label_y, 24.0, 20, None);
    let preset = MarginPreset::from_margin_x(settings.margin_x);
    let track_x = l.margin_narrow.0;
    let track_y = l.margin_narrow.1;
    let track_w = l.margin_wide.0 + l.margin_wide.2 - track_x;
    let track_h = l.margin_narrow.3;
    fill_rounded_rect(buf, track_x as f32, track_y as f32, track_w as f32, track_h as f32, 10.0, 242);
    stroke_rounded_rect(buf, track_x as f32, track_y as f32, track_w as f32, track_h as f32, 10.0, 1.2, 192);
    draw_segment_pill(buf, l.margin_narrow, "S", preset == MarginPreset::Narrow, font);
    draw_segment_pill(buf, l.margin_normal, "M", preset == MarginPreset::Normal, font);
    draw_segment_pill(buf, l.margin_wide, "L", preset == MarginPreset::Wide, font);

    // --- Row 4: Justify | Hyphenation ---
    let r4_label_y = l.type_row_y[3] + (l.type_row_h[3] - 24) / 2;
    draw_ui_text(buf, font, "Justify", PAD_X, r4_label_y, 24.0, 24, None);
    draw_modern_toggle(
        buf,
        l.justify_toggle.0,
        l.justify_toggle.1,
        l.justify_toggle.2,
        l.justify_toggle.3,
        settings.justify,
    );

    draw_ui_text(buf, font, "Hyphenate", right_label_x, r4_label_y, 24.0, 24, None);
    draw_modern_toggle(
        buf,
        l.hyphen_toggle.0,
        l.hyphen_toggle.1,
        l.hyphen_toggle.2,
        l.hyphen_toggle.3,
        settings.hyphenate,
    );
}

fn render_display_tab(
    buf: &mut GrayBuffer,
    settings: &ReaderSettings,
    l: &SheetLayout,
    supports_warmth: bool,
    is_landscape: bool,
    wifi_enabled: bool,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;

    let sep_count = if supports_warmth { 2 } else { 1 };
    for i in 0..sep_count {
        let hy = l.disp_row_y[i] + l.disp_row_h[i];
        draw_hline(buf, PAD_X, hy, w - 2 * PAD_X, 1, 232);
    }

    // --- Brightness Slider ---
    let b_val = settings.brightness.min(24);
    let b_label_y = l.brightness_slider.1 - 56;
    draw_ui_text(buf, font, "Brightness", PAD_X, b_label_y, 25.0, 20, None);
    draw_ui_text_right(
        buf,
        font,
        &format!("{} / 24", b_val),
        w - PAD_X,
        b_label_y,
        23.0,
        90,
        None,
    );
    draw_slider(
        buf,
        l.brightness_slider.0,
        l.brightness_slider.1,
        l.brightness_slider.2,
        b_val,
        24,
    );

    // --- Warmth Slider (hidden on Kindles without warm LEDs) ---
    if supports_warmth {
        let w_val = settings.warmth.min(24);
        let w_label_y = l.warmth_slider.1 - 56;
        draw_ui_text(buf, font, "Warmth", PAD_X, w_label_y, 25.0, 20, None);
        draw_ui_text_right(
            buf,
            font,
            &format!("{} / 24", w_val),
            w - PAD_X,
            w_label_y,
            23.0,
            90,
            None,
        );
        draw_slider(
            buf,
            l.warmth_slider.0,
            l.warmth_slider.1,
            l.warmth_slider.2,
            w_val,
            24,
        );
    }

    // --- Bottom Actions: Paper/Classic | Dark Mode | Rotate | WiFi | Sleep ---
    draw_action_pill(
        buf,
        l.paper_btn,
        if settings.book_paper_mode { "Paper" } else { "Classic" },
        settings.book_paper_mode,
        font,
    );
    draw_action_pill(
        buf,
        l.dark_btn,
        if settings.dark_mode { "Dark: On" } else { "Dark: Off" },
        settings.dark_mode,
        font,
    );
    draw_action_pill(
        buf,
        l.rotate_btn,
        if is_landscape { "Landscape" } else { "Portrait" },
        is_landscape,
        font,
    );
    draw_action_pill(
        buf,
        l.wifi_btn,
        if wifi_enabled { "WiFi: On" } else { "WiFi: Off" },
        wifi_enabled,
        font,
    );
    draw_command_button(buf, l.sleep_cover_btn, "Sleep", font);
}

fn draw_command_button(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let r = 10.0;
    fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 255);
    stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 2.0, 22);
    crate::draw::draw_ui_text_centered_bold(
        buf,
        font,
        label,
        x + w / 2,
        y + (h - 21) / 2,
        21.0,
        18,
        Some(w - 18),
    );
}

fn draw_action_pill(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let r = 10.0;
    if active {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 18);
        draw_ui_text_centered(
            buf,
            font,
            label,
            x + w / 2,
            y + (h - 21) / 2,
            21.0,
            255,
            Some(w - 18),
        );
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 242);
        stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, r, 1.2, 192);
        draw_ui_text_centered(
            buf,
            font,
            label,
            x + w / 2,
            y + (h - 21) / 2,
            21.0,
            24,
            Some(w - 18),
        );
    }
}

fn draw_editorial_tab(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - 24) / 2;
    if active {
        crate::draw::draw_ui_text_centered_bold(buf, font, label, x + w / 2, ty, 24.0, 16, Some(w - 16));
        let tw = crate::draw::measure_ui_text_bold(font, label, 24.0).min(w - 16);
        crate::draw::fill_rect(buf, x + (w - tw) / 2, y + h - 2, tw, 3, 18);
    } else {
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, 24.0, 108, Some(w - 16));
    }
}

fn draw_grouped_stepper(
    buf: &mut GrayBuffer,
    left_rect: (i32, i32, i32, i32),
    right_rect: (i32, i32, i32, i32),
    left_label: &str,
    right_label: &str,
    value: &str,
    font: Option<&UiFont>,
) {
    let gx = left_rect.0;
    let gy = left_rect.1;
    let gw = (right_rect.0 + right_rect.2) - gx;
    let gh = left_rect.3;
    fill_rounded_rect(buf, gx as f32, gy as f32, gw as f32, gh as f32, 10.0, 242);
    stroke_rounded_rect(buf, gx as f32, gy as f32, gw as f32, gh as f32, 10.0, 1.2, 192);

    // Subtle inner vertical separators
    crate::draw::draw_vline(buf, left_rect.0 + left_rect.2, gy + 10, gh - 20, 1, 198);
    crate::draw::draw_vline(buf, right_rect.0, gy + 10, gh - 20, 1, 198);

    draw_ui_text_centered(
        buf,
        font,
        left_label,
        left_rect.0 + left_rect.2 / 2,
        gy + (gh - 25) / 2,
        26.0,
        18,
        None,
    );
    draw_ui_text_centered(
        buf,
        font,
        right_label,
        right_rect.0 + right_rect.2 / 2,
        gy + (gh - 25) / 2,
        26.0,
        18,
        None,
    );

    let mid_left = left_rect.0 + left_rect.2 + 8;
    let mid_w = (right_rect.0 - 8 - mid_left).max(40);
    draw_ui_text_centered(
        buf,
        font,
        value,
        mid_left + mid_w / 2,
        gy + (gh - 22) / 2,
        22.0,
        18,
        Some(mid_w),
    );
}

fn draw_segment_pill(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    selected: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    if selected {
        fill_rounded_rect(
            buf,
            (x + 4) as f32,
            (y + 4) as f32,
            (w - 8) as f32,
            (h - 8) as f32,
            7.0,
            18,
        );
        draw_ui_text_centered(buf, font, label, x + w / 2, y + (h - 22) / 2, 22.0, 255, None);
    } else {
        draw_ui_text_centered(buf, font, label, x + w / 2, y + (h - 22) / 2, 22.0, 65, None);
    }
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    tab: SettingsTab,
    supports_warmth: bool,
    x: u32,
    y: u32,
) -> Option<(SettingsAction, Option<Rect>)> {
    let l = compute_layout(width, height, supports_warmth);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.top {
        return Some((SettingsAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((
            SettingsAction::Close,
            clamp_rect(l.close_btn, width, height),
        ));
    }
    if in_rect(l.tab_type, ix, iy) {
        return Some((
            SettingsAction::SwitchTab(SettingsTab::Type),
            clamp_rect(l.tab_type, width, height),
        ));
    }
    if in_rect(l.tab_display, ix, iy) {
        return Some((
            SettingsAction::SwitchTab(SettingsTab::Display),
            clamp_rect(l.tab_display, width, height),
        ));
    }

    match tab {
        SettingsTab::Type => {
            if in_rect(l.font_prev, ix, iy) {
                return Some((
                    SettingsAction::PrevFont,
                    clamp_rect(l.font_prev, width, height),
                ));
            }
            if in_rect(l.font_next, ix, iy) {
                return Some((
                    SettingsAction::NextFont,
                    clamp_rect(l.font_next, width, height),
                ));
            }
            if in_rect(l.size_dec, ix, iy) {
                return Some((
                    SettingsAction::DecreaseFontSize,
                    clamp_rect(l.size_dec, width, height),
                ));
            }
            if in_rect(l.size_inc, ix, iy) {
                return Some((
                    SettingsAction::IncreaseFontSize,
                    clamp_rect(l.size_inc, width, height),
                ));
            }
            if in_rect(l.bold_dec, ix, iy) {
                return Some((
                    SettingsAction::DecreaseBold,
                    clamp_rect(l.bold_dec, width, height),
                ));
            }
            if in_rect(l.bold_inc, ix, iy) {
                return Some((
                    SettingsAction::IncreaseBold,
                    clamp_rect(l.bold_inc, width, height),
                ));
            }
            if in_rect(l.lh_dec, ix, iy) {
                return Some((
                    SettingsAction::DecreaseLineHeight,
                    clamp_rect(l.lh_dec, width, height),
                ));
            }
            if in_rect(l.lh_inc, ix, iy) {
                return Some((
                    SettingsAction::IncreaseLineHeight,
                    clamp_rect(l.lh_inc, width, height),
                ));
            }
            if in_rect(l.margin_narrow, ix, iy) {
                return Some((
                    SettingsAction::SetMargins(MarginPreset::Narrow),
                    clamp_rect(l.margin_narrow, width, height),
                ));
            }
            if in_rect(l.margin_normal, ix, iy) {
                return Some((
                    SettingsAction::SetMargins(MarginPreset::Normal),
                    clamp_rect(l.margin_normal, width, height),
                ));
            }
            if in_rect(l.margin_wide, ix, iy) {
                return Some((
                    SettingsAction::SetMargins(MarginPreset::Wide),
                    clamp_rect(l.margin_wide, width, height),
                ));
            }
            if in_rect(l.justify_toggle, ix, iy) {
                return Some((
                    SettingsAction::ToggleJustify,
                    clamp_rect(l.justify_toggle, width, height),
                ));
            }
            if in_rect(l.hyphen_toggle, ix, iy) {
                return Some((
                    SettingsAction::ToggleHyphenate,
                    clamp_rect(l.hyphen_toggle, width, height),
                ));
            }
        }
        SettingsTab::Display => {
            let (bx, bcy, bw) = l.brightness_slider;
            if ix >= bx - 20 && ix <= bx + bw + 20 && (iy - bcy).abs() <= 44 {
                let frac = ((ix - bx) as f32 / (bw as f32)).clamp(0.0, 1.0);
                let level = (frac * 24.0).round() as u8;
                return Some((
                    SettingsAction::SetBrightness(level),
                    clamp_rect((bx, bcy - 20, bw, 40), width, height),
                ));
            }

            if supports_warmth {
                let (wx, wcy, ww) = l.warmth_slider;
                if ix >= wx - 20 && ix <= wx + ww + 20 && (iy - wcy).abs() <= 44 {
                    let frac = ((ix - wx) as f32 / (ww as f32)).clamp(0.0, 1.0);
                    let level = (frac * 24.0).round() as u8;
                    return Some((
                        SettingsAction::SetWarmth(level),
                        clamp_rect((wx, wcy - 20, ww, 40), width, height),
                    ));
                }
            }

            if in_rect(l.paper_btn, ix, iy) {
                return Some((
                    SettingsAction::ToggleBookPaperMode,
                    clamp_rect(l.paper_btn, width, height),
                ));
            }
            if in_rect(l.dark_btn, ix, iy) {
                return Some((
                    SettingsAction::ToggleDarkMode,
                    clamp_rect(l.dark_btn, width, height),
                ));
            }
            if in_rect(l.rotate_btn, ix, iy) {
                return Some((
                    SettingsAction::ToggleLandscape,
                    clamp_rect(l.rotate_btn, width, height),
                ));
            }
            if in_rect(l.wifi_btn, ix, iy) {
                return Some((
                    SettingsAction::ToggleWifi,
                    clamp_rect(l.wifi_btn, width, height),
                ));
            }
            if in_rect(l.sleep_cover_btn, ix, iy) {
                return Some((
                    SettingsAction::TriggerSleepCover,
                    clamp_rect(l.sleep_cover_btn, width, height),
                ));
            }
        }
    }

    None
}

/// Hit-test a tap at `(x, y)` on the modern Settings bottom-sheet.
pub fn hit_test(
    width: u32,
    height: u32,
    tab: SettingsTab,
    supports_warmth: bool,
    x: u32,
    y: u32,
) -> Option<SettingsAction> {
    hit_test_with_rect(width, height, tab, supports_warmth, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped widget on the Settings bottom-sheet.
pub fn hit_rect(
    width: u32,
    height: u32,
    tab: SettingsTab,
    supports_warmth: bool,
    x: u32,
    y: u32,
) -> Option<Rect> {
    hit_test_with_rect(width, height, tab, supports_warmth, x, y).and_then(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use inkwell_core::{DEFAULT_HEIGHT, DEFAULT_WIDTH};

    #[test]
    fn display_and_shelf_settings_new_toggles_hit_test() {
        let settings = ReaderSettings::default();
        let mut buf = GrayBuffer::new(DEFAULT_WIDTH, DEFAULT_HEIGHT, 255);
        render_settings_sheet_ex(&mut buf, &settings, SettingsTab::Display, true, true, true, None);

        let l = compute_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT, true);
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                SettingsTab::Display,
                true,
                (l.paper_btn.0 + l.paper_btn.2 / 2) as u32,
                (l.paper_btn.1 + l.paper_btn.3 / 2) as u32,
            ),
            Some(SettingsAction::ToggleBookPaperMode)
        );
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                SettingsTab::Display,
                true,
                (l.rotate_btn.0 + l.rotate_btn.2 / 2) as u32,
                (l.rotate_btn.1 + l.rotate_btn.3 / 2) as u32,
            ),
            Some(SettingsAction::ToggleLandscape)
        );
        assert_eq!(
            hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                SettingsTab::Display,
                true,
                (l.wifi_btn.0 + l.wifi_btn.2 / 2) as u32,
                (l.wifi_btn.1 + l.wifi_btn.3 / 2) as u32,
            ),
            Some(SettingsAction::ToggleWifi)
        );

        render_shelf_settings_sheet(
            &mut buf,
            &settings,
            "Auto",
            true,
            Some("http://192.168.1.42:8080"),
            None,
        );
        let sl = compute_shelf_settings_layout(DEFAULT_WIDTH, DEFAULT_HEIGHT);
        assert_eq!(
            shelf_settings_hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                false,
                (sl.stacks_btn.0 + sl.stacks_btn.2 / 2) as u32,
                (sl.stacks_btn.1 + sl.stacks_btn.3 / 2) as u32,
            ),
            Some(SettingsAction::ToggleSeriesStacks)
        );
        assert_eq!(
            shelf_settings_hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                false,
                (sl.wifi_btn.0 + sl.wifi_btn.2 / 2) as u32,
                (sl.wifi_btn.1 + sl.wifi_btn.3 / 2) as u32,
            ),
            Some(SettingsAction::ToggleWifi)
        );
        assert_eq!(
            shelf_settings_hit_test(
                DEFAULT_WIDTH,
                DEFAULT_HEIGHT,
                false,
                (sl.upload_btn.0 + sl.upload_btn.2 / 2) as u32,
                (sl.upload_btn.1 + sl.upload_btn.3 / 2) as u32,
            ),
            Some(SettingsAction::ToggleUploadServer)
        );
    }
}
