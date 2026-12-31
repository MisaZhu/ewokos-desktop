/* cmd_desktop.c — Desktop info, theme, wallpaper & shell profile commands. */
#include "ewok.h"

#include <dirent.h>
#include <stdlib.h>
#include <string.h>

#ifdef EWOK_HAVE_LIBDESK
#include <desk/client.h>
#endif

static const char* FALLBACK_THEMES[] = {
    "macos", "win11"
};

static void scan_theme_dir(const char* dir_path, jbuf_t* jb, jbuf_t* human, int* count) {
    DIR* d = opendir(dir_path);
    if (!d) return;
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL) {
        const char* n = ent->d_name;
        if (n[0] == '.') continue;
        size_t len = strlen(n);
        if (len <= 5 || strcmp(n + len - 5, ".json") != 0) continue;
        char id[64];
        size_t copy = len - 5;
        if (copy >= sizeof(id)) copy = sizeof(id) - 1;
        memcpy(id, n, copy);
        id[copy] = '\0';
        if (*count > 0) {
            jbuf_putc(jb, ',');
            jbuf_puts(human, "  ");
        }
        jbuf_json_str(jb, id);
        jbuf_puts(human, id);
        (*count)++;
    }
    closedir(d);
}

int cmd_desktop_info(const ewok_ctx_t* ctx) {
    uint32_t dw = 0, dh = 0, total_wins = 0;
    char theme_name[64] = "mac";
    uint32_t color_scheme = 0, accent = 0;

#ifdef EWOK_HAVE_LIBDESK
    desk_conn_t* dc = desk_connect(NULL);
    if (dc) {
        desk_display_t di;
        if (desk_get_display(dc, 0, &di) == 0) {
            dw = di.width;
            dh = di.height;
        }
        desk_rep_get_theme_t th;
        if (desk_get_theme(dc, &th) == 0) {
            if (th.theme_name[0]) snprintf(theme_name, sizeof(theme_name), "%s", th.theme_name);
            color_scheme = th.color_scheme;
            accent = th.accent_argb;
        }
        desk_win_info_t wins[DESK_WIN_LIST_MAX_COUNT];
        if (desk_win_list(dc, 0, DESK_WIN_LIST_MAX_COUNT, 0, wins,
                          DESK_WIN_LIST_MAX_COUNT, &total_wins) != 0) {
            total_wins = 0;
        }
        desk_disconnect(dc);
    }
#endif

    char accent_hex[16];
    snprintf(accent_hex, sizeof(accent_hex), "#%06X", accent & 0xFFFFFFu);

    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_int(&jb, "width", dw, false);
    jbuf_json_kv_int(&jb, "height", dh, true);
    jbuf_json_kv_str(&jb, "theme", theme_name, true);
    jbuf_json_kv_str(&jb, "colorScheme", color_scheme == 1 ? "dark" : "light", true);
    jbuf_json_kv_str(&jb, "accent", accent_hex, true);
    jbuf_json_kv_int(&jb, "windows", total_wins, true);
    jbuf_putc(&jb, '}');

    char human[256];
    snprintf(human, sizeof(human),
             "Desktop: %ux%u | Theme: %s (%s, accent %s) | Windows: %u",
             dw, dh, theme_name, color_scheme == 1 ? "dark" : "light",
             accent_hex, total_wins);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

int cmd_desktop_theme(const ewok_ctx_t* ctx) {
    const char* sub = (ctx->npos >= 1) ? ctx->pos[0] : "get";

    if (strcmp(sub, "list") == 0) {
        jbuf_t jb, human;
        jbuf_init(&jb, 256);
        jbuf_init(&human, 256);
        jbuf_putc(&jb, '[');
        int n = 0;
        scan_theme_dir("/etc/desk/themes", &jb, &human, &n);
        scan_theme_dir("/etc/desk/user-themes", &jb, &human, &n);
        if (n == 0) {
            for (size_t i = 0; i < sizeof(FALLBACK_THEMES) / sizeof(FALLBACK_THEMES[0]); i++) {
                if (i > 0) {
                    jbuf_putc(&jb, ',');
                    jbuf_puts(&human, "  ");
                }
                jbuf_json_str(&jb, FALLBACK_THEMES[i]);
                jbuf_puts(&human, FALLBACK_THEMES[i]);
            }
        }
        jbuf_putc(&jb, ']');
        ewok_emit_ok(ctx, jb.data, human.data);
        jbuf_free(&jb);
        jbuf_free(&human);
        return EWOK_EXIT_OK;
    }

    if (strcmp(sub, "set") == 0) {
        if (ctx->npos < 2) {
            ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                          "usage: desktop theme set <theme> [style]", NULL);
            return EWOK_EXIT_PARAMS;
        }
        const char* name = ctx->pos[1];
        const char* style = (ctx->npos >= 3) ? ctx->pos[2] : NULL;
        jbuf_t req;
        jbuf_init(&req, 256);
        jbuf_putc(&req, '{');
        jbuf_json_kv_str(&req, "op", "theme.set", false);
        jbuf_json_kv_int(&req, "flags", 1, true);
        jbuf_json_kv_str(&req, "theme", name, true);
        jbuf_puts(&req, ",\"broadcast\":{\"theme\":");
        jbuf_json_str(&req, name);
        if (style != NULL && style[0] != '\0') {
            if (strcmp(style, "glass-light") == 0) {
                jbuf_puts(&req, ",\"style\":\"glass\",\"glassMode\":\"light\"");
            } else if (strcmp(style, "glass") == 0) {
                jbuf_puts(&req, ",\"style\":\"glass\",\"glassMode\":\"dark\"");
            } else {
                jbuf_puts(&req, ",\"style\":");
                jbuf_json_str(&req, style);
            }
        }
        jbuf_puts(&req, "}}");

        int sh_rc = -1;
        char err_buf[192] = {0};
        bool ok = ewok_shell_call(req.data, 1500, &sh_rc, err_buf, sizeof(err_buf));
        jbuf_free(&req);
#ifdef EWOK_HAVE_LIBDESK
        if (!ok) {
            desk_conn_t* dc = desk_connect(NULL);
            if (dc) {
                ok = (desk_set_theme(dc, DESK_THEME_FLAG_NAME, name, 0, 0) == 0);
                desk_disconnect(dc);
            }
        }
#endif
        if (!ok) {
            ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_error",
                          err_buf[0] ? err_buf : "desktop theme set failed", NULL);
            return EWOK_EXIT_RUNTIME;
        }
        jbuf_t jb;
        jbuf_init(&jb, 96);
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "theme", name, false);
        jbuf_putc(&jb, '}');
        char human[96];
        snprintf(human, sizeof(human), "Theme set to %s", name);
        ewok_emit_ok(ctx, jb.data, human);
        jbuf_free(&jb);
        return EWOK_EXIT_OK;
    }

    /* get */
    char theme_name[64] = "mac";
    uint32_t scheme = 0;
#ifdef EWOK_HAVE_LIBDESK
    desk_conn_t* dc = desk_connect(NULL);
    if (dc) {
        desk_rep_get_theme_t th;
        if (desk_get_theme(dc, &th) == 0 && th.theme_name[0]) {
            snprintf(theme_name, sizeof(theme_name), "%s", th.theme_name);
            scheme = th.color_scheme;
        }
        desk_disconnect(dc);
    }
#endif
    jbuf_t jb;
    jbuf_init(&jb, 128);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "theme", theme_name, false);
    jbuf_json_kv_str(&jb, "colorScheme", scheme == 1 ? "dark" : "light", true);
    jbuf_putc(&jb, '}');
    ewok_emit_ok(ctx, jb.data, theme_name);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

int cmd_desktop_wallpaper(const ewok_ctx_t* ctx) {
    const char* sub = (ctx->npos >= 1) ? ctx->pos[0] : "list";
    if (strcmp(sub, "set") == 0) {
        if (ctx->npos < 2) {
            ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                          "usage: desktop wallpaper set <path-or-name>", NULL);
            return EWOK_EXIT_PARAMS;
        }
        jbuf_t req;
        jbuf_init(&req, 256);
        jbuf_putc(&req, '{');
        jbuf_json_kv_str(&req, "op", "wallpaper.set", false);
        jbuf_json_kv_str(&req, "wallpaper", ctx->pos[1], true);
        jbuf_putc(&req, '}');
        int sh_rc = -1;
        char err_buf[192] = {0};
        bool ok = ewok_shell_call(req.data, 1500, &sh_rc, err_buf, sizeof(err_buf));
        jbuf_free(&req);
        if (!ok) {
            ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "ipc_failed",
                          err_buf[0] ? err_buf : "failed to set wallpaper", NULL);
            return EWOK_EXIT_RUNTIME;
        }
        jbuf_t jb;
        jbuf_init(&jb, 160);
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "wallpaper", ctx->pos[1], false);
        jbuf_putc(&jb, '}');
        char human[200];
        snprintf(human, sizeof(human), "Wallpaper set to %s", ctx->pos[1]);
        ewok_emit_ok(ctx, jb.data, human);
        jbuf_free(&jb);
        return EWOK_EXIT_OK;
    }

    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_putc(&jb, '[');
    int n = 0;
    DIR* d = opendir("/usr/system/wallpapers");
    if (d) {
        struct dirent* ent;
        while ((ent = readdir(d)) != NULL) {
            if (ent->d_name[0] == '.') continue;
            if (n > 0) jbuf_putc(&jb, ',');
            char fp[256];
            snprintf(fp, sizeof(fp), "/usr/system/wallpapers/%s", ent->d_name);
            jbuf_json_str(&jb, fp);
            if (!ctx->json_mode) printf("%s\n", fp);
            n++;
        }
        closedir(d);
    }
    jbuf_putc(&jb, ']');
    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else if (n == 0) {
        printf("(no wallpapers found in /usr/system/wallpapers)\n");
    }
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

int cmd_desktop_shell(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "usage: desktop shell <desktop|desktop-mobile>", NULL);
        return EWOK_EXIT_PARAMS;
    }
    jbuf_t req;
    jbuf_init(&req, 160);
    jbuf_putc(&req, '{');
    jbuf_json_kv_str(&req, "op", "shell.switch", false);
    jbuf_json_kv_str(&req, "shell", ctx->pos[0], true);
    jbuf_putc(&req, '}');
    int sh_rc = -1;
    char err_buf[192] = {0};
    bool ok = ewok_shell_call(req.data, 2000, &sh_rc, err_buf, sizeof(err_buf));
    jbuf_free(&req);
    if (!ok) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "ipc_failed",
                      err_buf[0] ? err_buf : "failed to switch shell", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    jbuf_t jb;
    jbuf_init(&jb, 96);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "shell", ctx->pos[0], false);
    jbuf_putc(&jb, '}');
    char human[128];
    snprintf(human, sizeof(human), "Shell switched to %s", ctx->pos[0]);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}
