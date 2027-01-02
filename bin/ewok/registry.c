/* registry.c — Local /apps/<pkg>/package.json discovery, entity lookup, and
 * dependency graph validator (widget->app ban + DFS cycle check). */
#include "ewok.h"
#include "jdom.h"

#include <ctype.h>
#include <dirent.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>

static void copy_str(char* dst, size_t cap, const char* src) {
    if (!dst || cap == 0) return;
    if (!src) {
        dst[0] = '\0';
        return;
    }
    size_t n = strlen(src);
    if (n >= cap) n = cap - 1;
    memcpy(dst, src, n);
    dst[n] = '\0';
}

void ewok_registry_init(ewok_registry_t* reg) {
    memset(reg, 0, sizeof(*reg));
}

void ewok_registry_free(ewok_registry_t* reg) {
    free(reg->items);
    free(reg->pkgs);
    memset(reg, 0, sizeof(*reg));
}

static ewok_entity_t* reg_push_entity(ewok_registry_t* reg) {
    if (reg->count >= reg->cap) {
        int ncap = reg->cap ? reg->cap * 2 : 32;
        ewok_entity_t* p = (ewok_entity_t*)realloc(reg->items, (size_t)ncap * sizeof(ewok_entity_t));
        if (!p) return NULL;
        reg->items = p;
        reg->cap = ncap;
    }
    ewok_entity_t* e = &reg->items[reg->count++];
    memset(e, 0, sizeof(*e));
    return e;
}

static ewok_pkg_t* reg_push_pkg(ewok_registry_t* reg) {
    if (reg->pkg_count >= reg->pkg_cap) {
        int ncap = reg->pkg_cap ? reg->pkg_cap * 2 : 16;
        ewok_pkg_t* p = (ewok_pkg_t*)realloc(reg->pkgs, (size_t)ncap * sizeof(ewok_pkg_t));
        if (!p) return NULL;
        reg->pkgs = p;
        reg->pkg_cap = ncap;
    }
    ewok_pkg_t* pk = &reg->pkgs[reg->pkg_count++];
    memset(pk, 0, sizeof(*pk));
    return pk;
}

static int cmp_str_ptr(const void* a, const void* b) {
    return strcmp(*(const char* const*)a, *(const char* const*)b);
}

static void read_dep_array(const jval_t* obj, const char* key,
                           char out[][96], int* out_count) {
    *out_count = 0;
    const jval_t* arr = jval_get(obj, key);
    int n = jval_arr_len(arr);
    for (int i = 0; i < n && *out_count < EWOK_MAX_DEPS; i++) {
        const jval_t* item = jval_arr_get(arr, i);
        if (item && item->type == JVAL_STR && item->sval && item->sval[0]) {
            copy_str(out[*out_count], 96, item->sval);
            (*out_count)++;
        }
    }
}

static bool is_skip_subdir(const char* name) {
    return name[0] == '.' ||
           strcmp(name, "node_modules") == 0 ||
           strcmp(name, "assets") == 0 ||
           strcmp(name, "references") == 0 ||
           strcmp(name, "scripts") == 0 ||
           strcmp(name, "res") == 0;
}

static bool slug_in_subtree(const char* candidate, const char* target) {
    if (strcmp(candidate, target) == 0) return true;
    size_t n = strlen(target);
    return strncmp(candidate, target, n) == 0 && candidate[n] == '/';
}

static void push_slug(char** slugs, int* nslugs, const char* slug) {
    if (*nslugs >= EWOK_MAX_PACKAGES) return;
    size_t slen = strlen(slug);
    char* s = (char*)malloc(slen + 1);
    if (s) {
        memcpy(s, slug, slen + 1);
        slugs[(*nslugs)++] = s;
    }
}

bool ewok_registry_scan(ewok_registry_t* reg, const char* apps_root) {
    const char* root = (apps_root && apps_root[0]) ? apps_root : EWOK_APPS_DIR;
    DIR* d = opendir(root);
    if (!d) return false;

    char* slugs[EWOK_MAX_PACKAGES];
    int nslugs = 0;
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL && nslugs < EWOK_MAX_PACKAGES) {
        if (ent->d_name[0] == '.') continue;
        if (strcmp(ent->d_name, "shared") == 0) continue;
        char dir_path[384];
        snprintf(dir_path, sizeof(dir_path), "%s/%s", root, ent->d_name);
        char pkg_path[512];
        snprintf(pkg_path, sizeof(pkg_path), "%s/package.json", dir_path);
        if (ewok_file_exists(pkg_path)) {
            push_slug(slugs, &nslugs, ent->d_name);
        }
        /* Fractal level 2: nested *-service/, *-widget/, *-skill/ inside a cluster */
        DIR* sub = opendir(dir_path);
        if (sub) {
            struct dirent* sub_ent;
            while ((sub_ent = readdir(sub)) != NULL && nslugs < EWOK_MAX_PACKAGES) {
                if (is_skip_subdir(sub_ent->d_name)) continue;
                snprintf(pkg_path, sizeof(pkg_path), "%s/%s/package.json",
                         dir_path, sub_ent->d_name);
                if (!ewok_file_exists(pkg_path)) continue;
                char rel_slug[128];
                snprintf(rel_slug, sizeof(rel_slug), "%s/%s",
                         ent->d_name, sub_ent->d_name);
                push_slug(slugs, &nslugs, rel_slug);
            }
            closedir(sub);
        }
    }
    closedir(d);

    qsort(slugs, (size_t)nslugs, sizeof(char*), cmp_str_ptr);

    for (int i = 0; i < nslugs; i++) {
        char pkg_dir[256];
        char pkg_path[384];
        snprintf(pkg_dir, sizeof(pkg_dir), "%s/%s", root, slugs[i]);
        snprintf(pkg_path, sizeof(pkg_path), "%s/package.json", pkg_dir);

        jval_t* doc = jval_parse_file(pkg_path);
        if (!doc) {
            free(slugs[i]);
            continue;
        }

        const char* pkg_name = jval_str(doc, "name", slugs[i]);
        const char* pkg_ver  = jval_str(doc, "version", "0.0.0");
        const char* pkg_desc = jval_str(doc, "description", "");

        ewok_pkg_t* pk = reg_push_pkg(reg);
        if (pk) {
            copy_str(pk->name, sizeof(pk->name), pkg_name);
            copy_str(pk->version, sizeof(pk->version), pkg_ver);
            copy_str(pk->slug, sizeof(pk->slug), slugs[i]);
            copy_str(pk->dir, sizeof(pk->dir), pkg_dir);
            copy_str(pk->description, sizeof(pk->description), pkg_desc);
        }

        const jval_t* entities = jval_get(doc, "entities");
        int ne = jval_arr_len(entities);
        if (pk) pk->entity_count = ne;
        for (int j = 0; j < ne; j++) {
            const jval_t* eo = jval_arr_get(entities, j);
            if (!eo || eo->type != JVAL_OBJECT) continue;
            const char* eid = jval_str(eo, "id", "");
            const char* etype = jval_str(eo, "type", "");
            if (!eid[0] || !etype[0]) continue;
            ewok_entity_t* e = reg_push_entity(reg);
            if (!e) break;
            copy_str(e->id, sizeof(e->id), eid);
            copy_str(e->type, sizeof(e->type), etype);
            copy_str(e->short_id, sizeof(e->short_id), jval_str(eo, "shortId", ""));
            copy_str(e->name, sizeof(e->name), jval_str(eo, "name", eid));
            copy_str(e->entry, sizeof(e->entry), jval_str(eo, "entry", ""));
            const char* bpath = jval_str(eo, "bindings", "");
            if (!bpath[0]) bpath = jval_str(eo, "binding", "");
            copy_str(e->bindings, sizeof(e->bindings), bpath);
            copy_str(e->description, sizeof(e->description), jval_str(eo, "description", pkg_desc));
            copy_str(e->pkg_name, sizeof(e->pkg_name), pkg_name);
            copy_str(e->pkg_version, sizeof(e->pkg_version), pkg_ver);
            copy_str(e->pkg_slug, sizeof(e->pkg_slug), slugs[i]);
            copy_str(e->pkg_dir, sizeof(e->pkg_dir), pkg_dir);
            const char* at = jval_str(eo, "appType", "");
            if (!at[0]) at = jval_str(doc, "appType", "nsh");
            if (strcmp(at, "rust") != 0 && strcmp(at, "c") != 0) at = "nsh";
            copy_str(e->app_type, sizeof(e->app_type), at);
            e->native_bin = (strcmp(at, "rust") == 0 || strcmp(at, "c") == 0 ||
                             jval_bool(eo, "native", false));
            if (e->native_bin && e->entry[0] && e->entry[0] != '/') {
                char abs_bin[384];
                snprintf(abs_bin, sizeof(abs_bin), "%s/%s", pkg_dir, e->entry);
                copy_str(e->entry, sizeof(e->entry), abs_bin);
            }
            e->standalone = jval_bool(eo, "standalone", false);
            read_dep_array(eo, "dependsOn", e->depends_on, &e->ndepends);
            read_dep_array(eo, "optionalDependsOn", e->opt_depends, &e->nopt_depends);
        }
        jval_free(doc);
        free(slugs[i]);
    }

    /* Also discover native rust/c executables declared in /etc/desk/apps.json
     * when scanning the default system registry (apps_root == NULL). */
    if (!apps_root || !apps_root[0]) {
        char* raw_apps = ewok_read_file("/etc/desk/apps.json", NULL);
        if (raw_apps) {
            jval_t* arr = jval_parse(raw_apps);
            free(raw_apps);
            if (arr && arr->type == JVAL_ARRAY) {
                int na = jval_arr_len(arr);
                for (int i = 0; i < na; i++) {
                    const jval_t* ao = jval_arr_get(arr, i);
                    if (!ao || ao->type != JVAL_OBJECT) continue;
                    if (!jval_bool(ao, "native", false)) continue;
                    const char* eid = jval_str(ao, "id", "");
                    const char* bin = jval_str(ao, "path", "");
                    if (!eid[0] || !bin[0]) continue;
                    if (ewok_registry_find(reg, eid, NULL)) continue;
                    ewok_entity_t* e = reg_push_entity(reg);
                    if (!e) continue;
                    const char* at = jval_str(ao, "appType", "c");
                    if (strcmp(at, "rust") != 0 && strcmp(at, "nsh") != 0) at = "c";
                    copy_str(e->id, sizeof(e->id), eid);
                    copy_str(e->type, sizeof(e->type), "app");
                    copy_str(e->app_type, sizeof(e->app_type), at);
                    copy_str(e->short_id, sizeof(e->short_id), jval_str(ao, "shortId", ""));
                    copy_str(e->name, sizeof(e->name), jval_str(ao, "name", eid));
                    copy_str(e->entry, sizeof(e->entry), bin);
                    copy_str(e->description, sizeof(e->description),
                             strcmp(at, "rust") == 0 ? "Native EwokOS rust executable"
                                                     : "Native EwokOS c executable");
                    copy_str(e->pkg_name, sizeof(e->pkg_name), at);
                    copy_str(e->pkg_version, sizeof(e->pkg_version), "native");
                    copy_str(e->pkg_slug, sizeof(e->pkg_slug),
                             e->short_id[0] ? e->short_id : eid);
                    copy_str(e->pkg_dir, sizeof(e->pkg_dir), "");
                    e->native_bin = true;
                }
            }
            jval_free(arr);
        }
    }
    return true;
}

const ewok_entity_t* ewok_registry_find(const ewok_registry_t* reg,
                                        const char* query,
                                        const char* type_filter) {
    if (!reg || !query || !query[0]) return NULL;
    /* Pass 1: exact id */
    for (int i = 0; i < reg->count; i++) {
        const ewok_entity_t* e = &reg->items[i];
        if (type_filter && strcasecmp(e->type, type_filter) != 0) continue;
        if (strcasecmp(e->id, query) == 0) return e;
    }
    /* Pass 2: shortId or pkg_slug */
    for (int i = 0; i < reg->count; i++) {
        const ewok_entity_t* e = &reg->items[i];
        if (type_filter && strcasecmp(e->type, type_filter) != 0) continue;
        if ((e->short_id[0] && strcasecmp(e->short_id, query) == 0) ||
            strcasecmp(e->pkg_slug, query) == 0) {
            return e;
        }
    }
    /* Pass 3: display name or suffix after last dot */
    for (int i = 0; i < reg->count; i++) {
        const ewok_entity_t* e = &reg->items[i];
        if (type_filter && strcasecmp(e->type, type_filter) != 0) continue;
        if (strcasecmp(e->name, query) == 0) return e;
        const char* dot = strrchr(e->id, '.');
        if (dot && strcasecmp(dot + 1, query) == 0) return e;
    }
    return NULL;
}

const ewok_pkg_t* ewok_registry_find_pkg(const ewok_registry_t* reg, const char* query) {
    if (!reg || !query || !query[0]) return NULL;
    for (int i = 0; i < reg->pkg_count; i++) {
        const ewok_pkg_t* p = &reg->pkgs[i];
        if (strcasecmp(p->name, query) == 0 || strcasecmp(p->slug, query) == 0) {
            return p;
        }
        /* Allow matching unscoped name for @ewok/<name> */
        const char* slash = strchr(p->name, '/');
        if (slash && strcasecmp(slash + 1, query) == 0) return p;
    }
    /* Also allow locating package by an entity ID inside it */
    const ewok_entity_t* e = ewok_registry_find(reg, query, NULL);
    if (e) {
        for (int i = 0; i < reg->pkg_count; i++) {
            if (strcmp(reg->pkgs[i].slug, e->pkg_slug) == 0) return &reg->pkgs[i];
        }
    }
    return NULL;
}

static int find_entity_idx(const ewok_registry_t* reg, const char* id) {
    for (int i = 0; i < reg->count; i++) {
        if (strcmp(reg->items[i].id, id) == 0) return i;
    }
    return -1;
}

static bool dfs_check(const ewok_registry_t* reg, int idx, int* color,
                      char* err, size_t err_cap) {
    color[idx] = 1; /* visiting */
    const ewok_entity_t* e = &reg->items[idx];
    for (int phase = 0; phase < 2; phase++) {
        int nd = (phase == 0) ? e->ndepends : e->nopt_depends;
        const char (*deps)[96] = (phase == 0) ? e->depends_on : e->opt_depends;
        for (int j = 0; j < nd; j++) {
            int dep_idx = find_entity_idx(reg, deps[j]);
            if (dep_idx < 0) {
                if (phase == 0) {
                    snprintf(err, err_cap,
                             "entity '%s' missing required dependsOn '%s' (move to optionalDependsOn if optional)",
                             e->id, deps[j]);
                    return false;
                }
                continue;
            }
            const ewok_entity_t* dep = &reg->items[dep_idx];
            if (strcmp(e->type, "widget") == 0 && strcmp(dep->type, "app") == 0) {
                snprintf(err, err_cap,
                         "forbidden dependency: widget '%s' cannot depend on app '%s'",
                         e->id, dep->id);
                return false;
            }
            if (color[dep_idx] == 1) {
                snprintf(err, err_cap,
                         "circular dependency detected: '%s' -> '%s'",
                         e->id, dep->id);
                return false;
            }
            if (color[dep_idx] == 0) {
                if (!dfs_check(reg, dep_idx, color, err, err_cap)) return false;
            }
        }
    }
    color[idx] = 2; /* visited */
    return true;
}

static bool safe_rel_pkg_path(const char* rel) {
    if (!rel || !rel[0] || rel[0] == '/') return false;
    if (strchr(rel, '\\') != NULL) return false;
    const char* p = rel;
    while (*p) {
        if (p[0] == '.' && p[1] == '.' && (p[2] == '/' || p[2] == '\0')) return false;
        const char* slash = strchr(p, '/');
        if (!slash) break;
        p = slash + 1;
    }
    return true;
}

static bool valid_state_endpoint(const char* s) {
    if (!s || !s[0]) return false;
    for (const char* c = s; *c; c++) {
        if (*c == ' ' || *c == '\t' || *c == '\n' || *c == '\r') return false;
    }
    const char* dot = strstr(s, ".state.");
    size_t slen = strlen(s);
    if (!dot) {
        if (slen <= 6 || strcmp(s + slen - 6, ".state") != 0) return false;
        dot = s + slen - 6;
    } else if (!dot[7]) {
        return false;
    }
    if (dot == s) return false;
    if (s[0] == '.' || dot[-1] == '.') return false;
    if (strstr(s, "..") != NULL) return false;
    if (s[slen - 1] == '.') return false;
    return true;
}

static bool valid_control_endpoint(const char* s) {
    if (!s || !s[0]) return false;
    for (const char* c = s; *c; c++) {
        if (*c == ' ' || *c == '\t' || *c == '\n' || *c == '\r') return false;
    }
    const char* mid = strstr(s, ".control.");
    if (!mid || mid == s) return false;
    const char* act = mid + 9;
    if (!act[0] || strchr(act, '.') != NULL) return false;
    if (s[0] == '.' || mid[-1] == '.' || strstr(s, "..") != NULL) return false;
    return true;
}

static bool validate_binding_file(const char* full_path, const char* owner_label,
                                  char* err, size_t err_cap) {
    char* raw = ewok_read_file(full_path, NULL);
    if (!raw) {
        snprintf(err, err_cap, "cannot read bindings file '%s' for '%s'", full_path, owner_label);
        return false;
    }
    jval_t* doc = jval_parse(raw);
    free(raw);
    if (!doc) {
        snprintf(err, err_cap, "invalid JSON in bindings file '%s'", full_path);
        return false;
    }
    const jval_t* arr = NULL;
    if (doc->type == JVAL_ARRAY) {
        arr = doc;
    } else if (doc->type == JVAL_OBJECT) {
        const jval_t* b = jval_get(doc, "bindings");
        if (b && b->type == JVAL_ARRAY) arr = b;
    }
    if (!arr) {
        snprintf(err, err_cap,
                 "bindings file '%s' must be an array or object with \"bindings\": [...]",
                 full_path);
        jval_free(doc);
        return false;
    }
    int n = jval_arr_len(arr);
    for (int i = 0; i < n; i++) {
        const jval_t* r = jval_arr_get(arr, i);
        if (!r || r->type != JVAL_OBJECT) {
            snprintf(err, err_cap, "bindings file '%s': rule[%d] must be an object", full_path, i);
            jval_free(doc);
            return false;
        }
        const char* from = jval_str(r, "from", "");
        const char* to = jval_str(r, "to", "");
        if (!valid_state_endpoint(from)) {
            snprintf(err, err_cap, "bindings file '%s': rule[%d].from '%s' is invalid",
                     full_path, i, from);
            jval_free(doc);
            return false;
        }
        if (!valid_control_endpoint(to)) {
            snprintf(err, err_cap, "bindings file '%s': rule[%d].to '%s' is invalid",
                     full_path, i, to);
            jval_free(doc);
            return false;
        }
    }
    jval_free(doc);
    return true;
}

bool ewok_registry_validate_graph(const ewok_registry_t* reg,
                                  char* err, size_t err_cap) {
    if (!reg || reg->count == 0) return true;
    int* color = (int*)calloc((size_t)reg->count, sizeof(int));
    if (!color) return false;
    bool ok = true;
    for (int i = 0; i < reg->count; i++) {
        if (color[i] == 0) {
            if (!dfs_check(reg, i, color, err, err_cap)) {
                ok = false;
                break;
            }
        }
    }
    free(color);
    if (!ok) return false;

    /* Validate explicit entity.bindings files and implicit binding.json / bindings.json */
    for (int i = 0; i < reg->count; i++) {
        const ewok_entity_t* e = &reg->items[i];
        if (!e->pkg_dir[0] || !e->bindings[0]) continue;
        if (!safe_rel_pkg_path(e->bindings)) {
            snprintf(err, err_cap, "entity '%s' has unsafe bindings path '%s'", e->id, e->bindings);
            return false;
        }
        char full[384];
        snprintf(full, sizeof(full), "%s/%s", e->pkg_dir, e->bindings);
        if (!ewok_file_exists(full)) {
            snprintf(err, err_cap, "entity '%s' missing bindings file '%s'", e->id, full);
            return false;
        }
        if (!validate_binding_file(full, e->id, err, err_cap)) return false;
    }
    for (int i = 0; i < reg->pkg_count; i++) {
        const ewok_pkg_t* p = &reg->pkgs[i];
        if (!p->dir[0]) continue;
        char b1[320], b2[320];
        snprintf(b1, sizeof(b1), "%s/binding.json", p->dir);
        snprintf(b2, sizeof(b2), "%s/bindings.json", p->dir);
        bool has1 = ewok_file_exists(b1);
        bool has2 = ewok_file_exists(b2);
        if (has1 && has2) {
            snprintf(err, err_cap,
                     "package '%s' has both binding.json and bindings.json; keep one",
                     p->slug);
            return false;
        }
        if (has1 && !validate_binding_file(b1, p->slug, err, err_cap)) return false;
        if (has2 && !validate_binding_file(b2, p->slug, err, err_cap)) return false;
    }
    return true;
}

bool ewok_registry_check_reverse_deps(const ewok_registry_t* reg,
                                      const char* pkg_slug,
                                      char* err, size_t err_cap) {
    for (int i = 0; i < reg->count; i++) {
        const ewok_entity_t* e = &reg->items[i];
        if (slug_in_subtree(e->pkg_slug, pkg_slug)) continue;
        for (int j = 0; j < e->ndepends; j++) {
            int dep_idx = find_entity_idx(reg, e->depends_on[j]);
            if (dep_idx >= 0 && slug_in_subtree(reg->items[dep_idx].pkg_slug, pkg_slug)) {
                snprintf(err, err_cap,
                         "package '%s' is required by '%s' (in package '%s'); pass --force to override",
                         pkg_slug, e->id, e->pkg_slug);
                return false;
            }
        }
    }
    return true;
}
