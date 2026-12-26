/* ctrl_ipc.c — Cross-process Entity state snapshot reader & synchronous
 * control RPC client over /tmp/nsh-ctrl/ (aligned with nsh/runtime/src/entity_ctrl.rs). */
#include "ewok.h"
#include "jdom.h"

#include <dirent.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <unistd.h>

typedef struct {
    int32_t pid;
    int32_t win_id;
    char    instance_id[96];
    char    entity_id[96];
    char    short_id[48];
    char    entity_type[16];
    char    host_instance_id[96];
    char    region[64];
    int64_t revision;
    char*   raw_json; /* owned copy of full envelope JSON */
} ctrl_entry_t;

typedef struct {
    ctrl_entry_t* items;
    int           count;
    int           cap;
} ctrl_list_t;

static void ctrl_list_free(ctrl_list_t* l) {
    for (int i = 0; i < l->count; i++) free(l->items[i].raw_json);
    free(l->items);
    memset(l, 0, sizeof(*l));
}

static void copy_s(char* dst, size_t cap, const char* s) {
    if (!dst || cap == 0) return;
    if (!s) { dst[0] = '\0'; return; }
    size_t n = strlen(s);
    if (n >= cap) n = cap - 1;
    memcpy(dst, s, n);
    dst[n] = '\0';
}

static void push_entry_recursive(ctrl_list_t* list, const jval_t* env,
                                 int32_t pid, int32_t win_id,
                                 const char* root_short_id,
                                 const char* host_inst, const char* region) {
    if (!env || env->type != JVAL_OBJECT) return;
    if (list->count >= list->cap) {
        int ncap = list->cap ? list->cap * 2 : 16;
        ctrl_entry_t* ni = (ctrl_entry_t*)realloc(list->items, (size_t)ncap * sizeof(ctrl_entry_t));
        if (!ni) return;
        list->items = ni;
        list->cap = ncap;
    }
    ctrl_entry_t* e = &list->items[list->count++];
    memset(e, 0, sizeof(*e));
    e->pid = pid;
    e->win_id = (int32_t)jval_int(env, "winId", win_id);
    copy_s(e->instance_id, sizeof(e->instance_id), jval_str(env, "instanceId", ""));
    copy_s(e->entity_id, sizeof(e->entity_id), jval_str(env, "entityId", ""));
    copy_s(e->short_id, sizeof(e->short_id),
           root_short_id ? root_short_id : jval_str(env, "shortId", ""));
    copy_s(e->entity_type, sizeof(e->entity_type),
           jval_str(env, "type", jval_str(env, "entityType", "")));
    copy_s(e->host_instance_id, sizeof(e->host_instance_id),
           host_inst ? host_inst : jval_str(env, "hostInstanceId", ""));
    copy_s(e->region, sizeof(e->region),
           region ? region : jval_str(env, "region", ""));
    e->revision = jval_int(env, "revision", 0);
    if (env->raw && env->raw_len > 0) {
        e->raw_json = (char*)malloc(env->raw_len + 1);
        if (e->raw_json) {
            memcpy(e->raw_json, env->raw, env->raw_len);
            e->raw_json[env->raw_len] = '\0';
        }
    }

    const jval_t* hosted = jval_get(env, "hosted");
    int nh = jval_arr_len(hosted);
    for (int i = 0; i < nh; i++) {
        const jval_t* child = jval_arr_get(hosted, i);
        if (!child || child->type != JVAL_OBJECT) continue;
        push_entry_recursive(list, child, pid, e->win_id, NULL,
                             e->instance_id, jval_str(child, "region", ""));
    }
}

static void scan_ctrl_dir(const char* ctrl_dir, ctrl_list_t* list) {
    memset(list, 0, sizeof(*list));
    const char* dir = (ctrl_dir && ctrl_dir[0]) ? ctrl_dir : EWOK_CTRL_DIR;
    DIR* d = opendir(dir);
    if (!d) return;
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL) {
        if (strncmp(ent->d_name, "state.", 6) != 0) continue;
        size_t nlen = strlen(ent->d_name);
        if (nlen < 12 || strcmp(ent->d_name + nlen - 5, ".json") != 0) continue;
        int32_t pid = (int32_t)strtol(ent->d_name + 6, NULL, 10);
        char path[384];
        snprintf(path, sizeof(path), "%s/%s", dir, ent->d_name);
        if (pid > 0 && !ewok_pid_alive(pid)) {
            (void)unlink(path);
            continue;
        }
        jval_t* doc = jval_parse_file(path);
        if (!doc) continue;
        int32_t doc_pid = (int32_t)jval_int(doc, "pid", pid);
        int32_t win_id = (int32_t)jval_int(doc, "winId", -1);
        const char* doc_short = jval_str(doc, "shortId", NULL);
        const jval_t* root = jval_get(doc, "root");
        if (root && root->type == JVAL_OBJECT) {
            push_entry_recursive(list, root, doc_pid, win_id, doc_short, NULL, NULL);
        } else {
            const jval_t* insts = jval_get(doc, "instances");
            int ni = jval_arr_len(insts);
            for (int i = 0; i < ni; i++) {
                push_entry_recursive(list, jval_arr_get(insts, i), doc_pid, win_id,
                                     NULL, NULL, NULL);
            }
        }
        jval_free(doc);
    }
    closedir(d);
}

static bool entry_matches_query(const ctrl_entry_t* e, const char* q, const char* type_filter) {
    if (type_filter && type_filter[0] && strcasecmp(e->entity_type, type_filter) != 0) {
        return false;
    }
    if (!q || !q[0]) return true;
    if (strcasecmp(e->instance_id, q) == 0) return true;
    if (strcasecmp(e->entity_id, q) == 0) return true;
    if (e->short_id[0] && !e->host_instance_id[0] && strcasecmp(e->short_id, q) == 0) return true;
    const char* dot = strrchr(e->entity_id, '.');
    if (dot && strcasecmp(dot + 1, q) == 0) return true;
    return false;
}

static void emit_entry_summary_json(jbuf_t* b, const ctrl_entry_t* e) {
    jbuf_putc(b, '{');
    jbuf_json_kv_str(b, "instanceId", e->instance_id, false);
    jbuf_json_kv_str(b, "entityId", e->entity_id, true);
    jbuf_json_kv_str(b, "entityType", e->entity_type, true);
    jbuf_json_kv_int(b, "pid", e->pid, true);
    if (e->win_id >= 0) jbuf_json_kv_int(b, "winId", e->win_id, true);
    jbuf_json_kv_int(b, "revision", e->revision, true);
    if (e->host_instance_id[0]) {
        jbuf_json_kv_str(b, "hostInstanceId", e->host_instance_id, true);
    }
    if (e->region[0]) {
        jbuf_json_kv_str(b, "region", e->region, true);
    }
    jbuf_putc(b, '}');
}

char* ewok_ctrl_list_instances_json(const char* ctrl_dir,
                                    const char* entity_filter,
                                    const char* type_filter,
                                    int* out_count) {
    ctrl_list_t list;
    scan_ctrl_dir(ctrl_dir, &list);

    jbuf_t b;
    jbuf_init(&b, 512);
    jbuf_putc(&b, '[');
    int emitted = 0;
    for (int i = 0; i < list.count; i++) {
        if (!entry_matches_query(&list.items[i], entity_filter, type_filter)) continue;
        if (emitted > 0) jbuf_putc(&b, ',');
        emit_entry_summary_json(&b, &list.items[i]);
        emitted++;
    }
    jbuf_putc(&b, ']');
    if (out_count) *out_count = emitted;
    ctrl_list_free(&list);
    return b.data;
}

static int resolve_single_entry(const ctrl_list_t* list, const char* target,
                                const char* type_filter, const ctrl_entry_t** out_entry,
                                char* err_code, size_t err_code_cap,
                                char* err_msg, size_t err_msg_cap,
                                char** out_meta_json) {
    *out_entry = NULL;
    if (out_meta_json) *out_meta_json = NULL;

    /* Pass 1: exact instanceId match (ignores type_filter if explicit p<pid>:id) */
    for (int i = 0; i < list->count; i++) {
        if (strcmp(list->items[i].instance_id, target) == 0) {
            *out_entry = &list->items[i];
            return EWOK_EXIT_OK;
        }
    }

    /* Pass 2: match by entityId / short suffix within type_filter */
    int matches[32];
    int nmatch = 0;
    for (int i = 0; i < list->count && nmatch < 32; i++) {
        if (entry_matches_query(&list->items[i], target, type_filter)) {
            matches[nmatch++] = i;
        }
    }
    /* Retry without type_filter if caller used e.g. `app state os.widget.Weather` */
    if (nmatch == 0 && type_filter && type_filter[0]) {
        for (int i = 0; i < list->count && nmatch < 32; i++) {
            if (entry_matches_query(&list->items[i], target, NULL)) {
                matches[nmatch++] = i;
            }
        }
    }

    if (nmatch == 0) {
        copy_s(err_code, err_code_cap, "not_found");
        snprintf(err_msg, err_msg_cap, "no running instance matches '%s'", target);
        return EWOK_EXIT_RUNTIME;
    }
    if (nmatch == 1) {
        *out_entry = &list->items[matches[0]];
        return EWOK_EXIT_OK;
    }

    /* Ambiguous: build candidates[] meta for Agent disambiguation */
    copy_s(err_code, err_code_cap, "ambiguous_target");
    snprintf(err_msg, err_msg_cap,
             "multiple running instances (%d) match '%s'; specify an exact instanceId",
             nmatch, target);
    if (out_meta_json) {
        jbuf_t mb;
        jbuf_init(&mb, 256);
        jbuf_puts(&mb, "\"candidates\":[");
        for (int k = 0; k < nmatch; k++) {
            if (k > 0) jbuf_putc(&mb, ',');
            emit_entry_summary_json(&mb, &list->items[matches[k]]);
        }
        jbuf_putc(&mb, ']');
        *out_meta_json = mb.data;
    }
    return EWOK_EXIT_AMBIGUOUS;
}

int ewok_ctrl_get_state_json(const char* ctrl_dir,
                             const char* target,
                             const char* type_filter,
                             char** out_json,
                             char* err_code, size_t err_code_cap,
                             char* err_msg, size_t err_msg_cap,
                             char** out_meta_json) {
    *out_json = NULL;
    ctrl_list_t list;
    scan_ctrl_dir(ctrl_dir, &list);

    const ctrl_entry_t* chosen = NULL;
    int rc = resolve_single_entry(&list, target, type_filter, &chosen,
                                  err_code, err_code_cap, err_msg, err_msg_cap,
                                  out_meta_json);
    if (rc != EWOK_EXIT_OK) {
        ctrl_list_free(&list);
        return rc;
    }

    /* Re-wrap with pid/winId only when not already present in raw envelope */
    jbuf_t b;
    jbuf_init(&b, 512);
    if (chosen->raw_json && chosen->raw_json[0] == '{') {
        size_t rlen = strlen(chosen->raw_json);
        jbuf_putn(&b, chosen->raw_json, rlen - 1);
        if (strstr(chosen->raw_json, "\"pid\"") == NULL) {
            jbuf_json_kv_int(&b, "pid", chosen->pid, true);
        }
        if (chosen->win_id >= 0 && strstr(chosen->raw_json, "\"winId\"") == NULL) {
            jbuf_json_kv_int(&b, "winId", chosen->win_id, true);
        }
        jbuf_putc(&b, '}');
    } else {
        emit_entry_summary_json(&b, chosen);
    }
    *out_json = b.data;
    ctrl_list_free(&list);
    return EWOK_EXIT_OK;
}

int ewok_ctrl_send(const char* ctrl_dir,
                   const char* target,
                   const char* type_filter,
                   const char* action,
                   const char* payload_json,
                   const char* target_widget,
                   bool has_expected_rev,
                   int64_t expected_rev,
                   int timeout_ms,
                   char** out_reply_json,
                   char* err_code, size_t err_code_cap,
                   char* err_msg, size_t err_msg_cap,
                   char** out_meta_json) {
    *out_reply_json = NULL;
    const char* dir = (ctrl_dir && ctrl_dir[0]) ? ctrl_dir : EWOK_CTRL_DIR;
    ctrl_list_t list;
    scan_ctrl_dir(ctrl_dir, &list);

    const ctrl_entry_t* chosen = NULL;
    int rc = resolve_single_entry(&list, target, type_filter, &chosen,
                                  err_code, err_code_cap, err_msg, err_msg_cap,
                                  out_meta_json);
    if (rc != EWOK_EXIT_OK) {
        ctrl_list_free(&list);
        return rc;
    }

    int32_t target_pid = chosen->pid;
    char chosen_inst[96];
    copy_s(chosen_inst, sizeof(chosen_inst), chosen->instance_id);
    ctrl_list_free(&list);

    if (target_pid <= 0) {
        copy_s(err_code, err_code_cap, "no_target_pid");
        copy_s(err_msg, err_msg_cap, "target instance has no valid process PID");
        return EWOK_EXIT_RUNTIME;
    }

    (void)ewok_mkdir_p(dir, 0755);
    static uint32_t s_seq = 0;
    uint32_t seq = ++s_seq;
    int32_t my_pid = (int32_t)getpid();
    char req_path[384], rep_path[384];
    snprintf(req_path, sizeof(req_path), "%s/req.%d.%d.%u.json",
             dir, (int)target_pid, (int)my_pid, seq);
    snprintf(rep_path, sizeof(rep_path), "%s/rep.%d.%u.json",
             dir, (int)my_pid, seq);
    (void)unlink(rep_path);

    /* Build mailbox RPC request matching nsh/runtime/src/entity_ctrl.rs verbatim */
    char req_id[48];
    snprintf(req_id, sizeof(req_id), "%d.%u", (int)my_pid, seq);
    jbuf_t req;
    jbuf_init(&req, 384);
    jbuf_putc(&req, '{');
    jbuf_json_kv_str(&req, "reqId", req_id, false);
    jbuf_json_kv_str(&req, "replyPath", rep_path, true);
    jbuf_json_kv_str(&req, "instanceId", chosen_inst, true);
    jbuf_json_kv_str(&req, "action", action, true);
    jbuf_json_kv_raw(&req, "payload",
                     (payload_json && payload_json[0]) ? payload_json : "{}", true);
    if (target_widget && target_widget[0]) {
        jbuf_json_kv_str(&req, "targetWidget", target_widget, true);
    }
    if (has_expected_rev) {
        jbuf_json_kv_int(&req, "expectedRevision", expected_rev, true);
    }
    jbuf_putc(&req, '}');

    if (!ewok_write_ready_file(req_path, req.data, req.len)) {
        jbuf_free(&req);
        copy_s(err_code, err_code_cap, "ipc_write_failed");
        snprintf(err_msg, err_msg_cap, "failed to write control request '%s'", req_path);
        return EWOK_EXIT_RUNTIME;
    }
    jbuf_free(&req);

    int wait_ms = (timeout_ms > 0) ? timeout_ms : 3000;
    uint64_t deadline = ewok_now_ms() + (uint64_t)wait_ms;
    while (ewok_now_ms() < deadline) {
        if (ewok_is_ready_file(rep_path)) {
            char* rep_txt = ewok_read_file(rep_path, NULL);
            (void)unlink(rep_path);
            if (!rep_txt) {
                copy_s(err_code, err_code_cap, "ipc_read_failed");
                copy_s(err_msg, err_msg_cap, "failed to read control reply");
                return EWOK_EXIT_RUNTIME;
            }
            jval_t* rep = jval_parse(rep_txt);
            if (!rep) {
                free(rep_txt);
                copy_s(err_code, err_code_cap, "invalid_reply");
                copy_s(err_msg, err_msg_cap, "malformed JSON reply from target process");
                return EWOK_EXIT_RUNTIME;
            }
            bool ok = jval_bool(rep, "ok", false);
            if (ok) {
                *out_reply_json = rep_txt;
                jval_free(rep);
                return EWOK_EXIT_OK;
            }
            const char* rcode = jval_str(rep, "code", "control_failed");
            const char* rerr  = jval_str(rep, "error", "control action failed");
            copy_s(err_code, err_code_cap, rcode);
            copy_s(err_msg, err_msg_cap, rerr);
            const jval_t* cur_rev = jval_get(rep, "actualRevision");
            if (!cur_rev) cur_rev = jval_get(rep, "currentRevision");
            if (cur_rev && out_meta_json) {
                jbuf_t mb;
                jbuf_init(&mb, 96);
                jbuf_json_kv_int(&mb, "currentRevision", cur_rev->ival, false);
                *out_meta_json = mb.data;
            }
            int exit_code = EWOK_EXIT_RUNTIME;
            if (strcmp(rcode, "stale_state") == 0 || strstr(rerr, "stale_state") != NULL) {
                exit_code = EWOK_EXIT_STALE;
                copy_s(err_code, err_code_cap, "stale_state");
            } else if (strcmp(rcode, "ambiguous_target") == 0) {
                exit_code = EWOK_EXIT_AMBIGUOUS;
            } else if (strcmp(rcode, "invalid_params") == 0) {
                exit_code = EWOK_EXIT_PARAMS;
            }
            jval_free(rep);
            free(rep_txt);
            return exit_code;
        }
        ewok_sleep_ms(12);
    }

    (void)unlink(req_path);
    copy_s(err_code, err_code_cap, "timeout");
    snprintf(err_msg, err_msg_cap, "timed out after %d ms waiting for reply from pid %d",
             wait_ms, (int)target_pid);
    return EWOK_EXIT_RUNTIME;
}
