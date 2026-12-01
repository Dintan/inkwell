#!/bin/sh
# Install Inkwell Upstart auto-boot job (/etc/upstart/inkwell.conf) on Kindle.

INKWELL_DIR="/mnt/us/extensions/inkwell"
LOG_FILE="${INKWELL_DIR}/inkwell.log"
TARGET_CONF="/etc/upstart/inkwell.conf"

notify() {
    echo "[install_autoboot] $1" >> "${LOG_FILE}" 2>&1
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

SRC_CONF=""
if [ -f "/mnt/us/etc/upstart/inkwell.conf" ]; then
    SRC_CONF="/mnt/us/etc/upstart/inkwell.conf"
elif [ -f "${INKWELL_DIR}/etc/upstart/inkwell.conf" ]; then
    SRC_CONF="${INKWELL_DIR}/etc/upstart/inkwell.conf"
fi

if [ -n "${SRC_CONF}" ]; then
    cp "${SRC_CONF}" "${TARGET_CONF}" >> "${LOG_FILE}" 2>&1
else
    cat <<'EOF' > "${TARGET_CONF}"
description "Inkwell Native E-Ink Reader"
author "Inkwell Contributors"

start on started framework
stop on stopping framework or runlevel [06]

script
    TRIES=0
    while [ ! -d /mnt/us/extensions/inkwell ] && [ "${TRIES}" -lt 10 ]; do
        sleep 1
        TRIES=$((TRIES + 1))
    done

    if [ -f /mnt/us/NO_INKWELL ]; then
        exit 0
    fi

    INKWELL_DIR="/mnt/us/extensions/inkwell"
    INKWELL_BIN="${INKWELL_DIR}/bin/inkwell"
    LOG_FILE="${INKWELL_DIR}/inkwell.log"

    if [ ! -x "${INKWELL_BIN}" ]; then
        exit 0
    fi

    if command -v stop >/dev/null 2>&1; then
        stop framework >/dev/null 2>&1 || true
    fi
    sleep 1

    export RUST_LOG="${RUST_LOG:-info}"
    export HOME="${INKWELL_DIR}"

    "${INKWELL_BIN}" >> "${LOG_FILE}" 2>&1
    EXIT_CODE=$?

    if command -v start >/dev/null 2>&1; then
        start framework >/dev/null 2>&1 || true
    fi

    exit "${EXIT_CODE}"
end script
EOF
fi

chmod 644 "${TARGET_CONF}" >> "${LOG_FILE}" 2>&1 || true
sync

if command -v mntroot >/dev/null 2>&1; then
    mntroot ro >> "${LOG_FILE}" 2>&1 || true
fi

notify "Inkwell Auto-Boot ENABLED (touch /mnt/us/NO_INKWELL to bypass)"
exit 0
