/* cmd_system.c — System, process & display introspection commands. */
#include "ewok.h"

#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifdef __ewokos__
#include <desk/client.h>
#include <ewoksys/proc.h>
#include <ewoksys/syscall.h>
#include <procinfo.h>
#endif

int cmd_system_info(const ewok_ctx_t* ctx) {
    ewok_registry_t reg;
    ewok_registry_init(&reg);
    ewok_registry_scan(&reg, NULL);

    int live_inst = 0;
    char* insts = ewok_ctrl_list_instances_json(NULL, NULL, NULL, &live_inst);
    free(insts);

    uint64_t up_ms = ewok_now_ms();

    jbuf_t jb;
    jbuf_init(&jb, 256);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_str(&jb, "os", "EwokOS", false);
    jbuf_json_kv_str(&jb, "arch", "aarch64", true);
    jbuf_json_kv_str(&jb, "cliVersion", EWOK_CLI_VERSION, true);
    jbuf_json_kv_int(&jb, "uptimeMs", (int64_t)up_ms, true);
    jbuf_json_kv_int(&jb, "packages", reg.pkg_count, true);
    jbuf_json_kv_int(&jb, "entities", reg.count, true);
    jbuf_json_kv_int(&jb, "runningEntities", live_inst, true);
    jbuf_putc(&jb, '}');

    char human[256];
    snprintf(human, sizeof(human),
             "EwokOS (aarch64) | ewok-cli %s | uptime %llus | %d packages, %d entities (%d running)",
             EWOK_CLI_VERSION, (unsigned long long)(up_ms / 1000u),
             reg.pkg_count, reg.count, live_inst);
    ewok_emit_ok(ctx, jb.data, human);

    jbuf_free(&jb);
    ewok_registry_free(&reg);
    return EWOK_EXIT_OK;
}

int cmd_system_procs(const ewok_ctx_t* ctx) {
    jbuf_t jb;
    jbuf_init(&jb, 512);
    jbuf_putc(&jb, '[');

    const char* hdrs[] = { "PID", "PPID", "STATE", "CMD" };
    ewok_tbl_t tbl;
    ewok_tbl_init(&tbl, 4, hdrs);
    int n = 0;

#ifdef __ewokos__
    static const char* ST[] = { "unused", "created", "sleeping", "wait", "block", "ready", "running", "zombie" };
    int num = syscall0(SYS_GET_PROCS_NUM);
    procinfo_t* procs = (num > 0) ? (procinfo_t*)malloc(sizeof(procinfo_t) * (size_t)num) : NULL;
    int got = (procs != NULL) ? syscall2(SYS_GET_PROCS, (ewokos_addr_t)num, (ewokos_addr_t)procs) : -1;
    for (int i = 0; i < got; i++) {
        const procinfo_t* info = &procs[i];
        if (info->state == UNUSED) continue;
        if (!ctx->all_mode && info->type != TASK_TYPE_PROC) continue;
        const char* st = (info->state < 8) ? ST[info->state] : "?";
        if (n > 0) jbuf_putc(&jb, ',');
        jbuf_putc(&jb, '{');
        jbuf_json_kv_int(&jb, "pid", info->pid, false);
        jbuf_json_kv_int(&jb, "ppid", info->father_pid, true);
        jbuf_json_kv_str(&jb, "state", st, true);
        jbuf_json_kv_str(&jb, "cmd", info->cmd, true);
        jbuf_putc(&jb, '}');

        char p1[16], p2[16];
        snprintf(p1, sizeof(p1), "%d", info->pid);
        snprintf(p2, sizeof(p2), "%d", info->father_pid);
        const char* row[] = { p1, p2, st, info->cmd };
        ewok_tbl_add_row(&tbl, row);
        n++;
    }
    free(procs);
#endif
    jbuf_putc(&jb, ']');

    if (ctx->json_mode) {
        ewok_emit_ok(ctx, jb.data, NULL);
    } else if (n == 0) {
        printf("(no process table available)\n");
    } else {
        ewok_tbl_print(&tbl, stdout);
    }

    ewok_tbl_free(&tbl);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}

int cmd_system_display(const ewok_ctx_t* ctx) {
    uint32_t w = 0, h = 0, scale = 1000, rot = 0;
#ifdef __ewokos__
    desk_conn_t* dc = desk_connect(NULL);
    if (!dc) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_unavailable",
                      "failed to connect to deskd", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    desk_display_t di;
    if (desk_get_display(dc, 0, &di) == 0) {
        w = di.width;
        h = di.height;
        scale = di.scale;
        rot = di.rotation;
    }
    desk_disconnect(dc);
#endif
    jbuf_t jb;
    jbuf_init(&jb, 128);
    jbuf_putc(&jb, '{');
    jbuf_json_kv_int(&jb, "width", w, false);
    jbuf_json_kv_int(&jb, "height", h, true);
    jbuf_json_kv_int(&jb, "scale", scale, true);
    jbuf_json_kv_int(&jb, "rotation", rot, true);
    jbuf_putc(&jb, '}');

    char human[128];
    snprintf(human, sizeof(human), "Display 0: %ux%u (scale=%u/1000, rotation=%u)",
             w, h, scale, rot);
    ewok_emit_ok(ctx, jb.data, human);
    jbuf_free(&jb);
    return EWOK_EXIT_OK;
}
