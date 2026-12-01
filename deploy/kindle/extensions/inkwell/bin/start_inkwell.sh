#!/bin/sh
# KUAL launcher for Inkwell native e-ink reader on Kindle (ARMv7)

INKWELL_DIR="/mnt/us/extensions/inkwell"
INKWELL_BIN="${INKWELL_DIR}/bin/inkwell"
LOG_FILE="${INKWELL_DIR}/inkwell.log"
BOOKS_DIR="/mnt/us/inkwell_books"
FONTS_DIR="/mnt/us/fonts"
STATE_FILE="${INKWELL_DIR}/state.json"

STOP_FRAMEWORK=1
if [ "$1" = "--no-stop-framework" ]; then
    STOP_FRAMEWORK=0
    shift
fi

if [ ! -x "${INKWELL_BIN}" ]; then
    echo "Inkwell binary not found or not executable: ${INKWELL_BIN}" >> "${LOG_FILE}" 2>&1
    exit 1
fi

FRAMEWORK_STOPPED=0

restore_framework() {
    if [ "${FRAMEWORK_STOPPED}" -eq 1 ]; then
        if command -v start >/dev/null 2>&1; then
            start framework >/dev/null 2>&1 || true
        elif command -v lipc-set-prop >/dev/null 2>&1; then
            lipc-set-prop com.lab126.appmgrd start app://com.lab126.booklet.home >/dev/null 2>&1 || true
        fi
        FRAMEWORK_STOPPED=0
    fi
}

trap restore_framework EXIT INT TERM

# Pause Kindle framework so Inkwell owns /dev/fb0 and touch input cleanly.
if [ "${STOP_FRAMEWORK}" -eq 1 ]; then
    if command -v stop >/dev/null 2>&1; then
        stop framework >/dev/null 2>&1 && FRAMEWORK_STOPPED=1
    elif command -v lipc-set-prop >/dev/null 2>&1; then
        lipc-set-prop com.lab126.appmgrd stop app://com.lab126.booklet.home >/dev/null 2>&1 && FRAMEWORK_STOPPED=1
    fi
    sleep 1
fi

export RUST_LOG="${RUST_LOG:-info}"
export HOME="${INKWELL_DIR}"

"${INKWELL_BIN}" --library "${BOOKS_DIR}" --fonts "${FONTS_DIR}" --state "${STATE_FILE}" "$@" >> "${LOG_FILE}" 2>&1
EXIT_CODE=$?

restore_framework
exit "${EXIT_CODE}"
