#!/usr/bin/env bash
# Cross-compile the musl ARM64 Vulkan ICD (libvulkan_kw.so) and lightweight
# loader shim (libvulkan.so.1) for Unkernel's WebGPU vsock:2:1018 backend.
#
# Never modifies $UNKERNEL_DIR; sources are staged in build/linux/aarch64/vk-src/.
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
UNKERNEL_DIR="${UNKERNEL_DIR:-$ROOT_DIR/../unkernel}"
OUT_DIR="${OUT_DIR:-$ROOT_DIR/build/linux/aarch64/vk}"
WORK_DIR="$ROOT_DIR/build/linux/aarch64/vk-src"
CACHE_DIR="$ROOT_DIR/build/deploy/linux-unkernel"
ZIG="${ZIG:-zig}"
TARGET="${LINUX_ZIG_TARGET:-aarch64-linux-musl}"

mkdir -p "$OUT_DIR" "$WORK_DIR" "$CACHE_DIR"

# 1. Always build the minimal musl Vulkan loader shim (zero external headers).
"$ZIG" cc -target "$TARGET" -shared -fPIC -O2 -Wall -Wextra -Wl,--strip-debug \
    -Wl,-soname,libvulkan.so.1 \
    "$ROOT_DIR/boards/linux-unkernel/vk/vk_loader_shim.c" \
    -o "$OUT_DIR/libvulkan.so.1"

cat > "$OUT_DIR/kw_icd.json" <<'EOF'
{
  "file_format_version": "1.0.0",
  "ICD": {
    "library_path": "/usr/lib/kw/libvulkan_kw.so",
    "api_version": "1.1.0"
  }
}
EOF

# 2. Build the pure-musl kwvk ICD from $UNKERNEL_DIR/vk/icd (if present).
ICD_SRC="$UNKERNEL_DIR/vk/icd"
if [ ! -f "$ICD_SRC/icd.c" ] || [ ! -f "$ICD_SRC/link.c" ] || [ ! -f "$ICD_SRC/wsi.c" ]; then
    echo "[build-unkernel-vk-musl] warning: $ICD_SRC not found; built loader shim only" >&2
    exit 0
fi

# Locate Vulkan headers (env override, system, or cached Vulkan-Headers 1.4.309).
VK_INC="${VULKAN_HEADERS_DIR:-}"
if [ -z "$VK_INC" ]; then
    for cand in \
        "$CACHE_DIR/vulkan-headers/include" \
        /opt/homebrew/include \
        /usr/local/include \
        /usr/include; do
        if [ -f "$cand/vulkan/vulkan_core.h" ]; then
            VK_INC="$cand"
            break
        fi
    done
fi

if [ -z "$VK_INC" ]; then
    VK_VER="1.4.309"
    VK_TGZ="$CACHE_DIR/vulkan-headers-${VK_VER}.tar.gz"
    if [ ! -s "$VK_TGZ" ]; then
        echo "[build-unkernel-vk-musl] fetching Khronos Vulkan-Headers v${VK_VER}..."
        curl -fsSL "https://github.com/KhronosGroup/Vulkan-Headers/archive/refs/tags/v${VK_VER}.tar.gz" -o "$VK_TGZ"
    fi
    rm -rf "$CACHE_DIR/vulkan-headers"
    mkdir -p "$CACHE_DIR/vulkan-headers"
    tar -xzf "$VK_TGZ" -C "$CACHE_DIR/vulkan-headers" --strip-components=1
    VK_INC="$CACHE_DIR/vulkan-headers/include"
fi

# Stage sources in build/ so $UNKERNEL_DIR stays clean, and skip redundant
# host-to-GPU diff scans + double-memcpy merge_read on pure TRANSFER_DST
# readback staging buffers (cuts per-frame flush/readback overhead on wgpu-hal).
cp "$ICD_SRC/kwvk.h" "$ICD_SRC/icd.c" "$ICD_SRC/link.c" "$ICD_SRC/wsi.c" "$WORK_DIR/"
python3 - "$WORK_DIR/icd.c" <<'PY'
import sys
path = sys.argv[1]
src = open(path, 'r', encoding='utf-8').read()
old1 = "static void send_diff_range(struct kw_device *d, struct kw_buffer *b, uint64_t lo, uint64_t hi)\n{"
new1 = old1 + "\n\tif (b->usage == VK_BUFFER_USAGE_TRANSFER_DST_BIT)\n\t\treturn;"
old2 = "merge_read(b->mem->shadow + at, b->mem->sent ? b->mem->sent + at : NULL, rep->bin, n2);"
new2 = "merge_read(b->mem->shadow + at, (b->mem->sent && b->usage != VK_BUFFER_USAGE_TRANSFER_DST_BIT) ? b->mem->sent + at : NULL, rep->bin, n2);"
if old1 in src and "b->usage == VK_BUFFER_USAGE_TRANSFER_DST_BIT" not in src:
    src = src.replace(old1, new1, 1)
if old2 in src:
    src = src.replace(old2, new2, 1)
open(path, 'w', encoding='utf-8').write(src)
PY

"$ZIG" cc -target "$TARGET" -shared -fPIC -O2 -D_GNU_SOURCE -Wl,--strip-debug \
    -I"$WORK_DIR" -I"$VK_INC" \
    "$WORK_DIR/icd.c" "$WORK_DIR/link.c" "$WORK_DIR/wsi.c" \
    -lpthread -lm -o "$OUT_DIR/libvulkan_kw.so"

echo "[build-unkernel-vk-musl] built $OUT_DIR/libvulkan.so.1 and $OUT_DIR/libvulkan_kw.so"
