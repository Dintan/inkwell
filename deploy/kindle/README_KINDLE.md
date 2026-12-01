# Deploying Inkwell on Kindle (WinterBreak + KUAL + Upstart Auto-Boot)

This directory contains the KUAL extension and Upstart auto-boot scaffolding to run **Inkwell** natively on jailbroken ARMv7 Kindle devices (Paperwhite 3/4/5, Oasis, Basic, Scribe) with direct `/dev/fb0` e-ink framebuffer, `evdev` touchscreen input, and sysfs frontlight/warmth control.

## Prerequisites

1. A jailbroken Kindle (e.g. via **WinterBreak** or **LanguageBreak**) with **KUAL** (Kindle Unified Application Launcher) installed.
2. On your Windows (or macOS/Linux) build machine:
   - Rust target for static ARMv7 musl:
     ```powershell
     rustup target add armv7-unknown-linux-musleabihf
     ```
   - `cargo-zigbuild` and Zig (provides the complete ARMv7 musl cross-linker with zero Docker/WSL setup):
     ```powershell
     cargo install cargo-zigbuild
     winget install zig.zig
     ```

## 1-Command Cross-Compile from Windows

From the workspace root (`C:\Users\aster\Documents\antigravity\inkwell`):

```powershell
cargo zigbuild --release --target armv7-unknown-linux-musleabihf -p inkwell-app
```

Because `winit` and `softbuffer` are gated off on Linux, this produces a **fully static, self-contained ARMv7 musl ELF binary** with zero X11/Wayland/glibc version dependencies at:

```text
target/armv7-unknown-linux-musleabihf/release/inkwell
```

## Installing on Kindle via USB

1. Connect your Kindle to your computer over USB.
2. Copy `deploy/kindle/extensions/inkwell` to the Kindle USB root at `/extensions/inkwell` (mounted as `/mnt/us/extensions/inkwell` on the device).
3. Copy `deploy/kindle/etc/upstart/inkwell.conf` to `/etc/upstart/inkwell.conf` on the USB root (i.e. `/mnt/us/etc/upstart/inkwell.conf` on the device) — optional, as `install_autoboot.sh` also embeds a fallback copy.
4. Copy the compiled static binary to:
   `/extensions/inkwell/bin/inkwell`
5. Place your `.epub` books in `/inkwell_books` (mounted as `/mnt/us/inkwell_books`) and any custom `.ttf`/`.otf` reading fonts in `/fonts` (mounted as `/mnt/us/fonts`).
6. Safely eject your Kindle, open **KUAL**, and select **Inkwell → Launch Inkwell**.

## Default Kindle Paths

When running on Linux/Kindle without explicit CLI flags, Inkwell automatically uses:

- **Library (`--library`)**: `/mnt/us/inkwell_books`
- **Fonts (`--fonts`)**: `/mnt/us/fonts`
- **Persistent State (`--state`)**: `/mnt/us/extensions/inkwell/state.json` (saves typography/frontlight settings, per-book chapter/page progress, and last opened book)
- **Logs**: `/mnt/us/extensions/inkwell/inkwell.log`

## Auto-Boot on Startup (Upstart) & USB Escape Hatch

To boot directly into Inkwell whenever your Kindle restarts:

1. Open **KUAL → Inkwell → Enable Auto-Boot on Startup**.
   - This runs `install_autoboot.sh`, which installs `/etc/upstart/inkwell.conf` on the rootfs (`mntroot rw` → install → `mntroot ro`).
2. To disable auto-boot later, select **KUAL → Inkwell → Disable Auto-Boot** (`uninstall_autoboot.sh`).
3. **Foolproof USB Escape Hatch**: If you ever want to bypass Inkwell and boot into the stock Kindle UI without uninstalling, connect the Kindle via USB (or via SSH) and create an empty file named `NO_INKWELL` at the root of the USB drive (`/mnt/us/NO_INKWELL`). Rebooting will skip Inkwell and launch the stock Kindle framework.
