/* dui_font_posix.c — Portable POSIX/Linux/BSD/macOS TrueType backend for libdui.
 *
 * Two clean modes controlled at compile time:
 *   1. DUI_FONT_USE_FREETYPE=1 : links standard FreeType2 (hinted CJK + OTF).
 *   2. Default (zero external deps) : self-contained pure-C TrueType (glyf +
 *      loca + hmtx + cmap format 4/12 + compound glyphs) 4x-supersampled
 *      scanline rasterizer. Lets static aarch64-linux-musl and new OS ports
 *      render Latin + CJK (SarasaMonoSC-Regular.ttf) with zero third-party
 *      C libraries required.
 */
#include "../dui_font_backend.h"
#include <desk_os/desk_os.h>

#include <math.h>
#include <stdlib.h>
#include <string.h>

#ifdef DUI_FONT_USE_FREETYPE

#include <ft2build.h>
#include FT_FREETYPE_H

static FT_Library g_ft_lib = NULL;

struct dui_font_face {
    FT_Face face;
};

bool dui_font_be_init(void) {
    if (g_ft_lib != NULL) return true;
    return FT_Init_FreeType(&g_ft_lib) == 0;
}

void dui_font_be_shutdown(void) {
    if (g_ft_lib != NULL) {
        FT_Done_FreeType(g_ft_lib);
        g_ft_lib = NULL;
    }
}

dui_font_face_t* dui_font_be_open(const char* name, const char* file_path) {
    (void)name;
    if (g_ft_lib == NULL || file_path == NULL) return NULL;
    FT_Face ft = NULL;
    if (FT_New_Face(g_ft_lib, file_path, 0, &ft) != 0)
        return NULL;
    dui_font_face_t* f = (dui_font_face_t*)calloc(1, sizeof(*f));
    if (f == NULL) {
        FT_Done_Face(ft);
        return NULL;
    }
    f->face = ft;
    return f;
}

void dui_font_be_close(dui_font_face_t* face) {
    if (face == NULL) return;
    if (face->face != NULL) FT_Done_Face(face->face);
    free(face);
}

bool dui_font_be_rasterize(dui_font_face_t* face, uint32_t px,
        uint32_t codepoint, dui_font_glyph_raw_t* out) {
    if (face == NULL || face->face == NULL || out == NULL) return false;
    memset(out, 0, sizeof(*out));
    FT_Face ft = face->face;
    if (FT_Set_Pixel_Sizes(ft, 0, px) != 0) return false;
    FT_UInt gid = FT_Get_Char_Index(ft, (FT_ULong)codepoint);
    if (gid == 0 && codepoint != 0) return false;
    if (FT_Load_Glyph(ft, gid, FT_LOAD_RENDER) != 0) return false;

    FT_GlyphSlot slot = ft->glyph;
    out->w = (int16_t)slot->bitmap.width;
    out->h = (int16_t)slot->bitmap.rows;
    out->left = (int16_t)slot->bitmap_left;
    out->top = (int16_t)slot->bitmap_top;
    out->advance_64 = (int32_t)slot->metrics.horiAdvance;
    out->ascender_64 = (int32_t)ft->size->metrics.ascender;
    out->height_64 = (int32_t)ft->size->metrics.height;

    if (slot->bitmap.width > 0 && slot->bitmap.rows > 0 &&
            slot->bitmap.buffer != NULL &&
            slot->bitmap.width <= 512 && slot->bitmap.rows <= 512) {
        uint32_t w = (uint32_t)slot->bitmap.width;
        uint32_t h = (uint32_t)slot->bitmap.rows;
        uint8_t* buf = (uint8_t*)malloc((size_t)w * (size_t)h);
        if (buf != NULL) {
            int32_t pitch = slot->bitmap.pitch;
            const uint8_t* src = slot->bitmap.buffer;
            if (pitch < 0) src += (size_t)(h - 1u) * (size_t)(-pitch);
            for (uint32_t y = 0; y < h; y++) {
                memcpy(buf + (size_t)y * w, src, w);
                src += pitch;
            }
            out->bitmap = buf;
        }
    }
    return true;
}

int32_t dui_font_be_line_height(dui_font_face_t* face, uint32_t px) {
    if (face == NULL || face->face == NULL) return (int32_t)px;
    if (FT_Set_Pixel_Sizes(face->face, 0, px) == 0) {
        int32_t h = (int32_t)((face->face->size->metrics.height + 32) >> 6);
        if (h > 0) return h;
    }
    return (int32_t)px;
}

#else /* Zero-dependency portable TrueType (glyf) rasterizer */

static inline uint16_t rd_u16(const uint8_t* p) {
    return (uint16_t)(((uint16_t)p[0] << 8) | (uint16_t)p[1]);
}
static inline int16_t rd_i16(const uint8_t* p) {
    return (int16_t)rd_u16(p);
}
static inline uint32_t rd_u32(const uint8_t* p) {
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) |
           ((uint32_t)p[2] << 8)  |  (uint32_t)p[3];
}

struct dui_font_face {
    uint8_t* data;
    uint32_t size;
    uint32_t off_head;
    uint32_t off_hhea;
    uint32_t off_maxp;
    uint32_t off_cmap;
    uint32_t off_loca;
    uint32_t off_glyf;
    uint32_t off_hmtx;
    uint32_t cmap_sub;
    uint16_t cmap_fmt;
    uint16_t units_per_em;
    int16_t  ascender;
    int16_t  descender;
    int16_t  line_gap;
    uint16_t num_glyphs;
    uint16_t num_hmetrics;
    int16_t  loca_fmt; /* 0 = 16-bit/2, 1 = 32-bit */
};

static uint32_t find_table(const uint8_t* data, uint32_t size, const char tag[4]) {
    if (size < 12u) return 0u;
    uint16_t ntables = rd_u16(data + 4);
    if (12u + (uint32_t)ntables * 16u > size) return 0u;
    for (uint16_t i = 0; i < ntables; i++) {
        const uint8_t* rec = data + 12u + (uint32_t)i * 16u;
        if (memcmp(rec, tag, 4u) == 0) {
            uint32_t off = rd_u32(rec + 8);
            if (off < size) return off;
        }
    }
    return 0u;
}

static uint16_t cmap_lookup(const dui_font_face_t* f, uint32_t cp) {
    if (f->cmap_sub == 0u || f->cmap_sub + 14u > f->size)
        return 0u;
    const uint8_t* sub = f->data + f->cmap_sub;
    uint32_t avail = f->size - f->cmap_sub;

    if (f->cmap_fmt == 12u && avail >= 16u) {
        uint32_t ngroups = rd_u32(sub + 12);
        if (16u + ngroups * 12u > avail) return 0u;
        uint32_t lo = 0, hi = ngroups;
        while (lo < hi) {
            uint32_t mid = lo + ((hi - lo) >> 1);
            const uint8_t* g = sub + 16u + mid * 12u;
            uint32_t s = rd_u32(g);
            uint32_t e = rd_u32(g + 4);
            if (cp < s) hi = mid;
            else if (cp > e) lo = mid + 1u;
            else return (uint16_t)(rd_u32(g + 8) + (cp - s));
        }
        return 0u;
    }

    if (f->cmap_fmt == 4u && cp <= 0xFFFFu && avail >= 16u) {
        uint16_t seg_x2 = rd_u16(sub + 6);
        uint16_t seg_cnt = seg_x2 >> 1;
        uint32_t end_off = 14u;
        uint32_t start_off = end_off + seg_x2 + 2u;
        uint32_t delta_off = start_off + seg_x2;
        uint32_t range_off = delta_off + seg_x2;
        if (range_off + seg_x2 > avail) return 0u;
        uint16_t lo = 0, hi = seg_cnt;
        while (lo < hi) {
            uint16_t mid = (uint16_t)(lo + ((hi - lo) >> 1));
            uint16_t endc = rd_u16(sub + end_off + (uint32_t)mid * 2u);
            if (cp > endc) lo = (uint16_t)(mid + 1u);
            else hi = mid;
        }
        if (lo >= seg_cnt) return 0u;
        uint16_t startc = rd_u16(sub + start_off + (uint32_t)lo * 2u);
        if (cp < startc) return 0u;
        uint16_t roff = rd_u16(sub + range_off + (uint32_t)lo * 2u);
        if (roff == 0u) {
            int16_t delta = rd_i16(sub + delta_off + (uint32_t)lo * 2u);
            return (uint16_t)((cp + (uint32_t)(int32_t)delta) & 0xFFFFu);
        }
        uint32_t idx_off = range_off + (uint32_t)lo * 2u + roff + (cp - startc) * 2u;
        if (idx_off + 2u > avail) return 0u;
        uint16_t g = rd_u16(sub + idx_off);
        if (g == 0u) return 0u;
        int16_t delta = rd_i16(sub + delta_off + (uint32_t)lo * 2u);
        return (uint16_t)((g + (uint32_t)(int32_t)delta) & 0xFFFFu);
    }
    return 0u;
}

static bool glyph_loc(const dui_font_face_t* f, uint16_t gid, uint32_t* out_off, uint32_t* out_len) {
    if (gid >= f->num_glyphs) return false;
    uint32_t a, b;
    if (f->loca_fmt == 0) {
        uint32_t pos = f->off_loca + (uint32_t)gid * 2u;
        if (pos + 4u > f->size) return false;
        a = (uint32_t)rd_u16(f->data + pos) * 2u;
        b = (uint32_t)rd_u16(f->data + pos + 2u) * 2u;
    } else {
        uint32_t pos = f->off_loca + (uint32_t)gid * 4u;
        if (pos + 8u > f->size) return false;
        a = rd_u32(f->data + pos);
        b = rd_u32(f->data + pos + 4u);
    }
    if (b < a || f->off_glyf + b > f->size) return false;
    *out_off = f->off_glyf + a;
    *out_len = b - a;
    return true;
}

static uint16_t glyph_advance(const dui_font_face_t* f, uint16_t gid) {
    if (f->num_hmetrics == 0u) return f->units_per_em / 2u;
    uint16_t idx = gid < f->num_hmetrics ? gid : (uint16_t)(f->num_hmetrics - 1u);
    uint32_t pos = f->off_hmtx + (uint32_t)idx * 4u;
    if (pos + 2u > f->size) return f->units_per_em / 2u;
    return rd_u16(f->data + pos);
}

typedef struct {
    float x0, y0, x1, y1;
    int   dir; /* +1 downward, -1 upward */
} ttf_edge_t;

typedef struct {
    ttf_edge_t* edges;
    uint32_t    count;
    uint32_t    cap;
} ttf_edge_list_t;

static void edge_push(ttf_edge_list_t* el, float x0, float y0, float x1, float y1) {
    if (y0 == y1) return;
    if (el->count >= el->cap) {
        uint32_t ncap = el->cap == 0u ? 128u : el->cap * 2u;
        ttf_edge_t* n = (ttf_edge_t*)realloc(el->edges, (size_t)ncap * sizeof(ttf_edge_t));
        if (n == NULL) return;
        el->edges = n;
        el->cap = ncap;
    }
    ttf_edge_t* e = &el->edges[el->count++];
    if (y0 < y1) {
        e->x0 = x0; e->y0 = y0; e->x1 = x1; e->y1 = y1; e->dir = 1;
    } else {
        e->x0 = x1; e->y0 = y1; e->x1 = x0; e->y1 = y0; e->dir = -1;
    }
}

static void flatten_quad(ttf_edge_list_t* el,
        float x0, float y0, float cx, float cy, float x1, float y1, int depth) {
    float mx = (x0 + 2.0f * cx + x1) * 0.25f;
    float my = (y0 + 2.0f * cy + y1) * 0.25f;
    float dx = (x0 + x1) * 0.5f - mx;
    float dy = (y0 + y1) * 0.5f - my;
    if (depth >= 5 || (dx * dx + dy * dy) <= 0.04f) {
        edge_push(el, x0, y0, x1, y1);
        return;
    }
    float x01 = (x0 + cx) * 0.5f, y01 = (y0 + cy) * 0.5f;
    float x12 = (cx + x1) * 0.5f, y12 = (cy + y1) * 0.5f;
    flatten_quad(el, x0, y0, x01, y01, mx, my, depth + 1);
    flatten_quad(el, mx, my, x12, y12, x1, y1, depth + 1);
}

typedef struct {
    float x, y;
    uint8_t on_curve;
} ttf_pt_t;

static void extract_glyph_edges(const dui_font_face_t* f, uint16_t gid,
        float scale, float tx, float ty, ttf_edge_list_t* el, int depth) {
    if (depth > 4) return;
    uint32_t off = 0, len = 0;
    if (!glyph_loc(f, gid, &off, &len) || len < 10u) return;

    const uint8_t* g = f->data + off;
    const uint8_t* end = g + len;
    int16_t ncontours = rd_i16(g);

    if (ncontours > 0) {
        if (10u + (uint32_t)ncontours * 2u + 2u > len) return;
        const uint8_t* end_pts = g + 10u;
        uint16_t last_pt = rd_u16(end_pts + ((uint32_t)ncontours - 1u) * 2u);
        uint32_t npts = (uint32_t)last_pt + 1u;
        if (npts > 4096u) return;

        uint16_t ins_len = rd_u16(end_pts + (uint32_t)ncontours * 2u);
        const uint8_t* p = end_pts + (uint32_t)ncontours * 2u + 2u + ins_len;
        if (p >= end) return;

        uint8_t* flags = (uint8_t*)malloc(npts);
        ttf_pt_t* pts = (ttf_pt_t*)calloc(npts, sizeof(ttf_pt_t));
        if (flags == NULL || pts == NULL) {
            free(flags);
            free(pts);
            return;
        }

        uint32_t i = 0;
        while (i < npts && p < end) {
            uint8_t fl = *p++;
            flags[i++] = fl;
            if ((fl & 8u) != 0 && p < end) {
                uint8_t rep = *p++;
                while (rep-- > 0 && i < npts) flags[i++] = fl;
            }
        }
        if (i < npts) { free(flags); free(pts); return; }

        int32_t cx = 0;
        for (i = 0; i < npts; i++) {
            uint8_t fl = flags[i];
            if (fl & 2u) {
                if (p >= end) break;
                int32_t dx = *p++;
                cx += (fl & 16u) ? dx : -dx;
            } else if ((fl & 16u) == 0) {
                if (p + 2 > end) break;
                cx += rd_i16(p);
                p += 2;
            }
            pts[i].x = (float)cx * scale + tx;
            pts[i].on_curve = fl & 1u;
        }
        int32_t cy = 0;
        for (i = 0; i < npts; i++) {
            uint8_t fl = flags[i];
            if (fl & 4u) {
                if (p >= end) break;
                int32_t dy = *p++;
                cy += (fl & 32u) ? dy : -dy;
            } else if ((fl & 32u) == 0) {
                if (p + 2 > end) break;
                cy += rd_i16(p);
                p += 2;
            }
            /* Flip Y to screen-down coordinates. */
            pts[i].y = -(float)cy * scale + ty;
        }

        uint32_t cstart = 0;
        for (int16_t c = 0; c < ncontours; c++) {
            uint32_t cend = rd_u16(end_pts + (uint32_t)c * 2u);
            if (cend >= npts || cend < cstart) break;
            uint32_t cnt = cend - cstart + 1u;
            if (cnt >= 2u) {
                /* Start at first on-curve point or midpoint of last..first. */
                float sx, sy;
                uint32_t idx;
                if (pts[cstart].on_curve) {
                    sx = pts[cstart].x; sy = pts[cstart].y; idx = 1u;
                } else if (pts[cend].on_curve) {
                    sx = pts[cend].x; sy = pts[cend].y; idx = 0u;
                } else {
                    sx = (pts[cend].x + pts[cstart].x) * 0.5f;
                    sy = (pts[cend].y + pts[cstart].y) * 0.5f;
                    idx = 0u;
                }
                float px = sx, py = sy;
                bool have_ctrl = false;
                float ctrlx = 0.0f, ctrly = 0.0f;

                for (uint32_t k = 0; k < cnt; k++) {
                    const ttf_pt_t* pt = &pts[cstart + ((idx + k) % cnt)];
                    if (pt->on_curve) {
                        if (have_ctrl) {
                            flatten_quad(el, px, py, ctrlx, ctrly, pt->x, pt->y, 0);
                            have_ctrl = false;
                        } else {
                            edge_push(el, px, py, pt->x, pt->y);
                        }
                        px = pt->x; py = pt->y;
                    } else {
                        if (have_ctrl) {
                            float mx = (ctrlx + pt->x) * 0.5f;
                            float my = (ctrly + pt->y) * 0.5f;
                            flatten_quad(el, px, py, ctrlx, ctrly, mx, my, 0);
                            px = mx; py = my;
                        }
                        ctrlx = pt->x; ctrly = pt->y;
                        have_ctrl = true;
                    }
                }
                if (have_ctrl) {
                    flatten_quad(el, px, py, ctrlx, ctrly, sx, sy, 0);
                } else {
                    edge_push(el, px, py, sx, sy);
                }
            }
            cstart = cend + 1u;
        }
        free(flags);
        free(pts);
    } else if (ncontours < 0) {
        /* Compound glyph: recurse over components with translation. */
        const uint8_t* p = g + 10u;
        while (p + 4 <= end) {
            uint16_t fl = rd_u16(p);
            uint16_t sub_gid = rd_u16(p + 2);
            p += 4;
            int32_t arg1 = 0, arg2 = 0;
            if (fl & 1u) {
                if (p + 4 > end) break;
                arg1 = rd_i16(p); arg2 = rd_i16(p + 2); p += 4;
            } else {
                if (p + 2 > end) break;
                arg1 = (int8_t)p[0]; arg2 = (int8_t)p[1]; p += 2;
            }
            if (fl & 8u) { if (p + 2 > end) break; p += 2; }
            else if (fl & 64u) { if (p + 4 > end) break; p += 4; }
            else if (fl & 128u) { if (p + 8 > end) break; p += 8; }

            float sub_tx = tx, sub_ty = ty;
            if (fl & 2u) { /* ARGS_ARE_XY_VALUES */
                sub_tx += (float)arg1 * scale;
                sub_ty -= (float)arg2 * scale;
            }
            extract_glyph_edges(f, sub_gid, scale, sub_tx, sub_ty, el, depth + 1);
            if ((fl & 32u) == 0u) break; /* MORE_COMPONENTS */
        }
    }
}

typedef struct {
    float x;
    int   dir;
} scan_hit_t;

static void sort_hits(scan_hit_t* h, int n) {
    for (int i = 1; i < n; i++) {
        scan_hit_t k = h[i];
        int j = i - 1;
        while (j >= 0 && h[j].x > k.x) {
            h[j + 1] = h[j];
            j--;
        }
        h[j + 1] = k;
    }
}

bool dui_font_be_init(void) {
    return true;
}

void dui_font_be_shutdown(void) {
}

dui_font_face_t* dui_font_be_open(const char* name, const char* file_path) {
    (void)name;
    if (file_path == NULL) return NULL;
    int sz = 0;
    uint8_t* data = desk_os_readfile(file_path, &sz);
    if (data == NULL || sz < 64) {
        free(data);
        return NULL;
    }
    uint32_t usz = (uint32_t)sz;
    dui_font_face_t* f = (dui_font_face_t*)calloc(1, sizeof(*f));
    if (f == NULL) {
        free(data);
        return NULL;
    }
    f->data = data;
    f->size = usz;
    f->off_head = find_table(data, usz, "head");
    f->off_hhea = find_table(data, usz, "hhea");
    f->off_maxp = find_table(data, usz, "maxp");
    f->off_cmap = find_table(data, usz, "cmap");
    f->off_loca = find_table(data, usz, "loca");
    f->off_glyf = find_table(data, usz, "glyf");
    f->off_hmtx = find_table(data, usz, "hmtx");
    if (!f->off_head || !f->off_hhea || !f->off_maxp ||
            !f->off_cmap || !f->off_loca || !f->off_glyf || !f->off_hmtx) {
        free(data);
        free(f);
        return NULL;
    }
    if (f->off_head + 54u > usz || f->off_hhea + 36u > usz || f->off_maxp + 6u > usz) {
        free(data);
        free(f);
        return NULL;
    }
    f->units_per_em = rd_u16(data + f->off_head + 18);
    f->loca_fmt     = rd_i16(data + f->off_head + 50);
    f->ascender     = rd_i16(data + f->off_hhea + 4);
    f->descender    = rd_i16(data + f->off_hhea + 6);
    f->line_gap     = rd_i16(data + f->off_hhea + 8);
    f->num_hmetrics = rd_u16(data + f->off_hhea + 34);
    f->num_glyphs   = rd_u16(data + f->off_maxp + 4);
    if (f->units_per_em == 0u || f->num_glyphs == 0u) {
        free(data);
        free(f);
        return NULL;
    }

    /* Pick best Unicode cmap subtable (prefer Format 12, then Format 4). */
    uint16_t nsub = rd_u16(data + f->off_cmap + 2);
    for (uint16_t i = 0; i < nsub; i++) {
        uint32_t rec = f->off_cmap + 4u + (uint32_t)i * 8u;
        if (rec + 8u > usz) break;
        uint16_t plat = rd_u16(data + rec);
        uint16_t enc  = rd_u16(data + rec + 2);
        uint32_t sub  = f->off_cmap + rd_u32(data + rec + 4);
        if (sub + 4u > usz) continue;
        if (!(plat == 0u || (plat == 3u && (enc == 1u || enc == 10u)))) continue;
        uint16_t fmt = rd_u16(data + sub);
        if (fmt == 12u) {
            f->cmap_sub = sub;
            f->cmap_fmt = 12u;
            break;
        }
        if (fmt == 4u && f->cmap_fmt == 0u) {
            f->cmap_sub = sub;
            f->cmap_fmt = 4u;
        }
    }
    if (f->cmap_sub == 0u) {
        free(data);
        free(f);
        return NULL;
    }
    return f;
}

void dui_font_be_close(dui_font_face_t* face) {
    if (face == NULL) return;
    free(face->data);
    free(face);
}

bool dui_font_be_rasterize(dui_font_face_t* face, uint32_t px,
        uint32_t codepoint, dui_font_glyph_raw_t* out) {
    if (face == NULL || out == NULL || px == 0u) return false;
    memset(out, 0, sizeof(*out));

    uint16_t gid = cmap_lookup(face, codepoint);
    if (gid == 0u && codepoint != 0u)
        return false;

    float scale = (float)px / (float)face->units_per_em;
    /* Match FreeType light-autohint grid-fit (`FT_PIX_ROUND_LONG`:
     * `(adv_64 + 32) & ~63`), which both EwokOS `fontd` and `nsh` layout
     * (`nsh/platform/src/text.rs`) use for horizontal advance. Keeping
     * unhinted fractional advances (e.g. 6.5px vs 7.0px at 13px Sarasa Mono)
     * causes progressive text/cursor drift in `<Terminal>` and text inputs. */
    int32_t raw_adv_64 = (int32_t)((double)glyph_advance(face, gid) * (double)px /
            (double)face->units_per_em * 64.0 + 0.5);
    out->advance_64 = (raw_adv_64 + 32) & ~63;
    out->ascender_64 = (int32_t)((float)face->ascender * scale * 64.0f + 0.5f);
    float lh = (float)(face->ascender - face->descender + face->line_gap) * scale;
    out->height_64 = (int32_t)(lh * 64.0f + 0.5f);

    ttf_edge_list_t el;
    memset(&el, 0, sizeof(el));
    extract_glyph_edges(face, gid, scale, 0.0f, 0.0f, &el, 0);
    if (el.count == 0u) {
        free(el.edges);
        return true; /* blank glyph (space) */
    }

    float minx = 1e9f, miny = 1e9f, maxx = -1e9f, maxy = -1e9f;
    for (uint32_t i = 0; i < el.count; i++) {
        const ttf_edge_t* e = &el.edges[i];
        if (e->x0 < minx) minx = e->x0;
        if (e->x1 < minx) minx = e->x1;
        if (e->x0 > maxx) maxx = e->x0;
        if (e->x1 > maxx) maxx = e->x1;
        if (e->y0 < miny) miny = e->y0;
        if (e->y1 < miny) miny = e->y1;
        if (e->y0 > maxy) maxy = e->y0;
        if (e->y1 > maxy) maxy = e->y1;
    }

    int32_t ix0 = (int32_t)floorf(minx);
    int32_t iy0 = (int32_t)floorf(miny);
    int32_t ix1 = (int32_t)ceilf(maxx);
    int32_t iy1 = (int32_t)ceilf(maxy);
    int32_t bw = ix1 - ix0;
    int32_t bh = iy1 - iy0;
    if (bw <= 0 || bh <= 0 || bw > 256 || bh > 256) {
        free(el.edges);
        return true;
    }

    uint8_t* bmp = (uint8_t*)calloc((size_t)bw * (size_t)bh, 1u);
    if (bmp == NULL) {
        free(el.edges);
        return false;
    }

    /* 4x vertical supersampling + exact analytical horizontal coverage per subrow. */
    enum { OVERSAMPLE_Y = 4 };
    scan_hit_t hits[256];
    for (int32_t y = 0; y < bh; y++) {
        uint16_t row_acc[256];
        memset(row_acc, 0, (size_t)bw * sizeof(uint16_t));
        for (int s = 0; s < OVERSAMPLE_Y; s++) {
            float sy = (float)(iy0 + y) + ((float)s + 0.5f) / (float)OVERSAMPLE_Y;
            int nh = 0;
            for (uint32_t i = 0; i < el.count && nh < 256; i++) {
                const ttf_edge_t* e = &el.edges[i];
                if (sy < e->y0 || sy >= e->y1) continue;
                float t = (sy - e->y0) / (e->y1 - e->y0);
                hits[nh].x = e->x0 + t * (e->x1 - e->x0) - (float)ix0;
                hits[nh].dir = e->dir;
                nh++;
            }
            if (nh < 2) continue;
            sort_hits(hits, nh);

            int winding = 0;
            for (int h = 0; h + 1 < nh; h++) {
                winding += hits[h].dir;
                if (winding == 0) continue;
                float xa = hits[h].x;
                float xb = hits[h + 1].x;
                if (xb <= 0.0f || xa >= (float)bw) continue;
                if (xa < 0.0f) xa = 0.0f;
                if (xb > (float)bw) xb = (float)bw;
                int32_t px0 = (int32_t)floorf(xa);
                int32_t px1 = (int32_t)floorf(xb);
                if (px0 < 0) px0 = 0;
                if (px1 >= bw) px1 = bw - 1;
                if (px0 == px1) {
                    float cov = xb - xa;
                    row_acc[px0] = (uint16_t)(row_acc[px0] + (uint16_t)(cov * 255.0f + 0.5f));
                } else {
                    float c0 = (float)(px0 + 1) - xa;
                    row_acc[px0] = (uint16_t)(row_acc[px0] + (uint16_t)(c0 * 255.0f + 0.5f));
                    for (int32_t x = px0 + 1; x < px1; x++)
                        row_acc[x] = (uint16_t)(row_acc[x] + 255u);
                    float c1 = xb - (float)px1;
                    row_acc[px1] = (uint16_t)(row_acc[px1] + (uint16_t)(c1 * 255.0f + 0.5f));
                }
            }
        }
        uint8_t* dst = bmp + (size_t)y * (size_t)bw;
        for (int32_t x = 0; x < bw; x++) {
            uint32_t v = (row_acc[x] + (OVERSAMPLE_Y / 2u)) / OVERSAMPLE_Y;
            dst[x] = (uint8_t)(v > 255u ? 255u : v);
        }
    }

    free(el.edges);
    out->bitmap = bmp;
    out->w = (int16_t)bw;
    out->h = (int16_t)bh;
    out->left = (int16_t)ix0;
    out->top = (int16_t)(-iy0);
    return true;
}

int32_t dui_font_be_line_height(dui_font_face_t* face, uint32_t px) {
    if (face == NULL || face->units_per_em == 0u) return (int32_t)px;
    float scale = (float)px / (float)face->units_per_em;
    int32_t h = (int32_t)((float)(face->ascender - face->descender + face->line_gap) * scale + 0.5f);
    return h > 0 ? h : (int32_t)px;
}

#endif /* DUI_FONT_USE_FREETYPE */
