/* libdui/font — OS-agnostic manifest-driven font registry, glyph cache, and
 * gamma-correct linear-light text blitter.
 *
 * Rasterization is delegated to the active OS backend (`dui_font_backend.h`):
 *   - EwokOS : src/ewokos/dui_font_ewokos.c (fontd + libfont)
 *   - POSIX  : src/posix/dui_font_posix.c   (FreeType2 or built-in TTF)
 *
 * Manifest parsing uses a tiny zero-dependency JSON scanner so libdui has zero
 * external parser dependencies on any OS.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdbool.h>
#include <math.h>

#include <desk_os/desk_os.h>
#include "dui/font.h"
#include "dui_font_backend.h"

#define FAM_MAX          DUI_FONT_MAX_FAMILIES
#define FALLBACK_MAX     4
#define DUI_NAME_MAX     40
#define DUI_FILE_MAX     128
#define GLYPH_SLOTS      2048u /* power of two */
#define GLYPH_MAX_COUNT  1536u
#define LIN_LUT_BITS     12
#define LIN_LUT_SIZE     (1u << LIN_LUT_BITS)

typedef struct {
    char name[DUI_NAME_MAX];
    char file[DUI_FILE_MAX];
    char fallback_name[FALLBACK_MAX][DUI_NAME_MAX];
    int32_t nfallback;
    int32_t fallback[FALLBACK_MAX];
    dui_font_face_t* face;
    int8_t state; /* 0 = untried, 1 = loaded, -1 = failed */
} family_t;

struct dui_font {
    int32_t index;
};

typedef struct {
    uint64_t key;         /* ((fi+1) << 40) | ((px & 0xFF) << 32) | cp; 0 = empty */
    uint8_t* buf;         /* tightly packed w * h 8-bit coverage (NULL if blank) */
    int16_t  w, h;
    int16_t  left, top;
    int32_t  advance_64;  /* 26.6 fixed-point horizontal advance */
    int32_t  ascender_64; /* 26.6 fixed-point face ascender */
    int32_t  height_64;   /* 26.6 fixed-point face height */
    uint8_t  has_ink;
} glyph_entry_t;

static struct {
    bool configured;
    bool backend_ok;
    bool luts_ready;
    int32_t nfam;
    family_t fam[FAM_MAX];
    int32_t role_family[DUI_FONT_ROLE_MAX];
    struct dui_font handle[FAM_MAX];
    uint32_t glyph_count;
    glyph_entry_t glyphs[GLYPH_SLOTS];
    uint16_t srgb_to_lin[256];      /* sRGB [0..255] -> linear [0..65535] */
    uint8_t  lin_to_srgb[LIN_LUT_SIZE]; /* linear [0..4095] -> sRGB [0..255] */
    uint8_t  cov_light[256];        /* stem curve for light-on-dark text */
    uint8_t  cov_dark[256];         /* stem darkening LUT for dark-on-light text */
} g_font;

static const char* k_role_names[DUI_FONT_ROLE_MAX] = {
    "default", "ui", "mono", "title"
};

/* ---- gamma / contrast LUTs ----------------------------------------------- */

static void luts_init(void) {
    if (g_font.luts_ready)
        return;
    const double text_gamma = 1.8;
    for (uint32_t i = 0; i < 256u; i++) {
        double x = (double)i / 255.0;
        double lin = pow(x, text_gamma);
        int32_t v = (int32_t)(lin * 65535.0 + 0.5);
        if (v < 0) v = 0;
        if (v > 65535) v = 65535;
        g_font.srgb_to_lin[i] = (uint16_t)v;

        double bl = i == 0u ? 0.0 : pow(x, 0.94);
        int32_t blv = (int32_t)(bl * 255.0 + 0.5);
        if (blv < 0) blv = 0;
        if (blv > 255) blv = 255;
        g_font.cov_light[i] = (uint8_t)blv;

        double bd = i == 0u ? 0.0 : pow(x, 0.86);
        int32_t bdv = (int32_t)(bd * 255.0 + 0.5);
        if (bdv < 0) bdv = 0;
        if (bdv > 255) bdv = 255;
        g_font.cov_dark[i] = (uint8_t)bdv;
    }
    for (uint32_t i = 0; i < LIN_LUT_SIZE; i++) {
        double x = (double)i / (double)(LIN_LUT_SIZE - 1u);
        double sr = pow(x, 1.0 / text_gamma);
        int32_t v = (int32_t)(sr * 255.0 + 0.5);
        if (v < 0) v = 0;
        if (v > 255) v = 255;
        g_font.lin_to_srgb[i] = (uint8_t)v;
    }
    g_font.luts_ready = true;
}

static inline uint8_t lin16_to_srgb8(uint32_t lin) {
    if (lin >= 65535u) return 255u;
    uint32_t idx = (lin + 8u) >> (16 - LIN_LUT_BITS);
    if (idx >= LIN_LUT_SIZE) idx = LIN_LUT_SIZE - 1u;
    return g_font.lin_to_srgb[idx];
}

/* ---- manifest (zero-dependency JSON scanner) ----------------------------- */

static void family_defaults(void) {
    g_font.nfam = 0;

    family_t* f = &g_font.fam[g_font.nfam++];
    snprintf(f->name, DUI_NAME_MAX, "sarasa-mono-sc");
    snprintf(f->file, DUI_FILE_MAX, "/usr/system/fonts/SarasaMonoSC-Regular.ttf");
    snprintf(f->fallback_name[0], DUI_NAME_MAX, "system-cn");
    snprintf(f->fallback_name[1], DUI_NAME_MAX, "Hack-Regular");
    snprintf(f->fallback_name[2], DUI_NAME_MAX, "system");
    f->nfallback = 3;

    f = &g_font.fam[g_font.nfam++];
    snprintf(f->name, DUI_NAME_MAX, "system-cn");
    snprintf(f->file, DUI_FILE_MAX, "/usr/system/fonts/system-cn.ttf");

    f = &g_font.fam[g_font.nfam++];
    snprintf(f->name, DUI_NAME_MAX, "Hack-Regular");
    snprintf(f->file, DUI_FILE_MAX, "/usr/system/fonts/Hack-Regular.ttf");

    f = &g_font.fam[g_font.nfam++];
    snprintf(f->name, DUI_NAME_MAX, "system");
    snprintf(f->file, DUI_FILE_MAX, "/usr/system/fonts/system.ttf");

    for (int i = 0; i < DUI_FONT_ROLE_MAX; i++)
        g_font.role_family[i] = 0;
}

static int32_t family_find(const char* name) {
    if (name == NULL)
        return -1;
    for (int32_t i = 0; i < g_font.nfam; i++) {
        if (strcmp(g_font.fam[i].name, name) == 0)
            return i;
    }
    return -1;
}

static int32_t role_find(const char* name) {
    for (int32_t i = 0; i < DUI_FONT_ROLE_MAX; i++) {
        if (strcmp(k_role_names[i], name) == 0)
            return i;
    }
    return -1;
}

static const char* j_ws(const char* p) {
    while (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r') p++;
    return p;
}

static const char* j_str(const char* p, char* dst, size_t cap) {
    p = j_ws(p);
    if (*p != '"') return NULL;
    p++;
    size_t n = 0;
    while (*p != '\0' && *p != '"') {
        if (*p == '\\' && p[1] != '\0') p++;
        if (dst != NULL && cap > 1u && n + 1u < cap)
            dst[n++] = *p;
        p++;
    }
    if (dst != NULL && cap > 0u) dst[n] = '\0';
    return (*p == '"') ? (p + 1) : NULL;
}

static const char* j_skip_val(const char* p) {
    p = j_ws(p);
    if (*p == '"') return j_str(p, NULL, 0);
    if (*p == '{' || *p == '[') {
        char open = *p++, close = (open == '{') ? '}' : ']';
        int depth = 1;
        while (*p != '\0' && depth > 0) {
            if (*p == '"') {
                p = j_str(p, NULL, 0);
                if (p == NULL) return NULL;
            } else {
                if (*p == open) depth++;
                else if (*p == close) depth--;
                p++;
            }
        }
        return p;
    }
    while (*p != '\0' && *p != ',' && *p != '}' && *p != ']' &&
           *p != ' ' && *p != '\t' && *p != '\n' && *p != '\r') p++;
    return p;
}

static bool parse_manifest(const char* path) {
    int sz = 0;
    char* buf = (char*)desk_os_readfile(path, &sz);
    if (buf == NULL || sz <= 0) {
        free(buf);
        return false;
    }

    char def_name[DUI_NAME_MAX] = {0};
    char role_names[DUI_FONT_ROLE_MAX][DUI_NAME_MAX];
    memset(role_names, 0, sizeof(role_names));

    const char* p = j_ws(buf);
    if (*p != '{') {
        free(buf);
        return false;
    }
    p++;
    while (*p != '\0') {
        p = j_ws(p);
        if (*p == '}') break;
        if (*p == ',') { p++; continue; }
        char key[32];
        p = j_str(p, key, sizeof(key));
        if (p == NULL) break;
        p = j_ws(p);
        if (*p != ':') break;
        p = j_ws(p + 1);

        if (strcmp(key, "default") == 0 && *p == '"') {
            p = j_str(p, def_name, sizeof(def_name));
            if (p == NULL) break;
        } else if (strcmp(key, "roles") == 0 && *p == '{') {
            p++;
            while (*p != '\0') {
                p = j_ws(p);
                if (*p == '}') { p++; break; }
                if (*p == ',') { p++; continue; }
                char rk[24], rv[DUI_NAME_MAX];
                p = j_str(p, rk, sizeof(rk));
                if (p == NULL) break;
                p = j_ws(p);
                if (*p != ':') break;
                p = j_str(p + 1, rv, sizeof(rv));
                if (p == NULL) break;
                int32_t ri = role_find(rk);
                if (ri >= 0) snprintf(role_names[ri], DUI_NAME_MAX, "%s", rv);
            }
        } else if (strcmp(key, "families") == 0 && *p == '[') {
            p++;
            while (*p != '\0') {
                p = j_ws(p);
                if (*p == ']') { p++; break; }
                if (*p == ',') { p++; continue; }
                if (*p != '{') { p = j_skip_val(p); if (p == NULL) break; continue; }
                p++;
                family_t tmp;
                memset(&tmp, 0, sizeof(tmp));
                while (*p != '\0') {
                    p = j_ws(p);
                    if (*p == '}') { p++; break; }
                    if (*p == ',') { p++; continue; }
                    char fk[24];
                    p = j_str(p, fk, sizeof(fk));
                    if (p == NULL) break;
                    p = j_ws(p);
                    if (*p != ':') break;
                    p = j_ws(p + 1);
                    if (strcmp(fk, "name") == 0 && *p == '"') {
                        p = j_str(p, tmp.name, sizeof(tmp.name));
                    } else if (strcmp(fk, "file") == 0 && *p == '"') {
                        p = j_str(p, tmp.file, sizeof(tmp.file));
                    } else if (strcmp(fk, "fallback") == 0 && *p == '[') {
                        p++;
                        while (*p != '\0') {
                            p = j_ws(p);
                            if (*p == ']') { p++; break; }
                            if (*p == ',') { p++; continue; }
                            char fb[DUI_NAME_MAX];
                            p = j_str(p, fb, sizeof(fb));
                            if (p == NULL) break;
                            if (tmp.nfallback < FALLBACK_MAX && fb[0] != '\0')
                                snprintf(tmp.fallback_name[tmp.nfallback++], DUI_NAME_MAX, "%s", fb);
                        }
                    } else {
                        p = j_skip_val(p);
                    }
                    if (p == NULL) break;
                }
                if (tmp.name[0] != '\0' && tmp.file[0] != '\0' && g_font.nfam < FAM_MAX)
                    g_font.fam[g_font.nfam++] = tmp;
            }
        } else {
            p = j_skip_val(p);
            if (p == NULL) break;
        }
    }
    free(buf);

    if (g_font.nfam == 0)
        return false;

    int32_t def_fi = (def_name[0] != '\0') ? family_find(def_name) : -1;
    if (def_fi < 0) def_fi = 0;
    for (int i = 0; i < DUI_FONT_ROLE_MAX; i++) {
        int32_t fi = (role_names[i][0] != '\0') ? family_find(role_names[i]) : -1;
        g_font.role_family[i] = (fi >= 0) ? fi : def_fi;
    }
    return true;
}

static void resolve_fallbacks(void) {
    for (int32_t i = 0; i < g_font.nfam; i++) {
        family_t* f = &g_font.fam[i];
        f->nfallback = f->nfallback < FALLBACK_MAX ? f->nfallback : FALLBACK_MAX;
        int32_t kept = 0;
        for (int32_t k = 0; k < f->nfallback; k++) {
            int32_t fi = family_find(f->fallback_name[k]);
            if (fi >= 0 && fi != i)
                f->fallback[kept++] = fi;
        }
        f->nfallback = kept;
    }
}

/* ---- glyph cache --------------------------------------------------------- */

static void glyph_cache_clear(void) {
    for (uint32_t i = 0; i < GLYPH_SLOTS; i++) {
        if (g_font.glyphs[i].buf != NULL) {
            free(g_font.glyphs[i].buf);
            g_font.glyphs[i].buf = NULL;
        }
        g_font.glyphs[i].key = 0;
    }
    g_font.glyph_count = 0;
}

static inline uint64_t glyph_make_key(int32_t fi, int32_t px, uint32_t cp) {
    return ((uint64_t)(uint32_t)(fi + 1) << 40) |
           ((uint64_t)(uint32_t)(px & 0xFF) << 32) |
           (uint64_t)cp;
}

static inline uint32_t glyph_hash(uint64_t key) {
    key ^= key >> 30;
    key *= 0xbf58476d1ce4e5b9ULL;
    key ^= key >> 27;
    key *= 0x94d049bb133111ebULL;
    key ^= key >> 31;
    return (uint32_t)key & (GLYPH_SLOTS - 1u);
}

static bool family_ensure(family_t* f) {
    if (f == NULL)
        return false;
    if (f->state == 1 && f->face != NULL)
        return true;
    if (f->state == -1)
        return false;
    if (!g_font.backend_ok) {
        f->state = -1;
        return false;
    }
    f->face = dui_font_be_open(f->name, f->file);
    if (f->face == NULL) {
        f->state = -1;
        return false;
    }
    f->state = 1;
    return true;
}

static const glyph_entry_t* glyph_get(int32_t fi, int32_t px, uint32_t cp) {
    if (fi < 0 || fi >= g_font.nfam)
        return NULL;
    uint64_t key = glyph_make_key(fi, px, cp);
    uint32_t idx = glyph_hash(key);
    for (uint32_t n = 0; n < GLYPH_SLOTS; n++) {
        glyph_entry_t* e = &g_font.glyphs[idx];
        if (e->key == key)
            return e;
        if (e->key == 0)
            break;
        idx = (idx + 1u) & (GLYPH_SLOTS - 1u);
    }

    family_t* fam = &g_font.fam[fi];
    if (!family_ensure(fam))
        return NULL;

    if (g_font.glyph_count >= GLYPH_MAX_COUNT)
        glyph_cache_clear();

    dui_font_glyph_raw_t raw;
    bool ok = dui_font_be_rasterize(fam->face, (uint32_t)px, cp, &raw);

    uint32_t slot = glyph_hash(key);
    while (g_font.glyphs[slot].key != 0)
        slot = (slot + 1u) & (GLYPH_SLOTS - 1u);

    glyph_entry_t* e = &g_font.glyphs[slot];
    memset(e, 0, sizeof(*e));
    e->key = key;
    if (ok) {
        e->w = raw.w;
        e->h = raw.h;
        e->left = raw.left;
        e->top = raw.top;
        e->advance_64 = raw.advance_64 > 0 ? raw.advance_64 : ((px * 64) / 2);
        e->ascender_64 = raw.ascender_64 > 0 ? raw.ascender_64 : (px * 64);
        e->height_64 = raw.height_64 > 0 ? raw.height_64 : ((px * 4 / 3) * 64);
        e->buf = raw.bitmap;
        e->has_ink = (raw.bitmap != NULL && raw.w > 0 && raw.h > 0) ? 1u : 0u;
    } else {
        e->advance_64 = (px * 64) / 2;
        e->ascender_64 = px * 64;
        e->height_64 = (px * 4 / 3) * 64;
    }

    g_font.glyph_count++;
    return e;
}

static bool is_blank_cp(uint32_t cp) {
    return cp == ' ' || cp == '\t' || cp == '\n' || cp == '\r' || cp == 0x3000;
}

static const glyph_entry_t* glyph_pick(int32_t primary, int32_t px, uint32_t cp,
        bool* out_covered) {
    const glyph_entry_t* g = glyph_get(primary, px, cp);
    if (is_blank_cp(cp)) {
        if (out_covered != NULL) *out_covered = true;
        return g;
    }
    if (g != NULL && g->has_ink) {
        if (out_covered != NULL) *out_covered = true;
        return g;
    }
    family_t* f = &g_font.fam[primary];
    for (int32_t k = 0; k < f->nfallback; k++) {
        const glyph_entry_t* fg = glyph_get(f->fallback[k], px, cp);
        if (fg != NULL && fg->has_ink) {
            if (out_covered != NULL) *out_covered = true;
            return fg;
        }
    }
    if (out_covered != NULL) *out_covered = false;
    return g;
}

/* ---- lifecycle ----------------------------------------------------------- */

bool dui_font_init_config(const char* path) {
    if (g_font.configured)
        return g_font.backend_ok;
    memset(&g_font, 0, sizeof(g_font));
    luts_init();
    family_defaults();
    if (path != NULL && path[0] != 0) {
        struct {
            int32_t nfam;
            family_t fam[FAM_MAX];
            int32_t role_family[DUI_FONT_ROLE_MAX];
        } backup;
        backup.nfam = g_font.nfam;
        memcpy(backup.fam, g_font.fam, sizeof(g_font.fam));
        memcpy(backup.role_family, g_font.role_family, sizeof(g_font.role_family));
        g_font.nfam = 0;
        for (int i = 0; i < DUI_FONT_ROLE_MAX; i++)
            g_font.role_family[i] = 0;
        if (!parse_manifest(path)) {
            memcpy(g_font.fam, backup.fam, sizeof(g_font.fam));
            memcpy(g_font.role_family, backup.role_family, sizeof(g_font.role_family));
            g_font.nfam = backup.nfam;
        }
    }
    resolve_fallbacks();
    for (int32_t i = 0; i < g_font.nfam; i++)
        g_font.handle[i].index = i;
    g_font.backend_ok = dui_font_be_init();
    g_font.configured = true;
    return g_font.backend_ok;
}

bool dui_font_init(void) {
    return dui_font_init_config(DUI_FONT_CONFIG_PATH);
}

void dui_font_shutdown(void) {
    glyph_cache_clear();
    for (int32_t i = 0; i < g_font.nfam; i++) {
        family_t* f = &g_font.fam[i];
        if (f->face != NULL) {
            dui_font_be_close(f->face);
            f->face = NULL;
        }
    }
    dui_font_be_shutdown();
    g_font.configured = false;
    g_font.backend_ok = false;
}

bool dui_font_ready(void) {
    return g_font.configured && g_font.backend_ok;
}

/* ---- UTF-8 --------------------------------------------------------------- */

static uint32_t utf8_next(const unsigned char** pp) {
    const unsigned char* p = *pp;
    uint32_t c = *p++;
    if (c == 0) {
        *pp = p - 1;
        return 0;
    }
    if (c < 0x80) {
        *pp = p;
        return c;
    }
    int extra = 0;
    if ((c & 0xE0) == 0xC0) { c &= 0x1F; extra = 1; }
    else if ((c & 0xF0) == 0xE0) { c &= 0x0F; extra = 2; }
    else if ((c & 0xF8) == 0xF0) { c &= 0x07; extra = 3; }
    else { *pp = p; return 0xFFFD; }
    for (int i = 0; i < extra; i++) {
        if ((p[0] & 0xC0) != 0x80) {
            *pp = p;
            return 0xFFFD;
        }
        c = (c << 6) | (uint32_t)(p[0] & 0x3F);
        p++;
    }
    *pp = p;
    return c;
}

/* ---- public accessors ---------------------------------------------------- */

dui_font_t* dui_font_role(dui_font_role_t role) {
    if (!g_font.configured || role < 0 || role >= DUI_FONT_ROLE_MAX)
        return NULL;
    int32_t fi = g_font.role_family[role];
    if (fi < 0 || fi >= g_font.nfam)
        return NULL;
    if (!family_ensure(&g_font.fam[fi]))
        return NULL;
    return &g_font.handle[fi];
}

dui_font_t* dui_font_family(const char* name) {
    if (!g_font.configured)
        return NULL;
    int32_t fi = family_find(name);
    if (fi < 0 || !family_ensure(&g_font.fam[fi]))
        return NULL;
    return &g_font.handle[fi];
}

const char* dui_font_name(dui_font_t* f) {
    if (f == NULL || f->index < 0 || f->index >= g_font.nfam)
        return "";
    return g_font.fam[f->index].name;
}

static int32_t clamp_px(int32_t px) {
    if (px < DUI_FONT_MIN_PX)
        return DUI_FONT_MIN_PX;
    return px;
}

static int32_t clamp_raw_px(int32_t px) {
    if (px < 8) return 8;
    if (px > 128) return 128;
    return px;
}

static int32_t family_line_height(int32_t fi, int32_t px) {
    const glyph_entry_t* g = glyph_get(fi, px, 'M');
    if (g != NULL && g->height_64 > 0)
        return (g->height_64 + 32) >> 6;
    if (fi >= 0 && fi < g_font.nfam && family_ensure(&g_font.fam[fi])) {
        int32_t h = dui_font_be_line_height(g_font.fam[fi].face, (uint32_t)px);
        if (h > 0) return h;
    }
    return px;
}

static int32_t family_ascender(int32_t fi, int32_t px) {
    const glyph_entry_t* g = glyph_get(fi, px, 'M');
    if (g != NULL && g->ascender_64 > 0)
        return (g->ascender_64 + 32) >> 6;
    return px;
}

int32_t dui_font_height(dui_font_t* f, int32_t px) {
    px = clamp_px(px);
    if (f == NULL || f->index < 0 || f->index >= g_font.nfam)
        return px;
    return family_line_height(f->index, px);
}

/* ---- bitmap fallback ----------------------------------------------------- */

static int32_t bitmap_scale(int32_t px) {
    int32_t s = px / 16;
    if (s < 1) s = 1;
    if (s > 4) s = 4;
    return s;
}

static int32_t bitmap_width(const char* text, int32_t px) {
    if (text == NULL)
        return 0;
    return (int32_t)strlen(text) * 8 * bitmap_scale(px);
}

static void draw_bitmap(gfx_t* g, int32_t x, int32_t y, const char* text,
        int32_t px, uint32_t color) {
    if (g == NULL || text == NULL)
        return;
    gfx_text(g, x, y, text, color, bitmap_scale(px));
}

/* ---- crisp gamma-correct blitter ---------------------------------------- */

static void glyph_blit_crisp(gfx_t* g, int32_t dx, int32_t dy,
        const glyph_entry_t* gl, uint32_t color, bool bold,
        int32_t cx0, int32_t cy0, int32_t cx1, int32_t cy1) {
    if (g == NULL || g->px == NULL || gl == NULL || gl->buf == NULL ||
            gl->w <= 0 || gl->h <= 0)
        return;

    int32_t bw = gl->w;
    int32_t bh = gl->h;
    int32_t draw_w = bold ? bw + 1 : bw;

    int32_t sx0 = dx < cx0 ? cx0 - dx : 0;
    int32_t sy0 = dy < cy0 ? cy0 - dy : 0;
    int32_t sx1 = (dx + draw_w > cx1) ? cx1 - dx : draw_w;
    int32_t sy1 = (dy + bh > cy1) ? cy1 - dy : bh;
    if (sx0 >= sx1 || sy0 >= sy1)
        return;

    uint32_t ca = (color >> 24) & 0xFFu;
    if (ca == 0u)
        return;
    uint32_t cr = (color >> 16) & 0xFFu;
    uint32_t cg = (color >> 8) & 0xFFu;
    uint32_t cb = color & 0xFFu;
    uint32_t fg_luma = (cr * 77u + cg * 150u + cb * 29u) >> 8;
    uint32_t fr_lin = g_font.srgb_to_lin[cr];
    uint32_t fg_lin = g_font.srgb_to_lin[cg];
    uint32_t fb_lin = g_font.srgb_to_lin[cb];
    uint32_t solid = 0xFF000000u | (cr << 16) | (cg << 8) | cb;
    uint32_t rgb = (cr << 16) | (cg << 8) | cb;
    bool have_prev_opaque = false;
    uint32_t prev_dst = 0u;
    uint32_t prev_dr_lin = 0u, prev_dg_lin = 0u, prev_db_lin = 0u;
    const uint8_t* prev_cov_lut = g_font.cov_dark;

    for (int32_t j = sy0; j < sy1; j++) {
        const uint8_t* srow = gl->buf + (size_t)j * (size_t)bw;
        uint32_t* drow = g->px + (size_t)(dy + j) * (size_t)g->stride_px;
        for (int32_t i = sx0; i < sx1; i++) {
            uint32_t cov;
            if (!bold) {
                cov = srow[i];
            } else {
                uint32_t c0 = i < bw ? srow[i] : 0u;
                uint32_t cl = i > 0 ? srow[i - 1] : 0u;
                uint32_t cr_s = (i + 1 < bw) ? srow[i + 1] : 0u;
                uint32_t extra = (cl * 84u + cr_s * 36u) >> 8;
                if (extra > 255u) extra = 255u;
                cov = c0 + (((255u - c0) * extra + 127u) >> 8);
                if (cov > 255u) cov = 255u;
            }
            if (cov == 0u)
                continue;

            uint32_t dst = drow[dx + i];
            uint32_t da = dst >> 24;

            if (da == 255u) {
                if (!have_prev_opaque || dst != prev_dst) {
                    uint32_t dr = (dst >> 16) & 0xFFu;
                    uint32_t dg = (dst >> 8) & 0xFFu;
                    uint32_t db = dst & 0xFFu;
                    uint32_t bg_luma = (dr * 77u + dg * 150u + db * 29u) >> 8;
                    prev_dst = dst;
                    prev_dr_lin = g_font.srgb_to_lin[dr];
                    prev_dg_lin = g_font.srgb_to_lin[dg];
                    prev_db_lin = g_font.srgb_to_lin[db];
                    prev_cov_lut = (fg_luma > bg_luma) ? g_font.cov_light : g_font.cov_dark;
                    have_prev_opaque = true;
                }
                uint32_t eff = prev_cov_lut[cov];
                uint32_t a;
                if (ca == 255u) {
                    a = eff;
                } else {
                    uint32_t t = ca * eff + 128u;
                    a = (t + (t >> 8)) >> 8;
                }
                if (a == 0u)
                    continue;
                if (a == 255u) {
                    drow[dx + i] = solid;
                    continue;
                }
                uint32_t inv = 255u - a;
                uint32_t lr = fr_lin * a + prev_dr_lin * inv + 128u;
                uint32_t lg = fg_lin * a + prev_dg_lin * inv + 128u;
                uint32_t lb = fb_lin * a + prev_db_lin * inv + 128u;
                lr = (lr + (lr >> 8)) >> 8;
                lg = (lg + (lg >> 8)) >> 8;
                lb = (lb + (lb >> 8)) >> 8;
                drow[dx + i] = 0xFF000000u |
                        ((uint32_t)lin16_to_srgb8(lr) << 16) |
                        ((uint32_t)lin16_to_srgb8(lg) << 8) |
                        (uint32_t)lin16_to_srgb8(lb);
                continue;
            }

            if (da == 0u) {
                uint32_t eff = fg_luma >= 128u ? g_font.cov_light[cov] : g_font.cov_dark[cov];
                uint32_t a;
                if (ca == 255u) {
                    a = eff;
                } else {
                    uint32_t t = ca * eff + 128u;
                    a = (t + (t >> 8)) >> 8;
                }
                if (a > 0u)
                    drow[dx + i] = (a << 24) | rgb;
                continue;
            }

            uint32_t dr = (dst >> 16) & 0xFFu;
            uint32_t dg = (dst >> 8) & 0xFFu;
            uint32_t db = dst & 0xFFu;
            uint32_t bg_luma = (dr * 77u + dg * 150u + db * 29u) >> 8;
            uint32_t eff = fg_luma > bg_luma ? g_font.cov_light[cov] : g_font.cov_dark[cov];
            uint32_t a;
            if (ca == 255u) {
                a = eff;
            } else {
                uint32_t t = ca * eff + 128u;
                a = (t + (t >> 8)) >> 8;
            }
            if (a == 0u)
                continue;
            if (a == 255u) {
                drow[dx + i] = solid;
                continue;
            }

            uint32_t inv = 255u - a;
            uint32_t dw_t = da * inv + 128u;
            uint32_t dw = (dw_t + (dw_t >> 8)) >> 8;
            uint32_t out_a = a + dw;
            if (out_a == 0u) {
                drow[dx + i] = 0u;
                continue;
            }
            if (out_a > 255u) out_a = 255u;
            uint32_t lr = (fr_lin * a + (uint32_t)g_font.srgb_to_lin[dr] * dw + (out_a >> 1)) / out_a;
            uint32_t lg = (fg_lin * a + (uint32_t)g_font.srgb_to_lin[dg] * dw + (out_a >> 1)) / out_a;
            uint32_t lb = (fb_lin * a + (uint32_t)g_font.srgb_to_lin[db] * dw + (out_a >> 1)) / out_a;
            drow[dx + i] = (out_a << 24) |
                    ((uint32_t)lin16_to_srgb8(lr) << 16) |
                    ((uint32_t)lin16_to_srgb8(lg) << 8) |
                    (uint32_t)lin16_to_srgb8(lb);
        }
    }
}

/* ---- measuring / drawing ------------------------------------------------- */

static int32_t chain_width(int32_t primary, const char* text, int32_t px) {
    if (text == NULL)
        return 0;
    const unsigned char* p = (const unsigned char*)text;
    int32_t pen_64 = 0;
    while (*p != 0) {
        uint32_t cp = utf8_next(&p);
        if (cp == 0)
            break;
        bool covered = false;
        const glyph_entry_t* gl = glyph_pick(primary, px, cp, &covered);
        if (gl != NULL)
            pen_64 += gl->advance_64;
        else
            pen_64 += (px * 64) / 2;
    }
    return (pen_64 + 32) >> 6;
}

int32_t dui_text_width(dui_font_t* f, int32_t px, const char* text) {
    px = clamp_px(px);
    if (text == NULL)
        return 0;
    if (f == NULL || f->index < 0 || f->index >= g_font.nfam ||
            !family_ensure(&g_font.fam[f->index]))
        return bitmap_width(text, px);
    return chain_width(f->index, text, px);
}

static void draw_chain_styled(gfx_t* g, int32_t primary, int32_t x, int32_t y,
        const char* text, int32_t px, uint32_t color, bool bold, int32_t max_w,
        bool has_clip, int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    if (g == NULL || text == NULL || primary < 0 || primary >= g_font.nfam)
        return;

    int32_t cx0 = 0, cy0 = 0, cx1 = g->w, cy1 = g->h;
    if (has_clip) {
        if (cw <= 0 || ch <= 0)
            return;
        if (cx > cx0) cx0 = cx;
        if (cy > cy0) cy0 = cy;
        if (cx + cw < cx1) cx1 = cx + cw;
        if (cy + ch < cy1) cy1 = cy + ch;
        if (cx0 >= cx1 || cy0 >= cy1)
            return;
    }

    int32_t baseline_y = y + family_ascender(primary, px);
    int32_t max_w_64 = max_w > 0 ? max_w * 64 : 0;

    const unsigned char* p = (const unsigned char*)text;
    int32_t pen_64 = 0;
    while (*p != 0) {
        uint32_t cp = utf8_next(&p);
        if (cp == 0)
            break;
        bool covered = false;
        const glyph_entry_t* gl = glyph_pick(primary, px, cp, &covered);
        int32_t adv_64 = gl != NULL ? gl->advance_64 : (px * 64) / 2;
        if (max_w_64 > 0 && pen_64 + adv_64 > max_w_64)
            break;
        if (covered && gl != NULL && gl->has_ink && cp != '\t') {
            int32_t gx = x + ((pen_64 + 32) >> 6) + gl->left;
            int32_t gy = baseline_y - gl->top;
            glyph_blit_crisp(g, gx, gy, gl, color, bold, cx0, cy0, cx1, cy1);
        }
        pen_64 += adv_64;
    }
}

void dui_text_draw(gfx_t* g, dui_font_t* f, int32_t px,
        int32_t x, int32_t y, const char* text, uint32_t color) {
    px = clamp_px(px);
    if (f == NULL || f->index < 0 || f->index >= g_font.nfam ||
            !family_ensure(&g_font.fam[f->index])) {
        draw_bitmap(g, x, y, text, px, color);
        return;
    }
    draw_chain_styled(g, f->index, x, y, text, px, color, false, 0,
            false, 0, 0, 0, 0);
}

void dui_text_draw_box(gfx_t* g, dui_font_t* f, int32_t px,
        int32_t x, int32_t y, int32_t w, int32_t h,
        const char* text, uint32_t color,
        dui_align_t align, bool vcenter) {
    px = clamp_px(px);
    dui_text_draw_box_styled(g, f, px, x, y, w, h, text, color, false,
            align, vcenter, false, 0, 0, 0, 0);
}

void dui_text_draw_styled(gfx_t* g, dui_font_t* f, int32_t px,
        int32_t x, int32_t y, const char* text, uint32_t color, bool bold,
        bool has_clip, int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    px = clamp_raw_px(px);
    if (f == NULL || f->index < 0 || f->index >= g_font.nfam ||
            !family_ensure(&g_font.fam[f->index])) {
        draw_bitmap(g, x, y, text, px, color);
        return;
    }
    draw_chain_styled(g, f->index, x, y, text, px, color, bold, 0,
            has_clip, cx, cy, cw, ch);
}

void dui_text_draw_box_styled(gfx_t* g, dui_font_t* f, int32_t px,
        int32_t x, int32_t y, int32_t w, int32_t h,
        const char* text, uint32_t color, bool bold,
        dui_align_t align, bool vcenter,
        bool has_clip, int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    px = clamp_raw_px(px);
    if (text == NULL || text[0] == 0)
        return;
    if (f == NULL || f->index < 0 || f->index >= g_font.nfam ||
            !family_ensure(&g_font.fam[f->index])) {
        draw_bitmap(g, x, y, text, px, color);
        return;
    }
    int32_t tw = chain_width(f->index, text, px);
    int32_t th = family_line_height(f->index, px);
    if (th <= 0) th = px;
    int32_t tx = x;
    if (align == DUI_ALIGN_CENTER)
        tx = x + (w - tw) / 2;
    else if (align == DUI_ALIGN_RIGHT)
        tx = x + w - tw;
    int32_t ty = y;
    if (vcenter)
        ty = y + (h - th) / 2;
    int32_t max_w = w > 0 ? x + w - tx : 0;
    draw_chain_styled(g, f->index, tx, ty, text, px, color, bold, max_w,
            has_clip, cx, cy, cw, ch);
}

void dui_text_draw_clipped(gfx_t* g, dui_font_t* f, int32_t px,
        int32_t x, int32_t y, const char* text, uint32_t color,
        bool has_clip, int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    dui_text_draw_styled(g, f, px, x, y, text, color, false,
            has_clip, cx, cy, cw, ch);
}

void dui_text_draw_box_clipped(gfx_t* g, dui_font_t* f, int32_t px,
        int32_t x, int32_t y, int32_t w, int32_t h,
        const char* text, uint32_t color,
        dui_align_t align, bool vcenter,
        bool has_clip, int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    dui_text_draw_box_styled(g, f, px, x, y, w, h, text, color, false,
            align, vcenter, has_clip, cx, cy, cw, ch);
}
