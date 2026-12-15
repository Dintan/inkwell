use inkwell_epub::EmbeddedFont;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use swash::{Attributes, FontRef, StringId, Style, Weight};

/// Four standard style faces for a font family.
#[derive(Debug, Default, Clone)]
struct FontFamilyFaces {
    display_name: String,
    is_embedded: bool,
    regular: Option<Vec<u8>>,
    italic: Option<Vec<u8>>,
    bold: Option<Vec<u8>>,
    bold_italic: Option<Vec<u8>>,
}

impl FontFamilyFaces {
    fn insert(&mut self, bold: bool, italic: bool, bytes: Vec<u8>) {
        match (bold, italic) {
            (false, false) => self.regular = Some(bytes),
            (false, true) => self.italic = Some(bytes),
            (true, false) => self.bold = Some(bytes),
            (true, true) => self.bold_italic = Some(bytes),
        }
    }

    fn has_exact(&self, bold: bool, italic: bool) -> bool {
        match (bold, italic) {
            (false, false) => self.regular.is_some(),
            (false, true) => self.italic.is_some(),
            (true, false) => self.bold.is_some(),
            (true, true) => self.bold_italic.is_some(),
        }
    }

    fn resolve(&self, bold: bool, italic: bool) -> Option<&[u8]> {
        match (bold, italic) {
            (true, true) => self
                .bold_italic
                .as_deref()
                .or(self.bold.as_deref())
                .or(self.italic.as_deref())
                .or(self.regular.as_deref()),
            (true, false) => self
                .bold
                .as_deref()
                .or(self.regular.as_deref())
                .or(self.bold_italic.as_deref())
                .or(self.italic.as_deref()),
            (false, true) => self
                .italic
                .as_deref()
                .or(self.regular.as_deref())
                .or(self.bold_italic.as_deref())
                .or(self.bold.as_deref()),
            (false, false) => self
                .regular
                .as_deref()
                .or(self.italic.as_deref())
                .or(self.bold.as_deref())
                .or(self.bold_italic.as_deref()),
        }
    }
}

/// In-memory font registry supporting bundled system/reader fonts and EPUB embedded `@font-face` fonts.
#[derive(Debug, Default, Clone)]
pub struct FontStore {
    families: HashMap<String, FontFamilyFaces>,
}

impl FontStore {
    pub fn new() -> Self {
        Self {
            families: HashMap::new(),
        }
    }

    /// Recursively scan `dir` for `.ttf` and `.otf` font files and register them grouped by family and style.
    /// Returns the number of font files successfully loaded.
    pub fn load_dir(&mut self, dir: &Path) -> usize {
        if !dir.exists() {
            return 0;
        }
        let mut loaded = 0;
        self.scan_dir_rec(dir, &mut loaded);
        loaded
    }

    fn scan_dir_rec(&mut self, dir: &Path, loaded: &mut usize) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                self.scan_dir_rec(&path, loaded);
                continue;
            }
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase());
            if !matches!(ext.as_deref(), Some("ttf") | Some("otf")) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Unknown");
            let (family, bold, italic) = inspect_font_metadata(&bytes, stem);
            self.insert_font(&family, bold, italic, bytes, false);
            *loaded += 1;
        }
    }

    /// Register embedded fonts extracted from an EPUB's `@font-face` rules.
    /// Embedded book fonts are kept out of the user's body font picker (`available_families`).
    pub fn register_embedded(&mut self, fonts: &[EmbeddedFont]) {
        for f in fonts {
            if f.bytes.is_empty() {
                continue;
            }
            self.insert_font(&f.family, f.bold, f.italic, f.bytes.clone(), true);
        }
    }

    fn insert_font(
        &mut self,
        family: &str,
        bold: bool,
        italic: bool,
        bytes: Vec<u8>,
        is_embedded: bool,
    ) {
        let key = normalize_family_key(family);
        if key.is_empty() {
            return;
        }
        let entry = self
            .families
            .entry(key)
            .or_insert_with(|| FontFamilyFaces {
                display_name: family.trim().to_string(),
                is_embedded,
                ..Default::default()
            });
        if !is_embedded {
            entry.is_embedded = false;
        }
        entry.insert(bold, italic, bytes);
    }

    /// Return a sorted list of user-installed reading font families (excluding book-embedded `@font-face` fonts).
    pub fn available_families(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .families
            .values()
            .filter(|f| !f.is_embedded)
            .map(|f| f.display_name.clone())
            .collect();
        names.sort();
        names
    }

    /// Resolve font bytes for the requested family (or `fallback_body`, or any loaded family)
    /// matching `(bold, italic)` as closely as possible.
    pub fn resolve(
        &self,
        preferred: Option<&str>,
        fallback_body: &str,
        bold: bool,
        italic: bool,
    ) -> Option<&[u8]> {
        self.resolve_for_text(preferred, fallback_body, bold, italic, None)
    }

    /// Resolve font bytes strictly from `preferred` (which may be a comma-separated CSS
    /// fallback stack like `"Eurostile LT Std Ext Two, Microgramma Pro"`) ONLY if a matching
    /// family covers every glyph in `text`.
    pub fn resolve_exact_for_text(
        &self,
        preferred: &str,
        bold: bool,
        italic: bool,
        text: &str,
    ) -> Option<&[u8]> {
        self.resolve_exact_family_for_text(preferred, bold, italic, text)
            .map(|(_, bytes)| bytes)
    }

    /// Resolve both the matched concrete family name and font bytes from a comma-separated
    /// CSS `font-family` stack, returning the first registered family that covers `text`.
    pub fn resolve_exact_family_for_text<'a, 'b>(
        &'a self,
        preferred_list: &'b str,
        bold: bool,
        italic: bool,
        text: &str,
    ) -> Option<(&'b str, &'a [u8])> {
        self.resolve_exact_family_inner(preferred_list, bold, italic, text, false)
    }

    /// Like `resolve_exact_family_for_text`, but restricts matches to book-embedded `@font-face`
    /// fonts (used for inline `<span>` display accents inside body paragraphs).
    pub fn resolve_exact_embedded_for_text<'a, 'b>(
        &'a self,
        preferred_list: &'b str,
        bold: bool,
        italic: bool,
        text: &str,
    ) -> Option<(&'b str, &'a [u8])> {
        self.resolve_exact_family_inner(preferred_list, bold, italic, text, true)
    }

    fn find_family_entry<'a>(
        &'a self,
        candidate: &str,
        bold: bool,
        italic: bool,
        embedded_only: bool,
    ) -> Option<&'a FontFamilyFaces> {
        let key = normalize_family_key(candidate);
        if key.is_empty() {
            return None;
        }
        if let Some(fam) = self.families.get(&key) {
            if !embedded_only || fam.is_embedded {
                return Some(fam);
            }
        }
        if embedded_only {
            return None;
        }
        // Deterministic prefix match (sorted by key length, preferring families that
        // actually contain the requested `(bold, italic)` face so an italic-only split
        // family can never hijack an upright heading).
        let pick_best = |prefix: &str| -> Option<&'a FontFamilyFaces> {
            let mut matches: Vec<(&String, &FontFamilyFaces)> = self
                .families
                .iter()
                .filter(|(k, _)| k.starts_with(prefix))
                .collect();
            matches.sort_by(|(ka, fa), (kb, fb)| {
                fb.has_exact(bold, italic)
                    .cmp(&fa.has_exact(bold, italic))
                    .then_with(|| ka.len().cmp(&kb.len()))
                    .then_with(|| ka.cmp(kb))
            });
            matches.into_iter().next().map(|(_, f)| f)
        };

        if key.len() >= 5 {
            if let Some(fam) = pick_best(&key) {
                return Some(fam);
            }
        }
        // Common CSS sans-serif/serif aliases when exact family isn't installed
        let aliases: &[&str] = match key.as_str() {
            "helvetica" | "helveticaneue" | "arial" => &["helvetica", "amazonember", "firasans"],
            "futura" => &["futura", "amazonember", "firasans"],
            "palatino" | "palatinolinotype" | "palatinoltstd" => &["palatino"],
            "caecilia" => &["caecilia"],
            _ => &[],
        };
        for alias in aliases {
            if let Some(fam) = pick_best(alias) {
                return Some(fam);
            }
        }
        None
    }

    fn resolve_exact_family_inner<'a, 'b>(
        &'a self,
        preferred_list: &'b str,
        bold: bool,
        italic: bool,
        text: &str,
        embedded_only: bool,
    ) -> Option<(&'b str, &'a [u8])> {
        for raw_candidate in preferred_list.split(',') {
            let candidate = raw_candidate.trim();
            if candidate.is_empty() {
                continue;
            }
            if let Some(fam) = self.find_family_entry(candidate, bold, italic, embedded_only) {
                if let Some(bytes) = fam.resolve(bold, italic) {
                    if font_covers_text(bytes, text) {
                        return Some((candidate, bytes));
                    }
                }
            }
        }
        None
    }

    /// Resolve font bytes, checking that `preferred` actually contains glyphs for `sample_text`
    /// (prevents `.notdef` tofu boxes on subsetted KFX->EPUB embedded fonts like Shogun's Majesty).
    pub fn resolve_for_text(
        &self,
        preferred: Option<&str>,
        fallback_body: &str,
        bold: bool,
        italic: bool,
        sample_text: Option<&str>,
    ) -> Option<&[u8]> {
        if let Some(pref_list) = preferred {
            for raw_candidate in pref_list.split(',') {
                let candidate = raw_candidate.trim();
                if candidate.is_empty() {
                    continue;
                }
                if let Some(fam) = self.find_family_entry(candidate, bold, italic, false) {
                    if let Some(bytes) = fam.resolve(bold, italic) {
                        if sample_text.map_or(true, |t| font_covers_text(bytes, t)) {
                            return Some(bytes);
                        }
                    }
                }
            }
        }

        let fb_key = normalize_family_key(fallback_body);
        if let Some(fam) = self.families.get(&fb_key) {
            if let Some(bytes) = fam.resolve(bold, italic) {
                return Some(bytes);
            }
        }

        // Last-resort fallback: pick any registered family deterministically
        self.families
            .values()
            .find_map(|fam| fam.resolve(bold, italic))
    }
}

/// Returns `true` if every visible character in `text` maps to a non-zero glyph in `bytes`.
pub fn font_covers_text(bytes: &[u8], text: &str) -> bool {
    let Some(font) = FontRef::from_index(bytes, 0) else {
        return false;
    };
    let charmap = font.charmap();
    for ch in text.chars() {
        if ch.is_whitespace()
            || ch.is_control()
            || matches!(
                ch,
                '\u{00AD}'
                    | '\u{200B}'..='\u{200F}'
                    | '\u{2028}'..='\u{202F}'
                    | '\u{2060}'
                    | '\u{FEFF}'
            )
        {
            continue;
        }
        if charmap.map(ch) == 0 {
            return false;
        }
    }
    true
}

/// Normalize a font family name for fuzzy matching:
/// `"IBM Plex Serif"` and `"IBMPlexSerif"` both normalize to `"ibmplexserif"`.
fn normalize_family_key(name: &str) -> String {
    name.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Inspect OpenType `name` and OS/2 attributes via `swash::FontRef`, falling back to filename conventions.
fn inspect_font_metadata(bytes: &[u8], filename_stem: &str) -> (String, bool, bool) {
    let (fn_family, fn_bold, fn_italic) = parse_filename_stem(filename_stem);

    if let Some(font) = FontRef::from_index(bytes, 0) {
        let attrs: Attributes = font.attributes();
        let bold = attrs.weight() >= Weight::SEMI_BOLD || fn_bold;
        let italic = matches!(attrs.style(), Style::Italic | Style::Oblique(_)) || fn_italic;

        let strings = font.localized_strings();
        let ot_family = strings
            .find_by_id(StringId::TypographicFamily, None)
            .or_else(|| strings.find_by_id(StringId::Family, None))
            .map(|s| s.to_string());

        if let Some(fam) = ot_family {
            let trimmed = fam.trim();
            if !trimmed.is_empty() {
                let (clean_fam, name_bold, name_italic) = clean_font_family_style_suffix(trimmed);
                return (clean_fam, bold || name_bold, italic || name_italic);
            }
        }
        return (fn_family, bold, italic);
    }

    (fn_family, fn_bold, fn_italic)
}

/// Strip trailing Linotype/Kindle weight & style tokens from OpenType family names
/// (e.g. `"Helvetica LT 65 Medium"`, `"Helvetica LT 66 Medium Italic"`, `"Helvetica LT 75 Bold"`,
/// `"Helvetica LT 76 Bold Italic"` -> all group cleanly under `"Helvetica LT"` with proper flags).
fn clean_font_family_style_suffix(raw: &str) -> (String, bool, bool) {
    let mut tokens: Vec<&str> = raw.split_whitespace().collect();
    let mut bold = false;
    let mut italic = false;

    while tokens.len() > 1 {
        let last = tokens[tokens.len() - 1];
        let lower = last.to_ascii_lowercase();
        if matches!(lower.as_str(), "italic" | "oblique" | "slanted") {
            italic = true;
            tokens.pop();
        } else if matches!(
            lower.as_str(),
            "bold" | "semibold" | "demibold" | "extrabold" | "black" | "heavy"
        ) {
            bold = true;
            tokens.pop();
        } else if matches!(
            lower.as_str(),
            "regular" | "medium" | "roman" | "book" | "normal" | "kindle"
        ) {
            tokens.pop();
        } else if last.len() == 2 && last.chars().all(|c| c.is_ascii_digit()) {
            // Linotype Univers/Helvetica/Caecilia weight codes: 65/66 Medium, 75/76 Bold
            if let Ok(code) = last.parse::<u32>() {
                if code >= 70 {
                    bold = true;
                }
                if code % 2 == 0 {
                    italic = true;
                }
            }
            tokens.pop();
        } else {
            break;
        }
    }

    (tokens.join(" "), bold, italic)
}

/// Parse filenames like `IBMPlexSerif-Regular`, `BitterPro-BoldItalic`, `Helvetica_LT_75_Bold`.
fn parse_filename_stem(stem: &str) -> (String, bool, bool) {
    let lower_all = stem.to_ascii_lowercase();
    let (base, suffix) = match stem.rsplit_once('-') {
        Some((b, s)) => (b, s.to_ascii_lowercase()),
        None => (stem, lower_all.clone()),
    };

    let bold = suffix.contains("bold") || suffix.contains("semibold") || suffix.contains("black");
    let italic = suffix.contains("italic") || suffix.contains("oblique");

    // Insert spaces in CamelCase stems when no spaces exist (e.g., `IBMPlexSerif` -> `IBM Plex Serif`)
    let family = if base.contains(' ') {
        base.trim().to_string()
    } else {
        prettify_camel_family(base)
    };

    (family, bold, italic)
}

fn prettify_camel_family(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len() + 4);
    for (i, &c) in chars.iter().enumerate() {
        if i > 0 && c.is_uppercase() {
            let prev = chars[i - 1];
            let next_lower = chars.get(i + 1).is_some_and(|n| n.is_lowercase());
            if prev.is_lowercase() || (prev.is_uppercase() && next_lower) {
                out.push(' ');
            }
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_linotype_helvetica_and_caecilia_variants() {
        assert_eq!(
            clean_font_family_style_suffix("Helvetica LT 65 Medium"),
            ("Helvetica LT".to_string(), false, false)
        );
        assert_eq!(
            clean_font_family_style_suffix("Helvetica LT 66 Medium Italic"),
            ("Helvetica LT".to_string(), false, true)
        );
        assert_eq!(
            clean_font_family_style_suffix("Helvetica LT 75 Bold"),
            ("Helvetica LT".to_string(), true, false)
        );
        assert_eq!(
            clean_font_family_style_suffix("Helvetica LT 76 Bold Italic"),
            ("Helvetica LT".to_string(), true, true)
        );
        assert_eq!(
            clean_font_family_style_suffix("Helvetica Neue LT 65 Kindle Medium"),
            ("Helvetica Neue LT".to_string(), false, false)
        );
        assert_eq!(
            clean_font_family_style_suffix("Helvetica Neue LT 66 Kindle Medium Italic"),
            ("Helvetica Neue LT".to_string(), false, true)
        );
        assert_eq!(
            clean_font_family_style_suffix("Helvetica Neue LT 75 Kindle Bold"),
            ("Helvetica Neue LT".to_string(), true, false)
        );
        assert_eq!(
            clean_font_family_style_suffix("Helvetica Neue LT 76 Kindle Bold Italic"),
            ("Helvetica Neue LT".to_string(), true, true)
        );
        assert_eq!(
            clean_font_family_style_suffix("Caecilia LT 75 Bold"),
            ("Caecilia LT".to_string(), true, false)
        );
        // Never strip a single-word family name
        assert_eq!(
            clean_font_family_style_suffix("Heavy"),
            ("Heavy".to_string(), false, false)
        );
    }
}
