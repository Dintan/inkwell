#!/bin/sh
# Name: Inkwell Reader
# Author: Inkwell
# DontUseFBInk

INKWELL_DIR="/mnt/us/extensions/inkwell"
SRC_BIN="$INKWELL_DIR/bin/inkwell"
RUN_BIN="/var/tmp/inkwell"
LOG="$INKWELL_DIR/inkwell.log"

mkdir -p "$INKWELL_DIR" /mnt/us/inkwell_books 2>/dev/null || true
echo "=== Inkwell launch $(date) ===" >> "$LOG"
sync

if [ ! -f "$SRC_BIN" ]; then
    echo "ERROR: Binary not found at $SRC_BIN" >> "$LOG"
    sync
    exit 1
fi

# Modern Kindles mount /mnt/us with noexec; copy to /var/tmp (exec-enabled) before running
cp -f "$SRC_BIN" "$RUN_BIN" >> "$LOG" 2>&1
chmod 755 "$RUN_BIN" >> "$LOG" 2>&1

# Detach so stopping framework doesn't trigger Kindle's "Application Error" dialog
(
    sleep 1
    stop framework >> "$LOG" 2>&1 || /etc/init.d/framework stop >> "$LOG" 2>&1 || true
    sleep 1
    export RUST_LOG=info
    "$RUN_BIN" \
        --library /mnt/us/inkwell_books \
        --fonts /mnt/us/fonts \
        --state "$INKWELL_DIR/state.json" \
        >> "$LOG" 2>&1
    RC=$?
    echo "=== Inkwell exited rc=$RC ===" >> "$LOG"
    start framework >> "$LOG" 2>&1 || /etc/init.d/framework start >> "$LOG" 2>&1 || true
) </dev/null >/dev/null 2>&1 &

exit 0
