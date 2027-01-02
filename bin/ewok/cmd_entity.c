/* cmd_entity.c — Unified app / widget / service / skill entity commands. */
#include "ewok.h"
#include "jdom.h"

#include <stdlib.h>
#include <string.h>
#include <strings.h>

#ifdef EWOK_HAVE_LIBDESK
#include <desk/client.h>
#endif

static void append_entity_json(jbuf_t* b, const ewok_entity_t* e) {
    jbuf_putc(b, '{');
    jbuf_json_kv_str(b, "id", e->id, false);
    jbuf_json_kv_str(b, "type", e->type, true);
    jbuf_json_kv_str(b, "appType", e->app_type[0] ? e->app_type : "nsh", true);
    if (e->short_id[0]) jbuf_json_kv_str(b, "shortId", e->short_id, true);
    jbuf_json_kv_str(b, "name", e->name, true);
    jbuf_json_kv_str(b, "package", e->pkg_name, true);
    jbuf_json_kv_str(b, "version", e->pkg_version, true);
    jbuf_json_kv_str(b, "slug", e->pkg_slug, true);
    if (e->entry[0]) jbuf_json_kv_str(b, "entry", e->entry, true);
    jbuf_json_kv_bool(b, "standalone", e->standalone, true);
    jbuf_json_kv_str(b, "description", e->description, true);
    jbuf_puts(b, ",\"dependsOn\":[");
    for (int i = 0; i < e->ndepends; i++) {
        if (i > 0) jbuf_putc(b, ',');
        jbuf_json_str(b, e->depends_on[i]);
    }
    jbuf_puts(b, "],\"optionalDependsOn\":[");
    for (int i = 0; i < e->nopt_depends; i++) {
        if (i > 0) jbuf_putc(b, ',');
        jbuf_json_str(b, e->opt_depends[i]);
    }
    jbuf_puts(b, "]}");
}

static int list_entities_by_type(const ewok_ctx_t* ctx, const char* type_filter) {
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '[');

    const char* hdrs[] = { "ID", "SHORT", "NAME", "VERSION", "STANDALONE", "PACKAGE" };
    ewok_tbl_t tbl;
    ewok_tbl_init(&tbl, 6, hdrs);

    int emitted = 0;
    for (int i = 0; i < reg.count; i++) {
        const ewok_entity_t* e = &reg.items[i];
        if (type_filter && strcasecmp(e->type, type_filter) != 0) continue;
        if (emitted > 0) jbuf_putc(&jb, ',');
        append_entity_json(&jb, e);
        emitted++;

        const char* row[] = {
            e->id,
            e->short_id[0] ? e->short_id : "-",
            e->name,
            e->pkg_version,
            e->standalone ? "yes" : "no",
            e->pkg_name
        };
        ewok_tbl_add_row(&tbl, row);
    }
    jbuf_putc(&jb, ']');

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else if (emitted == 0) {
        printf("(no %s entities installed)\n", type_filter ? type_filter : "");
    } else {
        ewok_tbl_print(&tbl, stdout);
    }

    ewok_tbl_free(&tbl);
    jbuf_free(&jb);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_app_list(const ewok_ctx_t* ctx)     { return list_entities_by_type(ctx, "app"); }
int cmd_widget_list(const ewok_ctx_t* ctx)  { return list_entities_by_type(ctx, "widget"); }
int cmd_service_list(const ewok_ctx_t* ctx) { return list_entities_by_type(ctx, "service"); }
int cmd_skill_list(const ewok_ctx_t* ctx)   { return list_entities_by_type(ctx, "skill"); }

static const char* infer_type_from_path(const char* cmd_path) {
    if (!cmd_path) return NULL;
    if (strncmp(cmd_path, "app ", 4) == 0)     return "app";
    if (strncmp(cmd_path, "widget ", 7) == 0)  return "widget";
    if (strncmp(cmd_path, "service ", 8) == 0) return "service";
    if (strncmp(cmd_path, "skill ", 6) == 0)   return "skill";
    return NULL;
}

int cmd_entity_desc(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing required entity id or short name", NULL);
        return EWOK_EXIT_PARAMS;
    }
    const char* q = ctx->pos[0];
    const char* type_filter = infer_type_from_path(ctx->cmd_path);

    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    const ewok_entity_t* e = ewok_registry_find(&reg, q, type_filter);
    if (!e && type_filter) e = ewok_registry_find(&reg, q, NULL);
    if (!e) {
        char msg[192];
        snprintf(msg, sizeof(msg), "entity '%s' not found", q);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", msg, NULL);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    int running = 0;
    char* insts_json = ewok_ctrl_list_instances_json(NULL, e->id, NULL, &running);

    jbuf_t jb;
    jbuf_init(&jb, 512);
    append_entity_json(&jb, e);
    /* Inject runningCount and instances before closing '}' */
    if (jb.len > 1 && jb.data[jb.len - 1] == '}') {
        jb.len--;
        jb.data[jb.len] = '\0';
        jbuf_json_kv_int(&jb, "runningCount", running, true);
        jbuf_json_kv_raw(&jb, "instances", insts_json ? insts_json : "[]", true);
        jbuf_putc(&jb, '}');
    }

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else {
        printf("ID:          %s\n", e->id);
        printf("Type:        %s\n", e->type);
        if (e->short_id[0]) printf("Short ID:    %s\n", e->short_id);
        printf("Name:        %s\n", e->name);
        printf("Package:     %s@%s (%s)\n", e->pkg_name, e->pkg_version, e->pkg_dir);
        if (e->entry[0]) printf("Entry:       %s\n", e->entry);
        printf("Standalone:  %s\n", e->standalone ? "yes" : "no");
        printf("Running:     %d instance(s)\n", running);
        if (e->description[0]) printf("Description: %s\n", e->description);
        if (e->ndepends > 0) {
            printf("DependsOn:   ");
            for (int i = 0; i < e->ndepends; i++) {
                printf("%s%s", i ? ", " : "", e->depends_on[i]);
            }
            putchar('\n');
        }
        if (e->nopt_depends > 0) {
            printf("Optional:    ");
            for (int i = 0; i < e->nopt_depends; i++) {
                printf("%s%s", i ? ", " : "", e->opt_depends[i]);
            }
            putchar('\n');
        }
    }

    free(insts_json);
    jbuf_free(&jb);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_entity_deps(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing required entity id", NULL);
        return EWOK_EXIT_PARAMS;
    }
    const char* q = ctx->pos[0];
    const char* type_filter = infer_type_from_path(ctx->cmd_path);

    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    const ewok_entity_t* e = ewok_registry_find(&reg, q, type_filter);
    if (!e && type_filter) e = ewok_registry_find(&reg, q, NULL);
    if (!e) {
        char msg[192];
        snprintf(msg, sizeof(msg), "entity '%s' not found", q);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", msg, NULL);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "id", e->id, false);
    jbuf_puts(&jb, ",\"dependsOn\":[");
    for (int i = 0; i < e->ndepends; i++) {
        const ewok_entity_t* dep = ewok_registry_find(&reg, e->depends_on[i], NULL);
        if (i > 0) jbuf_putc(&jb, ',');
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "id", e->depends_on[i], false);
        jbuf_json_kv_bool(&jb, "installed", dep != NULL, true);
        if (dep) jbuf_json_kv_str(&jb, "package", dep->pkg_name, true);
        jbuf_putc(&jb, '}');
    }
    jbuf_puts(&jb, "],\"optionalDependsOn\":[");
    for (int i = 0; i < e->nopt_depends; i++) {
        const ewok_entity_t* dep = ewok_registry_find(&reg, e->opt_depends[i], NULL);
        if (i > 0) jbuf_putc(&jb, ',');
        jbuf_putc(&jb, '{');
        jbuf_json_kv_str(&jb, "id", e->opt_depends[i], false);
        jbuf_json_kv_bool(&jb, "installed", dep != NULL, true);
        if (dep) jbuf_json_kv_str(&jb, "package", dep->pkg_name, true);
        jbuf_putc(&jb, '}');
    }
    jbuf_puts(&jb, "]}");

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else {
        printf("%s (%s@%s)\n", e->id, e->pkg_name, e->pkg_version);
        if (e->ndepends == 0 && e->nopt_depends == 0) {
            printf("  (no dependencies)\n");
        }
        for (int i = 0; i < e->ndepends; i++) {
            const ewok_entity_t* dep = ewok_registry_find(&reg, e->depends_on[i], NULL);
            printf("  ├─ [required] %s  (%s)\n", e->depends_on[i],
                   dep ? dep->pkg_name : "MISSING");
        }
        for (int i = 0; i < e->nopt_depends; i++) {
            const ewok_entity_t* dep = ewok_registry_find(&reg, e->opt_depends[i], NULL);
            printf("  └─ [optional] %s  (%s)\n", e->opt_depends[i],
                   dep ? dep->pkg_name : "not installed");
        }
    }

    jbuf_free(&jb);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

static int open_entity_impl(const ewok_ctx_t* ctx, const char* type_filter) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing required entity id to open", NULL);
        return EWOK_EXIT_PARAMS;
    }
    const char* q = ctx->pos[0];

    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    const ewok_entity_t* e = ewok_registry_find(&reg, q, type_filter);
    if (!e && type_filter) e = ewok_registry_find(&reg, q, NULL);
    if (!e) {
        char msg[192];
        snprintf(msg, sizeof(msg), "entity '%s' not found", q);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", msg, NULL);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    if (strcmp(e->type, "widget") == 0 && !e->standalone && !ctx->force) {
        char msg[224];
        snprintf(msg, sizeof(msg),
                 "widget '%s' is not standalone (pass --force to launch anyway)", e->id);
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "not_standalone", msg, NULL);
        ewok_registry_free(&reg);
        return EWOK_EXIT_PARAMS;
    }

    char launch_path[320];
    bool launched = false;
    if (e->native_bin) {
        snprintf(launch_path, sizeof(launch_path), "%s", e->entry);
        if (!ewok_file_exists(launch_path)) {
            char msg[256];
            snprintf(msg, sizeof(msg), "native binary '%s' not found for '%s'", launch_path, e->id);
            ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", msg, NULL);
            ewok_registry_free(&reg);
            return EWOK_EXIT_RUNTIME;
        }
        launched = ewok_native_launch(launch_path);
    } else {
        /* Always launch via package root (/apps/<slug>) when package.json exists so
         * NSH resolves entry and ../../shared/ module imports against the package root. */
        char pkg_manifest[320];
        snprintf(pkg_manifest, sizeof(pkg_manifest), "%s/package.json", e->pkg_dir);
        if (ewok_file_exists(pkg_manifest)) {
            snprintf(launch_path, sizeof(launch_path), "%s", e->pkg_dir);
        } else if (e->entry[0]) {
            snprintf(launch_path, sizeof(launch_path), "%s/%s", e->pkg_dir, e->entry);
        } else {
            snprintf(launch_path, sizeof(launch_path), "%s", e->pkg_dir);
        }
        launched = ewok_zygote_launch(launch_path, e->id);
    }

    if (!launched) {
        char msg[256];
        snprintf(msg, sizeof(msg), "failed to launch '%s' (%s)", e->id, launch_path);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "launch_failed", msg, NULL);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "id", e->id, false);
    jbuf_json_kv_str(&jb, "type", e->type, true);
    jbuf_json_kv_str(&jb, "path", launch_path, true);
    jbuf_json_kv_bool(&jb, "launched", true, true);
    jbuf_putc(&jb, '}');

    char human[256];
    snprintf(human, sizeof(human), "Launched %s (%s)", e->id, launch_path);
    ewok_emit_ok(ctx, jb.data, human);

    jbuf_free(&jb);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_app_open(const ewok_ctx_t* ctx)    { return open_entity_impl(ctx, "app"); }
int cmd_widget_open(const ewok_ctx_t* ctx) { return open_entity_impl(ctx, "widget"); }

int cmd_entity_close(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing entity id or instanceId to close", NULL);
        return EWOK_EXIT_PARAMS;
    }
    const char* target = ctx->pos[0];
    const char* type_filter = infer_type_from_path(ctx->cmd_path);

    int count = 0;
    char* list_json = ewok_ctrl_list_instances_json(NULL, target, type_filter, &count);
    if (count == 0 && type_filter) {
        free(list_json);
        list_json = ewok_ctrl_list_instances_json(NULL, target, NULL, &count);
    }
    if (count == 0) {
        free(list_json);
        char msg[192];
        snprintf(msg, sizeof(msg), "no running instance matches '%s'", target);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", msg, NULL);
        return EWOK_EXIT_RUNTIME;
    }

    jval_t* arr = jval_parse(list_json);
    free(list_json);

    int closed = 0;
    int embedded_skipped = 0;
    char last_err[192] = {0};
    int n = jval_arr_len(arr);
    for (int i = 0; i < n; i++) {
        const jval_t* item = jval_arr_get(arr, i);
        const char* host_id = jval_str(item, "hostInstanceId", "");
        if (host_id && host_id[0]) {
            embedded_skipped++;
            continue;
        }
        int32_t win_id = (int32_t)jval_int(item, "winId", -1);
        if (win_id <= 0) {
            snprintf(last_err, sizeof(last_err), "instance has no active window id");
            continue;
        }
        char cmd[128];
        snprintf(cmd, sizeof(cmd), "{\"op\":\"window.close\",\"winId\":%d}", (int)win_id);
        int sh_rc = -1;
        if (ewok_shell_call(cmd, 1500, &sh_rc, last_err, sizeof(last_err))) {
            closed++;
        }
#ifdef EWOK_HAVE_LIBDESK
        else {
            desk_conn_t* dc = desk_connect(NULL);
            if (dc) {
                if (desk_win_request_close(dc, win_id) == 0) closed++;
                desk_disconnect(dc);
            }
        }
#endif
    }
    jval_free(arr);

    if (closed == 0) {
        char msg[256];
        if (embedded_skipped > 0 && embedded_skipped == count) {
            snprintf(msg, sizeof(msg),
                     "'%s' is embedded inside a host app and cannot be closed independently",
                     target);
        } else if (last_err[0]) {
            snprintf(msg, sizeof(msg), "failed to close '%s': %s", target, last_err);
        } else {
            snprintf(msg, sizeof(msg), "failed to close any instance matching '%s'", target);
        }
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "close_failed", msg, NULL);
        return EWOK_EXIT_RUNTIME;
    }

    jbuf_t jb;
    jbuf_init(&jb, 128);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "target", target, false);
    jbuf_json_kv_int(&jb, "matched", count, true);
    jbuf_json_kv_int(&jb, "closed", closed, true);
    jbuf_putc(&jb, '}');

    char human[160];
    snprintf(human, sizeof(human), "Closed %d/%d instance(s) matching %s",
             closed, count, target);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

static int instances_impl(const ewok_ctx_t* ctx, const char* type_filter) {
    const char* filter = (ctx->npos >= 1) ? ctx->pos[0] : NULL;
    int count = 0;
    char* json = ewok_ctrl_list_instances_json(NULL, filter, type_filter, &count);
    if (!json) json = strdup("[]");

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, json, NULL);
    } else if (count == 0) {
        printf("(no running %s instances)\n", type_filter ? type_filter : "");
    } else {
        jval_t* arr = jval_parse(json);
        const char* hdrs[] = { "INSTANCE", "ENTITY", "TYPE", "PID", "WIN", "REV", "HOST" };
        ewok_tbl_t tbl;
        ewok_tbl_init(&tbl, 7, hdrs);
        int n = jval_arr_len(arr);
        for (int i = 0; i < n; i++) {
            const jval_t* it = jval_arr_get(arr, i);
            char pid_s[16], win_s[16], rev_s[16];
            snprintf(pid_s, sizeof(pid_s), "%lld", (long long)jval_int(it, "pid", 0));
            int64_t wid = jval_int(it, "winId", -1);
            if (wid >= 0) snprintf(win_s, sizeof(win_s), "%lld", (long long)wid);
            else strcpy(win_s, "-");
            snprintf(rev_s, sizeof(rev_s), "%lld", (long long)jval_int(it, "revision", 0));
            const char* host = jval_str(it, "hostInstanceId", "-");
            const char* row[] = {
                jval_str(it, "instanceId", ""),
                jval_str(it, "entityId", ""),
                jval_str(it, "entityType", ""),
                pid_s, win_s, rev_s, host
            };
            ewok_tbl_add_row(&tbl, row);
        }
        ewok_tbl_print(&tbl, stdout);
        ewok_tbl_free(&tbl);
        jval_free(arr);
    }
    free(json);
    return EWOK_EXIT_OK;
}

int cmd_app_instances(const ewok_ctx_t* ctx)    { return instances_impl(ctx, "app"); }
int cmd_widget_instances(const ewok_ctx_t* ctx) { return instances_impl(ctx, "widget"); }

static int state_impl(const ewok_ctx_t* ctx, const char* type_filter) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing entity id or instanceId", NULL);
        return EWOK_EXIT_PARAMS;
    }
    char* state_json = NULL;
    char* meta_json = NULL;
    char err_code[48] = {0}, err_msg[256] = {0};
    int rc = ewok_ctrl_get_state_json(NULL, ctx->pos[0], type_filter,
                                      &state_json, err_code, sizeof(err_code),
                                      err_msg, sizeof(err_msg), &meta_json);
    if (rc != EWOK_EXIT_OK) {
        ewok_emit_err(ctx, rc, err_code, err_msg, meta_json);
        free(meta_json);
        return rc;
    }
    if (ctx->json_mode) {
        ewok_emit_ok(ctx, state_json, NULL);
    } else {
        /* Pretty summary + JSON state payload */
        jval_t* v = jval_parse(state_json);
        if (v) {
            printf("Instance: %s (%s, rev %lld, pid %lld)\n",
                   jval_str(v, "instanceId", ""),
                   jval_str(v, "entityId", ""),
                   (long long)jval_int(v, "revision", 0),
                   (long long)jval_int(v, "pid", 0));
            const jval_t* st = jval_get(v, "state");
            if (st && st->raw) {
                printf("State:    %.*s\n", (int)st->raw_len, st->raw);
            }
            const jval_t* hosted = jval_get(v, "hosted");
            int nh = jval_arr_len(hosted);
            if (nh > 0) {
                printf("Hosted (%d):\n", nh);
                for (int i = 0; i < nh; i++) {
                    const jval_t* h = jval_arr_get(hosted, i);
                    printf("  - %s (%s, region=%s, rev=%lld)\n",
                           jval_str(h, "instanceId", ""),
                           jval_str(h, "entityId", ""),
                           jval_str(h, "region", "-"),
                           (long long)jval_int(h, "revision", 0));
                }
            }
            jval_free(v);
        } else {
            puts(state_json);
        }
    }
    free(state_json);
    free(meta_json);
    return EWOK_EXIT_OK;
}

int cmd_app_state(const ewok_ctx_t* ctx)    { return state_impl(ctx, "app"); }
int cmd_widget_state(const ewok_ctx_t* ctx) { return state_impl(ctx, "widget"); }

static int control_impl(const ewok_ctx_t* ctx, const char* type_filter) {
    if (ctx->npos < 2) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "usage: control <entityId|instanceId> <action> [--key val | key=val | -p json]",
                      NULL);
        return EWOK_EXIT_PARAMS;
    }
    const char* target = ctx->pos[0];
    const char* action = ctx->pos[1];

    jbuf_t payload;
    jbuf_init(&payload, 128);
    char perr[192] = {0};
    if (!ewok_ctx_build_payload_json(ctx, &payload, perr, sizeof(perr))) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params", perr, NULL);
        jbuf_free(&payload);
        return EWOK_EXIT_PARAMS;
    }

    char* reply_json = NULL;
    char* meta_json = NULL;
    char err_code[48] = {0}, err_msg[256] = {0};
    int rc = ewok_ctrl_send(NULL, target, type_filter, action, payload.data,
                            ctx->target_widget, ctx->has_expected_rev, ctx->expected_rev,
                            ctx->timeout_ms, &reply_json,
                            err_code, sizeof(err_code), err_msg, sizeof(err_msg),
                            &meta_json);
    jbuf_free(&payload);

    if (rc != EWOK_EXIT_OK) {
        ewok_emit_err(ctx, rc, err_code, err_msg, meta_json);
        free(meta_json);
        return rc;
    }

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, reply_json, NULL);
    } else {
        jval_t* rep = jval_parse(reply_json);
        if (rep) {
            printf("OK %s -> %s (rev %lld)\n",
                   jval_str(rep, "instanceId", target),
                   action,
                   (long long)jval_int(rep, "revision", 0));
            const jval_t* st = jval_get(rep, "state");
            if (st && st->raw) {
                printf("State: %.*s\n", (int)st->raw_len, st->raw);
            }
            jval_free(rep);
        } else {
            puts(reply_json);
        }
    }
    free(reply_json);
    free(meta_json);
    return EWOK_EXIT_OK;
}

int cmd_app_control(const ewok_ctx_t* ctx)    { return control_impl(ctx, "app"); }
int cmd_widget_control(const ewok_ctx_t* ctx) { return control_impl(ctx, "widget"); }

int cmd_skill_read(const ewok_ctx_t* ctx) {
    if (ctx->npos < 1) {
        ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_params",
                      "missing required skill id", NULL);
        return EWOK_EXIT_PARAMS;
    }
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    const ewok_entity_t* e = ewok_registry_find(&reg, ctx->pos[0], "skill");
    if (!e) {
        /* Fallback: allow reading skill by package/app short name */
        const ewok_pkg_t* pk = ewok_registry_find_pkg(&reg, ctx->pos[0]);
        if (pk) {
            for (int i = 0; i < reg.count; i++) {
                if (strcmp(reg.items[i].type, "skill") == 0 &&
                    strcmp(reg.items[i].pkg_slug, pk->slug) == 0) {
                    e = &reg.items[i];
                    break;
                }
            }
        }
    }
    if (!e) {
        char msg[192];
        snprintf(msg, sizeof(msg), "skill '%s' not found", ctx->pos[0]);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "not_found", msg, NULL);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    char path[320];
    snprintf(path, sizeof(path), "%s/%s",
             e->pkg_dir, e->entry[0] ? e->entry : "SKILL.md");
    char* content = ewok_read_file(path, NULL);
    if (!content) {
        char msg[384];
        snprintf(msg, sizeof(msg), "failed to read skill file '%s'", path);
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "io_error", msg, NULL);
        ewok_registry_free(&reg);
        return EWOK_EXIT_RUNTIME;
    }

    jbuf_t jb;
    jbuf_init(&jb, strlen(content) + 256);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "id", e->id, false);
    jbuf_json_kv_str(&jb, "name", e->name, true);
    jbuf_json_kv_str(&jb, "path", path, true);
    jbuf_json_kv_str(&jb, "content", content, true);
    jbuf_putc(&jb, '}');

    ewok_emit_ok(ctx, jb.data, content);

    free(content);
    jbuf_free(&jb);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}
