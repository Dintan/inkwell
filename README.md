# Inkwell

**A native, fine-press Rust e-ink EPUB reader built directly for Linux Kindles.**

Inkwell replaces the stock Java/WebKit/X11 Kindle stack with a single static **ARMv7 Cortex-A53 + NEON** binary (~10.8 MB) that talks directly to `/dev/fb0`, the MediaTek `hwtcon` e-ink controller, Linux `evdev` multitouch, and sysfs power/frontlight interfaces.

---

## Highlights

### Fine-Press Typesetting (`inkwell-typeset`)
- **Knuth-Plass Optimal Paragraph Breaking** with TeX hyphenation (`EN` / `ES` / `DE`).
- **Hermann Zapf `hz`-Program Micro-Expansion:** Subtly scales glyph horizontal widths (`±2.0%`) on tight/loose justified lines so inter-word spacing stays remarkably uniform.
- **2D Page Aesthetics:** Consecutive-hyphen ladder penalties, last-line runt elimination, vertical space-river avoidance, **optical margin alignment** (hanging punctuation & hyphens), and **widows/orphans + keep-with-next heading** control.
- **300-PPI Carta Perceptual Font Pipeline:** Unhinted smooth outlines (`swash`), CIE L\* perceptual gamma + size-dependent stem darkening (`bold_level` 0–5), OpenType `kern` / `liga` / `clig` / `smcp` via `rustybuzz`, Variable Font `opsz` & `GRAD` dark-mode irradiation compensation, per-chapter `ShapeSession` face & word caching, and a bounded 16K-entry `GlyphCache`.
- **Printed-Book Details:** Bottom-of-page footnotes under a hairline rule (≤ 260 chars) + tappable popup cards for longer notes, `<sup>`/`<sub>` baseline shifting, `<u>`/`<s>` strokes, `2px` blockquote accent bars, fine-press `smcp` chapter openings, and automatic **2-column hardcover spreads** in Landscape mode.

### Native Kindle Linux Performance & Hardware (`inkwell-hal`, `inkwell-core`)
- **Direct MediaTek `hwtcon` Waveforms:** `REAGL` / `GL16` flash-free text turns, `PartialGc16` dirty-rect overlay updates, periodic `FullGc16` anti-ghosting refreshes, and hardware `MXCFB_WAIT_FOR_UPDATE_COMPLETE` synchronization.
- **Dual-Core Speculative Engine:** Core 1 background worker thread pre-rasterizes pages `N+1` and `N-1` into ready-to-blit `GrayBuffer`s after `/dev/fb0` flushes.
- **Instant Boot & Book Open:** Persistent `library_index.json` metadata cache (`mtime` + `size`) + Linux `inotify` live directory watcher (`< 100ms` 700+ book load) and lazy per-chapter EPUB parsing (`EpubBook::open_lazy`).
- **Real Hardware Sleep & Power:** Disables Amazon `powerd` screensaver hijack (`preventScreenSaver=1`), supports physical Power button + magnetic Hall cover (`SW_LID`), locks touch while asleep, enters real Linux `mem` suspend (`/sys/power/state`) with a gallery-mastered book cover (smart aspect-fit + 3×3 unsharp mask + Carta print tone curve + 64×64 blue-noise halftoning), and includes a 10-minute idle auto-sleep timer.
- **Live Hardware Controls:** Sysfs frontlight (`sgm3756`), real battery % & charging bolt (`bd71827_bat`), WiFi / Airplane Mode toggle (`lipc`), auto-timezone clock (IP-geolocation sync on WiFi + `/etc/localtime` fallback), `cpufreq` burst during repagination, and 2-finger pinch-to-zoom font sizing.

### Modern Paper E-Ink UI (`inkwell-ui`, `inkwell-app`)
- **64×64 Blue-Noise Halftoning** + adaptive contrast LUT and a 48-entry pre-decoded cover bitmap cache.
- **Dual-Weight Kerned `UiFont`:** Auto-paired Bold + Regular UI faces with TrueType `kern` kerning, cap-height vertical centering, and an 8K UI glyph cache.
- **Library Shelf:** `2×2` / `3×2` / `4×3` Grid (unified `40px` Swiss outer margins) and `6` / `8` / `10`-row List view with an A–Z quick-jump rail, searchable Authors & Series pickers, `Reading` filter, sort cycling, live clock & battery header, and Kindle-style Last-Read quick-resume cover pill.
- **Reader Ergonomics:** Inline `Title · Author` tap-carousel header, dog-ear bookmarks + TOC `Chapters | Bookmarks` tabs, in-book full-text search, tap-to-zoom full-screen map/illustration viewer (with 2× zoom & pan), tappable reading-time-left footer, Fictionary lookup cards, and separate Shelf vs. Book (`Typography | Display`) settings sheets.
- **Built-in Wireless Transfer (`upload_server.rs`):** Toggle **Upload** in Shelf Settings to launch a zero-dependency local HTTP drag-and-drop server (`http://<kindle-ip>:8080`) that writes `.epub` files straight into your library for `inotify` to pick up live.

---

## Architecture

```text
crates/
├── inkwell-core      # GrayBuffer, Rect, RefreshMode, InputEvent, ReaderSettings,
│                     # 64x64 blue-noise halftoning, rounded invert mask, 90° CW rotation
├── inkwell-epub      # Lazy EPUB 2/3 ZIP parser, CSS inheritance, XHTML semantic blocks,
│                     # Dark Mode color stripping, @font-face, footnotes, full-text search
├── inkwell-typeset   # FontStore, ShapeSession + rustybuzz OpenType, Knuth-Plass + hz-program,
│                     # 2D river/ladder/runt, optical margins, 2-col landscape, swash GlyphCache
├── inkwell-ui        # 16-shade Paper UI kit: Shelf, Reader HUD, Settings, TOC/Bookmarks,
│                     # Filter Sheet, Keyboard, Fictionary/Footnote cards, exact hit_rect bounds
├── inkwell-hal       # Kindle Linux /dev/fb0 + hwtcon + evdev + sysfs + lipc + inotify + mem suspend,
│                     # Gallery sleep cover & zoomed image renderer, Windows winit/softbuffer simulator
└── inkwell-app       # State machine, library_index.json, Core 1 pre-rasterizer, overlay snapshots,
                      # CLI headless --render-png renderer, and :8080 WiFi EPUB upload server
```

---

## Building

### Cross-Compile for Kindle (ARMv7 Cortex-A53 + NEON)
Requires Rust (`armv7-unknown-linux-musleabihf` target) and `cargo-zigbuild` (with Zig installed).

On Windows (PowerShell):
```powershell
.\build_kindle.ps1
```

This compiles the optimized static musl binary with `-C target-cpu=cortex-a53 -C target-feature=+neon` and copies it to:
```text
deploy/kindle/extensions/inkwell/bin/inkwell
```

### Desktop Simulator & Headless PNG Rendering
```bash
# Interactive desktop e-ink simulator
cargo run -p inkwell-app -- --library /path/to/epubs --fonts /path/to/fonts

# Headless 1072x1448 grayscale PNG render (useful for visual regression testing)
cargo run -p inkwell-app -- --book /path/to/book.epub --fonts /path/to/fonts --chapter 2 --page 0 --render-png out.png
```

---

## Deploying to a Jailbroken Kindle

1. Copy `deploy/kindle/extensions/inkwell/bin/inkwell` to `/mnt/us/extensions/inkwell/bin/inkwell`.
2. Place `.epub` files in `/mnt/us/inkwell_books/` and `.ttf`/`.otf` fonts in `/mnt/us/fonts/`.
3. **Auto-Boot (optional):** Install [deploy/kindle/etc/upstart/inkwell.conf](deploy/kindle/etc/upstart/inkwell.conf) to `/etc/upstart/inkwell.conf`. It stages the binary to `/var/tmp/inkwell` (bypassing `/mnt/us` `noexec`), stops Amazon's `framework` so Inkwell owns `/dev/fb0` exclusively, and launches Inkwell automatically.
4. **Safety Escape Hatch:** Create an empty file named `NO_INKWELL` at the root of the Kindle USB drive (`/mnt/us/NO_INKWELL`) to skip auto-boot and boot straight into stock Kindle OS.

---

## License

MIT
