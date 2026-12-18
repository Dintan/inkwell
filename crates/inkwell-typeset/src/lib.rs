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
use shaper::{font_cap_height_ratio, font_has_small_caps, rasterize_glyph_hz, ShapeSession};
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

/// Interactive tappable internal hyperlink anchor recorded on a paginated page.
#[derive(Debug, Clone)]
pub struct LinkAnchor {
    pub rect: inkwell_core::Rect,
    pub href: String,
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
    pub ornaments: Vec<PositionedOrnament>,
    pub footnotes: Vec<FootnoteAnchor>,
    pub link_anchors: Vec<LinkAnchor>,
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

/// A positioned horizontal rule (e.g. footnote hairline separator) on a page.
#[derive(Debug, Clone)]
pub struct PositionedRule {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub thickness: f32,
}

/// A positioned fine-press scene-break fleuron ornament (flanked 1px hairlines + 7×7 diamond).
#[derive(Debug, Clone, Copy)]
pub struct PositionedOrnament {
    pub center_x: f32,
    pub center_y: f32,
    pub max_width: f32,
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
    link_href: Option<String>,
}

#[derive(Debug, Clone)]
struct LineFootnoteSpan {
    id: String,
    x: f32,
    width: f32,
    y_offset: f32,
    font_size_px: f32,
}

#[derive(Debug, Clone)]
struct LineLinkSpan {
    x: f32,
    width: f32,
    y_offset: f32,
    font_px: f32,
    href: String,
}

struct DropCapRun {
    font_size_px: f32,
    width: f32,
    glyphs: Vec<PositionedGlyph>,
}

#[derive(Debug, Clone, Copy, Default)]
struct BlockIndentMode {
    /// Sunk 2-line drop-cap indent applied to lines 0 and 1.
    drop_cap_lines_0_1: Option<f32>,
    /// Poetic/verse hanging indent applied to wrapped continuation lines (`line_idx >= 1`).
    verse_hanging_indent: Option<f32>,
}

struct UnpositionedLine {
    x: f32,
    runs: Vec<PositionedGlyphRun>,
    footnote_ids: Vec<String>,
    footnote_spans: Vec<LineFootnoteSpan>,
    link_spans: Vec<LineLinkSpan>,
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
    let content_w = (width as f32 - 2.0 * margin_x).max(120.0);
    let content_top = margin_y;
    let content_bottom = (height as f32 - margin_y).max(content_top + 120.0);
    let base_font_px = settings.font_size_px.max(12.0);
    let base_line_h = base_font_px * settings.line_height.max(1.0);

    // 2-column hardcover spread when in landscape and `landscape_two_column` is enabled;
    // otherwise a single centered page (both in portrait and in landscape 1-Page mode).
    let is_landscape = width > height;
    let two_col = is_landscape && settings.landscape_two_column;
    let num_cols: usize = if two_col { 2 } else { 1 };
    let col_gap: f32 = if two_col { 64.0 } else { 0.0 };
    let col_w: f32 = if two_col {
        ((content_w - col_gap) * 0.5).max(120.0)
    } else {
        content_w
    };
    let content_x = if two_col {
        margin_x
    } else {
        ((width as f32 - col_w) * 0.5).max(0.0)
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
        ornaments: Vec::new(),
        footnotes: Vec::new(),
        link_anchors: Vec::new(),
    };
    let mut cur_col: usize = 0;
    let mut cursor_y = content_top;
    let mut page_fn = PageFootnotes::default();

    let record_link_anchors = |cur: &mut RenderedPage,
                               link_spans: &[LineLinkSpan],
                               col_dx: f32,
                               baseline_y: f32| {
        for lspan in link_spans {
            let run_x = lspan.x + col_dx;
            let run_baseline = baseline_y + lspan.y_offset;
            let top_y = run_baseline - lspan.font_px * 0.85;
            let bot_y = run_baseline + lspan.font_px * 0.25;
            let rx0 = (run_x - 8.0).floor().max(0.0) as u32;
            let ry0 = (top_y - 4.0).floor().max(0.0) as u32;
            let rx1 = (run_x + lspan.width + 8.0)
                .ceil()
                .min(width as f32)
                .max(rx0 as f32) as u32;
            let ry1 = (bot_y + 4.0)
                .ceil()
                .min(height as f32)
                .max(ry0 as f32) as u32;
            cur.link_anchors.push(LinkAnchor {
                rect: inkwell_core::Rect {
                    x: rx0,
                    y: ry0,
                    w: rx1.saturating_sub(rx0),
                    h: ry1.saturating_sub(ry0),
                },
                href: lspan.href.clone(),
            });
        }
    };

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
                let baseline_y = fn_y + fn_ascent;
                record_link_anchors(cur, &line.link_spans, col_dx, baseline_y);
                cur.lines.push(PositionedLine {
                    x: line.x,
                    baseline_y,
                    runs: line.runs,
                });
                fn_y += fn_line_h;
            }
            pfn.seen_ids.clear();
            pfn.reserved_h = 0.0;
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
        if !cur.lines.is_empty()
            || !cur.images.is_empty()
            || !cur.rules.is_empty()
            || !cur.ornaments.is_empty()
        {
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
                    ornaments: Vec::new(),
                    footnotes: Vec::new(),
                    link_anchors: Vec::new(),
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
    let mut after_visual_break = false;
    let mut seen_heading = false;
    let mut chapter_opening_consumed = false;
    let body_h = (content_bottom - content_top).max(1.0);
    let blocks = &chapter.blocks;
    for (block_idx, block) in blocks.iter().enumerate() {
        match block {
            Block::Heading { style, spans, .. } => {
                after_heading = true;
                after_visual_break = true;
                seen_heading = true;
                let at_chapter_page0_top = pages.is_empty()
                    && cur_col == 0
                    && cursor_y <= content_top + 1.0
                    && cur_page.lines.is_empty()
                    && cur_page.images.is_empty()
                    && cur_page.rules.is_empty()
                    && cur_page.ornaments.is_empty();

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
                    BlockIndentMode::default(),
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
                let top_gap = if cursor_y > content_top + 1.0 {
                    style.margin_top_em.max(0.4).min(4.0) * base_font_px
                } else if at_chapter_page0_top {
                    let sink_ratio = if is_landscape { 0.10 } else { 0.16 };
                    let desired_sink = body_h * sink_ratio;
                    let max_sink = (effective_bottom
                        - content_top
                        - heading_total_h
                        - heading_bottom_gap
                        - follow_min_h)
                        .max(0.0);
                    desired_sink.min(max_sink)
                } else if style.margin_top_em >= 1.5 {
                    (style.margin_top_em * 0.75).min(3.5) * base_font_px
                } else {
                    0.0
                };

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
                    record_link_anchors(&mut cur_page, &line.link_spans, col_dx, baseline_y);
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
                let suppress_first_indent = after_visual_break;
                after_heading = false;
                after_visual_break = false;

                // Treat short centered scene-break paragraphs (e.g. "* * *", "***", "---", "* * * *")
                // as a crisp fine-press fleuron ornament rather than raw asterisks/dashes.
                if style.align == TextAlign::Center
                    && spans.iter().all(|s| s.footnote_id.is_none())
                {
                    let combined: String = spans.iter().map(|s| s.text.as_str()).collect();
                    if is_scene_break_marker(combined.trim()) {
                        after_visual_break = true;
                        let gap = base_line_h * 0.75;
                        let eff_bottom = content_bottom - page_fn.reserved_h;
                        if cursor_y + gap * 2.0 + base_line_h * 0.9 > eff_bottom
                            && cursor_y > content_top + 1.0
                        {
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
                        cur_page.ornaments.push(PositionedOrnament {
                            center_x: col_x_for(cur_col) + col_w * 0.5,
                            center_y: cursor_y + base_line_h * 0.45,
                            max_width: col_w,
                        });
                        cursor_y += base_line_h * 0.9 + gap;
                        continue;
                    }
                }

                let is_blockquote = is_blockquote_style(style);
                let is_regular_prose = !style.uppercase
                    && !is_blockquote
                    && matches!(style.align, TextAlign::Justify | TextAlign::Left)
                    && style.font_size_em >= 0.85;
                // Standard Ebooks Manual of Style: any prose paragraph immediately following
                // a heading, scene break, horizontal rule, or illustration must be flush-left.
                let mut adjusted_style = None;
                let style: &BlockStyle = if suppress_first_indent
                    && is_regular_prose
                    && style.text_indent_em > 0.0
                {
                    let mut s = style.clone();
                    s.text_indent_em = 0.0;
                    adjusted_style.insert(s)
                } else {
                    style
                };
                let is_chapter_opening =
                    seen_heading && !chapter_opening_consumed && is_regular_prose;
                if is_chapter_opening {
                    chapter_opening_consumed = true;
                }
                let want_opening_smcp = is_opening_para || is_chapter_opening;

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

                // Allow embedded display fonts on centered, uppercase, enlarged, tracked, or
                // unindented small/display-spaced title/lead-in paragraphs (e.g. Demon in White's
                // `SILENCE.` and Shogun's `THE` / `CHRONOLOGY`), while letting the user's chosen
                // reading font control normal body prose.
                let allow_embedded_font = style.align == TextAlign::Center
                    || style.uppercase
                    || style.font_size_em >= 1.08
                    || style.letter_spacing_em >= 0.04
                    || (style.font_family.is_some()
                        && (style.margin_top_em >= 1.5
                            || (style.font_size_em <= 0.90 && style.align != TextAlign::Justify)
                            || (style.text_indent_em == 0.0 && style.font_size_em <= 0.85)));
                let active_hyphenator = if allow_hyphenate {
                    hyphenator.as_ref()
                } else {
                    None
                };

                let next_is_blockquote = matches!(
                    blocks.get(block_idx + 1),
                    Some(Block::Paragraph { style: ns, .. }) if is_blockquote_style(ns)
                );

                let (mut drop_cap_info, laid_out) = if is_blockquote {
                    (
                        None,
                        layout_blockquote_paragraph(
                            spans,
                            style,
                            fonts,
                            settings,
                            active_hyphenator,
                            content_x,
                            col_w,
                            use_justify,
                            allow_embedded_font,
                            para_font_px,
                            next_is_blockquote,
                            &mut shape_session,
                        ),
                    )
                } else if is_chapter_opening {
                    if let Some((dc_run, dc_lines)) = prepare_chapter_opening_drop_cap(
                        spans,
                        style,
                        fonts,
                        settings,
                        active_hyphenator,
                        content_x,
                        col_w,
                        use_justify,
                        para_font_px,
                        para_line_h,
                        &mut shape_session,
                    ) {
                        (Some(dc_run), dc_lines)
                    } else {
                        let opening_spans = if want_opening_smcp {
                            apply_opening_small_caps(spans, style)
                        } else {
                            None
                        };
                        let effective_spans: &[StyledSpan] =
                            opening_spans.as_deref().unwrap_or(spans);
                        (
                            None,
                            layout_text_block(
                                effective_spans,
                                style,
                                fonts,
                                settings,
                                active_hyphenator,
                                content_x,
                                col_w,
                                use_justify,
                                allow_embedded_font,
                                BlockIndentMode::default(),
                                &mut shape_session,
                            ),
                        )
                    }
                } else {
                    let opening_spans = if want_opening_smcp {
                        apply_opening_small_caps(spans, style)
                    } else {
                        None
                    };
                    let effective_spans: &[StyledSpan] = opening_spans.as_deref().unwrap_or(spans);
                    (
                        None,
                        layout_text_block(
                            effective_spans,
                            style,
                            fonts,
                            settings,
                            active_hyphenator,
                            content_x,
                            col_w,
                            use_justify,
                            allow_embedded_font,
                            BlockIndentMode::default(),
                            &mut shape_session,
                        ),
                    )
                };

                let total_lines = laid_out.len();
                if total_lines == 0 {
                    continue;
                }

                let bq_left_margin = (style.margin_left_em * base_font_px).clamp(0.0, col_w * 0.4);
                let bq_bar_offset = (bq_left_margin - 16.0).max(bq_left_margin * 0.4);

                // Orphan control: never leave a single orphan line of a multi-line paragraph at page bottom
                // (and keep both lines of a 2-line sunk drop cap together on the same column/page).
                let eff_bottom_start = content_bottom - page_fn.reserved_h;
                let fit_at_start = ((eff_bottom_start - (cursor_y + top_gap)) / para_line_h)
                    .floor()
                    .max(0.0) as usize;
                let need_orphan_break = if drop_cap_info.is_some() && total_lines >= 2 {
                    let mut first_two_fn_ids: Vec<String> = laid_out[0].footnote_ids.clone();
                    for id in &laid_out[1].footnote_ids {
                        if !first_two_fn_ids.contains(id) {
                            first_two_fn_ids.push(id.clone());
                        }
                    }
                    let (fn_h_01, _) = collect_pending_footnotes_for_ids(
                        &first_two_fn_ids,
                        chapter,
                        &page_fn.seen_ids,
                        page_fn.lines.is_empty(),
                        fonts,
                        settings,
                        hyphenator.as_ref(),
                        content_x,
                        col_w,
                        base_line_h,
                        fn_line_h,
                        &mut shape_session,
                    );
                    cursor_y + top_gap + para_line_h * 2.0 + fn_h_01 > eff_bottom_start
                } else {
                    total_lines >= 2 && fit_at_start < 2
                };
                if need_orphan_break && cursor_y > content_top + 1.0 {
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
                    let (pending_add_h, pending_fn_lines) = collect_pending_footnotes_for_ids(
                        &line.footnote_ids,
                        chapter,
                        &page_fn.seen_ids,
                        page_fn.lines.is_empty(),
                        fonts,
                        settings,
                        hyphenator.as_ref(),
                        content_x,
                        col_w,
                        base_line_h,
                        fn_line_h,
                        &mut shape_session,
                    );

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
                    record_link_anchors(&mut cur_page, &line.link_spans, col_dx, baseline_y);

                    // Place the sunk 2-line drop cap onto line 1 (baseline sits on line 2's baseline)
                    if line_idx == 1 {
                        if let Some(dc) = drop_cap_info.take() {
                            let dc_x = col_x_for(cur_col)
                                + (style.margin_left_em * base_font_px).clamp(0.0, col_w * 0.4);
                            line.runs.insert(
                                0,
                                PositionedGlyphRun {
                                    x: dc_x,
                                    y_offset: 0.0,
                                    scale_x: 1.0,
                                    font_family: None,
                                    bold: false,
                                    italic: false,
                                    underline: false,
                                    strikethrough: false,
                                    font_size_px: dc.font_size_px,
                                    width: dc.width,
                                    glyphs: dc.glyphs,
                                },
                            );
                            line.x = line.x.min(dc_x);
                        }
                    }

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
                after_visual_break = true;
                let trimmed = symbol.trim();
                if trimmed.is_empty() || is_scene_break_marker(trimmed) {
                    let gap = base_line_h * 0.75;
                    let eff_bottom = content_bottom - page_fn.reserved_h;
                    if cursor_y + gap * 2.0 + base_line_h * 0.9 > eff_bottom
                        && cursor_y > content_top + 1.0
                    {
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
                    cur_page.ornaments.push(PositionedOrnament {
                        center_x: col_x_for(cur_col) + col_w * 0.5,
                        center_y: cursor_y + base_line_h * 0.45,
                        max_width: col_w,
                    });
                    cursor_y += base_line_h * 0.9 + gap;
                    continue;
                }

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
                let laid_out = layout_text_block(
                    &sb_spans,
                    &sb_style,
                    fonts,
                    settings,
                    None,
                    content_x,
                    col_w,
                    false,
                    false,
                    BlockIndentMode::default(),
                    &mut shape_session,
                );
                // If the active body font lacks dingbat glyphs (e.g. .notdef glyph_id 0),
                // render our crisp vector fine-press fleuron ornament so no tofu boxes appear.
                let has_notdef = laid_out
                    .iter()
                    .flat_map(|l| l.runs.iter())
                    .flat_map(|r| r.glyphs.iter())
                    .any(|g| g.glyph_id == 0);
                if has_notdef {
                    cur_page.ornaments.push(PositionedOrnament {
                        center_x: col_x_for(cur_col) + col_w * 0.5,
                        center_y: cursor_y + base_line_h * 0.45,
                        max_width: col_w,
                    });
                    cursor_y += base_line_h * 0.9 + gap;
                    continue;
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
                    let baseline_y = cursor_y + ascent;
                    record_link_anchors(&mut cur_page, &line.link_spans, col_dx, baseline_y);
                    cur_page.lines.push(PositionedLine {
                        x: line.x,
                        baseline_y,
                        runs: line.runs,
                    });
                    cursor_y += base_line_h;
                }
                cursor_y += gap;
            }

            Block::Rule => {
                after_heading = false;
                after_visual_break = true;
                let gap = base_line_h * 0.65;
                let eff_bottom = content_bottom - page_fn.reserved_h;
                if cursor_y + gap * 2.0 + 10.0 > eff_bottom && cursor_y > content_top + 1.0 {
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
                cur_page.ornaments.push(PositionedOrnament {
                    center_x: col_x_for(cur_col) + col_w * 0.5,
                    center_y: cursor_y + 4.0,
                    max_width: col_w,
                });
                cursor_y += gap + 8.0;
            }

            Block::Image { bytes, .. } => {
                after_heading = false;
                after_visual_break = true;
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
        || !cur_page.ornaments.is_empty()
        || pages.is_empty()
    {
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

#[inline]
fn is_blockquote_style(style: &BlockStyle) -> bool {
    style.margin_left_em >= 1.15 && style.align != TextAlign::Center
}

fn plain_text_of_spans(spans: &[StyledSpan]) -> String {
    let mut out = String::new();
    for s in spans {
        out.push_str(&s.text);
    }
    out
}

fn trimmed_char_count(spans: &[StyledSpan]) -> usize {
    plain_text_of_spans(spans).trim().chars().count()
}

/// Extract the first non-whitespace alphabetic character from `spans` for a chapter drop cap,
/// returning `(drop_cap_char, remaining_spans)` or `None` if opening quotes/digits/symbols lead.
fn extract_drop_cap_char(spans: &[StyledSpan]) -> Option<(char, Vec<StyledSpan>)> {
    let mut out = Vec::with_capacity(spans.len());
    let mut found: Option<char> = None;

    for span in spans {
        if found.is_some() {
            out.push(span.clone());
            continue;
        }
        if span.text.trim().is_empty() {
            continue;
        }
        if span.superscript || span.subscript {
            return None;
        }
        let (byte_idx, ch) = span.text.char_indices().find(|(_, c)| !c.is_whitespace())?;
        if !ch.is_alphabetic() {
            return None;
        }
        found = Some(ch);
        let rest = &span.text[byte_idx + ch.len_utf8()..];
        if !rest.is_empty() {
            let mut trimmed_span = span.clone();
            trimmed_span.text = rest.to_string();
            out.push(trimmed_span);
        }
    }

    found.map(|ch| (ch, out))
}

#[allow(clippy::too_many_arguments)]
fn prepare_chapter_opening_drop_cap<'a>(
    spans: &[StyledSpan],
    style: &BlockStyle,
    fonts: &'a FontStore,
    settings: &ReaderSettings,
    hyphenator: Option<&ParagraphHyphenator>,
    content_x: f32,
    col_w: f32,
    use_justify: bool,
    para_font_px: f32,
    para_line_h: f32,
    shape_session: &mut ShapeSession<'a>,
) -> Option<(DropCapRun, Vec<UnpositionedLine>)> {
    if trimmed_char_count(spans) < 60 {
        return None;
    }
    let (dc_ch, stripped_spans) = extract_drop_cap_char(spans)?;
    let dc_font_bytes = fonts.resolve(None, &settings.font_family, false, false)?;

    // Size the drop cap across lines 0 and 1 so its top aligns near line 1's cap-height
    // and its baseline sits squarely on line 2's baseline.
    let cap_ratio = font_cap_height_ratio(dc_font_bytes);
    let body_cap_h = cap_ratio * para_font_px;
    let target_cap_h = para_line_h + body_cap_h;
    let drop_cap_font_px =
        (target_cap_h / cap_ratio).clamp(para_font_px * 2.15, para_font_px * 3.30);

    let dc_text = dc_ch.to_string();
    let dc_shaped = shape_session.shape_text_with_features(
        dc_font_bytes,
        &dc_text,
        drop_cap_font_px,
        0.0,
        false,
    );
    if dc_shaped.glyphs.is_empty()
        || dc_shaped.glyphs[0].glyph_id == 0
        || dc_shaped.width <= 1.0
    {
        return None;
    }

    let gap = (para_font_px * 0.28).round();
    let dc_indent = dc_shaped.width + gap;
    if dc_indent >= col_w * 0.45 || (col_w - dc_indent) < 80.0 {
        return None;
    }

    let opening_spans = apply_opening_small_caps(&stripped_spans, style);
    let effective_spans: &[StyledSpan] = opening_spans.as_deref().unwrap_or(&stripped_spans);
    let laid_out = layout_text_block(
        effective_spans,
        style,
        fonts,
        settings,
        hyphenator,
        content_x,
        col_w,
        use_justify,
        false,
        BlockIndentMode {
            drop_cap_lines_0_1: Some(dc_indent),
            verse_hanging_indent: None,
        },
        shape_session,
    );
    if laid_out.len() < 2 {
        return None;
    }

    Some((
        DropCapRun {
            font_size_px: drop_cap_font_px,
            width: dc_shaped.width,
            glyphs: dc_shaped.glyphs,
        },
        laid_out,
    ))
}

fn split_spans_at_newlines(spans: &[StyledSpan]) -> Vec<Vec<StyledSpan>> {
    let mut lines: Vec<Vec<StyledSpan>> = vec![Vec::new()];
    for span in spans {
        let mut first = true;
        for part in span.text.split('\n') {
            if !first {
                lines.push(Vec::new());
            }
            first = false;
            if !part.is_empty() {
                let mut seg = span.clone();
                seg.text = part.to_string();
                if let Some(cur) = lines.last_mut() {
                    cur.push(seg);
                }
            }
        }
    }
    lines
}

fn is_epigraph_attribution(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.chars().count() >= 55 {
        return false;
    }
    if is_scene_break_marker(trimmed) || !trimmed.chars().any(|c| c.is_alphanumeric()) {
        return false;
    }
    trimmed.starts_with('—') || trimmed.starts_with('–') || trimmed.starts_with("- ")
}

#[allow(clippy::too_many_arguments)]
fn layout_blockquote_paragraph<'a>(
    spans: &[StyledSpan],
    style: &BlockStyle,
    fonts: &'a FontStore,
    settings: &ReaderSettings,
    hyphenator: Option<&ParagraphHyphenator>,
    content_x: f32,
    col_w: f32,
    use_justify: bool,
    allow_embedded_font: bool,
    para_font_px: f32,
    next_is_blockquote: bool,
    shape_session: &mut ShapeSession<'a>,
) -> Vec<UnpositionedLine> {
    let logical_lines: Vec<Vec<StyledSpan>> = split_spans_at_newlines(spans)
        .into_iter()
        .filter(|line| !plain_text_of_spans(line).trim().is_empty())
        .collect();
    if logical_lines.is_empty() {
        return Vec::new();
    }

    let verse_hang = Some((para_font_px * 1.1).min((col_w * 0.35).max(0.0)));
    let layout_attribution = |line_spans: &[StyledSpan], session: &mut ShapeSession<'a>| {
        let mut attr_style = style.clone();
        attr_style.align = TextAlign::Right;
        attr_style.text_indent_em = 0.0;
        let italic_spans: Vec<StyledSpan> = line_spans
            .iter()
            .map(|s| {
                let mut c = s.clone();
                c.italic = true;
                c
            })
            .collect();
        layout_text_block(
            &italic_spans,
            &attr_style,
            fonts,
            settings,
            None,
            content_x,
            col_w,
            false,
            allow_embedded_font,
            BlockIndentMode::default(),
            session,
        )
    };

    let line_count = logical_lines.len();
    if line_count == 1 {
        let line_spans = &logical_lines[0];
        let plain = plain_text_of_spans(line_spans);
        let trimmed = plain.trim();
        if !next_is_blockquote && is_epigraph_attribution(trimmed) {
            return layout_attribution(line_spans, shape_session);
        }
        if style.align == TextAlign::Left
            && style.text_indent_em <= 0.05
            && trimmed.chars().count() < 100
        {
            return layout_text_block(
                line_spans,
                style,
                fonts,
                settings,
                hyphenator,
                content_x,
                col_w,
                false,
                allow_embedded_font,
                BlockIndentMode {
                    drop_cap_lines_0_1: None,
                    verse_hanging_indent: verse_hang,
                },
                shape_session,
            );
        }
        return layout_text_block(
            line_spans,
            style,
            fonts,
            settings,
            hyphenator,
            content_x,
            col_w,
            use_justify,
            allow_embedded_font,
            BlockIndentMode::default(),
            shape_session,
        );
    }

    let mut out = Vec::new();
    for (idx, line_spans) in logical_lines.into_iter().enumerate() {
        let plain = plain_text_of_spans(&line_spans);
        let trimmed = plain.trim();
        let is_last = idx + 1 == line_count;
        if is_last && is_epigraph_attribution(trimmed) {
            out.extend(layout_attribution(&line_spans, shape_session));
        } else if style.align != TextAlign::Right && trimmed.chars().count() < 110 {
            let mut verse_style = style.clone();
            verse_style.align = TextAlign::Left;
            verse_style.text_indent_em = 0.0;
            out.extend(layout_text_block(
                &line_spans,
                &verse_style,
                fonts,
                settings,
                hyphenator,
                content_x,
                col_w,
                false,
                allow_embedded_font,
                BlockIndentMode {
                    drop_cap_lines_0_1: None,
                    verse_hanging_indent: verse_hang,
                },
                shape_session,
            ));
        } else {
            let mut line_style = style.clone();
            if idx > 0 {
                line_style.text_indent_em = 0.0;
            }
            out.extend(layout_text_block(
                &line_spans,
                &line_style,
                fonts,
                settings,
                hyphenator,
                content_x,
                col_w,
                use_justify,
                allow_embedded_font,
                BlockIndentMode::default(),
                shape_session,
            ));
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn collect_pending_footnotes_for_ids<'a>(
    fn_ids: &[String],
    chapter: &Chapter,
    seen_ids: &[String],
    page_fn_empty: bool,
    fonts: &'a FontStore,
    settings: &ReaderSettings,
    hyphenator: Option<&ParagraphHyphenator>,
    content_x: f32,
    col_w: f32,
    base_line_h: f32,
    fn_line_h: f32,
    shape_session: &mut ShapeSession<'a>,
) -> (f32, Vec<(String, Vec<UnpositionedLine>)>) {
    let mut pending_fn_lines: Vec<(String, Vec<UnpositionedLine>)> = Vec::new();
    let mut pending_add_h = 0.0_f32;
    for fn_id in fn_ids {
        if seen_ids.contains(fn_id) || pending_fn_lines.iter().any(|(id, _)| id == fn_id) {
            continue;
        }
        if let Some(note_text) = chapter.footnotes.get(fn_id) {
            if !note_text.is_empty() && note_text.chars().count() <= MAX_BOTTOM_FOOTNOTE_CHARS {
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
                    hyphenator,
                    content_x,
                    col_w,
                    settings.justify,
                    false,
                    BlockIndentMode::default(),
                    shape_session,
                );
                if !laid_fn.is_empty() {
                    let is_first = page_fn_empty && pending_fn_lines.is_empty();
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
    (pending_add_h, pending_fn_lines)
}

/// Returns `true` when `ch` should optically hang into the left margin on non-indented lines.
#[inline]
fn is_left_hanging_char(ch: char) -> bool {
    matches!(ch, '“' | '‘' | '«' | '"' | '\'' | '—')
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

/// Split a non-whitespace token immediately after internal em-dashes (`—`) and en-dashes (`–`)
/// so Knuth-Plass can place a clean discretionary line break after a dash instead of stretching
/// the whole line into rivers (TeX / Amazon KFX Enhanced Typesetting behavior).
fn split_after_dashes(token: &str) -> Vec<&str> {
    if !token.contains('\u{2014}') && !token.contains('\u{2013}') {
        return vec![token];
    }
    let mut out = Vec::new();
    let mut start = 0usize;
    for (idx, ch) in token.char_indices() {
        if matches!(ch, '\u{2014}' | '\u{2013}') {
            let after = idx + ch.len_utf8();
            if after < token.len() && idx > start {
                out.push(&token[start..after]);
                start = after;
            }
        }
    }
    if start < token.len() {
        out.push(&token[start..]);
    }
    if out.is_empty() {
        out.push(token);
    }
    out
}

/// Build Knuth-Plass items for a text block, break into optimal lines, apply Hermann Zapf `hz`
/// micro-scaling and optical margin alignment, and position glyph runs.
/// Standard Ebooks Manual of Style (`se typogrify`) micro-typography pass:
/// - Converts straight quotes (`"`, `'`) into typographer's curly quotes (`“ ”`, `‘ ’`)
/// - Converts `...` into true ellipsis (`…`) with hair-spaced non-breaking attachment after words
/// - Converts `--` / `---` into em-dash (`—`) and clean numeric ranges (`1914-1918`) into en-dash (`–`)
/// - Inserts a hair space (`U+200A`) between adjacent quotation marks (`“‘`, `’”`, `‘“`, `”’`)
/// Zero-allocation fast path when the input is already typographically clean.
fn normalize_book_typography(text: &str) -> std::borrow::Cow<'_, str> {
    let has_digit_hyphen = text
        .as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_digit() && w[1] == b'-' && w[2].is_ascii_digit());
    if !text.contains('"')
        && !text.contains('\'')
        && !text.contains("--")
        && !text.contains("...")
        && !text.contains('\u{2026}')
        && !has_digit_hyphen
        && !text.contains("“‘")
        && !text.contains("’”")
        && !text.contains("‘“")
        && !text.contains("”’")
    {
        return std::borrow::Cow::Borrowed(text);
    }

    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 12);
    let mut i = 0;
    let mut prev: Option<char> = None;

    while i < chars.len() {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        // Ellipsis: ... or … (with Standard Ebooks hair-space attachment after word chars)
        let is_triple_dot =
            ch == '.' && next == Some('.') && chars.get(i + 2).copied() == Some('.');
        if is_triple_dot || ch == '\u{2026}' {
            if prev.map(|c| c.is_alphanumeric()).unwrap_or(false) {
                out.push('\u{2060}');
                out.push('\u{200A}');
                out.push('\u{2060}');
            }
            out.push('\u{2026}');
            prev = Some('\u{2026}');
            i += if is_triple_dot { 3 } else { 1 };
            continue;
        }

        // Em-dash: --- or -- -> —
        if ch == '-' && next == Some('-') {
            let step = if chars.get(i + 2).copied() == Some('-') { 3 } else { 2 };
            out.push('\u{2014}');
            prev = Some('\u{2014}');
            i += step;
            continue;
        }

        // En-dash numeric range (e.g. 1914-1918, pp. 12-15) — avoid multi-hyphen ISBNs/UUIDs
        if ch == '-'
            && prev.map(|c| c.is_ascii_digit()).unwrap_or(false)
            && next.map(|c| c.is_ascii_digit()).unwrap_or(false)
        {
            let before_ok = i < 2 || chars[i - 2] != '-';
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            let after_ok = chars.get(j).copied() != Some('-');
            if before_ok && after_ok {
                out.push('\u{2013}');
                prev = Some('\u{2013}');
                i += 1;
                continue;
            }
        }

        let is_open_ctx = matches!(
            prev,
            None | Some(' ' | '\t' | '\n' | '\r' | '\u{00A0}' | '(' | '[' | '{' | '\u{2014}' | '\u{2013}' | '-' | '\u{201C}' | '\u{2018}')
        );

        let emitted = match ch {
            '"' => {
                if is_open_ctx {
                    '\u{201C}'
                } else {
                    '\u{201D}'
                }
            }
            '\'' => {
                // Keep apostrophe for leading-decade forms like '90s or '84
                if is_open_ctx && !next.map(|c| c.is_ascii_digit()).unwrap_or(false) {
                    '\u{2018}'
                } else {
                    '\u{2019}'
                }
            }
            other => other,
        };

        // Standard Ebooks rule: separate adjacent quotation marks with a hair space (U+200A)
        if let Some(p) = prev {
            let adjacent_quotes = matches!(
                (p, emitted),
                ('\u{201C}', '\u{2018}')
                    | ('\u{2019}', '\u{201D}')
                    | ('\u{2018}', '\u{201C}')
                    | ('\u{201D}', '\u{2019}')
            );
            if adjacent_quotes {
                out.push('\u{200A}');
            }
        }

        out.push(emitted);
        prev = Some(emitted);
        i += 1;
    }

    std::borrow::Cow::Owned(out)
}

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
    indent_mode: BlockIndentMode,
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
        let check_text = if span.uppercase || style.uppercase || span.small_caps {
            span.text.to_uppercase()
        } else {
            span.text.clone()
        };
        let (span_family, font_bytes) = if allow_embedded_font {
            if let Some(pref) = span
                .font_family
                .as_deref()
                .or(style.font_family.as_deref())
            {
                if let Some((matched, bytes)) =
                    fonts.resolve_exact_family_for_text(pref, span.bold, span.italic, &check_text)
                {
                    (Some(matched), bytes)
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
            }
        } else if span.font_family.is_some() && span.font_family != style.font_family {
            // Even inside normal body paragraphs, honor explicit inline `<span>` overrides
            // that target a book-embedded display font (e.g. Sun Eater chapter lead-ins).
            if let Some((matched, bytes)) = fonts.resolve_exact_embedded_for_text(
                span.font_family.as_deref().unwrap_or(""),
                span.bold,
                span.italic,
                &check_text,
            ) {
                (Some(matched), bytes)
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

        // Standard Ebooks micro-typography pass: curly quotes, true ellipses, em-dashes,
        // and hair-spaced adjacent quotation marks (zero-alloc fast path when already clean).
        // If an embedded display font is active and lacks a typogrified glyph (e.g. curly quote),
        // keep the original text so the display font never shows `.notdef` tofu.
        let normalized_text = {
            let candidate = normalize_book_typography(&span.text);
            if span_family.is_some() && !fonts::font_covers_text(font_bytes, &candidate) {
                std::borrow::Cow::Borrowed(span.text.as_str())
            } else {
                candidate
            }
        };

        // Handle explicit `\n` line breaks inside spans
        let sub_lines: Vec<&str> = normalized_text.split('\n').collect();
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
                    // Amazon KFX / TeX rule: allow clean discretionary line breaks right after
                    // em-dashes (`—`) and en-dashes (`–`) inside closed compound tokens
                    // (e.g. `something—perhaps`) so justified prose avoids whitespace rivers.
                    for (seg_idx, seg_raw) in split_after_dashes(raw_word).into_iter().enumerate() {
                        if seg_idx > 0 {
                            items.push(KpItem::Penalty {
                                width: 0.0,
                                penalty: 28.0,
                                flagged: false,
                                hyphen_fragment_idx: None,
                            });
                        }
                        let word_text = if span.uppercase || style.uppercase {
                            seg_raw.to_uppercase()
                        } else {
                            seg_raw.to_string()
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
                                link_href: span.link_href.clone(),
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
                                link_href: None,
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
                                    link_href: span.link_href.clone(),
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
                                link_href: span.link_href.clone(),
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

    let line_indent = |line_idx: usize| -> f32 {
        if let Some(dc) = indent_mode.drop_cap_lines_0_1 {
            if line_idx < 2 {
                dc
            } else {
                0.0
            }
        } else if let Some(hang) = indent_mode.verse_hanging_indent {
            if line_idx >= 1 {
                hang
            } else {
                first_indent
            }
        } else if line_idx == 0 {
            first_indent
        } else {
            0.0
        }
    };

    let line_breaks = break_lines_with_em(
        &items,
        |line_idx| (block_w - line_indent(line_idx)).max(60.0),
        use_justify,
        block_font_px,
    );

    let is_blockquote = is_blockquote_style(style);
    let bq_bar_offset = (left_margin - 16.0).max(left_margin * 0.4);
    let max_left_hang = if is_blockquote {
        (left_margin - bq_bar_offset - 4.0).max(0.0)
    } else {
        f32::MAX
    };

    let total_breaks = line_breaks.len();
    let mut out_lines = Vec::with_capacity(total_breaks);

    for (line_idx, lb) in line_breaks.iter().enumerate() {
        let indent = line_indent(line_idx);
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

        // Left optical overhang (opening quotes & dialogue em-dashes on non-indented left/justified lines)
        let left_hang = if matches!(style.align, TextAlign::Left | TextAlign::Justify)
            && indent < 0.5
        {
            first_box_frag
                .and_then(|f| {
                    let ch = f.first_char?;
                    if is_left_hanging_char(ch) {
                        let adv = f
                            .glyphs
                            .first()
                            .map(|g| g.x_advance * scale_x)
                            .unwrap_or(0.0);
                        Some((adv * 0.55).min(max_left_hang))
                    } else {
                        None
                    }
                })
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

        // Compute starting x based on alignment (with left optical margin protrusion)
        let (start_x, actual_left_hang) = match style.align {
            TextAlign::Center => (block_x + indent + ((avail_w - line_w) * 0.5).max(0.0), 0.0),
            TextAlign::Right => (block_x + indent + (avail_w - line_w).max(0.0), 0.0),
            TextAlign::Left | TextAlign::Justify => {
                let sx = (block_x + indent - left_hang).max(4.0);
                let actual = ((block_x + indent) - sx).max(0.0);
                (sx, actual)
            }
        };

        // Extra per-glue optical margin distribution so right edge aligns razor-straight
        let optical_extra_per_glue = if is_justified_body_line && glue_count > 0 {
            (actual_left_hang + right_hang) / glue_count as f32
        } else {
            0.0
        };

        let mut runs: Vec<PositionedGlyphRun> = Vec::new();
        let mut line_fn_ids: Vec<String> = Vec::new();
        let mut line_fn_spans: Vec<LineFootnoteSpan> = Vec::new();
        let mut line_link_spans: Vec<LineLinkSpan> = Vec::new();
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
                    if let Some(ref href) = frag.link_href {
                        if let Some(last) = line_link_spans.last_mut().filter(|s| s.href == *href) {
                            let new_end = pen_x + scaled_w;
                            last.width = (new_end - last.x).max(last.width);
                            last.font_px = last.font_px.max(frag.font_size_px);
                        } else {
                            line_link_spans.push(LineLinkSpan {
                                x: pen_x,
                                width: scaled_w,
                                y_offset: frag.y_offset,
                                font_px: frag.font_size_px,
                                href: href.clone(),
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
                link_spans: line_link_spans,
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

    // 0. Whisper-subtle center book-gutter fold line on 2-column landscape spreads
    if buf.width > buf.height
        && settings.landscape_two_column
        && (!page.lines.is_empty()
            || !page.images.is_empty()
            || !page.rules.is_empty()
            || !page.ornaments.is_empty())
    {
        draw_landscape_book_gutter(buf, settings.margin_y);
    }

    // 1. Render horizontal rules (printed-book footnote hairlines)
    for rule in &page.rules {
        draw_horizontal_stroke(buf, rule.x, rule.y, rule.width, rule.thickness, 64);
    }

    // 1b. Render vertical rules (editorial blockquote accent bars)
    for vrule in &page.vertical_rules {
        draw_vertical_stroke(buf, vrule.x, vrule.y, vrule.thickness, vrule.width, 140);
    }

    // 1c. Render fine-press scene-break fleuron ornaments
    for ornament in &page.ornaments {
        draw_scene_break_fleuron(buf, ornament.center_x, ornament.center_y, ornament.max_width);
    }

    // 2. Render embedded images (converted to 8-bit grayscale + 4-bit Floyd-Steinberg dither)
    for img_item in &page.images {
        if let Ok(decoded) = image::load_from_memory(&img_item.bytes) {
            let resized = decoded
                .resize_exact(img_item.width, img_item.height, FilterType::CatmullRom)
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

/// Returns `true` when `trimmed` is a short ornamental scene-break marker
/// (e.g. `"* * *"`, `"***"`, `"---"`, `"* * * *"`, `"— — —"`, `"~ ~ ~"`, `"✦"`).
fn is_scene_break_marker(trimmed: &str) -> bool {
    if trimmed.is_empty() || trimmed.chars().count() > 20 {
        return false;
    }
    let mut symbol_count = 0usize;
    let mut has_strong_ornament = false;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            continue;
        }
        match ch {
            '*' | '✦' | '❖' | '✧' | '✽' | '❦' | '❧' | '⁂' | '•' | '·' | '◦' | '◆' | '◇'
            | '▪' | '▫' | '§' => {
                symbol_count += 1;
                has_strong_ornament = true;
            }
            '-' | '–' | '—' | '~' | '_' | '=' | '#' => {
                symbol_count += 1;
            }
            _ => return false,
        }
    }
    if symbol_count == 0 {
        return false;
    }
    has_strong_ornament || symbol_count >= 2
}

/// Draw a whisper-subtle vertical center book-gutter fold line for 2-column landscape spreads
/// at `x = width / 2` spanning `margin_y .. height - margin_y`:
/// a 1px center crease (`216`) flanked symmetrically by `238` and `246`.
fn draw_landscape_book_gutter(buf: &mut GrayBuffer, margin_y: u32) {
    let y0 = margin_y.min(buf.height);
    let y1 = buf.height.saturating_sub(margin_y);
    if y1 <= y0 || buf.width < 5 {
        return;
    }
    let cx = (buf.width / 2) as i32;
    let cols: [(i32, u8); 5] = [
        (cx - 2, 246),
        (cx - 1, 238),
        (cx, 216),
        (cx + 1, 238),
        (cx + 2, 246),
    ];
    for py in y0..y1 {
        for &(px, gray) in &cols {
            if px >= 0 && (px as u32) < buf.width {
                buf.set_pixel(px as u32, py, gray);
            }
        }
    }
}

/// Draw a crisp fine-press scene-break fleuron: two 1px hairlines (`gray = 136`, ~42px wide each)
/// flanking a centered 7×7 rotated diamond (`gray = 48`).
fn draw_scene_break_fleuron(buf: &mut GrayBuffer, center_x: f32, center_y: f32, max_width: f32) {
    let cx = center_x.round() as i32;
    let cy = center_y.round() as i32;
    let bw = buf.width as i32;
    let bh = buf.height as i32;

    // 1. Centered 7×7 rotated diamond (|dx| + |dy| <= 3) in rich charcoal ink (gray = 48)
    const RADIUS: i32 = 3;
    for dy in -RADIUS..=RADIUS {
        let py = cy + dy;
        if py < 0 || py >= bh {
            continue;
        }
        let span = RADIUS - dy.abs();
        for dx in -span..=span {
            let px = cx + dx;
            if px >= 0 && px < bw {
                buf.set_pixel(px as u32, py as u32, 48);
            }
        }
    }

    // 2. Two thin 1px flanking hairlines (~42px wide each, gray = 136)
    if cy >= 0 && cy < bh {
        let gap = 10_i32;
        let max_arm = ((max_width * 0.5).floor() as i32 - RADIUS - gap - 2).max(0);
        let line_w = 42_i32.min(max_arm);
        if line_w > 0 {
            let left_start = cx - RADIUS - gap - line_w;
            let left_end = cx - RADIUS - gap;
            for px in left_start..left_end {
                if px >= 0 && px < bw {
                    buf.set_pixel(px as u32, cy as u32, 136);
                }
            }
            let right_start = cx + RADIUS + 1 + gap;
            let right_end = right_start + line_w;
            for px in right_start..right_end {
                if px >= 0 && px < bw {
                    buf.set_pixel(px as u32, cy as u32, 136);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scene_break_marker_detection() {
        assert!(is_scene_break_marker("* * *"));
        assert!(is_scene_break_marker("***"));
        assert!(is_scene_break_marker("---"));
        assert!(is_scene_break_marker("* * * *"));
        assert!(is_scene_break_marker("— — —"));
        assert!(is_scene_break_marker("✦"));

        assert!(!is_scene_break_marker(""));
        assert!(!is_scene_break_marker("-"));
        assert!(!is_scene_break_marker("..."));
        assert!(!is_scene_break_marker("Chapter 1"));
        assert!(!is_scene_break_marker("I"));
    }

    #[test]
    fn landscape_gutter_draws_center_crease_only_in_landscape() {
        let fonts = FontStore::new();
        let mut settings = ReaderSettings::default();
        settings.margin_y = 20;

        let page = RenderedPage {
            chapter_index: 0,
            page_in_chapter: 0,
            lines: Vec::new(),
            images: Vec::new(),
            rules: Vec::new(),
            vertical_rules: Vec::new(),
            ornaments: vec![PositionedOrnament {
                center_x: 100.0,
                center_y: 50.0,
                max_width: 160.0,
            }],
            footnotes: Vec::new(),
            link_anchors: Vec::new(),
        };

        // Landscape: 200x100 -> gutter at x = 100 spanning y = 20..80
        let mut land = GrayBuffer::new(200, 100, 255);
        render_page(&page, &fonts, &settings, &mut land);
        let row = 30 * 200;
        assert_eq!(land.pixels[row + 98], 246);
        assert_eq!(land.pixels[row + 99], 238);
        assert_eq!(land.pixels[row + 100], 216);
        assert_eq!(land.pixels[row + 101], 238);
        assert_eq!(land.pixels[row + 102], 246);
        // Outside vertical margin_y body region remains paper white
        assert_eq!(land.pixels[10 * 200 + 100], 255);
        assert_eq!(land.pixels[85 * 200 + 100], 255);

        // Portrait: 100x200 -> no landscape gutter at x = 50
        let mut port = GrayBuffer::new(100, 200, 255);
        render_page(&page, &fonts, &settings, &mut port);
        assert_eq!(port.pixels[30 * 100 + 50], 255);
    }

    #[test]
    fn scene_break_fleuron_draws_diamond_and_flanking_hairlines() {
        let mut buf = GrayBuffer::new(240, 80, 255);
        draw_scene_break_fleuron(&mut buf, 120.0, 40.0, 200.0);

        // 7x7 rotated diamond centered at (120, 40)
        assert_eq!(buf.pixels[40 * 240 + 120], 48);
        assert_eq!(buf.pixels[37 * 240 + 120], 48);
        assert_eq!(buf.pixels[43 * 240 + 120], 48);
        assert_eq!(buf.pixels[40 * 240 + 117], 48);
        assert_eq!(buf.pixels[40 * 240 + 123], 48);
        // Corner of bounding box is white (rotated diamond, not square)
        assert_eq!(buf.pixels[37 * 240 + 117], 255);
        assert_eq!(buf.pixels[43 * 240 + 123], 255);

        // Flanking 1px hairlines (42px wide each, 10px gap from diamond tips)
        assert_eq!(buf.pixels[40 * 240 + 106], 136);
        assert_eq!(buf.pixels[40 * 240 + 65], 136);
        assert_eq!(buf.pixels[40 * 240 + 64], 255);
        assert_eq!(buf.pixels[40 * 240 + 134], 136);
        assert_eq!(buf.pixels[40 * 240 + 175], 136);
        assert_eq!(buf.pixels[40 * 240 + 176], 255);
    }

    fn test_font_store() -> Option<(FontStore, ReaderSettings)> {
        let candidates = [
            ("Georgia", "C:\\Windows\\Fonts\\georgia.ttf", "C:\\Windows\\Fonts\\georgiai.ttf", "C:\\Windows\\Fonts\\georgiab.ttf"),
            ("Times New Roman", "C:\\Windows\\Fonts\\times.ttf", "C:\\Windows\\Fonts\\timesi.ttf", "C:\\Windows\\Fonts\\timesbd.ttf"),
        ];
        for (family, reg_p, it_p, bd_p) in candidates {
            if let Ok(reg_bytes) = std::fs::read(reg_p) {
                let mut fonts = FontStore::new();
                let mut embedded = vec![inkwell_epub::EmbeddedFont {
                    family: family.to_string(),
                    bold: false,
                    italic: false,
                    bytes: reg_bytes,
                }];
                if let Ok(it_bytes) = std::fs::read(it_p) {
                    embedded.push(inkwell_epub::EmbeddedFont {
                        family: family.to_string(),
                        bold: false,
                        italic: true,
                        bytes: it_bytes,
                    });
                }
                if let Ok(bd_bytes) = std::fs::read(bd_p) {
                    embedded.push(inkwell_epub::EmbeddedFont {
                        family: family.to_string(),
                        bold: true,
                        italic: false,
                        bytes: bd_bytes,
                    });
                }
                fonts.register_embedded(&embedded);
                let mut settings = ReaderSettings::default();
                settings.font_family = family.to_string();
                return Some((fonts, settings));
            }
        }
        None
    }

    #[test]
    fn classic_chapter_sink_portrait_and_landscape() {
        let Some((fonts, settings)) = test_font_store() else {
            return;
        };
        let mut h_style = BlockStyle::default();
        h_style.align = TextAlign::Center;
        h_style.font_size_em = 1.5;
        h_style.margin_top_em = 1.8;
        h_style.margin_bottom_em = 1.0;

        let ch = Chapter {
            title: "Chapter 1".into(),
            href: "ch1.xhtml".into(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    style: h_style.clone(),
                    spans: vec![StyledSpan {
                        text: "Chapter One".into(),
                        bold: true,
                        ..Default::default()
                    }],
                },
                Block::Paragraph {
                    style: BlockStyle::default(),
                    spans: vec![StyledSpan {
                        text: "This is a synthetic paragraph with enough words to exceed sixty characters and wrap cleanly across lines.".into(),
                        ..Default::default()
                    }],
                },
            ],
            footnotes: std::collections::HashMap::new(),
        };

        let heading_px = (settings.font_size_px * 1.5).min(96.0);
        let ascent = heading_px * 0.80;

        // Portrait: 1072x1448, margin_y = 84 -> body_h = 1280, sink = 1280 * 0.16 = 204.8
        let port_pages = paginate_chapter(&ch, 0, &fonts, &settings, 1072, 1448, "en");
        let port_h_y = port_pages[0].lines[0].baseline_y;
        let expected_port_y = settings.margin_y as f32 + 1280.0 * 0.16 + ascent;
        assert!(
            (port_h_y - expected_port_y).abs() < 0.5,
            "portrait chapter sink mismatch: got {port_h_y}, expected {expected_port_y}"
        );

        // Landscape: 1448x1072, margin_y = 84 -> body_h = 904, sink = 904 * 0.10 = 90.4
        let land_pages = paginate_chapter(&ch, 0, &fonts, &settings, 1448, 1072, "en");
        let land_h_y = land_pages[0].lines[0].baseline_y;
        let expected_land_y = settings.margin_y as f32 + 904.0 * 0.10 + ascent;
        assert!(
            (land_h_y - expected_land_y).abs() < 0.5,
            "landscape chapter sink mismatch: got {land_h_y}, expected {expected_land_y}"
        );
    }

    #[test]
    fn drop_cap_sunk_two_lines_and_eligibility() {
        let Some((fonts, mut settings)) = test_font_store() else {
            return;
        };
        settings.font_size_px = 34.0;
        settings.line_height = 1.40;

        let make_ch = |first_para: &str| Chapter {
            title: "Chapter 1".into(),
            href: "ch1.xhtml".into(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    style: BlockStyle {
                        align: TextAlign::Center,
                        font_size_em: 1.5,
                        ..Default::default()
                    },
                    spans: vec![StyledSpan {
                        text: "Chapter I".into(),
                        bold: true,
                        ..Default::default()
                    }],
                },
                Block::Paragraph {
                    style: BlockStyle::default(),
                    spans: vec![StyledSpan {
                        text: first_para.into(),
                        ..Default::default()
                    }],
                },
                Block::Heading {
                    level: 2,
                    style: BlockStyle {
                        align: TextAlign::Center,
                        font_size_em: 1.2,
                        ..Default::default()
                    },
                    spans: vec![StyledSpan {
                        text: "Section Two".into(),
                        bold: true,
                        ..Default::default()
                    }],
                },
                Block::Paragraph {
                    style: BlockStyle::default(),
                    spans: vec![StyledSpan {
                        text: "Another long prose paragraph after a section heading should receive small caps without a second drop cap.".into(),
                        ..Default::default()
                    }],
                },
            ],
            footnotes: std::collections::HashMap::new(),
        };

        let ch = make_ch(
            "In the quiet village beside the river, the stone lanterns glowed softly along the old bridge every autumn evening while travelers passed slowly beneath the oaks.",
        );
        let pages = paginate_chapter(&ch, 0, &fonts, &settings, 1072, 1448, "en");
        let lines = &pages[0].lines;
        // Line 0 = Heading "Chapter I"
        // Line 1 = Para line 0 (indented by drop_cap_width + gap)
        // Line 2 = Para line 1 (indented, with prepended DropCapRun at margin_x)
        // Line 3 = Para line 2 (full column width at margin_x)
        assert!(lines.len() >= 5);
        let mx = settings.margin_x as f32;
        let p_line0 = &lines[1];
        let p_line1 = &lines[2];
        let p_line2 = &lines[3];

        assert!(p_line0.x > mx + 40.0, "line 0 should be indented for drop cap: {}", p_line0.x);
        assert_eq!(p_line1.runs.len() >= 2, true);
        let dc_run = &p_line1.runs[0];
        assert!(dc_run.font_size_px > settings.font_size_px * 2.1);
        assert!(!dc_run.bold && !dc_run.italic && dc_run.font_family.is_none());
        assert!((dc_run.x - mx).abs() < 0.5);

        let gap = (settings.font_size_px * 0.28).round();
        let expected_text_x = mx + dc_run.width + gap;
        assert!(
            (p_line0.x - expected_text_x).abs() < 1.0,
            "line 0 text x mismatch: {} vs {expected_text_x}",
            p_line0.x
        );
        assert!(
            (p_line1.runs[1].x - expected_text_x).abs() < 1.0,
            "line 1 text x mismatch: {} vs {expected_text_x}",
            p_line1.runs[1].x
        );
        assert!(
            (p_line2.x - mx).abs() < 0.5,
            "line 2 should return to full column edge: {}",
            p_line2.x
        );

        // Verify drop cap renders cleanly in both light and dark modes, with top near line 0 cap-height
        // and baseline on line 1's baseline.
        let mut buf = GrayBuffer::new(1072, 1448, 255);
        render_page(&pages[0], &fonts, &settings, &mut buf);
        let top_scan = (p_line0.baseline_y - settings.font_size_px * 0.95) as u32;
        let bot_scan = (p_line1.baseline_y + 4.0) as u32;
        let mut dc_dark_pixels = 0usize;
        let mut min_ink_y = u32::MAX;
        let mut max_ink_y = 0u32;
        for y in top_scan..bot_scan {
            for x in (settings.margin_x)..(settings.margin_x + dc_run.width as u32) {
                if buf.pixels[(y * buf.width + x) as usize] < 200 {
                    dc_dark_pixels += 1;
                    min_ink_y = min_ink_y.min(y);
                    max_ink_y = max_ink_y.max(y);
                }
            }
        }
        assert!(dc_dark_pixels > 100, "expected rasterized drop cap ink pixels");
        let line0_cap_y = p_line0.baseline_y - settings.font_size_px * 0.70;
        assert!(
            (min_ink_y as f32 - line0_cap_y).abs() <= 6.0,
            "drop cap top ({min_ink_y}) should sit near line 1 cap-height ({line0_cap_y})"
        );
        assert!(
            (max_ink_y as f32 - p_line1.baseline_y).abs() <= 4.0,
            "drop cap bottom ({max_ink_y}) should sit on line 2 baseline ({})",
            p_line1.baseline_y
        );

        let mut dark_settings = settings.clone();
        dark_settings.dark_mode = true;
        let mut dark_buf = GrayBuffer::new(1072, 1448, 255);
        render_page(&pages[0], &fonts, &dark_settings, &mut dark_buf);
        let mut dark_ink = 0usize;
        for y in top_scan..bot_scan {
            for x in settings.margin_x..(settings.margin_x + dc_run.width as u32) {
                if dark_buf.pixels[(y * dark_buf.width + x) as usize] < 200 {
                    dark_ink += 1;
                }
            }
        }
        assert!(dark_ink > 100, "expected dark-mode rasterized drop cap pixels");

        // Heading followed by an epigraph blockquote then first regular prose paragraph:
        // drop cap must still attach to the first regular prose paragraph.
        let epigraph_ch = Chapter {
            title: "Epigraph Chapter".into(),
            href: "ep.xhtml".into(),
            blocks: vec![
                Block::Heading {
                    level: 1,
                    style: BlockStyle {
                        align: TextAlign::Center,
                        font_size_em: 1.5,
                        ..Default::default()
                    },
                    spans: vec![StyledSpan {
                        text: "Chapter II".into(),
                        bold: true,
                        ..Default::default()
                    }],
                },
                Block::Paragraph {
                    style: BlockStyle {
                        align: TextAlign::Left,
                        margin_left_em: 1.5,
                        margin_right_em: 1.5,
                        ..Default::default()
                    },
                    spans: vec![StyledSpan {
                        text: "Short epigraph line.\n— Some Author".into(),
                        ..Default::default()
                    }],
                },
                Block::Paragraph {
                    style: BlockStyle::default(),
                    spans: vec![StyledSpan {
                        text: "Morning light spilled across the stone courtyard and warmed the moss along the ancient garden wall where the sparrows gathered.".into(),
                        ..Default::default()
                    }],
                },
            ],
            footnotes: std::collections::HashMap::new(),
        };
        let ep_pages = paginate_chapter(&epigraph_ch, 0, &fonts, &settings, 1072, 1448, "en");
        let ep_has_dc = ep_pages[0]
            .lines
            .iter()
            .flat_map(|l| l.runs.iter())
            .any(|r| r.font_size_px > settings.font_size_px * 2.0);
        assert!(ep_has_dc, "prose after heading+epigraph should still get chapter opening drop cap");

        // Second heading's following paragraph must NOT get a drop cap
        let has_second_dc = lines[4..]
            .iter()
            .flat_map(|l| l.runs.iter())
            .any(|r| r.font_size_px > settings.font_size_px * 2.0);
        assert!(!has_second_dc, "only first chapter prose paragraph should get a drop cap");

        // Opening quotes, digits, and short (< 60 char) paragraphs must skip drop cap
        for skipped in [
            "“Where are you going so early in the morning?” she asked across the quiet courtyard.",
            "\"Where are you going so early in the morning?\" she asked across the quiet courtyard.",
            "‘Perhaps tomorrow will bring fairer weather,’ muttered the captain on deck.",
            "«Bonjour, monsieur!» cried the baker from the doorway of the shop.",
            "1928 was a remarkable year for the small coastal town by the lighthouse.",
            "Too short for a drop cap.",
        ] {
            let skipped_ch = make_ch(skipped);
            let spages = paginate_chapter(&skipped_ch, 0, &fonts, &settings, 1072, 1448, "en");
            let any_dc = spages[0]
                .lines
                .iter()
                .flat_map(|l| l.runs.iter())
                .any(|r| r.font_size_px > settings.font_size_px * 2.0);
            assert!(!any_dc, "unexpected drop cap on skipped opening: {skipped}");
        }
    }

    #[test]
    fn left_hanging_opening_quotes_and_em_dash() {
        let Some((fonts, mut settings)) = test_font_store() else {
            return;
        };
        settings.font_size_px = 34.0;
        settings.margin_x = 72;

        let mx = settings.margin_x as f32;
        for sample in [
            "“Hello,” said the traveler.",
            "‘Hello,’ said the traveler.",
            "«Bonjour», dit le voyageur.",
            "\"Hello,\" said the traveler.",
            "'Hello,' said the traveler.",
            "—Wait a moment before you leave.",
        ] {
            let ch = Chapter {
                title: "Test".into(),
                href: "t.xhtml".into(),
                blocks: vec![Block::Paragraph {
                    style: BlockStyle {
                        align: TextAlign::Left,
                        text_indent_em: 0.0,
                        ..Default::default()
                    },
                    spans: vec![StyledSpan {
                        text: sample.into(),
                        ..Default::default()
                    }],
                }],
                footnotes: std::collections::HashMap::new(),
            };
            let pages = paginate_chapter(&ch, 0, &fonts, &settings, 1072, 1448, "en");
            let line = &pages[0].lines[0];
            let first_adv = line.runs[0].glyphs[0].x_advance * line.runs[0].scale_x;
            let expected_x = (mx - first_adv * 0.55).max(4.0);
            assert!(
                line.x < mx - 1.0,
                "expected left hang for {sample}, got line.x={} vs mx={mx}",
                line.x
            );
            assert!(
                (line.x - expected_x).abs() < 0.25,
                "hang amount mismatch for {sample}: got {}, expected {expected_x}",
                line.x
            );
        }

        // Clamp safely so x >= 4 even with tiny margin
        settings.margin_x = 6;
        let ch = Chapter {
            title: "Clamp".into(),
            href: "c.xhtml".into(),
            blocks: vec![Block::Paragraph {
                style: BlockStyle {
                    align: TextAlign::Left,
                    text_indent_em: 0.0,
                    ..Default::default()
                },
                spans: vec![StyledSpan {
                    text: "—Clamp safely inside screen edge.".into(),
                    ..Default::default()
                }],
            }],
            footnotes: std::collections::HashMap::new(),
        };
        let pages = paginate_chapter(&ch, 0, &fonts, &settings, 1072, 1448, "en");
        assert!(pages[0].lines[0].x >= 4.0);

        // Indented first line must NOT hang left, while wrapped continuation line starting with quote DOES hang left
        settings.margin_x = 72;
        let ch_indented = Chapter {
            title: "Indent".into(),
            href: "i.xhtml".into(),
            blocks: vec![Block::Paragraph {
                style: BlockStyle {
                    align: TextAlign::Left,
                    text_indent_em: 1.2,
                    ..Default::default()
                },
                spans: vec![StyledSpan {
                    text: "“Indented first line\n“Wrapped flush continuation line".into(),
                    ..Default::default()
                }],
            }],
            footnotes: std::collections::HashMap::new(),
        };
        let ipages = paginate_chapter(&ch_indented, 0, &fonts, &settings, 1072, 1448, "en");
        assert!(ipages[0].lines[0].x > 72.0 + 30.0);
        assert!(ipages[0].lines[1].x < 72.0 - 1.0);
    }

    #[test]
    fn epigraph_attribution_and_verse_hanging_indent() {
        let Some((fonts, mut settings)) = test_font_store() else {
            return;
        };
        settings.font_size_px = 34.0;
        settings.margin_x = 72;

        let bq_style = BlockStyle {
            align: TextAlign::Left,
            margin_left_em: 1.5,
            margin_right_em: 1.5,
            margin_top_em: 0.6,
            margin_bottom_em: 0.6,
            ..Default::default()
        };

        // Long poetic line that wraps in 2-column landscape + short attribution line
        let ch = Chapter {
            title: "Verse".into(),
            href: "v.xhtml".into(),
            blocks: vec![Block::Paragraph {
                style: bq_style,
                spans: vec![StyledSpan {
                    text: "Through the silent cedar forest where the silver moonlight slowly wanders\n— Anonymous Poet".into(),
                    ..Default::default()
                }],
            }],
            footnotes: std::collections::HashMap::new(),
        };

        // Landscape 2-column forces the verse line to wrap
        let pages = paginate_chapter(&ch, 0, &fonts, &settings, 1448, 1072, "en");
        let lines = &pages[0].lines;
        assert!(lines.len() >= 3, "expected wrapped verse (2+ lines) + attribution, got {}", lines.len());

        let base_bq_x = settings.margin_x as f32 + 1.5 * settings.font_size_px;
        assert!((lines[0].x - base_bq_x).abs() < 1.0, "verse line 0 should align at blockquote left: {}", lines[0].x);
        let expected_cont_x = base_bq_x + settings.font_size_px * 1.1;
        assert!(
            (lines[1].x - expected_cont_x).abs() < 1.0,
            "wrapped verse continuation should have +1.1em hanging indent: got {}, expected {expected_cont_x}",
            lines[1].x
        );

        let attr_line = lines.last().unwrap();
        assert!(attr_line.runs.iter().all(|r| r.italic), "epigraph attribution must be italic");
        let col_w = (1448.0 - 2.0 * 72.0 - 64.0) * 0.5;
        let bq_right_edge = settings.margin_x as f32 + col_w - 1.5 * settings.font_size_px;
        let last_run = attr_line.runs.last().unwrap();
        let attr_end_x = last_run.x + last_run.width;
        assert!(
            (attr_end_x - bq_right_edge).abs() < 2.5,
            "epigraph attribution should right-align at {bq_right_edge}, got {attr_end_x}"
        );

        // Multi-paragraph blockquote with en-dash / hyphen-space attribution (< 55 chars)
        for attr in ["– Jane Doe", "- Marcus Example"] {
            let multi_bq = Chapter {
                title: "Multi".into(),
                href: "m.xhtml".into(),
                blocks: vec![
                    Block::Paragraph {
                        style: BlockStyle {
                            align: TextAlign::Justify,
                            margin_left_em: 1.5,
                            margin_right_em: 1.5,
                            ..Default::default()
                        },
                        spans: vec![StyledSpan {
                            text: "A timeless reflection preserved across centuries of quiet study.".into(),
                            ..Default::default()
                        }],
                    },
                    Block::Paragraph {
                        style: BlockStyle {
                            align: TextAlign::Justify,
                            margin_left_em: 1.5,
                            margin_right_em: 1.5,
                            ..Default::default()
                        },
                        spans: vec![StyledSpan {
                            text: attr.into(),
                            ..Default::default()
                        }],
                    },
                ],
                footnotes: std::collections::HashMap::new(),
            };
            let mpages = paginate_chapter(&multi_bq, 0, &fonts, &settings, 1072, 1448, "en");
            let mlast = mpages[0].lines.last().unwrap();
            assert!(mlast.runs.iter().all(|r| r.italic), "attribution '{attr}' must be italic");
            let m_end = mlast.runs.last().unwrap().x + mlast.runs.last().unwrap().width;
            let expected_right = 1072.0 - 72.0 - 1.5 * settings.font_size_px;
            assert!((m_end - expected_right).abs() < 2.5, "attribution '{attr}' should right-align");
        }
    }

    #[test]
    fn standard_ebooks_smart_typography_and_break_indent() {
        assert_eq!(
            normalize_book_typography("\"Wait--don't go...\" she said, \"'Truly?'\" in 1914-1918."),
            "“Wait—don’t go\u{2060}\u{200A}\u{2060}…” she said, “\u{200A}‘Truly?’\u{200A}” in 1914–1918."
        );
        // Zero-allocation fast path when already clean
        assert!(matches!(
            normalize_book_typography("Clean prose with no straight quotes."),
            std::borrow::Cow::Borrowed(_)
        ));
    }
}
