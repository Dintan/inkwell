# Deploying Inkwell on Kindle (WinterBreak + KUAL)

This directory contains the KUAL extension scaffolding to run **Inkwell** natively on jailbroken ARMv7 Kindle devices (Paperwhite 3/4/5, Oasis, Basic, Scribe) with direct `/dev/fb0` e-ink framebuffer and sysfs frontlight control.

## Prerequisites

1. A jailbroken Kindle (e.g. via **WinterBreak** or **LanguageBreak**) with **KUAL** (Kindle Unified Application Launcher) and **MRPI** installed.
2. Rust toolchain with the ARMv7 Linux hard-float target:
   ```sh
   rustup target add armv7-unknown-linux-gnueabihf
   ```
3. An ARMv7 cross-linker (`arm-linux-gnueabihf-gcc`), already configured in `.cargo/config.toml`:
   - **Linux (Debian/Ubuntu)**: `sudo apt install gcc-arm-linux-gnueabihf`
   - **Windows (WSL2 / Docker / cross)**: install `cross` (`cargo install cross`) or build inside WSL2 with `gcc-arm-linux-gnueabihf`.

## Cross-Compiling Inkwell for Kindle

From the workspace root:

```sh
cargo build --release --target armv7-unknown-linux-gnueabihf -p inkwell-app
```

(Or with `cross`: `cross build --release --target armv7-unknown-linux-gnueabihf -p inkwell-app`.)

The compiled binary will be at:
`target/armv7-unknown-linux-gnueabihf/release/inkwell`

## Installing on Kindle via USB

1. Connect your Kindle to your computer over USB.
2. Copy the `deploy/kindle/extensions/inkwell` folder to the Kindle's USB root under `/extensions/inkwell` (which appears as `/mnt/us/extensions/inkwell` on the device).
3. Copy the compiled `inkwell` ARMv7 binary into:
   `/extensions/inkwell/bin/inkwell`
4. Ensure `start_inkwell.sh` and `inkwell` use LF line endings and executable permissions (`chmod +x` if copying via SSH/USBNet; FAT32 `/mnt/us` mounts executable on Kindle).
5. Safely eject your Kindle, open **KUAL**, and select **Inkwell → Start Inkwell**.

## Notes

- `start_inkwell.sh` cleanly stops the Kindle `framework` service before launching Inkwell and registers a `trap` handler to automatically restore `framework` when Inkwell exits.
- Logs are written to `/mnt/us/extensions/inkwell/inkwell.log`.
