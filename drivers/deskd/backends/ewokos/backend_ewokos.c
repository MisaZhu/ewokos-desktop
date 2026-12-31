/* backend_ewokos.c — EwokOS backend for deskd.
 *
 * Implements desk_backend.h on EwokOS:
 *   - Display: /dev/displayman + libdisplay (/dev/disp0) + optional /dev/g2d
 *   - IPC:     /dev/desk vdevice (vfs_fcntl, vfs_new_node, vfs_wakeup)
 *   - Input:   /dev/mouse*, /dev/hid0 & /dev/bt0 (lossless HID FIFO),
 *              /dev/keyb* (legacy QEMU snapshot fallback), /dev/touch*
 */
#include "../../desk_internal.h"

#include <poll.h>
#include <sys/shm.h>
#include <sysinfo.h>

#include <ewoksys/vdevice.h>
#include <ewoksys/vfs.h>
#include <ewoksys/vfsc.h>
#include <ewoksys/proto.h>
#include <ewoksys/proc.h>
#include <ewoksys/klog.h>
#include <ewoksys/keydef.h>
#include <ewoksys/syscall.h>

#include <displayman/displayman.h>
#include <display/display.h>
#include <graph/graph.h>
#include <mouse/mouse.h>
#include <keyb/keyb.h>
#include <hid/hid_touch.h>
#include <g2dclient/g2dclient.h>

static display_t g_ew_display;
static graph_t*  g_ew_disp_graph = NULL;

/* ---- GPU / G2D & Display -------------------------------------------------- */

void desk_be_gpu_probe(bool* g2d_avail, bool* blit_ok,
        uint32_t* gpu_ver, uint32_t* gpu_clk, bool* pgl3d) {
    bool avail = (has_g2d() == 0);
    uint32_t ver = 0, clk = 0;
    bool has3d = false;
    bool bok = true;
    if (avail) {
        if (g2d_get_version(&ver) == G2D_OK)
            has3d = (ver > 0);
        if (g2d_get_clock(&clk) != G2D_OK)
            clk = 0;
        /* Only offload blits to /dev/g2d over IPC when backed by real hardware
         * 2D acceleration (gpu_version > 0); QEMU virt software g2dd is slower
         * than local 4-core ARM64 NEON compositing. */
        if (ver == 0)
            bok = false;
    }
    if (g2d_avail) *g2d_avail = avail;
    if (blit_ok)   *blit_ok   = bok;
    if (gpu_ver)   *gpu_ver   = ver;
    if (gpu_clk)   *gpu_clk   = clk;
    if (pgl3d)     *pgl3d     = has3d;
}

static void ew_drop_shadow_buffer(void) {
    if (g_gpu_version != 0 || g_ew_display.g == NULL || g_ew_display.cache_g == NULL)
        return;
    graph_free(g_ew_display.cache_g);
    g_ew_display.cache_g = NULL;
    g_ew_disp_graph = g_ew_display.g;
}

static void ew_fill_display_info(desk_be_display_info_t* out) {
    memset(out, 0, sizeof(*out));
    if (g_ew_disp_graph != NULL) {
        out->buffer        = g_ew_disp_graph->buffer;
        out->w             = g_ew_disp_graph->w;
        out->h             = g_ew_disp_graph->h;
        out->stride_px     = g_ew_disp_graph->w;
        out->shm_id        = g_ew_disp_graph->shm_id;
        out->direct_cached = (g_gpu_version == 0);
    } else {
        out->shm_id = -1;
    }
}

bool desk_be_display_open(desk_be_display_info_t* out) {
    display_t disp;
    memset(&disp, 0, sizeof(disp));
    for (int attempt = 0; attempt < 100; attempt++) {
        if (displayman_open("/dev/displayman", 0, &disp) == 0) {
            graph_t* g = display_fetch_graph(&disp);
            if (g != NULL) {
                g_ew_display = disp;
                g_ew_disp_graph = g;
                ew_drop_shadow_buffer();
                ew_fill_display_info(out);
                return true;
            }
            display_close(&disp);
        }
        desk_os_sleep_us(100000u);
    }
    return false;
}

void desk_be_display_close(void) {
    display_close(&g_ew_display);
    g_ew_disp_graph = NULL;
}

/* Direct SHM reattach for CPU-composited boards (g_gpu_version == 0):
 * avoids display_fetch_graph()'s redundant 4 MiB cache_g SHM alloc+zero+free
 * on every live mode switch (which fragments contiguous kernel SHM on Pi Zero 2 W). */
static graph_t* ew_fetch_direct_graph(display_t* disp) {
    if (disp == NULL || disp->fd < 0)
        return NULL;
    int w = 0, h = 0, bpp = 0;
    if (display_info(disp, &w, &h, &bpp) != 0 || w <= 0 || h <= 0)
        return NULL;
    if (disp->g != NULL && disp->g->w == w && disp->g->h == h && disp->shm != NULL)
        return disp->g;

    int32_t shm_id = vfs_shm(disp->fd, NULL);
    if (shm_id <= 0)
        return NULL;

    /* On EwokOS, shmat() on an already-mapped shm_id returns the exact same
     * virtual address without bumping a per-process refcount, so calling
     * shmdt() afterwards unmaps the live framebuffer (e.g. 800x480 -> 480x800
     * keeps the same byte size and reuses shm_id). Reuse disp->shm directly
     * when shm_id is unchanged. */
    uint8_t* shm = NULL;
    bool reused_shm = (disp->shm != NULL && disp->shm != (uint8_t*)-1 &&
            disp->shm_id == shm_id);
    if (reused_shm) {
        shm = disp->shm;
    } else {
        shm = (uint8_t*)shmat(shm_id, 0, 0);
        if (shm == NULL || shm == (uint8_t*)-1)
            return NULL;
    }

    graph_t* g = graph_new((uint32_t*)shm, w, h);
    if (g == NULL) {
        if (!reused_shm)
            shmdt(shm);
        return NULL;
    }
    g->shm_id = shm_id;

    if (disp->cache_g != NULL) {
        graph_free(disp->cache_g);
        disp->cache_g = NULL;
    }
    if (disp->g != NULL) {
        graph_free(disp->g);
        disp->g = NULL;
    }
    if (!reused_shm && disp->shm != NULL && disp->shm != (uint8_t*)-1 &&
            disp->shm != shm) {
        shmdt(disp->shm);
    }

    disp->shm = shm;
    disp->shm_id = shm_id;
    disp->g = g;
    return g;
}

static bool ew_attach_current_mode(void) {
    graph_t* g = (g_gpu_version == 0)
            ? ew_fetch_direct_graph(&g_ew_display)
            : display_fetch_graph(&g_ew_display);
    if (g == NULL || g->buffer == NULL || g->w <= 0 || g->h <= 0) {
        /* display_fetch_graph() frees the old graph before mapping the new one;
         * ew_fetch_direct_graph() keeps it. Never retain a freed graph. */
        g_ew_disp_graph = (g_ew_display.cache_g != NULL)
                ? g_ew_display.cache_g : g_ew_display.g;
        return false;
    }
    g_ew_disp_graph = g;
    ew_drop_shadow_buffer();
    return true;
}

bool desk_be_display_set_mode(int32_t w, int32_t h, desk_be_display_info_t* out) {
    for (int guard = 0; guard < 200 && display_busy(&g_ew_display); guard++)
        desk_os_sleep_us(1000u);

    int32_t old_w = (g_ew_disp_graph != NULL) ? g_ew_disp_graph->w : 0;
    int32_t old_h = (g_ew_disp_graph != NULL) ? g_ew_disp_graph->h : 0;

    bool ok = false;
    if (display_set("/dev/disp0", (int)w, (int)h, 32) == 0) {
        ok = ew_attach_current_mode();
        if (!ok && old_w > 0 && old_h > 0) {
            /* fbdisplayd already switched: put it back so scan-out and deskd
             * agree on the geometry again. */
            if (display_set("/dev/disp0", (int)old_w, (int)old_h, 32) == 0)
                (void)ew_attach_current_mode();
        }
    }
    ew_fill_display_info(out);
    return ok;
}

bool desk_be_display_busy(void) {
    return display_busy(&g_ew_display);
}

int desk_be_display_flush(const desk_rect_t* rects, uint32_t nrects, bool flush_all) {
    if (flush_all || rects == NULL || nrects == 0u) {
        display_set_dirty(&g_ew_display, NULL, 0);
    } else {
        grect_t grects[DAMAGE_MAX];
        uint32_t n = nrects > DAMAGE_MAX ? DAMAGE_MAX : nrects;
        for (uint32_t i = 0; i < n; i++) {
            grects[i].x = rects[i].x;
            grects[i].y = rects[i].y;
            grects[i].w = rects[i].w;
            grects[i].h = rects[i].h;
        }
        display_set_dirty(&g_ew_display, grects, n);
    }
    /* Synchronous off-lock flush (matching HEAD): waits cleanly inside
     * display_flush() instead of returning busy=1 and busy-spinning deskd. */
    return display_flush(&g_ew_display, true);
}

bool desk_be_g2d_shm_alloc(uint32_t bytes, int32_t* out_shm_id,
        uint32_t** out_px, uint64_t* out_phy) {
    int tmp_id = -1;
    uint32_t* tmp_px = NULL;
    ewokos_addr_t phy = 0;
    if (g2d_shm_alloc_phy(bytes, &tmp_id, &tmp_px, &phy) == G2D_OK &&
            tmp_id > 0 && tmp_px != NULL) {
        if (out_shm_id) *out_shm_id = tmp_id;
        if (out_px)     *out_px     = tmp_px;
        if (out_phy)    *out_phy    = (uint64_t)phy;
        return true;
    }
    return false;
}

void desk_be_g2d_shm_free(int32_t shm_id, void* ptr) {
    if (ptr != NULL)
        g2d_shm_free(ptr);
    if (shm_id > 0)
        shmctl(shm_id, IPC_RMID, NULL);
}

int desk_be_g2d_blit(int32_t dst_shm, uint32_t dst_w, uint32_t dst_h,
        int32_t src_shm, uint32_t src_w, uint32_t src_h,
        int32_t sx, int32_t sy, int32_t dx, int32_t dy,
        int32_t bw, int32_t bh, bool alpha) {
    g2d_canvas_t dst_c, src_c;
    memset(&dst_c, 0, sizeof(dst_c));
    memset(&src_c, 0, sizeof(src_c));
    dst_c.shm_id = dst_shm;
    dst_c.size   = dst_w * dst_h * 4u;
    dst_c.w      = dst_w;
    dst_c.h      = dst_h;
    src_c.shm_id = src_shm;
    src_c.size   = src_w * src_h * 4u;
    src_c.w      = src_w;
    src_c.h      = src_h;
    g2d_rect_t sr = { sx, sy, bw, bh };
    g2d_rect_t dr = { dx, dy, bw, bh };
    g2d_blit_req_t req;
    g2d_blit_req_init(&req, dst_c, src_c, sr, dr, 0xFF);
    int gr = alpha ? g2d_blit_alpha(&req) : g2d_blit(&req);
    if (gr == G2D_OK) return 0;
    if (gr == G2D_ERR_NOT_SUPPORTED) return -2;
    return -1;
}

/* ---- Per-connection credentials & VFS event wakeup ------------------------ */

static int ew_main_pid_of(int from_pid) {
    int p = proc_getpid(from_pid);
    return p > 0 ? p : from_pid;
}

void desk_be_conn_fill_cred(conn_t* c, int raw_pid) {
    c->main_pid = ew_main_pid_of(raw_pid);
    procinfo_t pinfo;
    if (proc_info(c->main_pid, &pinfo) == 0)
        c->uid = pinfo.uid;
    else
        c->uid = 65534;
    c->uuid = proc_get_uuid(c->main_pid);
}

bool desk_be_conn_wake_init(conn_t* c) {
    fsinfo_t info;
    memset(&info, 0, sizeof(info));
    info.type = FS_TYPE_CHAR | FS_TYPE_ANNOUNIMOUS;
    info.stat.uid = getuid();
    info.stat.gid = getgid();
    info.stat.mode = 0600;
    if (vfs_new_node(&info, 0, true, false) != 0)
        return false;
    c->evt_node = info.node;
    return true;
}

void desk_be_conn_wake_signal(conn_t* c) {
    if (c != NULL && c->evt_node != 0u)
        vfs_wakeup(c->evt_node, VFS_EVT_RD);
}

void desk_be_conn_wake_destroy(conn_t* c) {
    if (c != NULL)
        c->evt_node = 0u;
}

void desk_be_reply_attach_fd(conn_t* c, int fd) {
    (void)c;
    (void)fd;
}

/* ---- EwokOS input readers (mouse, HID/legacy keyboard, touch) ------------- */

static bool ew_mouse_wheel_inverted(void) {
    static int cached = -1;
    if (cached < 0) {
        sys_info_t si;
        memset(&si, 0, sizeof(si));
        syscall1(SYS_GET_SYS_INFO, (ewokos_addr_t)&si);
        cached = (strstr(si.machine, "virt") != NULL) ? 1 : 0;
    }
    return cached != 0;
}

static uint32_t ew_mouse_button_bit(uint8_t btn) {
    switch (btn) {
    case MOUSE_BUTTON_LEFT:   return DESK_BTN_LEFT;
    case MOUSE_BUTTON_RIGHT:  return DESK_BTN_RIGHT;
    case MOUSE_BUTTON_MID:    return DESK_BTN_MIDDLE;
    default:                  return 0;
    }
}

static void ew_translate_mouse(const mouse_evt_t* m, desk_in_pointer_t* out) {
    memset(out, 0, sizeof(*out));
    if (m->button == MOUSE_BUTTON_SCROLL_UP || m->button == MOUSE_BUTTON_SCROLL_DOWN) {
        bool up = (m->button == MOUSE_BUTTON_SCROLL_UP);
        if (ew_mouse_wheel_inverted())
            up = !up;
        out->wheel_v = up ? -DESK_AXIS_UNIT : DESK_AXIS_UNIT;
        return;
    }
    if (m->button == MOUSE_BUTTON_SCROLL_LEFT || m->button == MOUSE_BUTTON_SCROLL_RIGHT) {
        out->wheel_h = (m->button == MOUSE_BUTTON_SCROLL_RIGHT) ? DESK_AXIS_UNIT : -DESK_AXIS_UNIT;
        return;
    }
    out->is_abs = (m->type == MOUSE_TYPE_ABS);
    out->x = m->x;
    out->y = m->y;
    out->button = ew_mouse_button_bit(m->button);
    if (m->state == MOUSE_STATE_DOWN) out->state = DESK_IN_PTR_DOWN;
    else if (m->state == MOUSE_STATE_UP) out->state = DESK_IN_PTR_UP;
    else out->state = DESK_IN_PTR_MOVE;
}

static void* ew_mouse_thread(void* arg) {
    (void)arg;
    int fds[4] = { -1, -1, -1, -1 };
    uint64_t last_probe_ms = 0;
    uint32_t idle_loops = 0;
    for (;;) {
        uint64_t now_ms = desk_os_time_ms();
        if (last_probe_ms == 0 || (now_ms - last_probe_ms) >= 4000u) {
            last_probe_ms = now_ms;
            for (int i = 0; i < 4; i++) {
                if (fds[i] >= 0) continue;
                char path[32];
                snprintf(path, sizeof(path), "/dev/mouse%d", i);
                fds[i] = open(path, O_RDONLY);
            }
        }
        bool got = false;
        for (int i = 0; i < 4; i++) {
            if (fds[i] < 0) continue;
            mouse_evt_t ev;
            int r = mouse_read(fds[i], &ev);
            if (r == 1) {
                got = true;
                idle_loops = 0;
                desk_in_pointer_t pev;
                ew_translate_mouse(&ev, &pev);
                pthread_mutex_lock(&g_lock);
                if (g_power_state == DESK_POWER_OFF)
                    set_display_power(DESK_POWER_ON, 1);
                handle_pointer_event(&pev);
                pthread_mutex_unlock(&g_lock);
            }
        }
        if (!got) {
            if (g_power_state == DESK_POWER_OFF) {
                desk_os_sleep_us(50000u);
            } else {
                if (idle_loops < 600u) idle_loops++;
                uint32_t slp = (idle_loops < 250u) ? 1000u
                             : (idle_loops < 400u) ? 4000u : 12000u;
                desk_os_sleep_us(slp);
            }
        }
    }
    return NULL;
}

static uint32_t ew_ascii_to_hid(uint8_t c) {
    if (c >= 'a' && c <= 'z') return DESK_KEY_A + (uint32_t)(c - 'a');
    if (c >= 'A' && c <= 'Z') return DESK_KEY_A + (uint32_t)(c - 'A');
    if (c >= '1' && c <= '9') return DESK_KEY_1 + (uint32_t)(c - '1');
    if (c == '0') return DESK_KEY_0;
    switch (c) {
    case '-': case '_': return DESK_KEY_MINUS;
    case '=': case '+': return DESK_KEY_EQUAL;
    case '[': case '{': return DESK_KEY_LEFTBRACE;
    case ']': case '}': return DESK_KEY_RIGHTBRACE;
    case '\\': case '|': return DESK_KEY_BACKSLASH;
    case ';': case ':': return DESK_KEY_SEMICOLON;
    case '\'': case '"': return DESK_KEY_APOSTROPHE;
    case '`': case '~': return DESK_KEY_GRAVE;
    case ',': case '<': return DESK_KEY_COMMA;
    case '.': case '>': return DESK_KEY_DOT;
    case '/': case '?': return DESK_KEY_SLASH;
    case ' ': return DESK_KEY_SPACE;
    case '\r': case '\n': return DESK_KEY_ENTER;
    case 0x1B: return DESK_KEY_ESC;
    case 0x7F: case 0x08: return DESK_KEY_BACKSPACE;
    case '\t': return DESK_KEY_TAB;
    case '!': return DESK_KEY_1;
    case '@': return DESK_KEY_2;
    case '#': return DESK_KEY_3;
    case '$': return DESK_KEY_4;
    case '%': return DESK_KEY_5;
    case '^': return DESK_KEY_6;
    case '&': return DESK_KEY_7;
    case '*': return DESK_KEY_8;
    case '(': return DESK_KEY_9;
    case ')': return DESK_KEY_0;
    default: return 0;
    }
}

static uint32_t ew_special_key_to_hid(uint8_t key) {
    switch (key) {
    case KEY_LEFT:  return DESK_KEY_LEFT;
    case KEY_RIGHT: return DESK_KEY_RIGHT;
    case KEY_UP:    return DESK_KEY_UP;
    case KEY_DOWN:  return DESK_KEY_DOWN;
    case KEY_HOME:  return DESK_KEY_HOME;
    case KEY_END:   return DESK_KEY_END;
    case KEY_POWER: return DESK_KEY_NONE;
    case 0x80: return DESK_KEY_F11;
    case 0x81: return DESK_KEY_F12;
    case 0x47: return DESK_KEY_HOME;
    case 0x49: return DESK_KEY_PAGEUP;
    case 0x4F: return DESK_KEY_END;
    case 0x51: return DESK_KEY_PAGEDOWN;
    case 0x52: return DESK_KEY_INSERT;
    case 0x53: return DESK_KEY_DELETE;
    default: return 0;
    }
}

static void ew_handle_legacy_key(const keyb_evt_t* ke, bool repeat) {
    uint8_t key = ke->key;
    bool pressed = (ke->state == KEYB_STATE_PRESS);
    uint32_t hid = 0;

    if (key == KEY_LSHIFT) hid = DESK_KEY_LEFTSHIFT;
    else if (key == KEY_RSHIFT) hid = DESK_KEY_RIGHTSHIFT;
    else if (key == KEY_CTRL) hid = DESK_KEY_LEFTCTRL;
    else if (key == 0x12) hid = DESK_KEY_LEFTALT;
    else if (key == 0x7D) hid = DESK_KEY_LEFTMETA;
    else if (key == 0x7E) hid = DESK_KEY_RIGHTMETA;
    else if (key == 0x14) hid = DESK_KEY_CAPSLOCK;
    else {
        hid = ew_special_key_to_hid(key);
        if (hid == 0 && (key >= 32 && key < 127))
            hid = ew_ascii_to_hid(key);
        else if (hid == 0 && (key == KEY_ENTER || key == '\n' || key == KEY_ESC ||
                              key == KEY_BACKSPACE || key == 0x08 || key == KEY_TAB))
            hid = ew_ascii_to_hid(key);
    }
    if (hid == 0)
        return;
    handle_hid_key_event(hid, pressed, repeat);
}

typedef struct {
    uint8_t  key;
    int      state;
    int      sm;
    uint64_t timer;
} ew_kbd_slot_t;

enum {
    EW_KBD_SM_IDLE = 0,
    EW_KBD_SM_HOLD,
    EW_KBD_SM_REPEAT,
    EW_KBD_SM_RELEASE
};

#define EW_KBD_REPEAT_DELAY_MS  350u
#define EW_KBD_REPEAT_RATE_MS    45u

static int ew_kbd_dev_read(int fd, ew_kbd_slot_t* slots, keyb_evt_t* evts,
        bool* repeats, uint8_t num) {
    char raw[KEYB_EVT_MAX] = { 0 };
    int rd = (int)read(fd, raw, KEYB_EVT_MAX);
    if (rd < 0) rd = 0;

    for (int i = 0; i < rd; i++) {
        uint8_t key = (uint8_t)raw[i];
        if (key == 0) continue;
        ew_kbd_slot_t* ks = NULL;
        for (int j = 0; j < KEYB_EVT_MAX; j++) {
            if (slots[j].key == key) { ks = &slots[j]; break; }
        }
        if (ks == NULL) {
            for (int j = 0; j < KEYB_EVT_MAX; j++) {
                if (slots[j].key == 0) {
                    slots[j].key = key;
                    slots[j].sm = EW_KBD_SM_IDLE;
                    slots[j].timer = 0;
                    slots[j].state = KEYB_STATE_PRESS;
                    ks = &slots[j];
                    break;
                }
            }
            if (ks == NULL)
                slog("deskd: KBD slot-full drop key=0x%02x rd=%d\n", key, rd);
        }
        if (ks != NULL)
            ks->state = KEYB_STATE_PRESS;
    }

    uint8_t n = 0;
    uint64_t now_ms = desk_os_time_ms();
    for (int j = 0; j < KEYB_EVT_MAX && n < num; j++) {
        ew_kbd_slot_t* ks = &slots[j];
        if (ks->key == 0) continue;

        if (ks->state == KEYB_STATE_RELEASE) {
            evts[n].key = ks->key;
            evts[n].state = KEYB_STATE_RELEASE;
            repeats[n] = false;
            ks->key = 0;
            ks->sm = EW_KBD_SM_RELEASE;
            n++;
            continue;
        }
        switch (ks->sm) {
            case EW_KBD_SM_IDLE:
                evts[n].key = ks->key;
                evts[n].state = KEYB_STATE_PRESS;
                repeats[n] = false;
                ks->sm = EW_KBD_SM_HOLD;
                ks->timer = now_ms;
                n++;
                break;
            case EW_KBD_SM_HOLD:
                if (now_ms - ks->timer >= EW_KBD_REPEAT_DELAY_MS) {
                    ks->timer = now_ms;
                    ks->sm = EW_KBD_SM_REPEAT;
                    evts[n].key = ks->key;
                    evts[n].state = KEYB_STATE_PRESS;
                    repeats[n] = true;
                    n++;
                }
                break;
            case EW_KBD_SM_REPEAT:
                if (now_ms - ks->timer >= EW_KBD_REPEAT_RATE_MS) {
                    ks->timer = now_ms;
                    evts[n].key = ks->key;
                    evts[n].state = KEYB_STATE_PRESS;
                    repeats[n] = true;
                    n++;
                }
                break;
            default:
                ks->sm = EW_KBD_SM_IDLE;
                break;
        }
        ks->state = KEYB_STATE_RELEASE;
    }
    return (int)n;
}

#define EW_HID_REPORT_SIZE  8
#define EW_HID_QUEUE_DEPTH  32
#define EW_HID_DRAIN_BYTES  (EW_HID_QUEUE_DEPTH * EW_HID_REPORT_SIZE)
#define EW_HID_MAX_KEYS     6
#define EW_HID_NUM_HUBS     2

typedef struct {
    const char* path;
    int      fd;
    uint8_t  prev_mod;
    uint8_t  prev_keys[EW_HID_MAX_KEYS];
    uint8_t  prev_count;
    uint8_t  repeat_key;
    uint64_t repeat_next_ms;
} ew_hid_kbd_t;

static int ew_hid_subscribe(const char* path) {
    int fd = open(path, O_RDONLY | O_NONBLOCK);
    if (fd < 0) return -1;
    proto_t in;
    PF->init(&in)->addi(&in, 2); /* HID_REPORT_ID_KEYBOARD = 2 */
    int rc = vfs_fcntl(fd, 0, &in, NULL);
    PF->clear(&in);
    if (rc != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static bool ew_hid_repeatable(uint8_t code) {
    if (code < DESK_KEY_A || code >= DESK_KEY_LEFTCTRL)
        return false;
    if (code == DESK_KEY_CAPSLOCK || code == DESK_KEY_NUMLOCK ||
        code == DESK_KEY_SCROLLLOCK || code == DESK_KEY_SYSRQ ||
        code == DESK_KEY_PAUSE)
        return false;
    return true;
}

#define EW_KBD_Q_MAX 256
typedef struct {
    bool       is_hid;
    bool       pressed;
    bool       repeat;
    uint32_t   hid;
    keyb_evt_t legacy;
} ew_kbd_q_evt_t;

static struct {
    ew_kbd_q_evt_t evts[EW_KBD_Q_MAX];
    int  head, tail, count;
    bool open_changed;
    bool any_open;
} g_ew_kbd_rd;
static pthread_mutex_t g_ew_kbd_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t  g_ew_kbd_cond = PTHREAD_COND_INITIALIZER;

static void ew_kbd_q_push_locked(const ew_kbd_q_evt_t* ev) {
    if (g_ew_kbd_rd.count >= EW_KBD_Q_MAX) {
        g_ew_kbd_rd.head = (g_ew_kbd_rd.head + 1) % EW_KBD_Q_MAX;
        g_ew_kbd_rd.count--;
    }
    g_ew_kbd_rd.evts[g_ew_kbd_rd.tail] = *ev;
    g_ew_kbd_rd.tail = (g_ew_kbd_rd.tail + 1) % EW_KBD_Q_MAX;
    g_ew_kbd_rd.count++;
}

static bool ew_hid_process_report(ew_hid_kbd_t* hs, const uint8_t rep[EW_HID_REPORT_SIZE],
        uint64_t now_ms) {
    if (rep[2] >= 0x01u && rep[2] <= 0x03u)
        return false;

    uint8_t cur_mod = rep[0];
    uint8_t cur_keys[EW_HID_MAX_KEYS];
    uint8_t cur_count = 0;
    for (int i = 2; i < EW_HID_REPORT_SIZE; i++) {
        uint8_t k = rep[i];
        if (k < DESK_KEY_A) continue;
        bool dup = false;
        for (int j = 0; j < cur_count; j++) {
            if (cur_keys[j] == k) { dup = true; break; }
        }
        if (!dup && cur_count < EW_HID_MAX_KEYS)
            cur_keys[cur_count++] = k;
    }

    ew_kbd_q_evt_t batch[24];
    int nb = 0;

    uint8_t mod_diff = cur_mod ^ hs->prev_mod;
    if (mod_diff != 0) {
        for (int b = 0; b < 8 && nb < 24; b++) {
            if ((mod_diff & (1u << b)) == 0) continue;
            batch[nb].is_hid  = true;
            batch[nb].hid     = DESK_KEY_LEFTCTRL + (uint32_t)b;
            batch[nb].pressed = (cur_mod & (1u << b)) != 0;
            batch[nb].repeat  = false;
            nb++;
        }
    }
    for (int i = 0; i < hs->prev_count && nb < 24; i++) {
        uint8_t pk = hs->prev_keys[i];
        bool still = false;
        for (int j = 0; j < cur_count; j++) if (cur_keys[j] == pk) { still = true; break; }
        if (!still) {
            batch[nb].is_hid = true; batch[nb].hid = pk;
            batch[nb].pressed = false; batch[nb].repeat = false;
            nb++;
            if (hs->repeat_key == pk) hs->repeat_key = 0;
        }
    }
    for (int i = 0; i < cur_count && nb < 24; i++) {
        uint8_t ck = cur_keys[i];
        bool was = false;
        for (int j = 0; j < hs->prev_count; j++) if (hs->prev_keys[j] == ck) { was = true; break; }
        if (!was) {
            batch[nb].is_hid = true; batch[nb].hid = ck;
            batch[nb].pressed = true; batch[nb].repeat = false;
            nb++;
            if (ew_hid_repeatable(ck)) {
                hs->repeat_key = ck;
                hs->repeat_next_ms = now_ms + EW_KBD_REPEAT_DELAY_MS;
            }
        }
    }

    hs->prev_mod = cur_mod;
    hs->prev_count = cur_count;
    if (cur_count > 0)
        memcpy(hs->prev_keys, cur_keys, cur_count);

    if (nb > 0) {
        pthread_mutex_lock(&g_ew_kbd_lock);
        for (int i = 0; i < nb; i++) ew_kbd_q_push_locked(&batch[i]);
        pthread_cond_signal(&g_ew_kbd_cond);
        pthread_mutex_unlock(&g_ew_kbd_lock);
        return true;
    }
    return false;
}

static void ew_hid_release_all(ew_hid_kbd_t* hs) {
    uint8_t zero[EW_HID_REPORT_SIZE];
    memset(zero, 0, sizeof(zero));
    ew_hid_process_report(hs, zero, desk_os_time_ms());
    hs->repeat_key = 0;
}

static void* ew_kbd_reader_thread(void* arg) {
    (void)arg;
    ew_hid_kbd_t hid_hubs[EW_HID_NUM_HUBS];
    memset(hid_hubs, 0, sizeof(hid_hubs));
    hid_hubs[0].path = "/dev/hid0"; hid_hubs[0].fd = -1;
    hid_hubs[1].path = "/dev/bt0";  hid_hubs[1].fd = -1;

    int fds[4] = { -1, -1, -1, -1 };
    ew_kbd_slot_t dev_slots[4][KEYB_EVT_MAX];
    memset(dev_slots, 0, sizeof(dev_slots));
    bool legacy_held[4][256];
    memset(legacy_held, 0, sizeof(legacy_held));
    int n_legacy_held = 0;
    uint64_t last_probe_ms = 0;
    uint32_t idle_loops = 0;

    for (;;) {
        uint64_t now_ms = desk_os_time_ms();
        if (last_probe_ms == 0 || (now_ms - last_probe_ms) >= 4000u) {
            last_probe_ms = now_ms;
            bool any_open = false;

            for (int h = 0; h < EW_HID_NUM_HUBS; h++) {
                if (hid_hubs[h].fd < 0) {
                    hid_hubs[h].fd = ew_hid_subscribe(hid_hubs[h].path);
                    if (hid_hubs[h].fd >= 0) {
                        slog("deskd: subscribed native HID keyboard stream %s (fd=%d)\n",
                                hid_hubs[h].path, hid_hubs[h].fd);
                        if (fds[h] >= 0) {
                            close(fds[h]);
                            fds[h] = -1;
                            memset(dev_slots[h], 0, sizeof(dev_slots[h]));
                            for (int k = 0; k < 256; k++) {
                                if (legacy_held[h][k]) {
                                    legacy_held[h][k] = false;
                                    n_legacy_held--;
                                }
                            }
                        }
                    }
                }
                if (hid_hubs[h].fd >= 0) any_open = true;
            }

            for (int i = 0; i < 4; i++) {
                if (i < EW_HID_NUM_HUBS && hid_hubs[i].fd >= 0) continue;
                if (fds[i] >= 0) { any_open = true; continue; }
                char path[32];
                snprintf(path, sizeof(path), "/dev/keyb%d", i);
                fds[i] = open(path, O_RDONLY | O_NONBLOCK);
                if (fds[i] >= 0) any_open = true;
            }

            pthread_mutex_lock(&g_ew_kbd_lock);
            if (any_open != g_ew_kbd_rd.any_open) {
                g_ew_kbd_rd.any_open = any_open;
                g_ew_kbd_rd.open_changed = true;
                pthread_cond_signal(&g_ew_kbd_cond);
            }
            pthread_mutex_unlock(&g_ew_kbd_lock);
        }

        bool got = false;
        struct pollfd pfds[EW_HID_NUM_HUBS + 4];
        nfds_t npfds = 0;
        now_ms = desk_os_time_ms();

        for (int h = 0; h < EW_HID_NUM_HUBS; h++) {
            if (hid_hubs[h].fd < 0) continue;
            uint8_t buf[EW_HID_DRAIN_BYTES];
            for (;;) {
                int res = (int)read(hid_hubs[h].fd, buf, sizeof(buf));
                if (res >= EW_HID_REPORT_SIZE) {
                    now_ms = desk_os_time_ms();
                    for (int off = 0; off + EW_HID_REPORT_SIZE <= res; off += EW_HID_REPORT_SIZE) {
                        if (ew_hid_process_report(&hid_hubs[h], buf + off, now_ms)) {
                            got = true;
                            idle_loops = 0;
                        }
                    }
                    if (res < (int)sizeof(buf)) break;
                    continue;
                }
                if (res < 0 && errno != EAGAIN && errno != EINTR) {
                    ew_hid_release_all(&hid_hubs[h]);
                    close(hid_hubs[h].fd);
                    hid_hubs[h].fd = -1;
                }
                break;
            }

            if (hid_hubs[h].fd >= 0 && hid_hubs[h].repeat_key != 0) {
                now_ms = desk_os_time_ms();
                if (now_ms >= hid_hubs[h].repeat_next_ms) {
                    hid_hubs[h].repeat_next_ms = now_ms + EW_KBD_REPEAT_RATE_MS;
                    ew_kbd_q_evt_t rev;
                    memset(&rev, 0, sizeof(rev));
                    rev.is_hid = true; rev.hid = hid_hubs[h].repeat_key;
                    rev.pressed = true; rev.repeat = true;
                    pthread_mutex_lock(&g_ew_kbd_lock);
                    ew_kbd_q_push_locked(&rev);
                    pthread_cond_signal(&g_ew_kbd_cond);
                    pthread_mutex_unlock(&g_ew_kbd_lock);
                    got = true;
                    idle_loops = 0;
                }
            }

            if (hid_hubs[h].fd >= 0) {
                pfds[npfds].fd = hid_hubs[h].fd;
                pfds[npfds].events = POLLIN;
                pfds[npfds].revents = 0;
                npfds++;
            }
        }

        for (int i = 0; i < 4; i++) {
            if (fds[i] < 0) continue;
            pfds[npfds].fd = fds[i];
            pfds[npfds].events = POLLIN;
            pfds[npfds].revents = 0;
            npfds++;

            keyb_evt_t evs[KEYB_EVT_MAX];
            bool reps[KEYB_EVT_MAX];
            int n = ew_kbd_dev_read(fds[i], dev_slots[i], evs, reps, KEYB_EVT_MAX);
            if (n <= 0) continue;
            got = true;
            idle_loops = 0;
            pthread_mutex_lock(&g_ew_kbd_lock);
            for (int k = 0; k < n; k++) {
                ew_kbd_q_evt_t qev;
                memset(&qev, 0, sizeof(qev));
                qev.is_hid = false;
                qev.repeat = reps[k];
                qev.legacy = evs[k];
                ew_kbd_q_push_locked(&qev);
            }
            pthread_cond_signal(&g_ew_kbd_cond);
            pthread_mutex_unlock(&g_ew_kbd_lock);
            for (int k = 0; k < n; k++) {
                bool down = (evs[k].state == KEYB_STATE_PRESS);
                if (legacy_held[i][evs[k].key] != down) {
                    legacy_held[i][evs[k].key] = down;
                    n_legacy_held += down ? 1 : -1;
                }
            }
        }

        if (!got) {
            if (n_legacy_held > 0) {
                if (idle_loops < 300u) idle_loops++;
                desk_os_sleep_us((idle_loops < 125u) ? 2000u : 16000u);
            } else if (npfds > 0) {
                int timeout_ms = 100;
                now_ms = desk_os_time_ms();
                for (int h = 0; h < EW_HID_NUM_HUBS; h++) {
                    if (hid_hubs[h].fd >= 0 && hid_hubs[h].repeat_key != 0) {
                        int rem = (hid_hubs[h].repeat_next_ms > now_ms)
                                ? (int)(hid_hubs[h].repeat_next_ms - now_ms) : 1;
                        if (rem < 1) rem = 1;
                        if (rem < timeout_ms) timeout_ms = rem;
                    }
                }
                if (poll(pfds, npfds, timeout_ms) < 0)
                    desk_os_sleep_us(16000u);
            } else {
                desk_os_sleep_us(16000u);
            }
        }
    }
    return NULL;
}

static void* ew_kbd_thread(void* arg) {
    (void)arg;
    pthread_t rd;
    if (pthread_create(&rd, NULL, ew_kbd_reader_thread, NULL) == 0)
        pthread_detach(rd);

    for (;;) {
        ew_kbd_q_evt_t batch[EW_KBD_Q_MAX];
        int n = 0;
        bool open_changed = false;
        bool any_open = true;

        pthread_mutex_lock(&g_ew_kbd_lock);
        while (g_ew_kbd_rd.count == 0 && !g_ew_kbd_rd.open_changed)
            pthread_cond_wait(&g_ew_kbd_cond, &g_ew_kbd_lock);
        while (g_ew_kbd_rd.count > 0 && n < (int)EW_KBD_Q_MAX) {
            batch[n++] = g_ew_kbd_rd.evts[g_ew_kbd_rd.head];
            g_ew_kbd_rd.head = (g_ew_kbd_rd.head + 1) % EW_KBD_Q_MAX;
            g_ew_kbd_rd.count--;
        }
        if (g_ew_kbd_rd.open_changed) {
            open_changed = true;
            any_open = g_ew_kbd_rd.any_open;
            g_ew_kbd_rd.open_changed = false;
        }
        pthread_mutex_unlock(&g_ew_kbd_lock);

        if (open_changed) {
            pthread_mutex_lock(&g_lock);
            if (any_open != g_has_hw_keyboard) {
                g_has_hw_keyboard = any_open;
                if (!any_open) g_hw_keyboard_active = false;
                ime_push_text_input_state();
            }
            pthread_mutex_unlock(&g_lock);
        }
        if (n > 0) {
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF)
                set_display_power(DESK_POWER_ON, 1);
            for (int k = 0; k < n; k++) {
                if (batch[k].is_hid)
                    handle_hid_key_event(batch[k].hid, batch[k].pressed, batch[k].repeat);
                else
                    ew_handle_legacy_key(&batch[k].legacy, batch[k].repeat);
            }
            pthread_mutex_unlock(&g_lock);
        }
    }
    return NULL;
}

static void* ew_touch_thread(void* arg) {
    (void)arg;
    int fds[2] = { -1, -1 };
    uint64_t last_probe_ms = 0;
    uint32_t idle_loops = 0;
    for (;;) {
        uint64_t now_ms = desk_os_time_ms();
        if (last_probe_ms == 0 || (now_ms - last_probe_ms) >= 4000u) {
            last_probe_ms = now_ms;
            for (int i = 0; i < 2; i++) {
                if (fds[i] >= 0) continue;
                char path[32];
                snprintf(path, sizeof(path), "/dev/touch%d", i);
                fds[i] = open(path, O_RDONLY);
                if (fds[i] >= 0) {
                    pthread_mutex_lock(&g_lock);
                    g_has_touch = true;
                    pthread_mutex_unlock(&g_lock);
                }
            }
        }
        bool any_open = false;
        bool got = false;
        for (int i = 0; i < 2; i++) {
            if (fds[i] < 0) continue;
            any_open = true;
            touch_mt_evt_t raw;
            int r = (int)read(fds[i], &raw, sizeof(raw));
            if (r == (int)sizeof(raw)) {
                got = true;
                idle_loops = 0;
                desk_in_touch_frame_t frame;
                memset(&frame, 0, sizeof(frame));
                frame.x_max = raw.x_max;
                frame.y_max = raw.y_max;
                uint8_t cnt = raw.contact_count;
                if (cnt > DESK_TOUCH_MAX) cnt = DESK_TOUCH_MAX;
                frame.contact_count = cnt;
                for (uint8_t c = 0; c < cnt; c++) {
                    frame.contacts[c].id  = raw.contacts[c].id;
                    frame.contacts[c].tip = raw.contacts[c].tip;
                    frame.contacts[c].x   = raw.contacts[c].x;
                    frame.contacts[c].y   = raw.contacts[c].y;
                }
                pthread_mutex_lock(&g_lock);
                if (g_power_state == DESK_POWER_OFF)
                    set_display_power(DESK_POWER_ON, 1);
                handle_touch_frame(&frame);
                pthread_mutex_unlock(&g_lock);
            } else if (r < 0 && errno != EAGAIN && errno != EWOULDBLOCK) {
                close(fds[i]);
                fds[i] = -1;
            }
        }
        if (!got) {
            if (g_power_state == DESK_POWER_OFF || !any_open) {
                desk_os_sleep_us(100000u);
            } else {
                if (idle_loops < 200u) idle_loops++;
                desk_os_sleep_us((idle_loops < 75u) ? 4000u : 16000u);
            }
        }
    }
    return NULL;
}

/* ---- EwokOS vdevice callbacks --------------------------------------------- */

static int ew_desk_open(vdevice_t* dev, int fd, int from_pid, fsinfo_t* info,
        int oflag, void* p) {
    (void)dev; (void)info; (void)oflag; (void)p;
    if (fd < 0) return -1;
    conn_t* c = desk_core_conn_open(fd, ew_main_pid_of(from_pid));
    return c != NULL ? 0 : -1;
}

static int ew_desk_close(vdevice_t* dev, int fd, int from_pid, ewokos_addr_t node,
        fsinfo_t* fsinfo, void* p) {
    (void)dev; (void)node; (void)fsinfo; (void)p;
    conn_t* c = desk_core_conn_find(fd, ew_main_pid_of(from_pid));
    if (c != NULL)
        desk_core_conn_close(c);
    return 0;
}

static int ew_desk_fcntl(vdevice_t* dev, int fd, int from_pid, fsinfo_t* info,
        int cmd, proto_t* in, proto_t* out, void* p) {
    (void)dev; (void)info; (void)p;
    int main_pid = ew_main_pid_of(from_pid);
    conn_t* c = desk_core_conn_find(fd, main_pid);
    if (c == NULL)
        c = desk_core_conn_open(fd, main_pid);
    if (c == NULL)
        return -1;

    if (cmd == DESK_CNTL_CALL) {
        int32_t sz = 0;
        void* data = in != NULL ? proto_read(in, &sz) : NULL;
        uint8_t* out_buf = (uint8_t*)malloc(DESK_MAX_MSG_SIZE);
        if (out_buf == NULL) return -1;
        uint32_t out_len = desk_core_dispatch_msg(c, data, sz > 0 ? (uint32_t)sz : 0u,
                out_buf, DESK_MAX_MSG_SIZE);
        if (out_len > 0u)
            PF->add(out, out_buf, (int32_t)out_len);
        free(out_buf);
        return 0;
    } else if (cmd == DESK_CNTL_GET_EVT_RING) {
        desk_evt_ring_info_t ri;
        int rfd = -1, wfd = -1;
        if (desk_core_get_evt_ring(c, &ri, &rfd, &wfd)) {
            PF->add(out, &ri, sizeof(ri));
            return 0;
        }
        return -1;
    } else if (cmd == DESK_CNTL_GET_EVT_NODE) {
        desk_evt_ring_info_t ri;
        int rfd = -1, wfd = -1;
        if (desk_core_get_evt_ring(c, &ri, &rfd, &wfd)) {
            PF->addi(out, (int32_t)ri.evt_node);
            return 0;
        }
        return -1;
    }
    return -1;
}

static char* ew_desk_dev_cmd(vdevice_t* dev, int from_pid, int argc, char** argv, void* p) {
    (void)dev; (void)from_pid; (void)p;
    return desk_core_dev_cmd(argc, argv);
}

static int ew_desk_step(vdevice_t* dev, void* p) {
    (void)dev; (void)p;
    return desk_core_compositor_step();
}

static int ew_desk_mounted(vdevice_t* dev, ewokos_addr_t node, void* p) {
    (void)dev; (void)node; (void)p;
    pthread_t t;
    if (pthread_create(&t, NULL, ew_mouse_thread, NULL) == 0)
        pthread_detach(t);
    if (pthread_create(&t, NULL, ew_kbd_thread, NULL) == 0)
        pthread_detach(t);
    const char* no_native_touch = getenv("DESK_NO_NATIVE_TOUCH");
    if (no_native_touch != NULL && no_native_touch[0] != '\0' &&
            strcmp(no_native_touch, "0") != 0) {
        g_has_touch = true;
        desk_os_log("deskd: native touch reader disabled (DESK_NO_NATIVE_TOUCH)\n");
    } else {
        if (pthread_create(&t, NULL, ew_touch_thread, NULL) == 0)
            pthread_detach(t);
    }
    desk_os_log("deskd: mounted %s\n", DESK_DEV_PATH);
    return 0;
}

int desk_be_run(void) {
    vdevice_t dev;
    memset(&dev, 0, sizeof(dev));
    strcpy(dev.desc, "desk");
    dev.open = ew_desk_open;
    dev.close = ew_desk_close;
    dev.fcntl = ew_desk_fcntl;
    dev.cmd = ew_desk_dev_cmd;
    dev.mounted = ew_desk_mounted;
    dev.loop_step = ew_desk_step;
    return device_run(&dev, DESK_DEV_PATH,
            FS_TYPE_CHAR | FS_TYPE_ANNOUNIMOUS, 0666, true);
}
