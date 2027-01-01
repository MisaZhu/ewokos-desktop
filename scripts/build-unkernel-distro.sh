#!/usr/bin/env bash
# Build a bootable Unkernel Linux distro image (`ewokos.ext4`, labelled `kwroot`)
# combining Unkernel's Alpine 3.24 base userland with the complete ewokos-desktop
# static ARM64 stack (/drivers/deskd, /sbin/deskhold, /bin/nsh, /bin/ewok, /apps/*,
# /etc/desk/*, /usr/system/*).
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
# Unkernel checkout (default: next to this repo). Set WEBOS_DIR to also link the
# image into a WebOS checkout; nothing outside this repo is written otherwise.
UNKERNEL_DIR="${UNKERNEL_DIR:-$ROOT_DIR/../unkernel}"
WEBOS_DIR="${WEBOS_DIR:-}"
DEPLOY_DIR="$ROOT_DIR/build/deploy/linux-unkernel"
OVERLAY_DIR="$DEPLOY_DIR/rootfs_overlay"
BASE_TAR="$DEPLOY_DIR/alpine-base.tar"
STAGE_DIR="$DEPLOY_DIR/unkernel_stage"
OUT_IMG="$DEPLOY_DIR/ewokos.ext4"

MKE2FS="${MKE2FS:-$(command -v mke2fs 2>/dev/null || echo /opt/homebrew/opt/e2fsprogs/sbin/mke2fs)}"
E2FSCK="${E2FSCK:-$(command -v e2fsck 2>/dev/null || echo /opt/homebrew/opt/e2fsprogs/sbin/e2fsck)}"
DEBUGFS="${DEBUGFS:-$(command -v debugfs 2>/dev/null || echo /opt/homebrew/opt/e2fsprogs/sbin/debugfs)}"

if [ ! -x "$MKE2FS" ]; then
    echo "error: mke2fs not found (install e2fsprogs)" >&2
    exit 1
fi

if [ ! -d "$OVERLAY_DIR/drivers" ] || [ ! -x "$OVERLAY_DIR/bin/nsh" ]; then
    echo "[build-unkernel-distro] staging linux-rootfs first..."
    make -C "$ROOT_DIR" BOARD=linux-unkernel SOKOL_GPU="${SOKOL_GPU:-0}" linux-rootfs
fi

VK_MUSL_DIR="$ROOT_DIR/build/linux/aarch64/vk"
if [ "${SOKOL_GPU:-0}" = "1" ]; then
    "$ROOT_DIR/scripts/build-unkernel-vk-musl.sh"
fi

mkdir -p "$DEPLOY_DIR"

# 1. Extract Unkernel's Alpine 3.24 base rootfs once (cached in $BASE_TAR).
NODE_JSPI_FLAGS=""
if ! node -e 'process.exit(typeof WebAssembly.Suspending === "function" ? 0 : 1)' 2>/dev/null; then
    NODE_JSPI_FLAGS="--experimental-wasm-jspi"
fi
if [ ! -s "$BASE_TAR" ]; then
    if [ ! -f "$UNKERNEL_DIR/guest/tools/vm-run.ts" ]; then
        echo "error: Unkernel checkout not found at $UNKERNEL_DIR (set UNKERNEL_DIR)" >&2
        exit 1
    fi
    echo "[build-unkernel-distro] extracting Alpine base rootfs from $UNKERNEL_DIR/web/kernel/release/alpine.erofs..."
    node $NODE_JSPI_FLAGS "$UNKERNEL_DIR/guest/tools/vm-run.ts" \
        "$UNKERNEL_DIR/web/kernel/release/unkernel.wasm" \
        "$UNKERNEL_DIR/web/kernel/release/alpine.erofs" \
        --timeout 120 \
        --get "/tmp/alpine-base.tar=$BASE_TAR" \
        'tar -cf /tmp/alpine-base.tar -C /run/kw-lower/kw/distro .'
fi

# 2. Merge Alpine base + ewokos-desktop overlay.
rm -rf "$STAGE_DIR"
mkdir -p "$STAGE_DIR"
tar -xf "$BASE_TAR" -C "$STAGE_DIR" --no-same-owner 2>/dev/null || tar -xf "$BASE_TAR" -C "$STAGE_DIR"

# Preserve Alpine base directories, overlay ewokos-desktop files on top.
cp -R "$OVERLAY_DIR/." "$STAGE_DIR/"
chmod 755 "$STAGE_DIR/drivers/deskd" "$STAGE_DIR/sbin/deskhold" \
          "$STAGE_DIR/sbin/desk-init" "$STAGE_DIR/sbin/desk-autostart" \
          "$STAGE_DIR/bin/ewok" "$STAGE_DIR/bin/nsh" \
          "$STAGE_DIR/bin/desk-3d" "$STAGE_DIR/bin/desk-sokol3d" \
          "$STAGE_DIR/bin/desk-audio" "$STAGE_DIR/bin/desk-video" "$STAGE_DIR/bin/taskmgr" "$STAGE_DIR/bin/sokol3d-demo"
chmod 644 "$STAGE_DIR/etc/profile.d/ewok-desk.sh"

# Install musl Vulkan loader shim + kwvk ICD when built (SOKOL_GPU=1) so
# desk-sokol3d-gpu can talk to Unkernel's WebGPU vsock:2:1018 renderer.
# Place libvulkan_kw.so in /usr/lib (not /usr/lib/kw) because Unkernel's
# /kw/layer overlay shadows /usr/lib/kw/libvulkan_kw.so with a glibc build.
if [ -f "$VK_MUSL_DIR/libvulkan.so.1" ]; then
    mkdir -p "$STAGE_DIR/usr/lib"
    cp "$VK_MUSL_DIR/libvulkan.so.1" "$STAGE_DIR/usr/lib/libvulkan.so.1"
    ln -sf libvulkan.so.1 "$STAGE_DIR/usr/lib/libvulkan.so"
    chmod 755 "$STAGE_DIR/usr/lib/libvulkan.so.1"
    if [ -f "$VK_MUSL_DIR/libvulkan_kw.so" ]; then
        cp "$VK_MUSL_DIR/libvulkan_kw.so" "$STAGE_DIR/usr/lib/libvulkan_kw.so"
        chmod 755 "$STAGE_DIR/usr/lib/libvulkan_kw.so"
    fi
fi

# 3. Unkernel distro metadata & init integration.
mkdir -p "$STAGE_DIR/usr/lib" "$STAGE_DIR/etc"
printf 'ewokos\n' > "$STAGE_DIR/usr/lib/kw-distro"

# Compute deterministic content hash for /usr/lib/kw-image.
sha256() { if command -v sha256sum >/dev/null 2>&1; then sha256sum "$@"; else shasum -a 256 "$@"; fi; }
IMG_HASH="$(cd "$STAGE_DIR" && find drivers sbin/desk* bin apps etc/desk usr/system -type f -print | LC_ALL=C sort |
    while IFS= read -r p; do sha256 "$p"; done | sha256 | cut -c1-16)"
printf 'ewokos-1.3-%s\n' "$IMG_HASH" > "$STAGE_DIR/usr/lib/kw-image"

cat > "$STAGE_DIR/etc/os-release" <<'EOF'
NAME="EwokOS Desktop"
ID=ewokos
ID_LIKE=alpine
VERSION_ID=1.3
PRETTY_NAME="EwokOS Desktop 1.3 (Unkernel Linux)"
HOME_URL="https://github.com/MisaZhu/EwokOS"
EOF

cat > "$STAGE_DIR/etc/inittab" <<'EOF'
::sysinit:/usr/lib/kw/rc
::sysinit:/usr/lib/kw/welcome
::sysinit:/usr/lib/kw/net
::sysinit:/etc/kw-binfmt.sh
::once:/sbin/desk-autostart
hvc0::respawn:/usr/bin/kwbox tty login
::respawn:/usr/bin/kwbox tty serve
::ctrlaltdel:/sbin/reboot
::shutdown:/usr/lib/kw/shutdown
EOF

# Ensure doas.d permissions remain strict if present.
if [ -f "$STAGE_DIR/etc/doas.d/kw-user.conf" ]; then
    chmod 400 "$STAGE_DIR/etc/doas.d/kw-user.conf"
fi

# 4. Pack read-only ext4 image labelled `kwroot` (zero journal, zero reserved blocks).
USAGE_KB="$(du -sk "$STAGE_DIR" | awk '{print $1}')"
# Add ~18% headroom for ext4 inodes/metadata, rounded up to 1 MiB.
IMG_MB=$(( (USAGE_KB * 118 / 100 + 1023) / 1024 + 4 ))
rm -f "$OUT_IMG"
"$MKE2FS" -q -t ext4 -L kwroot -O ^has_journal -m 0 -b 4096 -d "$STAGE_DIR" "$OUT_IMG" "${IMG_MB}M"

# Staging runs unprivileged, so every inode carries the build user's uid/gid:
# hand the whole tree back to root, then restore setuid/strict modes for doas.
if [ ! -x "$DEBUGFS" ]; then
    echo "error: debugfs not found (install e2fsprogs)" >&2
    exit 1
fi
{
    (cd "$STAGE_DIR" && find . -print) | while IFS= read -r p; do
        p="/${p#./}"; [ "$p" = "/." ] && p="/"
        printf 'set_inode_field "%s" uid 0\nset_inode_field "%s" gid 0\n' "$p" "$p"
    done
    if [ -f "$STAGE_DIR/usr/bin/doas" ]; then
        printf 'set_inode_field /usr/bin/doas mode 0104755\n'
        [ ! -f "$STAGE_DIR/etc/doas.conf" ] || printf 'set_inode_field /etc/doas.conf mode 0100644\n'
        [ ! -f "$STAGE_DIR/etc/doas.d/kw-user.conf" ] || printf 'set_inode_field /etc/doas.d/kw-user.conf mode 0100400\n'
    fi
} | "$DEBUGFS" -w -f - "$OUT_IMG" >/dev/null 2>&1

if [ -x "$E2FSCK" ]; then
    "$E2FSCK" -fn "$OUT_IMG" >/dev/null
fi

echo "[build-unkernel-distro] built $OUT_IMG ($(du -h "$OUT_IMG" | cut -f1), image=ewokos-1.3-${IMG_HASH})"

# 5. Optionally link into WebOS assets/unkernel/ewokos.ext4.
if [ -n "$WEBOS_DIR" ] && [ -d "$WEBOS_DIR/assets/unkernel" ]; then
    ln -sf "$OUT_IMG" "$WEBOS_DIR/assets/unkernel/ewokos.ext4"
    echo "[build-unkernel-distro] linked $WEBOS_DIR/assets/unkernel/ewokos.ext4 -> $OUT_IMG"
fi
