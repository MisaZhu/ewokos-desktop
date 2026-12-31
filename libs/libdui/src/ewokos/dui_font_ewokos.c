/* dui_font_ewokos.c — EwokOS fontd + libfont backend for libdui. */
#include "../dui_font_backend.h"

#include <stdlib.h>
#include <string.h>

#include <font/font.h>
#include <graph/graph.h>

struct dui_font_face {
    font_t* ft;
};

static uint8_t* copy_ft_bitmap(const FT_Bitmap* bmp) {
    if (bmp == NULL || bmp->buffer == NULL || bmp->width == 0 || bmp->rows == 0)
        return NULL;
    uint32_t w = (uint32_t)bmp->width;
    uint32_t h = (uint32_t)bmp->rows;
    if (w > 512u || h > 512u)
        return NULL;
    uint8_t* out = (uint8_t*)malloc((size_t)w * (size_t)h);
    if (out == NULL)
        return NULL;
    int32_t pitch = bmp->pitch;
    uint32_t abs_pitch = (uint32_t)(pitch < 0 ? -pitch : pitch);
    const uint8_t* src = bmp->buffer;
    if (pitch < 0)
        src += (size_t)(h - 1u) * abs_pitch;

    if (bmp->pixel_mode == FT_PIXEL_MODE_MONO) {
        for (uint32_t y = 0; y < h; y++) {
            uint8_t* dst = out + (size_t)y * w;
            for (uint32_t x = 0; x < w; x++) {
                uint8_t byte = src[x >> 3];
                dst[x] = (byte & (0x80u >> (x & 7u))) ? 255u : 0u;
            }
            src += pitch;
        }
    } else {
        for (uint32_t y = 0; y < h; y++) {
            memcpy(out + (size_t)y * w, src, w);
            src += pitch;
        }
    }
    return out;
}

bool dui_font_be_init(void) {
    return font_init() == 0;
}

void dui_font_be_shutdown(void) {
    /* EwokOS fontd client is process-lifetime. */
}

dui_font_face_t* dui_font_be_open(const char* name, const char* file_path) {
    if (name == NULL || file_path == NULL) return NULL;
    if (font_load(name, file_path) < 0)
        return NULL;
    font_t* ft = font_new(name, false);
    if (ft == NULL)
        return NULL;
    dui_font_face_t* face = (dui_font_face_t*)calloc(1, sizeof(*face));
    if (face == NULL) {
        font_free(ft);
        return NULL;
    }
    face->ft = ft;
    return face;
}

void dui_font_be_close(dui_font_face_t* face) {
    if (face == NULL) return;
    if (face->ft != NULL)
        font_free(face->ft);
    free(face);
}

bool dui_font_be_rasterize(dui_font_face_t* face, uint32_t px,
        uint32_t codepoint, dui_font_glyph_raw_t* out) {
    if (face == NULL || face->ft == NULL || out == NULL)
        return false;
    memset(out, 0, sizeof(*out));

    FT_GlyphSlotRec scratch;
    memset(&scratch, 0, sizeof(scratch));
    int rc = font_get_glyph_info(face->ft, px, codepoint, &scratch);
    if (rc == 0) {
        out->w = (int16_t)scratch.bitmap.width;
        out->h = (int16_t)scratch.bitmap.rows;
        out->left = (int16_t)scratch.bitmap_left;
        out->top = (int16_t)scratch.bitmap_top;
        out->advance_64 = (int32_t)scratch.metrics.horiAdvance;
        face_info_t* fi_info = (face_info_t*)scratch.other;
        if (fi_info != NULL) {
            out->ascender_64 = (int32_t)fi_info->ascender;
            out->height_64 = (int32_t)fi_info->height;
        }
        if (scratch.bitmap.width > 0 && scratch.bitmap.rows > 0 &&
                scratch.bitmap.buffer != NULL) {
            out->bitmap = copy_ft_bitmap(&scratch.bitmap);
        }
    }
    if (scratch.bitmap.buffer != NULL)
        free(scratch.bitmap.buffer);
    if (scratch.other != NULL)
        free(scratch.other);
    return rc == 0;
}

int32_t dui_font_be_line_height(dui_font_face_t* face, uint32_t px) {
    if (face == NULL || face->ft == NULL) return (int32_t)px;
    int h = font_get_height(face->ft, px);
    return h > 0 ? (int32_t)h : (int32_t)px;
}
