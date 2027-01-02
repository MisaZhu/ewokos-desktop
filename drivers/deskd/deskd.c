/* deskd.c — OS-agnostic Desk Protocol v1.3 compositor core, lifecycle, and startup.
 *
 * All OS-specific display scan-out, IPC transport, and raw input devices live in
 * `drivers/deskd/backends/<os>/backend_<os>.c` behind `backends/desk_backend.h`.
 */
#include "desk_internal.h"

desk_theme_t g_th;
desk_theme_t g_th_dark;
desk_theme_t g_th_light;
uint32_t g_scale = 2000;

uint32_t default_scale_for_mode(int32_t w, int32_t h) {
    return desk_default_scale_for_mode(w, h);
}

void apply_display_filter_tokens(const dui_app_theme_t* app_th) {
    if (app_th == NULL)
        return;
    g_th.display_color_mode = app_th->display_color_mode;
    uint32_t dtint = app_th->display_color_tint;
    uint32_t dshad = app_th->display_color_shadow;
    g_th.display_tint_r   = (uint8_t)((dtint >> 16) & 0xFFu);
    g_th.display_tint_g   = (uint8_t)((dtint >> 8)  & 0xFFu);
    g_th.display_tint_b   = (uint8_t)( dtint        & 0xFFu);
    g_th.display_shadow_r = (uint8_t)((dshad >> 16) & 0xFFu);
    g_th.display_shadow_g = (uint8_t)((dshad >> 8)  & 0xFFu);
    g_th.display_shadow_b = (uint8_t)( dshad        & 0xFFu);
}

void theme_apply_tokens(void) {
    const char* name = dui_theme_name();
    if (name != NULL && name[0] != 0)
        desk_os_log("theme: loaded %s (scale=%u.%02ux)\n", name, g_scale / 1000u, (g_scale % 1000u) / 10u);
    else
        desk_os_log("theme: defaults (scale=%u.%02ux)\n", g_scale / 1000u, (g_scale % 1000u) / 10u);

    g_th.title_h  = scale_tok_px(dui_theme_px(T_TOK_TITLE_H));
    g_th.win_border = dui_theme_px(T_TOK_WIN_BORDER);
    g_th.win_radius = scale_tok_px(dui_theme_px(T_TOK_WIN_RADIUS));
    if (g_th.title_h < 22) g_th.title_h = 22;
    if (g_th.win_border < 0) g_th.win_border = T_WIN_BORDER;
    if (g_th.win_radius < 0) g_th.win_radius = T_WIN_RADIUS;
    int32_t wr_raw = dui_theme_px(T_TOK_WIDGET_RADIUS);
    g_th.widget_radius = (wr_raw >= 0) ? scale_tok_px(wr_raw) : g_th.win_radius;
    g_th.title_active_top = dui_theme_color(T_TOK_TITLEBAR_ACTIVE_TOP);
    g_th.title_active_bottom = dui_theme_color(T_TOK_TITLEBAR_ACTIVE_BOTTOM);
    g_th.title_inactive_top = dui_theme_color(T_TOK_TITLEBAR_INACTIVE_TOP);
    g_th.title_inactive_bottom = dui_theme_color(T_TOK_TITLEBAR_INACTIVE_BOTTOM);
    g_th.title_highlight = dui_theme_color(T_TOK_TITLEBAR_HIGHLIGHT);
    g_th.title_hairline = dui_theme_color(T_TOK_TITLEBAR_HAIRLINE);
    g_th.title_fg_active = dui_theme_color(T_TOK_TITLE_FG_ACTIVE);
    g_th.title_fg_inactive = dui_theme_color(T_TOK_TITLE_FG_INACTIVE);
    g_th.win_border_outer = dui_theme_color(T_TOK_WIN_BORDER_OUTER);
    g_th.win_border_inner = dui_theme_color(T_TOK_WIN_BORDER_INNER);
    g_th.shadow_color = dui_theme_color(T_TOK_WIN_SHADOW_COLOR);
    g_th.shadow_blur = scale_tok_px(dui_theme_px(T_TOK_WIN_SHADOW_BLUR));
    g_th.shadow_dy = scale_tok_px(dui_theme_px(T_TOK_WIN_SHADOW_DY));
    g_th.shadow_alpha_active = dui_theme_px(T_TOK_WIN_SHADOW_ACTIVE_ALPHA);
    g_th.shadow_alpha_inactive = dui_theme_px(T_TOK_WIN_SHADOW_INACTIVE_ALPHA);
    g_th.tl_close = dui_theme_color(T_TOK_TRAFFIC_CLOSE);
    g_th.tl_close_ring = dui_theme_color(T_TOK_TRAFFIC_CLOSE_RING);
    g_th.tl_min = dui_theme_color(T_TOK_TRAFFIC_MIN);
    g_th.tl_min_ring = dui_theme_color(T_TOK_TRAFFIC_MIN_RING);
    g_th.tl_max = dui_theme_color(T_TOK_TRAFFIC_MAX);
    g_th.tl_max_ring = dui_theme_color(T_TOK_TRAFFIC_MAX_RING);
    g_th.tl_inactive_fill = dui_theme_color(T_TOK_TRAFFIC_INACTIVE);
    g_th.tl_inactive_ring = dui_theme_color(T_TOK_TRAFFIC_INACTIVE_RING);
    g_th.tl_disabled_fill = dui_theme_color(T_TOK_TRAFFIC_DISABLED);
    g_th.tl_disabled_ring = dui_theme_color(T_TOK_TRAFFIC_DISABLED_RING);
    g_th.tl_glyph = dui_theme_color(T_TOK_TRAFFIC_GLYPH);
    g_th.tl_highlight = dui_theme_color(T_TOK_TRAFFIC_HIGHLIGHT);
    g_th.tl_d = scale_tok_px(dui_theme_px(T_TOK_TRAFFIC_D));
    if (g_th.tl_d < 10) g_th.tl_d = 10;
    g_th.tl_pitch = scale_tok_px(dui_theme_px(T_TOK_TRAFFIC_PITCH));
    if (g_th.tl_pitch < g_th.tl_d + 4) g_th.tl_pitch = g_th.tl_d + 4;
    g_th.tl_pad = scale_tok_px(dui_theme_px(T_TOK_TRAFFIC_PAD));
    g_th.tl_hit = scale_tok_px(dui_theme_px(T_TOK_TRAFFIC_HIT));
    if (g_th.tl_hit < g_th.tl_d + 4) g_th.tl_hit = g_th.tl_d + 4;
    g_th.tl_hover_pct = dui_theme_px(T_TOK_TRAFFIC_HOVER_PCT);
    g_th.tl_glyph_alpha_disabled = dui_theme_px(T_TOK_TRAFFIC_GLYPH_DISABLED_ALPHA);
    const char* mono_s = dui_theme_str(T_TOK_TRAFFIC_MONO, "false");
    g_th.tl_mono = (mono_s != NULL && (strcmp(mono_s, "true") == 0 || strcmp(mono_s, "1") == 0)) ||
                   (((g_th.tl_close >> 8) & 0xFFu) > ((g_th.tl_close >> 16) & 0xFFu) + 40u);

    const char* side_s = dui_theme_str(T_TOK_WIN_BTN_SIDE, "left");
    g_th.btn_side = (side_s != NULL && strcmp(side_s, "right") == 0) ? 1u : 0u;
    const char* style_s = dui_theme_str(T_TOK_WIN_BTN_STYLE, "traffic-light");
    if (style_s != NULL && strcmp(style_s, "caption") == 0)
        g_th.btn_style = 1u;
    else if (style_s != NULL && strcmp(style_s, "pill") == 0)
        g_th.btn_style = 2u;
    else
        g_th.btn_style = 0u;
    const char* align_s = dui_theme_str(T_TOK_WIN_TITLE_ALIGN, "center");
    g_th.title_align = (align_s != NULL && strcmp(align_s, "left") == 0) ? 1u : 0u;

    g_th.btn_order[0] = (g_th.btn_side == 1u) ? HIT_MINIMIZE : HIT_CLOSE;
    g_th.btn_order[1] = (g_th.btn_side == 1u) ? HIT_MAXIMIZE : HIT_MINIMIZE;
    g_th.btn_order[2] = (g_th.btn_side == 1u) ? HIT_CLOSE    : HIT_MAXIMIZE;
    const char* ord_s = dui_theme_str(T_TOK_WIN_BTN_ORDER, "");
    if (ord_s != NULL && ord_s[0] != 0) {
        int parsed[3] = { 0, 0, 0 };
        int np = 0;
        bool has_close = false, has_min = false, has_max = false;
        const char* q = ord_s;
        while (*q != 0 && np < 3) {
            while (*q == ' ' || *q == ',') q++;
            if (strncmp(q, "close", 5) == 0 && !has_close) {
                parsed[np++] = HIT_CLOSE; has_close = true; q += 5;
            } else if (strncmp(q, "minimize", 8) == 0 && !has_min) {
                parsed[np++] = HIT_MINIMIZE; has_min = true; q += 8;
            } else if (strncmp(q, "maximize", 8) == 0 && !has_max) {
                parsed[np++] = HIT_MAXIMIZE; has_max = true; q += 8;
            } else {
                while (*q != 0 && *q != ',') q++;
            }
        }
        if (np == 3 && has_close && has_min && has_max) {
            g_th.btn_order[0] = parsed[0];
            g_th.btn_order[1] = parsed[1];
            g_th.btn_order[2] = parsed[2];
        }
    }
    int32_t bw_raw = dui_theme_px(T_TOK_WIN_BTN_W);
    int32_t bh_raw = dui_theme_px(T_TOK_WIN_BTN_H);
    g_th.btn_w = (bw_raw > 0) ? scale_tok_px(bw_raw) : g_th.tl_hit;
    g_th.btn_h = (bh_raw > 0) ? scale_tok_px(bh_raw) : g_th.title_h;
    if (g_th.btn_style == 1u) {
        if (g_th.btn_w < scale_tok_px(48)) g_th.btn_w = scale_tok_px(48);
        if (g_th.btn_h > g_th.title_h) g_th.btn_h = g_th.title_h;
        if (g_th.btn_h < scale_tok_px(32)) g_th.btn_h = g_th.title_h;
    } else if (g_th.btn_style == 2u) {
        if (g_th.btn_w < scale_tok_px(32)) g_th.btn_w = scale_tok_px(32);
        if (g_th.btn_h < scale_tok_px(28)) g_th.btn_h = scale_tok_px(28);
        if (g_th.btn_h > g_th.title_h - 4) g_th.btn_h = g_th.title_h - 4;
    }
    g_th.btn_fg = dui_theme_color(T_TOK_WIN_BTN_FG);
    g_th.btn_fg_inactive = dui_theme_color(T_TOK_WIN_BTN_FG_INACTIVE);
    g_th.btn_hover_bg = dui_theme_color(T_TOK_WIN_BTN_HOVER_BG);
    g_th.btn_pressed_bg = dui_theme_color(T_TOK_WIN_BTN_PRESSED_BG);
    g_th.btn_close_hover_bg = dui_theme_color(T_TOK_WIN_BTN_CLOSE_HOVER_BG);
    g_th.btn_close_hover_fg = dui_theme_color(T_TOK_WIN_BTN_CLOSE_HOVER_FG);

    g_th.title_font_px = scale_tok_px(dui_theme_px(T_TOK_TEXT_TITLE_PX));
    if (g_th.title_font_px < DUI_FONT_MIN_PX) g_th.title_font_px = DUI_FONT_MIN_PX;
    const char* tf = dui_theme_str(T_TOK_FONT_UI, "title");
    snprintf(g_th.title_font, sizeof(g_th.title_font), "%s", tf != NULL ? tf : "title");
    int32_t mb_raw = dui_theme_px("--shell-menubar-height");
    g_th.menubar_h = (mb_raw > 0) ? scale_tok_px(mb_raw * 2) : scale_tok_px(T_MENUBAR_H * 2);
    if (g_th.menubar_h < 20) g_th.menubar_h = 20;

    dui_app_theme_t app_th;
    dui_theme_resolve_app_current(&app_th);
    apply_display_filter_tokens(&app_th);

    /* Derive per-window dark/light chrome variants preserving the active theme's
     * geometry, button layout/style, radius, and typography. */
    g_th_dark = g_th;
    g_th_light = g_th;
    if (app_th.is_light) {
        g_th_dark.title_active_top       = 0xFF2B2C32u;
        g_th_dark.title_active_bottom    = 0xFF232429u;
        g_th_dark.title_inactive_top     = 0xFF222328u;
        g_th_dark.title_inactive_bottom  = 0xFF1E1F24u;
        g_th_dark.title_highlight        = 0x1AFFFFFFu;
        g_th_dark.title_hairline         = 0xFF141519u;
        g_th_dark.title_fg_active        = 0xFFEBEEF5u;
        g_th_dark.title_fg_inactive      = 0xFF8E939Eu;
        g_th_dark.win_border_outer       = 0x99000000u;
        g_th_dark.win_border_inner       = 0x1FFFFFFFu;
        g_th_dark.tl_inactive_fill       = 0xFF4A4B52u;
        g_th_dark.tl_inactive_ring       = 0xFF3A3B42u;
        g_th_dark.tl_disabled_fill       = 0xFF3C3D44u;
        g_th_dark.tl_disabled_ring       = 0xFF323339u;
        g_th_dark.btn_fg                 = 0xFFEBEEF5u;
        g_th_dark.btn_fg_inactive        = 0xFF8E939Eu;
        g_th_dark.btn_hover_bg           = 0x1EFFFFFFu;
        g_th_dark.btn_pressed_bg         = 0x30FFFFFFu;
    } else {
        g_th_light.title_active_top      = 0xFFF3F4F6u;
        g_th_light.title_active_bottom   = 0xFFE7E9EEu;
        g_th_light.title_inactive_top    = 0xFFECEEF2u;
        g_th_light.title_inactive_bottom = 0xFFE4E6EBu;
        g_th_light.title_highlight       = 0x99FFFFFFu;
        g_th_light.title_hairline        = 0x22000000u;
        g_th_light.title_fg_active       = 0xFF1D1D1Fu;
        g_th_light.title_fg_inactive     = 0xFF6E6E73u;
        g_th_light.win_border_outer      = 0x33000000u;
        g_th_light.win_border_inner      = 0x80FFFFFFu;
        g_th_light.tl_inactive_fill      = 0xFFD0D2D6u;
        g_th_light.tl_inactive_ring      = 0xFFB8BBC2u;
        g_th_light.tl_disabled_fill      = 0xFFDCDEE2u;
        g_th_light.tl_disabled_ring      = 0xFFC6C9CFu;
        g_th_light.btn_fg                = 0xFF1D1D1Fu;
        g_th_light.btn_fg_inactive       = 0xFF7A7A80u;
        g_th_light.btn_hover_bg          = 0x18000000u;
        g_th_light.btn_pressed_bg        = 0x28000000u;
    }

    if (g_th.shadow_blur > 0) {
        uint32_t act_a = (uint32_t)g_th.shadow_alpha_active * 2u;
        if (act_a > 210u) act_a = 210u;
        int32_t act_blur = g_th.shadow_blur < 8 ? 8 : g_th.shadow_blur;
        desk_shadow_prewarm(g_th.win_radius, act_blur, g_th.shadow_dy,
                ((act_a & 0xFFu) << 24) | (g_th.shadow_color & 0xFFFFFFu));

        uint32_t inact_a = (uint32_t)g_th.shadow_alpha_inactive * 2u;
        if (inact_a > 210u) inact_a = 210u;
        int32_t inact_blur = g_th.shadow_blur * 50 / 100;
        if (inact_blur < 8) inact_blur = 8;
        int32_t inact_dy = g_th.shadow_dy * 38 / 100;
        desk_shadow_prewarm(g_th.win_radius, inact_blur, inact_dy,
                ((inact_a & 0xFFu) << 24) | (g_th.shadow_color & 0xFFFFFFu));
    }
}

static void theme_load(void) {
    dui_theme_load_default();
    theme_apply_tokens();
}

server_t g_srv;

bool     g_g2d_available = false;
bool     g_g2d_blit_supported = true;
uint32_t g_gpu_version = 0;
uint32_t g_gpu_clock_hz = 0;
bool     g_pgl_3d_available = false;
uint32_t g_g2d_blits = 0;
uint32_t g_cpu_blits = 0;

uint32_t g_power_state = DESK_POWER_ON;
bool     g_power_blank_pending = false;
bool     g_cursor_visible = true;
uint32_t g_theme_generation = 1;
volatile bool g_theme_reload_requested = false;
uint32_t g_color_scheme = DESK_COLOR_SCHEME_DARK;
uint32_t g_accent_argb = 0xFF0A84FFu;
char     g_theme_name[DESK_MAX_THEME_NAME] = "macos";
bool     g_theme_rpc_active = false;
static uint64_t g_start_ms = 0;
static uint64_t g_last_present_us = 0;
uint64_t g_last_capture_us = 0;

desk_wm_policy_t g_wm_policy = { DESK_WM_POLICY_DESKTOP, 0u, {0, 0, 0, 0} };
desk_evt_insets_changed_t g_insets = { 0, 0, 0, 0, 0, 0, 0, 0 };
desk_gesture_rec_t g_gesture_rec;
int32_t g_phys_w = 0, g_phys_h = 0;

pthread_mutex_t g_lock;
pthread_mutex_t g_fb_lock;
pthread_cond_t  g_wake_cond;
uint64_t        g_last_activity_us = 0;

desk_be_display_info_t g_disp;
static uint32_t* g_cpu_fb = NULL;
static size_t    g_cpu_fb_cap = 0;
gfx_t g_fb;
int32_t g_w, g_h;
uint32_t g_wp_gen = 1;
uint64_t g_fb_seq = 1;
fb_hist_entry_t g_fb_hist[FB_HIST_N];

desk_perf_t g_perf;
size_t g_bigbuf_bytes = 0;

void init_fb_buffers(void) {
    bool need_rot_buf = (g_rotation != DESK_ROTATE_0);
    if (!need_rot_buf && g_disp.direct_cached && g_disp.buffer != NULL &&
            g_disp.stride_px == g_w) {
        if (g_cpu_fb != NULL) {
            desk_big_free(g_cpu_fb, g_cpu_fb_cap * sizeof(uint32_t));
            g_cpu_fb = NULL;
            g_cpu_fb_cap = 0;
        }
        gfx_init(&g_fb, g_disp.buffer, (uint32_t)g_w, (uint32_t)g_h, (uint32_t)g_w * 4u);
        desk_fx_wp_invalidate();
        return;
    }

    size_t npix = (size_t)g_w * (size_t)g_h;
    if (npix > g_cpu_fb_cap) {
        desk_big_free(g_cpu_fb, g_cpu_fb_cap * sizeof(uint32_t));
        g_cpu_fb = (uint32_t*)desk_big_alloc(npix * sizeof(uint32_t));
        g_cpu_fb_cap = (g_cpu_fb != NULL) ? npix : 0;
    }
    uint32_t* target = (g_cpu_fb != NULL) ? g_cpu_fb : g_disp.buffer;
    gfx_init(&g_fb, target, (uint32_t)g_w, (uint32_t)g_h, (uint32_t)g_w * 4u);
    desk_fx_wp_invalidate();
}

void sync_cpu_fb_to_disp(int32_t x0, int32_t y0, int32_t x1, int32_t y1) {
    if (g_cpu_fb == NULL || g_disp.buffer == NULL || g_cpu_fb == g_disp.buffer)
        return;
    if (x0 < 0) x0 = 0;
    if (y0 < 0) y0 = 0;
    if (x1 > g_w) x1 = g_w;
    if (y1 > g_h) y1 = g_h;
    if (x0 >= x1 || y0 >= y1)
        return;
    uint32_t* dst_base = g_disp.buffer;
    int32_t pw = g_disp.w;
    int32_t ph = g_disp.h;
    int32_t pstride = g_disp.stride_px > 0 ? g_disp.stride_px : pw;

    if (g_rotation == DESK_ROTATE_0) {
        if (x0 == 0 && x1 == g_w && pstride == g_w) {
            size_t off = (size_t)y0 * (size_t)g_w;
            size_t bytes = (size_t)(y1 - y0) * (size_t)g_w * 4u;
            desk_simd_memcpy(dst_base + off, g_cpu_fb + off, bytes);
        } else {
            size_t row_bytes = (size_t)(x1 - x0) * 4u;
            for (int32_t y = y0; y < y1; y++) {
                desk_simd_memcpy(dst_base + (size_t)y * (size_t)pstride + (size_t)x0,
                                 g_cpu_fb + (size_t)y * (size_t)g_w + (size_t)x0,
                                 row_bytes);
            }
        }
    } else if (g_rotation == DESK_ROTATE_180) {
        for (int32_t y = y0; y < y1; y++) {
            const uint32_t* srow = g_cpu_fb + (size_t)y * (size_t)g_w;
            uint32_t* drow = dst_base + (size_t)(ph - 1 - y) * (size_t)pstride;
            for (int32_t x = x0; x < x1; x++)
                drow[pw - 1 - x] = srow[x];
        }
    } else if (g_rotation == DESK_ROTATE_90) {
        for (int32_t y = y0; y < y1; y++) {
            const uint32_t* srow = g_cpu_fb + (size_t)y * (size_t)g_w;
            int32_t dx = pw - 1 - y;
            if (dx < 0 || dx >= pw) continue;
            for (int32_t x = x0; x < x1; x++) {
                if (x >= 0 && x < ph)
                    dst_base[(size_t)x * (size_t)pstride + (size_t)dx] = srow[x];
            }
        }
    } else if (g_rotation == DESK_ROTATE_270) {
        for (int32_t y = y0; y < y1; y++) {
            const uint32_t* srow = g_cpu_fb + (size_t)y * (size_t)g_w;
            int32_t dx = y;
            if (dx < 0 || dx >= pw) continue;
            for (int32_t x = x0; x < x1; x++) {
                int32_t dy = ph - 1 - x;
                if (dy >= 0 && dy < ph)
                    dst_base[(size_t)dy * (size_t)pstride + (size_t)dx] = srow[x];
            }
        }
    }
}

desk_rotation_t g_rotation = DESK_ROTATE_0;
bool g_has_touch = false;
bool g_has_hw_keyboard = false;
bool g_hw_keyboard_active = false;
desk_shape_t g_shape;
bool g_shape_nonrect;
desk_rect_t g_safe;
bool g_flush_pending = false;

/* ---- connection lifecycle & RPC framing (called by active OS backend) ----- */

static conn_t* conn_alloc_locked(int fd, int raw_pid) {
    for (int i = 0; i < MAX_CONNS; i++) {
        conn_t* c = &g_srv.conns[i];
        if (c->used) continue;
        memset(c, 0, sizeof(*c));
        c->used = true;
        c->fd = fd;
        c->ring_shm_id = -1;
        c->ring_fd = -1;
        c->wake_fd = -1;
        c->wake_wr_fd = -1;
        c->cap_shm_id = -1;
        c->cap_shm_fd = -1;
        desk_be_conn_fill_cred(c, raw_pid);
        return c;
    }
    return NULL;
}

static conn_t* find_conn_locked(int fd, int raw_pid) {
    for (int i = 0; i < MAX_CONNS; i++) {
        conn_t* c = &g_srv.conns[i];
        if (c->used && c->fd == fd && (raw_pid <= 0 || c->main_pid == raw_pid))
            return c;
    }
    if (raw_pid > 0) {
        for (int i = 0; i < MAX_CONNS; i++) {
            conn_t* c = &g_srv.conns[i];
            if (c->used && c->main_pid == raw_pid)
                return c;
        }
    }
    return NULL;
}

static void teardown_conn_locked(conn_t* c) {
    bool need_focus = false;
    if (g_ime_conn == c) {
        g_ime_conn = NULL;
        g_ime_active = false;
        g_ime_purpose = DESK_INPUT_PURPOSE_TEXT;
    }
    if (g_dnd_active && g_dnd_src_conn == c)
        dnd_cancel();
    for (int i = 0; i < DESK_MAX_KEY_GRABS; i++) {
        if (g_key_grabs[i].used && g_key_grabs[i].conn == c)
            g_key_grabs[i].used = false;
    }
    for (int i = 0; i < DESK_MAX_GESTURE_GRABS; i++) {
        if (g_gesture_grabs[i].used && g_gesture_grabs[i].conn == c)
            g_gesture_grabs[i].used = false;
    }
    if (g_handoff_active && !gesture_has_grab(g_handoff_kind, 1u))
        gesture_handoff_cancel(false);
    if (g_auto_feed_armed && !gesture_has_grab(DESK_GESTURE_APP_FEED, 1u))
        auto_feed_clear();
    for (int i = 0; i < MAX_SUBSURFACES; i++) {
        if (g_srv.subsurfaces[i].used && g_srv.subsurfaces[i].conn == c)
            destroy_subsurface(&g_srv.subsurfaces[i]);
    }
    bool removed_panel = false;
    for (int i = 0; i < MAX_WINDOWS; i++) {
        win_t* w = &g_srv.wins[i];
        if (!w->used || w->conn != c) continue;
        if (w->type == DESK_WIN_TYPE_PANEL && w->mapped)
            removed_panel = true;
        int32_t dead_id = w->id;
        surface_t* s = find_surface(w->surface_id);
        if (s != NULL && s->bound_win == w->id)
            s->bound_win = -1;
        ime_notify_inactive(dead_id);
        if (g_dnd_active && g_dnd_target == w)
            g_dnd_target = NULL;
        if (g_focus_win == w) { need_focus = true; w->focused = false; g_focus_win = NULL; }
        w->mapped = false;
        if (g_ptr_win == w) g_ptr_win = NULL;
        if (g_grab_win == w) g_grab_win = NULL;
        if (g_btn_grab_win == w) g_btn_grab_win = NULL;
        if (g_lock_win == w) g_lock_win = NULL;
        if (g_drag_win == w) { drag_flush_damage(); g_drag_win = NULL; g_dragging = false; g_drag_drawn_valid = false; g_drag_dirty = false; }
        if (g_resize_win == w) { g_resize_win = NULL; g_resizing = false; g_resize_edges = 0; }
        if (g_last_title_win == w) g_last_title_win = NULL;
        if (g_tl_press_win == w) { g_tl_press_win = NULL; g_tl_press_part = 0; }
        if (g_widget_hover_win == w) { g_widget_hover_win = NULL; g_widget_close_hover = false; }
        if (g_widget_close_win == w) { g_widget_close_win = NULL; }
        if (g_auto_feed_win == w) auto_feed_clear();
        for (int t = 0; t < DESK_TOUCH_MAX; t++) {
            if (g_touch_slots[t].target == w)
                g_touch_slots[t].target = NULL;
        }
        for (int j = 0; j < MAX_WINDOWS; j++) {
            if (g_srv.wins[j].used && g_srv.wins[j].parent_id == dead_id) {
                g_srv.wins[j].parent_id = 0;
                g_srv.wins[j].parent_flags = 0;
            }
        }
        for (int j = 0; j < MAX_SUBSURFACES; j++) {
            if (g_srv.subsurfaces[j].used && g_srv.subsurfaces[j].parent_win_id == dead_id)
                destroy_subsurface(&g_srv.subsurfaces[j]);
        }
        win_info_removed(w);
        w->used = false;
    }
    for (int i = 0; i < MAX_SURFACES; i++) {
        surface_t* s = &g_srv.surfaces[i];
        if (!s->used || s->conn != c) continue;
        release_surface_locked(s, false);
    }
    if (c->cap_shm_px != NULL || c->cap_shm_id > 0 || c->cap_shm_fd >= 0) {
        desk_shm_free(c->cap_shm_id, c->cap_shm_fd, c->cap_shm_px, c->cap_shm_bytes);
        c->cap_shm_px = NULL;
        c->cap_shm_id = -1;
        c->cap_shm_fd = -1;
        c->cap_shm_bytes = 0;
        c->cap_last_fb_seq = 0;
        c->cap_last_w = 0;
        c->cap_last_h = 0;
        c->cap_track_win_id = 0;
    }
    conn_free_ring(c);
    c->used = false;
    c->fd = -1;
    c->hello_ok = false;
    if (removed_panel)
        refit_windows_to_work_area(false);
    if (need_focus)
        focus_next();
    damage_all();
}

conn_t* desk_core_conn_open(int fd, int raw_pid) {
    pthread_mutex_lock(&g_lock);
    conn_t* c = conn_alloc_locked(fd, raw_pid);
    pthread_mutex_unlock(&g_lock);
    return c;
}

conn_t* desk_core_conn_find(int fd, int raw_pid) {
    pthread_mutex_lock(&g_lock);
    conn_t* c = find_conn_locked(fd, raw_pid);
    pthread_mutex_unlock(&g_lock);
    return c;
}

void desk_core_conn_close(conn_t* c) {
    if (c == NULL) return;
    pthread_mutex_lock(&g_lock);
    if (c->used)
        teardown_conn_locked(c);
    pthread_mutex_unlock(&g_lock);
}

static uint32_t build_reply_frame(uint8_t* out_buf, uint32_t out_cap,
        uint16_t type, uint32_t seq, int32_t status,
        const void* payload, uint32_t plen, uint16_t flags) {
    uint32_t total = (DESK_MSG_HEADER_SIZE + plen + 7u) & ~7u;
    if (total > DESK_MAX_MSG_SIZE || total > out_cap) {
        plen = 0;
        total = DESK_MSG_HEADER_SIZE;
        status = DESK_ERR_TOOBIG;
        flags = 0;
    }
    memset(out_buf, 0, total);
    desk_msg_hdr_t* h = (desk_msg_hdr_t*)out_buf;
    desk_msg_hdr_init(h, type, seq, total);
    h->flags = (uint16_t)(DESK_MSG_FLAG_REPLY | flags);
    h->status = status;
    if (plen > 0u && payload != NULL)
        memcpy(out_buf + DESK_MSG_HEADER_SIZE, payload, plen);
    return total;
}

uint32_t desk_core_dispatch_msg(conn_t* c, const void* in_buf, uint32_t in_len,
        uint8_t* out_buf, uint32_t out_cap) {
    if (c == NULL || out_buf == NULL || out_cap < DESK_MSG_HEADER_SIZE)
        return 0u;

    pthread_mutex_lock(&g_lock);
    c->reply_fd_count = 0u;
    uint32_t out_len = 0u;

    if (in_buf == NULL || in_len < DESK_MSG_HEADER_SIZE) {
        out_len = build_reply_frame(out_buf, out_cap, 0, 0, DESK_ERR_INVAL, NULL, 0, 0);
    } else {
        const desk_msg_hdr_t* hdr = (const desk_msg_hdr_t*)in_buf;
        uint16_t rtype = hdr->type;
        uint32_t rseq  = hdr->seq;
        int32_t v = desk_msg_validate(in_buf, in_len);
        if (v != DESK_OK) {
            if (hdr->magic == DESK_MSG_MAGIC)
                out_len = build_reply_frame(out_buf, out_cap, rtype, rseq, v, NULL, 0, 0);
            else
                out_len = build_reply_frame(out_buf, out_cap, 0, 0, DESK_ERR_INVAL, NULL, 0, 0);
        } else if (rtype == DESK_TRANSPORT_REQ_GET_EVT_RING) {
            /* Portable stream-socket event ring bootstrap (identical to DESK_CNTL_GET_EVT_RING). */
            if (conn_ensure_ring(c)) {
                desk_evt_ring_info_t ri;
                memset(&ri, 0, sizeof(ri));
                ri.shm_id    = c->ring_shm_id;
                ri.ring_size = c->ring_size;
                ri.evt_node  = c->evt_node;
                if (c->ring_fd >= 0) desk_be_reply_attach_fd(c, c->ring_fd);
                if (c->wake_fd >= 0) desk_be_reply_attach_fd(c, c->wake_fd);
                out_len = build_reply_frame(out_buf, out_cap, rtype, rseq, DESK_OK,
                        &ri, sizeof(ri), 0);
            } else {
                out_len = build_reply_frame(out_buf, out_cap, rtype, rseq, DESK_ERR_NOMEM,
                        NULL, 0, 0);
            }
        } else {
            /* Held under g_lock: reuse a static zeroed reply buffer instead of
             * calloc(1, 65536) + free() on every single SURFACE_COMMIT IPC. */
            static unsigned char s_rep_buf[DESK_MAX_MSG_SIZE];
            static uint32_t s_rep_dirty = 0u;
            if (s_rep_dirty > 0u) {
                memset(s_rep_buf, 0, s_rep_dirty);
                s_rep_dirty = 0u;
            }
            uint32_t rlen = 0;
            uint16_t rflags = 0;
            int32_t st = handle_request(c, rtype,
                    (const unsigned char*)in_buf + DESK_MSG_HEADER_SIZE,
                    hdr->size - DESK_MSG_HEADER_SIZE,
                    s_rep_buf, DESK_MAX_MSG_SIZE, &rlen, &rflags);
            if (rlen > 0u)
                s_rep_dirty = (rlen <= DESK_MAX_MSG_SIZE) ? rlen : DESK_MAX_MSG_SIZE;
            out_len = build_reply_frame(out_buf, out_cap, rtype, rseq, st,
                    (st == DESK_OK || rlen > 0u) ? s_rep_buf : NULL,
                    (st == DESK_OK || rlen > 0u) ? rlen : 0u,
                    rflags);
        }
    }
    pthread_mutex_unlock(&g_lock);
    return out_len;
}

bool desk_core_get_evt_ring(conn_t* c, desk_evt_ring_info_t* out_info,
        int* out_ring_fd, int* out_wake_fd) {
    if (c == NULL || out_info == NULL) return false;
    pthread_mutex_lock(&g_lock);
    bool ok = conn_ensure_ring(c);
    if (ok) {
        memset(out_info, 0, sizeof(*out_info));
        out_info->shm_id    = c->ring_shm_id;
        out_info->ring_size = c->ring_size;
        out_info->evt_node  = c->evt_node;
        if (out_ring_fd) *out_ring_fd = c->ring_fd;
        if (out_wake_fd) *out_wake_fd = c->wake_fd;
    }
    pthread_mutex_unlock(&g_lock);
    return ok;
}

/* ---- compositor loop ------------------------------------------------------- */

static uint32_t fnv1a_32(const uint8_t* data, int sz) {
    uint32_t h = 2166136261u;
    for (int i = 0; i < sz; i++) {
        h ^= (uint32_t)data[i];
        h *= 16777619u;
    }
    return h;
}

static void maybe_reload_theme(uint64_t now_ms) {
    static uint64_t s_last_check_ms = 0;
    static char s_last_name[64] = {0};
    static uint32_t s_last_settings_hash = 0;
    static bool s_boot_polled = false;
    bool forced = g_theme_reload_requested;
    if (!forced && g_theme_rpc_active)
        return;
    if (!forced && s_boot_polled && now_ms - s_last_check_ms < 2000u)
        return;
    g_theme_reload_requested = false;
    s_last_check_ms = now_ms;

    char nm[64] = {0};
    bool theme_changed = false;
    if (forced || !g_theme_rpc_active) {
        int sz = 0;
        uint8_t* data = desk_os_readfile("/tmp/desk-theme.txt", &sz);
        if (data != NULL && sz > 0) {
            int n = (sz < (int)sizeof(nm) - 1) ? sz : (int)sizeof(nm) - 1;
            memcpy(nm, data, (size_t)n);
            nm[n] = 0;
            while (n > 0 && (nm[n - 1] == '\n' || nm[n - 1] == '\r' || nm[n - 1] == ' '))
                nm[--n] = 0;
            if (n > 0 && strcmp(nm, s_last_name) != 0)
                theme_changed = true;
        }
        free(data);
    }

    bool settings_changed = false;
    int ssz = 0;
    uint8_t* sdata = desk_os_readfile("/tmp/desk-settings.json", &ssz);
    if (!s_boot_polled && (sdata == NULL || ssz <= 0)) {
        free(sdata);
        ssz = 0;
        sdata = desk_os_readfile("/etc/desk/settings.json", &ssz);
    }
    if (sdata != NULL && ssz > 0) {
        uint32_t h = fnv1a_32(sdata, ssz);
        if (s_boot_polled && h != s_last_settings_hash)
            settings_changed = true;
        s_last_settings_hash = h;
    }
    s_boot_polled = true;
    free(sdata);

    if (!theme_changed && !settings_changed)
        return;

    pthread_mutex_lock(&g_lock);
    bool applied = false;
    if (theme_changed && nm[0] != 0) {
        snprintf(s_last_name, sizeof(s_last_name), "%s", nm);
        applied = dui_theme_load(nm);
        if (applied)
            theme_apply_tokens();
    } else if (settings_changed) {
        applied = true;
    }
    if (applied) {
        dui_app_theme_t app_th;
        dui_theme_resolve_app_current(&app_th);
        apply_display_filter_tokens(&app_th);
        g_theme_generation++;
        g_color_scheme = app_th.is_light ? DESK_COLOR_SCHEME_LIGHT : DESK_COLOR_SCHEME_DARK;
        g_accent_argb = app_th.color_accent;
        damage_all();
        broadcast_theme_changed();
    }
    pthread_mutex_unlock(&g_lock);
}

static void reclaim_idle_caches_locked(uint64_t now_us) {
    static uint64_t s_last_reclaim_us = 0;
    if (now_us - s_last_reclaim_us < 1000000ull)
        return;
    s_last_reclaim_us = now_us;

    for (int i = 0; i < MAX_CONNS; i++) {
        conn_t* c = &g_srv.conns[i];
        if (!c->used || c->cap_shm_px == NULL) continue;
        if (now_us >= c->cap_shm_last_us &&
                (now_us - c->cap_shm_last_us) >= 2000000ull) {
            desk_shm_free(c->cap_shm_id, c->cap_shm_fd, c->cap_shm_px, c->cap_shm_bytes);
            c->cap_shm_px = NULL;
            c->cap_shm_id = -1;
            c->cap_shm_fd = -1;
            c->cap_shm_bytes = 0;
            c->cap_shm_last_us = 0;
            c->cap_last_fb_seq = 0;
            c->cap_last_w = 0;
            c->cap_last_h = 0;
            c->cap_track_win_id = 0;
        }
    }

    for (int i = 0; i < MAX_WINDOWS; i++) {
        const win_t* w = &g_srv.wins[i];
        if (!win_is_covered(w))
            continue;
        surface_t* s = find_surface(w->surface_id);
        if (s != NULL && s->snap != NULL)
            surface_drop_snapshot(s);
    }

    if (g_halo_save != NULL && now_us >= g_halo_save_last_us &&
            (now_us - g_halo_save_last_us) >= 2000000ull) {
        free_halo_save();
    }

    if (now_us >= g_live_blur_last_us &&
            (now_us - g_live_blur_last_us) >= 2000000ull) {
        desk_fx_release_scratch();
    }

    bool any_backdrop = false;
    for (int i = 0; i < MAX_WINDOWS; i++) {
        const win_t* w = &g_srv.wins[i];
        if (w->used && w->mapped && w->backdrop_style != DESK_BACKDROP_NONE) {
            any_backdrop = true;
            break;
        }
    }
    if (!any_backdrop) {
        desk_fx_release_caches();
        free_halo_save();
    }
}

int desk_core_compositor_step(void) {
    uint64_t t0_us = perf_now_us();
    uint64_t t0 = t0_us / 1000ull;
    bool need_flush = false;
    bool anim_running = false;

    maybe_reload_theme(t0);

    pthread_mutex_lock(&g_lock);
    reclaim_idle_caches_locked(t0_us);
    if (g_power_state == DESK_POWER_OFF) {
        bool blank = g_power_blank_pending;
        pthread_mutex_unlock(&g_lock);
        if (blank) {
            /* g_fb_lock keeps a concurrent mode switch from replacing the
             * scan-out buffer while it is being blanked and flushed. */
            pthread_mutex_lock(&g_fb_lock);
            pthread_mutex_lock(&g_lock);
            if (g_power_state == DESK_POWER_OFF && g_power_blank_pending) {
                g_power_blank_pending = false;
                set_clip(0, 0, g_w, g_h);
                fill_clipped(0, 0, g_w, g_h, GFX_ARGB(255, 0, 0, 0));
                need_flush = true;
            }
            pthread_mutex_unlock(&g_lock);
            if (need_flush) {
                sync_cpu_fb_to_disp(0, 0, g_w, g_h);
                desk_be_display_flush(NULL, 0, true);
                g_flush_all = false;
            }
            pthread_mutex_unlock(&g_fb_lock);
        }
        desk_os_sleep_us(100000u);
        return 0;
    }

    /* Only yield on display_busy when there is NO new damage to compose
     * (waiting to push the final resting frame). When new damage is pending,
     * compose the next frame in parallel while fbdisplayd drains the previous
     * VRAM transfer! */
    if (!(g_damage_all || g_damage_n > 0 || g_drag_dirty) &&
            g_flush_pending && desk_be_display_busy()) {
        pthread_mutex_unlock(&g_lock);
        desk_os_sleep_us(500u);
        return 0;
    }

    {
        desk_gesture_out_t gouts[2];
        uint32_t ng = desk_gesture_rec_tick(&g_gesture_rec, t0, g_scale, gouts, 2);
        for (uint32_t g = 0; g < ng; g++) {
            win_t* fb = (g_touch_primary_slot >= 0 && g_touch_primary_slot < DESK_TOUCH_MAX)
                    ? g_touch_slots[g_touch_primary_slot].target : NULL;
            emit_gesture_phased(gouts[g].kind, gouts[g].phase,
                    gouts[g].x, gouts[g].y, gouts[g].dx, gouts[g].dy,
                    gouts[g].scale, gouts[g].rotation, gouts[g].fingers, fb);
        }
        flush_all_event_rings_locked();
        static uint64_t s_last_lifecycle_ms = 0;
        if (t0 - s_last_lifecycle_ms >= 50u) {
            s_last_lifecycle_ms = t0;
            update_window_lifecycles(DESK_LIFECYCLE_REASON_FOCUS);
        }
    }

    for (int i = 0; i < MAX_WINDOWS; i++) {
        win_t* w = &g_srv.wins[i];
        bool was_genie = desk_anim_is_genie(&w->anim);
        if (!w->used || (!w->mapped && !was_genie) || !w->anim.active) continue;
        desk_rect_t pre;
        win_extent(w, &pre);
        if (desk_anim_tick(&w->anim, t0)) {
            damage_rect(pre.x, pre.y, pre.w, pre.h);
            if (w->mapped || desk_anim_is_genie(&w->anim))
                damage_win(w);
        }
        if (w->anim.active) {
            anim_running = true;
        } else {
            win_free_title_snap(w);
        }
    }

    bool has_damage = g_damage_all || g_damage_n > 0 || g_drag_dirty;
    /* Only enforce strict 30 Hz pacing during interactive drag/resize when a
     * VNC capture client is active. Normal rendering (desktop, 3D, video,
     * audio visualizers, animations, and local drag/resize) keeps the original
     * low-latency wakeup path for full 100+ fps throughput. */
    bool vnc_active = (g_last_capture_us != 0 &&
            t0_us >= g_last_capture_us && (t0_us - g_last_capture_us) < 2000000ull);
    bool vnc_drag_pace = vnc_active && (g_dragging || g_resizing);
    uint64_t since_present = (t0_us >= g_last_present_us)
            ? (t0_us - g_last_present_us) : 33000u;
    if (vnc_drag_pace) {
        while (has_damage && g_power_state != DESK_POWER_OFF && since_present < 33000u) {
            uint64_t wait_us = 33000u - since_present;
            struct timeval tv;
            gettimeofday(&tv, NULL);
            uint64_t abs_us = (uint64_t)tv.tv_sec * 1000000ull + (uint64_t)tv.tv_usec + wait_us;
            struct timespec ts;
            ts.tv_sec  = (time_t)(abs_us / 1000000ull);
            ts.tv_nsec = (long)((abs_us % 1000000ull) * 1000ull);
            int wrc = pthread_cond_timedwait(&g_wake_cond, &g_lock, &ts);
            t0_us = perf_now_us();
            has_damage = g_damage_all || g_damage_n > 0 || g_drag_dirty;
            if (wrc == ETIMEDOUT)
                break;
            since_present = (t0_us >= g_last_present_us)
                    ? (t0_us - g_last_present_us) : 33000u;
        }
    } else if (!g_dragging && !g_resizing && has_damage &&
            g_power_state != DESK_POWER_OFF && since_present < FRAME_PACE_US) {
        uint64_t wait_us = FRAME_PACE_US - since_present;
        struct timeval tv;
        gettimeofday(&tv, NULL);
        uint64_t abs_us = (uint64_t)tv.tv_sec * 1000000ull + (uint64_t)tv.tv_usec + wait_us;
        struct timespec ts;
        ts.tv_sec  = (time_t)(abs_us / 1000000ull);
        ts.tv_nsec = (long)((abs_us % 1000000ull) * 1000ull);
        pthread_cond_timedwait(&g_wake_cond, &g_lock, &ts);
        t0_us = perf_now_us();
    }

    has_damage = g_damage_all || g_damage_n > 0 || g_drag_dirty;
    if (!has_damage && !g_flush_pending) {
        if (g_frames_pending) {
            g_frames_pending = false;
            emit_frame_done();
        }
        uint64_t now_us = perf_now_us();
        uint64_t dt_us = now_us - t0_us;
        bool interactive = anim_running || g_dragging || g_resizing ||
                (now_us >= g_last_activity_us && (now_us - g_last_activity_us) < 150000ull);
        uint64_t target_us = interactive ? FRAME_US_ACTIVE : FRAME_US_IDLE;
        if (dt_us < target_us) {
            uint64_t wait_us = target_us - dt_us;
            struct timeval tv;
            gettimeofday(&tv, NULL);
            uint64_t abs_us = (uint64_t)tv.tv_sec * 1000000ull + (uint64_t)tv.tv_usec + wait_us;
            struct timespec ts;
            ts.tv_sec  = (time_t)(abs_us / 1000000ull);
            ts.tv_nsec = (long)((abs_us % 1000000ull) * 1000ull);
            pthread_cond_timedwait(&g_wake_cond, &g_lock, &ts);
        }
        pthread_mutex_unlock(&g_lock);
        return 0;
    }

    pthread_mutex_unlock(&g_lock);
    pthread_mutex_lock(&g_fb_lock);
    pthread_mutex_lock(&g_lock);
    desk_mt_set_max_threads((vnc_active && (g_dragging || g_resizing)) ? 1 : 4);
    uint64_t comp_start_us = perf_now_us();
    need_flush = compose_damage();
    if (need_flush)
        g_last_present_us = comp_start_us;
    /* compose_damage() has already finished reading every client surface into
     * g_fb; release FRAME_DONE now so double-buffered media/3D clients can
     * decode/render the next frame on another core while fbdisplayd flushes. */
    if (g_frames_pending) {
        g_frames_pending = false;
        emit_frame_done();
    }
    pthread_mutex_unlock(&g_lock);

    if (need_flush || g_flush_pending) {
        uint64_t ft0 = perf_now_us();
        int r = desk_be_display_flush(g_flush_rects, g_flush_n, g_flush_all);
        uint64_t fdt = perf_now_us() - ft0;
        if (r == 1) {
            g_flush_pending = true;
        } else {
            g_flush_pending = false;
            pthread_mutex_lock(&g_lock);
            g_perf.flush_us += fdt;
            g_flush_all = false;
            g_flush_n = 0;
            pthread_mutex_unlock(&g_lock);
        }
    }
    pthread_mutex_unlock(&g_fb_lock);

    uint64_t now_us = perf_now_us();
    uint64_t dt_us = now_us - t0_us;
    pthread_mutex_lock(&g_lock);
    bool pending = g_damage_all || g_damage_n > 0 || g_drag_dirty || g_frames_pending;
    bool interactive = need_flush || g_flush_pending || anim_running ||
            g_dragging || g_resizing ||
            (now_us >= g_last_activity_us && (now_us - g_last_activity_us) < 150000ull);
    uint64_t target_us = interactive ? FRAME_US_ACTIVE : FRAME_US_IDLE;
    if (!pending && dt_us < target_us) {
        uint64_t wait_us = target_us - dt_us;
        struct timeval tv;
        gettimeofday(&tv, NULL);
        uint64_t abs_us = (uint64_t)tv.tv_sec * 1000000ull + (uint64_t)tv.tv_usec + wait_us;
        struct timespec ts;
        ts.tv_sec  = (time_t)(abs_us / 1000000ull);
        ts.tv_nsec = (long)((abs_us % 1000000ull) * 1000ull);
        pthread_cond_timedwait(&g_wake_cond, &g_lock, &ts);
    }
    pthread_mutex_unlock(&g_lock);
    return 0;
}

/* ---- runtime control & diagnostics ---------------------------------------- */

char* desk_core_dev_cmd(int argc, char** argv) {
    char* out = (char*)calloc(1, 4096);
    if (out == NULL) return NULL;
    size_t cap = 4096, len = 0;

    const char* sub = (argc >= 1 && argv != NULL && argv[0] != NULL) ? argv[0] : "help";
    pthread_mutex_lock(&g_lock);
    if (strcmp(sub, "sleep") == 0) {
        set_display_power(DESK_POWER_OFF, 0);
        snprintf(out, cap, "deskd: display power -> OFF\n");
    } else if (strcmp(sub, "wake") == 0) {
        set_display_power(DESK_POWER_ON, 0);
        snprintf(out, cap, "deskd: display power -> ON\n");
    } else if (strcmp(sub, "cursor") == 0 && argc >= 2) {
        bool vis = (strcmp(argv[1], "off") != 0 && strcmp(argv[1], "0") != 0);
        g_cursor_visible = vis;
        damage_cursor(g_ptr_x, g_ptr_y);
        snprintf(out, cap, "deskd: cursor -> %s\n", vis ? "on" : "off");
    } else if (strcmp(sub, "stat") == 0) {
        int n_conns = 0, n_wins = 0, n_mapped = 0, n_surfs = 0, n_sub = 0;
        for (int i = 0; i < MAX_CONNS; i++) if (g_srv.conns[i].used) n_conns++;
        for (int i = 0; i < MAX_WINDOWS; i++) {
            if (g_srv.wins[i].used) { n_wins++; if (g_srv.wins[i].mapped) n_mapped++; }
        }
        for (int i = 0; i < MAX_SURFACES; i++) if (g_srv.surfaces[i].used) n_surfs++;
        for (int i = 0; i < MAX_SUBSURFACES; i++) if (g_srv.subsurfaces[i].used) n_sub++;
        uint64_t up_s = (desk_os_time_ms() - g_start_ms) / 1000u;
        const char* pstr = (g_power_state == DESK_POWER_OFF) ? "OFF"
                         : (g_power_state == DESK_POWER_DIM) ? "DIM" : "ON";
        uint64_t ring_coal = 0, ring_drop = 0, ring_resync = 0;
        for (int i = 0; i < MAX_CONNS; i++) {
            if (!g_srv.conns[i].used) continue;
            ring_coal   += g_srv.conns[i].ring_writer.coalesced;
            ring_drop   += g_srv.conns[i].ring_writer.dropped_motion +
                           g_srv.conns[i].ring_writer.dropped_other;
            ring_resync += g_srv.conns[i].ring_writer.resyncs;
        }
        snprintf(out, cap,
                "deskd v1.3  display=%dx%d (phys=%dx%d rot=%u scale=%u)  power=%s  uptime=%lus\n"
                "conns=%d/%d  wins=%d (mapped=%d)/%d  surfs=%d/%d  subsurfs=%d/%d  policy=%u\n"
                "g2d=%s (gpu_ver=%u blits=%u cpu_blits=%u)  theme_gen=%u  scheme=%s\n"
                "ring: coalesced=%lu dropped=%lu resyncs=%lu\n",
                g_w, g_h, g_phys_w, g_phys_h, g_rotation, g_scale, pstr, (unsigned long)up_s,
                n_conns, MAX_CONNS, n_wins, n_mapped, MAX_WINDOWS,
                n_surfs, MAX_SURFACES, n_sub, MAX_SUBSURFACES, g_wm_policy.mode,
                (g_g2d_available && g_g2d_blit_supported) ? "on" : "off",
                g_gpu_version, g_g2d_blits, g_cpu_blits,
                g_theme_generation,
                g_color_scheme == DESK_COLOR_SCHEME_DARK ? "dark" : "light",
                (unsigned long)ring_coal, (unsigned long)ring_drop, (unsigned long)ring_resync);
    } else if (strcmp(sub, "list") == 0) {
        len += (size_t)snprintf(out + len, cap - len,
                "ID   PID   TYPE STATE MAP FOC  GEOM               TITLE\n");
        for (int i = 0; i < MAX_WINDOWS && len + 128 < cap; i++) {
            win_t* w = &g_srv.wins[i];
            if (!w->used) continue;
            len += (size_t)snprintf(out + len, cap - len,
                    "%-4d %-5d %-4u %-5u %-3d %-4d %d,%d %dx%d  %s\n",
                    w->id, w->conn ? w->conn->main_pid : -1,
                    w->type, w->state, w->mapped ? 1 : 0, w->focused ? 1 : 0,
                    w->x, w->y, w->w, w->h, w->title);
        }
    } else if (strcmp(sub, "bufs") == 0) {
        len += (size_t)snprintf(out + len, cap - len,
                "display_fb: %dx%d shm_id=%d g2d_blits=%u cpu_blits=%u\n",
                g_w, g_h, g_disp.shm_id, g_g2d_blits, g_cpu_blits);
        for (int i = 0; i < MAX_SURFACES && len + 128 < cap; i++) {
            surface_t* s = &g_srv.surfaces[i];
            if (!s->used) continue;
            len += (size_t)snprintf(out + len, cap - len,
                    "  surf %-4d pid=%-5d %ux%u fmt=%u shm=%d back=%d snap=%d win=%d\n",
                    s->id, s->conn ? s->conn->main_pid : -1,
                    s->w, s->h, s->format, s->shm_id, s->back_shm_id,
                    s->snap_shm_id, s->bound_win);
        }
    } else if (strcmp(sub, "mem") == 0) {
        desk_os_heap_info_t hs;
        desk_os_heap_stat(&hs);
        snprintf(out, cap,
                "heap: used_kb=%u free_kb=%u blocks=%u free_blocks=%u\n"
                "scratch: mapped_kb=%u\n",
                hs.used_kb, hs.free_kb,
                hs.blocks, hs.free_blocks,
                (uint32_t)(g_bigbuf_bytes / 1024u));
    } else if (strcmp(sub, "perf") == 0) {
        if (argc >= 2 && strcmp(argv[1], "reset") == 0) {
            memset(&g_perf, 0, sizeof(g_perf));
            snprintf(out, cap, "deskd: perf counters reset\n");
        } else {
            uint64_t f = g_perf.frames > 0u ? g_perf.frames : 1u;
            snprintf(out, cap,
                    "frames=%lu  cpu_fb=%s\n"
                    "avg_compose_ms=%.2f  max_compose_ms=%.2f  avg_flush_ms=%.2f\n"
                    "avg_backdrop_ms=%.2f  avg_shadow_ms=%.2f  avg_blit_ms=%.2f  avg_drag_bg_ms=%.2f  avg_halo_ms=%.2f\n"
                    "wp_blur_hits=%lu  live_blur_hits=%lu  drag_bg_hits=%lu  drag_bg_builds=%lu\n",
                    (unsigned long)g_perf.frames,
                    (g_cpu_fb != NULL && g_fb.px == g_cpu_fb) ? "cpu_shadow"
                    : (g_disp.direct_cached ? "direct_cached" : "shm_nocache"),
                    (double)g_perf.compose_us / (1000.0 * (double)f),
                    (double)g_perf.max_frame_us / 1000.0,
                    (double)g_perf.flush_us / (1000.0 * (double)f),
                    (double)g_perf.backdrop_us / (1000.0 * (double)f),
                    (double)g_perf.shadow_us / (1000.0 * (double)f),
                    (double)g_perf.blit_us / (1000.0 * (double)f),
                    (double)g_perf.drag_bg_us / (1000.0 * (double)f),
                    (double)g_perf.halo_us / (1000.0 * (double)f),
                    (unsigned long)g_perf.wp_blur_hits,
                    (unsigned long)g_perf.live_blur_hits,
                    (unsigned long)g_perf.drag_bg_hits,
                    (unsigned long)g_perf.drag_bg_builds);
        }
    } else {
        snprintf(out, cap,
                "deskd commands: help | stat | list | bufs | mem | perf [reset] | sleep | wake | cursor <on|off>\n");
    }
    pthread_mutex_unlock(&g_lock);
    return out;
}

/* ---- shape configuration --------------------------------------------------- */

static int json_int_after(const char* s, const char* key, int def) {
    const char* p = strstr(s, key);
    if (p == NULL) return def;
    p += strlen(key);
    p = strchr(p, ':');
    if (p == NULL) return def;
    p++;
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') p++;
    if (*p == '-' || (*p >= '0' && *p <= '9'))
        return atoi(p);
    return def;
}

static void load_shape_config(void) {
    memset(&g_shape, 0, sizeof(g_shape));
    g_shape.type = DESK_SHAPE_RECT;
    g_shape.center_x = -1;
    g_shape.center_y = -1;
    g_shape.radius = -1;
    for (int i = 0; i < 4; i++) {
        g_shape.corner[i] = -1;
        g_shape.safe_inset[i] = -1;
    }

    int sz = 0;
    uint8_t* data = desk_os_readfile("/etc/desk.json", &sz);
    if (data != NULL && sz > 0) {
        char* txt = (char*)data;
        const char* sp = strstr(txt, "\"shape\"");
        if (sp != NULL) {
            sp = strchr(sp, ':');
            if (sp != NULL) {
                sp = strchr(sp, '"');
                if (sp != NULL) {
                    sp++;
                    if (strncmp(sp, "rounded", 7) == 0)
                        g_shape.type = DESK_SHAPE_ROUNDED_RECT;
                    else if (strncmp(sp, "round", 5) == 0)
                        g_shape.type = DESK_SHAPE_ROUND;
                }
            }
        }
        int radius = json_int_after(txt, "\"radius\"", -1);
        if (g_shape.type == DESK_SHAPE_ROUND) {
            g_shape.radius = radius;
        } else if (g_shape.type == DESK_SHAPE_ROUNDED_RECT) {
            for (int i = 0; i < 4; i++) g_shape.corner[i] = radius;
        }
        g_shape.center_x = json_int_after(txt, "\"center_x\"", -1);
        g_shape.center_y = json_int_after(txt, "\"center_y\"", -1);
        free(data);
    }
    g_shape_nonrect = (g_shape.type != DESK_SHAPE_RECT);
    desk_shape_safe_rect(&g_shape, g_w, g_h, &g_safe);
    shape_spans_init();
    set_clip(0, 0, g_w, g_h);
}

/* ---- main ------------------------------------------------------------------ */

int main(int argc, char** argv) {
    (void)argc; (void)argv;
    g_start_ms = desk_os_time_ms();
    desk_os_log("deskd: starting (Desk Protocol v1.3 multi-OS compositor)\n");
    pthread_mutex_init(&g_lock, NULL);
    pthread_mutex_init(&g_fb_lock, NULL);
    pthread_cond_init(&g_wake_cond, NULL);

    desk_be_gpu_probe(&g_g2d_available, &g_g2d_blit_supported,
            &g_gpu_version, &g_gpu_clock_hz, &g_pgl_3d_available);
    desk_os_log("deskd: g2d=%d gpu_ver=%u clock_hz=%u pgl3d=%d\n",
            g_g2d_available ? 1 : 0, g_gpu_version, g_gpu_clock_hz,
            g_pgl_3d_available ? 1 : 0);

    if (!desk_be_display_open(&g_disp) || g_disp.w <= 0 || g_disp.h <= 0) {
        desk_os_log("deskd: failed to open display backend\n");
        return -1;
    }

    g_phys_w = g_disp.w;
    g_phys_h = g_disp.h;
    g_w = g_phys_w;
    g_h = g_phys_h;
    g_scale = default_scale_for_mode(g_w, g_h);
    desk_gesture_rec_init(&g_gesture_rec);
    desk_wm_policy_default(&g_wm_policy);
    memset(&g_insets, 0, sizeof(g_insets));
    desk_mt_init();
    init_fb_buffers();
    theme_load();
    load_shape_config();
    if (dui_font_init())
        desk_os_log("deskd: font title=%s ui=%s\n",
                dui_font_name(dui_font_role(DUI_FONT_ROLE_TITLE)),
                dui_font_name(dui_font_role(DUI_FONT_ROLE_UI)));
    else
        desk_os_log("deskd: font backend unavailable, using bitmap fallback\n");

    g_ptr_x = g_w / 2;
    g_ptr_y = g_h / 2;
    g_srv.next_surface_id = 0;
    g_srv.next_win_id = 0;
    g_srv.next_z = 0;
    g_srv.next_notify = 0;

    desk_os_log("deskd: display %dx%d shape=%d safe=%d,%d %dx%d\n",
            g_w, g_h, (int)g_shape.type,
            g_safe.x, g_safe.y, g_safe.w, g_safe.h);

    int r = desk_be_run();
    desk_be_display_close();
    pthread_cond_destroy(&g_wake_cond);
    pthread_mutex_destroy(&g_fb_lock);
    pthread_mutex_destroy(&g_lock);
    return r;
}
