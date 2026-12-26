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
        syscall2(SYS_MEM_UNMAP, (ewokos_addr_t)_fbinfo.pointer,
                 (ewokos_addr_t)_fbinfo.size_max);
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
