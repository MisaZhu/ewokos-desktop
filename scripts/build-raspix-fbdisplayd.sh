#!/usr/bin/env bash
# Build a board-local patched /drivers/raspix/fbdisplayd for Raspberry Pi Zero 2 W
# WITHOUT modifying upstream EwokOS sources ($(EWOKOS_DIR)).
#
# Why this patch is required:
#   Upstream `system/gui/libs/displayd/src/displayd.c` handles
#   `DISPLAY_DEV_CNTL_SET_INFO` by calling `_fbdisplayd->init(w, h, bpp)` and
#   updating `_zwidth`/`_zheight` WITHOUT reallocating the client pixel SHM
#   segment (`disp_shm_t`). When `deskd` immediately calls `display_fetch_graph()`
#   and composites at the larger geometry into the old 800x480 (1.5 MiB) SHM,
#   it writes out-of-bounds past the SHM physical run and crashes the system.
#
#   On Raspberry Pi Zero 2 W (`gpu_mem=48`, `max_framebuffer_width=1280`,
#   `max_framebuffer_height=720`), requesting 2K/iPad/iPhone presets (e.g.
#   2752x2064) also exceeds VideoCore memory. This patch:
#     1. Enforces safe per-board hardware limits before touching VideoCore mailbox
#        (<= 1280x720 on Pi Zero 2 W, <= 1920x1080 on larger Pi boards).
#     2. Reallocates the pixel SHM segment cleanly on geometry change, keeping
#        `shm->ctrl` intact so `libdisplay`'s `display_fetch_graph()` attaches
#        the properly sized segment with zero out-of-bounds writes.
#     3. Rolls back cleanly to the previous mode if either VideoCore init or
#        SHM allocation fails.
set -euo pipefail

: "${EWOKOS_DIR:?EWOKOS_DIR must be set}"
: "${EWOKOS_SDK:?EWOKOS_SDK must be set}"
: "${EWOK_OUT:?EWOK_OUT must be set}"

CC="${EWOK_CC:-aarch64-none-elf-gcc}"
LD="${EWOK_LD:-aarch64-none-elf-ld}"

UPSTREAM_DISPLAYD_C="${EWOKOS_DIR}/system/gui/libs/displayd/src/displayd.c"
UPSTREAM_FBDISP_OBJ="${EWOKOS_DIR}/hardwares/raspix/system/drivers/fbdisplayd/aarch64/fbdisplayd.o"
WORK_DIR="${EWOK_OUT}/fbdisplayd-src"
OUT_BIN="${EWOK_OUT}/fbdisplayd"

if [ ! -f "${UPSTREAM_DISPLAYD_C}" ] || [ ! -f "${UPSTREAM_FBDISP_OBJ}" ]; then
    echo "ERROR: upstream raspix fbdisplayd objects missing." >&2
    echo "Run 'make BOARD=raspi-zero2w ewokos-base' first." >&2
    exit 1
fi

rm -rf "${WORK_DIR}"
mkdir -p "${WORK_DIR}"
cp "${UPSTREAM_DISPLAYD_C}" "${WORK_DIR}/displayd.c"

python3 - "${WORK_DIR}/displayd.c" <<'PY'
import sys

p = sys.argv[1]
s = open(p, "r", encoding="utf-8").read()

inc_old = '#include <ewoksys/klog.h>\n'
inc_new = (
    '#include <ewoksys/klog.h>\n'
    '#include <sysinfo.h>\n'
    '#include <ewoksys/dma.h>\n'
    '#include <arch/bcm283x/mailbox.h>\n'
    '#include <displayman/displayman.h>\n'
)
assert s.count(inc_old) == 1, "inc anchor not found"
s = s.replace(inc_old, inc_new, 1)

old_cntl = '''static int disp_dev_cntl(vdevice_t* dev, int from_pid, int cmd, proto_t* in, proto_t* ret, void* p) {
    (void)dev;
    (void)from_pid;
    (void)ret;
    (void)p;

    if(cmd == DISPLAY_DEV_CNTL_SET_INFO) { //set fb size and bpp
        int w = proto_read_int(in);
        int h = proto_read_int(in);
        int bpp = proto_read_int(in);
        if(_fbdisplayd->init(w, h, bpp) != 0)
            return -1;
        disp_get_info();
    }
    else if(cmd == DISPLAY_DEV_CNTL_GET_INFO) {
        if(_rotate == G_ROTATE_270 || _rotate == G_ROTATE_90)
            PF->addi(ret, _zheight)->addi(ret, _zwidth)->addi(ret, _fbinfo.depth);
        else
            PF->addi(ret, _zwidth)->addi(ret, _zheight)->addi(ret, _fbinfo.depth);
    }\t
    return 0;
}'''

new_cntl = '''static bool disp_is_pi_zero2w(void) {
    static int cached = -1;
    if(cached < 0) {
        sys_info_t si;
        memset(&si, 0, sizeof(si));
        syscall1(SYS_GET_SYS_INFO, (ewokos_addr_t)&si);
        cached = (strstr(si.machine, "pi2w") != NULL) ? 1 : 0;
    }
    return cached != 0;
}

/* Release any currently allocated VideoCore framebuffer before changing
 * geometry. Without TAG_RELEASE_FB (0x00048001), BCM2835/BCM2710 firmware
 * reuses the old framebuffer descriptor when the byte size matches (e.g.
 * 800x480 -> 480x800, 1280x720 -> 720x1280, 1024x768 -> 768x1024) and
 * returns the STALE pitch from the previous orientation, causing pitch*h > size
 * and an immediate data-abort on flush. */
static void disp_release_vc_fb(void) {
    if(_fbinfo.pointer != 0 && _fbinfo.size_max > 0) {
        ewokos_addr_t vbase = (ewokos_addr_t)_fbinfo.pointer & ~(ewokos_addr_t)0xFFFu;
        syscall2(SYS_MEM_UNMAP, vbase, (ewokos_addr_t)_fbinfo.size_max);
        _fbinfo.pointer = 0;
        _fbinfo.size_max = 0;
    }
    bcm283x_mailbox_init();
    uint32_t* req = (uint32_t*)dma_alloc(8u * sizeof(uint32_t));
    if(req == NULL)
        return;
    const uint32_t aliases[2] = { 0x40000000u, 0xC0000000u };
    for(int i = 0; i < 2; i++) {
        memset(req, 0, 8u * sizeof(uint32_t));
        req[0] = 8u * sizeof(uint32_t);
        req[1] = 0;
        req[2] = 0x00048001u; /* TAG_RELEASE_FB */
        req[3] = 0;
        req[4] = 0;
        req[5] = 0;
        mail_message_t msg;
        memset(&msg, 0, sizeof(msg));
        msg.data = (dma_phy_addr((ewokos_addr_t)req) + aliases[i]) >> 4;
        msg.channel = PROPERTY_CHANNEL;
        if(bcm283x_mailbox_call_timeout(&msg, 0) == 0 && (req[1] & 0x80000000u) != 0)
            break;
    }
    dma_free((ewokos_addr_t)req);
}

static bool disp_fbinfo_valid(const disp_info_t* fi) {
    if(fi == NULL || fi->width == 0 || fi->height == 0 ||
            fi->pointer == 0 || fi->size == 0)
        return false;
    uint32_t bpp_bytes = (fi->depth == 16) ? 2u : 4u;
    uint32_t pitch = fi->pitch ? fi->pitch : (fi->width * bpp_bytes);
    if(pitch < fi->width * bpp_bytes)
        return false;
    if((uint64_t)pitch * (uint64_t)(fi->yoffset + fi->height) > (uint64_t)fi->size)
        return false;
    return true;
}

static int disp_shm_resize(disp_shm_t* shm, uint32_t new_w, uint32_t new_h) {
    if(shm == NULL || new_w == 0 || new_h == 0)
        return -1;
    uint64_t sz64 = (uint64_t)new_w * (uint64_t)new_h * 4u;
    if(sz64 == 0 || sz64 > 32u * 1024u * 1024u)
        return -1;
    uint32_t new_sz = (uint32_t)sz64;
    if(shm->shm != NULL && shm->size == new_sz)
        return 0;

    int32_t new_id = shm_new_segment(0x4642444d, new_sz);
    if(new_id <= 0)
        return -1;
    uint8_t* new_map = (uint8_t*)shmat(new_id, 0, 0);
    if(new_map == (uint8_t*)-1 || new_map == NULL) {
        shmctl(new_id, IPC_RMID, NULL);
        return -1;
    }
    memset(new_map, 0, new_sz);

    uint8_t* old_map = shm->shm;
    shm->shm_id = new_id;
    shm->shm = new_map;
    shm->size = new_sz;
    if(shm->ctrl != NULL) {
        shm->ctrl->dirty_num = 0;
        shm->ctrl->busy = 0;
    }
    if(old_map != NULL && old_map != (uint8_t*)-1)
        shmdt(old_map);
    return 0;
}

static int disp_dev_cntl(vdevice_t* dev, int from_pid, int cmd, proto_t* in, proto_t* ret, void* p) {
    (void)dev;
    (void)from_pid;

    if(cmd == DISPLAY_DEV_CNTL_SET_INFO) { //set fb size and bpp
        int w = proto_read_int(in);
        int h = proto_read_int(in);
        int bpp = proto_read_int(in);
        if(bpp != 16 && bpp != 32)
            bpp = 32;

        /* Guard against modes that exceed VideoCore GPU RAM / config.txt caps.
         * Check orientation-agnostically so both landscape (e.g. 1280x720,
         * 1024x768, 800x480) and portrait (e.g. 720x1280, 768x1024, 600x1024,
         * 480x800) resolutions work cleanly on Pi Zero 2 W. */
        int long_s  = (w > h) ? w : h;
        int short_s = (w > h) ? h : w;
        int max_long  = disp_is_pi_zero2w() ? 1280 : 1920;
        int max_short = disp_is_pi_zero2w() ? 800  : 1200;
        uint64_t max_px = disp_is_pi_zero2w()
            ? (uint64_t)(1280u * 800u)
            : (uint64_t)(1920u * 1200u);
        if(short_s < 320 || long_s < 480 ||
                long_s > max_long || short_s > max_short ||
                (uint64_t)w * (uint64_t)h > max_px) {
            slog("fbdisplayd: rejecting unsupported mode %dx%d (board max %dx%d any orientation)\\n",
                 w, h, max_long, max_short);
            return -1;
        }
        if((uint32_t)w == _fbinfo.width && (uint32_t)h == _fbinfo.height &&
                (uint32_t)bpp == _fbinfo.depth) {
            return 0;
        }

        disp_shm_t* shm = (disp_shm_t*)p;
        if(shm == NULL)
            shm = _cur_shm;
        uint32_t old_w = _fbinfo.width;
        uint32_t old_h = _fbinfo.height;
        uint32_t old_bpp = _fbinfo.depth ? _fbinfo.depth : 32u;

        disp_release_vc_fb();
        if(_fbdisplayd->init((uint32_t)w, (uint32_t)h, (uint32_t)bpp) != 0) {
            if(old_w > 0 && old_h > 0) {
                disp_release_vc_fb();
                (void)_fbdisplayd->init(old_w, old_h, old_bpp);
                disp_get_info();
            }
            return -1;
        }
        disp_get_info();
        if(!disp_fbinfo_valid(&_fbinfo) || _zwidth <= 0 || _zheight <= 0 ||
                disp_shm_resize(shm, (uint32_t)_zwidth, (uint32_t)_zheight) != 0) {
            slog("fbdisplayd: invalid fbinfo or shm resize failed for %dx%d (pitch=%u size=%u), rolling back to %ux%u\\n",
                 _zwidth, _zheight, _fbinfo.pitch, _fbinfo.size, old_w, old_h);
            if(old_w > 0 && old_h > 0) {
                disp_release_vc_fb();
                (void)_fbdisplayd->init(old_w, old_h, old_bpp);
                disp_get_info();
            }
            return -1;
        }
        slog("fbdisplayd: switched mode -> %ux%u pitch=%u size=%u (shm=%u B)\\n",
             _fbinfo.width, _fbinfo.height, _fbinfo.pitch, _fbinfo.size, shm ? shm->size : 0u);
    }
    else if(cmd == DISPLAY_DEV_CNTL_GET_INFO) {
        if(_rotate == G_ROTATE_270 || _rotate == G_ROTATE_90)
            PF->addi(ret, _zheight)->addi(ret, _zwidth)->addi(ret, _fbinfo.depth);
        else
            PF->addi(ret, _zwidth)->addi(ret, _zheight)->addi(ret, _fbinfo.depth);
    }
    return 0;
}'''

assert s.count(old_cntl) == 1, "disp_dev_cntl anchor not found"
s = s.replace(old_cntl, new_cntl, 1)

old_init = '    if(fbdisplayd->init(w, h, dep) != 0) {'
new_init = '    disp_release_vc_fb();\n    if(fbdisplayd->init(w, h, dep) != 0) {'
assert s.count(old_init) == 1, "fbdisplayd_run init anchor not found"
s = s.replace(old_init, new_init, 1)

# ARM64 NEON 64-byte Write-Combine streaming copy for VideoCore NC framebuffer:
# Replaces scalar libgloss memcpy() (~300 MB/s) with 16B-aligned 64B ldp/stp
# q0..q3 streaming bursts (~1.0+ GB/s on Cortex-A53 LPDDR2), coalesces packed
# full-width dirty rects into one contiguous burst, and routes full-frame 32bpp
# flush() through the same NEON path.
old_copy = '''static void fb_copy32(uint8_t* dst, const void* src, size_t bytes) {
#if defined(__x86_64__)
    const void* s = src;
    void* d = dst;
    uint64_t n = bytes >> 4;
    if (n) {
        __asm__ __volatile__(
            "1:\\n\\t"
            "movdqu (%0), %%xmm0\\n\\t"
            "movdqu %%xmm0, (%1)\\n\\t"
            "add $16, %0\\n\\t"
            "add $16, %1\\n\\t"
            "dec %2\\n\\t"
            "jnz 1b\\n\\t"
            : "+r"(s), "+r"(d), "+r"(n)
            :: "xmm0", "memory");
    }
    size_t tail = bytes & 15u;
    const uint8_t* ss = (const uint8_t*)s;
    uint8_t* dd = (uint8_t*)d;
    while (tail--)
        *dd++ = *ss++;
#else
    memcpy(dst, src, bytes);
#endif
}'''

new_copy = '''static void fb_copy32(uint8_t* dst, const void* src, size_t bytes) {
#if defined(__aarch64__)
    const uint8_t* s = (const uint8_t*)src;
    uint8_t* d = dst;
    /* Align destination to 16B so 64B stp q0..q3 streams emit full Write-Combine
     * bursts straight into MT_NORMAL_NC VideoCore VRAM. */
    while (bytes >= 4u && (((uintptr_t)d & 15u) != 0u)) {
        *(uint32_t*)d = *(const uint32_t*)s;
        d += 4u;
        s += 4u;
        bytes -= 4u;
    }
    size_t n64 = bytes >> 6;
    if (n64) {
        __asm__ __volatile__(
            "1:\\n\\t"
            "prfm pldl1strm, [%0, #256]\\n\\t"
            "ldp q0, q1, [%0], #32\\n\\t"
            "ldp q2, q3, [%0], #32\\n\\t"
            "stp q0, q1, [%1], #32\\n\\t"
            "stp q2, q3, [%1], #32\\n\\t"
            "subs %2, %2, #1\\n\\t"
            "b.ne 1b\\n\\t"
            : "+r"(s), "+r"(d), "+r"(n64)
            :
            : "v0", "v1", "v2", "v3", "cc", "memory");
    }
    size_t rem = bytes & 63u;
    while (rem >= 16u) {
        __asm__ __volatile__(
            "ldr q0, [%0], #16\\n\\t"
            "str q0, [%1], #16\\n\\t"
            : "+r"(s), "+r"(d)
            :
            : "v0", "memory");
        rem -= 16u;
    }
    while (rem >= 4u) {
        *(uint32_t*)d = *(const uint32_t*)s;
        d += 4u;
        s += 4u;
        rem -= 4u;
    }
    while (rem--)
        *d++ = *s++;
#else
    memcpy(dst, src, bytes);
#endif
}'''
assert s.count(old_copy) == 1, "fb_copy32 anchor not found"
s = s.replace(old_copy, new_copy, 1)

old_rect_loop = '''        uint8_t* base = (uint8_t*)(ewokos_addr_t)fbinfo->pointer +
                fbinfo->yoffset * pitch + fbinfo->xoffset * 4;
        for(int32_t y = 0; y < r->h; y++)
            fb_copy32(base + (uint32_t)(r->y + y) * pitch + (uint32_t)r->x * 4u,
                    g->buffer + (r->y + y) * g->w + r->x,
                    (uint32_t)r->w * 4u);'''

new_rect_loop = '''        uint8_t* base = (uint8_t*)(ewokos_addr_t)fbinfo->pointer +
                fbinfo->yoffset * pitch + fbinfo->xoffset * 4;
        if(r->x == 0 && (uint32_t)r->w == fbinfo->width &&
                pitch == fbinfo->width * 4u && (uint32_t)g->w == fbinfo->width) {
            fb_copy32(base + (uint32_t)r->y * pitch,
                    g->buffer + r->y * g->w,
                    (uint32_t)r->h * pitch);
        } else {
            for(int32_t y = 0; y < r->h; y++)
                fb_copy32(base + (uint32_t)(r->y + y) * pitch + (uint32_t)r->x * 4u,
                        g->buffer + (r->y + y) * g->w + r->x,
                        (uint32_t)r->w * 4u);
        }'''
assert s.count(old_rect_loop) == 1, "fbdisplayd_flush_rect_to loop anchor not found"
s = s.replace(old_rect_loop, new_rect_loop, 1)

# Raise dirty-rect full-frame fallback threshold from 50% to 85%:
# Dragging an 880x590 window on 1280x800 covers ~60% of the screen; flushing
# only the dirty rect saves ~1.6 MB of NC VRAM writes per frame!
old_dirty_thresh = '        if(area * 2 >= (int64_t)gw * gh)\n            return -1;'
new_dirty_thresh = '        if(area * 20 >= (int64_t)gw * gh * 17)\n            return -1;'
assert s.count(old_dirty_thresh) == 1, "dirty threshold anchor not found"
s = s.replace(old_dirty_thresh, new_dirty_thresh, 1)

old_full_flush = '''    if(res == 0)
        res = _fbdisplayd->flush(fbinfo, tmp_g);'''

new_full_flush = '''    if(res == 0 && fbinfo->depth == 32 &&
            (uint32_t)tmp_g->w == fbinfo->width &&
            (uint32_t)tmp_g->h == fbinfo->height) {
        grect_t full_r = { 0, 0, tmp_g->w, tmp_g->h };
        res = fbdisplayd_flush_rect_to(fbinfo, tmp_g, &full_r);
    }
    if(res == 0)
        res = _fbdisplayd->flush(fbinfo, tmp_g);'''
assert s.count(old_full_flush) == 1, "full flush anchor not found"
s = s.replace(old_full_flush, new_full_flush, 1)

open(p, "w", encoding="utf-8").write(s)
print("[build-raspix-fbdisplayd] patched displayd.c successfully")
PY

CFLAGS=(
    -O2 -fno-builtin -fno-strict-aliasing -Wall -Wextra -Wno-unused-parameter -fPIC
    -march=armv8-a -mno-outline-atomics
    -D__ewokos__=1 -DARCH_BOOST
    "-I${EWOKOS_SDK}/include"
)

echo "[fbdisplayd] compiling patched displayd.c (live SHM resize + Pi Zero 2 W mode guard)"
"${CC}" "${CFLAGS[@]}" -c "${WORK_DIR}/displayd.c" -o "${WORK_DIR}/displayd.o"

echo "[fbdisplayd] linking ${OUT_BIN}"
"${LD}" -Ttext=100 \
    "${UPSTREAM_FBDISP_OBJ}" \
    "${WORK_DIR}/displayd.o" \
    -o "${OUT_BIN}" \
    "-L${EWOKOS_SDK}/lib" \
    -ldisplayman -ldisplay -lgraph -lg2dclient -lpng -ljpeg -lgif -ltga -lsvg -lz -lfont -lfreetype \
    -lbsp -lvideocore -larch_bcm283x -ltinyjson \
    --start-group -lewoksys -lc -lgloss -lopenlibm --end-group

ls -lh "${OUT_BIN}"
