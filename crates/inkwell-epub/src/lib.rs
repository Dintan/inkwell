//! EPUB 2 / EPUB 3 parser for the Inkwell native e-ink reader.
//!
//! Extracts metadata, cover art, embedded `@font-face` fonts, CSS typographic rules
//! (ignoring hardcoded colors for Dark Mode safety), NCX/NAV table of contents, and
//! semantic chapter blocks (`Heading`, `Paragraph`, `SceneBreak`, `Image`, `Rule`).

pub mod css;
pub mod xhtml;

use anyhow::{anyhow, Context, Result};
use css::CssStyleSheet;
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::path::Path;
use zip::ZipArchive;

/// A fully parsed EPUB book ready for typesetting.
#[derive(Debug, Clone)]
pub struct EpubBook {
    pub title: String,
    pub author: String,
    pub language: String,
    pub cover: Option<Vec<u8>>,
    pub chapters: Vec<Chapter>,
    pub embedded_fonts: Vec<EmbeddedFont>,
    pub toc: Vec<TocItem>,
}

/// An embedded TrueType/OpenType font extracted from `@font-face` declarations.
#[derive(Debug, Clone)]
pub struct EmbeddedFont {
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub bytes: Vec<u8>,
}

/// A Table of Contents entry pointing into `EpubBook::chapters`.
#[derive(Debug, Clone)]
pub struct TocItem {
    pub label: String,
    pub chapter_index: usize,
}

/// A single spine document parsed into typographic blocks.
#[derive(Debug, Clone)]
pub struct Chapter {
    pub title: String,
    pub href: String,
    pub blocks: Vec<Block>,
}

/// Semantic block-level element within a chapter.
#[derive(Debug, Clone)]
pub enum Block {
    Heading {
        level: u8,
        style: BlockStyle,
        spans: Vec<StyledSpan>,
    },
    Paragraph {
        style: BlockStyle,
        spans: Vec<StyledSpan>,
    },
    SceneBreak {
        symbol: String,
    },
    Image {
        bytes: Vec<u8>,
        alt: String,
    },
    Rule,
}

/// Block-level typographic styling resolved from CSS rules.
#[derive(Debug, Clone)]
pub struct BlockStyle {
    pub align: TextAlign,
    pub text_indent_em: f32,
    pub margin_top_em: f32,
    pub margin_bottom_em: f32,
    pub margin_left_em: f32,
    pub margin_right_em: f32,
    pub font_family: Option<String>,
    pub font_size_em: f32,
    pub uppercase: bool,
    pub letter_spacing_em: f32,
}

impl Default for BlockStyle {
    fn default() -> Self {
        Self {
            align: TextAlign::Justify,
            text_indent_em: 0.0,
            margin_top_em: 0.0,
            margin_bottom_em: 0.0,
            margin_left_em: 0.0,
            margin_right_em: 0.0,
            font_family: None,
            font_size_em: 1.0,
            uppercase: false,
            letter_spacing_em: 0.0,
        }
    }
}

/// Horizontal text alignment for a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Right,
    Center,
    Justify,
}

/// Inline styled text run within a `Heading` or `Paragraph`.
#[derive(Debug, Clone)]
pub struct StyledSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub uppercase: bool,
    pub small_caps: bool,
    pub font_family: Option<String>,
    pub font_size_em: Option<f32>,
    pub letter_spacing_em: Option<f32>,
}

#[derive(Debug, Clone)]
struct ManifestItem {
    href: String,
    media_type: String,
}

impl EpubBook {
    /// Open and parse an `.epub` archive from disk.
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path)
            .with_context(|| format!("failed to open EPUB file: {}", path.display()))?;
        let mut archive = ZipArchive::new(file)
            .with_context(|| format!("failed to read EPUB zip archive: {}", path.display()))?;

        // 1. Parse META-INF/container.xml to locate the OPF rootfile
        let container_xml = read_zip_string(&mut archive, "META-INF/container.xml")
            .context("missing or unreadable META-INF/container.xml")?;
        let opf_path = parse_container_opf_path(&container_xml)?;
        let opf_dir = parent_dir(&opf_path);

        // 2. Parse the OPF package document
        let opf_xml = read_zip_string(&mut archive, &opf_path)
            .with_context(|| format!("missing OPF package at {}", opf_path))?;
        let opf_doc = roxmltree::Document::parse(&opf_xml)
            .context("failed to parse OPF XML document")?;

        let mut title = String::new();
        let mut author = String::new();
        let mut language = String::from("en");
        let mut cover_meta_id: Option<String> = None;

        // Metadata
        if let Some(meta_node) = find_descendant(&opf_doc.root(), "metadata") {
            for child in meta_node.children().filter(|n| n.is_element()) {
                let local = child.tag_name().name();
                match local {
                    "title" if title.is_empty() => {
                        if let Some(t) = child.text() {
                            title = t.trim().to_string();
                        }
                    }
                    "creator" if author.is_empty() => {
                        if let Some(a) = child.text() {
                            author = a.trim().to_string();
                        }
                    }
                    "language" => {
                        if let Some(l) = child.text() {
                            let trimmed = l.trim();
                            if !trimmed.is_empty() {
                                language = trimmed.to_string();
                            }
                        }
                    }
                    "meta" => {
                        if child.attribute("name") == Some("cover") {
                            if let Some(content) = child.attribute("content") {
                                cover_meta_id = Some(content.to_string());
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        if title.is_empty() {
            title = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled")
                .to_string();
        }
        if author.is_empty() {
            author = "Unknown Author".to_string();
        }

        // Manifest
        let mut manifest: HashMap<String, ManifestItem> = HashMap::new();
        let mut css_paths: Vec<String> = Vec::new();
        let mut nav_href: Option<String> = None;
        let mut ncx_href: Option<String> = None;
        let mut cover_href: Option<String> = None;

        if let Some(manifest_node) = find_descendant(&opf_doc.root(), "manifest") {
            for item in manifest_node
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "item")
            {
                let Some(id) = item.attribute("id") else {
                    continue;
                };
                let Some(href) = item.attribute("href") else {
                    continue;
                };
                let media_type = item.attribute("media-type").unwrap_or("").to_string();
                let properties = item.attribute("properties").unwrap_or("").to_string();
                let full_href = resolve_zip_path(&opf_dir, href);

                if media_type == "text/css" || full_href.to_ascii_lowercase().ends_with(".css") {
                    css_paths.push(full_href.clone());
                }
                if properties.split_whitespace().any(|p| p == "nav") {
                    nav_href = Some(full_href.clone());
                }
                if media_type == "application/x-dtbncx+xml"
                    || full_href.to_ascii_lowercase().ends_with(".ncx")
                {
                    ncx_href = Some(full_href.clone());
                }
                if properties.split_whitespace().any(|p| p == "cover-image") {
                    cover_href = Some(full_href.clone());
                } else if cover_meta_id.as_deref() == Some(id) && media_type.starts_with("image/") {
                    cover_href = Some(full_href.clone());
                }

                manifest.insert(
                    id.to_string(),
                    ManifestItem {
                        href: full_href,
                        media_type,
                    },
                );
            }
        }

        // Fallback cover detection if meta pointed to an id or there's an image with "cover" in id/href
        if cover_href.is_none() {
            if let Some(ref cid) = cover_meta_id {
                if let Some(item) = manifest.get(cid) {
                    if item.media_type.starts_with("image/") {
                        cover_href = Some(item.href.clone());
                    }
                }
            }
        }
        if cover_href.is_none() {
            for (id, item) in &manifest {
                if item.media_type.starts_with("image/")
                    && (id.to_ascii_lowercase().contains("cover")
                        || item.href.to_ascii_lowercase().contains("cover"))
                {
                    cover_href = Some(item.href.clone());
                    break;
                }
            }
        }

        let cover = cover_href
            .as_deref()
            .and_then(|href| read_zip_bytes(&mut archive, href).ok());

        // 3. Parse all CSS stylesheets and extract @font-face embedded fonts
        let mut stylesheet = CssStyleSheet::default();
        let mut embedded_fonts = Vec::new();
        let mut seen_font_keys: Vec<(String, bool, bool)> = Vec::new();

        for css_path in &css_paths {
            if let Ok(css_text) = read_zip_string(&mut archive, css_path) {
                let prev_ff_count = stylesheet.font_faces.len();
                stylesheet.parse_css(&css_text);
                let css_dir = parent_dir(css_path);

                for ff in &stylesheet.font_faces[prev_ff_count..] {
                    let key = (ff.family.to_ascii_lowercase(), ff.bold, ff.italic);
                    if seen_font_keys.contains(&key) {
                        continue;
                    }
                    let font_zip_path = resolve_zip_path(&css_dir, &ff.src_url);
                    let lower_path = font_zip_path.to_ascii_lowercase();
                    if lower_path.ends_with(".ttf") || lower_path.ends_with(".otf") {
                        if let Ok(bytes) = read_zip_bytes(&mut archive, &font_zip_path) {
                            seen_font_keys.push(key);
                            embedded_fonts.push(EmbeddedFont {
                                family: ff.family.clone(),
                                bold: ff.bold,
                                italic: ff.italic,
                                bytes,
                            });
                        }
                    }
                }
            }
        }

        // 4. Parse spine itemrefs
        let mut spine_hrefs: Vec<String> = Vec::new();
        let mut spine_toc_id: Option<String> = None;

        if let Some(spine_node) = find_descendant(&opf_doc.root(), "spine") {
            if let Some(toc_attr) = spine_node.attribute("toc") {
                spine_toc_id = Some(toc_attr.to_string());
            }
            for itemref in spine_node
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "itemref")
            {
                if let Some(idref) = itemref.attribute("idref") {
                    if let Some(item) = manifest.get(idref) {
                        // Skip non-linear nav/cover if needed? Keep all linear spine docs.
                        spine_hrefs.push(item.href.clone());
                    }
                }
            }
        }

        // Build normalized spine lookup index (exact, percent-decoded/lowercase, and basename)
        let spine_index = SpineIndex::new(&spine_hrefs);

        // 5. Parse TOC (prefer EPUB 3 NAV, fallback to EPUB 2 NCX)
        let mut toc: Vec<TocItem> = Vec::new();
        if let Some(ref nav_path) = nav_href {
            if let Ok(nav_xml) = read_zip_string(&mut archive, nav_path) {
                toc = parse_nav_toc(&nav_xml, &parent_dir(nav_path), &spine_index);
            }
        }
        if toc.is_empty() {
            let ncx_path = spine_toc_id
                .as_deref()
                .and_then(|id| manifest.get(id).map(|m| m.href.clone()))
                .or(ncx_href);
            if let Some(ref np) = ncx_path {
                if let Ok(ncx_xml) = read_zip_string(&mut archive, np) {
                    toc = parse_ncx_toc(&ncx_xml, &parent_dir(np), &spine_index);
                }
            }
        }

        // Map chapter_index -> TOC title for nicer chapter names
        let mut chapter_toc_titles: HashMap<usize, String> = HashMap::new();
        let mut first_toc_chapter: Option<usize> = None;
        for item in &toc {
            first_toc_chapter = Some(match first_toc_chapter {
                Some(prev) => prev.min(item.chapter_index),
                None => item.chapter_index,
            });
            chapter_toc_titles
                .entry(item.chapter_index)
                .or_insert_with(|| item.label.clone());
        }

        // 6. Parse each spine XHTML chapter into Vec<Block>
        let mut chapters = Vec::with_capacity(spine_hrefs.len());
        for (idx, href) in spine_hrefs.iter().enumerate() {
            let xhtml_text = match read_zip_string(&mut archive, href) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let chapter_dir = parent_dir(href);
            let mut loader = |rel_src: &str| -> Option<Vec<u8>> {
                let img_path = resolve_zip_path(&chapter_dir, rel_src);
                read_zip_bytes(&mut archive, &img_path).ok()
            };

            let (doc_title, blocks) =
                xhtml::parse_xhtml_blocks(&xhtml_text, &stylesheet, &mut loader);

            let ch_title = chapter_toc_titles
                .get(&idx)
                .cloned()
                .or_else(|| first_heading_text(&blocks).map(|h| truncate_title(&h, 48)))
                .or_else(|| {
                    doc_title
                        .filter(|dt| !is_ugly_internal_title(dt, href))
                        .map(|dt| truncate_title(&dt, 48))
                })
                .unwrap_or_else(|| {
                    if first_toc_chapter.map_or(idx == 0, |first| idx < first) {
                        "Front Matter".to_string()
                    } else {
                        String::new()
                    }
                });

            chapters.push(Chapter {
                title: ch_title,
                href: href.clone(),
                blocks,
            });
        }

        // If TOC was empty, synthesize from chapters
        if toc.is_empty() {
            for (i, ch) in chapters.iter().enumerate() {
                if !ch.title.is_empty() {
                    toc.push(TocItem {
                        label: ch.title.clone(),
                        chapter_index: i,
                    });
                }
            }
        }

        Ok(EpubBook {
            title,
            author,
            language,
            cover,
            chapters,
            embedded_fonts,
            toc,
        })
    }
}

struct SpineIndex {
    exact: HashMap<String, usize>,
    lower_decoded: HashMap<String, usize>,
    basename_lower: HashMap<String, usize>,
}

impl SpineIndex {
    fn new(spine_hrefs: &[String]) -> Self {
        let mut exact = HashMap::with_capacity(spine_hrefs.len());
        let mut lower_decoded = HashMap::with_capacity(spine_hrefs.len());
        let mut basename_lower = HashMap::with_capacity(spine_hrefs.len());

        for (idx, href) in spine_hrefs.iter().enumerate() {
            let clean = normalize_zip_path(strip_fragment_and_query(href));
            exact.entry(clean.clone()).or_insert(idx);

            let decoded_lower = percent_decode(&clean).to_ascii_lowercase();
            lower_decoded.entry(decoded_lower.clone()).or_insert(idx);

            let base = basename(&decoded_lower);
            if !base.is_empty() {
                basename_lower.entry(base.to_string()).or_insert(idx);
            }
        }

        Self {
            exact,
            lower_decoded,
            basename_lower,
        }
    }

    fn resolve(&self, base_dir: &str, raw_href: &str) -> Option<usize> {
        let clean_rel = strip_fragment_and_query(raw_href).trim();
        if clean_rel.is_empty() {
            return None;
        }
        let resolved = resolve_zip_path(base_dir, clean_rel);
        if let Some(&idx) = self.exact.get(&resolved) {
            return Some(idx);
        }
        let decoded_lower = percent_decode(&resolved).to_ascii_lowercase();
        if let Some(&idx) = self.lower_decoded.get(&decoded_lower) {
            return Some(idx);
        }
        // Also try matching relative path directly (in case NCX/NAV lives in a sibling directory)
        let rel_norm = normalize_zip_path(clean_rel);
        let rel_lower = percent_decode(&rel_norm).to_ascii_lowercase();
        if let Some(&idx) = self.lower_decoded.get(&rel_lower) {
            return Some(idx);
        }
        // Fallback to normalized basename match (e.g. "chapter1.xhtml")
        let base = basename(&decoded_lower);
        if !base.is_empty() {
            if let Some(&idx) = self.basename_lower.get(base) {
                return Some(idx);
            }
        }
        None
    }
}

fn first_heading_text(blocks: &[Block]) -> Option<String> {
    for b in blocks {
        if let Block::Heading { spans, .. } = b {
            let text: String = spans.iter().map(|s| s.text.as_str()).collect();
            let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !collapsed.is_empty() {
                return Some(collapsed);
            }
        }
    }
    None
}

fn truncate_title(s: &str, max_chars: usize) -> String {
    let collapsed = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() <= max_chars {
        return collapsed;
    }
    let keep = max_chars.saturating_sub(1);
    let mut out: String = collapsed.chars().take(keep).collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push('…');
    out
}

fn is_ugly_internal_title(candidate: &str, href: &str) -> bool {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "unknown" | "untitled" | "none" | "null") {
        return true;
    }
    if lower.ends_with(".xhtml")
        || lower.ends_with(".html")
        || lower.ends_with(".htm")
        || lower.ends_with(".xml")
    {
        return true;
    }

    let decoded_href = percent_decode(strip_fragment_and_query(href)).to_ascii_lowercase();
    let file_name = basename(&decoded_href);
    let file_stem = file_name
        .rsplit_once('.')
        .map(|(stem, _)| stem)
        .unwrap_or(file_name);

    // Reject if it literally matches the raw filename or lowercase file stem (e.g. "titlepage", "c1v.xhtml")
    if !file_name.is_empty() && (lower == file_name || trimmed == file_stem) {
        return true;
    }

    // Reject single-token generated IDs without spaces (e.g. "c1V", "ch01", "index_split_002", "Section0001")
    if !trimmed.chars().any(char::is_whitespace) {
        if trimmed.contains('_') {
            return true;
        }
        let has_alpha = trimmed.chars().any(|c| c.is_ascii_alphabetic());
        let has_digit = trimmed.chars().any(|c| c.is_ascii_digit());
        if has_alpha && has_digit {
            return true;
        }
    }

    false
}

fn strip_fragment_and_query(href: &str) -> &str {
    href.split('#')
        .next()
        .unwrap_or(href)
        .split('?')
        .next()
        .unwrap_or(href)
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn parse_container_opf_path(xml: &str) -> Result<String> {
    let doc = roxmltree::Document::parse(xml).context("failed to parse container.xml")?;
    for node in doc.descendants() {
        if node.is_element() && node.tag_name().name() == "rootfile" {
            if let Some(full_path) = node.attribute("full-path") {
                return Ok(normalize_zip_path(full_path));
            }
        }
    }
    Err(anyhow!("no <rootfile full-path=...> found in container.xml"))
}

fn find_descendant<'a, 'input>(
    node: &'a roxmltree::Node<'a, 'input>,
    local_name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.descendants()
        .find(|n| n.is_element() && n.tag_name().name() == local_name)
}

fn parse_ncx_toc(
    ncx_xml: &str,
    ncx_dir: &str,
    spine_index: &SpineIndex,
) -> Vec<TocItem> {
    let mut items = Vec::new();
    let Ok(doc) = roxmltree::Document::parse(ncx_xml) else {
        return items;
    };

    for node in doc.descendants() {
        if node.is_element() && node.tag_name().name() == "navPoint" {
            let label = node
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "navLabel")
                .and_then(|nl| {
                    nl.descendants()
                        .find(|t| t.is_element() && t.tag_name().name() == "text")
                        .and_then(|t| t.text())
                })
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
                .unwrap_or_default();

            let src = node
                .children()
                .find(|c| c.is_element() && c.tag_name().name() == "content")
                .and_then(|c| c.attribute("src"));

            if let Some(src_val) = src {
                if let Some(ch_idx) = spine_index.resolve(ncx_dir, src_val) {
                    if !label.is_empty() {
                        items.push(TocItem {
                            label,
                            chapter_index: ch_idx,
                        });
                    }
                }
            }
        }
    }
    items
}

fn parse_nav_toc(
    nav_xml: &str,
    nav_dir: &str,
    spine_index: &SpineIndex,
) -> Vec<TocItem> {
    let mut items = Vec::new();
    let Ok(doc) = roxmltree::Document::parse(nav_xml) else {
        return items;
    };

    // Locate `<nav epub:type="toc">` or the first `<nav>`
    let toc_nav = doc
        .descendants()
        .find(|n| {
            n.is_element()
                && n.tag_name().name() == "nav"
                && n.attributes()
                    .any(|a| a.name() == "type" && a.value().split_whitespace().any(|v| v == "toc"))
        })
        .or_else(|| {
            doc.descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "nav")
        });

    let Some(nav_node) = toc_nav else {
        return items;
    };

    for a in nav_node
        .descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "a")
    {
        let Some(href) = a.attribute("href") else {
            continue;
        };
        let label: String = a
            .descendants()
            .filter_map(|n| n.text())
            .collect::<Vec<_>>()
            .join(" ");
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            continue;
        }
        if let Some(ch_idx) = spine_index.resolve(nav_dir, href) {
            items.push(TocItem {
                label,
                chapter_index: ch_idx,
            });
        }
    }

    items
}

fn read_zip_bytes(archive: &mut ZipArchive<File>, path: &str) -> Result<Vec<u8>> {
    let normalized = normalize_zip_path(path);
    let idx = archive
        .index_for_name(&normalized)
        .or_else(|| {
            let decoded = percent_decode(&normalized);
            archive.index_for_name(&decoded)
        })
        .ok_or_else(|| anyhow!("zip entry not found: {}", normalized))?;
    let mut entry = archive.by_index(idx)?;
    let mut buf = Vec::with_capacity(entry.size() as usize);
    entry.read_to_end(&mut buf)?;
    Ok(buf)
}

fn read_zip_string(archive: &mut ZipArchive<File>, path: &str) -> Result<String> {
    let bytes = read_zip_bytes(archive, path)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(idx) => path[..idx].to_string(),
        None => String::new(),
    }
}

fn resolve_zip_path(base_dir: &str, rel: &str) -> String {
    let rel_clean = rel.split('#').next().unwrap_or(rel).split('?').next().unwrap_or(rel);
    if rel_clean.starts_with('/') {
        return normalize_zip_path(rel_clean);
    }
    if base_dir.is_empty() {
        normalize_zip_path(rel_clean)
    } else {
        normalize_zip_path(&format!("{}/{}", base_dir, rel_clean))
    }
}

fn normalize_zip_path(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
