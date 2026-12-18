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
use std::path::{Path, PathBuf};
use zip::ZipArchive;

/// A fully parsed (or lazily indexed) EPUB book ready for typesetting.
#[derive(Debug, Clone)]
pub struct EpubBook {
    pub title: String,
    pub author: String,
    pub language: String,
    pub cover: Option<Vec<u8>>,
    pub chapters: Vec<Chapter>,
    pub embedded_fonts: Vec<EmbeddedFont>,
    pub toc: Vec<TocItem>,
    /// Raw uncompressed XHTML byte sizes for each spine chapter from the ZIP central directory.
    pub chapter_byte_lens: Vec<usize>,
    #[allow(dead_code)]
    source_path: Option<PathBuf>,
    /// One or more ZIP entry paths per logical chapter (multiple when KFX heading
    /// stubs or standalone footnote/endnote runs are grouped into one chapter).
    spine_zip_paths: Vec<Vec<String>>,
    /// True for synthetic merged "Notes" chapters so lazy loading applies uniform note layout.
    chapter_is_merged_notes: Vec<bool>,
    chapter_loaded: Vec<bool>,
    cached_css: CssStyleSheet,
    #[allow(dead_code)]
    opf_dir: String,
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
    /// Footnote / endnote definitions collected from this chapter, keyed by element `id`.
    pub footnotes: HashMap<String, String>,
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
#[derive(Debug, Clone, Default)]
pub struct StyledSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub uppercase: bool,
    pub small_caps: bool,
    pub superscript: bool,
    pub subscript: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub font_family: Option<String>,
    pub font_size_em: Option<f32>,
    pub letter_spacing_em: Option<f32>,
    pub footnote_id: Option<String>,
    pub link_href: Option<String>,
}

#[derive(Debug, Clone)]
struct ManifestItem {
    href: String,
    media_type: String,
}

/// Lightweight EPUB metadata for fast library scanning (no chapter or font parsing).
#[derive(Debug, Clone)]
pub struct EpubMetadata {
    pub title: String,
    pub author: String,
    pub language: String,
    pub series: Option<String>,
    pub series_index: Option<f32>,
    /// Cleaned plain-text publisher synopsis/blurb from `<dc:description>` (if present).
    pub description: Option<String>,
}

impl EpubBook {
    /// Fast metadata-only scan of an `.epub` archive (reads only `container.xml` and `.opf`).
    pub fn open_metadata(path: &Path) -> Result<EpubMetadata> {
        let file = File::open(path)
            .with_context(|| format!("failed to open EPUB file: {}", path.display()))?;
        let mut archive = ZipArchive::new(file)
            .with_context(|| format!("failed to read EPUB zip archive: {}", path.display()))?;

        let container_xml = read_zip_string(&mut archive, "META-INF/container.xml")
            .context("missing or unreadable META-INF/container.xml")?;
        let opf_path = parse_container_opf_path(&container_xml)?;
        let opf_xml = read_zip_string(&mut archive, &opf_path)
            .with_context(|| format!("missing OPF package at {}", opf_path))?;
        let opf_doc = roxmltree::Document::parse(&opf_xml)
            .context("failed to parse OPF XML document")?;

        let mut title = String::new();
        let mut author = String::new();
        let mut language = String::from("en");
        let mut series: Option<String> = None;
        let mut series_index: Option<f32> = None;
        let mut description: Option<String> = None;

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
                    "description" if description.is_none() => {
                        if let Some(raw) = child.text() {
                            let cleaned = clean_opf_description(raw);
                            if !cleaned.is_empty() {
                                description = Some(cleaned);
                            }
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
                        if child.attribute("name") == Some("calibre:series") {
                            if let Some(c) = child.attribute("content").map(str::trim) {
                                if !c.is_empty() {
                                    series = Some(c.to_string());
                                }
                            }
                        } else if child.attribute("name") == Some("calibre:series_index") {
                            if let Some(c) = child.attribute("content").map(str::trim) {
                                series_index = c.parse::<f32>().ok();
                            }
                        } else if child.attribute("property") == Some("belongs-to-collection")
                            && series.is_none()
                        {
                            if let Some(t) = child.text().map(str::trim) {
                                if !t.is_empty() {
                                    series = Some(t.to_string());
                                }
                            }
                        } else if child.attribute("property") == Some("group-position")
                            && series_index.is_none()
                        {
                            if let Some(t) = child.text().map(str::trim) {
                                series_index = t.parse::<f32>().ok();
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

        Ok(EpubMetadata {
            title,
            author,
            language,
            series,
            series_index,
            description,
        })
    }

    /// Extract only the cover image bytes from an `.epub` archive (fast on-demand shelf helper).
    pub fn load_cover(path: &Path) -> Option<Vec<u8>> {
        let file = File::open(path).ok()?;
        let mut archive = ZipArchive::new(file).ok()?;
        let container_xml = read_zip_string(&mut archive, "META-INF/container.xml").ok()?;
        let opf_path = parse_container_opf_path(&container_xml).ok()?;
        let opf_dir = parent_dir(&opf_path);
        let opf_xml = read_zip_string(&mut archive, &opf_path).ok()?;
        let opf_doc = roxmltree::Document::parse(&opf_xml).ok()?;

        let mut cover_meta_id: Option<String> = None;
        if let Some(meta_node) = find_descendant(&opf_doc.root(), "metadata") {
            for child in meta_node.children().filter(|n| n.is_element()) {
                if child.tag_name().name() == "meta" && child.attribute("name") == Some("cover") {
                    cover_meta_id = child.attribute("content").map(str::to_string);
                }
            }
        }

        let mut cover_href: Option<String> = None;
        let mut fallback_href: Option<String> = None;
        if let Some(manifest_node) = find_descendant(&opf_doc.root(), "manifest") {
            for item in manifest_node
                .children()
                .filter(|n| n.is_element() && n.tag_name().name() == "item")
            {
                let Some(id) = item.attribute("id") else { continue };
                let Some(href) = item.attribute("href") else { continue };
                let media_type = item.attribute("media-type").unwrap_or("");
                let properties = item.attribute("properties").unwrap_or("");
                let full_href = resolve_zip_path(&opf_dir, href);
                if properties.split_whitespace().any(|p| p == "cover-image")
                    || cover_meta_id.as_deref() == Some(id)
                {
                    cover_href = Some(full_href);
                    break;
                }
                if fallback_href.is_none()
                    && media_type.starts_with("image/")
                    && (id.to_ascii_lowercase().contains("cover")
                        || href.to_ascii_lowercase().contains("cover"))
                {
                    fallback_href = Some(full_href);
                }
            }
        }

        let href = cover_href.or(fallback_href)?;
        read_zip_bytes(&mut archive, &href).ok()
    }

    /// Open and fully parse an `.epub` archive from disk (all chapters eagerly loaded).
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_internal(path, true)
    }

    /// Open an `.epub` archive lazily: parses metadata, cover, TOC, embedded `@font-face` fonts,
    /// CSS stylesheet, and spine byte sizes without decompressing or parsing any chapter XHTML.
    /// Call `ensure_chapter_loaded(idx)` before reading `chapters[idx].blocks`.
    pub fn open_lazy(path: &Path) -> Result<Self> {
        Self::open_internal(path, false)
    }

    fn open_internal(path: &Path, load_all_chapters: bool) -> Result<Self> {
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

        // Group spine entries to prevent chapter-count inflation from:
        // 1. Standalone footnote/endnote spine runs anywhere in the spine (common in
        //    KFX/AZW3-converted LotR, Middle-earth, and Star Wars EPUBs, where every
        //    1-line note would otherwise become its own chapter/page).
        // 2. Tiny heading-only chapter-title stubs (e.g. `<h1>CHAPTER 1</h1>` in a
        //    300-byte file immediately before the chapter body).
        let spine_sizes: Vec<usize> = spine_hrefs
            .iter()
            .map(|href| zip_entry_uncompressed_size(&mut archive, href))
            .collect();

        // Cache XHTML only for small files (<= 4500B) so lazy-open stays fast.
        let mut small_raw: HashMap<usize, String> = HashMap::new();
        for (i, &sz) in spine_sizes.iter().enumerate() {
            if sz > 0 && sz <= 4500 {
                if let Ok(raw) = read_zip_string(&mut archive, &spine_hrefs[i]) {
                    small_raw.insert(i, raw);
                }
            }
        }

        let is_explicit_note: Vec<bool> = (0..spine_hrefs.len())
            .map(|i| {
                !chapter_toc_titles.contains_key(&i)
                    && small_raw
                        .get(&i)
                        .map_or(false, |raw| is_explicit_note_xhtml(raw))
            })
            .collect();
        let is_note_candidate: Vec<bool> = (0..spine_hrefs.len())
            .map(|i| {
                !chapter_toc_titles.contains_key(&i)
                    && spine_sizes[i] > 0
                    && spine_sizes[i] <= 3000
                    && small_raw
                        .get(&i)
                        .map_or(false, |raw| is_standalone_note_xhtml(raw))
            })
            .collect();

        struct SpineGroup {
            hrefs: Vec<String>,
            toc_title: Option<String>,
            first_old_idx: usize,
            is_merged_notes: bool,
            byte_len: usize,
        }

        let mut groups: Vec<SpineGroup> = Vec::with_capacity(spine_hrefs.len());
        let mut old_to_new: Vec<usize> = vec![0; spine_hrefs.len()];
        let mut i = 0usize;
        while i < spine_hrefs.len() {
            // Case 1: Contiguous run of standalone note files (anywhere in spine).
            if is_explicit_note[i] || is_note_candidate[i] {
                let mut end = i;
                let mut has_explicit = false;
                while end < spine_hrefs.len() && (is_explicit_note[end] || is_note_candidate[end]) {
                    if is_explicit_note[end] {
                        has_explicit = true;
                    }
                    end += 1;
                }
                let run_len = end - i;
                let at_spine_end = end == spine_hrefs.len();

                if run_len >= 3 || (has_explicit && (at_spine_end || run_len >= 2)) {
                    // Collapse into a single "Notes" chapter.
                    let new_idx = groups.len();
                    let mut hrefs = Vec::with_capacity(run_len);
                    let mut byte_len = 0usize;
                    for k in i..end {
                        old_to_new[k] = new_idx;
                        hrefs.push(spine_hrefs[k].clone());
                        byte_len += spine_sizes[k];
                    }
                    groups.push(SpineGroup {
                        hrefs,
                        toc_title: Some("Notes".to_string()),
                        first_old_idx: i,
                        is_merged_notes: true,
                        byte_len: byte_len.max(1),
                    });
                    i = end;
                    continue;
                } else if has_explicit && run_len == 1 && !groups.is_empty() {
                    // Single isolated explicit footnote/endnote file mid-spine:
                    // attach to the preceding chapter instead of creating a 1-line chapter.
                    let prev_idx = groups.len() - 1;
                    old_to_new[i] = prev_idx;
                    groups[prev_idx].hrefs.push(spine_hrefs[i].clone());
                    groups[prev_idx].byte_len += spine_sizes[i];
                    i += 1;
                    continue;
                }
            }

            // Case 2: Tiny heading-only chapter-title stub immediately before its body.
            if i + 1 < spine_hrefs.len()
                && spine_sizes[i] > 0
                && spine_sizes[i] <= 900
                && spine_sizes[i + 1] > 1200
                && !chapter_toc_titles.contains_key(&(i + 1))
                && small_raw
                    .get(&i)
                    .map_or(false, |raw| is_heading_only_stub_xhtml(raw))
            {
                let new_idx = groups.len();
                old_to_new[i] = new_idx;
                old_to_new[i + 1] = new_idx;
                groups.push(SpineGroup {
                    hrefs: vec![spine_hrefs[i].clone(), spine_hrefs[i + 1].clone()],
                    toc_title: chapter_toc_titles.get(&i).cloned(),
                    first_old_idx: i,
                    is_merged_notes: false,
                    byte_len: (spine_sizes[i] + spine_sizes[i + 1]).max(1),
                });
                i += 2;
                continue;
            }

            // Default: Normal single-file chapter.
            let new_idx = groups.len();
            old_to_new[i] = new_idx;
            groups.push(SpineGroup {
                hrefs: vec![spine_hrefs[i].clone()],
                toc_title: chapter_toc_titles.get(&i).cloned(),
                first_old_idx: i,
                is_merged_notes: false,
                byte_len: spine_sizes[i],
            });
            i += 1;
        }

        // Remap TOC chapter indices after spine grouping.
        for item in &mut toc {
            if let Some(&mapped) = old_to_new.get(item.chapter_index) {
                item.chapter_index = mapped;
            }
        }
        let first_toc_group = first_toc_chapter.and_then(|old| old_to_new.get(old).copied());

        // 6. Populate chapters (eagerly parsed for `open`, or lightweight placeholders for `open_lazy`)
        let mut chapters = Vec::with_capacity(groups.len());
        let mut spine_zip_paths = Vec::with_capacity(groups.len());
        let mut chapter_is_merged_notes = Vec::with_capacity(groups.len());
        let mut chapter_byte_lens = Vec::with_capacity(groups.len());
        let mut chapter_loaded = Vec::with_capacity(groups.len());

        for (new_idx, group) in groups.into_iter().enumerate() {
            let primary_href = group.hrefs[0].clone();

            if !load_all_chapters {
                let placeholder_title = group.toc_title.unwrap_or_else(|| {
                    if first_toc_group.map_or(new_idx == 0, |first| new_idx < first) {
                        "Front Matter".to_string()
                    } else {
                        String::new()
                    }
                });
                chapters.push(Chapter {
                    title: placeholder_title,
                    href: primary_href,
                    blocks: Vec::new(),
                    footnotes: HashMap::new(),
                });
                spine_zip_paths.push(group.hrefs);
                chapter_is_merged_notes.push(group.is_merged_notes);
                chapter_byte_lens.push(group.byte_len);
                chapter_loaded.push(false);
                continue;
            }

            let (doc_title, blocks, footnotes) = parse_chapter_group(
                &mut archive,
                &group.hrefs,
                &stylesheet,
                group.is_merged_notes,
            );

            let ch_title = group
                .toc_title
                .or_else(|| first_heading_text(&blocks).map(|h| truncate_title(&h, 48)))
                .or_else(|| {
                    doc_title
                        .filter(|dt| !is_ugly_internal_title(dt, &primary_href))
                        .map(|dt| truncate_title(&dt, 48))
                })
                .unwrap_or_else(|| {
                    if first_toc_group.map_or(group.first_old_idx == 0, |first| new_idx < first) {
                        "Front Matter".to_string()
                    } else {
                        String::new()
                    }
                });

            chapters.push(Chapter {
                title: ch_title,
                href: primary_href,
                blocks,
                footnotes,
            });
            spine_zip_paths.push(group.hrefs);
            chapter_is_merged_notes.push(group.is_merged_notes);
            chapter_byte_lens.push(group.byte_len);
            chapter_loaded.push(true);
        }

        // Add a "Notes" TOC entry if the final chapter is a collapsed Notes group
        // and the TOC doesn't already point to it.
        if !toc.is_empty() {
            if let Some(last_idx) = chapters.len().checked_sub(1) {
                if chapter_is_merged_notes[last_idx]
                    && !toc.iter().any(|t| t.chapter_index == last_idx)
                {
                    toc.push(TocItem {
                        label: "Notes".to_string(),
                        chapter_index: last_idx,
                    });
                }
            }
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
            chapter_byte_lens,
            source_path: Some(path.to_path_buf()),
            spine_zip_paths,
            chapter_is_merged_notes,
            chapter_loaded,
            cached_css: stylesheet,
            opf_dir,
        })
    }

    /// Lazily parse and load a single chapter from the backing `.epub` ZIP archive if not yet loaded.
    /// Returns `Ok(())` immediately if the chapter is already loaded.
    pub fn ensure_chapter_loaded(&mut self, index: usize) -> Result<()> {
        if index >= self.chapters.len() {
            return Err(anyhow!(
                "chapter index {} out of bounds (total chapters: {})",
                index,
                self.chapters.len()
            ));
        }
        if self.chapter_loaded.get(index).copied().unwrap_or(false) {
            return Ok(());
        }
        let path = self
            .source_path
            .as_ref()
            .ok_or_else(|| anyhow!("cannot lazily load chapter: EPUB has no source_path"))?;
        let file = File::open(path)
            .with_context(|| format!("failed to open EPUB file: {}", path.display()))?;
        let mut archive = ZipArchive::new(file)
            .with_context(|| format!("failed to read EPUB zip archive: {}", path.display()))?;

        let hrefs = self.spine_zip_paths[index].clone();
        let is_merged_notes = self
            .chapter_is_merged_notes
            .get(index)
            .copied()
            .unwrap_or(false);
        let (doc_title, blocks, footnotes) =
            parse_chapter_group(&mut archive, &hrefs, &self.cached_css, is_merged_notes);

        let primary_href = hrefs.first().map(|s| s.as_str()).unwrap_or("");
        let has_toc_title = self.toc.iter().any(|t| t.chapter_index == index);
        if !has_toc_title && !is_merged_notes {
            if let Some(better) = first_heading_text(&blocks)
                .map(|h| truncate_title(&h, 48))
                .or_else(|| {
                    doc_title
                        .filter(|dt| !is_ugly_internal_title(dt, primary_href))
                        .map(|dt| truncate_title(&dt, 48))
                })
            {
                self.chapters[index].title = better;
            }
        }

        self.chapters[index].blocks = blocks;
        self.chapters[index].footnotes = footnotes;
        self.chapter_loaded[index] = true;
        Ok(())
    }

    /// Case-insensitive full-book search across all chapters.
    ///
    /// Scans already-loaded chapters in memory and reads unloaded chapters directly from the ZIP
    /// archive (stripping XHTML tags cleanly without inflating images into RAM), returning up to
    /// `max_hits` `(chapter_index, context_snippet)` tuples trimmed to ~72 chars around each match.
    pub fn search_text(&mut self, query: &str, max_hits: usize) -> Vec<(usize, String)> {
        let trimmed = query.trim();
        if trimmed.is_empty() || max_hits == 0 {
            return Vec::new();
        }
        let q_chars: Vec<char> = trimmed
            .chars()
            .map(|c| c.to_lowercase().next().unwrap_or(c))
            .collect();
        if q_chars.is_empty() {
            return Vec::new();
        }

        let mut hits: Vec<(usize, String)> = Vec::new();
        let mut zip_archive: Option<ZipArchive<File>> = None;

        for ch_idx in 0..self.chapters.len() {
            if hits.len() >= max_hits {
                break;
            }

            let plain_text = if self.chapter_loaded.get(ch_idx).copied().unwrap_or(false) {
                extract_blocks_plain_text(&self.chapters[ch_idx].blocks)
            } else {
                if zip_archive.is_none() {
                    if let Some(ref path) = self.source_path {
                        if let Ok(file) = File::open(path) {
                            zip_archive = ZipArchive::new(file).ok();
                        }
                    }
                }
                let Some(ref mut archive) = zip_archive else {
                    continue;
                };
                let Some(hrefs) = self.spine_zip_paths.get(ch_idx) else {
                    continue;
                };
                let mut combined = String::new();
                for href in hrefs {
                    if let Ok(raw_xhtml) = read_zip_string(archive, href) {
                        let text = strip_xhtml_to_plain_text(&raw_xhtml);
                        if !text.is_empty() {
                            if !combined.is_empty() {
                                combined.push('\n');
                            }
                            combined.push_str(&text);
                        }
                    }
                }
                combined
            };

            if plain_text.is_empty() {
                continue;
            }
            search_plain_text_hits(&plain_text, &q_chars, ch_idx, max_hits, &mut hits);
        }

        hits
    }

    /// Resolve an internal XHTML link `href` (from `from_chapter`) to its target logical chapter index.
    pub fn resolve_internal_link_chapter(&self, from_chapter: usize, href: &str) -> Option<usize> {
        let trimmed = href.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.starts_with('#') {
            return (from_chapter < self.chapters.len()).then_some(from_chapter);
        }

        let clean_rel = strip_fragment_and_query(trimmed).trim();
        if clean_rel.is_empty() {
            return None;
        }

        let base_dir = self
            .spine_zip_paths
            .get(from_chapter)
            .and_then(|paths| paths.first())
            .map(|p| parent_dir(p))
            .unwrap_or_default();

        let resolved = resolve_zip_path(&base_dir, clean_rel);
        let resolved_lower = percent_decode(&resolved).to_ascii_lowercase();
        let rel_norm = normalize_zip_path(clean_rel);
        let rel_lower = percent_decode(&rel_norm).to_ascii_lowercase();

        // 1. Exact match against normalized spine ZIP paths
        for (ch_idx, paths) in self.spine_zip_paths.iter().enumerate() {
            for entry in paths {
                if normalize_zip_path(strip_fragment_and_query(entry)) == resolved {
                    return Some(ch_idx);
                }
            }
        }

        // 2. Case-insensitive + URL percent-decoded fallback
        for (ch_idx, paths) in self.spine_zip_paths.iter().enumerate() {
            for entry in paths {
                let entry_norm = normalize_zip_path(strip_fragment_and_query(entry));
                let entry_lower = percent_decode(&entry_norm).to_ascii_lowercase();
                if entry_lower == resolved_lower || entry_lower == rel_lower {
                    return Some(ch_idx);
                }
            }
        }

        None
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

/// Read the uncompressed byte size of a ZIP entry directly from the central directory
/// without decompressing its payload.
fn zip_entry_uncompressed_size(archive: &mut ZipArchive<File>, path: &str) -> usize {
    let normalized = normalize_zip_path(path);
    let idx = archive.index_for_name(&normalized).or_else(|| {
        let decoded = percent_decode(&normalized);
        archive.index_for_name(&decoded)
    });
    match idx.and_then(|i| archive.by_index_raw(i).ok()) {
        Some(entry) => entry.size() as usize,
        None => 0,
    }
}

fn extract_blocks_plain_text(blocks: &[Block]) -> String {
    let mut out = String::new();
    for block in blocks {
        match block {
            Block::Heading { spans, .. } | Block::Paragraph { spans, .. } => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                for span in spans {
                    for word in span.text.split_whitespace() {
                        if !out.is_empty() && !out.ends_with(' ') {
                            out.push(' ');
                        }
                        out.push_str(word);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// Fast tag-and-entity stripper for searching unloaded XHTML chapters without building a DOM.
fn strip_xhtml_to_plain_text(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let len = bytes.len();
    let mut out = String::with_capacity(len / 2);
    let mut i = 0usize;
    let mut skip_until_tag: Option<&'static str> = None;
    let mut last_was_space = true;

    while i < len {
        if bytes[i] == b'<' {
            // Find closing '>'
            let tag_start = i + 1;
            let mut j = tag_start;
            while j < len && bytes[j] != b'>' {
                j += 1;
            }
            let tag_slice = &raw[tag_start..j.min(len)];
            let tag_trim = tag_slice.trim();
            let is_closing = tag_trim.starts_with('/');
            let name_src = if is_closing { &tag_trim[1..] } else { tag_trim };
            let tag_name = name_src
                .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();

            if let Some(target) = skip_until_tag {
                if is_closing && tag_name == target {
                    skip_until_tag = None;
                }
            } else if !is_closing {
                match tag_name.as_str() {
                    "head" => skip_until_tag = Some("head"),
                    "style" => skip_until_tag = Some("style"),
                    "script" => skip_until_tag = Some("script"),
                    _ => {}
                }
                if matches!(
                    tag_name.as_str(),
                    "p" | "div" | "br" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "blockquote" | "tr" | "td" | "th" | "section"
                ) && !last_was_space
                {
                    out.push(' ');
                    last_was_space = true;
                }
            } else if matches!(
                tag_name.as_str(),
                "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "blockquote" | "tr" | "td" | "th" | "section"
            ) && !last_was_space
            {
                out.push(' ');
                last_was_space = true;
            }

            i = (j + 1).min(len);
            continue;
        }

        // Advance to next '<'
        let text_start = i;
        while i < len && bytes[i] != b'<' {
            i += 1;
        }
        if skip_until_tag.is_some() {
            continue;
        }

        let decoded = decode_html_entities(&raw[text_start..i]);
        for ch in decoded.chars() {
            if ch.is_whitespace() || ch == '\u{00A0}' {
                if !last_was_space {
                    out.push(' ');
                    last_was_space = true;
                }
            } else {
                out.push(ch);
                last_was_space = false;
            }
        }
    }

    if out.ends_with(' ') {
        out.pop();
    }
    out
}

fn decode_html_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';').filter(|&idx| idx <= 12) {
            let entity = &after[..semi];
            let decoded_char = match entity {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                "nbsp" => Some(' '),
                "mdash" => Some('—'),
                "ndash" => Some('–'),
                "rsquo" => Some('’'),
                "lsquo" => Some('‘'),
                "rdquo" => Some('”'),
                "ldquo" => Some('“'),
                "hellip" => Some('…'),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                }
                _ if entity.starts_with('#') => entity[1..]
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32),
                _ => None,
            };
            if let Some(ch) = decoded_char {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn search_plain_text_hits(
    plain: &str,
    q_chars: &[char],
    chapter_index: usize,
    max_hits: usize,
    hits: &mut Vec<(usize, String)>,
) {
    let text_chars: Vec<char> = plain.chars().collect();
    let q_len = q_chars.len();
    if text_chars.len() < q_len || q_len == 0 {
        return;
    }
    let lower_chars: Vec<char> = text_chars
        .iter()
        .map(|&c| c.to_lowercase().next().unwrap_or(c))
        .collect();

    let first_q = q_chars[0];
    let limit = lower_chars.len() - q_len;
    let mut pos = 0usize;

    while pos <= limit && hits.len() < max_hits {
        if lower_chars[pos] == first_q && lower_chars[pos..pos + q_len] == *q_chars {
            const SNIPPET_LEN: usize = 72;
            let half = SNIPPET_LEN.saturating_sub(q_len) / 2;
            let mut start = pos.saturating_sub(half);
            let mut end = (start + SNIPPET_LEN).min(text_chars.len());
            if end.saturating_sub(start) < SNIPPET_LEN && start > 0 {
                start = end.saturating_sub(SNIPPET_LEN);
            }

            // Snap start forward to a clean word boundary if we landed mid-word
            if start > 0 && !text_chars[start].is_whitespace() && !text_chars[start - 1].is_whitespace() {
                let mut probe = start;
                let max_probe = (start + 12).min(pos);
                while probe < max_probe && !text_chars[probe].is_whitespace() {
                    probe += 1;
                }
                if probe < pos && text_chars[probe].is_whitespace() {
                    start = (probe + 1).min(pos);
                }
            }

            // Snap end backward to a clean word boundary if we landed mid-word
            let match_end = pos + q_len;
            if end < text_chars.len()
                && end > match_end
                && !text_chars[end].is_whitespace()
                && !text_chars[end - 1].is_whitespace()
            {
                let mut probe = end;
                let min_probe = end.saturating_sub(12).max(match_end);
                while probe > min_probe && !text_chars[probe - 1].is_whitespace() {
                    probe -= 1;
                }
                if probe > match_end && text_chars[probe - 1].is_whitespace() {
                    end = probe - 1;
                }
            }

            let mut snippet = String::with_capacity(SNIPPET_LEN + 6);
            if start > 0 {
                snippet.push('…');
            }
            for &c in &text_chars[start..end] {
                snippet.push(c);
            }
            let trimmed_end = snippet.trim_end().len();
            snippet.truncate(trimmed_end);
            if end < text_chars.len() {
                snippet.push('…');
            }

            hits.push((chapter_index, snippet));
            pos = end.max(pos + q_len);
        } else {
            pos += 1;
        }
    }
}

fn parse_chapter_group(
    archive: &mut ZipArchive<File>,
    hrefs: &[String],
    stylesheet: &CssStyleSheet,
    is_merged_notes: bool,
) -> (Option<String>, Vec<Block>, HashMap<String, String>) {
    let mut first_doc_title: Option<String> = None;
    let mut all_blocks: Vec<Block> = Vec::new();
    let mut all_footnotes: HashMap<String, String> = HashMap::new();

    for href in hrefs {
        let Ok(xhtml_text) = read_zip_string(archive, href) else {
            continue;
        };
        let chapter_dir = parent_dir(href);
        let mut loader = |rel_src: &str| -> Option<Vec<u8>> {
            let img_path = resolve_zip_path(&chapter_dir, rel_src);
            read_zip_bytes(archive, &img_path).ok()
        };
        let (doc_title, mut blocks, mut footnotes) =
            xhtml::parse_xhtml_chapter(&xhtml_text, stylesheet, &mut loader);
        drop(loader);
        resolve_cross_file_footnotes(archive, &chapter_dir, &blocks, &mut footnotes);

        if first_doc_title.is_none() {
            first_doc_title = doc_title;
        }
        if is_merged_notes {
            for blk in &mut blocks {
                if let Block::Paragraph { style, .. } = blk {
                    // Normalize huge `<aside>` margins (e.g. 2.96em + 2.25em) and
                    // zero-margin `<p>` runs into uniform, readable endnote spacing.
                    style.align = TextAlign::Left;
                    style.text_indent_em = 0.0;
                    style.margin_top_em = 0.1;
                    style.margin_bottom_em = 0.55;
                }
            }
        }
        all_blocks.append(&mut blocks);
        all_footnotes.extend(footnotes);
    }

    if is_merged_notes && !all_blocks.is_empty() {
        all_blocks.insert(
            0,
            Block::Heading {
                level: 2,
                style: BlockStyle {
                    align: TextAlign::Center,
                    margin_top_em: 0.4,
                    margin_bottom_em: 1.0,
                    ..Default::default()
                },
                spans: vec![StyledSpan {
                    text: "NOTES".to_string(),
                    bold: true,
                    ..Default::default()
                }],
            },
        );
    }

    (first_doc_title, all_blocks, all_footnotes)
}

fn is_explicit_note_xhtml(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    if lower.contains("<img")
        || lower.contains("<table")
        || lower.contains("<svg")
        || lower.contains("<h1")
        || lower.contains("<h2")
        || lower.contains("<h3")
        || lower.contains("<h4")
    {
        return false;
    }
    lower.contains("epub:type=\"footnote\"")
        || lower.contains("epub:type='footnote'")
        || lower.contains("epub:type=\"endnote\"")
        || lower.contains("epub:type='endnote'")
        || lower.contains("epub:type=\"rearnote\"")
        || lower.contains("epub:type='rearnote'")
        || lower.contains("role=\"doc-footnote\"")
        || lower.contains("role='doc-footnote'")
        || lower.contains("role=\"doc-endnote\"")
        || lower.contains("role='doc-endnote'")
}

fn is_standalone_note_xhtml(raw: &str) -> bool {
    if is_explicit_note_xhtml(raw) {
        return true;
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("<img")
        || lower.contains("<table")
        || lower.contains("<svg")
        || lower.contains("<h1")
        || lower.contains("<h2")
        || lower.contains("<h3")
        || lower.contains("<h4")
    {
        return false;
    }
    // Short heading-less, image-less fragment files (<= 3 paragraphs)
    // created when KFX/AZW3->EPUB splits each endnote/appendix note into its own file.
    lower.matches("<p").count() <= 3
}

/// Detects KFX/AZW3-split chapter-title stub files like:
/// `<h1 class="heading_s5K">CHAPTER 1</h1><div class="class_s5N-0"/>`
/// which contain only a short heading and no body paragraphs or images.
fn is_heading_only_stub_xhtml(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    let has_heading = lower.contains("<h1")
        || lower.contains("<h2")
        || lower.contains("<h3")
        || lower.contains("<h4");
    if !has_heading {
        return false;
    }
    if lower.contains("<p")
        || lower.contains("<img")
        || lower.contains("<svg")
        || lower.contains("<table")
    {
        return false;
    }
    let body_slice = if let Some(idx) = lower.find("<body") {
        &raw[idx..]
    } else {
        raw
    };
    let text = strip_xhtml_to_plain_text(body_slice);
    let len = text.trim().chars().count();
    (1..=80).contains(&len)
}

fn collect_cross_file_ids_from_blocks(blocks: &[Block], out: &mut Vec<String>) {
    for block in blocks {
        let spans = match block {
            Block::Paragraph { spans, .. } | Block::Heading { spans, .. } => spans,
            _ => continue,
        };
        for span in spans {
            if let Some(id) = span.footnote_id.as_ref() {
                if id.starts_with("__file__:") && !out.iter().any(|existing| existing == id) {
                    out.push(id.clone());
                }
            }
        }
    }
}

fn resolve_cross_file_footnotes(
    archive: &mut ZipArchive<std::fs::File>,
    chapter_dir: &str,
    blocks: &[Block],
    footnotes: &mut HashMap<String, String>,
) {
    let mut keys = Vec::new();
    collect_cross_file_ids_from_blocks(blocks, &mut keys);
    if keys.is_empty() {
        return;
    }
    let mut file_cache: HashMap<String, String> = HashMap::new();
    for key in keys {
        if footnotes.contains_key(&key) {
            continue;
        }
        let target = &key["__file__:".len()..];
        let mut parts = target.splitn(2, '#');
        let file_part = parts.next().unwrap_or("");
        let frag = parts.next().filter(|s| !s.is_empty());
        let zip_path = resolve_zip_path(chapter_dir, file_part);
        if !file_cache.contains_key(&zip_path) {
            if let Ok(raw) = read_zip_string(archive, &zip_path) {
                file_cache.insert(zip_path.clone(), raw);
            }
        }
        if let Some(raw) = file_cache.get(&zip_path) {
            if let Some(note_text) = xhtml::extract_footnote_from_xhtml(raw, frag) {
                footnotes.insert(key, note_text);
            }
        }
    }
}

/// Strip HTML tags and normalize whitespace in an OPF `<dc:description>` blurb.
fn clean_opf_description(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(' ') {
                    out.push(' ');
                }
            }
            '>' => {
                in_tag = false;
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&nbsp;", " ")
        .replace("&#160;", " ")
        .replace("&mdash;", "—")
        .replace("&ndash;", "–");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_explicit_and_standalone_note_fragments() {
        let aside_note = r#"<html><body><aside epub:type="footnote" id="fn1"><p>1. Cf. p. 244.</p></aside></body></html>"#;
        assert!(is_explicit_note_xhtml(aside_note));
        assert!(is_standalone_note_xhtml(aside_note));

        let kfx_note = r#"<html><body><p class="class_s6K"><span class="class_s4U7">1</span> p. 243: See Appendix B.</p></body></html>"#;
        assert!(!is_explicit_note_xhtml(kfx_note));
        assert!(is_standalone_note_xhtml(kfx_note));

        let chapter_with_heading = r#"<html><body><h1>Chapter 1</h1><p>Long ago...</p></body></html>"#;
        assert!(!is_explicit_note_xhtml(chapter_with_heading));
        assert!(!is_standalone_note_xhtml(chapter_with_heading));

        let image_page = r#"<html><body><div><img src="map.jpg"/></div></body></html>"#;
        assert!(!is_explicit_note_xhtml(image_page));
        assert!(!is_standalone_note_xhtml(image_page));
    }

    #[test]
    fn detects_kfx_heading_only_chapter_stubs() {
        let sw_stub = r#"<html><head><title>Brotherhood</title></head><body><h1 class="heading_s5K">CHAPTER 1</h1><div class="class_s5N-0"/></body></html>"#;
        assert!(is_heading_only_stub_xhtml(sw_stub));

        // Normal chapter with prose must NOT be treated as a stub.
        let normal_ch = r#"<html><body><h1>RUUG QUARNOM</h1><p>The morning on Cato Neimoidia was cold.</p></body></html>"#;
        assert!(!is_heading_only_stub_xhtml(normal_ch));

        // Dedication / Star Wars crawl using <p> must NOT be treated as a stub.
        let dedication = r#"<html><body><p>For my family.</p></body></html>"#;
        assert!(!is_heading_only_stub_xhtml(dedication));
    }
}
