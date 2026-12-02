//! High-craft e-ink typesetting engine for Inkwell.
//!
//! Combines:
//! - `FontStore` for bundled reader fonts and EPUB `@font-face` embedded fonts
//! - Knuth-Plass optimal paragraph line breaking with TeX hyphenation (EN / ES / DE),
//!   Hermann Zapf `hz` micro-expansion (±2.0%), ladder/runt elimination, and 2D river avoidance
//! - Optical margin alignment (hanging punctuation) and widows/orphans/heading keep-with-next control
//! - True printed-book bottom-of-page footnotes, `<sup>`/`<sub>`, underline/strikethrough, and OpenType `smcp`
//! - OpenType shaping via `rustybuzz` and 300-PPI Carta perceptual L* unhinted grayscale rasterization via `swash`

pub mod fonts;
pub mod knuth_plass;
pub mod shaper;

pub use fonts::FontStore;
pub use shaper::PositionedGlyph;

use image::imageops::FilterType;
use inkwell_core::{GrayBuffer, ReaderSettings};
use inkwell_epub::{Block, BlockStyle, Chapter, StyledSpan, TextAlign};
use knuth_plass::{
    break_lines_with_em, KpItem, ParagraphHyphenator, FORCED_BREAK_PENALTY, HYPHEN_PENALTY,
};
use shaper::{font_has_small_caps, rasterize_glyph_hz, ShapeSession};
use swash::scale::ScaleContext;

/// Maximum footnote length (in characters) rendered directly at the bottom of the referencing page.
const MAX_BOTTOM_FOOTNOTE_CHARS: usize = 260;

/// Interactive tappable footnote reference anchor recorded on a paginated page.
#[derive(Debug, Clone)]
pub struct FootnoteAnchor {
    pub rect: inkwell_core::Rect,
    pub id: String,
    pub text: String,
}

/// A single paginated page ready for fast 8-bit grayscale rendering.
#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub chapter_index: usize,
    pub page_in_chapter: usize,
    pub lines: Vec<PositionedLine>,
    pub images: Vec<PositionedImage>,
    pub rules: Vec<PositionedRule>,
    pub vertical_rules: Vec<PositionedRule>,
    pub footnotes: Vec<FootnoteAnchor>,
}

/// A single baseline of positioned glyph runs on a page.
#[derive(Debug, Clone)]
pub struct PositionedLine {
    pub x: f32,
    pub baseline_y: f32,
    pub runs: Vec<PositionedGlyphRun>,
}

/// A contiguous run of shaped glyphs sharing a single font face, size, and micro-scaling.
#[derive(Debug, Clone)]
pub struct PositionedGlyphRun {
    pub x: f32,
    /// Vertical baseline shift in pixels (negative = raised `<sup>`, positive = lowered `<sub>`).
    pub y_offset: f32,
    /// Hermann Zapf `hz`-program horizontal scaling factor (`0.980..=1.020`, `1.0` neutral).
    pub scale_x: f32,
    pub font_family: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub font_size_px: f32,
    /// Total horizontal advance width of this run (after `scale_x`), used for text-decoration strokes.
    pub width: f32,
    pub glyphs: Vec<PositionedGlyph>,
}

/// A positioned embedded image on a page.
#[derive(Debug, Clone)]
pub struct PositionedImage {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// A positioned horizontal rule (`<hr>` or footnote hairline separator) on a page.
#[derive(Debug, Clone)]
pub struct PositionedRule {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub thickness: f32,
}

/// Internal shaped word/syllable fragment referenced by `KpItem::Box` and hyphen `KpItem::Penalty`.
#[derive(Debug, Clone)]
struct ShapedBoxFragment {
    font_family: Option<String>,
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
    font_size_px: f32,
    y_offset: f32,
    glyphs: Vec<PositionedGlyph>,
    width: f32,
    first_char: Option<char>,
    last_char: Option<char>,
    footnote_id: Option<String>,
}

#[derive(Debug, Clone)]
struct LineFootnoteSpan {
    id: String,
    x: f32,
    width: f32,
    y_offset: f32,
    font_size_px: f32,
}

struct UnpositionedLine {
    x: f32,
    runs: Vec<PositionedGlyphRun>,
    footnote_ids: Vec<String>,
    footnote_spans: Vec<LineFootnoteSpan>,
}

#[derive(Default)]
struct PageFootnotes {
    seen_ids: Vec<String>,
    lines: Vec<UnpositionedLine>,
    reserved_h: f32,
}

/// Paginate an entire `Chapter` into `Vec<RenderedPage>` using Knuth-Plass line breaking,
/// Hermann Zapf `hz` micro-expansion, optical margin alignment, widows/orphans control,
/// heading keep-with-next, printed-book bottom footnotes, interactive footnote hit-boxes,
/// editorial blockquote accent bars, fine-press chapter openings, and automatic 2-column
/// hardcover spreads in landscape mode (`width > height`).
pub fn paginate_chapter(
    chapter: &Chapter,
    chapter_index: usize,
    fonts: &FontStore,
    settings: &ReaderSettings,
    width: u32,
    height: u32,
    language: &str,
) -> Vec<RenderedPage> {
    let margin_x = settings.margin_x as f32;
    let margin_y = settings.margin_y as f32;
    let content_x = margin_x;
    let content_w = (width as f32 - 2.0 * margin_x).max(120.0);
    let content_top = margin_y;
    let content_bottom = (height as f32 - margin_y).max(content_top + 120.0);
    let base_font_px = settings.font_size_px.max(12.0);
    let base_line_h = base_font_px * settings.line_height.max(1.0);

    // Automatic 2-column hardcover spread when landscape (width > height)
    let is_landscape = width > height;
    let num_cols: usize = if is_landscape { 2 } else { 1 };
    let col_gap: f32 = if is_landscape { 64.0 } else { 0.0 };
    let col_w: f32 = if is_landscape {
        ((content_w - col_gap) * 0.5).max(120.0)
    } else {
        content_w
    };
    let col_x_for = |col: usize| -> f32 { content_x + (col as f32) * (col_w + col_gap) };

    let fn_font_px = (base_font_px * 0.78).max(10.0);
    let fn_line_h = fn_font_px * (settings.line_height.max(1.0) * 0.94);
    let fn_ascent = fn_font_px * 0.80;

    let hyphenator = if settings.hyphenate {
        Some(ParagraphHyphenator::for_language(language))
    } else {
        None
    };

    let mut shape_session = ShapeSession::new();

    let mut pages: Vec<RenderedPage> = Vec::new();
    let mut cur_page = RenderedPage {
        chapter_index,
        page_in_chapter: 0,
        lines: Vec::new(),
        images: Vec::new(),
        rules: Vec::new(),
        vertical_rules: Vec::new(),
        footnotes: Vec::new(),
    };
    let mut cur_col: usize = 0;
    let mut cursor_y = content_top;
    let mut page_fn = PageFootnotes::default();

    let commit_footnotes =
        |cur: &mut RenderedPage, col: usize, cursor_y_val: f32, pfn: &mut PageFootnotes| {
            if pfn.lines.is_empty() {
                return;
            }
            let col_x = col_x_for(col);
            let col_dx = col_x - content_x;
            let fn_block_h = pfn.lines.len() as f32 * fn_line_h;
            let rule_y =
                (content_bottom - fn_block_h - base_line_h * 0.28).max(cursor_y_val + 4.0);
            cur.rules.push(PositionedRule {
                x: col_x,
                y: rule_y,
                width: col_w * 0.35,
                thickness: 1.0,
            });
            let mut fn_y = rule_y + base_line_h * 0.22;
            for mut line in pfn.lines.drain(..) {
                if col_dx != 0.0 {
                    line.x += col_dx;
                    for r in &mut line.runs {
                        r.x += col_dx;
                    }
                }
                cur.lines.push(PositionedLine {
                    x: line.x,
                    baseline_y: fn_y + fn_ascent,
                    runs: line.runs,
                });
                fn_y += fn_line_h;
            }
            pfn.seen_ids.clear();
            pfn.reserved_h = 0.0;
        };

    let push_landscape_divider = |cur: &mut RenderedPage| {
        if is_landscape
            && (!cur.lines.is_empty() || !cur.images.is_empty() || !cur.rules.is_empty())
        {
            let divider_x = content_x + col_w + col_gap * 0.5;
            cur.vertical_rules.push(PositionedRule {
                x: divider_x,
                y: content_top,
                width: (content_bottom - content_top).max(1.0),
                thickness: 1.0,
            });
        }
    };

    let advance_col_or_page = |pages: &mut Vec<RenderedPage>,
                               cur: &mut RenderedPage,
                               col: &mut usize,
                               cursor_y: &mut f32,
                               pfn: &mut PageFootnotes| {
        commit_footnotes(cur, *col, *cursor_y, pfn);
        if *col + 1 < num_cols {
            *col += 1;
            *cursor_y = content_top;
            return;
        }
        if !cur.lines.is_empty() || !cur.images.is_empty() || !cur.rules.is_empty() {
            push_landscape_divider(cur);
            let next_idx = pages.len() + 1;
            let finished = std::mem::replace(
                cur,
                RenderedPage {
                    chapter_index,
                    page_in_chapter: next_idx,
                    lines: Vec::new(),
                    images: Vec::new(),
                    rules: Vec::new(),
                    vertical_rules: Vec::new(),
                    footnotes: Vec::new(),
                },
            );
            pages.push(finished);
        }
        *col = 0;
        *cursor_y = content_top;
    };

    let record_footnote_anchors = |cur: &mut RenderedPage,
                                   fn_spans: &[LineFootnoteSpan],
                                   col_dx: f32,
                                   baseline_y: f32| {
        for fspan in fn_spans {
            if let Some(note_text) = chapter.footnotes.get(&fspan.id) {
                if !note_text.is_empty() {
                    let run_x = fspan.x + col_dx;
                    let run_baseline = baseline_y + fspan.y_offset;
                    let top_y = run_baseline - fspan.font_size_px * 0.85;
                    let bot_y = run_baseline + fspan.font_size_px * 0.25;
                    let rx0 = (run_x - 10.0).floor().max(0.0) as u32;
                    let ry0 = (top_y - 10.0).floor().max(0.0) as u32;
                    let rx1 = (run_x + fspan.width + 10.0)
                        .ceil()
                        .min(width as f32)
                        .max(rx0 as f32) as u32;
                    let ry1 = (bot_y + 10.0)
                        .ceil()
                        .min(height as f32)
                        .max(ry0 as f32) as u32;
                    cur.footnotes.push(FootnoteAnchor {
                        rect: inkwell_core::Rect {
                            x: rx0,
                            y: ry0,
                            w: rx1.saturating_sub(rx0),
                            h: ry1.saturating_sub(ry0),
                        },
                        id: fspan.id.clone(),
                        text: note_text.clone(),
                    });
                }
            }
        }
    };

    let mut after_heading = false;
    let blocks = &chapter.blocks;
    for (block_idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Heading { style, spans, .. } => {
                after_heading = true;
                let top_gap = if cursor_y > content_top + 1.0 {
                    style.margin_top_em.max(0.4).min(4.0) * base_font_px
                } else if style.margin_top_em >= 1.5 {
                    (style.margin_top_em * 0.75).min(3.5) * base_font_px
                } else {
                    0.0
                };

                let heading_font_px = (base_font_px * style.font_size_em.max(0.6)).min(96.0);
                let heading_line_h = heading_font_px * (settings.line_height * 0.92).max(1.1);
                let heading_bottom_gap = style.margin_bottom_em.max(0.35) * base_font_px;

                let laid_out = layout_text_block(
                    spans,
                    style,
                    fonts,
                    settings,
                    None, // Never hyphenate headings
                    content_x,
                    col_w,
                    false,
                    true, // Headings may use embedded display fonts
                    &mut shape_session,
                );

                // Keep heading glued to at least the first 2 lines of the following paragraph
                let follow_min_h = match blocks.get(block_idx + 1) {
                    Some(Block::Paragraph {
                        style: next_style, ..
                    }) => {
                        let next_font_px =
                            (base_font_px * next_style.font_size_em.max(0.6)).min(80.0);
                        let next_line_h = next_font_px * settings.line_height.max(1.0);
                        next_style.margin_top_em.max(0.0) * base_font_px + next_line_h * 2.0
                    }
                    _ => base_line_h * 1.5,
                };

                let heading_total_h = (laid_out.len().max(1) as f32) * heading_line_h;
                let effective_bottom = content_bottom - page_fn.reserved_h;
                if cursor_y + top_gap + heading_total_h + heading_bottom_gap + follow_min_h
                    > effective_bottom
                    && cursor_y > content_top + 1.0
                {
                    advance_col_or_page(
                        &mut pages,
                        &mut cur_page,
                        &mut cur_col,
                        &mut cursor_y,
                        &mut page_fn,
                    );
                } else {
                    cursor_y += top_gap;
                }

                let ascent = heading_font_px * 0.80;
                for mut line in laid_out {
                    let eff_bottom = content_bottom - page_fn.reserved_h;
                    if cursor_y + heading_line_h > eff_bottom && cursor_y > content_top + 1.0 {
                        advance_col_or_page(
                            &mut pages,
                            &mut cur_page,
                            &mut cur_col,
                            &mut cursor_y,
                            &mut page_fn,
                        );
                    }
                    let col_dx = col_x_for(cur_col) - content_x;
                    if col_dx != 0.0 {
                        line.x += col_dx;
                        for r in &mut line.runs {
                            r.x += col_dx;
                        }
                    }
                    let baseline_y = cursor_y + ascent;
                    record_footnote_anchors(&mut cur_page, &line.footnote_spans, col_dx, baseline_y);
                    cur_page.lines.push(PositionedLine {
                        x: line.x,
                        baseline_y,
                        runs: line.runs,
                    });
                    cursor_y += heading_line_h;
                }
                cursor_y += heading_bottom_gap;
            }

            Block::Paragraph { style, spans } => {
                let is_opening_para = after_heading;
                after_heading = false;

                let opening_spans = if is_opening_para {
                    apply_opening_small_caps(spans, style)
                } else {
                    None
                };
                let effective_spans: &[StyledSpan] = opening_spans.as_deref().unwrap_or(spans);

                let top_gap = if cursor_y > content_top + 1.0 {
                    style.margin_top_em.max(0.0) * base_font_px
                } else {
                    0.0
                };

                let para_font_px = (base_font_px * style.font_size_em.max(0.6)).min(80.0);
                let para_line_h = para_font_px * settings.line_height.max(1.0);
                let use_justify = settings.justify && style.align == TextAlign::Justify;
                let allow_hyphenate = settings.hyphenate
                    && matches!(style.align, TextAlign::Justify | TextAlign::Left);

                // Allow embedded display fonts on centered epigraphs/titles, but always let the
                // user's chosen reading font control normal body prose across all books.
                let allow_embedded_font = style.align == TextAlign::Center;
                let laid_out = layout_text_block(
                    effective_spans,
                    style,
                    fonts,
                    settings,
                    if allow_hyphenate {
                        hyphenator.as_ref()
                    } else {
                        None
                    },
                    content_x,
                    col_w,
                    use_justify,
                    allow_embedded_font,
                    &mut shape_session,
                );

                let total_lines = laid_out.len();
                if total_lines == 0 {
                    continue;
                }

                let is_blockquote =
                    style.margin_left_em >= 1.15 && style.align != TextAlign::Center;
                let bq_left_margin = (style.margin_left_em * base_font_px).clamp(0.0, col_w * 0.4);
                let bq_bar_offset = (bq_left_margin - 16.0).max(bq_left_margin * 0.4);

                // Orphan control: never leave a single orphan line of a multi-line paragraph at page bottom
                let eff_bottom_start = content_bottom - page_fn.reserved_h;
                let fit_at_start = ((eff_bottom_start - (cursor_y + top_gap)) / para_line_h)
                    .floor()
                    .max(0.0) as usize;
                if total_lines >= 2 && fit_at_start < 2 && cursor_y > content_top + 1.0 {
                    advance_col_or_page(
                        &mut pages,
                        &mut cur_page,
                        &mut cur_col,
                        &mut cursor_y,
                        &mut page_fn,
                    );
                } else {
                    cursor_y += top_gap;
                }

                let ascent = para_font_px * 0.80;
                let mut lines_on_cur_page = 0usize;
                let mut bq_seg_start_y: Option<f32> = None;
                let mut bq_seg_end_y: f32 = 0.0;

                for (line_idx, mut line) in laid_out.into_iter().enumerate() {
                    let remaining = total_lines - line_idx;

                    // Prepare any new short bottom-of-page footnotes referenced on this line
                    let mut pending_fn_lines: Vec<(String, Vec<UnpositionedLine>)> = Vec::new();
                    let mut pending_add_h = 0.0_f32;
                    for fn_id in &line.footnote_ids {
                        if page_fn.seen_ids.contains(fn_id)
                            || pending_fn_lines.iter().any(|(id, _)| id == fn_id)
                        {
                            continue;
                        }
                        if let Some(note_text) = chapter.footnotes.get(fn_id) {
                            if !note_text.is_empty()
                                && note_text.chars().count() <= MAX_BOTTOM_FOOTNOTE_CHARS
                            {
                                let fn_style = BlockStyle {
                                    align: if settings.justify {
                                        TextAlign::Justify
                                    } else {
                                        TextAlign::Left
                                    },
                                    font_size_em: 0.78,
                                    ..Default::default()
                                };
                                let fn_spans = vec![StyledSpan {
                                    text: note_text.clone(),
                                    ..Default::default()
                                }];
                                let laid_fn = layout_text_block(
                                    &fn_spans,
                                    &fn_style,
                                    fonts,
                                    settings,
                                    hyphenator.as_ref(),
                                    content_x,
                                    col_w,
                                    settings.justify,
                                    false,
                                    &mut shape_session,
                                );
                                if !laid_fn.is_empty() {
                                    let is_first =
                                        page_fn.lines.is_empty() && pending_fn_lines.is_empty();
                                    let sep_h = if is_first {
                                        base_line_h * 0.55
                                    } else {
                                        fn_line_h * 0.15
                                    };
                                    pending_add_h += sep_h + laid_fn.len() as f32 * fn_line_h;
                                    pending_fn_lines.push((fn_id.clone(), laid_fn));
                                }
                            }
                        }
                    }

                    let eff_bottom = content_bottom - page_fn.reserved_h;
                    let avail_h = eff_bottom - cursor_y;
                    let avail_lines = (avail_h / para_line_h).floor().max(0.0) as usize;

                    // Widow control: if placing this line would leave exactly 1 widow line for the
                    // next page/column (on a >= 4 line paragraph), pull this line onto the next column/page too!
                    let would_cause_widow = total_lines >= 4
                        && remaining == 2
                        && avail_lines == 1
                        && lines_on_cur_page >= 2
                        && cursor_y > content_top + 1.0;

                    let overflows_line =
                        cursor_y + para_line_h + pending_add_h > eff_bottom
                            && cursor_y > content_top + 1.0;

                    if would_cause_widow || overflows_line {
                        if is_blockquote {
                            if let Some(sy) = bq_seg_start_y.take() {
                                cur_page.vertical_rules.push(PositionedRule {
                                    x: col_x_for(cur_col) + bq_bar_offset,
                                    y: sy,
                                    width: (bq_seg_end_y - sy).max(para_line_h * 0.8),
                                    thickness: 2.0,
                                });
                            }
                        }
                        advance_col_or_page(
                            &mut pages,
                            &mut cur_page,
                            &mut cur_col,
                            &mut cursor_y,
                            &mut page_fn,
                        );
                        lines_on_cur_page = 0;
                    }

                    // Attach any footnotes referenced on this line to the current column/page
                    for (fn_id, laid_fn) in pending_fn_lines {
                        let sep_h = if page_fn.lines.is_empty() {
                            base_line_h * 0.55
                        } else {
                            fn_line_h * 0.15
                        };
                        page_fn.reserved_h += sep_h + laid_fn.len() as f32 * fn_line_h;
                        page_fn.seen_ids.push(fn_id);
                        page_fn.lines.extend(laid_fn);
                    }

                    let col_dx = col_x_for(cur_col) - content_x;
                    if col_dx != 0.0 {
                        line.x += col_dx;
                        for r in &mut line.runs {
                            r.x += col_dx;
                        }
                    }

                    let baseline_y = cursor_y + ascent;
                    record_footnote_anchors(&mut cur_page, &line.footnote_spans, col_dx, baseline_y);

                    if is_blockquote {
                        if bq_seg_start_y.is_none() {
                            bq_seg_start_y = Some(cursor_y + para_font_px * 0.08);
                        }
                        bq_seg_end_y = baseline_y + para_font_px * 0.16;
                    }

                    cur_page.lines.push(PositionedLine {
                        x: line.x,
                        baseline_y,
                        runs: line.runs,
                    });
                    cursor_y += para_line_h;
                    lines_on_cur_page += 1;
                }

                if is_blockquote {
                    if let Some(sy) = bq_seg_start_y.take() {
                        cur_page.vertical_rules.push(PositionedRule {
                            x: col_x_for(cur_col) + bq_bar_offset,
                            y: sy,
                            width: (bq_seg_end_y - sy).max(para_line_h * 0.8),
                            thickness: 2.0,
                        });
                    }
                }

                // Subtle paragraph bottom margin if specified in CSS
                cursor_y += style.margin_bottom_em.max(0.0) * base_font_px;
            }

            Block::SceneBreak { symbol } => {
                after_heading = false;
                let gap = base_line_h * 0.8;
                let eff_bottom = content_bottom - page_fn.reserved_h;
                if cursor_y + gap * 2.0 + base_line_h > eff_bottom && cursor_y > content_top + 1.0 {
                    advance_col_or_page(
                        &mut pages,
                        &mut cur_page,
                        &mut cur_col,
                        &mut cursor_y,
                        &mut page_fn,
                    );
                } else if cursor_y > content_top + 1.0 {
                    cursor_y += gap;
                }

                let sb_style = BlockStyle {
                    align: TextAlign::Center,
                    letter_spacing_em: 0.15,
                    ..Default::default()
                };
                let sb_spans = vec![StyledSpan {
                    text: symbol.clone(),
                    letter_spacing_em: Some(0.15),
                    ..Default::default()
                }];
                let mut laid_out = layout_text_block(
                    &sb_spans,
                    &sb_style,
                    fonts,
                    settings,
                    None,
                    content_x,
                    col_w,
                    false,
                    false,
                    &mut shape_session,
                );
                // If the active body font lacks dingbat glyphs (e.g. ✦ / ❖ -> .notdef glyph_id 0),
                // fall back cleanly to universal typographic dinkus "*  *  *" so no □ tofu boxes appear.
                let has_notdef = laid_out
                    .iter()
                    .flat_map(|l| l.runs.iter())
                    .flat_map(|r| r.glyphs.iter())
                    .any(|g| g.glyph_id == 0);
                if has_notdef {
                    let fallback_spans = vec![StyledSpan {
                        text: "*   *   *".to_string(),
                        letter_spacing_em: Some(0.15),
                        ..Default::default()
                    }];
                    laid_out = layout_text_block(
                        &fallback_spans,
                        &sb_style,
                        fonts,
                        settings,
                        None,
                        content_x,
                        col_w,
                        false,
                        false,
                        &mut shape_session,
                    );
                }
                let ascent = base_font_px * 0.80;
                let col_dx = col_x_for(cur_col) - content_x;
                for mut line in laid_out {
                    if col_dx != 0.0 {
                        line.x += col_dx;
                        for r in &mut line.runs {
                            r.x += col_dx;
                        }
                    }
                    cur_page.lines.push(PositionedLine {
                        x: line.x,
                        baseline_y: cursor_y + ascent,
                        runs: line.runs,
                    });
                    cursor_y += base_line_h;
                }
                cursor_y += gap;
            }

            Block::Rule => {
                after_heading = false;
                let gap = base_line_h * 0.65;
                let eff_bottom = content_bottom - page_fn.reserved_h;
                if cursor_y + gap * 2.0 + 4.0 > eff_bottom && cursor_y > content_top + 1.0 {
                    advance_col_or_page(
                        &mut pages,
                        &mut cur_page,
                        &mut cur_col,
                        &mut cursor_y,
                        &mut page_fn,
                    );
                } else if cursor_y > content_top + 1.0 {
                    cursor_y += gap;
                }
                let rule_w = col_w * 0.42;
                let rule_x = col_x_for(cur_col) + (col_w - rule_w) * 0.5;
                cur_page.rules.push(PositionedRule {
                    x: rule_x,
                    y: cursor_y,
                    width: rule_w,
                    thickness: 1.5,
                });
                cursor_y += gap + 2.0;
            }

            Block::Image { bytes, .. } => {
                after_heading = false;
                if let Ok(img) = image::load_from_memory(bytes) {
                    let img_w = img.width().max(1) as f32;
                    let img_h = img.height().max(1) as f32;
                    let max_h = (content_bottom - content_top).max(100.0);
                    let eff_bottom = content_bottom - page_fn.reserved_h;
                    let remaining_h = eff_bottom - cursor_y;

                    let scale_full = (col_w / img_w).min(max_h / img_h).min(1.0);
                    let target_h = (img_h * scale_full).round().max(1.0) as u32;

                    if (target_h as f32) > remaining_h && cursor_y > content_top + 1.0 {
                        advance_col_or_page(
                            &mut pages,
                            &mut cur_page,
                            &mut cur_col,
                            &mut cursor_y,
                            &mut page_fn,
                        );
                    }

                    let avail_h = (content_bottom - page_fn.reserved_h - cursor_y).max(60.0);
                    let scale = (col_w / img_w).min(avail_h / img_h).min(1.0);
                    let draw_w = (img_w * scale).round().max(1.0) as u32;
                    let draw_h = (img_h * scale).round().max(1.0) as u32;
                    let draw_x =
                        (col_x_for(cur_col) + (col_w - draw_w as f32) * 0.5).round() as i32;
                    let draw_y = cursor_y.round() as i32;

                    cur_page.images.push(PositionedImage {
                        x: draw_x,
                        y: draw_y,
                        width: draw_w,
                        height: draw_h,
                        bytes: bytes.clone(),
                    });
                    cursor_y += draw_h as f32 + base_line_h * 0.6;
                }
            }
        }
    }

    // Commit any remaining footnotes on the final column/page
    commit_footnotes(&mut cur_page, cur_col, cursor_y, &mut page_fn);

    // Flush final page (or emit one empty page if chapter has no content so chapter always has >= 1 page)
    if !cur_page.lines.is_empty()
        || !cur_page.images.is_empty()
        || !cur_page.rules.is_empty()
        || pages.is_empty()
    {
        push_landscape_divider(&mut cur_page);
        cur_page.page_in_chapter = pages.len();
        pages.push(cur_page);
    }

    pages
}

/// Enable subtle small-caps lead-in on the first 3 words of an opening prose paragraph
/// immediately following a chapter heading (classic Penguin / Folio fine-press convention).
fn apply_opening_small_caps(spans: &[StyledSpan], style: &BlockStyle) -> Option<Vec<StyledSpan>> {
    if style.uppercase || style.align == TextAlign::Center || style.margin_left_em >= 1.15 {
        return None;
    }

    // Require at least 4 words of regular prose and skip paragraphs that are already uppercase/small-caps
    let mut total_words = 0usize;
    let mut first_three_alpha = 0usize;
    let mut first_three_upper = 0usize;
    let mut already_styled = false;
    for span in spans {
        for word in span.text.split_whitespace() {
            if total_words < 3 {
                if span.uppercase || span.small_caps {
                    already_styled = true;
                }
                for ch in word.chars() {
                    if ch.is_alphabetic() {
                        first_three_alpha += 1;
                        if ch.is_uppercase() {
                            first_three_upper += 1;
                        }
                    }
                }
            }
            total_words += 1;
            if total_words >= 4 {
                break;
            }
        }
        if total_words >= 4 {
            break;
        }
    }

    if total_words < 4 || already_styled {
        return None;
    }
    if first_three_alpha > 0 && first_three_upper == first_three_alpha {
        return None;
    }

    let mut out = Vec::with_capacity(spans.len() + 1);
    let mut words_marked = 0usize;

    for span in spans {
        if words_marked >= 3 || span.superscript || span.subscript {
            out.push(span.clone());
            continue;
        }

        let mut split_byte: Option<usize> = None;
        let mut in_word = false;
        for (idx, ch) in span.text.char_indices() {
            if ch.is_whitespace() {
                if in_word {
                    words_marked += 1;
                    in_word = false;
                    if words_marked == 3 {
                        split_byte = Some(idx);
                        break;
                    }
                }
            } else {
                in_word = true;
            }
        }
        if in_word && split_byte.is_none() {
            words_marked += 1;
            if words_marked == 3 {
                split_byte = Some(span.text.len());
            }
        }

        if let Some(sb) = split_byte {
            let mut head = span.clone();
            head.text = span.text[..sb].to_string();
            head.small_caps = true;
            out.push(head);
            if sb < span.text.len() {
                let mut tail = span.clone();
                tail.text = span.text[sb..].to_string();
                out.push(tail);
            }
        } else {
            let mut whole = span.clone();
            whole.small_caps = true;
            out.push(whole);
        }
    }

    Some(out)
}

/// Optical margin left protrusion in `em` units for leading opening quotation marks.
#[inline]
fn left_protrusion_em(ch: char) -> f32 {
    match ch {
        '“' | '«' | '"' => 0.35,
        '‘' => 0.26,
        _ => 0.0,
    }
}

/// Optical margin right protrusion in `em` units for trailing punctuation.
#[inline]
fn right_protrusion_em(ch: char) -> f32 {
    match ch {
        '.' | ',' => 0.30,
        '-' | '–' | '—' | ';' | ':' => 0.35,
        '”' | '’' | '»' | '"' => 0.42,
        _ => 0.0,
    }
}

/// Build Knuth-Plass items for a text block, break into optimal lines, apply Hermann Zapf `hz`
/// micro-scaling and optical margin alignment, and position glyph runs.
#[allow(clippy::too_many_arguments)]
fn layout_text_block<'a>(
    spans: &[StyledSpan],
    style: &BlockStyle,
    fonts: &'a FontStore,
    settings: &ReaderSettings,
    hyphenator: Option<&ParagraphHyphenator>,
    content_x: f32,
    content_w: f32,
    use_justify: bool,
    allow_embedded_font: bool,
    shape_session: &mut ShapeSession<'a>,
) -> Vec<UnpositionedLine> {
    let base_px = settings.font_size_px.max(12.0);
    let block_font_px = (base_px * style.font_size_em.max(0.5)).min(96.0);
    let left_margin = (style.margin_left_em * base_px).clamp(0.0, content_w * 0.4);
    let right_margin = (style.margin_right_em * base_px).clamp(0.0, content_w * 0.4);
    let block_x = content_x + left_margin;
    let block_w = (content_w - left_margin - right_margin).max(80.0);
    let first_indent = if matches!(style.align, TextAlign::Center | TextAlign::Right) {
        0.0
    } else {
        (style.text_indent_em * block_font_px).clamp(0.0, block_w * 0.35)
    };

    // Strict publishing typography: never hyphenate centered or right-aligned text.
    let active_hyphenator = if settings.hyphenate
        && matches!(style.align, TextAlign::Justify | TextAlign::Left)
    {
        hyphenator
    } else {
        None
    };

    let mut fragments: Vec<ShapedBoxFragment> = Vec::new();
    let mut items: Vec<KpItem> = Vec::new();

    for span in spans {
        let requested_family = if allow_embedded_font {
            span.font_family
                .as_deref()
                .or(style.font_family.as_deref())
        } else {
            None
        };
        let check_text = if span.uppercase || style.uppercase || span.small_caps {
            span.text.to_uppercase()
        } else {
            span.text.clone()
        };
        let (span_family, font_bytes) = if let Some(pref) = requested_family {
            if let Some(bytes) =
                fonts.resolve_exact_for_text(pref, span.bold, span.italic, &check_text)
            {
                (Some(pref), bytes)
            } else if let Some(bytes) =
                fonts.resolve(None, &settings.font_family, span.bold, span.italic)
            {
                (None, bytes)
            } else {
                continue;
            }
        } else if let Some(bytes) =
            fonts.resolve(None, &settings.font_family, span.bold, span.italic)
        {
            (None, bytes)
        } else {
            continue;
        };

        let mut span_font_px =
            (block_font_px * span.font_size_em.unwrap_or(1.0).max(0.5)).min(96.0);
        let y_offset = if span.superscript {
            span_font_px = (span_font_px * 0.70).max(9.0);
            -0.35 * block_font_px
        } else if span.subscript {
            span_font_px = (span_font_px * 0.70).max(9.0);
            0.20 * block_font_px
        } else {
            0.0
        };

        let letter_spacing_px =
            span.letter_spacing_em.unwrap_or(style.letter_spacing_em) * span_font_px;

        let space_w =
            shape_session.measure_space_width(font_bytes, span_font_px) + letter_spacing_px.max(0.0);
        let glue_stretch = space_w * 0.55;
        let glue_shrink = space_w * 0.33;

        let native_smcp = span.small_caps && !span.uppercase && font_has_small_caps(font_bytes);

        // Handle explicit `\n` line breaks inside spans
        let sub_lines: Vec<&str> = span.text.split('\n').collect();
        for (sub_idx, sub) in sub_lines.iter().enumerate() {
            if sub_idx > 0 {
                // Forced break from `<br>`
                items.push(KpItem::Glue {
                    width: 0.0,
                    stretch: 10_000.0,
                    shrink: 0.0,
                });
                items.push(KpItem::Penalty {
                    width: 0.0,
                    penalty: FORCED_BREAK_PENALTY,
                    flagged: false,
                    hyphen_fragment_idx: None,
                });
            }

            let mut chars_iter = sub.char_indices().peekable();
            while let Some(&(start, ch)) = chars_iter.peek() {
                if ch.is_whitespace() {
                    while let Some(&(_, c)) = chars_iter.peek() {
                        if c.is_whitespace() {
                            chars_iter.next();
                        } else {
                            break;
                        }
                    }
                    // Emit inter-word glue only if we have a preceding box
                    if matches!(items.last(), Some(KpItem::Box { .. })) {
                        items.push(KpItem::Glue {
                            width: space_w,
                            stretch: glue_stretch,
                            shrink: glue_shrink,
                        });
                    }
                } else {
                    let mut end = start;
                    while let Some(&(idx, c)) = chars_iter.peek() {
                        if c.is_whitespace() {
                            break;
                        }
                        end = idx + c.len_utf8();
                        chars_iter.next();
                    }
                    let raw_word = &sub[start..end];
                    let word_text = if span.uppercase || style.uppercase {
                        raw_word.to_uppercase()
                    } else {
                        raw_word.to_string()
                    };

                    // Small caps: use native OpenType `smcp` if supported, else synthetic 0.82x uppercase
                    let (effective_word, effective_px, use_ot_smcp) =
                        if span.small_caps && !span.uppercase {
                            if native_smcp {
                                (word_text, span_font_px, true)
                            } else {
                                (word_text.to_uppercase(), span_font_px * 0.82, false)
                            }
                        } else {
                            (word_text, span_font_px, false)
                        };

                    // Hyphenate word if enabled (never hyphenate superscript/subscript)
                    let breaks = if span.superscript || span.subscript {
                        Vec::new()
                    } else {
                        active_hyphenator
                            .map(|h| h.break_indices(&effective_word))
                            .unwrap_or_default()
                    };

                    if breaks.is_empty() {
                        let shaped = shape_session.shape_text_with_features(
                            font_bytes,
                            &effective_word,
                            effective_px,
                            letter_spacing_px,
                            use_ot_smcp,
                        );
                        let frag_idx = fragments.len();
                        fragments.push(ShapedBoxFragment {
                            font_family: span_family.map(|s| s.to_string()),
                            bold: span.bold,
                            italic: span.italic,
                            underline: span.underline,
                            strikethrough: span.strikethrough,
                            font_size_px: effective_px,
                            y_offset,
                            glyphs: shaped.glyphs,
                            width: shaped.width,
                            first_char: effective_word.chars().next(),
                            last_char: effective_word.chars().last(),
                            footnote_id: span.footnote_id.clone(),
                        });
                        items.push(KpItem::Box {
                            width: shaped.width,
                            fragment_idx: frag_idx,
                        });
                    } else {
                        let hyphen_shaped = shape_session.shape_text_with_features(
                            font_bytes,
                            "-",
                            effective_px,
                            0.0,
                            false,
                        );
                        let hyp_frag_idx = fragments.len();
                        fragments.push(ShapedBoxFragment {
                            font_family: span_family.map(|s| s.to_string()),
                            bold: span.bold,
                            italic: span.italic,
                            underline: span.underline,
                            strikethrough: span.strikethrough,
                            font_size_px: effective_px,
                            y_offset,
                            glyphs: hyphen_shaped.glyphs,
                            width: hyphen_shaped.width,
                            first_char: Some('-'),
                            last_char: Some('-'),
                            footnote_id: None,
                        });

                        let mut prev_b = 0;
                        for &b in &breaks {
                            let syllable = &effective_word[prev_b..b];
                            let shaped = shape_session.shape_text_with_features(
                                font_bytes,
                                syllable,
                                effective_px,
                                letter_spacing_px,
                                use_ot_smcp,
                            );
                            let frag_idx = fragments.len();
                            fragments.push(ShapedBoxFragment {
                                font_family: span_family.map(|s| s.to_string()),
                                bold: span.bold,
                                italic: span.italic,
                                underline: span.underline,
                                strikethrough: span.strikethrough,
                                font_size_px: effective_px,
                                y_offset,
                                glyphs: shaped.glyphs,
                                width: shaped.width,
                                first_char: syllable.chars().next(),
                                last_char: syllable.chars().last(),
                                footnote_id: span.footnote_id.clone(),
                            });
                            items.push(KpItem::Box {
                                width: shaped.width,
                                fragment_idx: frag_idx,
                            });
                            items.push(KpItem::Penalty {
                                width: hyphen_shaped.width,
                                penalty: HYPHEN_PENALTY,
                                flagged: true,
                                hyphen_fragment_idx: Some(hyp_frag_idx),
                            });
                            prev_b = b;
                        }
                        let tail = &effective_word[prev_b..];
                        let shaped = shape_session.shape_text_with_features(
                            font_bytes,
                            tail,
                            effective_px,
                            letter_spacing_px,
                            use_ot_smcp,
                        );
                        let frag_idx = fragments.len();
                        fragments.push(ShapedBoxFragment {
                            font_family: span_family.map(|s| s.to_string()),
                            bold: span.bold,
                            italic: span.italic,
                            underline: span.underline,
                            strikethrough: span.strikethrough,
                            font_size_px: effective_px,
                            y_offset,
                            glyphs: shaped.glyphs,
                            width: shaped.width,
                            first_char: tail.chars().next(),
                            last_char: tail.chars().last(),
                            footnote_id: span.footnote_id.clone(),
                        });
                        items.push(KpItem::Box {
                            width: shaped.width,
                            fragment_idx: frag_idx,
                        });
                    }
                }
            }
        }
    }

    if items.is_empty() {
        return Vec::new();
    }

    // Strip trailing glue before appending paragraph finishing glue + forced break
    while matches!(items.last(), Some(KpItem::Glue { .. })) {
        items.pop();
    }
    if items.is_empty() {
        return Vec::new();
    }

    // Finishing glue (infinite stretch) + forced break penalty
    items.push(KpItem::Glue {
        width: 0.0,
        stretch: 10_000.0,
        shrink: 0.0,
    });
    items.push(KpItem::Penalty {
        width: 0.0,
        penalty: FORCED_BREAK_PENALTY,
        flagged: false,
        hyphen_fragment_idx: None,
    });

    let line_breaks = break_lines_with_em(
        &items,
        |line_idx| {
            if line_idx == 0 {
                (block_w - first_indent).max(60.0)
            } else {
                block_w
            }
        },
        use_justify,
        block_font_px,
    );

    let total_breaks = line_breaks.len();
    let mut out_lines = Vec::with_capacity(total_breaks);

    for (line_idx, lb) in line_breaks.iter().enumerate() {
        let indent = if line_idx == 0 { first_indent } else { 0.0 };
        let avail_w = (block_w - indent).max(60.0);
        let scale_x = lb.scale_x;

        // Trim trailing glue/penalties from the visual content of this line
        let mut vis_end = lb.end_item;
        while vis_end > lb.start_item && !matches!(items[vis_end], KpItem::Box { .. }) {
            vis_end -= 1;
        }

        // Identify first and last box fragments for Optical Margin Alignment (hanging punctuation)
        let first_box_frag = items[lb.start_item..=vis_end].iter().find_map(|it| match *it {
            KpItem::Box { fragment_idx, .. } => Some(&fragments[fragment_idx]),
            _ => None,
        });
        let last_box_frag = items[lb.start_item..=vis_end]
            .iter()
            .rev()
            .find_map(|it| match *it {
                KpItem::Box { fragment_idx, .. } => Some(&fragments[fragment_idx]),
                _ => None,
            });

        let is_justified_body_line = use_justify
            && line_idx + 1 < total_breaks
            && !matches!(
                items[lb.end_item],
                KpItem::Penalty { penalty, .. } if penalty <= FORCED_BREAK_PENALTY
            );

        // Left optical overhang (opening quotes on non-indented left/justified lines)
        let left_hang = if matches!(style.align, TextAlign::Left | TextAlign::Justify)
            && indent < 0.5
        {
            first_box_frag
                .and_then(|f| f.first_char)
                .map(|c| left_protrusion_em(c) * block_font_px)
                .unwrap_or(0.0)
        } else {
            0.0
        };

        // Right optical overhang (hyphens & trailing punctuation on justified lines)
        let right_hang = if is_justified_body_line {
            if let Some(hyp_idx) = lb.hyphen_fragment_idx {
                fragments[hyp_idx].width * 0.72
            } else {
                last_box_frag
                    .and_then(|f| f.last_char)
                    .map(|c| right_protrusion_em(c) * block_font_px)
                    .unwrap_or(0.0)
            }
        } else {
            0.0
        };

        // Compute rendered width & count inter-word glues on this line
        let mut line_w = 0.0_f32;
        let mut glue_count = 0usize;
        for item in &items[lb.start_item..=vis_end] {
            match *item {
                KpItem::Box { width, .. } => line_w += width * scale_x,
                KpItem::Glue {
                    width,
                    stretch,
                    shrink,
                } => {
                    let adj = if lb.adjustment_ratio >= 0.0 {
                        width + lb.adjustment_ratio * stretch
                    } else {
                        (width + lb.adjustment_ratio * shrink).max(width * 0.5)
                    };
                    line_w += adj;
                    if width > 0.5 {
                        glue_count += 1;
                    }
                }
                KpItem::Penalty { .. } => {}
            }
        }
        if let Some(hyp_idx) = lb.hyphen_fragment_idx {
            line_w += fragments[hyp_idx].width * scale_x;
        }

        // Extra per-glue optical margin distribution so right edge aligns razor-straight
        let optical_extra_per_glue = if is_justified_body_line && glue_count > 0 {
            (left_hang + right_hang) / glue_count as f32
        } else {
            0.0
        };

        // Compute starting x based on alignment (with left optical margin protrusion)
        let start_x = match style.align {
            TextAlign::Center => block_x + indent + ((avail_w - line_w) * 0.5).max(0.0),
            TextAlign::Right => block_x + indent + (avail_w - line_w).max(0.0),
            TextAlign::Left | TextAlign::Justify => (block_x + indent - left_hang).max(4.0),
        };

        let mut runs: Vec<PositionedGlyphRun> = Vec::new();
        let mut line_fn_ids: Vec<String> = Vec::new();
        let mut line_fn_spans: Vec<LineFootnoteSpan> = Vec::new();
        let mut pen_x = start_x;

        for item in &items[lb.start_item..=vis_end] {
            match *item {
                KpItem::Box { fragment_idx, .. } => {
                    let frag = &fragments[fragment_idx];
                    let scaled_w = frag.width * scale_x;
                    if let Some(ref fn_id) = frag.footnote_id {
                        if !line_fn_ids.contains(fn_id) {
                            line_fn_ids.push(fn_id.clone());
                        }
                        if let Some(last) = line_fn_spans.last_mut().filter(|s| s.id == *fn_id) {
                            let new_end = pen_x + scaled_w;
                            last.width = (new_end - last.x).max(last.width);
                        } else {
                            line_fn_spans.push(LineFootnoteSpan {
                                id: fn_id.clone(),
                                x: pen_x,
                                width: scaled_w,
                                y_offset: frag.y_offset,
                                font_size_px: frag.font_size_px,
                            });
                        }
                    }
                    runs.push(PositionedGlyphRun {
                        x: pen_x,
                        y_offset: frag.y_offset,
                        scale_x,
                        font_family: frag.font_family.clone(),
                        bold: frag.bold,
                        italic: frag.italic,
                        underline: frag.underline,
                        strikethrough: frag.strikethrough,
                        font_size_px: frag.font_size_px,
                        width: scaled_w,
                        glyphs: frag.glyphs.clone(),
                    });
                    pen_x += scaled_w;
                }
                KpItem::Glue {
                    width,
                    stretch,
                    shrink,
                } => {
                    let adj = if lb.adjustment_ratio >= 0.0 {
                        width + lb.adjustment_ratio * stretch
                    } else {
                        (width + lb.adjustment_ratio * shrink).max(width * 0.5)
                    };
                    let extra = if width > 0.5 {
                        optical_extra_per_glue
                    } else {
                        0.0
                    };
                    pen_x += adj + extra;
                }
                KpItem::Penalty { .. } => {}
            }
        }

        if let Some(hyp_idx) = lb.hyphen_fragment_idx {
            let frag = &fragments[hyp_idx];
            let scaled_w = frag.width * scale_x;
            runs.push(PositionedGlyphRun {
                x: pen_x,
                y_offset: frag.y_offset,
                scale_x,
                font_family: frag.font_family.clone(),
                bold: frag.bold,
                italic: frag.italic,
                underline: frag.underline,
                strikethrough: frag.strikethrough,
                font_size_px: frag.font_size_px,
                width: scaled_w,
                glyphs: frag.glyphs.clone(),
            });
        }

        if !runs.is_empty() {
            out_lines.push(UnpositionedLine {
                x: start_x,
                runs,
                footnote_ids: line_fn_ids,
                footnote_spans: line_fn_spans,
            });
        }
    }

    out_lines
}

/// Render a paginated `RenderedPage` into an 8-bit grayscale `GrayBuffer`.
///
/// Clears `buf` to paper white (`255`), draws rules, grayscale dithered images,
/// underline/strikethrough strokes, and cached 300-PPI Carta perceptual L* glyphs
/// with `hz` horizontal micro-scaling and dark-mode irradiation compensation.
pub fn render_page(
    page: &RenderedPage,
    fonts: &FontStore,
    settings: &ReaderSettings,
    buf: &mut GrayBuffer,
) {
    // Paper white background (0 = black ink, 255 = white paper; Dark Mode inverts on flush)
    buf.fill(255);

    // 1. Render horizontal rules (including printed-book footnote hairlines)
    for rule in &page.rules {
        draw_horizontal_stroke(buf, rule.x, rule.y, rule.width, rule.thickness, 64);
    }

    // 1b. Render vertical rules (editorial blockquote accent bars & landscape 2-column center divider)
    for vrule in &page.vertical_rules {
        draw_vertical_stroke(buf, vrule.x, vrule.y, vrule.thickness, vrule.width, 140);
    }

    // 2. Render embedded images (converted to 8-bit grayscale + 4-bit Floyd-Steinberg dither)
    for img_item in &page.images {
        if let Ok(decoded) = image::load_from_memory(&img_item.bytes) {
            let resized = decoded
                .resize_exact(img_item.width, img_item.height, FilterType::Triangle)
                .to_luma8();
            let bw = buf.width as i32;
            let bh = buf.height as i32;
            for (iy, row) in resized.rows().enumerate() {
                let py = img_item.y + iy as i32;
                if py < 0 || py >= bh {
                    continue;
                }
                for (ix, pixel) in row.enumerate() {
                    let px = img_item.x + ix as i32;
                    if px < 0 || px >= bw {
                        continue;
                    }
                    buf.set_pixel(px as u32, py as u32, pixel.0[0]);
                }
            }
            let dx = img_item.x.max(0) as u32;
            let dy = img_item.y.max(0) as u32;
            buf.dither_4bit_rect(dx, dy, img_item.width, img_item.height);
        }
    }

    // 3. Render shaped glyph runs using cached 300-PPI Carta rasterization + hz micro-scaling
    let mut scale_ctx = ScaleContext::new();

    for line in &page.lines {
        for run in &line.runs {
            let Some(font_bytes) = fonts.resolve(
                run.font_family.as_deref(),
                &settings.font_family,
                run.bold,
                run.italic,
            ) else {
                continue;
            };

            let run_baseline = line.baseline_y + run.y_offset;
            let scale_x = run.scale_x;
            let mut pen_x = run.x;

            for glyph in &run.glyphs {
                rasterize_glyph_hz(
                    &mut scale_ctx,
                    font_bytes,
                    glyph.glyph_id,
                    run.font_size_px,
                    scale_x,
                    pen_x + glyph.x_offset * scale_x,
                    run_baseline - glyph.y_offset,
                    settings.bold_level,
                    settings.dark_mode,
                    0, // Black ink
                    buf,
                );
                pen_x += glyph.x_advance * scale_x;
            }

            // Crisp 1.5px underline / strikethrough strokes
            if run.underline && run.width > 0.5 {
                let uy = run_baseline + run.font_size_px * 0.14;
                draw_horizontal_stroke(buf, run.x, uy, run.width, 1.5, 32);
            }
            if run.strikethrough && run.width > 0.5 {
                let sy = run_baseline - run.font_size_px * 0.28;
                draw_horizontal_stroke(buf, run.x, sy, run.width, 1.5, 32);
            }
        }
    }
}

#[inline]
fn draw_horizontal_stroke(
    buf: &mut GrayBuffer,
    x: f32,
    y: f32,
    width: f32,
    thickness: f32,
    gray: u8,
) {
    let x0 = x.round().max(0.0) as u32;
    let x1 = (x + width).round().min(buf.width as f32) as u32;
    let y0 = y.round().max(0.0) as u32;
    let y1 = (y + thickness.max(1.0)).round().min(buf.height as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            buf.set_pixel(px, py, gray);
        }
    }
}

#[inline]
fn draw_vertical_stroke(
    buf: &mut GrayBuffer,
    x: f32,
    y: f32,
    thickness: f32,
    height: f32,
    gray: u8,
) {
    let x0 = x.round().max(0.0) as u32;
    let x1 = (x + thickness.max(1.0)).round().min(buf.width as f32) as u32;
    let y0 = y.round().max(0.0) as u32;
    let y1 = (y + height).round().min(buf.height as f32) as u32;
    for py in y0..y1 {
        for px in x0..x1 {
            buf.set_pixel(px, py, gray);
        }
    }
}
