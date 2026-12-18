use crate::css::CssStyleSheet;
use crate::{Block, BlockStyle, StyledSpan, TextAlign};
use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::collections::{HashMap, HashSet};
use std::io::Cursor;

/// Inherited inline formatting state while walking a block's children.
#[derive(Debug, Clone, Default)]
struct InlineState {
    bold: bool,
    italic: bool,
    uppercase: bool,
    small_caps: bool,
    superscript: bool,
    subscript: bool,
    underline: bool,
    strikethrough: bool,
    font_family: Option<String>,
    font_size_em: Option<f32>,
    letter_spacing_em: Option<f32>,
    footnote_id: Option<String>,
    link_href: Option<String>,
}

/// Callback type for loading an image by its relative `src` attribute from the EPUB archive.
pub type ImageLoader<'a> = &'a mut dyn FnMut(&str) -> Option<Vec<u8>>;

/// Parse an XHTML chapter document into a sequence of semantic `Block`s.
pub fn parse_xhtml_blocks(
    xhtml: &str,
    stylesheet: &CssStyleSheet,
    load_image: ImageLoader<'_>,
) -> (Option<String>, Vec<Block>) {
    let (title, blocks, _footnotes) = parse_xhtml_chapter(xhtml, stylesheet, load_image);
    (title, blocks)
}

/// Parse an XHTML chapter document into `(title, blocks, footnotes)`.
pub fn parse_xhtml_chapter(
    xhtml: &str,
    stylesheet: &CssStyleSheet,
    load_image: ImageLoader<'_>,
) -> (Option<String>, Vec<Block>, HashMap<String, String>) {
    let mut cursor = Cursor::new(xhtml.as_bytes());
    let dom = html5ever::parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut cursor)
        .unwrap_or_else(|_| RcDom::default());

    // Collect any `<style>` tags in `<head>` or `<body>` into a local stylesheet copy
    let mut local_css = stylesheet.clone();
    let mut title_text: Option<String> = None;
    collect_head_info(&dom.document, &mut local_css, &mut title_text);

    // Find `<body>` if present, otherwise walk from document root
    let body = find_element(&dom.document, "body").unwrap_or_else(|| dom.document.clone());

    // Pre-scan footnote references and footnote definitions in this chapter
    let mut noteref_targets: HashSet<String> = HashSet::new();
    collect_noteref_targets(&body, false, &mut noteref_targets);

    let mut footnotes: HashMap<String, String> = HashMap::new();
    let mut skip_aside_ids: HashSet<String> = HashSet::new();
    collect_footnote_defs(&body, &noteref_targets, &mut footnotes, &mut skip_aside_ids);

    let mut ancestor_classes: Vec<String> = Vec::new();
    let mut default_block_style = BlockStyle::default();
    if let NodeData::Element { ref attrs, .. } = body.data {
        let attrs_ref = attrs.borrow();
        let class_str = get_attr(&attrs_ref, "class").unwrap_or_default();
        let body_classes: Vec<&str> = class_str.split_whitespace().collect();
        let body_inline = get_attr(&attrs_ref, "style");
        let body_decl = local_css.resolve("body", &body_classes, body_inline.as_deref());
        // Inherit body-level alignment & indentation (e.g. `<body class="class-0">` -> `text-indent: 1.5em`).
        // Deliberately do NOT lock `font_family` from prose `<body>` tags so the user's Font picker
        // always works, EXCEPT when `<body>` is explicitly a centered+uppercase part-title page
        // (e.g. `<body class="class-1">` in Gai-Jin with `Majesty` + `text-align: center; text-transform: uppercase`).
        if let Some(a) = body_decl.align {
            default_block_style.align = a;
        }
        if let Some(v) = body_decl.text_indent_em {
            default_block_style.text_indent_em = v;
        }
        if body_decl.align == Some(TextAlign::Center) && body_decl.uppercase == Some(true) {
            default_block_style.uppercase = true;
            if let Some(ref fam) = body_decl.font_family {
                default_block_style.font_family = Some(fam.clone());
            }
        }
        for c in body_classes {
            ancestor_classes.push(c.to_ascii_lowercase());
        }
    }

    let mut blocks = Vec::new();
    walk_blocks(
        &body,
        &local_css,
        &default_block_style,
        &mut ancestor_classes,
        &skip_aside_ids,
        load_image,
        &mut blocks,
    );

    (title_text, blocks, footnotes)
}

fn collect_head_info(node: &Handle, css: &mut CssStyleSheet, title: &mut Option<String>) {
    if let NodeData::Element { ref name, .. } = node.data {
        let tag = name.local.as_ref().to_ascii_lowercase();
        if tag == "style" {
            let text = collect_plain_text(node);
            if !text.trim().is_empty() {
                css.parse_css(&text);
            }
            return;
        }
        if tag == "title" && title.is_none() {
            let text = collect_plain_text(node);
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                *title = Some(trimmed.to_string());
            }
            return;
        }
    }
    for child in node.children.borrow().iter() {
        collect_head_info(child, css, title);
    }
}

fn find_element(node: &Handle, target_tag: &str) -> Option<Handle> {
    if let NodeData::Element { ref name, .. } = node.data {
        if name.local.as_ref().eq_ignore_ascii_case(target_tag) {
            return Some(node.clone());
        }
    }
    for child in node.children.borrow().iter() {
        if let Some(found) = find_element(child, target_tag) {
            return Some(found);
        }
    }
    None
}

fn collect_plain_text(node: &Handle) -> String {
    let mut out = String::new();
    match node.data {
        NodeData::Text { ref contents } => {
            out.push_str(&contents.borrow());
        }
        _ => {
            for child in node.children.borrow().iter() {
                out.push_str(&collect_plain_text(child));
            }
        }
    }
    out
}

fn get_attr(attrs: &[html5ever::Attribute], key: &str) -> Option<String> {
    for attr in attrs {
        if attr.name.local.as_ref().eq_ignore_ascii_case(key) {
            return Some(attr.value.to_string());
        }
    }
    None
}

/// Extract `epub:type` attribute (handles both HTML5 literal `epub:type` and XML namespace `type`).
fn get_epub_type(attrs: &[html5ever::Attribute]) -> Option<String> {
    for attr in attrs {
        let local = attr.name.local.as_ref();
        if local.eq_ignore_ascii_case("epub:type")
            || (local.eq_ignore_ascii_case("type")
                && attr
                    .name
                    .ns
                    .as_ref()
                    .to_ascii_lowercase()
                    .contains("epub"))
        {
            return Some(attr.value.to_string());
        }
    }
    None
}

fn extract_fragment(href: &str) -> Option<String> {
    let (_, frag) = href.split_once('#')?;
    let trimmed = frag.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn contains_tag(node: &Handle, target: &str) -> bool {
    for child in node.children.borrow().iter() {
        if let NodeData::Element { ref name, .. } = child.data {
            if name.local.as_ref().eq_ignore_ascii_case(target) {
                return true;
            }
            if contains_tag(child, target) {
                return true;
            }
        }
    }
    false
}

/// Detect whether an `<a>` element is a footnote reference and return its target ID.
///
/// Same-document references (`#fn1`) return `"fn1"`; cross-file references
/// (`notes.xhtml` or `notes.xhtml#fn1`) return `"__file__:notes.xhtml"` /
/// `"__file__:notes.xhtml#fn1"` so `inkwell-epub` can resolve them from the archive.
fn detect_noteref_id(
    node: &Handle,
    attrs: &[html5ever::Attribute],
    classes: &[&str],
    in_sup: bool,
) -> Option<String> {
    let href = get_attr(attrs, "href")?;
    let trimmed = href.trim();
    if trimmed.is_empty() {
        return None;
    }

    let epub_type = get_epub_type(attrs)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let role = get_attr(attrs, "role")
        .unwrap_or_default()
        .to_ascii_lowercase();

    let is_noteref_attr = epub_type
        .split_whitespace()
        .any(|t| t == "noteref" || t == "footnote-ref")
        || role == "doc-noteref";
    let is_noteref_class = classes.iter().any(|c| {
        let cl = c.to_ascii_lowercase();
        cl.contains("noteref") || cl.contains("footnote") || cl == "fn" || cl == "fnref"
    });
    let looks_like_noteref =
        is_noteref_attr || is_noteref_class || in_sup || contains_tag(node, "sup");
    if !looks_like_noteref {
        return None;
    }

    if trimmed.starts_with('#') {
        return extract_fragment(trimmed);
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("mailto:")
        || lower.starts_with("javascript:")
    {
        return None;
    }

    let file_part = trimmed.split('#').next().unwrap_or("");
    let file_lower = file_part.to_ascii_lowercase();
    if file_lower.ends_with(".xhtml") || file_lower.ends_with(".html") || file_lower.ends_with(".htm")
    {
        Some(format!("__file__:{trimmed}"))
    } else {
        extract_fragment(trimmed)
    }
}

/// Extract clean footnote text from a standalone or target XHTML document.
pub(crate) fn extract_footnote_from_xhtml(xhtml: &str, frag: Option<&str>) -> Option<String> {
    let mut cursor = Cursor::new(xhtml.as_bytes());
    let dom = html5ever::parse_document(RcDom::default(), Default::default())
        .from_utf8()
        .read_from(&mut cursor)
        .ok()?;
    let body = find_element(&dom.document, "body").unwrap_or_else(|| dom.document.clone());
    let target = frag
        .and_then(|id| find_element_by_id(&body, id))
        .or_else(|| find_element(&body, "aside"))
        .unwrap_or(body);
    let text = clean_footnote_text(&collect_plain_text(&target));
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn find_element_by_id(node: &Handle, target_id: &str) -> Option<Handle> {
    for child in node.children.borrow().iter() {
        if let NodeData::Element { ref attrs, .. } = child.data {
            if get_attr(&attrs.borrow(), "id").as_deref() == Some(target_id) {
                return Some(child.clone());
            }
        }
        if let Some(found) = find_element_by_id(child, target_id) {
            return Some(found);
        }
    }
    None
}

fn collect_noteref_targets(node: &Handle, in_sup: bool, out: &mut HashSet<String>) {
    for child in node.children.borrow().iter() {
        if let NodeData::Element {
            ref name,
            ref attrs,
            ..
        } = child.data
        {
            let tag = name.local.as_ref().to_ascii_lowercase();
            let next_sup = in_sup || tag == "sup";
            if tag == "a" {
                let attrs_ref = attrs.borrow();
                let class_str = get_attr(&attrs_ref, "class").unwrap_or_default();
                let classes: Vec<&str> = class_str.split_whitespace().collect();
                if let Some(frag) = detect_noteref_id(child, &attrs_ref, &classes, in_sup) {
                    out.insert(frag);
                }
            }
            collect_noteref_targets(child, next_sup, out);
        }
    }
}

fn clean_footnote_text(raw: &str) -> String {
    let collapsed = collapse_whitespace(raw);
    let mut trimmed = collapsed.trim().to_string();
    // Strip common trailing back-link glyphs (↩, ↑, ↵, ⌃, ⇧)
    while let Some(last) = trimmed.chars().last() {
        if matches!(last, '↩' | '↑' | '↵' | '⌃' | '⇧' | '\u{FE0E}' | '\u{FE0F}') {
            trimmed.pop();
            trimmed = trimmed.trim_end().to_string();
        } else {
            break;
        }
    }
    trimmed
}

fn collect_footnote_defs(
    node: &Handle,
    noteref_targets: &HashSet<String>,
    footnotes: &mut HashMap<String, String>,
    skip_aside_ids: &mut HashSet<String>,
) {
    for child in node.children.borrow().iter() {
        if let NodeData::Element {
            ref name,
            ref attrs,
            ..
        } = child.data
        {
            let tag = name.local.as_ref().to_ascii_lowercase();
            let attrs_ref = attrs.borrow();
            let id = get_attr(&attrs_ref, "id");
            let epub_type = get_epub_type(&attrs_ref)
                .unwrap_or_default()
                .to_ascii_lowercase();
            let role = get_attr(&attrs_ref, "role")
                .unwrap_or_default()
                .to_ascii_lowercase();

            let is_aside_footnote = tag == "aside"
                && (epub_type
                    .split_whitespace()
                    .any(|t| matches!(t, "footnote" | "endnote" | "rearnote" | "note"))
                    || matches!(role.as_str(), "doc-footnote" | "doc-endnote"));

            if let Some(ref elem_id) = id {
                if is_aside_footnote || noteref_targets.contains(elem_id) {
                    let text = clean_footnote_text(&collect_plain_text(child));
                    if !text.is_empty() {
                        if is_aside_footnote
                            && noteref_targets.contains(elem_id)
                            && text.chars().count() <= 260
                        {
                            skip_aside_ids.insert(elem_id.clone());
                        }
                        footnotes.entry(elem_id.clone()).or_insert(text);
                    }
                }
            }

            drop(attrs_ref);
            collect_footnote_defs(child, noteref_targets, footnotes, skip_aside_ids);
        }
    }
}

fn walk_blocks(
    node: &Handle,
    css: &CssStyleSheet,
    inherited: &BlockStyle,
    ancestor_classes: &mut Vec<String>,
    skip_aside_ids: &HashSet<String>,
    load_image: ImageLoader<'_>,
    blocks: &mut Vec<Block>,
) {
    for child in node.children.borrow().iter() {
        match child.data {
            NodeData::Element {
                ref name,
                ref attrs,
                ..
            } => {
                let tag = name.local.as_ref().to_ascii_lowercase();
                if matches!(tag.as_str(), "head" | "script" | "style" | "nav" | "meta" | "link") {
                    continue;
                }

                let attrs_ref = attrs.borrow();
                if tag == "aside" {
                    if let Some(id) = get_attr(&attrs_ref, "id") {
                        if skip_aside_ids.contains(&id) {
                            continue;
                        }
                    }
                }
                let class_str = get_attr(&attrs_ref, "class").unwrap_or_default();
                let classes: Vec<&str> = class_str.split_whitespace().collect();
                let inline_style = get_attr(&attrs_ref, "style");
                let epub_type = get_epub_type(&attrs_ref)
                    .unwrap_or_default()
                    .to_ascii_lowercase();

                let decl = css.resolve_with_ancestors(
                    &tag,
                    &classes,
                    ancestor_classes,
                    inline_style.as_deref(),
                );

                match tag.as_str() {
                    "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                        let level: u8 = tag[1..].parse().unwrap_or(2).min(3);
                        let mut style = default_heading_style(level);
                        // Inherit wrapper container styles (e.g. `<div class="class_s85"><h3 class="heading_sD1">` in Shogun)
                        if inherited.font_family.is_some() {
                            style.font_family = inherited.font_family.clone();
                        }
                        if matches!(inherited.align, TextAlign::Center | TextAlign::Right) {
                            style.align = inherited.align;
                        }
                        if inherited.uppercase {
                            style.uppercase = true;
                        }
                        if inherited.letter_spacing_em > 0.0 {
                            style.letter_spacing_em = inherited.letter_spacing_em;
                        }
                        if inherited.margin_left_em > 0.0 {
                            style.margin_left_em = inherited.margin_left_em;
                        }
                        if inherited.margin_right_em > 0.0 {
                            style.margin_right_em = inherited.margin_right_em;
                        }
                        if inherited.margin_bottom_em > style.margin_bottom_em {
                            style.margin_bottom_em = inherited.margin_bottom_em;
                        }
                        decl.apply_to_block_style(&mut style);
                        // Respect explicit CSS weight or non-bold display fonts (like Shogun's Majesty headings)
                        let default_bold = style.font_family.is_none();
                        let base_inline = inline_from_block(&style, &decl, default_bold);
                        let spans = collect_spans(child, css, &base_inline);
                        if !spans.is_empty() {
                            blocks.push(Block::Heading { level, style, spans });
                            if decl.border_bottom == Some(true) {
                                blocks.push(Block::Rule);
                            }
                        }
                    }
                    "hr" => {
                        blocks.push(Block::Rule);
                    }
                    "img" => {
                        if let Some(src) = get_attr(&attrs_ref, "src") {
                            let alt = get_attr(&attrs_ref, "alt").unwrap_or_default();
                            if let Some(bytes) = load_image(&src) {
                                blocks.push(Block::Image { bytes, alt });
                            }
                        }
                    }
                    "svg" => {
                        if let Some((src, alt)) = find_svg_image(child) {
                            if let Some(bytes) = load_image(&src) {
                                blocks.push(Block::Image { bytes, alt });
                            }
                        }
                    }
                    "p" | "li" | "figcaption" | "pre" => {
                        // Nested list items (e.g. `<li><p>Book One</p><ul><li>...</li></ul></li>` in ASOIAF TOC):
                        // recurse into block children instead of flattening all nested items into one run-on line!
                        if tag == "li" && has_block_children(child) {
                            let mut nested_style = inherited.clone();
                            nested_style.align = TextAlign::Left;
                            nested_style.text_indent_em = 0.0;
                            nested_style.margin_left_em += 1.0;
                            decl.apply_to_block_style(&mut nested_style);
                            let saved_len = ancestor_classes.len();
                            for c in &classes {
                                ancestor_classes.push(c.to_ascii_lowercase());
                            }
                            walk_blocks(
                                child,
                                css,
                                &nested_style,
                                ancestor_classes,
                                skip_aside_ids,
                                load_image,
                                blocks,
                            );
                            ancestor_classes.truncate(saved_len);
                            continue;
                        }

                        // Check if this paragraph is just an image wrapper
                        if let Some((src, alt)) = find_sole_image(child) {
                            if let Some(bytes) = load_image(&src) {
                                blocks.push(Block::Image { bytes, alt });
                                continue;
                            }
                        }

                        // Check if it is an explicit scene-break class
                        let is_scene_break_class = classes.iter().any(|c| {
                            let cl = c.to_ascii_lowercase();
                            cl.contains("scene-break")
                                || cl.contains("scenebreak")
                                || cl.contains("se-break")
                                || cl == "asterism"
                                || cl == "ornament"
                        });

                        let mut style = inherited.clone();
                        // Standard paragraph defaults before CSS overrides
                        if tag == "p" && style.text_indent_em == 0.0 && style.align == TextAlign::Justify {
                            style.text_indent_em = 1.2;
                        }
                        if tag == "li" {
                            style.align = TextAlign::Left;
                            style.text_indent_em = 0.0;
                            style.margin_left_em += 1.0;
                            style.margin_bottom_em = style.margin_bottom_em.max(0.25);
                        }
                        // Standard Ebooks verse indentation classes (.i1 .. .i4)
                        for c in &classes {
                            match c.to_ascii_lowercase().as_str() {
                                "i1" => { style.margin_left_em += 1.0; style.text_indent_em = 0.0; }
                                "i2" => { style.margin_left_em += 2.0; style.text_indent_em = 0.0; }
                                "i3" => { style.margin_left_em += 3.0; style.text_indent_em = 0.0; }
                                "i4" => { style.margin_left_em += 4.0; style.text_indent_em = 0.0; }
                                _ => {}
                            }
                        }
                        decl.apply_to_block_style(&mut style);

                        let in_epigraph = ancestor_classes.iter().any(|c| c == "__se_epigraph");
                        let is_signature = epub_type.contains("signature")
                            || classes.iter().any(|c| c.eq_ignore_ascii_case("signature"));
                        let is_salutation = epub_type.contains("salutation")
                            || classes.iter().any(|c| c.eq_ignore_ascii_case("salutation"));
                        let is_telegram = classes.iter().any(|c| c.eq_ignore_ascii_case("telegram"));

                        let mut base_inline = inline_from_block(&style, &decl, false);
                        if in_epigraph {
                            style.text_indent_em = 0.0;
                            if decl.italic.is_none() {
                                base_inline.italic = true;
                            }
                        }
                        if is_signature {
                            style.align = TextAlign::Right;
                            style.text_indent_em = 0.0;
                            base_inline.small_caps = true;
                        } else if is_salutation {
                            style.text_indent_em = 0.0;
                            if decl.italic.is_none() {
                                base_inline.italic = true;
                            }
                        }
                        if is_telegram {
                            base_inline.small_caps = true;
                        }
                        let mut spans = collect_spans(child, css, &base_inline);
                        if tag == "li" && !spans.is_empty() {
                            let mut bullet = spans[0].clone();
                            bullet.text = "• ".to_string();
                            bullet.bold = false;
                            bullet.italic = false;
                            spans.insert(0, bullet);
                        }

                        if is_scene_break_class {
                            let sym: String = spans.iter().map(|s| s.text.as_str()).collect();
                            let trimmed = sym.trim();
                            blocks.push(Block::SceneBreak {
                                symbol: if trimmed.is_empty() {
                                    "* * *".to_string()
                                } else {
                                    trimmed.to_string()
                                },
                            });
                        } else if !spans.is_empty() {
                            // Heuristic: short symbol-only centered paragraph -> SceneBreak
                            let plain: String = spans.iter().map(|s| s.text.as_str()).collect();
                            let trimmed = plain.trim();
                            if is_ornamental_scene_break(trimmed, style.align) {
                                blocks.push(Block::SceneBreak {
                                    symbol: trimmed.to_string(),
                                });
                            } else {
                                // Clean `h1 + p, .scene-break + p { text-indent: 0 }` behavior
                                if matches!(
                                    blocks.last(),
                                    Some(Block::Heading { .. } | Block::SceneBreak { .. })
                                ) {
                                    style.text_indent_em = 0.0;
                                }
                                blocks.push(Block::Paragraph { style, spans });
                            }
                        }
                    }
                    "table" | "thead" | "tbody" | "tfoot" => {
                        let saved_len = ancestor_classes.len();
                        for c in &classes {
                            ancestor_classes.push(c.to_ascii_lowercase());
                        }
                        walk_blocks(
                            child,
                            css,
                            inherited,
                            ancestor_classes,
                            skip_aside_ids,
                            load_image,
                            blocks,
                        );
                        ancestor_classes.truncate(saved_len);
                    }
                    "tr" => {
                        let mut row_style = inherited.clone();
                        row_style.align = TextAlign::Left;
                        row_style.text_indent_em = 0.0;
                        row_style.margin_top_em = 0.1;
                        row_style.margin_bottom_em = 0.35;
                        decl.apply_to_block_style(&mut row_style);

                        let mut row_spans: Vec<StyledSpan> = Vec::new();
                        let mut cell_count = 0usize;
                        for cell in child.children.borrow().iter() {
                            if let NodeData::Element {
                                name: ref cname,
                                attrs: ref cattrs,
                                ..
                            } = cell.data
                            {
                                let ctag = cname.local.as_ref().to_ascii_lowercase();
                                if ctag == "td" || ctag == "th" {
                                    let cattrs_ref = cattrs.borrow();
                                    let ccls_str = get_attr(&cattrs_ref, "class").unwrap_or_default();
                                    let cclasses: Vec<&str> = ccls_str.split_whitespace().collect();
                                    let cinline = get_attr(&cattrs_ref, "style");
                                    let cdecl = css.resolve_with_ancestors(
                                        &ctag,
                                        &cclasses,
                                        ancestor_classes,
                                        cinline.as_deref(),
                                    );
                                    let base_inline =
                                        inline_from_block(&row_style, &cdecl, ctag == "th");
                                    let cell_spans = collect_spans(cell, css, &base_inline);
                                    if !cell_spans.is_empty() {
                                        if cell_count > 0 {
                                            row_spans.push(StyledSpan {
                                                text: "  ·  ".to_string(),
                                                font_family: row_style.font_family.clone(),
                                                ..Default::default()
                                            });
                                        }
                                        row_spans.extend(cell_spans);
                                        cell_count += 1;
                                    }
                                }
                            }
                        }
                        if !row_spans.is_empty() {
                            blocks.push(Block::Paragraph {
                                style: row_style,
                                spans: row_spans,
                            });
                        }
                    }
                    "cite" => {
                        let mut style = inherited.clone();
                        style.align = TextAlign::Right;
                        style.text_indent_em = 0.0;
                        style.margin_top_em = style.margin_top_em.max(0.45);
                        decl.apply_to_block_style(&mut style);
                        let mut base_inline = inline_from_block(&style, &decl, false);
                        if ancestor_classes.iter().any(|c| c == "__se_epigraph") {
                            base_inline.italic = false;
                            base_inline.small_caps = true;
                        } else if decl.italic.is_none() {
                            base_inline.italic = true;
                        }
                        let spans = collect_spans(child, css, &base_inline);
                        if !spans.is_empty() {
                            blocks.push(Block::Paragraph { style, spans });
                        }
                    }
                    "div" | "section" | "article" | "blockquote" | "header" | "footer"
                    | "aside" | "main" | "ul" | "ol" | "figure" => {
                        let mut child_style = inherited.clone();
                        let is_epigraph_block = epub_type.contains("epigraph")
                            || classes.iter().any(|c| c.eq_ignore_ascii_case("epigraph"));
                        let is_letter_block = epub_type.contains("letter")
                            || classes.iter().any(|c| c.eq_ignore_ascii_case("letter"));
                        if tag == "blockquote" || is_epigraph_block {
                            child_style.margin_left_em = child_style.margin_left_em.max(1.5);
                            child_style.margin_right_em = child_style.margin_right_em.max(1.5);
                            child_style.margin_top_em = child_style.margin_top_em.max(0.6);
                            child_style.margin_bottom_em = child_style.margin_bottom_em.max(0.6);
                        } else if is_letter_block {
                            child_style.margin_left_em = child_style.margin_left_em.max(1.2);
                            child_style.margin_right_em = child_style.margin_right_em.max(1.2);
                        }
                        decl.apply_to_block_style(&mut child_style);

                        // If container has direct text/inline content without block children,
                        // emit it as a paragraph.
                        if has_block_children(child) {
                            let saved_len = ancestor_classes.len();
                            for c in &classes {
                                ancestor_classes.push(c.to_ascii_lowercase());
                            }
                            if is_epigraph_block {
                                ancestor_classes.push("__se_epigraph".to_string());
                            }
                            walk_blocks(
                                child,
                                css,
                                &child_style,
                                ancestor_classes,
                                skip_aside_ids,
                                load_image,
                                blocks,
                            );
                            ancestor_classes.truncate(saved_len);
                        } else {
                            // Check for lone image
                            if let Some((src, alt)) = find_sole_image(child) {
                                if let Some(bytes) = load_image(&src) {
                                    blocks.push(Block::Image { bytes, alt });
                                    continue;
                                }
                            }
                            let base_inline = inline_from_block(&child_style, &decl, false);
                            let spans = collect_spans(child, css, &base_inline);
                            if !spans.is_empty() {
                                if matches!(
                                    blocks.last(),
                                    Some(Block::Heading { .. } | Block::SceneBreak { .. })
                                ) {
                                    child_style.text_indent_em = 0.0;
                                }
                                blocks.push(Block::Paragraph {
                                    style: child_style,
                                    spans,
                                });
                            }
                        }
                    }
                    _ => {
                        // Recurse into unknown wrapper tags
                        let saved_len = ancestor_classes.len();
                        for c in &classes {
                            ancestor_classes.push(c.to_ascii_lowercase());
                        }
                        walk_blocks(
                            child,
                            css,
                            inherited,
                            ancestor_classes,
                            skip_aside_ids,
                            load_image,
                            blocks,
                        );
                        ancestor_classes.truncate(saved_len);
                    }
                }
            }
            NodeData::Text { ref contents } => {
                let raw = contents.borrow();
                let collapsed = collapse_whitespace(&raw);
                let trimmed = collapsed.trim();
                if !trimmed.is_empty() {
                    blocks.push(Block::Paragraph {
                        style: inherited.clone(),
                        spans: vec![StyledSpan {
                            text: trimmed.to_string(),
                            uppercase: inherited.uppercase,
                            font_family: inherited.font_family.clone(),
                            ..Default::default()
                        }],
                    });
                }
            }
            _ => {}
        }
    }
}

fn default_heading_style(level: u8) -> BlockStyle {
    match level {
        1 => BlockStyle {
            align: TextAlign::Center,
            text_indent_em: 0.0,
            margin_top_em: 1.8,
            margin_bottom_em: 1.2,
            margin_left_em: 0.0,
            margin_right_em: 0.0,
            font_family: None,
            font_size_em: 1.55,
            uppercase: false,
            letter_spacing_em: 0.04,
        },
        2 => BlockStyle {
            align: TextAlign::Center,
            text_indent_em: 0.0,
            margin_top_em: 1.4,
            margin_bottom_em: 0.9,
            margin_left_em: 0.0,
            margin_right_em: 0.0,
            font_family: None,
            font_size_em: 1.3,
            uppercase: false,
            letter_spacing_em: 0.02,
        },
        _ => BlockStyle {
            align: TextAlign::Left,
            text_indent_em: 0.0,
            margin_top_em: 1.1,
            margin_bottom_em: 0.6,
            margin_left_em: 0.0,
            margin_right_em: 0.0,
            font_family: None,
            font_size_em: 1.12,
            uppercase: false,
            letter_spacing_em: 0.0,
        },
    }
}

fn inline_from_block(
    style: &BlockStyle,
    decl: &crate::css::CssDecl,
    default_bold: bool,
) -> InlineState {
    InlineState {
        bold: decl.bold.unwrap_or(default_bold),
        italic: decl.italic.unwrap_or(false),
        uppercase: style.uppercase || decl.uppercase.unwrap_or(false),
        small_caps: decl.small_caps.unwrap_or(false),
        superscript: false,
        subscript: false,
        underline: decl.underline.unwrap_or(false),
        strikethrough: decl.strikethrough.unwrap_or(false),
        font_family: style.font_family.clone(),
        font_size_em: None,
        letter_spacing_em: if style.letter_spacing_em != 0.0 {
            Some(style.letter_spacing_em)
        } else {
            None
        },
        footnote_id: None,
        link_href: None,
    }
}

fn has_block_children(node: &Handle) -> bool {
    for child in node.children.borrow().iter() {
        if let NodeData::Element { ref name, .. } = child.data {
            let tag = name.local.as_ref().to_ascii_lowercase();
            if matches!(
                tag.as_str(),
                "p" | "div"
                    | "section"
                    | "article"
                    | "blockquote"
                    | "h1"
                    | "h2"
                    | "h3"
                    | "h4"
                    | "h5"
                    | "h6"
                    | "hr"
                    | "ul"
                    | "ol"
                    | "li"
                    | "figure"
                    | "figcaption"
                    | "header"
                    | "footer"
                    | "pre"
            ) {
                return true;
            }
        }
    }
    false
}

fn find_sole_image(node: &Handle) -> Option<(String, String)> {
    let mut found: Option<(String, String)> = None;
    for child in node.children.borrow().iter() {
        match child.data {
            NodeData::Text { ref contents } => {
                if !contents.borrow().trim().is_empty() {
                    return None;
                }
            }
            NodeData::Element {
                ref name,
                ref attrs,
                ..
            } => {
                let tag = name.local.as_ref().to_ascii_lowercase();
                if tag == "img" {
                    if found.is_some() {
                        return None;
                    }
                    let attrs_ref = attrs.borrow();
                    let src = get_attr(&attrs_ref, "src")?;
                    let alt = get_attr(&attrs_ref, "alt").unwrap_or_default();
                    found = Some((src, alt));
                } else if tag == "svg" {
                    if found.is_some() {
                        return None;
                    }
                    found = find_svg_image(child);
                } else if matches!(tag.as_str(), "span" | "a") {
                    if let Some(inner) = find_sole_image(child) {
                        if found.is_some() {
                            return None;
                        }
                        found = Some(inner);
                    } else if !collect_plain_text(child).trim().is_empty() {
                        return None;
                    }
                } else {
                    return None;
                }
            }
            _ => {}
        }
    }
    found
}

fn find_svg_image(node: &Handle) -> Option<(String, String)> {
    for child in node.children.borrow().iter() {
        if let NodeData::Element {
            ref name,
            ref attrs,
            ..
        } = child.data
        {
            if name.local.as_ref().eq_ignore_ascii_case("image") {
                let attrs_ref = attrs.borrow();
                for attr in attrs_ref.iter() {
                    let local = attr.name.local.as_ref();
                    if local.eq_ignore_ascii_case("href") {
                        return Some((attr.value.to_string(), String::new()));
                    }
                }
            }
            if let Some(res) = find_svg_image(child) {
                return Some(res);
            }
        }
    }
    None
}

fn collect_spans(node: &Handle, css: &CssStyleSheet, base: &InlineState) -> Vec<StyledSpan> {
    let mut raw_spans = Vec::new();
    collect_spans_rec(node, css, base, &mut raw_spans);

    // Trim leading whitespace on first span and trailing whitespace on last span
    if let Some(first) = raw_spans.first_mut() {
        let trimmed = first.text.trim_start().to_string();
        first.text = trimmed;
    }
    if let Some(last) = raw_spans.last_mut() {
        let trimmed = last.text.trim_end().to_string();
        last.text = trimmed;
    }

    // Remove empty spans and merge adjacent identical spans
    let mut merged: Vec<StyledSpan> = Vec::new();
    for span in raw_spans {
        if span.text.is_empty() {
            continue;
        }
        if let Some(prev) = merged.last_mut() {
            if prev.bold == span.bold
                && prev.italic == span.italic
                && prev.uppercase == span.uppercase
                && prev.small_caps == span.small_caps
                && prev.superscript == span.superscript
                && prev.subscript == span.subscript
                && prev.underline == span.underline
                && prev.strikethrough == span.strikethrough
                && prev.font_family == span.font_family
                && prev.font_size_em == span.font_size_em
                && prev.letter_spacing_em == span.letter_spacing_em
                && prev.footnote_id == span.footnote_id
                && prev.link_href == span.link_href
            {
                // Avoid double spaces across span boundaries
                if prev.text.ends_with(' ') && span.text.starts_with(' ') {
                    prev.text.push_str(&span.text[1..]);
                } else {
                    prev.text.push_str(&span.text);
                }
                continue;
            }
        }
        merged.push(span);
    }

    merged
}

fn collect_spans_rec(
    node: &Handle,
    css: &CssStyleSheet,
    state: &InlineState,
    out: &mut Vec<StyledSpan>,
) {
    for child in node.children.borrow().iter() {
        match child.data {
            NodeData::Text { ref contents } => {
                let raw = contents.borrow();
                let collapsed = collapse_whitespace(&raw);
                if !collapsed.is_empty() {
                    out.push(StyledSpan {
                        text: collapsed,
                        bold: state.bold,
                        italic: state.italic,
                        uppercase: state.uppercase,
                        small_caps: state.small_caps,
                        superscript: state.superscript,
                        subscript: state.subscript,
                        underline: state.underline,
                        strikethrough: state.strikethrough,
                        font_family: state.font_family.clone(),
                        font_size_em: state.font_size_em,
                        letter_spacing_em: state.letter_spacing_em,
                        footnote_id: state.footnote_id.clone(),
                        link_href: state.link_href.clone(),
                    });
                }
            }
            NodeData::Element {
                ref name,
                ref attrs,
                ..
            } => {
                let tag = name.local.as_ref().to_ascii_lowercase();
                if tag == "br" {
                    out.push(StyledSpan {
                        text: "\n".to_string(),
                        bold: state.bold,
                        italic: state.italic,
                        uppercase: state.uppercase,
                        small_caps: state.small_caps,
                        superscript: state.superscript,
                        subscript: state.subscript,
                        underline: state.underline,
                        strikethrough: state.strikethrough,
                        font_family: state.font_family.clone(),
                        font_size_em: state.font_size_em,
                        letter_spacing_em: state.letter_spacing_em,
                        footnote_id: state.footnote_id.clone(),
                        link_href: state.link_href.clone(),
                    });
                    continue;
                }
                if matches!(tag.as_str(), "script" | "style" | "img" | "svg") {
                    continue;
                }

                let attrs_ref = attrs.borrow();
                let class_str = get_attr(&attrs_ref, "class").unwrap_or_default();
                let classes: Vec<&str> = class_str.split_whitespace().collect();
                let inline_style = get_attr(&attrs_ref, "style");

                let decl = css.resolve(&tag, &classes, inline_style.as_deref());
                let mut next = state.clone();

                let inline_epub_type = get_epub_type(&attrs_ref)
                    .unwrap_or_default()
                    .to_ascii_lowercase();

                match tag.as_str() {
                    // Standard Ebooks core.css italic inversion: <em>/<i> inside italic context flips to roman
                    "em" | "i" => next.italic = !state.italic,
                    "cite" | "dfn" | "var" => next.italic = true,
                    "strong" | "b" => next.bold = true,
                    "abbr" => {
                        if inline_epub_type.contains("se:era")
                            || classes.iter().any(|c| {
                                c.eq_ignore_ascii_case("era") || c.eq_ignore_ascii_case("eoc")
                            })
                        {
                            next.small_caps = true;
                        }
                    }
                    "small" => next.font_size_em = Some(next.font_size_em.unwrap_or(1.0) * 0.85),
                    "sup" => {
                        next.superscript = true;
                        next.subscript = false;
                    }
                    "sub" => {
                        next.subscript = true;
                        next.superscript = false;
                    }
                    "u" | "ins" => next.underline = true,
                    "s" | "del" | "strike" => next.strikethrough = true,
                    "a" => {
                        if let Some(fn_id) =
                            detect_noteref_id(child, &attrs_ref, &classes, state.superscript)
                        {
                            next.footnote_id = Some(fn_id);
                        } else if let Some(href) = get_attr(&attrs_ref, "href") {
                            let trimmed = href.trim();
                            let lower = trimmed.to_ascii_lowercase();
                            if !trimmed.is_empty()
                                && !lower.starts_with("http://")
                                && !lower.starts_with("https://")
                                && !lower.starts_with("mailto:")
                                && !lower.starts_with("javascript:")
                            {
                                next.link_href = Some(trimmed.to_string());
                            }
                        }
                    }
                    _ => {}
                }

                if let Some(b) = decl.bold {
                    next.bold = b;
                }
                if let Some(i) = decl.italic {
                    next.italic = i;
                }
                if let Some(u) = decl.uppercase {
                    next.uppercase = u;
                }
                if let Some(sc) = decl.small_caps {
                    next.small_caps = sc;
                }
                if let Some(ul) = decl.underline {
                    next.underline = ul;
                }
                if let Some(st) = decl.strikethrough {
                    next.strikethrough = st;
                }
                if let Some(ref f) = decl.font_family {
                    next.font_family = Some(f.clone());
                }
                if let Some(sz) = decl.font_size_em {
                    next.font_size_em = Some(sz);
                }
                if let Some(ls) = decl.letter_spacing_em {
                    next.letter_spacing_em = Some(ls);
                }

                drop(attrs_ref);
                collect_spans_rec(child, css, &next, out);
            }
            _ => {}
        }
    }
}

fn collapse_whitespace(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_ws = false;
    for ch in s.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    out
}

fn is_ornamental_scene_break(trimmed: &str, align: TextAlign) -> bool {
    if trimmed.is_empty() || trimmed.chars().count() > 12 {
        return false;
    }
    let has_alnum = trimmed.chars().any(|c| c.is_alphanumeric());
    if has_alnum {
        return false;
    }
    align == TextAlign::Center
        || trimmed
            .chars()
            .all(|c| c.is_whitespace() || matches!(c, '*' | '•' | '·' | '§' | '❧' | '❦' | '—' | '–' | '-' | '~' | '#' | '♦' | '❖' | '✦' | '✧' | '⁂'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_internal_links_and_ignores_external_urls() {
        let html = r#"<html><body>
            <p><a href="ch02.xhtml">Chapter 2</a> and <a href="https://example.com">External</a></p>
        </body></html>"#;
        let css = CssStyleSheet::default();
        let mut loader = |_src: &str| None;
        let (_title, blocks) = parse_xhtml_blocks(html, &css, &mut loader);
        assert_eq!(blocks.len(), 1);
        let Block::Paragraph { spans, .. } = &blocks[0] else {
            panic!("expected paragraph block");
        };

        let ch2_span = spans
            .iter()
            .find(|s| s.text.contains("Chapter 2"))
            .expect("missing Chapter 2 span");
        assert_eq!(ch2_span.link_href.as_deref(), Some("ch02.xhtml"));

        let ext_span = spans
            .iter()
            .find(|s| s.text.contains("External"))
            .expect("missing External span");
        assert_eq!(ext_span.link_href, None);
    }
}
