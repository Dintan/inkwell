//! Hardcover.app GraphQL live reading sync, batch community rating fetcher,
//! book metadata loader (`book_metadata.json`), and Goodreads/StoryGraph CSV export.

use inkwell_core::BookEntry;
use log::{info, warn};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

const HARDCOVER_GQL_URL: &str = "https://api.hardcover.app/v1/graphql";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BookMetaEntry {
    #[serde(default)]
    pub hc_id: Option<u64>,
    #[serde(default)]
    pub asin: Option<String>,
    #[serde(default)]
    pub genre: Option<String>,
    #[serde(default)]
    pub community_rating: Option<f32>,
}

/// Load `<state_dir>/book_metadata.json` keyed by EPUB filename stem.
pub fn load_book_metadata(path: &Path) -> HashMap<String, BookMetaEntry> {
    match std::fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<HashMap<String, BookMetaEntry>>(&raw) {
            Ok(map) => {
                info!("Loaded {} metadata entries from {}", map.len(), path.display());
                map
            }
            Err(err) => {
                warn!("Failed to parse {}: {err}", path.display());
                HashMap::new()
            }
        },
        Err(_) => HashMap::new(),
    }
}

/// Persist `book_metadata.json` atomically so fetched community ratings survive restarts.
pub fn save_book_metadata(path: &Path, map: &HashMap<String, BookMetaEntry>) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_string(map) {
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

fn post_hardcover_graphql(token: &str, payload: &Value) -> Result<Value, String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("Empty Hardcover token".to_string());
    }
    let auth_header = if trimmed.to_ascii_lowercase().starts_with("bearer ") {
        format!("Authorization: {trimmed}")
    } else {
        format!("Authorization: Bearer {trimmed}")
    };

    let body = serde_json::to_vec(payload).map_err(|e| format!("JSON encode error: {e}"))?;
    let mut child = Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "12",
            "-X",
            "POST",
            HARDCOVER_GQL_URL,
            "-H",
            "Content-Type: application/json",
            "-H",
            &auth_header,
            "--data-binary",
            "@-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Failed to invoke curl: {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(&body);
    }

    let output = child
        .wait_with_output()
        .map_err(|e| format!("curl wait failed: {e}"))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("curl exited {}: {}", output.status, err.trim()));
    }

    let parsed: Value = serde_json::from_slice(&output.stdout)
        .map_err(|e| format!("Invalid JSON response: {e}"))?;
    if let Some(errors) = parsed.get("errors") {
        return Err(format!("GraphQL errors: {errors}"));
    }
    Ok(parsed)
}

/// Non-blocking background sync to Hardcover (`status_id`: `2` = Currently Reading, `3` = Read).
pub fn spawn_sync_hardcover_book(
    token: String,
    hc_id: u64,
    status_id: u8,
    rating: Option<u8>,
) {
    let token_clean = token.trim().to_string();
    if token_clean.is_empty() || hc_id == 0 {
        return;
    }
    let _ = thread::Builder::new()
        .name("inkwell-hc-sync".to_string())
        .spawn(move || {
            let payload = if let Some(r) = rating.filter(|&v| (1..=5).contains(&v)) {
                json!({
                    "query": "mutation($book_id: Int!, $status_id: Int!, $rating: numeric) { insert_user_book(object: { book_id: $book_id, status_id: $status_id, rating: $rating }) { id } }",
                    "variables": {
                        "book_id": hc_id,
                        "status_id": status_id,
                        "rating": r as f32
                    }
                })
            } else {
                json!({
                    "query": "mutation($book_id: Int!, $status_id: Int!) { insert_user_book(object: { book_id: $book_id, status_id: $status_id }) { id } }",
                    "variables": {
                        "book_id": hc_id,
                        "status_id": status_id
                    }
                })
            };

            match post_hardcover_graphql(&token_clean, &payload) {
                Ok(_) => info!(
                    "Hardcover sync OK (hc_id={}, status_id={}, rating={:?})",
                    hc_id, status_id, rating
                ),
                Err(err) => warn!("Hardcover sync failed for hc_id={hc_id}: {err}"),
            }
        });
}

/// Fetch average community ratings from Hardcover in chunks of 100 book IDs.
pub fn fetch_community_ratings_batch(token: &str, hc_ids: &[u64]) -> HashMap<u64, f32> {
    let mut ratings = HashMap::new();
    let token_clean = token.trim();
    if token_clean.is_empty() || hc_ids.is_empty() {
        return ratings;
    }

    for chunk in hc_ids.chunks(100) {
        let payload = json!({
            "query": "query($ids: [Int!]) { books(where: { id: { _in: $ids } }) { id rating canonical { rating } } }",
            "variables": { "ids": chunk }
        });
        match post_hardcover_graphql(token_clean, &payload) {
            Ok(resp) => {
                if let Some(arr) = resp
                    .get("data")
                    .and_then(|d| d.get("books"))
                    .and_then(|b| b.as_array())
                {
                    for item in arr {
                        let id = item.get("id").and_then(|v| v.as_u64());
                        let rating = item
                            .get("rating")
                            .and_then(|v| v.as_f64())
                            .filter(|&r| r > 0.0 && r <= 5.0)
                            .or_else(|| {
                                item.get("canonical")
                                    .and_then(|c| c.get("rating"))
                                    .and_then(|v| v.as_f64())
                                    .filter(|&r| r > 0.0 && r <= 5.0)
                            });
                        if let (Some(id), Some(r)) = (id, rating) {
                            ratings.insert(id, r as f32);
                        }
                    }
                }
            }
            Err(err) => {
                warn!("Hardcover community ratings batch failed: {err}");
                break;
            }
        }
    }
    info!(
        "Fetched {} community ratings from Hardcover (out of {} IDs)",
        ratings.len(),
        hc_ids.len()
    );
    ratings
}

fn csv_escape(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

fn clean_title_for_export(raw: &str) -> &str {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let after = rest[end + 1..].trim();
            if !after.is_empty() {
                return after;
            }
        }
    }
    trimmed
}

/// Generate a Goodreads / StoryGraph compatible import CSV from Inkwell's library state.
pub fn generate_goodreads_csv(
    books: &[BookEntry],
    finished_dates: &HashMap<String, String>,
    meta: &HashMap<String, BookMetaEntry>,
) -> String {
    let mut out =
        String::from("Title,Author,ISBN,My Rating,Average Rating,Exclusive Shelf,Date Read\n");
    for book in books {
        let stem = book
            .path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        let isbn = meta
            .get(stem)
            .and_then(|m| m.asin.as_deref())
            .unwrap_or("");
        let my_rating = if (1..=5).contains(&book.my_rating) {
            book.my_rating.to_string()
        } else {
            String::new()
        };
        let avg_rating = book
            .community_rating
            .filter(|&r| r > 0.0)
            .map(|r| format!("{r:.2}"))
            .unwrap_or_default();
        let shelf = if book.finished {
            "read"
        } else if book.progress_percent > 0 || book.last_chapter > 0 || book.last_page > 0 {
            "currently-reading"
        } else {
            "to-read"
        };
        let date_read = finished_dates
            .get(&book.path.to_string_lossy().into_owned())
            .map(|s| s.as_str())
            .unwrap_or("");

        let title = clean_title_for_export(&book.title);
        out.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            csv_escape(title),
            csv_escape(&book.author),
            csv_escape(isbn),
            my_rating,
            avg_rating,
            shelf,
            csv_escape(date_read),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn generates_valid_goodreads_csv() {
        let books = vec![BookEntry {
            id: "1".into(),
            title: "[Dune 01] Dune".into(),
            author: "Frank Herbert".into(),
            series: Some("Dune".into()),
            series_index: Some(1.0),
            language: "en".into(),
            path: PathBuf::from("/books/[Dune 01] Dune.epub"),
            cover_bytes: None,
            last_chapter: 10,
            last_page: 2,
            stack_count: 0,
            stack_finished_count: 0,
            is_up_next: false,
            progress_percent: 100,
            finished: true,
            total_seconds_read: 3600,
            last_opened_unix: 100,
            my_rating: 5,
            community_rating: Some(4.42),
        }];
        let mut dates = HashMap::new();
        dates.insert("/books/[Dune 01] Dune.epub".into(), "2026/12/07".into());
        let csv = generate_goodreads_csv(&books, &dates, &HashMap::new());
        assert!(csv.contains("Title,Author,ISBN,My Rating,Average Rating,Exclusive Shelf,Date Read"));
        assert!(csv.contains("Dune,Frank Herbert,,5,4.42,read,2026/12/07"));
    }
}
