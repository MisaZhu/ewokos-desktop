/* ewok_dui_shim.c — Minimal `libdui` rendering bridge for `rust/ewok-nsh-ui`.
 *
 * Works identically on native EwokOS AArch64 (`DESK_OS_EWOKOS=1`),
 * Unkernel / Linux static musl, and macOS/Linux host (`deskd_host`).
 */
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#include <dui/desk_simd.h>
#include <dui/dui_draw.h>
#include <dui/font.h>
#include <gfx.h>

static bool g_nsh_ui_font_ready = false;

static dui_font_t* nsh_ui_font_for_role(int32_t role) {
    if (!g_nsh_ui_font_ready) {
        g_nsh_ui_font_ready = true;
        (void)dui_font_init();
    }
    dui_font_role_t r = (role == 1) ? DUI_FONT_ROLE_MONO
                      : (role == 2) ? DUI_FONT_ROLE_TITLE
                                    : DUI_FONT_ROLE_UI;
    dui_font_t* f = dui_font_role(r);
    return f != NULL ? f : dui_font_role(DUI_FONT_ROLE_DEFAULT);
}

void ewok_nsh_ui_clear(uint32_t* pixels, int32_t w, int32_t h, uint32_t stride_bytes, uint32_t argb) {
    if (pixels == NULL || w <= 0 || h <= 0) return;
    uint32_t stride_px = stride_bytes / 4u;
    if (stride_px == (uint32_t)w) {
        desk_simd_fill32(pixels, argb, (size_t)w * (size_t)h);
        return;
    }
    for (int32_t y = 0; y < h; y++) {
        desk_simd_fill32(pixels + (size_t)y * stride_px, argb, (size_t)w);
    }
}

void ewok_nsh_ui_set_clip(int32_t x, int32_t y, int32_t w, int32_t h) {
    dui_draw_set_clip(x, y, w, h);
}

void ewok_nsh_ui_clear_clip(void) {
    dui_draw_clear_clip();
}

void ewok_nsh_ui_set_clip_rrect(int32_t x, int32_t y, int32_t w, int32_t h, int32_t r) {
    dui_draw_set_clip_rrect(x, y, w, h, r);
}

void ewok_nsh_ui_clear_clip_rrect(void) {
    dui_draw_clear_clip_rrect();
}

void ewok_nsh_ui_fill_rrect(uint32_t* pixels, int32_t w, int32_t h, uint32_t stride_bytes,
                            int32_t x, int32_t y, int32_t rw, int32_t rh,
                            int32_t radius, uint32_t argb) {
    if (pixels == NULL || w <= 0 || h <= 0 || rw <= 0 || rh <= 0) return;
    gfx_t g;
    gfx_init(&g, pixels, (uint32_t)w, (uint32_t)h, stride_bytes);
    dui_draw_rrect_fill(&g, x, y, rw, rh, radius > 0 ? radius : 0, argb);
}

void ewok_nsh_ui_gradient(uint32_t* pixels, int32_t w, int32_t h, uint32_t stride_bytes,
                          int32_t x, int32_t y, int32_t rw, int32_t rh,
                          int32_t radius, uint32_t c0, uint32_t c1, uint8_t horizontal) {
    if (pixels == NULL || w <= 0 || h <= 0 || rw <= 0 || rh <= 0) return;
    gfx_t g;
    gfx_init(&g, pixels, (uint32_t)w, (uint32_t)h, stride_bytes);
    dui_draw_gradient(&g, x, y, rw, rh, radius > 0 ? radius : 0, c0, c1, horizontal ? 1 : 0);
}

void ewok_nsh_ui_stroke_rrect(uint32_t* pixels, int32_t w, int32_t h, uint32_t stride_bytes,
                              int32_t x, int32_t y, int32_t rw, int32_t rh,
                              int32_t radius, int32_t thickness, uint32_t argb) {
    if (pixels == NULL || w <= 0 || h <= 0 || rw <= 0 || rh <= 0 || thickness <= 0) return;
    gfx_t g;
    gfx_init(&g, pixels, (uint32_t)w, (uint32_t)h, stride_bytes);
    dui_draw_rrect_outline(&g, x, y, rw, rh, radius > 0 ? radius : 0, thickness, argb);
}

void ewok_nsh_ui_shadow(uint32_t* pixels, int32_t w, int32_t h, uint32_t stride_bytes,
                        int32_t x, int32_t y, int32_t rw, int32_t rh,
                        int32_t radius, int32_t blur, int32_t dx, int32_t dy, uint32_t argb) {
    if (pixels == NULL || w <= 0 || h <= 0 || rw <= 0 || rh <= 0 || blur <= 0) return;
    gfx_t g;
    gfx_init(&g, pixels, (uint32_t)w, (uint32_t)h, stride_bytes);
    dui_draw_shadow(&g, x + dx, y, rw, rh, radius > 0 ? radius : 0, blur, dy, argb);
}

void ewok_nsh_ui_draw_text(uint32_t* pixels, int32_t w, int32_t h, uint32_t stride_bytes,
                           int32_t x, int32_t y, uint32_t argb, int32_t size,
                           uint8_t bold, int32_t role,
                           uint8_t has_clip, int32_t cx, int32_t cy, int32_t cw, int32_t ch,
                           const char* text) {
    if (pixels == NULL || text == NULL || text[0] == 0 || w <= 0 || h <= 0) return;
    gfx_t g;
    gfx_init(&g, pixels, (uint32_t)w, (uint32_t)h, stride_bytes);
    dui_font_t* f = nsh_ui_font_for_role(role);
    int32_t px = size < 8 ? 8 : size;
    dui_text_draw_styled(&g, f, px, x, y, text, argb, bold != 0,
                         has_clip != 0, cx, cy, cw, ch);
}

void ewok_nsh_ui_blit_argb(uint32_t* pixels, int32_t w, int32_t h, uint32_t stride_bytes,
                           const uint32_t* src, uint32_t sw, uint32_t sh,
                           int32_t dx, int32_t dy,
                           uint8_t has_clip, int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    if (pixels == NULL || src == NULL || sw == 0 || sh == 0 || w <= 0 || h <= 0) return;
    int32_t x0 = dx < 0 ? 0 : dx;
    int32_t y0 = dy < 0 ? 0 : dy;
    int32_t x1 = (dx + (int32_t)sw > w) ? w : (dx + (int32_t)sw);
    int32_t y1 = (dy + (int32_t)sh > h) ? h : (dy + (int32_t)sh);
    if (has_clip) {
        if (cx > x0) x0 = cx;
        if (cy > y0) y0 = cy;
        if (cx + cw < x1) x1 = cx + cw;
        if (cy + ch < y1) y1 = cy + ch;
    }
    if (x0 >= x1 || y0 >= y1) return;
    uint32_t stride_px = stride_bytes / 4u;
    for (int32_t py = y0; py < y1; py++) {
        uint32_t* dst_row = pixels + (size_t)py * stride_px;
        const uint32_t* src_row = src + (size_t)(py - dy) * (size_t)sw;
        for (int32_t px = x0; px < x1; px++) {
            uint32_t s = src_row[px - dx];
            uint32_t sa = s >> 24;
            if (sa == 0u) continue;
            if (sa == 255u) {
                dst_row[px] = s;
            } else {
                uint32_t d = dst_row[px];
                uint32_t inv = 255u - sa;
                uint32_t or_ = (((s >> 16) & 0xFFu) * sa + ((d >> 16) & 0xFFu) * inv + 127u) / 255u;
                uint32_t og  = (((s >> 8)  & 0xFFu) * sa + ((d >> 8)  & 0xFFu) * inv + 127u) / 255u;
                uint32_t ob  = ((s & 0xFFu) * sa + (d & 0xFFu) * inv + 127u) / 255u;
                uint32_t oa  = sa + (((d >> 24) & 0xFFu) * inv + 127u) / 255u;
                dst_row[px] = (oa << 24) | (or_ << 16) | (og << 8) | ob;
            }
        }
    }
}
