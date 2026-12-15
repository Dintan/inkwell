use crate::{BlockStyle, TextAlign};
use cssparser::{Parser, ParserInput, Token};
use std::collections::HashMap;

/// A parsed `@font-face` declaration from an EPUB stylesheet.
#[derive(Debug, Clone)]
pub struct FontFaceDecl {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub src_url: String,
}

/// Partial typographic declarations parsed from a CSS rule or inline `style` attribute.
/// Hardcoded `color` and `background-color` are intentionally ignored for Dark Mode safety.
#[derive(Debug, Clone, Default)]
pub struct CssDecl {
    pub align: Option<TextAlign>,
    pub text_indent_em: Option<f32>,
    pub margin_top_em: Option<f32>,
    pub margin_bottom_em: Option<f32>,
    pub margin_left_em: Option<f32>,
    pub margin_right_em: Option<f32>,
    pub padding_top_em: Option<f32>,
    pub padding_bottom_em: Option<f32>,
    pub padding_left_em: Option<f32>,
    pub padding_right_em: Option<f32>,
    pub border_bottom: Option<bool>,
    pub font_family: Option<String>,
    pub font_size_em: Option<f32>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub uppercase: Option<bool>,
    pub small_caps: Option<bool>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    pub letter_spacing_em: Option<f32>,
}

impl CssDecl {
    pub fn merge_from(&mut self, other: &CssDecl) {
        if other.align.is_some() {
            self.align = other.align;
        }
        if other.text_indent_em.is_some() {
            self.text_indent_em = other.text_indent_em;
        }
        if other.margin_top_em.is_some() {
            self.margin_top_em = other.margin_top_em;
        }
        if other.margin_bottom_em.is_some() {
            self.margin_bottom_em = other.margin_bottom_em;
        }
        if other.margin_left_em.is_some() {
            self.margin_left_em = other.margin_left_em;
        }
        if other.margin_right_em.is_some() {
            self.margin_right_em = other.margin_right_em;
        }
        if other.padding_top_em.is_some() {
            self.padding_top_em = other.padding_top_em;
        }
        if other.padding_bottom_em.is_some() {
            self.padding_bottom_em = other.padding_bottom_em;
        }
        if other.padding_left_em.is_some() {
            self.padding_left_em = other.padding_left_em;
        }
        if other.padding_right_em.is_some() {
            self.padding_right_em = other.padding_right_em;
        }
        if other.border_bottom.is_some() {
            self.border_bottom = other.border_bottom;
        }
        if other.font_family.is_some() {
            self.font_family = other.font_family.clone();
        }
        if other.font_size_em.is_some() {
            self.font_size_em = other.font_size_em;
        }
        if other.bold.is_some() {
            self.bold = other.bold;
        }
        if other.italic.is_some() {
            self.italic = other.italic;
        }
        if other.uppercase.is_some() {
            self.uppercase = other.uppercase;
        }
        if other.small_caps.is_some() {
            self.small_caps = other.small_caps;
        }
        if other.underline.is_some() {
            self.underline = other.underline;
        }
        if other.strikethrough.is_some() {
            self.strikethrough = other.strikethrough;
        }
        if other.letter_spacing_em.is_some() {
            self.letter_spacing_em = other.letter_spacing_em;
        }
    }

    pub fn apply_to_block_style(&self, style: &mut BlockStyle) {
        if let Some(a) = self.align {
            style.align = a;
        }
        if let Some(v) = self.text_indent_em {
            style.text_indent_em = v;
        }
        if let Some(v) = self.margin_top_em {
            style.margin_top_em = v;
        }
        if let Some(v) = self.margin_bottom_em {
            style.margin_bottom_em = v;
        }
        if let Some(v) = self.margin_left_em {
            style.margin_left_em = v;
        }
        if let Some(v) = self.margin_right_em {
            style.margin_right_em = v;
        }
        if let Some(v) = self.padding_top_em {
            style.margin_top_em += v.max(0.0);
        }
        if let Some(v) = self.padding_bottom_em {
            style.margin_bottom_em += v.max(0.0);
        }
        if let Some(v) = self.padding_left_em {
            style.margin_left_em += v.max(0.0);
        }
        if let Some(v) = self.padding_right_em {
            style.margin_right_em += v.max(0.0);
        }
        if let Some(ref f) = self.font_family {
            style.font_family = Some(f.clone());
        }
        if let Some(v) = self.font_size_em {
            style.font_size_em = v;
        }
        if let Some(v) = self.uppercase {
            style.uppercase = v;
        }
        if let Some(v) = self.letter_spacing_em {
            style.letter_spacing_em = v;
        }
    }
}

/// Parsed stylesheet rules + `@font-face` declarations.
#[derive(Debug, Clone, Default)]
pub struct CssStyleSheet {
    /// Rules keyed by normalized simple selector: `"p"`, `"h1"`, `".se-open"`, `"p.se-leadin"`, etc.
    pub rules: HashMap<String, CssDecl>,
    /// Ancestor-scoped descendant/child rules keyed by `(ancestor_class_lower, target_simple_selector)`,
    /// e.g. `.se-dedication p` -> `("se-dedication", "p")`.
    pub ancestor_rules: HashMap<(String, String), CssDecl>,
    pub font_faces: Vec<FontFaceDecl>,
}

impl CssStyleSheet {
    /// Parse a CSS stylesheet string and merge its rules and `@font-face` declarations into `self`.
    pub fn parse_css(&mut self, css: &str) {
        let mut input = ParserInput::new(css);
        let mut parser = Parser::new(&mut input);

        while !parser.is_exhausted() {
            let mut selector_tokens = Vec::new();
            let mut is_at_rule: Option<String> = None;

            // Collect tokens until `{` or `;`
            while let Ok(tok) = parser.next_including_whitespace() {
                match tok {
                    Token::AtKeyword(ref kw)
                        if selector_tokens.iter().all(|s: &String| s.trim().is_empty())
                            && is_at_rule.is_none() =>
                    {
                        selector_tokens.clear();
                        is_at_rule = Some(kw.as_ref().to_ascii_lowercase());
                    }
                    Token::CurlyBracketBlock => {
                        let at_kw = is_at_rule.take();
                        let sel_str = selector_tokens.join("");
                        let _ = parser.parse_nested_block(|block_parser| {
                            if let Some(ref kw) = at_kw {
                                if kw == "font-face" {
                                    if let Some(ff) = parse_font_face_block(block_parser) {
                                        self.font_faces.push(ff);
                                    }
                                }
                                // Skip @media, @page, etc. cleanly
                            } else {
                                let decl = parse_declaration_block(block_parser);
                                for raw_sel in sel_str.split(',') {
                                    if let Some(key) = normalize_selector(raw_sel) {
                                        self.rules.entry(key).or_default().merge_from(&decl);
                                    } else if let Some(anc_key) = parse_ancestor_selector(raw_sel) {
                                        self.ancestor_rules
                                            .entry(anc_key)
                                            .or_default()
                                            .merge_from(&decl);
                                    }
                                }
                            }
                            Ok::<(), cssparser::ParseError<'_, ()>>(())
                        });
                        break;
                    }
                    Token::Semicolon => {
                        // Top-level @import / @charset / @namespace
                        break;
                    }
                    Token::Ident(ref s) => selector_tokens.push(s.as_ref().to_string()),
                    Token::Delim(c) => selector_tokens.push(c.to_string()),
                    Token::WhiteSpace(_) => selector_tokens.push(" ".to_string()),
                    Token::Colon => selector_tokens.push(":".to_string()),
                    Token::Comma => selector_tokens.push(",".to_string()),
                    Token::IDHash(ref s) | Token::Hash(ref s) => {
                        selector_tokens.push(format!("#{}", s.as_ref()));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Resolve matching rules for an element tag, its CSS classes, and optional inline style.
    pub fn resolve(&self, tag: &str, classes: &[&str], inline_style: Option<&str>) -> CssDecl {
        self.resolve_with_ancestors(tag, classes, &[], inline_style)
    }

    /// Resolve matching rules for an element tag, its CSS classes, active ancestor classes,
    /// and optional inline style.
    pub fn resolve_with_ancestors(
        &self,
        tag: &str,
        classes: &[&str],
        ancestor_classes: &[String],
        inline_style: Option<&str>,
    ) -> CssDecl {
        let mut out = CssDecl::default();
        let tag_lower = tag.to_ascii_lowercase();

        // 1. Tag rule (lowest specificity)
        if let Some(decl) = self.rules.get(&tag_lower) {
            out.merge_from(decl);
        }

        // 2. Ancestor-class + tag rules (e.g. `.se-dedication p`)
        for anc in ancestor_classes {
            if let Some(decl) = self.ancestor_rules.get(&(anc.clone(), tag_lower.clone())) {
                out.merge_from(decl);
            }
        }

        // 3. Class rules (`.class`)
        for cls in classes {
            let key = format!(".{}", cls.to_ascii_lowercase());
            if let Some(decl) = self.rules.get(&key) {
                out.merge_from(decl);
            }
        }

        // 4. Tag + class rules (`tag.class`)
        for cls in classes {
            let key = format!("{}.{}", tag_lower, cls.to_ascii_lowercase());
            if let Some(decl) = self.rules.get(&key) {
                out.merge_from(decl);
            }
        }

        // 5. Ancestor-class + class / tag.class rules (e.g. `.se-dedication p.first`)
        for anc in ancestor_classes {
            for cls in classes {
                let cls_lower = cls.to_ascii_lowercase();
                let cls_key = format!(".{}", cls_lower);
                if let Some(decl) = self.ancestor_rules.get(&(anc.clone(), cls_key)) {
                    out.merge_from(decl);
                }
                let tag_cls_key = format!("{}.{}", tag_lower, cls_lower);
                if let Some(decl) = self.ancestor_rules.get(&(anc.clone(), tag_cls_key)) {
                    out.merge_from(decl);
                }
            }
        }

        // 6. Inline style (highest specificity)
        if let Some(inline) = inline_style {
            let inline_decl = parse_inline_style(inline);
            out.merge_from(&inline_decl);
        }

        out
    }
}

/// Parse an inline HTML `style="..."` attribute string.
pub fn parse_inline_style(style_str: &str) -> CssDecl {
    let mut input = ParserInput::new(style_str);
    let mut parser = Parser::new(&mut input);
    parse_declaration_block(&mut parser)
}

/// Normalize a simple CSS selector (`tag`, `.class`, or `tag.class`).
/// Returns `None` for combinator selectors (` `, `>`, `+`, `~`), pseudo-selectors (`:`),
/// attribute selectors, universal selectors, or ID selectors so they never pollute global
/// tag rules like `"p"`.
fn normalize_selector(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().any(|c| {
        c.is_whitespace() || matches!(c, '>' | '+' | '~' | ':' | '[' | ']' | '*' | '#')
    }) {
        return None;
    }
    Some(trimmed.to_ascii_lowercase())
}

/// Parse a 2-part ancestor-class descendant/child selector such as `.se-dedication p`
/// or `div.cp-wrap > p` into `(ancestor_class_lower, target_simple_selector)`.
/// Rejects sibling combinators (`+`, `~`) and pseudo-selectors (`:`).
fn parse_ancestor_selector(raw: &str) -> Option<(String, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| matches!(c, '+' | '~' | ':' | '[' | ']' | '*' | '#'))
    {
        return None;
    }
    let parts: Vec<&str> = trimmed
        .split(|c: char| c.is_whitespace() || c == '>')
        .filter(|s| !s.is_empty())
        .collect();
    if parts.len() != 2 {
        return None;
    }
    let (_, anc_class) = parts[0].split_once('.')?;
    if anc_class.is_empty() || anc_class.contains('.') {
        return None;
    }
    let target = normalize_selector(parts[1])?;
    Some((anc_class.to_ascii_lowercase(), target))
}

fn parse_font_face_block(parser: &mut Parser<'_, '_>) -> Option<FontFaceDecl> {
    let mut family: Option<String> = None;
    let mut bold = false;
    let mut italic = false;
    let mut src_url: Option<String> = None;

    for (prop, vals) in collect_declarations(parser) {
        match prop.as_str() {
            "font-family" => {
                if let Some(f) = extract_font_family(&vals) {
                    family = Some(f);
                }
            }
            "font-weight" => {
                if let Some(b) = parse_font_weight(&vals) {
                    bold = b;
                }
            }
            "font-style" => {
                if let Some(i) = parse_font_style(&vals) {
                    italic = i;
                }
            }
            "src" => {
                if let Some(u) = extract_font_url(&vals) {
                    src_url = Some(u);
                }
            }
            _ => {}
        }
    }

    Some(FontFaceDecl {
        family: family?,
        bold,
        italic,
        src_url: src_url?,
    })
}

fn parse_declaration_block(parser: &mut Parser<'_, '_>) -> CssDecl {
    let mut decl = CssDecl::default();

    for (prop, vals) in collect_declarations(parser) {
        match prop.as_str() {
            // Deliberately ignore hardcoded colors for Dark Mode safety!
            "color" | "background" | "background-color" => {}

            "text-align" => {
                if let Some(first) = vals.first() {
                    decl.align = match first.to_ascii_lowercase().as_str() {
                        "left" | "start" => Some(TextAlign::Left),
                        "right" | "end" => Some(TextAlign::Right),
                        "center" => Some(TextAlign::Center),
                        "justify" => Some(TextAlign::Justify),
                        _ => None,
                    };
                }
            }
            "text-indent" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.text_indent_em = Some(v);
                }
            }
            "margin-top" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.margin_top_em = Some(v);
                }
            }
            "margin-bottom" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.margin_bottom_em = Some(v);
                }
            }
            "margin-left" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.margin_left_em = Some(v);
                }
            }
            "margin-right" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.margin_right_em = Some(v);
                }
            }
            "margin" => {
                let nums: Vec<Option<f32>> = vals.iter().map(|s| parse_box_length_em(s)).collect();
                match nums.as_slice() {
                    [Some(all)] => {
                        decl.margin_top_em = Some(*all);
                        decl.margin_right_em = Some(*all);
                        decl.margin_bottom_em = Some(*all);
                        decl.margin_left_em = Some(*all);
                    }
                    [v_tb, v_lr] => {
                        if let Some(tb) = v_tb {
                            decl.margin_top_em = Some(*tb);
                            decl.margin_bottom_em = Some(*tb);
                        }
                        if let Some(lr) = v_lr {
                            decl.margin_left_em = Some(*lr);
                            decl.margin_right_em = Some(*lr);
                        }
                    }
                    [v_t, v_lr, v_b] => {
                        if let Some(t) = v_t {
                            decl.margin_top_em = Some(*t);
                        }
                        if let Some(lr) = v_lr {
                            decl.margin_left_em = Some(*lr);
                            decl.margin_right_em = Some(*lr);
                        }
                        if let Some(b) = v_b {
                            decl.margin_bottom_em = Some(*b);
                        }
                    }
                    [v_t, v_r, v_b, v_l, ..] => {
                        if let Some(t) = v_t {
                            decl.margin_top_em = Some(*t);
                        }
                        if let Some(r) = v_r {
                            decl.margin_right_em = Some(*r);
                        }
                        if let Some(b) = v_b {
                            decl.margin_bottom_em = Some(*b);
                        }
                        if let Some(l) = v_l {
                            decl.margin_left_em = Some(*l);
                        }
                    }
                    _ => {}
                }
            }
            "padding-top" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.padding_top_em = Some(v);
                }
            }
            "padding-bottom" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.padding_bottom_em = Some(v);
                }
            }
            "padding-left" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.padding_left_em = Some(v);
                }
            }
            "padding-right" => {
                if let Some(v) = vals.first().and_then(|s| parse_box_length_em(s)) {
                    decl.padding_right_em = Some(v);
                }
            }
            "padding" => {
                let nums: Vec<Option<f32>> = vals.iter().map(|s| parse_box_length_em(s)).collect();
                match nums.as_slice() {
                    [Some(all)] => {
                        decl.padding_top_em = Some(*all);
                        decl.padding_right_em = Some(*all);
                        decl.padding_bottom_em = Some(*all);
                        decl.padding_left_em = Some(*all);
                    }
                    [v_tb, v_lr] => {
                        if let Some(tb) = v_tb {
                            decl.padding_top_em = Some(*tb);
                            decl.padding_bottom_em = Some(*tb);
                        }
                        if let Some(lr) = v_lr {
                            decl.padding_left_em = Some(*lr);
                            decl.padding_right_em = Some(*lr);
                        }
                    }
                    [v_t, v_lr, v_b] => {
                        if let Some(t) = v_t {
                            decl.padding_top_em = Some(*t);
                        }
                        if let Some(lr) = v_lr {
                            decl.padding_left_em = Some(*lr);
                            decl.padding_right_em = Some(*lr);
                        }
                        if let Some(b) = v_b {
                            decl.padding_bottom_em = Some(*b);
                        }
                    }
                    [v_t, v_r, v_b, v_l, ..] => {
                        if let Some(t) = v_t {
                            decl.padding_top_em = Some(*t);
                        }
                        if let Some(r) = v_r {
                            decl.padding_right_em = Some(*r);
                        }
                        if let Some(b) = v_b {
                            decl.padding_bottom_em = Some(*b);
                        }
                        if let Some(l) = v_l {
                            decl.padding_left_em = Some(*l);
                        }
                    }
                    _ => {}
                }
            }
            "border-bottom-style" => {
                if let Some(first) = vals.first() {
                    let lower = first.to_ascii_lowercase();
                    if matches!(lower.as_str(), "solid" | "double" | "dashed" | "dotted") {
                        decl.border_bottom = Some(true);
                    } else if lower == "none" {
                        decl.border_bottom = Some(false);
                    }
                }
            }
            "border-bottom" => {
                if vals.iter().any(|v| {
                    matches!(
                        v.to_ascii_lowercase().as_str(),
                        "solid" | "double" | "dashed" | "dotted"
                    )
                }) {
                    decl.border_bottom = Some(true);
                }
            }
            "font-family" => {
                if let Some(f) = extract_font_family(&vals) {
                    decl.font_family = Some(f);
                }
            }
            "font-size" => {
                if let Some(v) = vals.first().and_then(|s| parse_font_size_em(s)) {
                    decl.font_size_em = Some(v);
                }
            }
            "font-weight" => {
                if let Some(b) = parse_font_weight(&vals) {
                    decl.bold = Some(b);
                }
            }
            "font-style" => {
                if let Some(i) = parse_font_style(&vals) {
                    decl.italic = Some(i);
                }
            }
            "font-variant" | "font-variant-caps" => {
                if let Some(first) = vals.first() {
                    let lower = first.to_ascii_lowercase();
                    if lower.contains("small-caps") {
                        decl.small_caps = Some(true);
                    } else if lower == "normal" {
                        decl.small_caps = Some(false);
                    }
                }
            }
            "text-transform" => {
                if let Some(first) = vals.first() {
                    let lower = first.to_ascii_lowercase();
                    if lower == "uppercase" {
                        decl.uppercase = Some(true);
                    } else if lower == "none" {
                        decl.uppercase = Some(false);
                    }
                }
            }
            "text-decoration" | "text-decoration-line" => {
                for v in &vals {
                    let lower = v.to_ascii_lowercase();
                    if lower == "underline" {
                        decl.underline = Some(true);
                    } else if lower == "line-through" {
                        decl.strikethrough = Some(true);
                    } else if lower == "none" {
                        decl.underline = Some(false);
                        decl.strikethrough = Some(false);
                    }
                }
            }
            "letter-spacing" => {
                if let Some(first) = vals.first() {
                    if first.eq_ignore_ascii_case("normal") {
                        decl.letter_spacing_em = Some(0.0);
                    } else if let Some(v) = parse_length_em(first) {
                        decl.letter_spacing_em = Some(v);
                    }
                }
            }
            _ => {}
        }
    }

    decl
}

/// Collect `(property_name, value_tokens)` pairs from a CSS declaration block.
fn collect_declarations(parser: &mut Parser<'_, '_>) -> Vec<(String, Vec<String>)> {
    let mut result = Vec::new();

    while !parser.is_exhausted() {
        // Expect property name
        let prop = match parser.next() {
            Ok(Token::Ident(ref name)) => name.as_ref().to_ascii_lowercase(),
            Ok(Token::Semicolon) => continue,
            Ok(_) => {
                skip_to_semicolon(parser);
                continue;
            }
            Err(_) => break,
        };

        // Expect colon
        match parser.next() {
            Ok(Token::Colon) => {}
            Ok(Token::Semicolon) => continue,
            _ => {
                skip_to_semicolon(parser);
                continue;
            }
        }

        // Collect value tokens until `;` or EOF
        let mut vals = Vec::new();
        while let Ok(tok) = parser.next() {
            match tok {
                Token::Semicolon => break,
                Token::Delim('!') => {
                    // Skip `!important`
                    let _ = parser.next();
                }
                Token::Ident(ref s) => vals.push(s.as_ref().to_string()),
                Token::QuotedString(ref s) => vals.push(format!("\"{}\"", s.as_ref())),
                Token::UnquotedUrl(ref u) => vals.push(format!("url({})", u.as_ref())),
                Token::Number { value, .. } => vals.push(format!("{}", value)),
                Token::Percentage { unit_value, .. } => {
                    vals.push(format!("{}%", unit_value * 100.0))
                }
                Token::Dimension {
                    value, ref unit, ..
                } => vals.push(format!("{}{}", value, unit.as_ref())),
                Token::Comma => vals.push(",".to_string()),
                Token::Function(ref fname) => {
                    let fname_str = fname.as_ref().to_ascii_lowercase();
                    let inner = parser
                        .parse_nested_block(|p| {
                            let mut parts = Vec::new();
                            while let Ok(t) = p.next() {
                                match t {
                                    Token::QuotedString(ref s) | Token::Ident(ref s) => {
                                        parts.push(s.as_ref().to_string());
                                    }
                                    Token::UnquotedUrl(ref s) => {
                                        parts.push(s.as_ref().to_string());
                                    }
                                    _ => {}
                                }
                            }
                            Ok::<String, cssparser::ParseError<'_, ()>>(parts.join(""))
                        })
                        .unwrap_or_default();
                    vals.push(format!("{}({})", fname_str, inner));
                }
                _ => {}
            }
        }

        if !vals.is_empty() {
            result.push((prop, vals));
        }
    }

    result
}

fn skip_to_semicolon(parser: &mut Parser<'_, '_>) {
    while let Ok(tok) = parser.next() {
        if matches!(tok, Token::Semicolon) {
            break;
        }
    }
}

fn extract_font_family(vals: &[String]) -> Option<String> {
    // Preserve all non-generic font families in CSS fallback order (e.g.
    // `Eurostile LT Std Ext Two, Microgramma Pro, Helvetica, sans-serif` ->
    // `"Eurostile LT Std Ext Two, Microgramma Pro, Helvetica"`), so if the first
    // family isn't embedded in the EPUB, the typesetter can match the second.
    let mut families: Vec<String> = Vec::new();
    let mut current: Vec<&str> = Vec::new();

    let flush = |parts: &mut Vec<&str>, out: &mut Vec<String>| {
        let joined = parts.join(" ").trim().to_string();
        parts.clear();
        if joined.is_empty() {
            return;
        }
        let lower = joined.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "serif"
                | "sans-serif"
                | "monospace"
                | "cursive"
                | "fantasy"
                | "system-ui"
                | "ui-serif"
                | "ui-sans-serif"
                | "inherit"
                | "initial"
                | "unset"
        ) {
            return;
        }
        if !out.iter().any(|f| f.eq_ignore_ascii_case(&joined)) {
            out.push(joined);
        }
    };

    for v in vals {
        if v == "," {
            flush(&mut current, &mut families);
        } else {
            let cleaned = v.trim_matches('"').trim_matches('\'').trim();
            if !cleaned.is_empty() {
                current.push(cleaned);
            }
        }
    }
    flush(&mut current, &mut families);

    if families.is_empty() {
        None
    } else {
        Some(families.join(", "))
    }
}

fn extract_font_url(vals: &[String]) -> Option<String> {
    for v in vals {
        let lower = v.to_ascii_lowercase();
        if lower.starts_with("url(") && v.ends_with(')') {
            let inner = v[4..v.len() - 1]
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim();
            if !inner.is_empty() {
                return Some(inner.to_string());
            }
        }
    }
    None
}

fn parse_font_weight(vals: &[String]) -> Option<bool> {
    let first = vals.first()?.to_ascii_lowercase();
    match first.as_str() {
        "bold" | "bolder" => Some(true),
        "normal" | "lighter" => Some(false),
        _ => first.parse::<f32>().ok().map(|w| w >= 600.0),
    }
}

fn parse_font_style(vals: &[String]) -> Option<bool> {
    let first = vals.first()?.to_ascii_lowercase();
    match first.as_str() {
        "italic" | "oblique" => Some(true),
        "normal" => Some(false),
        _ => None,
    }
}

/// Parse box/spacing lengths (`margin-*`, `padding-*`, `text-indent`) into `em` units.
/// Percentages are scaled against a ~30em e-ink reading measure (`5%` -> `1.5em`).
fn parse_box_length_em(s: &str) -> Option<f32> {
    let s = s.trim().to_ascii_lowercase();
    if let Some(num) = s.strip_suffix('%') {
        return num.parse::<f32>().ok().map(|pct| (pct * 0.30).clamp(-10.0, 10.0));
    }
    parse_length_em(&s)
}

fn parse_length_em(s: &str) -> Option<f32> {
    let s = s.trim().to_ascii_lowercase();
    if s == "0" || s == "auto" {
        return if s == "0" { Some(0.0) } else { None };
    }
    if let Some(num) = s.strip_suffix("rem") {
        return num.parse::<f32>().ok();
    }
    if let Some(num) = s.strip_suffix("em") {
        return num.parse::<f32>().ok();
    }
    if let Some(num) = s.strip_suffix("px") {
        return num.parse::<f32>().ok().map(|px| px / 16.0);
    }
    if let Some(num) = s.strip_suffix("pt") {
        return num.parse::<f32>().ok().map(|pt| pt / 12.0);
    }
    if let Some(num) = s.strip_suffix('%') {
        return num.parse::<f32>().ok().map(|pct| pct / 100.0);
    }
    s.parse::<f32>().ok()
}

fn parse_font_size_em(s: &str) -> Option<f32> {
    let lower = s.trim().to_ascii_lowercase();
    match lower.as_str() {
        "xx-small" => Some(0.6),
        "x-small" => Some(0.75),
        "small" | "smaller" => Some(0.85),
        "medium" => Some(1.0),
        "large" | "larger" => Some(1.2),
        "x-large" => Some(1.45),
        "xx-large" => Some(1.8),
        _ => parse_length_em(&lower),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_css_font_family_fallback_stack() {
        let mut sheet = CssStyleSheet::default();
        sheet.parse_css(
            r#"
            @charset "UTF-8";
            @font-face { font-family: Microgramma Pro; src: url(font_rsrcAAX.otf); }
            .ch-num { font-family: Eurostile LT Std Ext Two, Microgramma Pro, Helvetica, sans-serif; }
            .generic-only { font-family: serif, sans-serif; }
            "#,
        );
        assert_eq!(sheet.font_faces.len(), 1);
        assert_eq!(sheet.font_faces[0].family, "Microgramma Pro");
        let decl = sheet.resolve("p", &["ch-num"], None);
        assert_eq!(
            decl.font_family.as_deref(),
            Some("Eurostile LT Std Ext Two, Microgramma Pro, Helvetica")
        );
        let generic = sheet.resolve("p", &["generic-only"], None);
        assert!(generic.font_family.is_none());
    }
}
