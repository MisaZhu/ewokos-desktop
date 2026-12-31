/* backend_linux.c — Linux & portable POSIX backend for deskd.
 *
 * Implements drivers/deskd/backends/desk_backend.h for Linux (including
 * Unkernel browser Linux) and POSIX hosts (macOS/BSD in headless test mode):
 *   - Display: Linux /dev/fb0 (FBIOGET_FSCREENINFO / FBIOGET_VSCREENINFO /
 *              mmap / pixel-format conversion for XRGB8888, RGBA8888, RGB565),
 *              plus DESK_HEADLESS=1 offscreen framebuffer for host CI tests.
 *   - Input:   Linux /dev/input/event* (evdev hotplug + poll: keyboards with
 *              Linux KEY_* -> USB HID DESK_KEY_* mapping, relative mice &
 *              scroll wheels, absolute virtio/usb tablets, MT touchscreens).
 *   - IPC:     AF_UNIX SOCK_STREAM (/run/desk/desk.sock or $DESK_SOCKET) with
 *              SO_PEERCRED / LOCAL_PEERPID credentials, SCM_RIGHTS FD passing
 *              for memfd/shm buffers, and eventfd (Linux) / pipe (POSIX)
 *              per-client event ring wakeups.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include "../../desk_internal.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <unistd.h>

#if defined(__linux__)
#include <linux/fb.h>
#include <linux/input.h>
#include <sys/eventfd.h>
#endif

#if defined(__APPLE__)
#include <sys/ucred.h>
#endif

#if defined(MSG_NOSIGNAL)
#define DESK_SEND_FLAGS MSG_NOSIGNAL
#else
#define DESK_SEND_FLAGS 0
#endif

/* ---- Display backend (/dev/fb0 + headless offscreen) ---------------------- */

typedef struct {
    bool      headless;
    int       fb_fd;
    uint8_t*  fb_map;
    size_t    fb_map_len;
    uint32_t  fb_line_len;
    uint32_t  fb_bpp;
    uint32_t  r_off, g_off, b_off;
    bool      fb_is_xrgb8888;
    uint32_t* shadow;
    int32_t   w;
    int32_t   h;
} lx_disp_t;

static lx_disp_t g_lx_disp = { .fb_fd = -1 };
static volatile sig_atomic_t g_lx_running = 1;

static void lx_sig_handler(int sig) {
    (void)sig;
    g_lx_running = 0;
}

void desk_be_gpu_probe(bool* g2d_avail, bool* blit_ok,
        uint32_t* gpu_ver, uint32_t* gpu_clk, bool* pgl3d) {
    if (g2d_avail) *g2d_avail = false;
    if (blit_ok)   *blit_ok   = false;
    if (gpu_ver)   *gpu_ver   = 0u;
    if (gpu_clk)   *gpu_clk   = 0u;
    if (pgl3d)     *pgl3d     = false;
}

static void lx_fill_display_info(desk_be_display_info_t* out) {
    if (out == NULL) return;
    memset(out, 0, sizeof(*out));
    out->buffer        = g_lx_disp.shadow;
    out->w             = g_lx_disp.w;
    out->h             = g_lx_disp.h;
    out->stride_px     = g_lx_disp.w;
    out->shm_id        = -1;
    out->direct_cached = true;
}

static bool lx_alloc_shadow(int32_t w, int32_t h, desk_be_display_info_t* out) {
    if (w <= 0 || h <= 0) return false;
    size_t bytes = (size_t)w * (size_t)h * 4u;
    uint32_t* buf = (uint32_t*)calloc(1, bytes);
    if (buf == NULL) return false;
    free(g_lx_disp.shadow);
    g_lx_disp.shadow = buf;
    g_lx_disp.w = w;
    g_lx_disp.h = h;
    lx_fill_display_info(out);
    return true;
}

static bool lx_open_headless(desk_be_display_info_t* out) {
    int32_t w = 1280, h = 720;
    const char* ew = getenv("DESK_HEADLESS_W");
    const char* eh = getenv("DESK_HEADLESS_H");
    if (ew && atoi(ew) >= 320 && atoi(ew) <= 5120) w = atoi(ew);
    if (eh && atoi(eh) >= 240 && atoi(eh) <= 5120) h = atoi(eh);
    g_lx_disp.headless = true;
    g_lx_disp.fb_fd = -1;
    desk_os_log("deskd: headless offscreen display %dx%d\n", w, h);
    return lx_alloc_shadow(w, h, out);
}

#if defined(__linux__)
static bool lx_fb_map_current(desk_be_display_info_t* out) {
    struct fb_fix_screeninfo finfo;
    struct fb_var_screeninfo vinfo;
    memset(&finfo, 0, sizeof(finfo));
    memset(&vinfo, 0, sizeof(vinfo));
    if (ioctl(g_lx_disp.fb_fd, FBIOGET_FSCREENINFO, &finfo) != 0 ||
        ioctl(g_lx_disp.fb_fd, FBIOGET_VSCREENINFO, &vinfo) != 0)
        return false;

    int32_t w = (int32_t)vinfo.xres;
    int32_t h = (int32_t)vinfo.yres;
    if (w <= 0 || h <= 0) return false;

    uint32_t bpp = vinfo.bits_per_pixel;
    uint32_t line_len = finfo.line_length;
    if (line_len == 0u) line_len = (uint32_t)w * (bpp / 8u);
    size_t map_len = (size_t)finfo.smem_len;
    size_t min_len = (size_t)line_len * (size_t)h;
    if (map_len < min_len) map_len = min_len;

    if (g_lx_disp.fb_map != NULL && g_lx_disp.fb_map != MAP_FAILED) {
        munmap(g_lx_disp.fb_map, g_lx_disp.fb_map_len);
        g_lx_disp.fb_map = NULL;
        g_lx_disp.fb_map_len = 0;
    }

    void* m = mmap(NULL, map_len, PROT_READ | PROT_WRITE, MAP_SHARED, g_lx_disp.fb_fd, 0);
    if (m == MAP_FAILED) return false;

    g_lx_disp.fb_map      = (uint8_t*)m;
    g_lx_disp.fb_map_len  = map_len;
    g_lx_disp.fb_line_len = line_len;
    g_lx_disp.fb_bpp      = bpp;
    g_lx_disp.r_off       = vinfo.red.offset;
    g_lx_disp.g_off       = vinfo.green.offset;
    g_lx_disp.b_off       = vinfo.blue.offset;
    g_lx_disp.fb_is_xrgb8888 = (bpp == 32u && vinfo.red.offset == 16u &&
                                vinfo.green.offset == 8u && vinfo.blue.offset == 0u);

    desk_os_log("deskd: fbdev %dx%d %ubpp stride=%u rgb_off=(%u,%u,%u) native_xrgb=%d\n",
            w, h, bpp, line_len, g_lx_disp.r_off, g_lx_disp.g_off, g_lx_disp.b_off,
            g_lx_disp.fb_is_xrgb8888 ? 1 : 0);
    return lx_alloc_shadow(w, h, out);
}
#endif

bool desk_be_display_open(desk_be_display_info_t* out) {
    const char* hl = getenv("DESK_HEADLESS");
    if (hl != NULL && hl[0] != '\0' && strcmp(hl, "0") != 0)
        return lx_open_headless(out);

#if defined(__linux__)
    const char* fbdev = getenv("DESK_FBDEV");
    if (fbdev == NULL || fbdev[0] == '\0') fbdev = "/dev/fb0";
    for (int attempt = 0; attempt < 50; attempt++) {
        int fd = open(fbdev, O_RDWR | O_CLOEXEC);
        if (fd >= 0) {
            g_lx_disp.fb_fd = fd;
            g_lx_disp.headless = false;
            if (lx_fb_map_current(out))
                return true;
            close(fd);
            g_lx_disp.fb_fd = -1;
            break;
        }
        if (errno != ENOENT && errno != EAGAIN)
            break;
        desk_os_sleep_ms(50u);
    }
    const char* allow_hl = getenv("DESK_ALLOW_HEADLESS");
    if (allow_hl != NULL && strcmp(allow_hl, "0") != 0)
        return lx_open_headless(out);
    return false;
#else
    return lx_open_headless(out);
#endif
}

void desk_be_display_close(void) {
    if (g_lx_disp.fb_map != NULL && g_lx_disp.fb_map != MAP_FAILED) {
        munmap(g_lx_disp.fb_map, g_lx_disp.fb_map_len);
        g_lx_disp.fb_map = NULL;
        g_lx_disp.fb_map_len = 0;
    }
    if (g_lx_disp.fb_fd >= 0) {
        close(g_lx_disp.fb_fd);
        g_lx_disp.fb_fd = -1;
    }
    free(g_lx_disp.shadow);
    g_lx_disp.shadow = NULL;
}

bool desk_be_display_set_mode(int32_t w, int32_t h, desk_be_display_info_t* out) {
    lx_fill_display_info(out); /* early failures leave the current mode intact */
    if (g_lx_disp.headless)
        return lx_alloc_shadow(w, h, out);
#if defined(__linux__)
    if (g_lx_disp.fb_fd < 0) return false;
    struct fb_var_screeninfo vinfo;
    memset(&vinfo, 0, sizeof(vinfo));
    if (ioctl(g_lx_disp.fb_fd, FBIOGET_VSCREENINFO, &vinfo) != 0)
        return false;
    if ((int32_t)vinfo.xres == w && (int32_t)vinfo.yres == h)
        return lx_fb_map_current(out);
    /* Drivers like Unkernel's kwfb require zero active mmaps before set_par. */
    if (g_lx_disp.fb_map != NULL && g_lx_disp.fb_map != MAP_FAILED) {
        munmap(g_lx_disp.fb_map, g_lx_disp.fb_map_len);
        g_lx_disp.fb_map = NULL;
        g_lx_disp.fb_map_len = 0;
    }
    vinfo.xres = (uint32_t)w;
    vinfo.yres = (uint32_t)h;
    vinfo.xres_virtual = (uint32_t)w;
    vinfo.yres_virtual = (uint32_t)h;
    int rc = ioctl(g_lx_disp.fb_fd, FBIOPUT_VSCREENINFO, &vinfo);
    if (!lx_fb_map_current(out))
        return false;
    return rc == 0;
#else
    return lx_alloc_shadow(w, h, out);
#endif
}

bool desk_be_display_busy(void) {
    return false;
}

static void lx_blit_rect_to_fb(int32_t x0, int32_t y0, int32_t x1, int32_t y1) {
    if (g_lx_disp.headless || g_lx_disp.fb_map == NULL || g_lx_disp.shadow == NULL)
        return;
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 > g_lx_disp.w) x1 = g_lx_disp.w;
    if (y1 > g_lx_disp.h) y1 = g_lx_disp.h;
    if (x0 >= x1 || y0 >= y1) return;

    int32_t rw = x1 - x0;
    if (g_lx_disp.fb_is_xrgb8888) {
        size_t row_bytes = (size_t)rw * 4u;
        for (int32_t y = y0; y < y1; y++) {
            const uint32_t* src = g_lx_disp.shadow + (size_t)y * (size_t)g_lx_disp.w + (size_t)x0;
            uint8_t* dst = g_lx_disp.fb_map + (size_t)y * g_lx_disp.fb_line_len + (size_t)x0 * 4u;
            memcpy(dst, src, row_bytes);
        }
        return;
    }

    if (g_lx_disp.fb_bpp == 32u) {
        uint32_t ro = g_lx_disp.r_off, go = g_lx_disp.g_off, bo = g_lx_disp.b_off;
        for (int32_t y = y0; y < y1; y++) {
            const uint32_t* src = g_lx_disp.shadow + (size_t)y * (size_t)g_lx_disp.w + (size_t)x0;
            uint32_t* dst = (uint32_t*)(g_lx_disp.fb_map + (size_t)y * g_lx_disp.fb_line_len) + x0;
            for (int32_t i = 0; i < rw; i++) {
                uint32_t px = src[i];
                uint32_t r = (px >> 16) & 0xFFu;
                uint32_t g = (px >> 8)  & 0xFFu;
                uint32_t b = px & 0xFFu;
                dst[i] = (0xFFu << 24) | (r << ro) | (g << go) | (b << bo);
            }
        }
    } else if (g_lx_disp.fb_bpp == 16u) {
        for (int32_t y = y0; y < y1; y++) {
            const uint32_t* src = g_lx_disp.shadow + (size_t)y * (size_t)g_lx_disp.w + (size_t)x0;
            uint16_t* dst = (uint16_t*)(g_lx_disp.fb_map + (size_t)y * g_lx_disp.fb_line_len) + x0;
            for (int32_t i = 0; i < rw; i++) {
                uint32_t px = src[i];
                uint16_t r5 = (uint16_t)((px >> 19) & 0x1Fu);
                uint16_t g6 = (uint16_t)((px >> 10) & 0x3Fu);
                uint16_t b5 = (uint16_t)((px >> 3)  & 0x1Fu);
                dst[i] = (uint16_t)((r5 << 11) | (g6 << 5) | b5);
            }
        }
    }
}

int desk_be_display_flush(const desk_rect_t* rects, uint32_t nrects, bool flush_all) {
    if (g_lx_disp.headless || g_lx_disp.fb_map == NULL)
        return 0;
    if (flush_all || rects == NULL || nrects == 0u) {
        lx_blit_rect_to_fb(0, 0, g_lx_disp.w, g_lx_disp.h);
    } else {
        for (uint32_t i = 0; i < nrects; i++) {
            lx_blit_rect_to_fb(rects[i].x, rects[i].y,
                    rects[i].x + rects[i].w, rects[i].y + rects[i].h);
        }
    }
    return 0;
}

bool desk_be_g2d_shm_alloc(uint32_t bytes, int32_t* out_shm_id,
        uint32_t** out_px, uint64_t* out_phy) {
    (void)bytes; (void)out_shm_id; (void)out_px; (void)out_phy;
    return false;
}

void desk_be_g2d_shm_free(int32_t shm_id, void* ptr) {
    (void)shm_id; (void)ptr;
}

int desk_be_g2d_blit(int32_t dst_shm, uint32_t dst_w, uint32_t dst_h,
        int32_t src_shm, uint32_t src_w, uint32_t src_h,
        int32_t sx, int32_t sy, int32_t dx, int32_t dy,
        int32_t bw, int32_t bh, bool alpha) {
    (void)dst_shm; (void)dst_w; (void)dst_h;
    (void)src_shm; (void)src_w; (void)src_h;
    (void)sx; (void)sy; (void)dx; (void)dy; (void)bw; (void)bh; (void)alpha;
    return -2;
}

/* ---- Per-connection credentials, event wakeup & SCM_RIGHTS FD queue ------- */

void desk_be_conn_fill_cred(conn_t* c, int raw_pid) {
    c->main_pid = raw_pid > 0 ? raw_pid : (int)getpid();
    c->uid = (int32_t)getuid();
    c->uuid = (uint32_t)c->main_pid;

    if (c->fd >= 0) {
#if defined(__linux__) && defined(SO_PEERCRED)
        struct ucred uc;
        socklen_t len = sizeof(uc);
        if (getsockopt(c->fd, SOL_SOCKET, SO_PEERCRED, &uc, &len) == 0) {
            c->main_pid = (int)uc.pid;
            c->uid      = (int32_t)uc.uid;
            c->uuid     = (uint32_t)uc.pid;
        }
#elif defined(__APPLE__)
        uid_t euid = 0;
        gid_t egid = 0;
        if (getpeereid(c->fd, &euid, &egid) == 0)
            c->uid = (int32_t)euid;
#ifdef LOCAL_PEERPID
        pid_t ppid = 0;
        socklen_t plen = sizeof(ppid);
        if (getsockopt(c->fd, SOL_LOCAL, LOCAL_PEERPID, &ppid, &plen) == 0 && ppid > 0) {
            c->main_pid = (int)ppid;
            c->uuid     = (uint32_t)ppid;
        }
#endif
#endif
    }
    /* Headless host test mode: when the server itself runs unprivileged on a
     * developer machine and DESK_HEADLESS=1 + DESK_TEST_TRUST_SELF=1 are both
     * explicitly set, treat same-UID clients as privileged so CI can verify
     * CAPTURE_FRAME pixel readback without sudo. Never active for real /dev/fb0. */
    if (g_lx_disp.headless &&
        getenv("DESK_TEST_TRUST_SELF") != NULL &&
        c->uid == (int32_t)geteuid()) {
        c->uid = 0;
    }
}

bool desk_be_conn_wake_init(conn_t* c) {
    if (c == NULL) return false;
#if defined(__linux__)
    int efd = eventfd(0, EFD_NONBLOCK | EFD_CLOEXEC);
    if (efd < 0) return false;
    c->wake_fd    = efd;
    c->wake_wr_fd = efd;
    c->evt_node   = 1u;
    return true;
#else
    int pfd[2] = { -1, -1 };
    if (pipe(pfd) != 0) return false;
    for (int i = 0; i < 2; i++) {
        int fl = fcntl(pfd[i], F_GETFL, 0);
        if (fl >= 0) (void)fcntl(pfd[i], F_SETFL, fl | O_NONBLOCK);
        (void)fcntl(pfd[i], F_SETFD, FD_CLOEXEC);
    }
    c->wake_fd    = pfd[0];
    c->wake_wr_fd = pfd[1];
    c->evt_node   = 1u;
    return true;
#endif
}

void desk_be_conn_wake_signal(conn_t* c) {
    if (c == NULL || c->wake_wr_fd < 0) return;
    uint64_t one = 1u;
    ssize_t w = write(c->wake_wr_fd, &one, sizeof(one));
    (void)w;
}

void desk_be_conn_wake_destroy(conn_t* c) {
    if (c == NULL) return;
    if (c->wake_wr_fd >= 0 && c->wake_wr_fd != c->wake_fd)
        close(c->wake_wr_fd);
    if (c->wake_fd >= 0)
        close(c->wake_fd);
    c->wake_fd    = -1;
    c->wake_wr_fd = -1;
    c->evt_node   = 0u;
}

void desk_be_reply_attach_fd(conn_t* c, int fd) {
    if (c == NULL || fd < 0) return;
    if (c->reply_fd_count < DESK_TRANSPORT_MAX_FDS)
        c->reply_fds[c->reply_fd_count++] = fd;
}

/* ---- Linux evdev input backend (kbd + rel mouse + abs tablet + MT touch) -- */

#if defined(__linux__)

static uint32_t linux_key_to_hid(uint16_t code) {
    switch (code) {
    case KEY_A: return DESK_KEY_A; case KEY_B: return DESK_KEY_B;
    case KEY_C: return DESK_KEY_C; case KEY_D: return DESK_KEY_D;
    case KEY_E: return DESK_KEY_E; case KEY_F: return DESK_KEY_F;
    case KEY_G: return DESK_KEY_G; case KEY_H: return DESK_KEY_H;
    case KEY_I: return DESK_KEY_I; case KEY_J: return DESK_KEY_J;
    case KEY_K: return DESK_KEY_K; case KEY_L: return DESK_KEY_L;
    case KEY_M: return DESK_KEY_M; case KEY_N: return DESK_KEY_N;
    case KEY_O: return DESK_KEY_O; case KEY_P: return DESK_KEY_P;
    case KEY_Q: return DESK_KEY_Q; case KEY_R: return DESK_KEY_R;
    case KEY_S: return DESK_KEY_S; case KEY_T: return DESK_KEY_T;
    case KEY_U: return DESK_KEY_U; case KEY_V: return DESK_KEY_V;
    case KEY_W: return DESK_KEY_W; case KEY_X: return DESK_KEY_X;
    case KEY_Y: return DESK_KEY_Y; case KEY_Z: return DESK_KEY_Z;
    case KEY_1: return DESK_KEY_1; case KEY_2: return DESK_KEY_2;
    case KEY_3: return DESK_KEY_3; case KEY_4: return DESK_KEY_4;
    case KEY_5: return DESK_KEY_5; case KEY_6: return DESK_KEY_6;
    case KEY_7: return DESK_KEY_7; case KEY_8: return DESK_KEY_8;
    case KEY_9: return DESK_KEY_9; case KEY_0: return DESK_KEY_0;
    case KEY_ENTER:      return DESK_KEY_ENTER;
    case KEY_ESC:        return DESK_KEY_ESC;
    case KEY_BACKSPACE:  return DESK_KEY_BACKSPACE;
    case KEY_TAB:        return DESK_KEY_TAB;
    case KEY_SPACE:      return DESK_KEY_SPACE;
    case KEY_MINUS:      return DESK_KEY_MINUS;
    case KEY_EQUAL:      return DESK_KEY_EQUAL;
    case KEY_LEFTBRACE:  return DESK_KEY_LEFTBRACE;
    case KEY_RIGHTBRACE: return DESK_KEY_RIGHTBRACE;
    case KEY_BACKSLASH:  return DESK_KEY_BACKSLASH;
    case KEY_SEMICOLON:  return DESK_KEY_SEMICOLON;
    case KEY_APOSTROPHE: return DESK_KEY_APOSTROPHE;
    case KEY_GRAVE:      return DESK_KEY_GRAVE;
    case KEY_COMMA:      return DESK_KEY_COMMA;
    case KEY_DOT:        return DESK_KEY_DOT;
    case KEY_SLASH:      return DESK_KEY_SLASH;
    case KEY_CAPSLOCK:   return DESK_KEY_CAPSLOCK;
    case KEY_F1:  return DESK_KEY_F1;  case KEY_F2:  return DESK_KEY_F2;
    case KEY_F3:  return DESK_KEY_F3;  case KEY_F4:  return DESK_KEY_F4;
    case KEY_F5:  return DESK_KEY_F5;  case KEY_F6:  return DESK_KEY_F6;
    case KEY_F7:  return DESK_KEY_F7;  case KEY_F8:  return DESK_KEY_F8;
    case KEY_F9:  return DESK_KEY_F9;  case KEY_F10: return DESK_KEY_F10;
    case KEY_F11: return DESK_KEY_F11; case KEY_F12: return DESK_KEY_F12;
    case KEY_SYSRQ:      return DESK_KEY_SYSRQ;
    case KEY_SCROLLLOCK: return DESK_KEY_SCROLLLOCK;
    case KEY_PAUSE:      return DESK_KEY_PAUSE;
    case KEY_INSERT:     return DESK_KEY_INSERT;
    case KEY_HOME:       return DESK_KEY_HOME;
    case KEY_PAGEUP:     return DESK_KEY_PAGEUP;
    case KEY_DELETE:     return DESK_KEY_DELETE;
    case KEY_END:        return DESK_KEY_END;
    case KEY_PAGEDOWN:   return DESK_KEY_PAGEDOWN;
    case KEY_RIGHT:      return DESK_KEY_RIGHT;
    case KEY_LEFT:       return DESK_KEY_LEFT;
    case KEY_DOWN:       return DESK_KEY_DOWN;
    case KEY_UP:         return DESK_KEY_UP;
    case KEY_NUMLOCK:    return DESK_KEY_NUMLOCK;
    case KEY_KPSLASH:    return DESK_KEY_KP_SLASH;
    case KEY_KPASTERISK: return DESK_KEY_KP_STAR;
    case KEY_KPMINUS:    return DESK_KEY_KP_MINUS;
    case KEY_KPPLUS:     return DESK_KEY_KP_PLUS;
    case KEY_KPENTER:    return DESK_KEY_KP_ENTER;
    case KEY_KP1: return DESK_KEY_KP_1; case KEY_KP2: return DESK_KEY_KP_2;
    case KEY_KP3: return DESK_KEY_KP_3; case KEY_KP4: return DESK_KEY_KP_4;
    case KEY_KP5: return DESK_KEY_KP_5; case KEY_KP6: return DESK_KEY_KP_6;
    case KEY_KP7: return DESK_KEY_KP_7; case KEY_KP8: return DESK_KEY_KP_8;
    case KEY_KP9: return DESK_KEY_KP_9; case KEY_KP0: return DESK_KEY_KP_0;
    case KEY_KPDOT:      return DESK_KEY_KP_DOT;
    case KEY_LEFTCTRL:   return DESK_KEY_LEFTCTRL;
    case KEY_LEFTSHIFT:  return DESK_KEY_LEFTSHIFT;
    case KEY_LEFTALT:    return DESK_KEY_LEFTALT;
    case KEY_LEFTMETA:   return DESK_KEY_LEFTMETA;
    case KEY_RIGHTCTRL:  return DESK_KEY_RIGHTCTRL;
    case KEY_RIGHTSHIFT: return DESK_KEY_RIGHTSHIFT;
    case KEY_RIGHTALT:   return DESK_KEY_RIGHTALT;
    case KEY_RIGHTMETA:  return DESK_KEY_RIGHTMETA;
    default:             return 0u;
    }
}

#define LX_MAX_EVDEV 16

typedef struct {
    int  fd;
    int  idx;
    bool has_abs;
    bool has_mt;
    bool has_kbd;
    int32_t abs_x_min, abs_x_max;
    int32_t abs_y_min, abs_y_max;
    int32_t mt_x_min,  mt_x_max;
    int32_t mt_y_min,  mt_y_max;
    int32_t cur_abs_x, cur_abs_y;
    bool    abs_dirty;
    int32_t rel_dx, rel_dy;
    bool    rel_dirty;
    int32_t mt_slot;
    bool    mt_dirty;
    struct {
        bool    active;
        int32_t track_id;
        int32_t x, y;
    } mt[DESK_TOUCH_MAX];
} lx_evdev_t;

static inline bool test_bit_u8(const uint8_t* bits, int bit) {
    return (bits[bit / 8] & (1u << (bit % 8))) != 0u;
}

static void lx_evdev_probe_one(lx_evdev_t* d, int idx) {
    char path[40];
    snprintf(path, sizeof(path), "/dev/input/event%d", idx);
    int fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return;

    memset(d, 0, sizeof(*d));
    d->fd  = fd;
    d->idx = idx;

    uint8_t evbits[(EV_MAX + 7) / 8];
    uint8_t keybits[(KEY_MAX + 7) / 8];
    uint8_t absbits[(ABS_MAX + 7) / 8];
    memset(evbits, 0, sizeof(evbits));
    memset(keybits, 0, sizeof(keybits));
    memset(absbits, 0, sizeof(absbits));
    (void)ioctl(fd, EVIOCGBIT(0, sizeof(evbits)), evbits);
    if (test_bit_u8(evbits, EV_KEY)) {
        (void)ioctl(fd, EVIOCGBIT(EV_KEY, sizeof(keybits)), keybits);
        if (test_bit_u8(keybits, KEY_A) && test_bit_u8(keybits, KEY_ENTER))
            d->has_kbd = true;
    }
    if (test_bit_u8(evbits, EV_ABS)) {
        (void)ioctl(fd, EVIOCGBIT(EV_ABS, sizeof(absbits)), absbits);
        if (test_bit_u8(absbits, ABS_MT_POSITION_X) && test_bit_u8(absbits, ABS_MT_POSITION_Y)) {
            struct input_absinfo ax, ay;
            if (ioctl(fd, EVIOCGABS(ABS_MT_POSITION_X), &ax) == 0 &&
                ioctl(fd, EVIOCGABS(ABS_MT_POSITION_Y), &ay) == 0) {
                d->has_mt = true;
                d->mt_x_min = ax.minimum; d->mt_x_max = ax.maximum;
                d->mt_y_min = ay.minimum; d->mt_y_max = ay.maximum;
            }
        }
        if (test_bit_u8(absbits, ABS_X) && test_bit_u8(absbits, ABS_Y)) {
            struct input_absinfo ax, ay;
            if (ioctl(fd, EVIOCGABS(ABS_X), &ax) == 0 &&
                ioctl(fd, EVIOCGABS(ABS_Y), &ay) == 0) {
                d->has_abs = true;
                d->abs_x_min = ax.minimum; d->abs_x_max = ax.maximum;
                d->abs_y_min = ay.minimum; d->abs_y_max = ay.maximum;
                d->cur_abs_x = ax.value;
                d->cur_abs_y = ay.value;
            }
        }
    }
    desk_os_log("deskd: opened %s (kbd=%d abs=%d mt=%d)\n",
            path, d->has_kbd ? 1 : 0, d->has_abs ? 1 : 0, d->has_mt ? 1 : 0);
}

static int32_t norm_abs_32k(int32_t v, int32_t lo, int32_t hi) {
    if (hi <= lo) return 0;
    if (v < lo) v = lo;
    if (v > hi) v = hi;
    return (int32_t)(((int64_t)(v - lo) * 32767) / (hi - lo));
}

static void lx_evdev_handle_event(lx_evdev_t* d, const struct input_event* ev) {
    if (ev->type == EV_KEY) {
        uint32_t btn = 0u;
        if (ev->code == BTN_LEFT || ev->code == BTN_TOUCH) btn = DESK_BTN_LEFT;
        else if (ev->code == BTN_RIGHT)  btn = DESK_BTN_RIGHT;
        else if (ev->code == BTN_MIDDLE) btn = DESK_BTN_MIDDLE;
        else if (ev->code == BTN_SIDE)   btn = DESK_BTN_SIDE;
        else if (ev->code == BTN_EXTRA)  btn = DESK_BTN_EXTRA;

        if (btn != 0u) {
            if (ev->code == BTN_TOUCH && d->has_mt)
                return; /* MT slots drive touch frames */
            desk_in_pointer_t pev;
            memset(&pev, 0, sizeof(pev));
            pev.is_abs = d->has_abs;
            if (d->has_abs) {
                pev.x = norm_abs_32k(d->cur_abs_x, d->abs_x_min, d->abs_x_max);
                pev.y = norm_abs_32k(d->cur_abs_y, d->abs_y_min, d->abs_y_max);
                d->abs_dirty = false;
            }
            pev.button = btn;
            pev.state  = (ev->value != 0) ? DESK_IN_PTR_DOWN : DESK_IN_PTR_UP;
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF) set_display_power(DESK_POWER_ON, 1);
            handle_pointer_event(&pev);
            pthread_mutex_unlock(&g_lock);
            return;
        }

        uint32_t hid = linux_key_to_hid(ev->code);
        if (hid != 0u) {
            bool pressed = (ev->value != 0);
            bool repeat  = (ev->value == 2);
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF) set_display_power(DESK_POWER_ON, 1);
            handle_hid_key_event(hid, pressed, repeat);
            pthread_mutex_unlock(&g_lock);
        }
        return;
    }

    if (ev->type == EV_REL) {
        if (ev->code == REL_X) { d->rel_dx += ev->value; d->rel_dirty = true; }
        else if (ev->code == REL_Y) { d->rel_dy += ev->value; d->rel_dirty = true; }
        else if (ev->code == REL_WHEEL || ev->code == REL_HWHEEL) {
            desk_in_pointer_t pev;
            memset(&pev, 0, sizeof(pev));
            if (ev->code == REL_WHEEL)
                pev.wheel_v = -ev->value * DESK_AXIS_UNIT;
            else
                pev.wheel_h = ev->value * DESK_AXIS_UNIT;
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF) set_display_power(DESK_POWER_ON, 1);
            handle_pointer_event(&pev);
            pthread_mutex_unlock(&g_lock);
        }
        return;
    }

    if (ev->type == EV_ABS) {
        if (d->has_mt) {
            if (ev->code == ABS_MT_SLOT) {
                d->mt_slot = (ev->value >= 0 && ev->value < DESK_TOUCH_MAX) ? ev->value : 0;
            } else if (ev->code == ABS_MT_TRACKING_ID) {
                d->mt[d->mt_slot].track_id = ev->value;
                d->mt[d->mt_slot].active   = (ev->value >= 0);
                d->mt_dirty = true;
            } else if (ev->code == ABS_MT_POSITION_X) {
                d->mt[d->mt_slot].x = ev->value;
                d->mt_dirty = true;
            } else if (ev->code == ABS_MT_POSITION_Y) {
                d->mt[d->mt_slot].y = ev->value;
                d->mt_dirty = true;
            }
        }
        if (d->has_abs && !d->has_mt) {
            if (ev->code == ABS_X) { d->cur_abs_x = ev->value; d->abs_dirty = true; }
            else if (ev->code == ABS_Y) { d->cur_abs_y = ev->value; d->abs_dirty = true; }
        }
        return;
    }

    if (ev->type == EV_SYN && ev->code == SYN_REPORT) {
        if (d->mt_dirty) {
            d->mt_dirty = false;
            desk_in_touch_frame_t frame;
            memset(&frame, 0, sizeof(frame));
            frame.x_max = 32768u;
            frame.y_max = 32768u;
            for (int s = 0; s < DESK_TOUCH_MAX; s++) {
                if (!d->mt[s].active) continue;
                uint8_t k = frame.contact_count++;
                frame.contacts[k].id  = (uint8_t)s;
                frame.contacts[k].tip = 1u;
                frame.contacts[k].x   = (uint16_t)norm_abs_32k(d->mt[s].x, d->mt_x_min, d->mt_x_max);
                frame.contacts[k].y   = (uint16_t)norm_abs_32k(d->mt[s].y, d->mt_y_min, d->mt_y_max);
            }
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF) set_display_power(DESK_POWER_ON, 1);
            handle_touch_frame(&frame);
            pthread_mutex_unlock(&g_lock);
        }
        if (d->abs_dirty) {
            d->abs_dirty = false;
            desk_in_pointer_t pev;
            memset(&pev, 0, sizeof(pev));
            pev.is_abs = true;
            pev.x = norm_abs_32k(d->cur_abs_x, d->abs_x_min, d->abs_x_max);
            pev.y = norm_abs_32k(d->cur_abs_y, d->abs_y_min, d->abs_y_max);
            pev.state = DESK_IN_PTR_MOVE;
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF) set_display_power(DESK_POWER_ON, 1);
            handle_pointer_event(&pev);
            pthread_mutex_unlock(&g_lock);
        }
        if (d->rel_dirty) {
            desk_in_pointer_t pev;
            memset(&pev, 0, sizeof(pev));
            pev.is_abs = false;
            pev.x = d->rel_dx;
            pev.y = d->rel_dy;
            pev.state = DESK_IN_PTR_MOVE;
            d->rel_dx = 0;
            d->rel_dy = 0;
            d->rel_dirty = false;
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF) set_display_power(DESK_POWER_ON, 1);
            handle_pointer_event(&pev);
            pthread_mutex_unlock(&g_lock);
        }
    }
}

static void* lx_evdev_thread(void* arg) {
    (void)arg;
    lx_evdev_t devs[LX_MAX_EVDEV];
    for (int i = 0; i < LX_MAX_EVDEV; i++) devs[i].fd = -1;
    uint64_t last_scan_ms = 0u;

    while (g_lx_running) {
        uint64_t now_ms = desk_os_time_ms();
        if (last_scan_ms == 0u || (now_ms - last_scan_ms) >= 3000u) {
            last_scan_ms = now_ms;
            bool any_kbd = false, any_mt = false;
            for (int i = 0; i < LX_MAX_EVDEV; i++) {
                if (devs[i].fd < 0) lx_evdev_probe_one(&devs[i], i);
                if (devs[i].fd >= 0) {
                    if (devs[i].has_kbd) any_kbd = true;
                    if (devs[i].has_mt)  any_mt  = true;
                }
            }
            pthread_mutex_lock(&g_lock);
            if (any_kbd != g_has_hw_keyboard) {
                g_has_hw_keyboard = any_kbd;
                if (!any_kbd) g_hw_keyboard_active = false;
                ime_push_text_input_state();
            }
            if (any_mt) g_has_touch = true;
            pthread_mutex_unlock(&g_lock);
        }

        struct pollfd pfds[LX_MAX_EVDEV];
        int map[LX_MAX_EVDEV];
        nfds_t nf = 0;
        for (int i = 0; i < LX_MAX_EVDEV; i++) {
            if (devs[i].fd >= 0) {
                pfds[nf].fd = devs[i].fd;
                pfds[nf].events = POLLIN;
                pfds[nf].revents = 0;
                map[nf] = i;
                nf++;
            }
        }
        if (nf == 0) {
            desk_os_sleep_ms(100u);
            continue;
        }
        int pr = poll(pfds, nf, 250);
        if (pr <= 0) continue;

        for (nfds_t i = 0; i < nf; i++) {
            if ((pfds[i].revents & (POLLIN | POLLERR | POLLHUP)) == 0) continue;
            lx_evdev_t* d = &devs[map[i]];
            struct input_event evs[32];
            for (;;) {
                ssize_t rd = read(d->fd, evs, sizeof(evs));
                if (rd >= (ssize_t)sizeof(struct input_event)) {
                    size_t cnt = (size_t)rd / sizeof(struct input_event);
                    for (size_t k = 0; k < cnt; k++)
                        lx_evdev_handle_event(d, &evs[k]);
                    continue;
                }
                if (rd == 0 || (rd < 0 && errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR)) {
                    close(d->fd);
                    d->fd = -1;
                }
                break;
            }
        }
    }

    for (int i = 0; i < LX_MAX_EVDEV; i++) {
        if (devs[i].fd >= 0) close(devs[i].fd);
    }
    return NULL;
}

#endif /* __linux__ */

/* ---- AF_UNIX SOCK_STREAM + SCM_RIGHTS IPC server -------------------------- */

static bool lx_read_exact(int fd, void* dst, size_t n) {
    uint8_t* p = (uint8_t*)dst;
    size_t got = 0u;
    while (got < n) {
        ssize_t r = recv(fd, p + got, n - got, 0);
        if (r == 0) return false;
        if (r < 0) {
            if (errno == EINTR) continue;
            return false;
        }
        got += (size_t)r;
    }
    return true;
}

static bool lx_send_reply_with_fds(int fd, const void* frame, uint32_t frame_len,
        const int* fds, uint32_t nfds) {
    struct iovec iov;
    iov.iov_base = (void*)frame;
    iov.iov_len  = frame_len;

    union {
        char buf[CMSG_SPACE(sizeof(int) * DESK_TRANSPORT_MAX_FDS)];
        struct cmsghdr align;
    } ctrl;

    /* Send first chunk with any ancillary SCM_RIGHTS FDs. */
    struct msghdr msg;
    memset(&msg, 0, sizeof(msg));
    msg.msg_iov    = &iov;
    msg.msg_iovlen = 1;
    if (nfds > 0u && fds != NULL) {
        if (nfds > DESK_TRANSPORT_MAX_FDS) nfds = DESK_TRANSPORT_MAX_FDS;
        memset(&ctrl, 0, sizeof(ctrl));
        msg.msg_control    = ctrl.buf;
        msg.msg_controllen = CMSG_SPACE(sizeof(int) * nfds);
        struct cmsghdr* cm = CMSG_FIRSTHDR(&msg);
        cm->cmsg_level = SOL_SOCKET;
        cm->cmsg_type  = SCM_RIGHTS;
        cm->cmsg_len   = CMSG_LEN(sizeof(int) * nfds);
        memcpy(CMSG_DATA(cm), fds, sizeof(int) * nfds);
    }

    size_t total = (size_t)frame_len;
    size_t sent = 0u;
    bool first = true;
    while (sent < total) {
        ssize_t w;
        if (first) {
            w = sendmsg(fd, &msg, DESK_SEND_FLAGS);
            if (w < 0 && errno == EINTR) continue;
            if (w <= 0) return false;
            sent += (size_t)w;
            first = false;
        } else {
            w = send(fd, ((const uint8_t*)frame) + sent, total - sent, DESK_SEND_FLAGS);
            if (w < 0 && errno == EINTR) continue;
            if (w <= 0) return false;
            sent += (size_t)w;
        }
    }
    return true;
}

typedef struct {
    int     fd;
    conn_t* conn;
} lx_client_arg_t;

static void* lx_client_thread(void* arg) {
    lx_client_arg_t* ca = (lx_client_arg_t*)arg;
    int fd = ca->fd;
    conn_t* c = ca->conn;
    free(ca);

    uint8_t* in_buf  = (uint8_t*)malloc(DESK_MAX_MSG_SIZE);
    uint8_t* out_buf = (uint8_t*)malloc(DESK_MAX_MSG_SIZE);
    if (in_buf != NULL && out_buf != NULL) {
        while (g_lx_running) {
            /* Raw Desk Protocol v1.3 frame: self-delimiting via desk_msg_hdr_t.size. */
            if (!lx_read_exact(fd, in_buf, DESK_MSG_HEADER_SIZE))
                break;
            desk_msg_hdr_t hdr;
            memcpy(&hdr, in_buf, sizeof(hdr));
            if (hdr.magic != DESK_MSG_MAGIC ||
                hdr.size < DESK_MSG_HEADER_SIZE ||
                hdr.size > DESK_MAX_MSG_SIZE)
                break;
            uint32_t frame_len = hdr.size;
            if (frame_len > DESK_MSG_HEADER_SIZE) {
                if (!lx_read_exact(fd, in_buf + DESK_MSG_HEADER_SIZE,
                        frame_len - DESK_MSG_HEADER_SIZE))
                    break;
            }

            uint32_t out_len = desk_core_dispatch_msg(c, in_buf, frame_len,
                    out_buf, DESK_MAX_MSG_SIZE);
            if (out_len == 0u)
                break;

            int fds[DESK_TRANSPORT_MAX_FDS];
            uint32_t nfds = 0u;
            pthread_mutex_lock(&g_lock);
            nfds = c->reply_fd_count;
            if (nfds > DESK_TRANSPORT_MAX_FDS) nfds = DESK_TRANSPORT_MAX_FDS;
            for (uint32_t i = 0; i < nfds; i++) fds[i] = c->reply_fds[i];
            c->reply_fd_count = 0u;
            pthread_mutex_unlock(&g_lock);

            if (!lx_send_reply_with_fds(fd, out_buf, out_len, fds, nfds))
                break;
        }
    }

    free(in_buf);
    free(out_buf);
    desk_core_conn_close(c);
    close(fd);
    return NULL;
}

static void* lx_compositor_thread(void* arg) {
    (void)arg;
    while (g_lx_running)
        desk_core_compositor_step();
    return NULL;
}

static void lx_ensure_parent_dir(const char* sock_path) {
    char dir[256];
    snprintf(dir, sizeof(dir), "%s", sock_path);
    char* slash = strrchr(dir, '/');
    if (slash != NULL && slash != dir) {
        *slash = '\0';
        (void)desk_os_mkdir_p(dir, 0755);
    }
}

int desk_be_run(void) {
    signal(SIGPIPE, SIG_IGN);
    signal(SIGINT,  lx_sig_handler);
    signal(SIGTERM, lx_sig_handler);

    const char* sock_path = getenv(DESK_SOCK_ENV);
    if (sock_path == NULL || sock_path[0] == '\0')
        sock_path = DESK_SOCK_PATH;

    lx_ensure_parent_dir(sock_path);
    unlink(sock_path);

    int lfd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (lfd < 0) {
        desk_os_log("deskd: socket(AF_UNIX) failed: errno=%d\n", errno);
        return -1;
    }
    (void)fcntl(lfd, F_SETFD, FD_CLOEXEC);

    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(sock_path) >= sizeof(addr.sun_path)) {
        close(lfd);
        return -1;
    }
    strcpy(addr.sun_path, sock_path);

    if (bind(lfd, (struct sockaddr*)&addr, (socklen_t)sizeof(addr)) != 0 ||
        listen(lfd, 32) != 0) {
        desk_os_log("deskd: bind/listen %s failed: errno=%d\n", sock_path, errno);
        close(lfd);
        return -1;
    }
    (void)chmod(sock_path, 0666);

    /* Start compositor loop thread and Linux evdev input thread. */
    pthread_t comp_t;
    if (pthread_create(&comp_t, NULL, lx_compositor_thread, NULL) == 0)
        pthread_detach(comp_t);

#if defined(__linux__)
    if (!g_lx_disp.headless) {
        pthread_t ev_t;
        if (pthread_create(&ev_t, NULL, lx_evdev_thread, NULL) == 0)
            pthread_detach(ev_t);
    }
#endif

    desk_os_log("deskd: listening on %s (Desk Protocol v1.3 POSIX/Linux backend)\n", sock_path);

    while (g_lx_running) {
        struct pollfd pfd = { .fd = lfd, .events = POLLIN, .revents = 0 };
        int pr = poll(&pfd, 1, 250);
        if (pr <= 0) continue;
        int cfd = accept(lfd, NULL, NULL);
        if (cfd < 0) continue;
        (void)fcntl(cfd, F_SETFD, FD_CLOEXEC);
#if defined(SO_NOSIGPIPE)
        int one = 1;
        (void)setsockopt(cfd, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof(one));
#endif
        conn_t* c = desk_core_conn_open(cfd, 0);
        if (c == NULL) {
            close(cfd);
            continue;
        }
        lx_client_arg_t* ca = (lx_client_arg_t*)malloc(sizeof(*ca));
        if (ca == NULL) {
            desk_core_conn_close(c);
            close(cfd);
            continue;
        }
        ca->fd   = cfd;
        ca->conn = c;
        pthread_t ct;
        if (pthread_create(&ct, NULL, lx_client_thread, ca) == 0) {
            pthread_detach(ct);
        } else {
            free(ca);
            desk_core_conn_close(c);
            close(cfd);
        }
    }

    close(lfd);
    unlink(sock_path);
    return 0;
}
