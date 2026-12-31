/* cmd_window.c — Native deskd window management via libdesk.a. */
#include "ewok.h"

#include <stdlib.h>
#include <string.h>

#ifdef EWOK_HAVE_LIBDESK
#include <desk/client.h>

static const char* win_state_name(uint32_t s) {
    switch (s) {
    case DESK_WIN_STATE_NORMAL:     return "normal";
    case DESK_WIN_STATE_MINIMIZED:  return "minimized";
    case DESK_WIN_STATE_MAXIMIZED:  return "maximized";
    case DESK_WIN_STATE_FULLSCREEN: return "fullscreen";
    default:                        return "unknown";
    }
}

static const char* win_type_name(uint32_t t) {
    switch (t) {
    case DESK_WIN_TYPE_NORMAL:       return "normal";
    case DESK_WIN_TYPE_DIALOG:       return "dialog";
    case DESK_WIN_TYPE_POPUP:        return "popup";
    case DESK_WIN_TYPE_PANEL:        return "panel";
    case DESK_WIN_TYPE_DESKTOP:      return "desktop";
    case DESK_WIN_TYPE_TOOLTIP:      return "tooltip";
    case DESK_WIN_TYPE_NOTIFICATION: return "notification";
    case DESK_WIN_TYPE_WIDGET:       return "widget";
    default:                         return "other";
    }
}

static bool parse_win_id(const ewok_ctx_t* ctx, int idx, int32_t* out) {
    if (ctx->npos <= idx) return false;
    char* end = NULL;
    long v = strtol(ctx->pos[idx], &end, 10);
    if (!end || *end != '\0' || v < 0) return false;
    *out = (int32_t)v;
    return true;
}

int cmd_window_list(const ewok_ctx_t* ctx) {
    desk_conn_t* dc = desk_connect(NULL);
    if (!dc) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_unavailable",
                      "failed to connect to deskd", NULL);
        return EWOK_EXIT_RUNTIME;
    }

    desk_win_info_t wins[DESK_WIN_LIST_MAX_COUNT];
    uint32_t total = 0;
    uint32_t filter = ctx->all_mode ? DESK_WIN_LIST_INCLUDE_ALL : 0u;
    if (desk_win_list(dc, 0, DESK_WIN_LIST_MAX_COUNT, filter, wins,
                      DESK_WIN_LIST_MAX_COUNT, &total) != 0) {
        desk_disconnect(dc);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_error",
                      "desk_win_list() failed", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    uint32_t count = (total > DESK_WIN_LIST_MAX_COUNT) ? DESK_WIN_LIST_MAX_COUNT : total;

    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '[');

    const char* hdrs[] = { "ID", "TITLE", "APP_ID", "TYPE", "STATE", "BOUNDS", "FOCUS" };
    ewok_tbl_t tbl;
    ewok_tbl_init(&tbl, 7, hdrs);

    for (uint32_t i = 0; i < count; i++) {
        char title[128] = {0}, app_id[128] = {0};
        uint32_t tlen = 0, alen = 0;
        (void)desk_win_get_text(dc, wins[i].win_id, 0, title, sizeof(title), &tlen);
        (void)desk_win_get_text(dc, wins[i].win_id, 1, app_id, sizeof(app_id), &alen);
        if (i > 0) jbuf_putc(&jb, ',');
        jbuf_putc(&jb, '{');
        jbuf_json_kv_int(&jb, "id", wins[i].win_id, false);
        jbuf_json_kv_str(&jb, "title", title, true);
        jbuf_json_kv_str(&jb, "appId", app_id, true);
        jbuf_json_kv_str(&jb, "type", win_type_name(wins[i].type), true);
        jbuf_json_kv_str(&jb, "state", win_state_name(wins[i].state), true);
        jbuf_json_kv_bool(&jb, "focused", wins[i].focused != 0, true);
        jbuf_json_kv_bool(&jb, "mapped", wins[i].mapped != 0, true);
        jbuf_json_kv_int(&jb, "z", wins[i].z, true);
        jbuf_printf(&jb, ",\"bounds\":{\"x\":%d,\"y\":%d,\"w\":%d,\"h\":%d}}",
                    wins[i].x, wins[i].y, wins[i].w, wins[i].h);

        char id_s[16], bnd_s[48];
        snprintf(id_s, sizeof(id_s), "%d", wins[i].win_id);
        snprintf(bnd_s, sizeof(bnd_s), "%d,%d %dx%d",
                 wins[i].x, wins[i].y, wins[i].w, wins[i].h);
        const char* row[] = {
            id_s,
            title[0] ? title : "-",
            app_id[0] ? app_id : "-",
            win_type_name(wins[i].type),
            win_state_name(wins[i].state),
            bnd_s,
            wins[i].focused ? "*" : ""
        };
        ewok_tbl_add_row(&tbl, row);
    }
    jbuf_putc(&jb, ']');
    desk_disconnect(dc);

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else if (count == 0) {
        printf("(no windows)\n");
    } else {
        ewok_tbl_print(&tbl, stdout);
    }

    ewok_tbl_free(&tbl);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

static int win_simple_op(const ewok_ctx_t* ctx, const char* op_name, int mode) {
    int32_t win_id = -1;
    if (!parse_win_id(ctx, 0, &win_id)) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing valid numeric window id", NULL);
        return EWOK_EXIT_PARAMS;
    }

    char cmd[160];
    if (mode == 0) {
        snprintf(cmd, sizeof(cmd), "{\"op\":\"window.focus\",\"winId\":%d}", (int)win_id);
    } else if (mode == 1) {
        snprintf(cmd, sizeof(cmd), "{\"op\":\"window.close\",\"winId\":%d}", (int)win_id);
    } else {
        uint32_t st = DESK_WIN_STATE_NORMAL;
        if (mode == 2) st = DESK_WIN_STATE_MINIMIZED;
        else if (mode == 3) st = DESK_WIN_STATE_MAXIMIZED;
        snprintf(cmd, sizeof(cmd), "{\"op\":\"window.setState\",\"winId\":%d,\"state\":%u}",
                 (int)win_id, (unsigned)st);
    }

    int rc = -1;
    char err_buf[192] = {0};
    bool ok = ewok_shell_call(cmd, 1500, &rc, err_buf, sizeof(err_buf));
    if (!ok) {
        /* Fallback to direct libdesk call (works if operating on own window or headless). */
        desk_conn_t* dc = desk_connect(NULL);
        if (dc) {
            if (mode == 0)      rc = desk_win_activate(dc, win_id);
            else if (mode == 1) rc = desk_win_request_close(dc, win_id);
            else if (mode == 2) rc = desk_win_set_state(dc, win_id, DESK_WIN_STATE_MINIMIZED);
            else if (mode == 3) rc = desk_win_set_state(dc, win_id, DESK_WIN_STATE_MAXIMIZED);
            else if (mode == 4) rc = desk_win_set_state(dc, win_id, DESK_WIN_STATE_NORMAL);
            desk_disconnect(dc);
            ok = (rc == 0);
        }
    }

    if (!ok) {
        char msg[256];
        if (err_buf[0]) {
            snprintf(msg, sizeof(msg), "window %s(%d) failed: %s (rc=%d)", op_name, win_id, err_buf, rc);
        } else {
            snprintf(msg, sizeof(msg), "window %s(%d) failed (rc=%d)", op_name, win_id, rc);
        }
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_error", msg, NULL);
        return EWOK_EXIT_RUNTIME;
    }

    jbuf_t jb;
    jbuf_init(&jb, 96);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_int(&jb, "winId", win_id, false);
    jbuf_json_kv_str(&jb, "action", op_name, true);
    jbuf_putc(&jb, '}');
    char human[96];
    snprintf(human, sizeof(human), "Window %d: %s", win_id, op_name);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

int cmd_window_focus(const ewok_ctx_t* ctx)    { return win_simple_op(ctx, "focus", 0); }
int cmd_window_close(const ewok_ctx_t* ctx)    { return win_simple_op(ctx, "close", 1); }
int cmd_window_minimize(const ewok_ctx_t* ctx) { return win_simple_op(ctx, "minimize", 2); }
int cmd_window_maximize(const ewok_ctx_t* ctx) { return win_simple_op(ctx, "maximize", 3); }
int cmd_window_restore(const ewok_ctx_t* ctx)  { return win_simple_op(ctx, "restore", 4); }

static int find_win_info(desk_conn_t* dc, int32_t win_id, desk_win_info_t* out) {
    desk_win_info_t wins[DESK_WIN_LIST_MAX_COUNT];
    uint32_t total = 0;
    if (desk_win_list(dc, 0, DESK_WIN_LIST_MAX_COUNT, DESK_WIN_LIST_INCLUDE_ALL,
                      wins, DESK_WIN_LIST_MAX_COUNT, &total) != 0) {
        return -1;
    }
    uint32_t count = (total > DESK_WIN_LIST_MAX_COUNT) ? DESK_WIN_LIST_MAX_COUNT : total;
    for (uint32_t i = 0; i < count; i++) {
        if (wins[i].win_id == win_id) {
            *out = wins[i];
            return 0;
        }
    }
    return -1;
}

static bool set_win_geometry_via_shell(int32_t win_id, int32_t x, int32_t y,
                                       int32_t w, int32_t h,
                                       char* err_buf, size_t err_cap) {
    char cmd[224];
    snprintf(cmd, sizeof(cmd),
             "{\"op\":\"window.setGeometry\",\"winId\":%d,\"x\":%d,\"y\":%d,\"w\":%d,\"h\":%d}",
             (int)win_id, (int)x, (int)y, (int)w, (int)h);
    int rc = -1;
    if (ewok_shell_call(cmd, 1500, &rc, err_buf, err_cap)) {
        return true;
    }
    desk_conn_t* dc = desk_connect(NULL);
    if (dc) {
        rc = desk_win_set_geometry(dc, win_id, x, y, w, h);
        desk_disconnect(dc);
        if (rc == 0) return true;
    }
    return false;
}

int cmd_window_bounds(const ewok_ctx_t* ctx) {
    int32_t win_id = -1;
    if (!parse_win_id(ctx, 0, &win_id)) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "usage: window bounds <winId> [x y w h]", NULL);
        return EWOK_EXIT_PARAMS;
    }

    if (ctx->npos >= 5) {
        int32_t x = (int32_t)strtol(ctx->pos[1], NULL, 10);
        int32_t y = (int32_t)strtol(ctx->pos[2], NULL, 10);
        int32_t w = (int32_t)strtol(ctx->pos[3], NULL, 10);
        int32_t h = (int32_t)strtol(ctx->pos[4], NULL, 10);
        char err_buf[192] = {0};
        if (!set_win_geometry_via_shell(win_id, x, y, w, h, err_buf, sizeof(err_buf))) {
            ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_error",
                          err_buf[0] ? err_buf : "window setGeometry failed", NULL);
            return EWOK_EXIT_RUNTIME;
        }
        jbuf_t jb;
        jbuf_init(&jb, 128);
        jbuf_printf(&jb, "{\"winId\":%d,\"x\":%d,\"y\":%d,\"w\":%d,\"h\":%d}",
                    win_id, x, y, w, h);
        char human[128];
        snprintf(human, sizeof(human), "Window %d bounds set to %d,%d %dx%d",
                 win_id, x, y, w, h);
        ewok_emit_ok(ctx, jb.data, human);
        jbuf_free(&jb);
        return EWOK_EXIT_OK;
    }

    desk_conn_t* dc = desk_connect(NULL);
    if (!dc) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_unavailable",
                      "failed to connect to deskd", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    desk_win_info_t info;
    int rc = find_win_info(dc, win_id, &info);
    desk_disconnect(dc);
    if (rc != 0) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", "window not found", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    jbuf_t jb;
    jbuf_init(&jb, 128);
    jbuf_printf(&jb, "{\"winId\":%d,\"x\":%d,\"y\":%d,\"w\":%d,\"h\":%d}",
                win_id, info.x, info.y, info.w, info.h);
    char human[128];
    snprintf(human, sizeof(human), "Window %d: x=%d y=%d w=%d h=%d",
             win_id, info.x, info.y, info.w, info.h);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

int cmd_window_move(const ewok_ctx_t* ctx) {
    int32_t win_id = -1;
    if (!parse_win_id(ctx, 0, &win_id) || ctx->npos < 3) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "usage: window move <winId> <x> <y>", NULL);
        return EWOK_EXIT_PARAMS;
    }
    int32_t x = (int32_t)strtol(ctx->pos[1], NULL, 10);
    int32_t y = (int32_t)strtol(ctx->pos[2], NULL, 10);
    desk_conn_t* dc = desk_connect(NULL);
    if (!dc) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_unavailable",
                      "failed to connect to deskd", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    desk_win_info_t info;
    int found = find_win_info(dc, win_id, &info);
    desk_disconnect(dc);
    if (found != 0) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", "window not found", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    char err_buf[192] = {0};
    if (!set_win_geometry_via_shell(win_id, x, y, info.w, info.h, err_buf, sizeof(err_buf))) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_error",
                      err_buf[0] ? err_buf : "move failed", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    jbuf_t jb;
    jbuf_init(&jb, 96);
    jbuf_printf(&jb, "{\"winId\":%d,\"x\":%d,\"y\":%d,\"w\":%d,\"h\":%d}",
                win_id, x, y, info.w, info.h);
    char human[96];
    snprintf(human, sizeof(human), "Window %d moved to %d,%d", win_id, x, y);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

int cmd_window_resize(const ewok_ctx_t* ctx) {
    int32_t win_id = -1;
    if (!parse_win_id(ctx, 0, &win_id) || ctx->npos < 3) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "usage: window resize <winId> <w> <h>", NULL);
        return EWOK_EXIT_PARAMS;
    }
    int32_t w = (int32_t)strtol(ctx->pos[1], NULL, 10);
    int32_t h = (int32_t)strtol(ctx->pos[2], NULL, 10);
    desk_conn_t* dc = desk_connect(NULL);
    if (!dc) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_unavailable",
                      "failed to connect to deskd", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    desk_win_info_t info;
    int found = find_win_info(dc, win_id, &info);
    desk_disconnect(dc);
    if (found != 0) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", "window not found", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    char err_buf[192] = {0};
    if (!set_win_geometry_via_shell(win_id, info.x, info.y, w, h, err_buf, sizeof(err_buf))) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_error",
                      err_buf[0] ? err_buf : "resize failed", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    jbuf_t jb;
    jbuf_init(&jb, 96);
    jbuf_printf(&jb, "{\"winId\":%d,\"x\":%d,\"y\":%d,\"w\":%d,\"h\":%d}",
                win_id, info.x, info.y, w, h);
    char human[96];
    snprintf(human, sizeof(human), "Window %d resized to %dx%d", win_id, w, h);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

#else
/* Host unit-test stubs (deskd runs only on EwokOS) */
static int host_stub(const ewok_ctx_t* ctx) {
    ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_unavailable",
                  "window commands require EwokOS deskd", NULL);
    return EWOK_EXIT_RUNTIME;
}
int cmd_window_list(const ewok_ctx_t* ctx)     { return host_stub(ctx); }
int cmd_window_focus(const ewok_ctx_t* ctx)    { return host_stub(ctx); }
int cmd_window_close(const ewok_ctx_t* ctx)    { return host_stub(ctx); }
int cmd_window_minimize(const ewok_ctx_t* ctx) { return host_stub(ctx); }
int cmd_window_maximize(const ewok_ctx_t* ctx) { return host_stub(ctx); }
int cmd_window_restore(const ewok_ctx_t* ctx)  { return host_stub(ctx); }
int cmd_window_bounds(const ewok_ctx_t* ctx)   { return host_stub(ctx); }
int cmd_window_move(const ewok_ctx_t* ctx)     { return host_stub(ctx); }
int cmd_window_resize(const ewok_ctx_t* ctx)   { return host_stub(ctx); }
#endif
