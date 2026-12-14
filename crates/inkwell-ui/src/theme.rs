//! Semantic E-Ink Design Tokens & shared high-contrast UI primitives.
//!
//! Built strictly for 16-level / 1-bit E-Ink hardware (Papyrus Reader / KOReader / Book's Story):
//! - Pure black (`0`) ink on pure white (`255`) paper for all primary text, icons, and borders.
//! - Zero drop shadows, zero gradients, zero muddy light-gray fills.
//! - Flat `1.5px`–`2.0px` solid black borders for interactive controls; crisp black/white inversion
//!   for active/selected states.

use crate::draw::{
    draw_bauhaus_close_icon, draw_chevron_icon, draw_hline, draw_ui_text, draw_ui_text_bold,
    draw_ui_text_centered, draw_ui_text_centered_bold, fill_rect, fill_rounded_rect,
    stroke_rounded_rect, UiFont,
};
use inkwell_core::GrayBuffer;

/// Pure paper white background (`#FFFFFF`).
pub const BG: u8 = 255;
/// Pure black primary ink, icons, active fills, and borders (`#000000`).
pub const INK: u8 = 0;
/// High-contrast dark charcoal for secondary metadata (never faint/muddy on E-Ink).
pub const INK_MUTED: u8 = 56;
/// Clearly legible disabled text/icon tone.
pub const INK_DISABLED: u8 = 148;
/// Crisp solid black border tone for buttons, cards, sheets, and inputs.
pub const BORDER: u8 = 0;
/// Subtle high-contrast divider tone for internal list row separators.
pub const RULE_SUBTLE: u8 = 112;
/// Crisp disabled border tone.
pub const BORDER_DISABLED: u8 = 168;

/// Architectural corner radii (tight & crisp — zero squishy oval pills).
pub const RADIUS_BTN: f32 = 6.0;
pub const RADIUS_CARD: f32 = 8.0;
pub const RADIUS_BADGE: f32 = 4.0;

/// Standard E-Ink stroke widths.
pub const BORDER_W: f32 = 2.0;
pub const BORDER_THIN: f32 = 1.5;

/// Draw a full-width crisp E-Ink modal sheet background with a 2px solid black top rule.
pub fn draw_sheet_frame(buf: &mut GrayBuffer, top: i32) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    fill_rect(buf, 0, top, w, (h - top).max(0), BG);
    draw_hline(buf, 0, top, w, 2, BORDER);
}

/// Draw a flat, high-contrast E-Ink button:
/// - `active == true`: solid pure black (`0`) fill with pure white (`255`) bold label.
/// - `active == false`: pure white (`255`) fill with crisp `2px` black border and black label.
pub fn draw_button(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    font_size: f32,
    active: bool,
    enabled: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - font_size as i32) / 2;
    if !enabled {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, BG);
        stroke_rounded_rect(
            buf,
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            RADIUS_BTN,
            BORDER_THIN,
            BORDER_DISABLED,
        );
        draw_ui_text_centered(
            buf,
            font,
            label,
            x + w / 2,
            ty,
            font_size,
            INK_DISABLED,
            Some((w - 16).max(20)),
        );
    } else if active {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, INK);
        draw_ui_text_centered_bold(
            buf,
            font,
            label,
            x + w / 2,
            ty,
            font_size,
            BG,
            Some((w - 16).max(20)),
        );
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, BG);
        stroke_rounded_rect(
            buf,
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            RADIUS_BTN,
            BORDER_W,
            BORDER,
        );
        draw_ui_text_centered(
            buf,
            font,
            label,
            x + w / 2,
            ty,
            font_size,
            INK,
            Some((w - 16).max(20)),
        );
    }
}

/// Draw a flat, high-contrast square icon button frame (caller draws the vector icon inside).
pub fn draw_icon_button_frame(buf: &mut GrayBuffer, rect: (i32, i32, i32, i32), active: bool) -> u8 {
    let (x, y, w, h) = rect;
    if active {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, INK);
        BG
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, BG);
        stroke_rounded_rect(
            buf,
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            RADIUS_BTN,
            BORDER_W,
            BORDER,
        );
        INK
    }
}

/// Draw the unified E-Ink `×` close button (`2px` black border on pure white).
pub fn draw_close_button(buf: &mut GrayBuffer, rect: (i32, i32, i32, i32)) {
    let (x, y, w, h) = rect;
    let ink = draw_icon_button_frame(buf, rect, false);
    let icon_r = if h <= 46 { 8.0 } else { 10.5 };
    draw_bauhaus_close_icon(
        buf,
        (x + w / 2) as f32,
        (y + h / 2) as f32,
        icon_r,
        2.5,
        ink,
    );
}

/// Draw a high-contrast editorial underlined tab (pure black bold + 3px black bar when active).
pub fn draw_tab(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    font_size: f32,
    active: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - font_size as i32) / 2 - 2;
    if active {
        draw_ui_text_centered_bold(buf, font, label, x + w / 2, ty, font_size, INK, Some(w - 8));
        fill_rect(buf, x + 6, y + h - 4, (w - 12).max(16), 4, INK);
    } else {
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, font_size, INK_MUTED, Some(w - 8));
    }
}

/// Draw a high-contrast Prev/Next pagination button with a crisp vector chevron.
pub fn draw_nav_button(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    chevron_right: bool,
    enabled: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let border = if enabled { BORDER } else { BORDER_DISABLED };
    let stroke_w = if enabled { BORDER_W } else { BORDER_THIN };
    let ink = if enabled { INK } else { INK_DISABLED };
    fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, BG);
    stroke_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, stroke_w, border);
    let ty = y + (h - 22) / 2;
    if chevron_right {
        draw_ui_text_centered(buf, font, label, x + w / 2 - 10, ty, 22.0, ink, Some(w - 36));
        draw_chevron_icon(buf, (x + w - 24) as f32, (y + h / 2) as f32, 8.5, true, ink);
    } else {
        draw_chevron_icon(buf, (x + 24) as f32, (y + h / 2) as f32, 8.5, false, ink);
        draw_ui_text_centered(buf, font, label, x + w / 2 + 10, ty, 22.0, ink, Some(w - 36));
    }
}

/// Draw a crisp E-Ink floating card (pure white, 2px solid black border, zero drop shadow).
pub fn draw_card_frame(buf: &mut GrayBuffer, x: i32, y: i32, w: i32, h: i32) {
    fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_CARD, BG);
    stroke_rounded_rect(
        buf,
        x as f32,
        y as f32,
        w as f32,
        h as f32,
        RADIUS_CARD,
        BORDER_W,
        BORDER,
    );
}

/// Draw a crisp E-Ink compact badge (inverted black when `solid`, outlined 1.5px black otherwise).
pub fn draw_badge(
    buf: &mut GrayBuffer,
    rect: (i32, i32, i32, i32),
    label: &str,
    font_size: f32,
    solid: bool,
    font: Option<&UiFont>,
) {
    let (x, y, w, h) = rect;
    let ty = y + (h - font_size as i32) / 2;
    if solid {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BADGE, INK);
        draw_ui_text_centered_bold(buf, font, label, x + w / 2, ty, font_size, BG, Some(w - 10));
    } else {
        fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BADGE, BG);
        stroke_rounded_rect(
            buf,
            x as f32,
            y as f32,
            w as f32,
            h as f32,
            RADIUS_BADGE,
            BORDER_THIN,
            BORDER,
        );
        draw_ui_text_centered(buf, font, label, x + w / 2, ty, font_size, INK, Some(w - 10));
    }
}

/// Draw a high-contrast active row frame: crisp 2px solid black border on pure white + inset 5px
/// solid black left accent bar (zero dithered gray wash!).
pub fn draw_active_row_frame(buf: &mut GrayBuffer, x: i32, y: i32, w: i32, h: i32) {
    fill_rounded_rect(buf, x as f32, y as f32, w as f32, h as f32, RADIUS_BTN, BG);
    stroke_rounded_rect(
        buf,
        x as f32,
        y as f32,
        w as f32,
        h as f32,
        RADIUS_BTN,
        BORDER_W,
        BORDER,
    );
    fill_rect(buf, x + 2, y + 6, 5, (h - 12).max(12), INK);
}

/// Helper for crisp section kicker labels (bold pure black).
pub fn draw_section_label(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    text: &str,
    x: i32,
    y: i32,
    size: f32,
    max_w: Option<i32>,
) {
    draw_ui_text_bold(buf, font, text, x, y, size, INK, max_w);
}

/// Helper for crisp secondary text (dark charcoal, never muddy gray).
pub fn draw_secondary_text(
    buf: &mut GrayBuffer,
    font: Option<&UiFont>,
    text: &str,
    x: i32,
    y: i32,
    size: f32,
    max_w: Option<i32>,
) {
    draw_ui_text(buf, font, text, x, y, size, INK_MUTED, max_w);
}
