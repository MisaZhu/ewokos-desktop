/* ewok_sokol_shim.c — ABI layout verification & EwokOS native X desktop
 * (libx / xwin) window fallback for pure-Rust Sokol applications.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#include "sokol/sokol_desk.h"
#include "sokol/sokol_math.h"
#include "sokol/sokol_scene.h"

/* Compile-time ABI checks mirrored in rust/ewok-sokol/src/lib.rs */
_Static_assert(sizeof(sm_vec3_t) == 12, "sm_vec3_t size mismatch");
_Static_assert(sizeof(sm_mat4_t) == 64, "sm_mat4_t size mismatch");
_Static_assert(sizeof(ssc_vertex_t) == 44, "ssc_vertex_t size mismatch");
_Static_assert(sizeof(ssc_light_t) == 32, "ssc_light_t size mismatch");
_Static_assert(sizeof(ssc_camera_t) == 48, "ssc_camera_t size mismatch");
_Static_assert(sizeof(ssc_material_t) == 64, "ssc_material_t size mismatch");
_Static_assert(sizeof(ssc_node_t) == 184, "ssc_node_t size mismatch");
_Static_assert(sizeof(ssc_mesh_t) == 80, "ssc_mesh_t size mismatch");
_Static_assert(SSC_MAX_LIGHTS == 16, "SSC_MAX_LIGHTS mismatch");
_Static_assert(SSC_MAX_NODES == 2048, "SSC_MAX_NODES mismatch");

/* ---- EwokOS native X desktop (`libx` / `/dev/x`) fallback runner --------- */
/* Allows the same pure-Rust Sokol app binary in `/apps/<slug>/<slug>` to run
 * natively under BOTH `ewokos-desktop` (`/dev/desk`) AND EwokOS X desktop
 * (`/dev/x`, launched via `xapps`). */

typedef void (*ewok_xwin_frame_cb_t)(void* user, uint32_t* pixels, uint32_t w, uint32_t h, int32_t shm_id);
typedef void (*ewok_xwin_drag_cb_t)(void* user, int32_t dx, int32_t dy);
typedef void (*ewok_xwin_key_cb_t)(void* user, int32_t ch);
typedef void (*ewok_xwin_wheel_cb_t)(void* user, int32_t delta);

#if defined(DESK_OS_EWOKOS) && defined(EWOK_SOKOL_WITH_XWIN)
#include <unistd.h>
#include <graph/graph.h>
#include <mouse/mouse.h>
#include <x/x.h>
#include <x/xwin.h>

typedef struct {
    void*                user;
    ewok_xwin_frame_cb_t on_frame;
    ewok_xwin_drag_cb_t  on_drag;
    ewok_xwin_key_cb_t   on_key;
    ewok_xwin_wheel_cb_t on_wheel;
    bool                 dragging;
    bool                 closed;
    int32_t              drag_x;
    int32_t              drag_y;
} ewok_xbridge_t;

static ewok_xbridge_t g_xb;

static void xb_on_repaint(xwin_t* xwin, graph_t* g) {
    (void)xwin;
    if (!g || !g->buffer || g->w <= 0 || g->h <= 0 || !g_xb.on_frame) return;
    g_xb.on_frame(g_xb.user, (uint32_t*)g->buffer, (uint32_t)g->w, (uint32_t)g->h, g->shm_id);
}

static void xb_on_event(xwin_t* xwin, xevent_t* ev) {
    if (!ev) return;
    if (ev->type == XEVT_WIN && ev->value.window.event == XEVT_WIN_CLOSE) {
        g_xb.closed = true;
        xwin_close(xwin);
        return;
    }
    if (ev->type == XEVT_MOUSE) {
        gpos_t pos = xwin_get_inside_pos(xwin, ev->value.mouse.x, ev->value.mouse.y);
        if (ev->state == MOUSE_STATE_DOWN) {
            if (ev->value.mouse.button == MOUSE_BUTTON_SCROLL_UP) {
                if (g_xb.on_wheel) g_xb.on_wheel(g_xb.user, -1);
                return;
            }
            if (ev->value.mouse.button == MOUSE_BUTTON_SCROLL_DOWN) {
                if (g_xb.on_wheel) g_xb.on_wheel(g_xb.user, 1);
                return;
            }
            g_xb.dragging = true;
            g_xb.drag_x = pos.x;
            g_xb.drag_y = pos.y;
        } else if (ev->state == MOUSE_STATE_DRAG || (ev->state == MOUSE_STATE_MOVE && g_xb.dragging)) {
            if (g_xb.dragging) {
                int32_t dx = pos.x - g_xb.drag_x;
                int32_t dy = pos.y - g_xb.drag_y;
                g_xb.drag_x = pos.x;
                g_xb.drag_y = pos.y;
                if ((dx != 0 || dy != 0) && g_xb.on_drag) g_xb.on_drag(g_xb.user, dx, dy);
            }
        } else if (ev->state == MOUSE_STATE_UP) {
            g_xb.dragging = false;
        }
        return;
    }
    if (ev->type == XEVT_IM && ev->state == XIM_STATE_PRESS) {
        int32_t ch = ev->value.im.value;
        if (ch == 'q' || ch == 'Q' || ch == 27) {
            g_xb.closed = true;
            xwin_close(xwin);
            return;
        }
        if (g_xb.on_key) g_xb.on_key(g_xb.user, ch);
    }
}

static void xb_on_loop(void* p) {
    xwin_t* xwin = (xwin_t*)p;
    if (g_xb.closed) return;
    uint64_t t0 = sdesk_now_us();
    xwin_repaint(xwin);
    uint64_t spent = sdesk_now_us() - t0;
    if (spent < 14000ull) {
        usleep((uint32_t)(14000ull - spent));
    }
}

int ewok_sokol_run_xwin(
    const char* title,
    uint32_t req_w,
    uint32_t req_h,
    void* user,
    ewok_xwin_frame_cb_t on_frame,
    ewok_xwin_drag_cb_t on_drag,
    ewok_xwin_key_cb_t on_key,
    ewok_xwin_wheel_cb_t on_wheel
) {
    memset(&g_xb, 0, sizeof(g_xb));
    g_xb.user = user;
    g_xb.on_frame = on_frame;
    g_xb.on_drag = on_drag;
    g_xb.on_key = on_key;
    g_xb.on_wheel = on_wheel;

    x_t x;
    x_init(&x, NULL);
    int32_t w = x_hidpi_size((int32_t)req_w);
    int32_t h = x_hidpi_size((int32_t)req_h);
    int32_t wx = x_hidpi_size(48);
    int32_t wy = x_hidpi_size(48);
    xscreen_info_t scr;
    memset(&scr, 0, sizeof(scr));
    if (x_screen_info(&scr, 0) == 0 && scr.size.w > 0 && scr.size.h > 0) {
        if (w > scr.size.w - x_hidpi_size(40)) w = scr.size.w - x_hidpi_size(40);
        if (h > scr.size.h - x_hidpi_size(100)) h = scr.size.h - x_hidpi_size(100);
        wx = (scr.size.w - w) / 2;
        wy = (scr.size.h - h) / 2;
        if (wx < 0) wx = 0;
        if (wy < x_hidpi_size(28)) wy = x_hidpi_size(28);
    }
    if (w < 320) w = 320;
    if (h < 220) h = 220;

    x.on_loop = xb_on_loop;
    xwin_t* xwin = xwin_open(&x, -1, wx, wy, w, h, title ? title : "Sokol Rust", XWIN_STYLE_NORMAL);
    if (!xwin) return -1;
    xwin->on_event = xb_on_event;
    xwin->on_repaint = xb_on_repaint;
    xwin_set_visible(xwin, true);
    x_run(&x, xwin);
    xwin_destroy(xwin);
    return 0;
}
#else
int ewok_sokol_run_xwin(
    const char* title,
    uint32_t req_w,
    uint32_t req_h,
    void* user,
    ewok_xwin_frame_cb_t on_frame,
    ewok_xwin_drag_cb_t on_drag,
    ewok_xwin_key_cb_t on_key,
    ewok_xwin_wheel_cb_t on_wheel
) {
    (void)title; (void)req_w; (void)req_h; (void)user;
    (void)on_frame; (void)on_drag; (void)on_key; (void)on_wheel;
    return -1;
}
#endif
