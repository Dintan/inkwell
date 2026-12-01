//! Auto-Switching SQLite FTS5 Fictionary Lookup and rounded bottom dictionary card.

use crate::draw::{
    draw_hline, draw_ui_text, draw_ui_text_centered, fill_rounded_rect, measure_ui_text,
    stroke_rounded_rect, wrap_ui_text, UiFont,
};
use anyhow::{Context, Result};
use inkwell_core::GrayBuffer;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

const CARD_MARGIN_X: i32 = 40;
const CARD_MARGIN_BOTTOM: i32 = 44;
const CARD_H: i32 = 276;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FictionaryEntry {
    pub term: String,
    pub series: Option<String>,
    pub definition: String,
}

/// SQLite FTS5 Fictionary database that auto-switches definitions based on active book series.
pub struct FictionaryDb {
    conn: Connection,
}

impl FictionaryDb {
    /// Open an existing or new Fictionary SQLite database at `path`.
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)
            .with_context(|| format!("Failed to open fictionary DB: {}", path.display()))?;
        let db = Self { conn };
        db.ensure_schema()?;
        Ok(db)
    }

    /// Open an in-memory Fictionary DB (useful for tests or ephemeral sessions).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory()?;
        let db = Self { conn };
        db.ensure_schema()?;
        Ok(db)
    }

    /// Ensure the `entries` table and `entries_fts` FTS5 index exist.
    pub fn ensure_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS entries (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                term TEXT NOT NULL,
                series TEXT,
                definition TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_entries_term_series
                ON entries (LOWER(term), LOWER(COALESCE(series, '')));
            CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts
                USING fts5(term, definition, series, content='entries', content_rowid='id');
            CREATE TRIGGER IF NOT EXISTS entries_ai AFTER INSERT ON entries BEGIN
                INSERT INTO entries_fts(rowid, term, definition, series)
                VALUES (new.id, new.term, new.definition, COALESCE(new.series, ''));
            END;
            CREATE TRIGGER IF NOT EXISTS entries_ad AFTER DELETE ON entries BEGIN
                INSERT INTO entries_fts(entries_fts, rowid, term, definition, series)
                VALUES ('delete', old.id, old.term, old.definition, COALESCE(old.series, ''));
            END;",
        )?;
        Ok(())
    }

    /// Insert a term definition (scoped to an optional `series`, or global when `None`).
    pub fn insert_entry(&self, term: &str, series: Option<&str>, definition: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO entries (term, series, definition) VALUES (?1, ?2, ?3)",
            params![term, series, definition],
        )?;
        Ok(())
    }

    /// Bulk-import a JSON array of `FictionaryEntry` records into the database.
    pub fn import_json(&self, json: &str) -> Result<usize> {
        let entries: Vec<FictionaryEntry> =
            serde_json::from_str(json).context("Invalid fictionary JSON array")?;
        for e in &entries {
            self.insert_entry(&e.term, e.series.as_deref(), &e.definition)?;
        }
        Ok(entries.len())
    }

    /// Look up `term`, prioritizing entries scoped to `active_series` before falling back to global entries.
    pub fn lookup(&self, term: &str, active_series: Option<&str>) -> Option<FictionaryEntry> {
        let cleaned: String = term
            .trim()
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
            .to_string();
        if cleaned.is_empty() {
            return None;
        }

        // 1. Exact match scoped to active series
        if let Some(series) = active_series.filter(|s| !s.trim().is_empty()) {
            if let Some(hit) = self.query_exact_series(&cleaned, series) {
                return Some(hit);
            }
            // 2. FTS5 match scoped to active series
            if let Some(hit) = self.query_fts_series(&cleaned, series) {
                return Some(hit);
            }
        }

        // 3. Fallback: exact global match (series IS NULL / empty first, then any series)
        if let Some(hit) = self.query_exact_global(&cleaned) {
            return Some(hit);
        }

        // 4. Fallback: global FTS5 match
        self.query_fts_global(&cleaned)
    }

    fn query_exact_series(&self, term: &str, series: &str) -> Option<FictionaryEntry> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT term, series, definition FROM entries
                 WHERE LOWER(term) = LOWER(?1) AND LOWER(COALESCE(series, '')) = LOWER(?2)
                 LIMIT 1",
            )
            .ok()?;
        stmt.query_row(params![term, series], map_row).optional().ok().flatten()
    }

    fn query_fts_series(&self, term: &str, series: &str) -> Option<FictionaryEntry> {
        let fts_query = build_fts_query(term);
        let mut stmt = self
            .conn
            .prepare(
                "SELECT e.term, e.series, e.definition
                 FROM entries_fts f
                 JOIN entries e ON e.id = f.rowid
                 WHERE entries_fts MATCH ?1
                   AND LOWER(COALESCE(e.series, '')) = LOWER(?2)
                 ORDER BY bm25(entries_fts)
                 LIMIT 1",
            )
            .ok()?;
        stmt.query_row(params![fts_query, series], map_row)
            .optional()
            .ok()
            .flatten()
    }

    fn query_exact_global(&self, term: &str) -> Option<FictionaryEntry> {
        let mut stmt = self
            .conn
            .prepare(
                "SELECT term, series, definition FROM entries
                 WHERE LOWER(term) = LOWER(?1)
                 ORDER BY CASE WHEN series IS NULL OR series = '' THEN 0 ELSE 1 END
                 LIMIT 1",
            )
            .ok()?;
        stmt.query_row(params![term], map_row).optional().ok().flatten()
    }

    fn query_fts_global(&self, term: &str) -> Option<FictionaryEntry> {
        let fts_query = build_fts_query(term);
        let mut stmt = self
            .conn
            .prepare(
                "SELECT e.term, e.series, e.definition
                 FROM entries_fts f
                 JOIN entries e ON e.id = f.rowid
                 WHERE entries_fts MATCH ?1
                 ORDER BY CASE WHEN e.series IS NULL OR e.series = '' THEN 0 ELSE 1 END,
                          bm25(entries_fts)
                 LIMIT 1",
            )
            .ok()?;
        stmt.query_row(params![fts_query], map_row)
            .optional()
            .ok()
            .flatten()
    }
}

fn map_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<FictionaryEntry> {
    let series: Option<String> = row.get(1)?;
    Ok(FictionaryEntry {
        term: row.get(0)?,
        series: series.filter(|s| !s.trim().is_empty()),
        definition: row.get(2)?,
    })
}

fn build_fts_query(term: &str) -> String {
    let safe = term.replace('"', "");
    format!("term:\"{safe}\"* OR \"{safe}\"")
}

/// Render a clean rounded Fictionary lookup card at the bottom of the screen.
pub fn render_fictionary_card(
    buf: &mut GrayBuffer,
    entry: &FictionaryEntry,
    font: Option<&UiFont>,
) {
    let w = buf.width as i32;
    let h = buf.height as i32;
    let card_x = CARD_MARGIN_X;
    let card_w = w - 2 * CARD_MARGIN_X;
    let card_y = h - CARD_MARGIN_BOTTOM - CARD_H;

    // Subtle shadow
    fill_rounded_rect(
        buf,
        (card_x + 4) as f32,
        (card_y + 5) as f32,
        card_w as f32,
        CARD_H as f32,
        20.0,
        210,
    );

    // Card background & crisp border
    fill_rounded_rect(
        buf,
        card_x as f32,
        card_y as f32,
        card_w as f32,
        CARD_H as f32,
        20.0,
        255,
    );
    stroke_rounded_rect(
        buf,
        card_x as f32,
        card_y as f32,
        card_w as f32,
        CARD_H as f32,
        20.0,
        2.0,
        32,
    );

    let inner_x = card_x + 28;
    let inner_w = card_w - 56;

    // Close button
    let close_x = card_x + card_w - 60;
    let close_y = card_y + 18;
    fill_rounded_rect(buf, close_x as f32, close_y as f32, 38.0, 38.0, 19.0, 242);
    stroke_rounded_rect(buf, close_x as f32, close_y as f32, 38.0, 38.0, 19.0, 1.5, 140);
    draw_ui_text_centered(buf, font, "x", close_x + 19, close_y + 6, 22.0, 24, None);

    // Optional series badge pill
    let mut term_max_w = inner_w - 54;
    if let Some(series) = &entry.series {
        let badge_w = (measure_ui_text(font, series, 18.0) + 24).min(260);
        let badge_x = close_x - 14 - badge_w;
        let badge_y = card_y + 22;
        fill_rounded_rect(buf, badge_x as f32, badge_y as f32, badge_w as f32, 30.0, 15.0, 236);
        draw_ui_text_centered(
            buf,
            font,
            series,
            badge_x + badge_w / 2,
            badge_y + 5,
            18.0,
            55,
            Some(badge_w - 16),
        );
        term_max_w = (badge_x - inner_x - 16).max(80);
    }

    // Term title
    draw_ui_text(
        buf,
        font,
        &entry.term,
        inner_x,
        card_y + 22,
        26.0,
        16,
        Some(term_max_w),
    );

    // Divider
    draw_hline(buf, inner_x, card_y + 68, inner_w, 1, 215);

    // Wrapped definition (up to 5 lines)
    let lines = wrap_ui_text(font, &entry.definition, 22.0, inner_w, 5);
    let mut ly = card_y + 86;
    for line in &lines {
        draw_ui_text(buf, font, line, inner_x, ly, 22.0, 38, Some(inner_w));
        ly += 33;
    }
}

/// Returns `true` if a tap at `(x, y)` should dismiss the Fictionary card (close button or outside card).
pub fn hit_test_dismiss(width: u32, height: u32, x: u32, y: u32) -> bool {
    let w = width as i32;
    let h = height as i32;
    let card_x = CARD_MARGIN_X;
    let card_w = w - 2 * CARD_MARGIN_X;
    let card_y = h - CARD_MARGIN_BOTTOM - CARD_H;
    let ix = x as i32;
    let iy = y as i32;

    // Outside the card
    if ix < card_x || ix >= card_x + card_w || iy < card_y || iy >= card_y + CARD_H {
        return true;
    }
    // Close button in top-right of card
    let close_x = card_x + card_w - 68;
    let close_y = card_y + 10;
    ix >= close_x && iy <= close_y + 54
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fictionary_series_scoped_lookup_and_fallback() {
        let db = FictionaryDb::open_in_memory().unwrap();
        db.insert_entry("Palatine", Some("Sun Eater"), "A genetically engineered noble caste of the Sollan Empire.")
            .unwrap();
        db.insert_entry("Palatine", None, "Relating to a palace or imperial privilege.")
            .unwrap();
        db.insert_entry("Cielcin", Some("Sun Eater"), "Pale, nomadic extraterrestrial species.")
            .unwrap();

        // Series-scoped hit wins
        let hit = db.lookup("Palatine", Some("Sun Eater")).unwrap();
        assert_eq!(hit.series.as_deref(), Some("Sun Eater"));
        assert!(hit.definition.contains("Sollan"));

        // Different series falls back to global entry
        let global = db.lookup("Palatine", Some("Other Series")).unwrap();
        assert_eq!(global.series, None);
        assert!(global.definition.contains("palace"));

        // FTS5 prefix match works
        let fts = db.lookup("Ciel", Some("Sun Eater")).unwrap();
        assert_eq!(fts.term, "Cielcin");
    }
}
