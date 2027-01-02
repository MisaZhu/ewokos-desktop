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

# Stage sources in build/ so $UNKERNEL_DIR stays clean:
# 1. Skip redundant host-to-GPU diff scans + double-memcpy merge_read on pure
#    TRANSFER_DST readback staging buffers.
# 2. Tag GPU-written buffer dirty ranges with submit sequence numbers so
#    waiting on frame N's fence only reads back buffers written by <= N,
#    allowing true 2-slot CPU/GPU/vsock pipelining without stalling on frame N+1.
cp "$ICD_SRC/kwvk.h" "$ICD_SRC/icd.c" "$ICD_SRC/link.c" "$ICD_SRC/wsi.c" "$WORK_DIR/"
python3 - "$WORK_DIR/kwvk.h" "$WORK_DIR/icd.c" <<'PY'
import sys
hpath, cpath = sys.argv[1], sys.argv[2]

hsrc = open(hpath, 'r', encoding='utf-8').read()
hsrc = hsrc.replace(
    "\tint fence_sync; /* KWVK_FENCE_SYNC=1: fences signal at their submit's reply */\n",
    "\tint fence_sync; /* KWVK_FENCE_SYNC=1: fences signal at their submit's reply */\n\tuint64_t submit_seq, done_seq;\n",
    1,
)
hsrc = hsrc.replace(
    "\tstruct kw_ranges dirty; /* what submitted work may have written: read back at the next wait (or map) */\n",
    "\tstruct kw_ranges dirty; /* what submitted work may have written: read back at the next wait (or map) */\n\tuint64_t dirty_seq;\n",
    1,
)
hsrc = hsrc.replace(
    "\tuint32_t polls; /* vkGetFenceStatus calls that found r pending */\n",
    "\tuint32_t polls; /* vkGetFenceStatus calls that found r pending */\n\tuint64_t submit_seq;\n",
    1,
)
open(hpath, 'w', encoding='utf-8').write(hsrc)

src = open(cpath, 'r', encoding='utf-8').read()
old1 = "static void send_diff_range(struct kw_device *d, struct kw_buffer *b, uint64_t lo, uint64_t hi)\n{"
new1 = old1 + "\n\tif (b->usage == VK_BUFFER_USAGE_TRANSFER_DST_BIT)\n\t\treturn;"
old2 = "merge_read(b->mem->shadow + at, b->mem->sent ? b->mem->sent + at : NULL, rep->bin, n2);"
new2 = "merge_read(b->mem->shadow + at, (b->mem->sent && b->usage != VK_BUFFER_USAGE_TRANSFER_DST_BIT) ? b->mem->sent + at : NULL, rep->bin, n2);"
old3 = "\t\t\tif (!b->dirty.n || !b->mem || !b->mem->shadow || (only ? b->mem != only : !b->mem->mapped))\n\t\t\t\tcontinue;"
new3 = (
    "\t\t\tif (!b->dirty.n || !b->mem || !b->mem->shadow || (only ? b->mem != only : !b->mem->mapped))\n\t\t\t\tcontinue;\n"
    "\t\t\tif (!only && b->dirty_seq > __atomic_load_n(&d->done_seq, __ATOMIC_ACQUIRE))\n\t\t\t\tcontinue;"
)
old4 = "\t\t__atomic_store_n(&f->signaled, 1, __ATOMIC_RELEASE);\n\t\treturn 1;"
new4 = (
    "\t\tuint64_t fseq = f->submit_seq;\n"
    "\t\tuint64_t cur = __atomic_load_n(&d->done_seq, __ATOMIC_RELAXED);\n"
    "\t\twhile (fseq > cur && !__atomic_compare_exchange_n(&d->done_seq, &cur, fseq, 0, __ATOMIC_RELEASE, __ATOMIC_RELAXED))\n"
    "\t\t\t;\n"
    "\t\t__atomic_store_n(&f->signaled, 1, __ATOMIC_RELEASE);\n\t\treturn 1;"
)
old5 = """\t\t\tfor (size_t w = 0; w < cb->nwritten; w++)
\t\t\t\tfor (int q = 0; q < cb->written[w].r.n; q++)
\t\t\t\t\tkw_ranges_add(&cb->written[w].buf->dirty, cb->written[w].r.lo[q], cb->written[w].r.hi[q]);
\t\t}
\tJS(&j, "]}");
\tuint32_t fast = 0;
\tint writes_mapped = 0; /* the GPU may write host-visible memory (the lists hold no device-only buffer) */
\tfor (uint32_t i = 0; i < n && !writes_mapped; i++)
\t\tfor (uint32_t k = 0; k < si[i].commandBufferCount; k++)
\t\t\twrites_mapped |= CB(si[i].pCommandBuffers[k])->nwritten > 0;
\tif (f && (d->fence_sync || writes_mapped)) {
\t\tf->signaled = 0;
\t\tf->polls = 0;
\t\tf->r = link_send(d->link, &j, NULL, 0, 1);
\t} else if (f) {"""
new5 = """\t\t}
\tJS(&j, "]}");
\tuint32_t fast = 0;
\tint writes_mapped = 0; /* the GPU may write host-visible memory (the lists hold no device-only buffer) */
\tfor (uint32_t i = 0; i < n && !writes_mapped; i++)
\t\tfor (uint32_t k = 0; k < si[i].commandBufferCount; k++)
\t\t\twrites_mapped |= CB(si[i].pCommandBuffers[k])->nwritten > 0;
\tuint64_t wseq = (f && (d->fence_sync || writes_mapped)) ? ++d->submit_seq : 0;
\tfor (uint32_t i = 0; i < n; i++)
\t\tfor (uint32_t k = 0; k < si[i].commandBufferCount; k++) {
\t\t\tstruct kw_cmdbuf *cb = CB(si[i].pCommandBuffers[k]);
\t\t\tfor (size_t w = 0; w < cb->nwritten; w++) {
\t\t\t\tcb->written[w].buf->dirty_seq = wseq;
\t\t\t\tfor (int q = 0; q < cb->written[w].r.n; q++)
\t\t\t\t\tkw_ranges_add(&cb->written[w].buf->dirty, cb->written[w].r.lo[q], cb->written[w].r.hi[q]);
\t\t\t}
\t\t}
\tif (f && (d->fence_sync || writes_mapped)) {
\t\tf->signaled = 0;
\t\tf->polls = 0;
\t\tf->submit_seq = wseq;
\t\tf->r = link_send(d->link, &j, NULL, 0, 1);
\t} else if (f) {
\t\tf->submit_seq = 0;"""
old6 = "\tif (lost || d->link->dead)\n\t\treturn VK_ERROR_DEVICE_LOST;\n\tkw_readback(d, NULL);"
new6 = "\tif (lost || d->link->dead)\n\t\treturn VK_ERROR_DEVICE_LOST;\n\t__atomic_store_n(&d->done_seq, d->submit_seq, __ATOMIC_RELEASE);\n\tkw_readback(d, NULL);"

for label, old, new in [("1", old1, new1), ("2", old2, new2), ("3", old3, new3), ("4", old4, new4), ("5", old5, new5), ("6", old6, new6)]:
    assert old in src, f"kwvk patch {label} anchor not found"
    src = src.replace(old, new, 1)
open(cpath, 'w', encoding='utf-8').write(src)
PY

"$ZIG" cc -target "$TARGET" -shared -fPIC -O2 -D_GNU_SOURCE -Wl,--strip-debug \
    -I"$WORK_DIR" -I"$VK_INC" \
    "$WORK_DIR/icd.c" "$WORK_DIR/link.c" "$WORK_DIR/wsi.c" \
    -lpthread -lm -o "$OUT_DIR/libvulkan_kw.so"

echo "[build-unkernel-vk-musl] built $OUT_DIR/libvulkan.so.1 and $OUT_DIR/libvulkan_kw.so"
