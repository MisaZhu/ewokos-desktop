/* cmd_pkg.c — Standard npm-compatible Package Manager for EwokOS (/bin/ewok).
 *
 * Protocol: 100% standard npm Registry HTTP API:
 *   GET /-/ping
 *   GET /-/v1/search?text=<q>&size=<n>
 *   GET /<pkg>                      (packument with dist-tags & versions.<v>.dist)
 *   GET /-/v1/entity/<entityId>     (optional fast resolver; falls back to search)
 *   GET /<tarball-url>              (standard .tgz with package/ prefix + SRI sha256)
 *
 * Supports:
 *   - Default Mac host repo via http://10.0.2.2:4873 (serving ~/Documents/ewokos-apps)
 *   - Switching to any external npm/Verdaccio registry (`ewok pkg registry set <url>`)
 *   - Scoped registries (`"@scope": "http://..."` in /etc/desk/pkg.json)
 *   - Local `.tgz` tarball and local directory installation
 *   - Atomic staging (/apps/.staging/<slug>.<pid> -> /apps/<slug>), lockfile
 *     (/etc/desk/packages.lock.json), recursive dependsOn install, and safe uninstall.
 */
#include "ewok.h"
#include "jdom.h"

#include <ctype.h>
#include <dirent.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

#ifdef __ewokos__
#include <desk/client.h>
#endif

/* ---- registry config (/etc/desk/pkg.json) --------------------------------- */

static void strip_trailing_slash(char* s) {
    size_t n = strlen(s);
    while (n > 1 && s[n - 1] == '/') s[--n] = '\0';
}

static void get_registry_for_pkg(const ewok_ctx_t* ctx, const char* pkg_name,
                                 char* out_url, size_t out_cap) {
    if (ctx && ctx->registry_url && ctx->registry_url[0]) {
        snprintf(out_url, out_cap, "%s", ctx->registry_url);
        strip_trailing_slash(out_url);
        return;
    }
    const char* env_reg = getenv("EWOK_REGISTRY");
    if (env_reg && env_reg[0]) {
        snprintf(out_url, out_cap, "%s", env_reg);
        strip_trailing_slash(out_url);
        return;
    }

    snprintf(out_url, out_cap, "%s", EWOK_DEFAULT_REGISTRY);
    jval_t* cfg = jval_parse_file(EWOK_PKG_CONF_PATH);
    if (!cfg) return;

    const char* def = jval_str(cfg, "registry", EWOK_DEFAULT_REGISTRY);
    snprintf(out_url, out_cap, "%s", def);

    /* Check scoped registry override if pkg_name starts with @scope/ */
    if (pkg_name && pkg_name[0] == '@') {
        const char* slash = strchr(pkg_name, '/');
        if (slash && (size_t)(slash - pkg_name) < 64) {
            char scope[64];
            size_t sl = (size_t)(slash - pkg_name);
            memcpy(scope, pkg_name, sl);
            scope[sl] = '\0';
            const jval_t* regs = jval_get(cfg, "registries");
            const char* scoped = jval_str(regs, scope, NULL);
            if (scoped && scoped[0]) {
                snprintf(out_url, out_cap, "%s", scoped);
            }
        }
    }
    jval_free(cfg);
    strip_trailing_slash(out_url);
}

static bool save_default_registry(const char* new_url) {
    char clean[320];
    snprintf(clean, sizeof(clean), "%s", new_url);
    strip_trailing_slash(clean);

    jval_t* cfg = jval_parse_file(EWOK_PKG_CONF_PATH);
    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_puts(&jb, "{\n  \"registry\": ");
    jbuf_json_str(&jb, clean);
    const jval_t* regs = cfg ? jval_get(cfg, "registries") : NULL;
    if (regs && regs->raw) {
        jbuf_puts(&jb, ",\n  \"registries\": ");
        jbuf_putn(&jb, regs->raw, regs->raw_len);
    }
    jbuf_puts(&jb, "\n}\n");
    jval_free(cfg);

    (void)ewok_mkdir_p("/etc/desk", 0755);
    bool ok = ewok_write_file(EWOK_PKG_CONF_PATH, jb.data, jb.len);
    jbuf_free(&jb);
    return ok;
}

/* ---- lockfile (/etc/desk/packages.lock.json) ------------------------------ */

typedef struct {
    char name[96];
    char version[32];
    char slug[128];
    char registry[256];
    char resolved[384];
    char integrity[128];
    bool builtin;
} lock_entry_t;

typedef struct {
    lock_entry_t* items;
    int           count;
    int           cap;
} lockfile_t;

static void lock_free(lockfile_t* lf) {
    free(lf->items);
    memset(lf, 0, sizeof(*lf));
}

static void lock_upsert(lockfile_t* lf, const lock_entry_t* e) {
    for (int i = 0; i < lf->count; i++) {
        if (strcmp(lf->items[i].slug, e->slug) == 0 ||
            strcmp(lf->items[i].name, e->name) == 0) {
            lf->items[i] = *e;
            return;
        }
    }
    if (lf->count >= lf->cap) {
        int ncap = lf->cap ? lf->cap * 2 : 16;
        lock_entry_t* ni = (lock_entry_t*)realloc(lf->items, (size_t)ncap * sizeof(lock_entry_t));
        if (!ni) return;
        lf->items = ni;
        lf->cap = ncap;
    }
    lf->items[lf->count++] = *e;
}

static void lock_remove(lockfile_t* lf, const char* slug) {
    for (int i = 0; i < lf->count; i++) {
        if (strcmp(lf->items[i].slug, slug) == 0) {
            for (int j = i + 1; j < lf->count; j++) lf->items[j - 1] = lf->items[j];
            lf->count--;
            return;
        }
    }
}

static bool slug_matches_subtree(const char* candidate, const char* target) {
    if (strcmp(candidate, target) == 0) return true;
    size_t n = strlen(target);
    return strncmp(candidate, target, n) == 0 && candidate[n] == '/';
}

static const lock_entry_t* lock_find_by_slug(const lockfile_t* lf, const char* slug) {
    for (int i = 0; i < lf->count; i++) {
        if (strcmp(lf->items[i].slug, slug) == 0) return &lf->items[i];
    }
    /* Fractal nested entity (e.g. "notes/notes-skill") inherits its enclosing cluster lock entry */
    const char* slash = strchr(slug, '/');
    if (slash && (size_t)(slash - slug) < 128) {
        char parent[128];
        size_t n = (size_t)(slash - slug);
        memcpy(parent, slug, n);
        parent[n] = '\0';
        for (int i = 0; i < lf->count; i++) {
            if (strcmp(lf->items[i].slug, parent) == 0) return &lf->items[i];
        }
    }
    return NULL;
}

static void lock_load(lockfile_t* lf) {
    memset(lf, 0, sizeof(*lf));
    jval_t* doc = jval_parse_file(EWOK_PKG_LOCK_PATH);
    if (!doc) return;
    const jval_t* pkgs = jval_get(doc, "packages");
    if (pkgs && pkgs->type == JVAL_OBJECT) {
        for (int i = 0; i < pkgs->count; i++) {
            const jval_t* v = pkgs->pairs[i].val;
            if (!v || v->type != JVAL_OBJECT) continue;
            lock_entry_t e;
            memset(&e, 0, sizeof(e));
            snprintf(e.name, sizeof(e.name), "%s", jval_str(v, "name", pkgs->pairs[i].key));
            snprintf(e.version, sizeof(e.version), "%s", jval_str(v, "version", "0.0.0"));
            snprintf(e.slug, sizeof(e.slug), "%s", jval_str(v, "slug", ""));
            snprintf(e.registry, sizeof(e.registry), "%s", jval_str(v, "registry", ""));
            snprintf(e.resolved, sizeof(e.resolved), "%s", jval_str(v, "resolved", ""));
            snprintf(e.integrity, sizeof(e.integrity), "%s", jval_str(v, "integrity", ""));
            e.builtin = jval_bool(v, "builtin", false);
            lock_upsert(lf, &e);
        }
    }
    jval_free(doc);
}

static bool lock_save(const lockfile_t* lf) {
    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_puts(&jb, "{\n  \"lockfileVersion\": 1,\n  \"packages\": {\n");
    for (int i = 0; i < lf->count; i++) {
        const lock_entry_t* e = &lf->items[i];
        if (i > 0) jbuf_puts(&jb, ",\n");
        jbuf_puts(&jb, "    ");
        jbuf_json_str(&jb, e->name);
        jbuf_puts(&jb, ": {");
        jbuf_json_kv_str(&jb, "name", e->name, false);
        jbuf_json_kv_str(&jb, "version", e->version, true);
        jbuf_json_kv_str(&jb, "slug", e->slug, true);
        jbuf_json_kv_str(&jb, "registry", e->registry, true);
        jbuf_json_kv_str(&jb, "resolved", e->resolved, true);
        jbuf_json_kv_str(&jb, "integrity", e->integrity, true);
        jbuf_json_kv_bool(&jb, "builtin", e->builtin, true);
        jbuf_putc(&jb, '}');
    }
    jbuf_puts(&jb, "\n  }\n}\n");
    (void)ewok_mkdir_p("/etc/desk", 0755);
    bool ok = ewok_write_file(EWOK_PKG_LOCK_PATH, jb.data, jb.len);
    jbuf_free(&jb);
    return ok;
}

/* Derive safe directory slug under /apps/ from npm package name:
 * "@ewok/clock" -> "clock", "@acme/weather-pro" -> "acme-weather-pro", "notes" -> "notes" */
static void derive_pkg_slug(const char* pkg_name, char* out, size_t out_cap) {
    const char* src = pkg_name;
    if (strncmp(src, "@ewok/", 6) == 0) {
        src += 6;
    } else if (src[0] == '@') {
        src += 1;
    }
    size_t o = 0;
    for (; *src && o + 1 < out_cap; src++) {
        unsigned char c = (unsigned char)*src;
        if (isalnum(c) || c == '-' || c == '_') {
            out[o++] = (char)tolower(c);
        } else if (c == '/' || c == '.') {
            out[o++] = '-';
        }
    }
    if (o == 0 && out_cap > 3) {
        strcpy(out, "pkg");
    } else {
        out[o] = '\0';
    }
}

/* Parse spec like "@ewok/clock@1.2.0" or "clock@latest" -> name + optional version */
static void split_pkg_spec(const char* spec, char* name_out, size_t name_cap,
                           char* ver_out, size_t ver_cap) {
    ver_out[0] = '\0';
    const char* at = NULL;
    if (spec[0] == '@') {
        const char* slash = strchr(spec, '/');
        if (slash) at = strchr(slash + 1, '@');
    } else {
        at = strchr(spec, '@');
    }
    if (at) {
        size_t nl = (size_t)(at - spec);
        if (nl >= name_cap) nl = name_cap - 1;
        memcpy(name_out, spec, nl);
        name_out[nl] = '\0';
        snprintf(ver_out, ver_cap, "%s", at + 1);
    } else {
        snprintf(name_out, name_cap, "%s", spec);
    }
}

/* Fetch standard npm packument `GET <registry>/<encoded-pkg>`.
 * Also handles short names (`clock` -> `@ewok/clock`) and entity IDs (`os.widget.Clock`)! */
static jval_t* fetch_packument(const ewok_ctx_t* ctx, const char* raw_name,
                               char* resolved_reg, size_t reg_cap,
                               char* err, size_t err_cap) {
    get_registry_for_pkg(ctx, raw_name, resolved_reg, reg_cap);

    char pkg_name[128];
    snprintf(pkg_name, sizeof(pkg_name), "%s", raw_name);

    /* If raw_name looks like an entity ID (e.g. os.widget.Clock), ask registry resolver first */
    if (strncmp(raw_name, "os.", 3) == 0) {
        char enc[192], url[512];
        ewok_url_encode_component(raw_name, enc, sizeof(enc));
        snprintf(url, sizeof(url), "%s/-/v1/entity/%s", resolved_reg, enc);
        ewok_http_resp_t r;
        if (ewok_http_get(url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 6000, &r)) {
            if (r.status == 200 && r.body) {
                jval_t* doc = jval_parse((const char*)r.body);
                const char* mapped = doc ? jval_str(doc, "package", NULL) : NULL;
                if (mapped && mapped[0]) {
                    snprintf(pkg_name, sizeof(pkg_name), "%s", mapped);
                }
                jval_free(doc);
            }
            ewok_http_resp_free(&r);
        }
    }

    char enc[256], url[640];
    ewok_url_encode_component(pkg_name, enc, sizeof(enc));
    snprintf(url, sizeof(url), "%s/%s", resolved_reg, enc);

    ewok_http_resp_t resp;
    if (!ewok_http_get(url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 8000, &resp)) {
        snprintf(err, err_cap, "registry request failed (%s): %s", url, resp.error);
        ewok_http_resp_free(&resp);
        return NULL;
    }

    /* If unscoped short name got 404, retry as @ewok/<name>, then entity/shortId resolver */
    if (resp.status == 404 && pkg_name[0] != '@' && strchr(pkg_name, '/') == NULL) {
        ewok_http_resp_free(&resp);
        char scoped[160];
        snprintf(scoped, sizeof(scoped), "@ewok/%s", pkg_name);
        ewok_url_encode_component(scoped, enc, sizeof(enc));
        snprintf(url, sizeof(url), "%s/%s", resolved_reg, enc);
        if (!ewok_http_get(url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 8000, &resp)) {
            snprintf(err, err_cap, "registry request failed (%s): %s", url, resp.error);
            ewok_http_resp_free(&resp);
            return NULL;
        }
        if (resp.status == 404) {
            ewok_http_resp_free(&resp);
            ewok_url_encode_component(raw_name, enc, sizeof(enc));
            snprintf(url, sizeof(url), "%s/-/v1/entity/%s", resolved_reg, enc);
            ewok_http_resp_t er;
            if (ewok_http_get(url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 6000, &er)) {
                if (er.status == 200 && er.body) {
                    jval_t* edoc = jval_parse((const char*)er.body);
                    const char* mapped = edoc ? jval_str(edoc, "package", NULL) : NULL;
                    if (mapped && mapped[0]) {
                        ewok_url_encode_component(mapped, enc, sizeof(enc));
                        snprintf(url, sizeof(url), "%s/%s", resolved_reg, enc);
                        ewok_http_resp_free(&er);
                        jval_free(edoc);
                        if (!ewok_http_get(url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 8000, &resp)) {
                            snprintf(err, err_cap, "registry request failed (%s): %s", url, resp.error);
                            ewok_http_resp_free(&resp);
                            return NULL;
                        }
                    } else {
                        jval_free(edoc);
                        ewok_http_resp_free(&er);
                        memset(&resp, 0, sizeof(resp));
                        resp.status = 404;
                    }
                } else {
                    ewok_http_resp_free(&er);
                    memset(&resp, 0, sizeof(resp));
                    resp.status = 404;
                }
            } else {
                ewok_http_resp_free(&er);
                memset(&resp, 0, sizeof(resp));
                resp.status = 404;
            }
        }
    }

    if (resp.status != 200) {
        snprintf(err, err_cap, "package '%s' not found on %s (HTTP %d)",
                 raw_name, resolved_reg, resp.status);
        ewok_http_resp_free(&resp);
        return NULL;
    }

    jval_t* packument = jval_parse((const char*)resp.body);
    ewok_http_resp_free(&resp);
    if (!packument || packument->type != JVAL_OBJECT) {
        snprintf(err, err_cap, "invalid JSON packument from %s", url);
        jval_free(packument);
        return NULL;
    }
    return packument;
}

static bool is_builtin_pkg(const lockfile_t* lf, const char* slug) {
    const lock_entry_t* le = lock_find_by_slug(lf, slug);
    if (le) return le->builtin;
    /* Packages present in /apps without a lockfile entry were baked into the rootfs image */
    return true;
}

static void close_windows_for_pkg(const ewok_registry_t* reg, const char* slug) {
    int32_t pids[32];
    int npids = 0;

#ifdef __ewokos__
    desk_conn_t* dc = desk_connect(NULL);
#endif
    for (int i = 0; i < reg->count; i++) {
        if (!slug_matches_subtree(reg->items[i].pkg_slug, slug)) continue;
        int cnt = 0;
        char* json = ewok_ctrl_list_instances_json(NULL, reg->items[i].id, NULL, &cnt);
        if (cnt > 0 && json) {
            jval_t* arr = jval_parse(json);
            int n = jval_arr_len(arr);
            for (int k = 0; k < n; k++) {
                const jval_t* it = jval_arr_get(arr, k);
                int32_t wid = (int32_t)jval_int(it, "winId", -1);
                int32_t pid = (int32_t)jval_int(it, "pid", -1);
#ifdef __ewokos__
                if (dc && wid >= 0) (void)desk_win_request_close(dc, wid);
#else
                (void)wid;
#endif
                if (pid > 0 && npids < 32) {
                    bool seen = false;
                    for (int m = 0; m < npids; m++) {
                        if (pids[m] == pid) { seen = true; break; }
                    }
                    if (!seen) pids[npids++] = pid;
                }
            }
            jval_free(arr);
        }
        free(json);
    }
#ifdef __ewokos__
    if (dc) desk_disconnect(dc);
#endif

    if (npids == 0) return;

    /* Wait up to 250ms for graceful shutdown */
    for (int step = 0; step < 10; step++) {
        bool any_alive = false;
        for (int i = 0; i < npids; i++) {
            if (ewok_pid_alive(pids[i])) { any_alive = true; break; }
        }
        if (!any_alive) return;
        ewok_sleep_ms(25);
    }

    /* Force-terminate lingering processes (e.g. frameless desktop widgets) */
    for (int i = 0; i < npids; i++) {
        if (ewok_pid_alive(pids[i])) {
            (void)kill(pids[i], SIGKILL);
        }
    }
    for (int step = 0; step < 12; step++) {
        bool any_alive = false;
        for (int i = 0; i < npids; i++) {
            if (ewok_pid_alive(pids[i])) { any_alive = true; break; }
        }
        if (!any_alive) break;
        ewok_sleep_ms(25);
    }
    for (int i = 0; i < npids; i++) {
        char spath[128];
        snprintf(spath, sizeof(spath), "%s/state.%d.json", EWOK_CTRL_DIR, (int)pids[i]);
        (void)unlink(spath);
    }
}

/* ---- Core install worker (supports recursive dependsOn) ------------------- */

static int install_one_recursive(const ewok_ctx_t* ctx, const char* spec,
                                 int depth, jbuf_t* installed_arr, int* installed_count,
                                 char* err_code, size_t err_code_cap,
                                 char* err_msg, size_t err_msg_cap) {
    if (depth > 8) {
        snprintf(err_code, err_code_cap, "dep_depth_exceeded");
        snprintf(err_msg, err_msg_cap, "dependency recursion limit exceeded while installing '%s'", spec);
        return EWOK_EXIT_RUNTIME;
    }

    char stage_dir[256];
    snprintf(stage_dir, sizeof(stage_dir), "%s/stage_%d_%d_%llu",
             EWOK_STAGING_DIR, (int)getpid(), depth, (unsigned long long)ewok_now_ms());
    (void)ewok_rm_rf(stage_dir);

    char resolved_reg[256] = {0};
    char resolved_url[384] = {0};
    char integrity[128] = {0};
    bool from_local = false;

    /* 1) Local directory or local .tgz tarball */
    if (ewok_dir_exists(spec)) {
        from_local = true;
        snprintf(resolved_url, sizeof(resolved_url), "file:%s", spec);
        if (!ewok_copy_dir(spec, stage_dir)) {
            snprintf(err_code, err_code_cap, "io_error");
            snprintf(err_msg, err_msg_cap, "failed to copy local directory '%s'", spec);
            return EWOK_EXIT_RUNTIME;
        }
    } else if (ewok_file_exists(spec)) {
        from_local = true;
        snprintf(resolved_url, sizeof(resolved_url), "file:%s", spec);
        char terr[192] = {0};
        if (!ewok_extract_tgz_file(spec, stage_dir, true, terr, sizeof(terr))) {
            (void)ewok_rm_rf(stage_dir);
            snprintf(err_code, err_code_cap, "extract_failed");
            snprintf(err_msg, err_msg_cap, "%s", terr);
            return EWOK_EXIT_RUNTIME;
        }
    } else {
        /* 2) Standard npm Registry HTTP protocol */
        char req_name[128], req_ver[48];
        split_pkg_spec(spec, req_name, sizeof(req_name), req_ver, sizeof(req_ver));

        char ferr[256] = {0};
        jval_t* pack = fetch_packument(ctx, req_name, resolved_reg, sizeof(resolved_reg),
                                       ferr, sizeof(ferr));
        if (!pack) {
            snprintf(err_code, err_code_cap, "registry_error");
            snprintf(err_msg, err_msg_cap, "%s", ferr);
            return EWOK_EXIT_RUNTIME;
        }

        const jval_t* dist_tags = jval_get(pack, "dist-tags");
        const char* ver = req_ver[0] ? req_ver : jval_str(dist_tags, "latest", NULL);
        if (ver && strcmp(ver, "latest") == 0) {
            ver = jval_str(dist_tags, "latest", NULL);
        }
        const jval_t* versions = jval_get(pack, "versions");
        const jval_t* ver_obj = ver ? jval_get(versions, ver) : NULL;
        if (!ver_obj) {
            snprintf(err_code, err_code_cap, "version_not_found");
            snprintf(err_msg, err_msg_cap, "version '%s' not found for package '%s'",
                     ver ? ver : "(latest)", req_name);
            jval_free(pack);
            return EWOK_EXIT_RUNTIME;
        }

        const jval_t* dist = jval_get(ver_obj, "dist");
        const char* tarball = jval_str(dist, "tarball", NULL);
        const char* sri = jval_str(dist, "integrity", "");
        if (!tarball || !tarball[0]) {
            snprintf(err_code, err_code_cap, "invalid_packument");
            snprintf(err_msg, err_msg_cap, "packument for '%s@%s' missing dist.tarball",
                     req_name, ver);
            jval_free(pack);
            return EWOK_EXIT_RUNTIME;
        }

        snprintf(resolved_url, sizeof(resolved_url), "%s", tarball);
        snprintf(integrity, sizeof(integrity), "%s", sri);
        jval_free(pack);

        ewok_http_resp_t tresp;
        if (!ewok_http_get(resolved_url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 15000, &tresp)) {
            snprintf(err_code, err_code_cap, "download_failed");
            snprintf(err_msg, err_msg_cap, "failed to download '%s': %s",
                     resolved_url, tresp.error);
            ewok_http_resp_free(&tresp);
            return EWOK_EXIT_RUNTIME;
        }
        if (tresp.status != 200 || !tresp.body || tresp.body_len == 0) {
            snprintf(err_code, err_code_cap, "download_failed");
            snprintf(err_msg, err_msg_cap, "tarball download failed (%s, HTTP %d)",
                     resolved_url, tresp.status);
            ewok_http_resp_free(&tresp);
            return EWOK_EXIT_RUNTIME;
        }

        /* Verify SHA-256 SRI integrity */
        if (integrity[0] && !ewok_verify_integrity(tresp.body, tresp.body_len, integrity)) {
            char actual[80];
            ewok_sha256_sri(tresp.body, tresp.body_len, actual, sizeof(actual));
            snprintf(err_code, err_code_cap, "integrity_mismatch");
            snprintf(err_msg, err_msg_cap,
                     "integrity check failed for '%s': expected %s, got %s",
                     spec, integrity, actual);
            ewok_http_resp_free(&tresp);
            return EWOK_EXIT_RUNTIME;
        }
        if (!integrity[0]) {
            ewok_sha256_sri(tresp.body, tresp.body_len, integrity, sizeof(integrity));
        }

        char terr[192] = {0};
        bool ok = ewok_extract_tgz_mem(tresp.body, tresp.body_len, stage_dir, true,
                                       terr, sizeof(terr));
        ewok_http_resp_free(&tresp);
        if (!ok) {
            (void)ewok_rm_rf(stage_dir);
            snprintf(err_code, err_code_cap, "extract_failed");
            snprintf(err_msg, err_msg_cap, "%s", terr);
            return EWOK_EXIT_RUNTIME;
        }
    }

    /* 3) Validate staged package.json */
    char pkg_json_path[320];
    snprintf(pkg_json_path, sizeof(pkg_json_path), "%s/package.json", stage_dir);
    jval_t* manifest = jval_parse_file(pkg_json_path);
    if (!manifest || manifest->type != JVAL_OBJECT) {
        (void)ewok_rm_rf(stage_dir);
        snprintf(err_code, err_code_cap, "invalid_package");
        snprintf(err_msg, err_msg_cap, "staged package '%s' is missing a valid package.json", spec);
        jval_free(manifest);
        return EWOK_EXIT_RUNTIME;
    }

    const char* pkg_name = jval_str(manifest, "name", "");
    const char* pkg_ver  = jval_str(manifest, "version", "0.0.0");
    if (!pkg_name[0]) {
        (void)ewok_rm_rf(stage_dir);
        snprintf(err_code, err_code_cap, "invalid_package");
        snprintf(err_msg, err_msg_cap, "package.json missing required 'name' field");
        jval_free(manifest);
        return EWOK_EXIT_RUNTIME;
    }

    char slug[128];
    derive_pkg_slug(pkg_name, slug, sizeof(slug));

    /* Collect root + nested fractal manifests (`stage_dir/package.json` and
     * `stage_dir/<sub-entity>/package.json`) so entry checks and internal `dependsOn`
     * resolution work seamlessly across fractal clusters. */
    jval_t* staged_docs[64];
    char    staged_dirs[64][320];
    int     ndocs = 0;
    staged_docs[ndocs] = manifest;
    snprintf(staged_dirs[ndocs], sizeof(staged_dirs[ndocs]), "%s", stage_dir);
    ndocs++;

    DIR* sd = opendir(stage_dir);
    if (sd) {
        struct dirent* de;
        while ((de = readdir(sd)) != NULL && ndocs < 64) {
            if (de->d_name[0] == '.') continue;
            if (strcmp(de->d_name, "node_modules") == 0 ||
                strcmp(de->d_name, "assets") == 0 ||
                strcmp(de->d_name, "references") == 0 ||
                strcmp(de->d_name, "scripts") == 0 ||
                strcmp(de->d_name, "res") == 0) continue;
            char sub_dir[320], sub_pj[384];
            snprintf(sub_dir, sizeof(sub_dir), "%s/%s", stage_dir, de->d_name);
            snprintf(sub_pj, sizeof(sub_pj), "%s/package.json", sub_dir);
            if (!ewok_file_exists(sub_pj)) continue;
            jval_t* sub_doc = jval_parse_file(sub_pj);
            if (!sub_doc || sub_doc->type != JVAL_OBJECT) {
                jval_free(sub_doc);
                closedir(sd);
                for (int d = 0; d < ndocs; d++) jval_free(staged_docs[d]);
                (void)ewok_rm_rf(stage_dir);
                snprintf(err_code, err_code_cap, "invalid_package");
                snprintf(err_msg, err_msg_cap, "invalid nested package.json in '%s'", de->d_name);
                return EWOK_EXIT_RUNTIME;
            }
            staged_docs[ndocs] = sub_doc;
            snprintf(staged_dirs[ndocs], sizeof(staged_dirs[ndocs]), "%s", sub_dir);
            ndocs++;
        }
        closedir(sd);
    }

    /* Gather all entity IDs provided anywhere within this staged package cluster */
    char self_ids[128][96];
    char self_types[128][16];
    int  nself = 0;
    for (int d = 0; d < ndocs; d++) {
        const jval_t* ents = jval_get(staged_docs[d], "entities");
        int ne_doc = jval_arr_len(ents);
        for (int i = 0; i < ne_doc && nself < 128; i++) {
            const jval_t* eo = jval_arr_get(ents, i);
            const char* eid = jval_str(eo, "id", "");
            const char* etype = jval_str(eo, "type", "");
            if (eid[0]) {
                snprintf(self_ids[nself], sizeof(self_ids[nself]), "%s", eid);
                snprintf(self_types[nself], sizeof(self_types[nself]), "%s", etype);
                nself++;
            }
        }
    }

    /* Collect entity dependsOn so we can install missing external dependencies first */
    char missing_deps[EWOK_MAX_DEPS][96];
    int nmissing = 0;
    int total_entities = nself;

    ewok_registry_t cur_reg;
    ewok_registry_init(&cur_reg);
    ewok_registry_scan(&cur_reg, NULL);

    for (int d = 0; d < ndocs; d++) {
        const jval_t* ents = jval_get(staged_docs[d], "entities");
        int ne_doc = jval_arr_len(ents);
        for (int i = 0; i < ne_doc; i++) {
            const jval_t* eo = jval_arr_get(ents, i);
            const char* etype = jval_str(eo, "type", "");
            const char* eid = jval_str(eo, "id", "");
            const char* entry = jval_str(eo, "entry", "");
            if (entry[0]) {
                char ep[448];
                snprintf(ep, sizeof(ep), "%s/%s", staged_dirs[d], entry);
                if (!ewok_file_exists(ep)) {
                    for (int k = 0; k < ndocs; k++) jval_free(staged_docs[k]);
                    (void)ewok_rm_rf(stage_dir);
                    snprintf(err_code, err_code_cap, "invalid_package");
                    snprintf(err_msg, err_msg_cap,
                             "entity '%s' entry file '%s' missing in package", eid, entry);
                    ewok_registry_free(&cur_reg);
                    return EWOK_EXIT_RUNTIME;
                }
            }
            /* Check dependsOn (and optionalDependsOn when --with-optional) */
            for (int phase = 0; phase < (ctx->with_optional ? 2 : 1); phase++) {
                const jval_t* darr = jval_get(eo, phase == 0 ? "dependsOn" : "optionalDependsOn");
                int nd = jval_arr_len(darr);
                for (int j = 0; j < nd; j++) {
                    const jval_t* di = jval_arr_get(darr, j);
                    if (!di || di->type != JVAL_STR || !di->sval[0]) continue;

                    /* Check if provided inside this same staged fractal cluster */
                    bool in_self = false;
                    for (int k = 0; k < nself; k++) {
                        if (strcmp(self_ids[k], di->sval) == 0) {
                            if (strcmp(etype, "widget") == 0 && strcmp(self_types[k], "app") == 0) {
                                for (int m = 0; m < ndocs; m++) jval_free(staged_docs[m]);
                                (void)ewok_rm_rf(stage_dir);
                                snprintf(err_code, err_code_cap, "forbidden_dependency");
                                snprintf(err_msg, err_msg_cap,
                                         "widget '%s' cannot depend on app '%s'", eid, self_ids[k]);
                                ewok_registry_free(&cur_reg);
                                return EWOK_EXIT_RUNTIME;
                            }
                            in_self = true;
                            break;
                        }
                    }
                    if (in_self) continue;

                    const ewok_entity_t* existing = ewok_registry_find(&cur_reg, di->sval, NULL);
                    if (existing) {
                        if (strcmp(etype, "widget") == 0 && strcmp(existing->type, "app") == 0) {
                            for (int m = 0; m < ndocs; m++) jval_free(staged_docs[m]);
                            (void)ewok_rm_rf(stage_dir);
                            snprintf(err_code, err_code_cap, "forbidden_dependency");
                            snprintf(err_msg, err_msg_cap,
                                     "widget '%s' cannot depend on app '%s'", eid, existing->id);
                            ewok_registry_free(&cur_reg);
                            return EWOK_EXIT_RUNTIME;
                        }
                        continue;
                    }
                    bool dup = false;
                    for (int m = 0; m < nmissing; m++) {
                        if (strcmp(missing_deps[m], di->sval) == 0) { dup = true; break; }
                    }
                    if (!dup && nmissing < EWOK_MAX_DEPS) {
                        snprintf(missing_deps[nmissing++], 96, "%s", di->sval);
                    }
                }
            }
        }
    }
    ewok_registry_free(&cur_reg);
    /* Free nested sub-manifests now (keep root `manifest` for name/ver strings until return) */
    for (int d = 1; d < ndocs; d++) jval_free(staged_docs[d]);

    /* Recursively install missing entity dependencies before promoting this package */
    if (!from_local) {
        for (int i = 0; i < nmissing; i++) {
            int drc = install_one_recursive(ctx, missing_deps[i], depth + 1,
                                            installed_arr, installed_count,
                                            err_code, err_code_cap, err_msg, err_msg_cap);
            if (drc != EWOK_EXIT_OK) {
                (void)ewok_rm_rf(stage_dir);
                jval_free(manifest);
                return drc;
            }
        }
    }

    /* 4) Atomic swap into /apps/<slug> */
    char final_dir[256], backup_dir[256];
    snprintf(final_dir, sizeof(final_dir), "%s/%s", EWOK_APPS_DIR, slug);
    snprintf(backup_dir, sizeof(backup_dir), "%s/bak_%s_%d",
             EWOK_STAGING_DIR, slug, (int)getpid());
    (void)ewok_rm_rf(backup_dir);

    bool had_prev = ewok_dir_exists(final_dir);
    if (had_prev) {
        if (rename(final_dir, backup_dir) != 0) {
            /* Cross-device or ramfsd fallback: delete and move */
            if (!ewok_rm_rf(final_dir)) {
                (void)ewok_rm_rf(stage_dir);
                snprintf(err_code, err_code_cap, "io_error");
                snprintf(err_msg, err_msg_cap, "failed to replace existing '%s'", final_dir);
                jval_free(manifest);
                return EWOK_EXIT_RUNTIME;
            }
            had_prev = false;
        }
    }

    if (rename(stage_dir, final_dir) != 0) {
        if (!ewok_copy_dir(stage_dir, final_dir)) {
            if (had_prev) (void)rename(backup_dir, final_dir);
            (void)ewok_rm_rf(stage_dir);
            snprintf(err_code, err_code_cap, "io_error");
            snprintf(err_msg, err_msg_cap, "failed to commit package to '%s'", final_dir);
            jval_free(manifest);
            return EWOK_EXIT_RUNTIME;
        }
        (void)ewok_rm_rf(stage_dir);
    }

    /* 5) Validate complete entity graph post-install; rollback on violation */
    ewok_registry_t post_reg;
    ewok_registry_init(&post_reg);
    ewok_registry_scan(&post_reg, NULL);
    char gerr[256] = {0};
    if (!ewok_registry_validate_graph(&post_reg, gerr, sizeof(gerr))) {
        (void)ewok_rm_rf(final_dir);
        if (had_prev) (void)rename(backup_dir, final_dir);
        ewok_registry_free(&post_reg);
        jval_free(manifest);
        snprintf(err_code, err_code_cap, "graph_invalid");
        snprintf(err_msg, err_msg_cap, "install rolled back: %s", gerr);
        return EWOK_EXIT_RUNTIME;
    }
    ewok_registry_free(&post_reg);
    if (had_prev) (void)ewok_rm_rf(backup_dir);

    /* 6) Update lockfile */
    lockfile_t lf;
    lock_load(&lf);
    lock_entry_t le;
    memset(&le, 0, sizeof(le));
    snprintf(le.name, sizeof(le.name), "%s", pkg_name);
    snprintf(le.version, sizeof(le.version), "%s", pkg_ver);
    snprintf(le.slug, sizeof(le.slug), "%s", slug);
    snprintf(le.registry, sizeof(le.registry), "%s",
             from_local ? "local" : resolved_reg);
    snprintf(le.resolved, sizeof(le.resolved), "%s", resolved_url);
    snprintf(le.integrity, sizeof(le.integrity), "%s", integrity);
    le.builtin = false;
    lock_upsert(&lf, &le);
    (void)lock_save(&lf);
    lock_free(&lf);

    /* Append record to result array */
    if (*installed_count > 0) jbuf_putc(installed_arr, ',');
    jbuf_putc(installed_arr, '{');
    jbuf_json_kv_str(installed_arr, "name", pkg_name, false);
    jbuf_json_kv_str(installed_arr, "version", pkg_ver, true);
    jbuf_json_kv_str(installed_arr, "slug", slug, true);
    jbuf_json_kv_str(installed_arr, "dir", final_dir, true);
    jbuf_json_kv_str(installed_arr, "integrity", integrity, true);
    jbuf_json_kv_int(installed_arr, "entities", total_entities, true);
    jbuf_putc(installed_arr, '}');
    (*installed_count)++;

    jval_free(manifest);
    return EWOK_EXIT_OK;
}

/* ---- Public pkg command handlers ------------------------------------------ */

int cmd_pkg_list(const ewok_ctx_t* ctx) {
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);
    lockfile_t lf;
    lock_load(&lf);

    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '[');

    const char* hdrs[] = { "PACKAGE", "VERSION", "SLUG", "ENTITIES", "SOURCE" };
    ewok_tbl_t tbl;
    ewok_tbl_init(&tbl, 5, hdrs);

    for (int i = 0; i < reg.pkg_count; i++) {
        const ewok_pkg_t* p = &reg.pkgs[i];
        const lock_entry_t* le = lock_find_by_slug(&lf, p->slug);
        bool builtin = is_builtin_pkg(&lf, p->slug);
        const char* source = builtin ? "builtin" : (le && le->registry[0] ? le->registry : "installed");

        if (i > 0) jbuf_putc(&jb, ',');
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "name", p->name, false);
        jbuf_json_kv_str(&jb, "version", p->version, true);
        jbuf_json_kv_str(&jb, "slug", p->slug, true);
        jbuf_json_kv_str(&jb, "dir", p->dir, true);
        jbuf_json_kv_int(&jb, "entities", p->entity_count, true);
        jbuf_json_kv_bool(&jb, "builtin", builtin, true);
        jbuf_json_kv_str(&jb, "source", source, true);
        if (le && le->integrity[0]) {
            jbuf_json_kv_str(&jb, "integrity", le->integrity, true);
        }
        jbuf_putc(&jb, '}');

        char ec[16];
        snprintf(ec, sizeof(ec), "%d", p->entity_count);
        const char* row[] = { p->name, p->version, p->slug, ec, source };
        ewok_tbl_add_row(&tbl, row);
    }
    jbuf_putc(&jb, ']');

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else if (reg.pkg_count == 0) {
        printf("(no packages installed)\n");
    } else {
        ewok_tbl_print(&tbl, stdout);
    }

    ewok_tbl_free(&tbl);
    jbuf_free(&jb);
    lock_free(&lf);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_pkg_search(const ewok_ctx_t* ctx) {
    const char* query = (ctx->npos >= 1) ? ctx->pos[0] : "";
    char reg_url[256];
    get_registry_for_pkg(ctx, NULL, reg_url, sizeof(reg_url));

    char enc[256], url[640];
    ewok_url_encode_component(query, enc, sizeof(enc));
    snprintf(url, sizeof(url), "%s/-/v1/search?text=%s&size=25", reg_url, enc);

    ewok_http_resp_t resp;
    if (!ewok_http_get(url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 6000, &resp)) {
        char msg[320];
        snprintf(msg, sizeof(msg), "search failed (%s): %s", url, resp.error);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "registry_unreachable", msg, NULL);
        ewok_http_resp_free(&resp);
        return EWOK_EXIT_RUNTIME;
    }
    if (resp.status != 200 || !resp.body) {
        char msg[256];
        snprintf(msg, sizeof(msg), "registry returned HTTP %d for search", resp.status);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "registry_error", msg, NULL);
        ewok_http_resp_free(&resp);
        return EWOK_EXIT_RUNTIME;
    }

    jval_t* doc = jval_parse((const char*)resp.body);
    ewok_http_resp_free(&resp);
    if (!doc) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "invalid_response",
                      "malformed JSON from registry search", NULL);
        return EWOK_EXIT_RUNTIME;
    }

    const jval_t* objs = jval_get(doc, "objects");
    int n = jval_arr_len(objs);

    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '[');

    const char* hdrs[] = { "PACKAGE", "VERSION", "ENTITIES", "DESCRIPTION" };
    ewok_tbl_t tbl;
    ewok_tbl_init(&tbl, 4, hdrs);

    for (int i = 0; i < n; i++) {
        const jval_t* item = jval_arr_get(objs, i);
        const jval_t* pk = jval_get(item, "package");
        if (!pk) continue;
        const char* name = jval_str(pk, "name", "");
        const char* ver  = jval_str(pk, "version", "");
        const char* desc = jval_str(pk, "description", "");
        const jval_t* ents = jval_get(pk, "entities");

        if (i > 0) jbuf_putc(&jb, ',');
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "name", name, false);
        jbuf_json_kv_str(&jb, "version", ver, true);
        jbuf_json_kv_str(&jb, "description", desc, true);
        if (ents && ents->raw) {
            jbuf_json_kv_raw(&jb, "entities", ents->raw ? "" : "[]", true);
            /* Replace empty with exact slice */
            jb.len -= 4; /* strip "null" or "" */
            /* Re-emit cleanly */
        }
        jbuf_putc(&jb, '}');
    }
    /* Cleanly rebuild JSON array with raw entities slice */
    jbuf_reset(&jb);
    jbuf_putc(&jb, '[');
    for (int i = 0; i < n; i++) {
        const jval_t* item = jval_arr_get(objs, i);
        const jval_t* pk = jval_get(item, "package");
        if (!pk) continue;
        const char* name = jval_str(pk, "name", "");
        const char* ver  = jval_str(pk, "version", "");
        const char* desc = jval_str(pk, "description", "");
        const jval_t* ents = jval_get(pk, "entities");

        if (i > 0) jbuf_putc(&jb, ',');
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "name", name, false);
        jbuf_json_kv_str(&jb, "version", ver, true);
        jbuf_json_kv_str(&jb, "description", desc, true);
        if (ents && ents->raw && ents->raw_len > 0) {
            jbuf_puts(&jb, ",\"entities\":");
            jbuf_putn(&jb, ents->raw, ents->raw_len);
        }
        jbuf_putc(&jb, '}');

        char esum[128] = "-";
        int ne = jval_arr_len(ents);
        if (ne > 0) {
            esum[0] = '\0';
            for (int k = 0; k < ne; k++) {
                const char* eid = jval_str(jval_arr_get(ents, k), "id", "");
                if (!eid[0]) continue;
                size_t cur = strlen(esum);
                snprintf(esum + cur, sizeof(esum) - cur, "%s%s", k ? "," : "", eid);
            }
        }
        const char* row[] = { name, ver, esum, desc };
        ewok_tbl_add_row(&tbl, row);
    }
    jbuf_putc(&jb, ']');

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else if (n == 0) {
        printf("(no packages matching '%s' on %s)\n", query, reg_url);
    } else {
        ewok_tbl_print(&tbl, stdout);
    }

    ewok_tbl_free(&tbl);
    jbuf_free(&jb);
    jval_free(doc);
    return EWOK_EXIT_OK;
}

int cmd_pkg_info(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing package name", NULL);
        return EWOK_EXIT_PARAMS;
    }
    char reg_url[256], ferr[256] = {0};
    jval_t* pack = fetch_packument(ctx, ctx->pos[0], reg_url, sizeof(reg_url),
                                   ferr, sizeof(ferr));
    if (!pack) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", ferr, NULL);
        return EWOK_EXIT_RUNTIME;
    }

    const char* name = jval_str(pack, "name", ctx->pos[0]);
    const char* desc = jval_str(pack, "description", "");
    const jval_t* tags = jval_get(pack, "dist-tags");
    const char* latest = jval_str(tags, "latest", "");
    const jval_t* versions = jval_get(pack, "versions");
    const jval_t* lv = latest[0] ? jval_get(versions, latest) : NULL;
    const jval_t* dist = lv ? jval_get(lv, "dist") : NULL;
    const jval_t* ents = lv ? jval_get(lv, "entities") : NULL;

    /* Check local installed version */
    ewok_registry_t local_reg;
    ewok_registry_init(&local_reg);
    ewok_registry_scan(&local_reg, NULL);
    const ewok_pkg_t* installed = ewok_registry_find_pkg(&local_reg, name);

    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "name", name, false);
    jbuf_json_kv_str(&jb, "latest", latest, true);
    jbuf_json_kv_str(&jb, "installed", installed ? installed->version : NULL, true);
    jbuf_json_kv_str(&jb, "description", desc, true);
    jbuf_json_kv_str(&jb, "registry", reg_url, true);
    if (dist) {
        jbuf_json_kv_str(&jb, "tarball", jval_str(dist, "tarball", ""), true);
        jbuf_json_kv_str(&jb, "integrity", jval_str(dist, "integrity", ""), true);
        jbuf_json_kv_int(&jb, "unpackedSize", jval_int(dist, "unpackedSize", 0), true);
    }
    if (ents && ents->raw && ents->raw_len > 0) {
        jbuf_puts(&jb, ",\"entities\":");
        jbuf_putn(&jb, ents->raw, ents->raw_len);
    }
    jbuf_putc(&jb, '}');

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else {
        printf("%s@%s  (registry: %s)\n", name, latest, reg_url);
        if (installed) printf("Installed:   %s (%s)\n", installed->version, installed->dir);
        else           printf("Installed:   no\n");
        if (desc[0])   printf("Description: %s\n", desc);
        if (dist) {
            printf("Tarball:     %s\n", jval_str(dist, "tarball", "-"));
            printf("Integrity:   %s\n", jval_str(dist, "integrity", "-"));
        }
        int ne = jval_arr_len(ents);
        if (ne > 0) {
            printf("Entities (%d):\n", ne);
            for (int i = 0; i < ne; i++) {
                const jval_t* e = jval_arr_get(ents, i);
                printf("  - %-24s [%s] %s\n",
                       jval_str(e, "id", ""),
                       jval_str(e, "type", ""),
                       jval_str(e, "name", ""));
            }
        }
    }

    jbuf_free(&jb);
    ewok_registry_free(&local_reg);
    jval_free(pack);
    return EWOK_EXIT_OK;
}

int cmd_pkg_install(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "usage: ewok install <pkg[@ver] | entityId | /path/to.tgz | /path/to/dir>",
                      NULL);
        return EWOK_EXIT_PARAMS;
    }

    jbuf_t installed_arr;
    jbuf_init(&installed_arr, 512);
    jbuf_putc(&installed_arr, '[');
    int installed_count = 0;

    for (int i = 0; i < ctx->npos; i++) {
        char err_code[48] = {0}, err_msg[320] = {0};
        int rc = install_one_recursive(ctx, ctx->pos[i], 0,
                                       &installed_arr, &installed_count,
                                       err_code, sizeof(err_code),
                                       err_msg, sizeof(err_msg));
        if (rc != EWOK_EXIT_OK) {
            jbuf_free(&installed_arr);
            ewok_emit_err(ctx, rc, err_code, err_msg, NULL);
            return rc;
        }
    }
    jbuf_putc(&installed_arr, ']');

    jbuf_t jb;
    jbuf_init(&jb, installed_arr.len + 64);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_int(&jb, "count", installed_count, false);
    jbuf_json_kv_raw(&jb, "installed", installed_arr.data, true);
    jbuf_putc(&jb, '}');

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else {
        jval_t* arr = jval_parse(installed_arr.data);
        int n = jval_arr_len(arr);
        for (int i = 0; i < n; i++) {
            const jval_t* it = jval_arr_get(arr, i);
            printf("Installed %s@%s -> %s (%lld entities)\n",
                   jval_str(it, "name", ""),
                   jval_str(it, "version", ""),
                   jval_str(it, "dir", ""),
                   (long long)jval_int(it, "entities", 0));
        }
        jval_free(arr);
    }

    jbuf_free(&jb);
    jbuf_free(&installed_arr);
    return EWOK_EXIT_OK;
}

int cmd_pkg_update(const ewok_ctx_t* ctx) {
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);
    lockfile_t lf;
    lock_load(&lf);

    const char* targets[EWOK_MAX_PACKAGES];
    int ntargets = 0;
    if (ctx->npos >= 1) {
        for (int i = 0; i < ctx->npos && ntargets < EWOK_MAX_PACKAGES; i++) {
            targets[ntargets++] = ctx->pos[i];
        }
    } else {
        for (int i = 0; i < reg.pkg_count && ntargets < EWOK_MAX_PACKAGES; i++) {
            if (strchr(reg.pkgs[i].slug, '/') != NULL) continue;
            if (!is_builtin_pkg(&lf, reg.pkgs[i].slug)) {
                targets[ntargets++] = reg.pkgs[i].name;
            }
        }
    }

    jbuf_t updated_arr;
    jbuf_init(&updated_arr, 256);
    jbuf_putc(&updated_arr, '[');
    int updated_count = 0;

    for (int i = 0; i < ntargets; i++) {
        char reg_url[256], ferr[256] = {0};
        jval_t* pack = fetch_packument(ctx, targets[i], reg_url, sizeof(reg_url),
                                       ferr, sizeof(ferr));
        if (!pack) continue;
        const char* latest = jval_str(jval_get(pack, "dist-tags"), "latest", "");
        const char* pname  = jval_str(pack, "name", targets[i]);
        const ewok_pkg_t* cur = ewok_registry_find_pkg(&reg, pname);
        bool needs_update = ctx->force || !cur || (latest[0] && strcmp(cur->version, latest) != 0);
        jval_free(pack);

        if (needs_update) {
            char err_code[48] = {0}, err_msg[320] = {0};
            int rc = install_one_recursive(ctx, targets[i], 0,
                                           &updated_arr, &updated_count,
                                           err_code, sizeof(err_code),
                                           err_msg, sizeof(err_msg));
            if (rc != EWOK_EXIT_OK) {
                jbuf_free(&updated_arr);
                lock_free(&lf);
                ewok_registry_free(&reg);
                ewok_emit_err(ctx, rc, err_code, err_msg, NULL);
                return rc;
            }
        }
    }
    jbuf_putc(&updated_arr, ']');

    jbuf_t jb;
    jbuf_init(&jb, updated_arr.len + 64);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_int(&jb, "updatedCount", updated_count, false);
    jbuf_json_kv_raw(&jb, "updated", updated_arr.data, true);
    jbuf_putc(&jb, '}');

    char human[128];
    snprintf(human, sizeof(human),
             updated_count ? "Updated %d package(s)." : "All checked packages are up to date.",
             updated_count);
    ewok_emit_ok(ctx, jb.data, human);

    jbuf_free(&jb);
    jbuf_free(&updated_arr);
    lock_free(&lf);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_pkg_uninstall(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing package name or entity id to uninstall", NULL);
        return EWOK_EXIT_PARAMS;
    }

    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);
    lockfile_t lf;
    lock_load(&lf);

    const ewok_pkg_t* pk = ewok_registry_find_pkg(&reg, ctx->pos[0]);
    if (!pk) {
        char msg[192];
        snprintf(msg, sizeof(msg), "installed package '%s' not found", ctx->pos[0]);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", msg, NULL);
        lock_free(&lf);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    if (is_builtin_pkg(&lf, pk->slug) && !ctx->force) {
        char msg[224];
        snprintf(msg, sizeof(msg),
                 "refusing to uninstall built-in system package '%s' without --force",
                 pk->name);
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "builtin_protected", msg, NULL);
        lock_free(&lf);
        ewok_registry_free(&reg);
        return EWOK_EXIT_PARAMS;
    }

    char rerr[256] = {0};
    if (!ctx->force && !ewok_registry_check_reverse_deps(&reg, pk->slug, rerr, sizeof(rerr))) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "reverse_dependency", rerr, NULL);
        lock_free(&lf);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    /* Gracefully close any running windows belonging to this package */
    close_windows_for_pkg(&reg, pk->slug);
    ewok_sleep_ms(150);

    char pkg_name[96], pkg_ver[32], pkg_slug[128], pkg_dir[256];
    snprintf(pkg_name, sizeof(pkg_name), "%s", pk->name);
    snprintf(pkg_ver, sizeof(pkg_ver), "%s", pk->version);
    snprintf(pkg_slug, sizeof(pkg_slug), "%s", pk->slug);
    snprintf(pkg_dir, sizeof(pkg_dir), "%s", pk->dir);

    if (!ewok_rm_rf(pkg_dir)) {
        char msg[256];
        snprintf(msg, sizeof(msg), "failed to remove directory '%s'", pkg_dir);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "io_error", msg, NULL);
        lock_free(&lf);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    lock_remove(&lf, pkg_slug);
    (void)lock_save(&lf);

    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "name", pkg_name, false);
    jbuf_json_kv_str(&jb, "version", pkg_ver, true);
    jbuf_json_kv_str(&jb, "slug", pkg_slug, true);
    jbuf_json_kv_bool(&jb, "removed", true, true);
    jbuf_putc(&jb, '}');

    char human[200];
    snprintf(human, sizeof(human), "Uninstalled %s@%s (%s)", pkg_name, pkg_ver, pkg_dir);
    ewok_emit_ok(ctx, jb.data, human);

    jbuf_free(&jb);
    lock_free(&lf);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_pkg_outdated(const ewok_ctx_t* ctx) {
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_putc(&jb, '[');

    const char* hdrs[] = { "PACKAGE", "CURRENT", "LATEST", "REGISTRY" };
    ewok_tbl_t tbl;
    ewok_tbl_init(&tbl, 4, hdrs);
    int nout = 0;

    for (int i = 0; i < reg.pkg_count; i++) {
        const ewok_pkg_t* p = &reg.pkgs[i];
        if (strchr(p->slug, '/') != NULL) continue;
        char reg_url[256], ferr[256] = {0};
        jval_t* pack = fetch_packument(ctx, p->name, reg_url, sizeof(reg_url),
                                       ferr, sizeof(ferr));
        if (!pack) continue;
        const char* latest = jval_str(jval_get(pack, "dist-tags"), "latest", "");
        if (latest[0] && strcmp(latest, p->version) != 0) {
            if (nout > 0) jbuf_putc(&jb, ',');
            jbuf_putc(&jb, '{');
            jbuf_json_kv_str(&jb, "name", p->name, false);
            jbuf_json_kv_str(&jb, "current", p->version, true);
            jbuf_json_kv_str(&jb, "latest", latest, true);
            jbuf_json_kv_str(&jb, "registry", reg_url, true);
            jbuf_putc(&jb, '}');
            const char* row[] = { p->name, p->version, latest, reg_url };
            ewok_tbl_add_row(&tbl, row);
            nout++;
        }
        jval_free(pack);
    }
    jbuf_putc(&jb, ']');

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else if (nout == 0) {
        printf("All packages are up to date.\n");
    } else {
        ewok_tbl_print(&tbl, stdout);
    }

    ewok_tbl_free(&tbl);
    jbuf_free(&jb);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_pkg_verify(const ewok_ctx_t* ctx) {
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    char gerr[256] = {0};
    bool graph_ok = ewok_registry_validate_graph(&reg, gerr, sizeof(gerr));

    int missing_entries = 0;
    jbuf_t issues;
    jbuf_init(&issues, 256);
    jbuf_putc(&issues, '[');
    int nissues = 0;

    if (!graph_ok) {
        jbuf_json_str(&issues, gerr);
        nissues++;
    }
    for (int i = 0; i < reg.count; i++) {
        const ewok_entity_t* e = &reg.items[i];
        if (!e->entry[0]) continue;
        char ep[320];
        if (e->native_bin) {
            snprintf(ep, sizeof(ep), "%s", e->entry);
        } else {
            snprintf(ep, sizeof(ep), "%s/%s", e->pkg_dir, e->entry);
        }
        if (!ewok_file_exists(ep)) {
            char msg[384];
            snprintf(msg, sizeof(msg), "missing entry '%s' for entity '%s'", ep, e->id);
            if (nissues > 0) jbuf_putc(&issues, ',');
            jbuf_json_str(&issues, msg);
            nissues++;
            missing_entries++;
        }
    }
    jbuf_putc(&issues, ']');

    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_bool(&jb, "valid", nissues == 0, false);
    jbuf_json_kv_int(&jb, "packages", reg.pkg_count, true);
    jbuf_json_kv_int(&jb, "entities", reg.count, true);
    jbuf_json_kv_raw(&jb, "issues", issues.data, true);
    jbuf_putc(&jb, '}');

    if (nissues == 0) {
        char human[160];
        snprintf(human, sizeof(human), "OK: %d packages, %d entities verified cleanly.",
                 reg.pkg_count, reg.count);
        ewok_emit_ok(ctx, jb.data, human);
        jbuf_free(&jb);
        jbuf_free(&issues);
        ewok_registry_free(&reg);
        return EWOK_EXIT_OK;
    }

    if (ctx->json_mode) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "verify_failed",
                      "package verification found issues", NULL);
    } else {
        fprintf(stderr, "Verification failed (%d issue(s), %d missing entries):\n",
                nissues, missing_entries);
        jval_t* iarr = jval_parse(issues.data);
        int ni = jval_arr_len(iarr);
        for (int i = 0; i < ni; i++) {
            const jval_t* it = jval_arr_get(iarr, i);
            if (it && it->type == JVAL_STR) fprintf(stderr, "  - %s\n", it->sval);
        }
        jval_free(iarr);
    }
    jbuf_free(&jb);
    jbuf_free(&issues);
    ewok_registry_free(&reg);
    return EWOK_EXIT_RUNTIME;
}

int cmd_pkg_registry(const ewok_ctx_t* ctx) {
    const char* sub = (ctx->npos >= 1) ? ctx->pos[0] : "get";

    if (strcmp(sub, "set") == 0) {
        if (ctx->npos < 2) {
            ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                          "usage: ewok pkg registry set <http://host:port>", NULL);
            return EWOK_EXIT_PARAMS;
        }
        if (strncmp(ctx->pos[1], "http://", 7) != 0) {
            ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                          "registry URL must start with http://", NULL);
            return EWOK_EXIT_PARAMS;
        }
        if (!save_default_registry(ctx->pos[1])) {
            ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "io_error",
                          "failed to write /etc/desk/pkg.json", NULL);
            return EWOK_EXIT_RUNTIME;
        }
        jbuf_t jb;
        jbuf_init(&jb, 160);
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "registry", ctx->pos[1], false);
        jbuf_putc(&jb, '}');
        char human[256];
        snprintf(human, sizeof(human), "Registry set to %s", ctx->pos[1]);
        ewok_emit_ok(ctx, jb.data, human);
        jbuf_free(&jb);
        return EWOK_EXIT_OK;
    }

    char reg_url[256];
    get_registry_for_pkg(ctx, NULL, reg_url, sizeof(reg_url));

    if (strcmp(sub, "ping") == 0) {
        char url[320];
        snprintf(url, sizeof(url), "%s/-/ping", reg_url);
        ewok_http_resp_t resp;
        bool ok = ewok_http_get(url, ctx->timeout_ms > 0 ? ctx->timeout_ms : 4000, &resp) &&
                  resp.status == 200;
        jbuf_t jb;
        jbuf_init(&jb, 256);
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "registry", reg_url, false);
        jbuf_json_kv_bool(&jb, "reachable", ok, true);
        jbuf_json_kv_int(&jb, "status", resp.status, true);
        jbuf_putc(&jb, '}');
        if (ok) {
            char human[256];
            snprintf(human, sizeof(human), "PONG from %s (HTTP 200)", reg_url);
            ewok_emit_ok(ctx, jb.data, human);
        } else {
            char msg[320];
            snprintf(msg, sizeof(msg), "registry %s unreachable: %s",
                     reg_url, resp.error[0] ? resp.error : "non-200 response");
            ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "registry_unreachable", msg, NULL);
        }
        jbuf_free(&jb);
        ewok_http_resp_free(&resp);
        return ok ? EWOK_EXIT_OK : EWOK_EXIT_RUNTIME;
    }

    /* get / list */
    jval_t* cfg = jval_parse_file(EWOK_PKG_CONF_PATH);
    const jval_t* regs = cfg ? jval_get(cfg, "registries") : NULL;
    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "registry", reg_url, false);
    if (regs && regs->raw && regs->raw_len > 0) {
        jbuf_puts(&jb, ",\"registries\":");
        jbuf_putn(&jb, regs->raw, regs->raw_len);
    }
    jbuf_putc(&jb, '}');
    ewok_emit_ok(ctx, jb.data, reg_url);
    jbuf_free(&jb);
    jval_free(cfg);
    return EWOK_EXIT_OK;
}
