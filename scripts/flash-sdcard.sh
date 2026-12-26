#!/bin/sh
# Safely flash a bootable EwokOS Desktop SD-card .img to a removable TF/SD card
# on macOS or Linux.
#
# Usage:
#   sudo ./scripts/flash-sdcard.sh <image.img> /dev/diskN    (macOS)
#   sudo ./scripts/flash-sdcard.sh <image.img> /dev/sdX      (Linux)
set -eu

if [ "$#" -ne 2 ]; then
    echo "Usage: sudo $0 <sdcard.img> <disk-device>" >&2
    echo "Example (macOS): sudo $0 build/deploy/raspi-zero2w/desktop-raspi-zero2w-sdcard.img /dev/disk4" >&2
    echo "Example (Linux): sudo $0 build/deploy/raspi-zero2w/desktop-raspi-zero2w-sdcard.img /dev/sdb" >&2
    exit 1
fi

IMG="$1"
DEV="$2"

if [ ! -f "$IMG" ]; then
    echo "ERROR: image not found: $IMG" >&2
    exit 1
fi

# Hard safety guards: never touch system disks or partitions instead of whole disks
case "$DEV" in
    /dev/disk0|/dev/rdisk0|/dev/disk0s*|/dev/sda|/dev/nvme0n1)
        echo "ERROR: Refusing to write to primary/system disk: $DEV" >&2
        exit 1
        ;;
    /dev/disk*s*|/dev/rdisk*s*)
        echo "ERROR: Pass the whole disk (e.g. /dev/disk4), not a slice ($DEV)." >&2
        exit 1
        ;;
esac

if [ "$(id -u)" -ne 0 ]; then
    echo "ERROR: Root privileges required to write raw block device. Re-run with sudo." >&2
    exit 1
fi

OS="$(uname -s)"
RAW_DEV="$DEV"
if [ "$OS" = "Darwin" ]; then
    case "$DEV" in
        /dev/disk*) RAW_DEV="/dev/r${DEV#/dev/}" ;;
    esac
    if [ ! -e "$DEV" ]; then
        echo "ERROR: device not found: $DEV" >&2
        exit 1
    fi
    # Refuse internal disks on macOS
    if diskutil info "$DEV" 2>/dev/null | grep -qiE 'Device Location:[[:space:]]*Internal'; then
        echo "ERROR: Refusing to flash an internal macOS disk: $DEV" >&2
        exit 1
    fi
fi

IMG_MB="$(python3 -c "import os,sys; print(f'{os.path.getsize(sys.argv[1])/(1024*1024):.1f}')" "$IMG")"
echo "================================================================"
echo "  Image  : $IMG (${IMG_MB} MiB)"
echo "  Target : $DEV (raw: $RAW_DEV)"
echo "  WARNING: ALL DATA ON $DEV WILL BE PERMANENTLY OVERWRITTEN!"
echo "================================================================"
printf "Type 'yes' to continue: "
read -r ANS
if [ "$ANS" != "yes" ]; then
    echo "Aborted."
    exit 1
fi

if [ "$OS" = "Darwin" ]; then
    echo "[flash] Unmounting slices on $DEV..."
    # Avoid DiskArbitration deadlock on macOS (same pattern as upstream makesd.sh)
    diskutil unmountDisk force "$DEV" >/dev/null 2>&1 &
    UMPID=$!
    i=0
    while [ "$i" -lt 20 ]; do
        mount | grep -q "^${DEV}s" || break
        sleep 0.25
        i=$((i + 1))
    done
    kill "$UMPID" 2>/dev/null || true
    wait "$UMPID" 2>/dev/null || true
    for slice in "${DEV}"s*; do
        [ -e "$slice" ] && umount -f "$slice" 2>/dev/null || true
    done
    echo "[flash] Writing image to $RAW_DEV..."
    dd if="$IMG" of="$RAW_DEV" bs=4m status=progress
    sync
    echo "[flash] Done! Ejecting $DEV..."
    diskutil eject "$DEV" >/dev/null 2>&1 || true
else
    echo "[flash] Unmounting partitions on $DEV..."
    for part in "${DEV}"*; do
        [ "$part" != "$DEV" ] && umount "$part" 2>/dev/null || true
    done
    echo "[flash] Writing image to $DEV..."
    dd if="$IMG" of="$DEV" bs=4M status=progress conv=fsync
    sync
fi

echo "[flash] SD card is ready. Insert into Raspberry Pi Zero 2 W and power on!"
