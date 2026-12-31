/* desk_backend.h — Pluggable OS backend interface for deskd.
 *
 * Isolates all OS-specific facilities behind one minimal contract so deskd's
 * compositor, window manager, protocol v1.3 dispatcher, input router, gesture
 * recognizer, and animation engine remain 100% OS-agnostic:
 *
 *   drivers/deskd/backends/ewokos/backend_ewokos.c :
 *       EwokOS /dev/desk vdevice + libdisplayman + /dev/g2d + /dev/mouse|hid|keyb|touch
 *   drivers/deskd/backends/linux/backend_linux.c   :
 *       Linux /dev/fb0 (or headless) + evdev + AF_UNIX SCM_RIGHTS + eventfd/pipe
 *   (future OSes: macOS Cocoa/IOSurface, FreeBSD, Fuchsia, Web/Canvas...)
 */
#ifndef DESKD_BACKEND_H
#define DESKD_BACKEND_H

#include <stdbool.h>
#include <stdint.h>

#include <desk/desk.h>

/* ---- OS-neutral input event structures ------------------------------------ */

enum {
    DESK_IN_PTR_MOVE = 0,
    DESK_IN_PTR_DOWN = 1,
    DESK_IN_PTR_UP   = 2
};

typedef struct desk_in_pointer {
    bool     is_abs;   /* true: x/y in [0..32767] physical display space; false: rel delta */
    int32_t  x;
    int32_t  y;
    uint32_t button;   /* DESK_BTN_LEFT / RIGHT / MIDDLE / ... or 0 */
    uint8_t  state;    /* DESK_IN_PTR_MOVE / DOWN / UP */
    int32_t  wheel_v;  /* normalized: +DESK_AXIS_UNIT = scroll down, -DESK_AXIS_UNIT = up */
    int32_t  wheel_h;  /* normalized: +DESK_AXIS_UNIT = scroll right, -DESK_AXIS_UNIT = left */
} desk_in_pointer_t;

typedef struct desk_in_touch_contact {
    uint8_t  id;
    uint8_t  tip;
    uint16_t x;
    uint16_t y;
} desk_in_touch_contact_t;

typedef struct desk_in_touch_frame {
    uint16_t x_max;
    uint16_t y_max;
    uint8_t  contact_count;
    desk_in_touch_contact_t contacts[DESK_TOUCH_MAX];
} desk_in_touch_frame_t;

/* ---- OS-neutral display scan-out surface descriptor ----------------------- */

typedef struct desk_be_display_info {
    uint32_t* buffer;        /* ARGB8888/XRGB8888 scan-out buffer (or NULL if indirect) */
    int32_t   w;
    int32_t   h;
    int32_t   stride_px;
    int32_t   shm_id;        /* EwokOS display SHM id for optional G2D blit (-1 if N/A) */
    bool      direct_cached; /* true if composing directly into `buffer` is fast & cached */
} desk_be_display_info_t;

/* ---- Display & optional 2D hardware accelerator hooks --------------------- */

void desk_be_gpu_probe(bool* g2d_avail, bool* blit_ok,
                       uint32_t* gpu_ver, uint32_t* gpu_clk, bool* pgl3d);

bool desk_be_display_open(desk_be_display_info_t* out);
void desk_be_display_close(void);
/* Switches the physical scan-out mode. Always fills `out` with the scan-out
 * state in effect on return, INCLUDING on failure: a backend may have replaced
 * the buffer or landed in another mode, and the caller must stop using the old
 * one. out->buffer == NULL means no scan-out buffer is mapped any more. */
bool desk_be_display_set_mode(int32_t w, int32_t h, desk_be_display_info_t* out);
bool desk_be_display_busy(void);
int  desk_be_display_flush(const desk_rect_t* rects, uint32_t nrects, bool flush_all);

/* Optional GPU DMA SHM + 2D blit (no-op / returns false on non-G2D backends). */
bool desk_be_g2d_shm_alloc(uint32_t bytes, int32_t* out_shm_id,
                           uint32_t** out_px, uint64_t* out_phy);
void desk_be_g2d_shm_free(int32_t shm_id, void* ptr);
/* Returns 0 on success, -1 to fall back to CPU for this blit, -2 to disable G2D permanently. */
int  desk_be_g2d_blit(int32_t dst_shm, uint32_t dst_w, uint32_t dst_h,
                      int32_t src_shm, uint32_t src_w, uint32_t src_h,
                      int32_t sx, int32_t sy, int32_t dx, int32_t dy,
                      int32_t bw, int32_t bh, bool alpha);

/* ---- Per-connection transport / wakeup / credential hooks ----------------- */

struct conn;
typedef struct conn conn_t;

void desk_be_conn_fill_cred(conn_t* c, int raw_pid);
bool desk_be_conn_wake_init(conn_t* c);
void desk_be_conn_wake_signal(conn_t* c);
void desk_be_conn_wake_destroy(conn_t* c);

/* Attach an OS file descriptor (e.g. memfd/shm fd) to the active RPC reply.
 * No-op on backends that exchange global numeric SHM IDs (EwokOS). */
void desk_be_reply_attach_fd(conn_t* c, int fd);

/* ---- Backend server main loop --------------------------------------------- */

/* Runs the OS-specific IPC transport, input readers, and compositor loop
 * (calling desk_core_* callbacks below). Returns exit code for main(). */
int  desk_be_run(void);

/* ---- Core callbacks invoked by backends ----------------------------------- */

conn_t* desk_core_conn_open(int fd, int raw_pid);
conn_t* desk_core_conn_find(int fd, int raw_pid);
void    desk_core_conn_close(conn_t* c);

/* Processes one raw framed Desk Protocol request (header + payload) and writes
 * the complete framed reply (header + payload) into `out_buf`. Returns reply
 * byte length (> 0), or 0 on allocation failure. Caller must NOT hold g_lock. */
uint32_t desk_core_dispatch_msg(conn_t* c, const void* in_buf, uint32_t in_len,
                                uint8_t* out_buf, uint32_t out_cap);

/* Ensures the client's event ring exists and fills ring_info; caller must NOT hold g_lock. */
bool    desk_core_get_evt_ring(conn_t* c, desk_evt_ring_info_t* out_info,
                               int* out_ring_fd, int* out_wake_fd);

/* Executes one compositor step (animation tick, damage compose, flush, pacing). */
int     desk_core_compositor_step(void);

/* Executes a runtime diagnostic command ("stat", "list", "bufs", "mem", ...).
 * Returns heap-allocated string (caller frees). */
char*   desk_core_dev_cmd(int argc, char** argv);

/* Core input handlers (caller holds g_lock). */
void    handle_pointer_event(const desk_in_pointer_t* ev);
void    handle_hid_key_event(uint32_t hid, bool pressed, bool repeat);
void    handle_touch_frame(const desk_in_touch_frame_t* frame);

#endif /* DESKD_BACKEND_H */
