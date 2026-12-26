/* jdom.c — Portable RFC-8259 JSON DOM parser with raw JSON slice capture. */
#include "jdom.h"
#include "ewok.h"

#include <ctype.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    const char* p;
    int         depth;
} jparse_t;

static void skip_ws(jparse_t* jp) {
    while (*jp->p == ' ' || *jp->p == '\t' || *jp->p == '\r' || *jp->p == '\n') {
        jp->p++;
    }
}

static jval_t* jval_new(jval_type_t t) {
    jval_t* v = (jval_t*)calloc(1, sizeof(jval_t));
    if (v) v->type = t;
    return v;
}

static int hex_val(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static void append_utf8(jbuf_t* b, uint32_t cp) {
    if (cp < 0x80) {
        jbuf_putc(b, (char)cp);
    } else if (cp < 0x800) {
        jbuf_putc(b, (char)(0xC0 | (cp >> 6)));
        jbuf_putc(b, (char)(0x80 | (cp & 0x3F)));
    } else if (cp < 0x10000) {
        jbuf_putc(b, (char)(0xE0 | (cp >> 12)));
        jbuf_putc(b, (char)(0x80 | ((cp >> 6) & 0x3F)));
        jbuf_putc(b, (char)(0x80 | (cp & 0x3F)));
    } else if (cp <= 0x10FFFF) {
        jbuf_putc(b, (char)(0xF0 | (cp >> 18)));
        jbuf_putc(b, (char)(0x80 | ((cp >> 12) & 0x3F)));
        jbuf_putc(b, (char)(0x80 | ((cp >> 6) & 0x3F)));
        jbuf_putc(b, (char)(0x80 | (cp & 0x3F)));
    }
}

static char* parse_string_raw(jparse_t* jp, size_t* out_len) {
    if (*jp->p != '"') return NULL;
    jp->p++;
    jbuf_t b;
    jbuf_init(&b, 64);
    while (*jp->p && *jp->p != '"') {
        if (*jp->p == '\\') {
            jp->p++;
            char c = *jp->p;
            if (!c) { jbuf_free(&b); return NULL; }
            jp->p++;
            switch (c) {
            case '"':  jbuf_putc(&b, '"');  break;
            case '\\': jbuf_putc(&b, '\\'); break;
            case '/':  jbuf_putc(&b, '/');  break;
            case 'b':  jbuf_putc(&b, '\b'); break;
            case 'f':  jbuf_putc(&b, '\f'); break;
            case 'n':  jbuf_putc(&b, '\n'); break;
            case 'r':  jbuf_putc(&b, '\r'); break;
            case 't':  jbuf_putc(&b, '\t'); break;
            case 'u': {
                int h0 = hex_val(jp->p[0]);
                int h1 = h0 >= 0 ? hex_val(jp->p[1]) : -1;
                int h2 = h1 >= 0 ? hex_val(jp->p[2]) : -1;
                int h3 = h2 >= 0 ? hex_val(jp->p[3]) : -1;
                if (h3 < 0) { jbuf_free(&b); return NULL; }
                uint32_t cp = ((uint32_t)h0 << 12) | ((uint32_t)h1 << 8) |
                              ((uint32_t)h2 << 4) | (uint32_t)h3;
                jp->p += 4;
                if (cp >= 0xD800 && cp <= 0xDBFF && jp->p[0] == '\\' && jp->p[1] == 'u') {
                    int l0 = hex_val(jp->p[2]);
                    int l1 = l0 >= 0 ? hex_val(jp->p[3]) : -1;
                    int l2 = l1 >= 0 ? hex_val(jp->p[4]) : -1;
                    int l3 = l2 >= 0 ? hex_val(jp->p[5]) : -1;
                    if (l3 >= 0) {
                        uint32_t low = ((uint32_t)l0 << 12) | ((uint32_t)l1 << 8) |
                                       ((uint32_t)l2 << 4) | (uint32_t)l3;
                        if (low >= 0xDC00 && low <= 0xDFFF) {
                            cp = 0x10000 + (((cp - 0xD800) << 10) | (low - 0xDC00));
                            jp->p += 6;
                        }
                    }
                }
                append_utf8(&b, cp);
                break;
            }
            default:
                jbuf_putc(&b, c);
                break;
            }
        } else {
            jbuf_putc(&b, *jp->p++);
        }
    }
    if (*jp->p != '"') {
        jbuf_free(&b);
        return NULL;
    }
    jp->p++;
    if (out_len) *out_len = b.len;
    if (!b.data) {
        char* empty = (char*)calloc(1, 1);
        return empty;
    }
    return b.data;
}

static jval_t* parse_value(jparse_t* jp);

static jval_t* parse_array(jparse_t* jp) {
    jp->p++; /* '[' */
    jval_t* arr = jval_new(JVAL_ARRAY);
    if (!arr) return NULL;
    skip_ws(jp);
    if (*jp->p == ']') {
        jp->p++;
        return arr;
    }
    for (;;) {
        skip_ws(jp);
        jval_t* elem = parse_value(jp);
        if (!elem) { jval_free(arr); return NULL; }
        if (arr->count >= arr->cap) {
            int ncap = arr->cap ? arr->cap * 2 : 8;
            jval_t** ni = (jval_t**)realloc(arr->items, (size_t)ncap * sizeof(jval_t*));
            if (!ni) { jval_free(elem); jval_free(arr); return NULL; }
            arr->items = ni;
            arr->cap = ncap;
        }
        arr->items[arr->count++] = elem;
        skip_ws(jp);
        if (*jp->p == ',') {
            jp->p++;
            continue;
        }
        if (*jp->p == ']') {
            jp->p++;
            return arr;
        }
        jval_free(arr);
        return NULL;
    }
}

static jval_t* parse_object(jparse_t* jp) {
    jp->p++; /* '{' */
    jval_t* obj = jval_new(JVAL_OBJECT);
    if (!obj) return NULL;
    skip_ws(jp);
    if (*jp->p == '}') {
        jp->p++;
        return obj;
    }
    for (;;) {
        skip_ws(jp);
        char* key = parse_string_raw(jp, NULL);
        if (!key) { jval_free(obj); return NULL; }
        skip_ws(jp);
        if (*jp->p != ':') { free(key); jval_free(obj); return NULL; }
        jp->p++;
        skip_ws(jp);
        jval_t* val = parse_value(jp);
        if (!val) { free(key); jval_free(obj); return NULL; }
        if (obj->count >= obj->cap) {
            int ncap = obj->cap ? obj->cap * 2 : 8;
            jpair_t* np = (jpair_t*)realloc(obj->pairs, (size_t)ncap * sizeof(jpair_t));
            if (!np) { free(key); jval_free(val); jval_free(obj); return NULL; }
            obj->pairs = np;
            obj->cap = ncap;
        }
        obj->pairs[obj->count].key = key;
        obj->pairs[obj->count].val = val;
        obj->count++;
        skip_ws(jp);
        if (*jp->p == ',') {
            jp->p++;
            continue;
        }
        if (*jp->p == '}') {
            jp->p++;
            return obj;
        }
        jval_free(obj);
        return NULL;
    }
}

static jval_t* parse_number(jparse_t* jp) {
    const char* start = jp->p;
    bool is_float = false;
    if (*jp->p == '-') jp->p++;
    if (!isdigit((unsigned char)*jp->p)) return NULL;
    while (isdigit((unsigned char)*jp->p)) jp->p++;
    if (*jp->p == '.') {
        is_float = true;
        jp->p++;
        while (isdigit((unsigned char)*jp->p)) jp->p++;
    }
    if (*jp->p == 'e' || *jp->p == 'E') {
        is_float = true;
        jp->p++;
        if (*jp->p == '+' || *jp->p == '-') jp->p++;
        while (isdigit((unsigned char)*jp->p)) jp->p++;
    }
    jval_t* v = jval_new(is_float ? JVAL_FLOAT : JVAL_INT);
    if (!v) return NULL;
    char tmp[64];
    size_t n = (size_t)(jp->p - start);
    if (n >= sizeof(tmp)) n = sizeof(tmp) - 1;
    memcpy(tmp, start, n);
    tmp[n] = '\0';
    if (is_float) {
        v->fval = strtod(tmp, NULL);
        v->ival = (int64_t)v->fval;
    } else {
        v->ival = strtoll(tmp, NULL, 10);
        v->fval = (double)v->ival;
    }
    return v;
}

static jval_t* parse_value(jparse_t* jp) {
    if (jp->depth > 48) return NULL;
    skip_ws(jp);
    const char* start = jp->p;
    jval_t* v = NULL;
    jp->depth++;
    switch (*jp->p) {
    case '{':
        v = parse_object(jp);
        break;
    case '[':
        v = parse_array(jp);
        break;
    case '"': {
        size_t slen = 0;
        char* s = parse_string_raw(jp, &slen);
        if (s) {
            v = jval_new(JVAL_STR);
            if (v) { v->sval = s; v->slen = slen; }
            else free(s);
        }
        break;
    }
    case 't':
        if (strncmp(jp->p, "true", 4) == 0) {
            jp->p += 4;
            v = jval_new(JVAL_BOOL);
            if (v) v->bval = true;
        }
        break;
    case 'f':
        if (strncmp(jp->p, "false", 5) == 0) {
            jp->p += 5;
            v = jval_new(JVAL_BOOL);
            if (v) v->bval = false;
        }
        break;
    case 'n':
        if (strncmp(jp->p, "null", 4) == 0) {
            jp->p += 4;
            v = jval_new(JVAL_NULL);
        }
        break;
    default:
        if (*jp->p == '-' || isdigit((unsigned char)*jp->p)) {
            v = parse_number(jp);
        }
        break;
    }
    jp->depth--;
    if (v) {
        v->raw = start;
        v->raw_len = (size_t)(jp->p - start);
    }
    return v;
}

jval_t* jval_parse(const char* json) {
    if (!json) return NULL;
    size_t len = strlen(json);
    char* owned = (char*)malloc(len + 1);
    if (!owned) return NULL;
    memcpy(owned, json, len + 1);
    jparse_t jp = { owned, 0 };
    jval_t* root = parse_value(&jp);
    if (!root) {
        free(owned);
        return NULL;
    }
    root->_owned_src = owned;
    return root;
}

jval_t* jval_parse_file(const char* path) {
    char* data = ewok_read_file(path, NULL);
    if (!data) return NULL;
    jparse_t jp = { data, 0 };
    jval_t* root = parse_value(&jp);
    if (!root) {
        free(data);
        return NULL;
    }
    root->_owned_src = data;
    return root;
}

void jval_free(jval_t* v) {
    if (!v) return;
    if (v->type == JVAL_STR) {
        free(v->sval);
    } else if (v->type == JVAL_ARRAY) {
        for (int i = 0; i < v->count; i++) jval_free(v->items[i]);
        free(v->items);
    } else if (v->type == JVAL_OBJECT) {
        for (int i = 0; i < v->count; i++) {
            free(v->pairs[i].key);
            jval_free(v->pairs[i].val);
        }
        free(v->pairs);
    }
    free(v->_owned_src);
    free(v);
}

const jval_t* jval_get(const jval_t* obj, const char* key) {
    if (!obj || obj->type != JVAL_OBJECT || !key) return NULL;
    for (int i = 0; i < obj->count; i++) {
        if (strcmp(obj->pairs[i].key, key) == 0) return obj->pairs[i].val;
    }
    return NULL;
}

const char* jval_str(const jval_t* obj, const char* key, const char* def) {
    const jval_t* v = jval_get(obj, key);
    if (v && v->type == JVAL_STR && v->sval) return v->sval;
    return def;
}

int64_t jval_int(const jval_t* obj, const char* key, int64_t def) {
    const jval_t* v = jval_get(obj, key);
    if (v && (v->type == JVAL_INT || v->type == JVAL_FLOAT)) return v->ival;
    return def;
}

bool jval_bool(const jval_t* obj, const char* key, bool def) {
    const jval_t* v = jval_get(obj, key);
    if (v && v->type == JVAL_BOOL) return v->bval;
    return def;
}

int jval_arr_len(const jval_t* arr) {
    if (!arr || arr->type != JVAL_ARRAY) return 0;
    return arr->count;
}

const jval_t* jval_arr_get(const jval_t* arr, int idx) {
    if (!arr || arr->type != JVAL_ARRAY || idx < 0 || idx >= arr->count) return NULL;
    return arr->items[idx];
}
