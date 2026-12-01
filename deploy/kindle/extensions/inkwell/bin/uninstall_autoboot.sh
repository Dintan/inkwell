#!/bin/sh
# Uninstall Inkwell Upstart auto-boot job (/etc/upstart/inkwell.conf) on Kindle.

INKWELL_DIR="/mnt/us/extensions/inkwell"
LOG_FILE="${INKWELL_DIR}/inkwell.log"
TARGET_CONF="/etc/upstart/inkwell.conf"

notify() {
    echo "[uninstall_autoboot] $1" >> "${LOG_FILE}" 2>&1
    if command -v eips >/dev/null 2>&1; then
        eips 2 38 "$1" >/dev/null 2>&1 || true
    fi
}

if command -v mntroot >/dev/null 2>&1; then
    mntroot rw >> "${LOG_FILE}" 2>&1 || {
        notify "ERROR: Failed to remount rootfs rw"
        exit 1
    }
fi

rm -f "${TARGET_CONF}" >> "${LOG_FILE}" 2>&1 || true
sync

if command -v mntroot >/dev/null 2>&1; then
    mntroot ro >> "${LOG_FILE}" 2>&1 || true
fi

notify "Inkwell Auto-Boot DISABLED"
exit 0
