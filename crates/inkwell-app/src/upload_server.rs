//! Minimalist local WiFi drag-and-drop EPUB upload server (pure `std::net`).

use anyhow::{Context, Result};
use log::{info, warn};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const LISTEN_PORT: u16 = 8080;
const MAX_UPLOAD_BYTES: usize = 256 * 1024 * 1024; // 256 MiB safety cap

/// Shared bridge between the `:8080` WiFi web UI and the main Inkwell app loop.
#[derive(Debug, Clone, Default)]
pub struct WebSyncBridge {
    pub hardcover_token: Option<String>,
    pub goodreads_csv: String,
    pub bookmarks_markdown: String,
    pub ex_libris_name: String,
    pub ex_libris_updated: bool,
    pub token_updated: bool,
    pub fetch_ratings_requested: bool,
}

const UPLOAD_HTML: &str = r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Inkwell — Wireless Transfer &amp; Sync</title>
<style>
  :root { color-scheme: light; }
  * { box-sizing: border-box; }
  body {
    margin: 0; padding: 32px 20px;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    background: #f7f6f2; color: #141414;
    display: flex; justify-content: center;
  }
  main { width: 100%; max-width: 580px; }
  h1 { font-size: 24px; letter-spacing: -0.02em; margin: 0 0 6px; }
  h2 { font-size: 17px; margin: 0 0 6px; }
  p.sub { color: #555; margin: 0 0 22px; font-size: 14px; }
  #drop {
    display: block; width: 100%;
    border: 2px dashed #141414; border-radius: 16px;
    background: #fff; padding: 48px 24px; text-align: center;
    cursor: pointer; transition: background 0.15s ease, border-color 0.15s ease;
  }
  #drop:hover, #drop.drag { background: #efede6; }
  #drop strong { display: block; font-size: 16px; margin-bottom: 8px; }
  #drop span { display: block; color: #666; font-size: 13px; }
  input[type=file] { display: none; }
  #log { margin-top: 16px; list-style: none; padding: 0; }
  #log li {
    background: #fff; border: 1px solid #ddd; border-radius: 10px;
    padding: 10px 14px; margin-bottom: 8px; font-size: 14px;
    display: flex; justify-content: space-between; gap: 12px;
  }
  .card {
    margin-top: 24px; background: #fff; border: 1px solid #ddd;
    border-radius: 16px; padding: 20px 22px;
  }
  .row { display: flex; gap: 10px; margin-top: 12px; flex-wrap: wrap; }
  input[type=password], input[type=text] {
    flex: 1 1 240px; padding: 10px 12px; border: 1px solid #bbb;
    border-radius: 10px; font-size: 14px; background: #faf9f5;
  }
  button, a.btn {
    display: inline-block; padding: 10px 16px; border-radius: 10px;
    background: #141414; color: #fff; font-size: 14px; font-weight: 600;
    border: none; cursor: pointer; text-decoration: none; text-align: center;
  }
  button.secondary, a.btn.secondary {
    background: #efede6; color: #141414; border: 1px solid #ccc;
  }
  .status { margin-top: 10px; font-size: 13px; color: #555; }
  .ok { color: #1b6b2f; font-weight: 600; }
  .err { color: #a12020; font-weight: 600; }
</style>
</head>
<body>
<main>
  <h1>Inkwell Wireless Transfer &amp; Sync</h1>
  <p class="sub">Drop <code>.epub</code> books below, connect Hardcover.app for live sync + ratings, or export a Goodreads CSV.</p>
  <label id="drop" for="picker">
    <strong>Drop EPUB files here or click to browse</strong>
    <span>Files appear on your Inkwell shelf automatically.</span>
    <input id="picker" type="file" accept=".epub,application/epub+zip" multiple>
  </label>
  <ul id="log"></ul>

  <div class="card">
    <h2>Hardcover.app &amp; Goodreads Export</h2>
    <p class="sub" style="margin-bottom:8px;">Paste your API token from <code>hardcover.app/account/api</code> to auto-sync Currently Reading, progress, 1&#8211;5&#9733; ratings, and fetch Shelf community ratings.</p>
    <div class="row">
      <input id="hcToken" type="password" placeholder="Paste Hardcover API token (Bearer)...">
      <button id="saveToken" type="button">Save Token &amp; Fetch Ratings</button>
    </div>
    <div class="row">
      <a class="btn secondary" href="/export/goodreads.csv">Download Goodreads / StoryGraph CSV</a>
      <a class="btn secondary" href="/export/bookmarks.md">Download Bookmarks &amp; Journal (.md)</a>
    </div>
    <div id="syncStatus" class="status">Status: checking...</div>
  </div>

  <div class="card">
    <h2>Ex Libris Bookplate</h2>
    <p class="sub" style="margin-bottom:8px;">Personalize the engraved bookplate crest shown on your Sleep Spread and End-of-Book Colophon.</p>
    <div class="row">
      <input id="exLibrisInput" type="text" maxlength="48" placeholder="INKWELL EDITION">
      <button id="saveExLibris" type="button">Save Bookplate</button>
    </div>
    <div id="exLibrisStatus" class="status"></div>
  </div>
</main>
<script>
const drop = document.getElementById('drop');
const picker = document.getElementById('picker');
const log = document.getElementById('log');
const tokenInput = document.getElementById('hcToken');
const saveBtn = document.getElementById('saveToken');
const syncStatus = document.getElementById('syncStatus');
const exLibrisInput = document.getElementById('exLibrisInput');
const saveExLibrisBtn = document.getElementById('saveExLibris');
const exLibrisStatus = document.getElementById('exLibrisStatus');

async function refreshSyncStatus() {
  try {
    const r = await fetch('/api/sync-status');
    if (r.ok) {
      const txt = await r.text();
      syncStatus.textContent = txt;
    }
  } catch (e) {}
  try {
    const r2 = await fetch('/api/ex-libris');
    if (r2.ok) {
      const name = (await r2.text()).trim();
      if (name) exLibrisInput.value = name;
    }
  } catch (e) {}
}
refreshSyncStatus();

saveExLibrisBtn.addEventListener('click', async () => {
  const val = exLibrisInput.value.trim();
  exLibrisStatus.textContent = 'Saving bookplate...';
  try {
    const r = await fetch('/api/ex-libris', { method: 'POST', body: val });
    if (r.ok) {
      exLibrisStatus.textContent = await r.text();
      exLibrisStatus.className = 'status ok';
    } else {
      exLibrisStatus.textContent = 'Failed (' + r.status + ')';
      exLibrisStatus.className = 'status err';
    }
  } catch (e) {
    exLibrisStatus.textContent = 'Network error';
    exLibrisStatus.className = 'status err';
  }
});

saveBtn.addEventListener('click', async () => {
  const val = tokenInput.value.trim();
  syncStatus.textContent = 'Saving token & fetching community ratings...';
  try {
    const r = await fetch('/api/hardcover-token', { method: 'POST', body: val });
    if (r.ok) {
      syncStatus.textContent = await r.text();
      syncStatus.className = 'status ok';
      tokenInput.value = '';
    } else {
      syncStatus.textContent = 'Failed (' + r.status + ')';
      syncStatus.className = 'status err';
    }
  } catch (e) {
    syncStatus.textContent = 'Network error';
    syncStatus.className = 'status err';
  }
});

async function uploadFiles(files) {
  for (const f of files) {
    const li = document.createElement('li');
    const nameEl = document.createElement('span');
    nameEl.textContent = f.name;
    const st = document.createElement('span');
    st.textContent = 'Uploading...';
    li.append(nameEl, st);
    log.prepend(li);
    try {
      const resp = await fetch('/upload?name=' + encodeURIComponent(f.name), {
        method: 'POST',
        body: f
      });
      if (resp.ok) {
        st.textContent = 'Saved';
        st.className = 'ok';
      } else {
        st.textContent = 'Failed (' + resp.status + ')';
        st.className = 'err';
      }
    } catch (e) {
      st.textContent = 'Network error';
      st.className = 'err';
    }
  }
}

drop.addEventListener('dragover', (e) => { e.preventDefault(); drop.classList.add('drag'); });
drop.addEventListener('dragleave', () => drop.classList.remove('drag'));
drop.addEventListener('drop', (e) => {
  e.preventDefault();
  drop.classList.remove('drag');
  if (e.dataTransfer && e.dataTransfer.files.length) uploadFiles(e.dataTransfer.files);
});
picker.addEventListener('change', () => {
  if (picker.files.length) uploadFiles(picker.files);
  picker.value = '';
});
</script>
</body>
</html>
"#;

pub struct UploadServer {
    url: String,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl UploadServer {
    pub fn start(library_dir: PathBuf, bridge: Arc<Mutex<WebSyncBridge>>) -> Result<Self> {
        let listener = TcpListener::bind(("0.0.0.0", LISTEN_PORT))
            .with_context(|| format!("Failed to bind upload server on 0.0.0.0:{LISTEN_PORT}"))?;
        listener
            .set_nonblocking(true)
            .context("Failed to set upload server listener non-blocking")?;

        let ip = detect_lan_ip().unwrap_or_else(|| "127.0.0.1".to_string());
        let url = format!("http://{ip}:{LISTEN_PORT}");
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop);

        info!("Starting WiFi EPUB upload server at {url} -> {}", library_dir.display());
        let handle = thread::Builder::new()
            .name("inkwell-upload".to_string())
            .spawn(move || {
                while !stop_bg.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _addr)) => {
                            if let Err(err) = handle_client(stream, &library_dir, &bridge) {
                                warn!("Upload HTTP request error: {err}");
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(80));
                        }
                        Err(err) => {
                            warn!("Upload server accept error: {err}");
                            thread::sleep(Duration::from_millis(150));
                        }
                    }
                }
                info!("Stopped WiFi EPUB upload server");
            })
            .context("Failed to spawn upload server thread")?;

        Ok(Self {
            url,
            stop,
            handle: Some(handle),
        })
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for UploadServer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn detect_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let addr = sock.local_addr().ok()?;
    Some(addr.ip().to_string())
}

fn handle_client(
    mut stream: TcpStream,
    library_dir: &Path,
    bridge: &Arc<Mutex<WebSyncBridge>>,
) -> Result<()> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(30)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(15)));

    let mut header_buf = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];
    let header_end = loop {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        header_buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_header_end(&header_buf) {
            break pos;
        }
        if header_buf.len() > 64 * 1024 {
            send_response(&mut stream, "431 Request Header Fields Too Large", "text/plain", b"Headers too large")?;
            return Ok(());
        }
    };

    let header_text = String::from_utf8_lossy(&header_buf[..header_end]);
    let mut lines = header_text.split("\r\n");
    let req_line = lines.next().unwrap_or("");
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");

    let mut content_length: usize = 0;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(len) = v.trim().parse::<usize>() {
                    content_length = len;
                }
            }
        }
    }

    if method == "GET" && (target == "/" || target.starts_with("/?")) {
        send_response(
            &mut stream,
            "200 OK",
            "text/html; charset=utf-8",
            UPLOAD_HTML.as_bytes(),
        )?;
        return Ok(());
    }

    if method == "GET" && target.starts_with("/api/sync-status") {
        let msg = if let Ok(g) = bridge.lock() {
            if g.hardcover_token.as_deref().is_some_and(|t| !t.trim().is_empty()) {
                "Hardcover connected (auto-sync active)"
            } else {
                "Hardcover not connected"
            }
        } else {
            "Unavailable"
        };
        send_response(&mut stream, "200 OK", "text/plain; charset=utf-8", msg.as_bytes())?;
        return Ok(());
    }

    if method == "GET" && target.starts_with("/export/goodreads.csv") {
        let csv_bytes = bridge
            .lock()
            .map(|g| g.goodreads_csv.clone().into_bytes())
            .unwrap_or_default();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/csv; charset=utf-8\r\nContent-Disposition: attachment; filename=\"inkwell_goodreads_export.csv\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            csv_bytes.len()
        );
        stream.write_all(header.as_bytes())?;
        stream.write_all(&csv_bytes)?;
        stream.flush()?;
        return Ok(());
    }

    if method == "GET" && target.starts_with("/export/bookmarks.md") {
        let md_bytes = bridge
            .lock()
            .map(|g| g.bookmarks_markdown.clone().into_bytes())
            .unwrap_or_default();
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/markdown; charset=utf-8\r\nContent-Disposition: attachment; filename=\"inkwell-bookmarks.md\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            md_bytes.len()
        );
        stream.write_all(header.as_bytes())?;
        stream.write_all(&md_bytes)?;
        stream.flush()?;
        return Ok(());
    }

    if method == "GET" && target.starts_with("/api/ex-libris") {
        let name = bridge
            .lock()
            .map(|g| g.ex_libris_name.clone())
            .unwrap_or_default();
        send_response(&mut stream, "200 OK", "text/plain; charset=utf-8", name.as_bytes())?;
        return Ok(());
    }

    if method == "POST" && target.starts_with("/api/ex-libris") {
        let body = read_exact_body(&mut stream, &header_buf, header_end + 4, content_length.min(512))?;
        let raw = String::from_utf8_lossy(&body);
        let cleaned: String = raw
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(48)
            .collect();
        let final_name = if cleaned.is_empty() {
            "INKWELL EDITION".to_string()
        } else {
            cleaned
        };
        if let Ok(mut g) = bridge.lock() {
            g.ex_libris_name = final_name.clone();
            g.ex_libris_updated = true;
        }
        let reply = format!("Bookplate updated: {final_name}");
        send_response(&mut stream, "200 OK", "text/plain; charset=utf-8", reply.as_bytes())?;
        return Ok(());
    }

    if method == "POST" && target.starts_with("/api/hardcover-token") {
        let body = read_exact_body(&mut stream, &header_buf, header_end + 4, content_length.min(4096))?;
        let token = String::from_utf8_lossy(&body).trim().to_string();
        if let Ok(mut g) = bridge.lock() {
            g.hardcover_token = if token.is_empty() { None } else { Some(token.clone()) };
            g.token_updated = true;
            g.fetch_ratings_requested = !token.is_empty();
        }
        let reply = if token.is_empty() {
            "Hardcover token cleared."
        } else {
            "Token saved! Fetching community ratings on Kindle in background..."
        };
        send_response(&mut stream, "200 OK", "text/plain; charset=utf-8", reply.as_bytes())?;
        return Ok(());
    }

    if method == "POST" && target.starts_with("/upload") {
        if content_length == 0 {
            send_response(&mut stream, "400 Bad Request", "text/plain", b"Empty upload")?;
            return Ok(());
        }
        if content_length > MAX_UPLOAD_BYTES {
            send_response(&mut stream, "413 Payload Too Large", "text/plain", b"File too large")?;
            return Ok(());
        }

        let raw_name = extract_query_param(target, "name").unwrap_or_else(|| "upload.epub".to_string());
        let decoded_name = percent_decode(&raw_name);
        let safe_name = sanitize_epub_filename(&decoded_name);

        let body = read_exact_body(&mut stream, &header_buf, header_end + 4, content_length)?;
        if body.len() != content_length {
            send_response(&mut stream, "400 Bad Request", "text/plain", b"Incomplete upload")?;
            return Ok(());
        }

        std::fs::create_dir_all(library_dir)?;
        let final_path = library_dir.join(&safe_name);
        let tmp_path = library_dir.join(format!(".{safe_name}.tmp"));
        std::fs::write(&tmp_path, &body)?;
        std::fs::rename(&tmp_path, &final_path)?;

        info!("Saved uploaded EPUB ({} bytes) to {}", body.len(), final_path.display());
        send_response(&mut stream, "200 OK", "text/plain; charset=utf-8", b"OK")?;
        return Ok(());
    }

    send_response(&mut stream, "404 Not Found", "text/plain", b"Not Found")?;
    Ok(())
}

fn read_exact_body(
    stream: &mut TcpStream,
    header_buf: &[u8],
    body_start: usize,
    content_length: usize,
) -> Result<Vec<u8>> {
    let mut body = Vec::with_capacity(content_length);
    if body_start < header_buf.len() {
        let take = (header_buf.len() - body_start).min(content_length);
        body.extend_from_slice(&header_buf[body_start..body_start + take]);
    }
    let mut buf = [0u8; 16384];
    while body.len() < content_length {
        let rem = content_length - body.len();
        let to_read = rem.min(buf.len());
        let n = stream.read(&mut buf[..to_read])?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
    }
    Ok(body)
}

fn send_response(stream: &mut TcpStream, status: &str, content_type: &str, body: &[u8]) -> Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn extract_query_param(target: &str, key: &str) -> Option<String> {
    let (_, query) = target.split_once('?')?;
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(v.to_string());
            }
        }
    }
    None
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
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

fn sanitize_epub_filename(raw: &str) -> String {
    // Strip any directory components
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("upload.epub");
    let mut clean: String = base
        .chars()
        .filter(|&c| {
            !c.is_control()
                && !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        })
        .collect();
    clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() {
        clean = "upload".to_string();
    }
    if !clean.to_ascii_lowercase().ends_with(".epub") {
        clean.push_str(".epub");
    }
    clean
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_decode_and_sanitize_epub_name() {
        assert_eq!(percent_decode("My%20Book%20%281%29.epub"), "My Book (1).epub");
        assert_eq!(sanitize_epub_filename("../../evil/path.epub"), "path.epub");
        assert_eq!(sanitize_epub_filename("Dune"), "Dune.epub");
        assert_eq!(sanitize_epub_filename("..."), "upload.epub");
    }
}
