//! Modern Paper E-Ink interactive Wi-Fi Networks modal sheet.

use crate::draw::{
    clamp_rect, draw_hline, draw_ui_text, draw_ui_text_bold, draw_ui_text_centered, fill_circle,
    fill_rounded_rect, stroke_rounded_rect, UiFont,
};
use inkwell_core::{GrayBuffer, Rect};

pub const WIFI_ROWS_PER_PAGE: usize = 6;

const MARGIN_X: i32 = 40;
const HEADER_H: i32 = 104;
const STATUS_H: i32 = 68;
const FOOTER_H: i32 = 100;

/// UI-level representation of a Wi-Fi network row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WifiRow {
    pub ssid: String,
    pub signal: i32,
    pub secured: bool,
    pub connected: bool,
    pub saved: bool,
}

/// Interactive actions emitted by the Wi-Fi Networks modal sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WifiSheetAction {
    TogglePower,
    Rescan,
    SelectNetwork(usize),
    PrevPage,
    NextPage,
    Close,
}

#[derive(Debug, Clone, Copy)]
struct WifiLayout {
    sheet_top: i32,
    power_btn: (i32, i32, i32, i32),
    rescan_btn: (i32, i32, i32, i32),
    close_btn: (i32, i32, i32, i32),
    status_rect: (i32, i32, i32, i32),
    list_top: i32,
    row_h: i32,
    prev_btn: (i32, i32, i32, i32),
    next_btn: (i32, i32, i32, i32),
}

fn compute_layout(width: u32, height: u32) -> WifiLayout {
    let w = width as i32;
    let h = height as i32;
    let sheet_top = if height < 1200 { 44 } else { 96 };

    let btn_h = 62;
    let btn_y = sheet_top + 32;
    let close_sz = btn_h;
    let close_btn = (w - MARGIN_X - close_sz, btn_y, close_sz, close_sz);

    let rescan_w = 166;
    let rescan_btn = (close_btn.0 - 14 - rescan_w, btn_y, rescan_w, btn_h);

    let power_w = 196;
    let power_btn = (rescan_btn.0 - 14 - power_w, btn_y, power_w, btn_h);

    let status_rect = (
        MARGIN_X,
        sheet_top + HEADER_H + 4,
        w - 2 * MARGIN_X,
        54,
    );

    let list_top = sheet_top + HEADER_H + STATUS_H + 8;
    let list_h = (h - FOOTER_H - list_top - 8).max(300);
    let row_h = (list_h / WIFI_ROWS_PER_PAGE as i32).clamp(84, 148);

    let nav_w = 164;
    let nav_h = 62;
    let nav_y = h - FOOTER_H + (FOOTER_H - nav_h) / 2;
    let prev_btn = (MARGIN_X, nav_y, nav_w, nav_h);
    let next_btn = (w - MARGIN_X - nav_w, nav_y, nav_w, nav_h);

    WifiLayout {
        sheet_top,
        power_btn,
        rescan_btn,
        close_btn,
        status_rect,
        list_top,
        row_h,
        prev_btn,
        next_btn,
    }
}

#[inline]
fn in_rect(rect: (i32, i32, i32, i32), x: i32, y: i32) -> bool {
    x >= rect.0 && x < rect.0 + rect.2 && y >= rect.1 && y < rect.1 + rect.3
}

/// Map RSSI in dBm (`-90..-45`) to 0..=3 signal-strength bars.
fn signal_bars(rssi: i32) -> usize {
    if rssi >= -58 {
        3
    } else if rssi >= -74 {
        2
    } else if rssi > -90 {
        1
    } else {
        0
    }
}

/// Draw 3 crisp vertical signal-strength bars anchored at `(x, center_y)`.
fn draw_signal_bars(buf: &mut GrayBuffer, x: i32, center_y: i32, rssi: i32) {
    let active = signal_bars(rssi);
    let bar_w = 6.0_f32;
    let gap = 5.0_f32;
    let heights = [12.0_f32, 20.0_f32, 28.0_f32];
    let y_bot = (center_y + 14) as f32;

    for (i, &bh) in heights.iter().enumerate() {
        let bx = (x as f32) + (i as f32) * (bar_w + gap);
        let by = y_bot - bh;
        let gray = if i < active { 18 } else { 212 };
        fill_rounded_rect(buf, bx, by, bar_w, bh, 2.0, gray);
    }
}

/// Render the Modern Paper E-Ink interactive Wi-Fi Networks modal sheet.
#[allow(clippy::too_many_arguments)]
pub fn render_wifi_sheet(
    buf: &mut GrayBuffer,
    wifi_enabled: bool,
    connected_ssid: Option<&str>,
    ip_addr: Option<&str>,
    status_note: Option<&str>,
    networks: &[WifiRow],
    page: usize,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let l = compute_layout(buf.width, buf.height);

    // Pure-white E-Ink sheet with crisp 2px solid black top rule
    crate::theme::draw_sheet_frame(buf, l.sheet_top);

    // Bold title
    draw_ui_text_bold(
        buf,
        font,
        "Wi-Fi",
        MARGIN_X,
        l.sheet_top + 45,
        32.0,
        crate::theme::INK,
        Some(l.power_btn.0 - MARGIN_X - 16),
    );

    // [ Wi-Fi: On/Off ] | [ Rescan ] | [ × ]
    crate::theme::draw_button(
        buf,
        l.power_btn,
        if wifi_enabled { "Wi-Fi: On" } else { "Wi-Fi: Off" },
        22.0,
        wifi_enabled,
        true,
        font,
    );

    let (rx, ry, rw, rh) = l.rescan_btn;
    crate::theme::draw_button(buf, l.rescan_btn, "Rescan", 22.0, false, wifi_enabled, font);
    let _ = (rx, ry, rw, rh);

    crate::theme::draw_close_button(buf, l.close_btn);

    // Crisp 2px black-bordered status strip below header
    let (sx, sy, sw, sh) = l.status_rect;
    fill_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, crate::theme::RADIUS_BTN, crate::theme::BG);
    stroke_rounded_rect(buf, sx as f32, sy as f32, sw as f32, sh as f32, crate::theme::RADIUS_BTN, crate::theme::BORDER_THIN, crate::theme::BORDER);

    let note_clean = status_note.map(str::trim).filter(|s| !s.is_empty());
    let ssid_clean = connected_ssid.map(str::trim).filter(|s| !s.is_empty());
    let ip_clean = ip_addr.map(str::trim).filter(|s| !s.is_empty());

    let (status_text, status_connected) = if !wifi_enabled {
        (
            note_clean
                .map(str::to_string)
                .unwrap_or_else(|| "Wi-Fi is turned off".to_string()),
            false,
        )
    } else if let Some(note) = note_clean {
        (note.to_string(), ssid_clean.is_some())
    } else if let Some(ssid) = ssid_clean {
        let text = match ip_clean {
            Some(ip) => format!("Connected: {ssid} · {ip}"),
            None => format!("Connected: {ssid}"),
        };
        (text, true)
    } else {
        ("Not connected — tap a network to join".to_string(), false)
    };

    let dot_gray = if status_connected { 18 } else { 155 };
    let status_ink = if status_connected { 24 } else { 96 };
    fill_circle(buf, (sx + 24) as f32, (sy + sh / 2) as f32, 5.5, dot_gray);
    draw_ui_text(
        buf,
        font,
        &status_text,
        sx + 42,
        sy + (sh - 21) / 2,
        21.0,
        status_ink,
        Some(sw - 60),
    );

    // Paginated network list
    let total_pages = networks.len().div_ceil(WIFI_ROWS_PER_PAGE).max(1);
    let page = page.min(total_pages - 1);
    let start = page * WIFI_ROWS_PER_PAGE;
    let end = (start + WIFI_ROWS_PER_PAGE).min(networks.len());

    if !wifi_enabled {
        draw_ui_text_centered(
            buf,
            font,
            "Wi-Fi is turned off",
            w / 2,
            l.list_top + 120,
            26.0,
            96,
            Some(w - 2 * MARGIN_X),
        );
        draw_ui_text_centered(
            buf,
            font,
            "Tap \"Wi-Fi: Off\" above to enable wireless networking",
            w / 2,
            l.list_top + 164,
            21.0,
            135,
            Some(w - 2 * MARGIN_X),
        );
    } else if networks.is_empty() {
        draw_ui_text_centered(
            buf,
            font,
            "No Wi-Fi networks found",
            w / 2,
            l.list_top + 120,
            26.0,
            96,
            Some(w - 2 * MARGIN_X),
        );
        draw_ui_text_centered(
            buf,
            font,
            "Tap Rescan to search for nearby access points",
            w / 2,
            l.list_top + 164,
            21.0,
            135,
            Some(w - 2 * MARGIN_X),
        );
    } else {
        let badge_w = 156;
        let badge_h = 46;
        let badge_x = w - MARGIN_X - badge_w;
        let text_x = MARGIN_X + 52;
        let max_text_w = (badge_x - text_x - 20).max(120);

        for (slot, row) in networks[start..end].iter().enumerate() {
            let row_y = l.list_top + (slot as i32) * l.row_h;
            let mid_y = row_y + l.row_h / 2;

            // Crisp 2px black frame + 6px left bar for the connected network (zero gray wash)
            if row.connected {
                crate::theme::draw_active_row_frame(
                    buf,
                    MARGIN_X - 10,
                    row_y + 6,
                    w - 2 * MARGIN_X + 20,
                    (l.row_h - 12).max(24),
                );
            }

            // Left: 3 crisp vertical signal bars
            draw_signal_bars(buf, MARGIN_X + 8, mid_y, row.signal);

            // Middle: Bold SSID + high-contrast security/saved subtitle
            draw_ui_text_bold(
                buf,
                font,
                &row.ssid,
                text_x,
                mid_y - 26,
                25.0,
                crate::theme::INK,
                Some(max_text_w),
            );

            let sec = if row.secured { "Secured" } else { "Open" };
            let subtitle = if row.saved {
                format!("{sec} · Saved")
            } else {
                sec.to_string()
            };
            draw_ui_text(
                buf,
                font,
                &subtitle,
                text_x,
                mid_y + 7,
                19.5,
                crate::theme::INK_MUTED,
                Some(max_text_w),
            );

            // Right: Connected (solid black) or Connect (crisp 2px black outline)
            let badge_y = mid_y - badge_h / 2;
            crate::theme::draw_button(
                buf,
                (badge_x, badge_y, badge_w, badge_h),
                if row.connected { "Connected" } else { "Connect" },
                20.0,
                row.connected,
                true,
                font,
            );

            let next_connected = networks
                .get(start + slot + 1)
                .map(|n| n.connected)
                .unwrap_or(false);
            if !row.connected && !next_connected && start + slot + 1 < end {
                draw_hline(buf, MARGIN_X, row_y + l.row_h - 1, w - 2 * MARGIN_X, 1, crate::theme::RULE_SUBTLE);
            }
        }
    }

    // Bottom pagination bar (hide Prev/Next when all networks fit on 1 page)
    let footer_top = h - FOOTER_H;
    draw_hline(buf, MARGIN_X, footer_top, w - 2 * MARGIN_X, 2, crate::theme::BORDER);

    let (_, pvy, _, pvh) = l.prev_btn;
    if total_pages > 1 {
        crate::theme::draw_nav_button(buf, l.prev_btn, "Prev", false, page > 0, font);
        crate::theme::draw_nav_button(buf, l.next_btn, "Next", true, page + 1 < total_pages, font);
    }
    draw_ui_text_centered(
        buf,
        font,
        &format!("Page {} of {}", page + 1, total_pages),
        w / 2,
        pvy + (pvh - 21) / 2,
        21.0,
        crate::theme::INK,
        None,
    );
}

fn hit_test_with_rect(
    width: u32,
    height: u32,
    networks_len: usize,
    page: usize,
    x: u32,
    y: u32,
) -> Option<(WifiSheetAction, Option<Rect>)> {
    let l = compute_layout(width, height);
    let ix = x as i32;
    let iy = y as i32;

    if iy < l.sheet_top {
        return Some((WifiSheetAction::Close, None));
    }
    if in_rect(l.close_btn, ix, iy) {
        return Some((
            WifiSheetAction::Close,
            clamp_rect(l.close_btn, width, height),
        ));
    }
    if in_rect(l.power_btn, ix, iy) {
        return Some((
            WifiSheetAction::TogglePower,
            clamp_rect(l.power_btn, width, height),
        ));
    }
    if in_rect(l.rescan_btn, ix, iy) {
        return Some((
            WifiSheetAction::Rescan,
            clamp_rect(l.rescan_btn, width, height),
        ));
    }

    let total_pages = networks_len.div_ceil(WIFI_ROWS_PER_PAGE).max(1);
    let page = page.min(total_pages - 1);

    if total_pages > 1 {
        if page > 0 && in_rect(l.prev_btn, ix, iy) {
            return Some((
                WifiSheetAction::PrevPage,
                clamp_rect(l.prev_btn, width, height),
            ));
        }
        if page + 1 < total_pages && in_rect(l.next_btn, ix, iy) {
            return Some((
                WifiSheetAction::NextPage,
                clamp_rect(l.next_btn, width, height),
            ));
        }
    }

    let start = page * WIFI_ROWS_PER_PAGE;
    let end = (start + WIFI_ROWS_PER_PAGE).min(networks_len);
    let list_bottom = (l.list_top + (WIFI_ROWS_PER_PAGE as i32) * l.row_h).min(height as i32 - FOOTER_H);
    if iy >= l.list_top && iy < list_bottom {
        let slot = ((iy - l.list_top) / l.row_h) as usize;
        if slot < (end - start) {
            let ry = l.list_top + (slot as i32) * l.row_h;
            let row_rect = (
                MARGIN_X - 16,
                ry + 6,
                width as i32 - 2 * MARGIN_X + 32,
                l.row_h - 12,
            );
            return Some((
                WifiSheetAction::SelectNetwork(start + slot),
                clamp_rect(row_rect, width, height),
            ));
        }
    }

    None
}

/// Hit-test a tap `(x, y)` on the Wi-Fi Networks modal sheet.
pub fn wifi_hit_test(
    width: u32,
    height: u32,
    networks_len: usize,
    page: usize,
    x: u32,
    y: u32,
) -> Option<WifiSheetAction> {
    hit_test_with_rect(width, height, networks_len, page, x, y).map(|(a, _)| a)
}

/// Return the exact pixel `Rect` of the tapped Wi-Fi sheet widget at `(x, y)`.
pub fn wifi_hit_rect(
    width: u32,
    height: u32,
    networks_len: usize,
    page: usize,
    x: u32,
    y: u32,
) -> Option<Rect> {
    hit_test_with_rect(width, height, networks_len, page, x, y).and_then(|(_, r)| r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signal_bars_scale_rssi() {
        assert_eq!(signal_bars(-45), 3);
        assert_eq!(signal_bars(-58), 3);
        assert_eq!(signal_bars(-65), 2);
        assert_eq!(signal_bars(-80), 1);
        assert_eq!(signal_bars(-92), 0);
    }

    #[test]
    fn wifi_sheet_renders_and_hit_tests_portrait_and_landscape() {
        let rows = vec![
            WifiRow {
                ssid: "LibraryNet".into(),
                signal: -50,
                secured: true,
                connected: true,
                saved: true,
            },
            WifiRow {
                ssid: "CoffeeShop".into(),
                signal: -72,
                secured: false,
                connected: false,
                saved: false,
            },
        ];

        for (w, h) in [(1072u32, 1448u32), (1448u32, 1072u32)] {
            let mut buf = GrayBuffer::new(w, h, 240);
            render_wifi_sheet(
                &mut buf,
                true,
                Some("LibraryNet"),
                Some("192.168.1.10"),
                None,
                &rows,
                0,
                None,
            );
            let l = compute_layout(w, h);
            assert_eq!(
                wifi_hit_test(w, h, rows.len(), 0, w / 2, 10),
                Some(WifiSheetAction::Close)
            );
            assert_eq!(
                wifi_hit_test(
                    w,
                    h,
                    rows.len(),
                    0,
                    (l.power_btn.0 + 10) as u32,
                    (l.power_btn.1 + 10) as u32
                ),
                Some(WifiSheetAction::TogglePower)
            );
            assert_eq!(
                wifi_hit_test(
                    w,
                    h,
                    rows.len(),
                    0,
                    (l.rescan_btn.0 + 10) as u32,
                    (l.rescan_btn.1 + 10) as u32
                ),
                Some(WifiSheetAction::Rescan)
            );
            assert_eq!(
                wifi_hit_test(
                    w,
                    h,
                    rows.len(),
                    0,
                    (l.close_btn.0 + 10) as u32,
                    (l.close_btn.1 + 10) as u32
                ),
                Some(WifiSheetAction::Close)
            );
            assert_eq!(
                wifi_hit_test(w, h, rows.len(), 0, w / 2, (l.list_top + 20) as u32),
                Some(WifiSheetAction::SelectNetwork(0))
            );
            assert!(wifi_hit_rect(w, h, rows.len(), 0, w / 2, (l.list_top + 20) as u32).is_some());
        }
    }
}
