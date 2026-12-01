#!/bin/sh
# Name: Inkwell Reader
# Author: Inkwell
# Icon:
# DontUseFBInk

INKWELL_DIR="/mnt/us/extensions/inkwell"
BIN="$INKWELL_DIR/bin/inkwell"

if [ ! -x "$BIN" ]; then
    chmod +x "$BIN" 2>/dev/null || true
fi

# Pause stock Kindle UI framework so there are no framebuffer refresh conflicts
stop framework 2>/dev/null || /etc/init.d/framework stop 2>/dev/null || true
trap 'start framework 2>/dev/null || /etc/init.d/framework start 2>/dev/null || true' EXIT INT TERM

"$BIN" \
    --library /mnt/us/inkwell_books \
    --fonts /mnt/us/fonts \
    --state "$INKWELL_DIR/state.json" \
    >> "$INKWELL_DIR/inkwell.log" 2>&1
