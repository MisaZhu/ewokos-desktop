/* jdom.h — Tiny portable RFC-8259 JSON DOM parser with zero-copy raw slicing. */
#ifndef EWOK_JDOM_H
#define EWOK_JDOM_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef enum {
    JVAL_NULL = 0,
    JVAL_BOOL,
    JVAL_INT,
    JVAL_FLOAT,
    JVAL_STR,
    JVAL_ARRAY,
    JVAL_OBJECT
} jval_type_t;

typedef struct jval jval_t;

typedef struct {
    char*   key;
    jval_t* val;
} jpair_t;

struct jval {
    jval_type_t type;
    bool        bval;
    int64_t     ival;
    double      fval;
    char*       sval;
    size_t      slen;
    jval_t**    items;
    jpair_t*    pairs;
    int         count;
    int         cap;
    /* Original raw JSON slice into root's owned source buffer */
    const char* raw;
    size_t      raw_len;
    char*       _owned_src; /* non-NULL only on root returned by jval_parse */
};

jval_t*     jval_parse(const char* json);
jval_t*     jval_parse_file(const char* path);
void        jval_free(jval_t* v);

const jval_t* jval_get(const jval_t* obj, const char* key);
const char*   jval_str(const jval_t* obj, const char* key, const char* def);
int64_t       jval_int(const jval_t* obj, const char* key, int64_t def);
bool          jval_bool(const jval_t* obj, const char* key, bool def);
int           jval_arr_len(const jval_t* arr);
const jval_t* jval_arr_get(const jval_t* arr, int idx);

#endif /* EWOK_JDOM_H */
