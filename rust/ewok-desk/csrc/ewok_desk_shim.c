/* ewok_desk_shim.c — Flat, ABI-stable C shim over `libdesk` for standalone
 * zero-NSH native Rust GUI applications (`rust/ewok-desk`).
 *
 * Works identically on:
 *   - Native EwokOS AArch64 (`DESK_OS_EWOKOS=1`)
 *   - Unkernel / Linux musl POSIX (`libdesk` POSIX transport)
 *   - Host macOS / Linux (`deskd_host` tests)
 */
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#include <desk/client.h>
#include <desk/desk.h>

/* ---- Flat POD structs shared 1:1 with Rust `#[repr(C)]` ------------------- */

typedef struct {
    uint32_t width;
    uint32_t height;
    uint32_t rotation;
    uint32_t scale;      /* x1000 (1000 = 1.0x) */
    uint32_t refresh_hz;
    uint32_t shape_type;
    int32_t  safe_x;
    int32_t  safe_y;
    int32_t  safe_w;
    int32_t  safe_h;
} ewok_desk_display_t;

typedef struct {
    uint32_t generation;
    uint32_t color_scheme; /* 0 = light, 1 = dark */
    uint32_t accent_argb;
    uint32_t name_len;
    char     name[DESK_MAX_THEME_NAME];
} ewok_desk_theme_t;

typedef struct {
    int32_t  win_id;
    int32_t  x;
    int32_t  y;
    uint32_t width;
    uint32_t height;
    uint32_t state;
    uint32_t flags;
    uint32_t epoch;
} ewok_desk_win_conf_t;

typedef struct {
    uint16_t evt_type;
    uint16_t hdr_flags;
    int32_t  win_id;
    int32_t  i0;
    int32_t  i1;
    int32_t  i2;
    int32_t  i3;
    uint32_t u0;
    uint32_t u1;
    uint32_t u2;
    uint32_t u3;
    uint32_t text_len;
    char     text[DESK_MAX_TEXT_INPUT];
} ewok_desk_event_t;

/* ---- Connection ----------------------------------------------------------- */

desk_conn_t* ewok_desk_connect(const char* dev_path) {
    return desk_connect(dev_path);
}

void ewok_desk_disconnect(desk_conn_t* c) {
    if (c != NULL) desk_disconnect(c);
}

int32_t ewok_desk_get_display(desk_conn_t* c, uint32_t index, ewok_desk_display_t* out) {
    if (c == NULL || out == NULL) return DESK_ERR_INVAL;
    desk_display_t d;
    memset(&d, 0, sizeof(d));
    int32_t rc = desk_get_display(c, index, &d);
    if (rc != DESK_OK) return rc;
    desk_rect_t safe;
    desk_display_safe_rect(&d, &safe);
    out->width      = d.width;
    out->height     = d.height;
    out->rotation   = d.rotation;
    out->scale      = d.scale;
    out->refresh_hz = d.refresh_hz;
    out->shape_type = d.shape.type;
    out->safe_x     = safe.x;
    out->safe_y     = safe.y;
    out->safe_w     = safe.w;
    out->safe_h     = safe.h;
    return DESK_OK;
}

int32_t ewok_desk_get_theme(desk_conn_t* c, ewok_desk_theme_t* out) {
    if (c == NULL || out == NULL) return DESK_ERR_INVAL;
    desk_rep_get_theme_t rep;
    memset(&rep, 0, sizeof(rep));
    int32_t rc = desk_get_theme(c, &rep);
    if (rc != DESK_OK) return rc;
    out->generation   = rep.generation;
    out->color_scheme = rep.color_scheme;
    out->accent_argb  = rep.accent_argb;
    size_t len = strnlen(rep.theme_name, DESK_MAX_THEME_NAME);
    out->name_len = (uint32_t)len;
    memset(out->name, 0, sizeof(out->name));
    memcpy(out->name, rep.theme_name, len);
    return DESK_OK;
}

/* ---- Surface -------------------------------------------------------------- */

desk_surface_t* ewok_desk_surface_create(desk_conn_t* c, uint32_t w, uint32_t h, uint32_t flags) {
    if (c == NULL || w == 0 || h == 0) return NULL;
    desk_surface_t* s = (desk_surface_t*)calloc(1, sizeof(desk_surface_t));
    if (s == NULL) return NULL;
    if (desk_surface_create(c, w, h, flags, s) != DESK_OK) {
        free(s);
        return NULL;
    }
    return s;
}

void ewok_desk_surface_destroy(desk_conn_t* c, desk_surface_t* s) {
    if (s == NULL) return;
    if (c != NULL) {
        (void)desk_surface_destroy(c, s);
    }
    free(s);
}

int32_t ewok_desk_surface_id(const desk_surface_t* s) {
    return s != NULL ? s->id : -1;
}

uint32_t ewok_desk_surface_width(const desk_surface_t* s) {
    return s != NULL ? s->width : 0u;
}

uint32_t ewok_desk_surface_height(const desk_surface_t* s) {
    return s != NULL ? s->height : 0u;
}

uint32_t ewok_desk_surface_stride(const desk_surface_t* s) {
    return s != NULL ? s->stride : 0u;
}

uint32_t* ewok_desk_surface_pixels(desk_surface_t* s) {
    return s != NULL ? (uint32_t*)s->pixels : NULL;
}

int32_t ewok_desk_surface_commit(desk_conn_t* c, desk_surface_t* s,
                                 const desk_rect_t* damage, uint32_t damage_count) {
    if (c == NULL || s == NULL) return DESK_ERR_INVAL;
    return desk_surface_commit(c, s, damage, damage_count);
}

/* ---- Window --------------------------------------------------------------- */

int32_t ewok_desk_win_create(desk_conn_t* c, const desk_surface_t* s,
                             uint32_t type, uint32_t flags,
                             int32_t x, int32_t y,
                             const char* title, const char* app_id,
                             ewok_desk_win_conf_t* out_conf) {
    if (c == NULL || s == NULL || out_conf == NULL) return DESK_ERR_INVAL;
    desk_win_configure_t conf;
    memset(&conf, 0, sizeof(conf));
    int32_t rc = desk_win_create(c, s, type, flags, x, y, title, app_id, &conf);
    if (rc != DESK_OK) return rc;
    out_conf->win_id = conf.win_id;
    out_conf->x      = conf.x;
    out_conf->y      = conf.y;
    out_conf->width  = (uint32_t)(conf.width > 0 ? conf.width : 0);
    out_conf->height = (uint32_t)(conf.height > 0 ? conf.height : 0);
    out_conf->state  = conf.state;
    out_conf->flags  = conf.flags;
    out_conf->epoch  = conf.epoch;
    return DESK_OK;
}

int32_t ewok_desk_win_destroy(desk_conn_t* c, int32_t win_id) {
    return (c != NULL) ? desk_win_destroy(c, win_id) : DESK_ERR_INVAL;
}

int32_t ewok_desk_win_show(desk_conn_t* c, int32_t win_id, uint32_t show) {
    return (c != NULL) ? desk_win_show(c, win_id, show != 0u) : DESK_ERR_INVAL;
}

int32_t ewok_desk_win_set_title(desk_conn_t* c, int32_t win_id, const char* title) {
    return (c != NULL) ? desk_win_set_title(c, win_id, title) : DESK_ERR_INVAL;
}

int32_t ewok_desk_win_set_flags(desk_conn_t* c, int32_t win_id, uint32_t flags) {
    return (c != NULL) ? desk_win_set_flags(c, win_id, flags) : DESK_ERR_INVAL;
}

int32_t ewok_desk_win_set_surface(desk_conn_t* c, int32_t win_id, const desk_surface_t* s) {
    if (c == NULL) return DESK_ERR_INVAL;
    return desk_win_set_surface(c, win_id, s != NULL ? s->id : 0);
}

int32_t ewok_desk_win_ack_configure(desk_conn_t* c, int32_t win_id, uint32_t epoch) {
    return (c != NULL) ? desk_win_ack_configure(c, win_id, epoch) : DESK_ERR_INVAL;
}

int32_t ewok_desk_win_set_size_hints(desk_conn_t* c, int32_t win_id,
                                     int32_t min_w, int32_t min_h,
                                     int32_t max_w, int32_t max_h,
                                     int32_t step_w, int32_t step_h) {
    if (c == NULL) return DESK_ERR_INVAL;
    return desk_win_set_size_hints(c, win_id, min_w, min_h, max_w, max_h, step_w, step_h);
}

int32_t ewok_desk_win_raise(desk_conn_t* c, int32_t win_id) {
    return (c != NULL) ? desk_win_raise(c, win_id) : DESK_ERR_INVAL;
}

int32_t ewok_desk_win_request_focus(desk_conn_t* c, int32_t win_id) {
    return (c != NULL) ? desk_win_request_focus(c, win_id) : DESK_ERR_INVAL;
}

/* ---- Clipboard & notifications -------------------------------------------- */

int32_t ewok_desk_clipboard_set(desk_conn_t* c, const char* mime,
                                const uint8_t* data, uint32_t len) {
    if (c == NULL) return DESK_ERR_INVAL;
    return desk_clipboard_set(c, mime, data, len);
}

int32_t ewok_desk_clipboard_get(desk_conn_t* c, const char* mime,
                                uint8_t* out_data, uint32_t cap, uint32_t* out_len) {
    if (c == NULL) return DESK_ERR_INVAL;
    return desk_clipboard_get(c, mime, out_data, cap, out_len);
}

int32_t ewok_desk_notify(desk_conn_t* c, uint32_t flags,
                         const char* title, const char* body, uint32_t* out_id) {
    if (c == NULL) return DESK_ERR_INVAL;
    return desk_notify(c, flags, title, body, out_id);
}

/* ---- Events --------------------------------------------------------------- */

static void unpack_event(const desk_event_t* ev, ewok_desk_event_t* out) {
    memset(out, 0, sizeof(*out));
    out->evt_type  = ev->hdr.type;
    out->hdr_flags = ev->hdr.flags;

    switch (ev->hdr.type) {
    case DESK_EVT_WIN_CONFIGURE:
        out->win_id = ev->u.win_configure.conf.win_id;
        out->i0 = ev->u.win_configure.conf.x;
        out->i1 = ev->u.win_configure.conf.y;
        out->i2 = ev->u.win_configure.conf.width;
        out->i3 = ev->u.win_configure.conf.height;
        out->u0 = ev->u.win_configure.conf.state;
        out->u1 = ev->u.win_configure.conf.flags;
        out->u2 = ev->u.win_configure.conf.epoch;
        break;
    case DESK_EVT_WIN_CLOSE:
    case DESK_EVT_WIN_FOCUS_IN:
    case DESK_EVT_WIN_FOCUS_OUT:
    case DESK_EVT_POINTER_LEAVE:
        out->win_id = ev->u.win_simple.win_id;
        out->u0     = ev->u.win_simple.value;
        break;
    case DESK_EVT_WIN_STATE:
        out->win_id = ev->u.win_state.win_id;
        out->u0     = ev->u.win_state.state;
        out->u1     = ev->u.win_state.epoch;
        break;
    case DESK_EVT_FRAME_DONE:
        out->win_id = ev->u.frame_done.win_id;
        out->u0     = ev->u.frame_done.frame_id;
        out->u1     = ev->u.frame_done.presentation_us;
        break;
    case DESK_EVT_POINTER_ENTER:
        out->win_id = ev->u.pointer_enter.win_id;
        out->i0     = ev->u.pointer_enter.x;
        out->i1     = ev->u.pointer_enter.y;
        break;
    case DESK_EVT_POINTER_MOTION:
        out->win_id = ev->u.pointer_motion.win_id;
        out->i0     = ev->u.pointer_motion.x;
        out->i1     = ev->u.pointer_motion.y;
        out->i2     = ev->u.pointer_motion.dx;
        out->i3     = ev->u.pointer_motion.dy;
        out->u0     = ev->u.pointer_motion.modifiers;
        break;
    case DESK_EVT_POINTER_BUTTON:
        out->win_id = ev->u.pointer_button.win_id;
        out->i0     = ev->u.pointer_button.x;
        out->i1     = ev->u.pointer_button.y;
        out->u0     = ev->u.pointer_button.button;
        out->u1     = ev->u.pointer_button.buttons;
        out->u2     = ev->u.pointer_button.modifiers;
        break;
    case DESK_EVT_POINTER_AXIS:
        out->win_id = ev->u.pointer_axis.win_id;
        out->i0     = ev->u.pointer_axis.x;
        out->i1     = ev->u.pointer_axis.y;
        out->i2     = ev->u.pointer_axis.value;
        out->u0     = ev->u.pointer_axis.axis;
        out->u1     = ev->u.pointer_axis.modifiers;
        break;
    case DESK_EVT_KEY_PRESS:
    case DESK_EVT_KEY_RELEASE:
        out->win_id = ev->u.key.win_id;
        out->u0     = ev->u.key.keycode;
        out->u1     = ev->u.key.modifiers;
        out->u2     = ev->u.key.repeat;
        break;
    case DESK_EVT_TEXT_INPUT: {
        out->win_id = ev->u.text_input.win_id;
        uint32_t len = ev->u.text_input.len;
        if (len > DESK_MAX_TEXT_INPUT) len = DESK_MAX_TEXT_INPUT;
        out->text_len = len;
        if (len > 0) memcpy(out->text, ev->u.text_input.text, len);
        break;
    }
    case DESK_EVT_TOUCH_DOWN:
    case DESK_EVT_TOUCH_MOTION:
    case DESK_EVT_TOUCH_UP:
    case DESK_EVT_TOUCH_CANCEL:
        out->win_id = ev->u.touch.win_id;
        out->i0     = ev->u.touch.x;
        out->i1     = ev->u.touch.y;
        out->i2     = ev->u.touch.slot;
        out->i3     = ev->u.touch.id;
        out->u0     = ev->u.touch.pressure;
        break;
    case DESK_EVT_DISPLAY_CHANGED:
        out->u0 = ev->u.display_changed.display_index;
        out->u1 = ev->u.display_changed.changed_mask;
        out->u2 = ev->u.display_changed.width;
        out->u3 = ev->u.display_changed.height;
        out->i0 = (int32_t)ev->u.display_changed.scale;
        out->i1 = (int32_t)ev->u.display_changed.rotation;
        break;
    case DESK_EVT_THEME_CHANGED:
        out->u0 = ev->u.theme_changed.generation;
        out->u1 = ev->u.theme_changed.color_scheme;
        out->u2 = ev->u.theme_changed.accent_argb;
        break;
    case DESK_EVT_WIN_LIFECYCLE:
        out->win_id = ev->u.win_lifecycle.win_id;
        out->u0     = ev->u.win_lifecycle.state;
        out->u1     = ev->u.win_lifecycle.reason;
        break;
    default:
        break;
    }
}

int32_t ewok_desk_peek_event(desk_conn_t* c, ewok_desk_event_t* out) {
    if (c == NULL || out == NULL) return -1;
    desk_event_t ev;
    if (!desk_peek_event(c, &ev)) return 0;
    unpack_event(&ev, out);
    return 1;
}

int32_t ewok_desk_wait_event(desk_conn_t* c, ewok_desk_event_t* out, int32_t timeout_ms) {
    if (c == NULL || out == NULL) return -1;
    desk_event_t ev;
    int rc = desk_wait_event(c, &ev, (int)timeout_ms);
    if (rc <= 0) return (int32_t)rc;
    unpack_event(&ev, out);
    return 1;
}
