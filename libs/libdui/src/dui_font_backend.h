/* dui_font_backend.h — Pluggable font rasterizer backend interface for libdui.
 *
 * Keeps manifest loading, fallback chains, glyph caching, and gamma-correct
 * text blitting 100% OS-agnostic inside dui_font.c. Each OS/platform supplies
 * one small backend under libs/libdui/src/<os>/:
 *   - ewokos/dui_font_ewokos.c : EwokOS fontd + libfont
 *   - posix/dui_font_posix.c   : FreeType2 (DUI_FONT_USE_FREETYPE=1) or built-in
 *                                zero-dependency TrueType rasterizer
 */
#ifndef DUI_FONT_BACKEND_H
#define DUI_FONT_BACKEND_H

#include <stdbool.h>
#include <stdint.h>

typedef struct dui_font_face dui_font_face_t;

typedef struct dui_font_glyph_raw {
    uint8_t* bitmap;      /* heap-allocated tight w*h 8-bit alpha coverage, or NULL */
    int16_t  w, h;
    int16_t  left, top;   /* bearingX, bearingY in pixels */
    int32_t  advance_64;  /* 26.6 fixed-point horizontal advance */
    int32_t  ascender_64; /* 26.6 fixed-point face ascender */
    int32_t  height_64;   /* 26.6 fixed-point face line height */
} dui_font_glyph_raw_t;

bool             dui_font_be_init(void);
void             dui_font_be_shutdown(void);
dui_font_face_t* dui_font_be_open(const char* name, const char* file_path);
void             dui_font_be_close(dui_font_face_t* face);
bool             dui_font_be_rasterize(dui_font_face_t* face, uint32_t px,
                                       uint32_t codepoint, dui_font_glyph_raw_t* out);
int32_t          dui_font_be_line_height(dui_font_face_t* face, uint32_t px);

#endif /* DUI_FONT_BACKEND_H */
