/* json_buf.c — Zero-dependency RFC 8259 JSON builder, WebOS envelope emitter,
 * and UTF-8-aware terminal table formatter for /bin/ewok. */
#include "ewok.h"

#include <stdarg.h>
#include <stdlib.h>
#include <string.h>

static bool jbuf_reserve(jbuf_t* b, size_t extra) {
    if (b->oom) return false;
    size_t need = b->len + extra + 1;
    if (need <= b->cap) return true;
    size_t ncap = b->cap ? b->cap : 256;
    while (ncap < need) {
        if (ncap > (size_t)1 << 26) {
            b->oom = true;
            return false;
        }
        ncap *= 2;
    }
    char* p = (char*)realloc(b->data, ncap);
    if (!p) {
        b->oom = true;
        return false;
    }
    b->data = p;
    b->cap = ncap;
    return true;
}

void jbuf_init(jbuf_t* b, size_t initial_cap) {
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
    b->oom = false;
    if (initial_cap > 0 && jbuf_reserve(b, initial_cap)) {
        b->data[0] = '\0';
    }
}

void jbuf_free(jbuf_t* b) {
    free(b->data);
    b->data = NULL;
    b->len = 0;
    b->cap = 0;
    b->oom = false;
}

void jbuf_reset(jbuf_t* b) {
    b->len = 0;
    if (b->data) b->data[0] = '\0';
}

void jbuf_putc(jbuf_t* b, char c) {
    if (!jbuf_reserve(b, 1)) return;
    b->data[b->len++] = c;
    b->data[b->len] = '\0';
}

void jbuf_putn(jbuf_t* b, const char* s, size_t n) {
    if (!s || n == 0) return;
    if (!jbuf_reserve(b, n)) return;
    memcpy(b->data + b->len, s, n);
    b->len += n;
    b->data[b->len] = '\0';
}

void jbuf_puts(jbuf_t* b, const char* s) {
    if (!s) return;
    jbuf_putn(b, s, strlen(s));
}

void jbuf_printf(jbuf_t* b, const char* fmt, ...) {
    va_list ap, ap2;
    va_start(ap, fmt);
    va_copy(ap2, ap);
    int n = vsnprintf(NULL, 0, fmt, ap);
    va_end(ap);
    if (n > 0 && jbuf_reserve(b, (size_t)n)) {
        vsnprintf(b->data + b->len, (size_t)n + 1, fmt, ap2);
        b->len += (size_t)n;
    }
    va_end(ap2);
}

void jbuf_json_strn(jbuf_t* b, const char* s, size_t n) {
    jbuf_putc(b, '"');
    if (s) {
        for (size_t i = 0; i < n; i++) {
            unsigned char c = (unsigned char)s[i];
            switch (c) {
            case '"':  jbuf_puts(b, "\\\""); break;
            case '\\': jbuf_puts(b, "\\\\"); break;
            case '\b': jbuf_puts(b, "\\b");  break;
            case '\f': jbuf_puts(b, "\\f");  break;
            case '\n': jbuf_puts(b, "\\n");  break;
            case '\r': jbuf_puts(b, "\\r");  break;
            case '\t': jbuf_puts(b, "\\t");  break;
            default:
                if (c < 0x20) {
                    jbuf_printf(b, "\\u%04x", (unsigned)c);
                } else {
                    jbuf_putc(b, (char)c);
                }
                break;
            }
        }
    }
    jbuf_putc(b, '"');
}

void jbuf_json_str(jbuf_t* b, const char* s) {
    if (!s) {
        jbuf_puts(b, "null");
        return;
    }
    jbuf_json_strn(b, s, strlen(s));
}

void jbuf_json_kv_str(jbuf_t* b, const char* key, const char* val, bool comma) {
    if (comma) jbuf_putc(b, ',');
    jbuf_json_str(b, key);
    jbuf_putc(b, ':');
    jbuf_json_str(b, val);
}

void jbuf_json_kv_int(jbuf_t* b, const char* key, int64_t val, bool comma) {
    if (comma) jbuf_putc(b, ',');
    jbuf_json_str(b, key);
    jbuf_printf(b, ":%lld", (long long)val);
}

void jbuf_json_kv_bool(jbuf_t* b, const char* key, bool val, bool comma) {
    if (comma) jbuf_putc(b, ',');
    jbuf_json_str(b, key);
    jbuf_puts(b, val ? ":true" : ":false");
}

void jbuf_json_kv_raw(jbuf_t* b, const char* key, const char* raw_json, bool comma) {
    if (comma) jbuf_putc(b, ',');
    jbuf_json_str(b, key);
    jbuf_putc(b, ':');
    jbuf_puts(b, (raw_json && raw_json[0]) ? raw_json : "null");
}

/* ---- UTF-8 visual width helper (CJK = 2 cols, ASCII = 1 col) -------------- */

static int utf8_display_width(const char* s) {
    if (!s) return 0;
    int w = 0;
    const unsigned char* p = (const unsigned char*)s;
    while (*p) {
        if (*p < 0x80) {
            w += 1;
            p += 1;
        } else if ((*p & 0xE0) == 0xC0 && p[1]) {
            w += 1;
            p += 2;
        } else if ((*p & 0xF0) == 0xE0 && p[1] && p[2]) {
            /* CJK & fullwidth ranges occupy 2 columns in monospace terminals */
            uint32_t cp = ((uint32_t)(p[0] & 0x0F) << 12) |
                          ((uint32_t)(p[1] & 0x3F) << 6)  |
                          (uint32_t)(p[2] & 0x3F);
            bool wide = (cp >= 0x2E80 && cp <= 0x9FFF) ||
                        (cp >= 0xAC00 && cp <= 0xD7AF) ||
                        (cp >= 0xF900 && cp <= 0xFAFF) ||
                        (cp >= 0xFF00 && cp <= 0xFF60);
            w += wide ? 2 : 1;
            p += 3;
        } else if ((*p & 0xF8) == 0xF0 && p[1] && p[2] && p[3]) {
            w += 2;
            p += 4;
        } else {
            w += 1;
            p += 1;
        }
    }
    return w;
}

static char* dup_str_safe(const char* s) {
    const char* src = s ? s : "";
    size_t n = strlen(src);
    char* p = (char*)malloc(n + 1);
    if (p) memcpy(p, src, n + 1);
    return p;
}

void ewok_tbl_init(ewok_tbl_t* t, int ncols, const char** headers) {
    memset(t, 0, sizeof(*t));
    if (ncols > EWOK_TBL_MAX_COLS) ncols = EWOK_TBL_MAX_COLS;
    t->ncols = ncols;
    for (int i = 0; i < ncols; i++) {
        t->headers[i] = dup_str_safe(headers[i]);
        t->widths[i] = utf8_display_width(headers[i]);
    }
}

void ewok_tbl_add_row(ewok_tbl_t* t, const char** cells) {
    if (t->nrows >= t->cap_rows) {
        int ncap = t->cap_rows ? t->cap_rows * 2 : 16;
        char*** nr = (char***)realloc(t->rows, (size_t)ncap * sizeof(char**));
        if (!nr) return;
        t->rows = nr;
        t->cap_rows = ncap;
    }
    char** row = (char**)calloc((size_t)t->ncols, sizeof(char*));
    if (!row) return;
    for (int i = 0; i < t->ncols; i++) {
        row[i] = dup_str_safe(cells[i]);
        int w = utf8_display_width(row[i]);
        if (w > t->widths[i]) t->widths[i] = w;
    }
    t->rows[t->nrows++] = row;
}

static void print_padded(FILE* out, const char* s, int width, bool last) {
    fputs(s ? s : "", out);
    if (!last) {
        int pad = width - utf8_display_width(s) + 2;
        if (pad < 2) pad = 2;
        for (int i = 0; i < pad; i++) fputc(' ', out);
    }
}

void ewok_tbl_print(const ewok_tbl_t* t, FILE* out) {
    for (int c = 0; c < t->ncols; c++) {
        print_padded(out, t->headers[c], t->widths[c], c == t->ncols - 1);
    }
    fputc('\n', out);
    for (int r = 0; r < t->nrows; r++) {
        for (int c = 0; c < t->ncols; c++) {
            print_padded(out, t->rows[r][c], t->widths[c], c == t->ncols - 1);
        }
        fputc('\n', out);
    }
}

void ewok_tbl_free(ewok_tbl_t* t) {
    for (int c = 0; c < t->ncols; c++) free(t->headers[c]);
    for (int r = 0; r < t->nrows; r++) {
        for (int c = 0; c < t->ncols; c++) free(t->rows[r][c]);
        free(t->rows[r]);
    }
    free(t->rows);
    memset(t, 0, sizeof(*t));
}

/* ---- unified WebOS-aligned envelope output -------------------------------- */

void ewok_emit_ok(const ewok_ctx_t* ctx, const char* data_json, const char* human_text) {
    if (ctx->quiet && !ctx->json_mode) return;
    if (ctx->json_mode) {
        uint64_t elapsed = ewok_now_ms() - ctx->start_ms;
        jbuf_t b;
        jbuf_init(&b, 512);
        jbuf_puts(&b, "{\"ok\":true,\"data\":");
        jbuf_puts(&b, (data_json && data_json[0]) ? data_json : "null");
        jbuf_puts(&b, ",\"meta\":{");
        jbuf_json_kv_str(&b, "command", ctx->cmd_path ? ctx->cmd_path : "", false);
        jbuf_json_kv_int(&b, "ms", (int64_t)elapsed, true);
        jbuf_puts(&b, "}}\n");
        fwrite(b.data, 1, b.len, stdout);
        fflush(stdout);
        jbuf_free(&b);
        return;
    }
    if (human_text && human_text[0]) {
        fputs(human_text, stdout);
        size_t n = strlen(human_text);
        if (human_text[n - 1] != '\n') fputc('\n', stdout);
        fflush(stdout);
    }
}

void ewok_emit_err(const ewok_ctx_t* ctx, int exit_code, const char* code,
                   const char* message, const char* extra_meta_json) {
    (void)exit_code;
    if (ctx->json_mode) {
        uint64_t elapsed = ewok_now_ms() - ctx->start_ms;
        jbuf_t b;
        jbuf_init(&b, 384);
        jbuf_puts(&b, "{\"ok\":false,\"error\":");
        jbuf_json_str(&b, message ? message : "error");
        jbuf_puts(&b, ",\"meta\":{");
        jbuf_json_kv_str(&b, "command", ctx->cmd_path ? ctx->cmd_path : "", false);
        if (code && code[0]) {
            jbuf_json_kv_str(&b, "code", code, true);
        }
        jbuf_json_kv_int(&b, "ms", (int64_t)elapsed, true);
        if (extra_meta_json && extra_meta_json[0]) {
            /* Expect caller to pass key-value pairs without outer braces */
            jbuf_putc(&b, ',');
            jbuf_puts(&b, extra_meta_json);
        }
        jbuf_puts(&b, "}}\n");
        fwrite(b.data, 1, b.len, stdout);
        fflush(stdout);
        jbuf_free(&b);
        return;
    }
    fprintf(stderr, "error");
    if (code && code[0]) fprintf(stderr, " [%s]", code);
    fprintf(stderr, ": %s\n", message ? message : "unknown error");
    if (extra_meta_json && extra_meta_json[0]) {
        fprintf(stderr, "  details: {%s}\n", extra_meta_json);
    }
    fflush(stderr);
}
