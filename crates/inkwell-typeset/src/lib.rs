//! High-craft e-ink typesetting engine for Inkwell.
//!
//! Combines:
//! - `FontStore` for bundled reader fonts and EPUB `@font-face` embedded fonts
//! - Knuth-Plass optimal paragraph line breaking with TeX hyphenation (EN / ES / DE)
//! - OpenType shaping via `rustybuzz`
//! - Pure 8-bit grayscale glyph rasterization via `swash` with e-ink stem-darkening (`bold_level` 0..=5)

pub mod fonts;
pub mod knuth_plass;
pub mod shaper;

pub use fonts::FontStore;
pub use shaper::PositionedGlyph;

use image::imageops::FilterType;
use inkwell_core::{GrayBuffer, ReaderSettings};
use inkwell_epub::{Block, BlockStyle, Chapter, StyledSpan, TextAlign};
use knuth_plass::{
    break_lines, KpItem, ParagraphHyphenator, FORCED_BREAK_PENALTY, HYPHEN_PENALTY,
};
use shaper::{build_stem_darkening_lut, measure_space_width, rasterize_glyph, shape_text};
use swash::scale::ScaleContext;

/// A single paginated page ready for fast 8-bit grayscale rendering.
#[derive(Debug, Clone)]
pub struct RenderedPage {
    pub chapter_index: usize,
    pub page_in_chapter: usize,
    pub lines: Vec<PositionedLine>,
    pub images: Vec<PositionedImage>,
    pub rules: Vec<PositionedRule>,
}

/// A single baseline of positioned glyph runs on a page.
#[derive(Debug, Clone)]
pub struct PositionedLine {
    pub x: f32,
    pub baseline_y: f32,
    pub runs: Vec<PositionedGlyphRun>,
}

/// A contiguous run of shaped glyphs sharing a single font face and size.
#[derive(Debug, Clone)]
pub struct PositionedGlyphRun {
    pub x: f32,
    pub font_family: Option<String>,
    pub bold: bool,
    pub italic: bool,
    pub font_size_px: f32,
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

/// A positioned horizontal rule (`<hr>`) on a page.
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
    font_size_px: f32,
    glyphs: Vec<PositionedGlyph>,
    width: f32,
}

/// Paginate an entire `Chapter` into `Vec<RenderedPage>` using Knuth-Plass line breaking
/// and OpenType shaping.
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

    let hyphenator = if settings.hyphenate {
        Some(ParagraphHyphenator::for_language(language))
    } else {
        None
    };

    let mut pages: Vec<RenderedPage> = Vec::new();
    let mut cur_page = RenderedPage {
        chapter_index,
        page_in_chapter: 0,
        lines: Vec::new(),
        images: Vec::new(),
        rules: Vec::new(),
    };
    let mut cursor_y = content_top;

    let flush_page = |pages: &mut Vec<RenderedPage>,
                      cur: &mut RenderedPage,
                      cursor_y: &mut f32| {
        if !cur.lines.is_empty() || !cur.images.is_empty() || !cur.rules.is_empty() {
            let next_idx = pages.len() + 1;
            let finished = std::mem::replace(
                cur,
                RenderedPage {
                    chapter_index,
                    page_in_chapter: next_idx,
                    lines: Vec::new(),
                    images: Vec::new(),
                    rules: Vec::new(),
                },
            );
            pages.push(finished);
        }
        *cursor_y = content_top;
    };

    for block in &chapter.blocks {
        match block {
            Block::Heading { style, spans, .. } => {
                let top_gap = if cursor_y > content_top + 1.0 {
                    style.margin_top_em.max(0.4) * base_font_px
                } else {
                    0.0
                };
                // Avoid heading orphans near the bottom of a page
                let heading_font_px = (base_font_px * style.font_size_em.max(0.6)).min(96.0);
                let heading_line_h = heading_font_px * (settings.line_height * 0.92).max(1.1);
                if cursor_y + top_gap + heading_line_h * 2.4 > content_bottom
                    && cursor_y > content_top + 1.0
                {
                    flush_page(&mut pages, &mut cur_page, &mut cursor_y);
                } else {
                    cursor_y += top_gap;
                }

                let laid_out = layout_text_block(
                    spans,
                    style,
                    fonts,
                    settings,
                    None, // Never hyphenate headings
                    content_x,
                    content_w,
                    false,
                );

                let ascent = heading_font_px * 0.80;
                for line in laid_out {
                    if cursor_y + heading_line_h > content_bottom && cursor_y > content_top + 1.0 {
                        flush_page(&mut pages, &mut cur_page, &mut cursor_y);
                    }
                    cur_page.lines.push(PositionedLine {
                        x: line.x,
                        baseline_y: cursor_y + ascent,
                        runs: line.runs,
                    });
                    cursor_y += heading_line_h;
                }
                cursor_y += style.margin_bottom_em.max(0.35) * base_font_px;
            }

            Block::Paragraph { style, spans } => {
                let top_gap = if cursor_y > content_top + 1.0 {
                    style.margin_top_em.max(0.0) * base_font_px
                } else {
                    0.0
                };
                cursor_y += top_gap;

                let para_font_px = (base_font_px * style.font_size_em.max(0.6)).min(80.0);
                let para_line_h = para_font_px * settings.line_height.max(1.0);
                let use_justify = settings.justify && style.align == TextAlign::Justify;
                let allow_hyphenate = settings.hyphenate
                    && matches!(style.align, TextAlign::Justify | TextAlign::Left);

                let laid_out = layout_text_block(
                    spans,
                    style,
                    fonts,
                    settings,
                    if allow_hyphenate {
                        hyphenator.as_ref()
                    } else {
                        None
                    },
                    content_x,
                    content_w,
                    use_justify,
                );

                let ascent = para_font_px * 0.80;
                for line in laid_out {
                    if cursor_y + para_line_h > content_bottom && cursor_y > content_top + 1.0 {
                        flush_page(&mut pages, &mut cur_page, &mut cursor_y);
                    }
                    cur_page.lines.push(PositionedLine {
                        x: line.x,
                        baseline_y: cursor_y + ascent,
                        runs: line.runs,
                    });
                    cursor_y += para_line_h;
                }

                // Subtle paragraph bottom margin if specified in CSS
                cursor_y += style.margin_bottom_em.max(0.0) * base_font_px;
            }

            Block::SceneBreak { symbol } => {
                let gap = base_line_h * 0.8;
                if cursor_y + gap * 2.0 + base_line_h > content_bottom
                    && cursor_y > content_top + 1.0
                {
                    flush_page(&mut pages, &mut cur_page, &mut cursor_y);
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
                    bold: false,
                    italic: false,
                    uppercase: false,
                    small_caps: false,
                    font_family: None,
                    font_size_em: None,
                    letter_spacing_em: Some(0.15),
                }];
                let mut laid_out = layout_text_block(
                    &sb_spans,
                    &sb_style,
                    fonts,
                    settings,
                    None,
                    content_x,
                    content_w,
                    false,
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
                        bold: false,
                        italic: false,
                        uppercase: false,
                        small_caps: false,
                        font_family: None,
                        font_size_em: None,
                        letter_spacing_em: Some(0.15),
                    }];
                    laid_out = layout_text_block(
                        &fallback_spans,
                        &sb_style,
                        fonts,
                        settings,
                        None,
                        content_x,
                        content_w,
                        false,
                    );
                }
                let ascent = base_font_px * 0.80;
                for line in laid_out {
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
                let gap = base_line_h * 0.65;
                if cursor_y + gap * 2.0 + 4.0 > content_bottom && cursor_y > content_top + 1.0 {
                    flush_page(&mut pages, &mut cur_page, &mut cursor_y);
                } else if cursor_y > content_top + 1.0 {
                    cursor_y += gap;
                }
                let rule_w = content_w * 0.42;
                let rule_x = content_x + (content_w - rule_w) * 0.5;
                cur_page.rules.push(PositionedRule {
                    x: rule_x,
                    y: cursor_y,
                    width: rule_w,
                    thickness: 1.5,
                });
                cursor_y += gap + 2.0;
            }

            Block::Image { bytes, .. } => {
                if let Ok(img) = image::load_from_memory(bytes) {
                    let img_w = img.width().max(1) as f32;
                    let img_h = img.height().max(1) as f32;
                    let max_h = (content_bottom - content_top).max(100.0);
                    let remaining_h = content_bottom - cursor_y;

                    let scale_full = (content_w / img_w).min(max_h / img_h).min(1.0);
                    let target_h = (img_h * scale_full).round().max(1.0) as u32;

                    if (target_h as f32) > remaining_h && cursor_y > content_top + 1.0 {
                        flush_page(&mut pages, &mut cur_page, &mut cursor_y);
                    }

                    let avail_h = (content_bottom - cursor_y).max(60.0);
                    let scale = (content_w / img_w).min(avail_h / img_h).min(1.0);
                    let draw_w = (img_w * scale).round().max(1.0) as u32;
                    let draw_h = (img_h * scale).round().max(1.0) as u32;
                    let draw_x = (content_x + (content_w - draw_w as f32) * 0.5).round() as i32;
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

    // Flush final page (or emit one empty page if chapter has no content so chapter always has >= 1 page)
    if !cur_page.lines.is_empty()
        || !cur_page.images.is_empty()
        || !cur_page.rules.is_empty()
        || pages.is_empty()
    {
        cur_page.page_in_chapter = pages.len();
        pages.push(cur_page);
    }

    pages
}

struct UnpositionedLine {
    x: f32,
    runs: Vec<PositionedGlyphRun>,
}

/// Build Knuth-Plass items for a text block, break into optimal lines, and position glyph runs.
#[allow(clippy::too_many_arguments)]
fn layout_text_block(
    spans: &[StyledSpan],
    style: &BlockStyle,
    fonts: &FontStore,
    settings: &ReaderSettings,
    hyphenator: Option<&ParagraphHyphenator>,
    content_x: f32,
    content_w: f32,
    use_justify: bool,
) -> Vec<UnpositionedLine> {
    let base_px = settings.font_size_px.max(12.0);
    let block_font_px = (base_px * style.font_size_em.max(0.5)).min(96.0);
    let left_margin = (style.margin_left_em * base_px).clamp(0.0, content_w * 0.4);
    let right_margin = (style.margin_right_em * base_px).clamp(0.0, content_w * 0.4);
    let block_x = content_x + left_margin;
    let block_w = (content_w - left_margin - right_margin).max(80.0);
    let first_indent = (style.text_indent_em * block_font_px).clamp(0.0, block_w * 0.35);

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
        let span_family = span
            .font_family
            .as_deref()
            .or(style.font_family.as_deref());
        let Some(font_bytes) = fonts.resolve(
            span_family,
            &settings.font_family,
            span.bold,
            span.italic,
        ) else {
            continue;
        };

        let span_font_px =
            (block_font_px * span.font_size_em.unwrap_or(1.0).max(0.5)).min(96.0);
        let letter_spacing_px =
            span.letter_spacing_em.unwrap_or(style.letter_spacing_em) * span_font_px;

        let space_w = measure_space_width(font_bytes, span_font_px);
        let glue_stretch = space_w * 0.55;
        let glue_shrink = space_w * 0.33;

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

                    // Small caps: render uppercase at 0.82x size
                    let (effective_word, effective_px) = if span.small_caps && !span.uppercase {
                        (word_text.to_uppercase(), span_font_px * 0.82)
                    } else {
                        (word_text, span_font_px)
                    };

                    // Hyphenate word if enabled for this alignment
                    let breaks = active_hyphenator
                        .map(|h| h.break_indices(&effective_word))
                        .unwrap_or_default();

                    if breaks.is_empty() {
                        let shaped =
                            shape_text(font_bytes, &effective_word, effective_px, letter_spacing_px);
                        let frag_idx = fragments.len();
                        fragments.push(ShapedBoxFragment {
                            font_family: span_family.map(|s| s.to_string()),
                            bold: span.bold,
                            italic: span.italic,
                            font_size_px: effective_px,
                            glyphs: shaped.glyphs,
                            width: shaped.width,
                        });
                        items.push(KpItem::Box {
                            width: shaped.width,
                            fragment_idx: frag_idx,
                        });
                    } else {
                        let hyphen_shaped = shape_text(font_bytes, "-", effective_px, 0.0);
                        let hyp_frag_idx = fragments.len();
                        fragments.push(ShapedBoxFragment {
                            font_family: span_family.map(|s| s.to_string()),
                            bold: span.bold,
                            italic: span.italic,
                            font_size_px: effective_px,
                            glyphs: hyphen_shaped.glyphs,
                            width: hyphen_shaped.width,
                        });

                        let mut prev_b = 0;
                        for &b in &breaks {
                            let syllable = &effective_word[prev_b..b];
                            let shaped =
                                shape_text(font_bytes, syllable, effective_px, letter_spacing_px);
                            let frag_idx = fragments.len();
                            fragments.push(ShapedBoxFragment {
                                font_family: span_family.map(|s| s.to_string()),
                                bold: span.bold,
                                italic: span.italic,
                                font_size_px: effective_px,
                                glyphs: shaped.glyphs,
                                width: shaped.width,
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
                        let shaped =
                            shape_text(font_bytes, tail, effective_px, letter_spacing_px);
                        let frag_idx = fragments.len();
                        fragments.push(ShapedBoxFragment {
                            font_family: span_family.map(|s| s.to_string()),
                            bold: span.bold,
                            italic: span.italic,
                            font_size_px: effective_px,
                            glyphs: shaped.glyphs,
                            width: shaped.width,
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

    let line_breaks = break_lines(
        &items,
        |line_idx| {
            if line_idx == 0 {
                (block_w - first_indent).max(60.0)
            } else {
                block_w
            }
        },
        use_justify,
    );

    let mut out_lines = Vec::with_capacity(line_breaks.len());

    for (line_idx, lb) in line_breaks.iter().enumerate() {
        let indent = if line_idx == 0 { first_indent } else { 0.0 };
        let avail_w = (block_w - indent).max(60.0);

        // Trim trailing glue/penalties from the visual content of this line
        let mut vis_end = lb.end_item;
        while vis_end > lb.start_item && !matches!(items[vis_end], KpItem::Box { .. }) {
            vis_end -= 1;
        }

        // Compute rendered width of this line
        let mut line_w = 0.0_f32;
        for item in &items[lb.start_item..=vis_end] {
            match *item {
                KpItem::Box { width, .. } => line_w += width,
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
                }
                KpItem::Penalty { .. } => {}
            }
        }
        if let Some(hyp_idx) = lb.hyphen_fragment_idx {
            line_w += fragments[hyp_idx].width;
        }

        // Compute starting x based on alignment
        let start_x = match style.align {
            TextAlign::Center => block_x + indent + ((avail_w - line_w) * 0.5).max(0.0),
            TextAlign::Right => block_x + indent + (avail_w - line_w).max(0.0),
            TextAlign::Left | TextAlign::Justify => block_x + indent,
        };

        let mut runs: Vec<PositionedGlyphRun> = Vec::new();
        let mut pen_x = start_x;

        for item in &items[lb.start_item..=vis_end] {
            match *item {
                KpItem::Box { fragment_idx, .. } => {
                    let frag = &fragments[fragment_idx];
                    runs.push(PositionedGlyphRun {
                        x: pen_x,
                        font_family: frag.font_family.clone(),
                        bold: frag.bold,
                        italic: frag.italic,
                        font_size_px: frag.font_size_px,
                        glyphs: frag.glyphs.clone(),
                    });
                    pen_x += frag.width;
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
                    pen_x += adj;
                }
                KpItem::Penalty { .. } => {}
            }
        }

        if let Some(hyp_idx) = lb.hyphen_fragment_idx {
            let frag = &fragments[hyp_idx];
            runs.push(PositionedGlyphRun {
                x: pen_x,
                font_family: frag.font_family.clone(),
                bold: frag.bold,
                italic: frag.italic,
                font_size_px: frag.font_size_px,
                glyphs: frag.glyphs.clone(),
            });
        }

        if !runs.is_empty() {
            out_lines.push(UnpositionedLine { x: start_x, runs });
        }
    }

    out_lines
}

/// Render a paginated `RenderedPage` into an 8-bit grayscale `GrayBuffer`.
///
/// Clears `buf` to paper white (`255`), draws rules, grayscale images, and 8-bit grayscale
/// anti-aliased glyphs with stem-darkening gamma boost (`settings.bold_level` 0..=5).
pub fn render_page(
    page: &RenderedPage,
    fonts: &FontStore,
    settings: &ReaderSettings,
    buf: &mut GrayBuffer,
) {
    // Paper white background (0 = black ink, 255 = white paper; Dark Mode inverts on flush)
    buf.fill(255);

    // 1. Render horizontal rules
    for rule in &page.rules {
        let x0 = rule.x.round().max(0.0) as u32;
        let x1 = (rule.x + rule.width).round().min(buf.width as f32) as u32;
        let y0 = rule.y.round().max(0.0) as u32;
        let y1 = (rule.y + rule.thickness.max(1.0))
            .round()
            .min(buf.height as f32) as u32;
        for y in y0..y1 {
            for x in x0..x1 {
                buf.set_pixel(x, y, 64);
            }
        }
    }

    // 2. Render embedded images (converted to 8-bit grayscale)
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

    // 3. Render shaped glyph runs using pure 8-bit grayscale rasterization + stem-darkening
    let stem_lut = build_stem_darkening_lut(settings.bold_level);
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

            let mut pen_x = run.x;
            for glyph in &run.glyphs {
                rasterize_glyph(
                    &mut scale_ctx,
                    font_bytes,
                    glyph.glyph_id,
                    run.font_size_px,
                    pen_x + glyph.x_offset,
                    line.baseline_y - glyph.y_offset,
                    &stem_lut,
                    0, // Black ink
                    buf,
                );
                pen_x += glyph.x_advance;
            }
        }
    }
}
