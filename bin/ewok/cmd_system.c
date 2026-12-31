/* cmd_system.c — System, process & display introspection commands. */
#include "ewok.h"

#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifdef EWOK_HAVE_LIBDESK
#include <desk/client.h>
#endif

#ifdef __ewokos__
#include <ewoksys/proc.h>
#include <ewoksys/syscall.h>
#include <procinfo.h>
#elif defined(__linux__)
#include <ctype.h>
#include <dirent.h>
#endif

static const char* ewok_os_name(void) {
#if defined(__ewokos__)
    return "EwokOS";
#elif defined(__linux__)
    return "Linux";
#elif defined(__APPLE__)
    return "macOS";
#else
    return "POSIX";
#endif
}

static const char* ewok_arch_name(void) {
#if defined(__aarch64__) || defined(_M_ARM64)
    return "aarch64";
#elif defined(__x86_64__) || defined(_M_X64)
    return "x86_64";
#elif defined(__riscv)
    return "riscv64";
#else
    return "unknown";
#endif
}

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
    jbuf_json_kv_str(&jb, "os", ewok_os_name(), false);
    jbuf_json_kv_str(&jb, "arch", ewok_arch_name(), true);
    jbuf_json_kv_str(&jb, "cliVersion", EWOK_CLI_VERSION, true);
    jbuf_json_kv_int(&jb, "uptimeMs", (int64_t)up_ms, true);
    jbuf_json_kv_int(&jb, "packages", reg.pkg_count, true);
    jbuf_json_kv_int(&jb, "entities", reg.count, true);
    jbuf_json_kv_int(&jb, "runningEntities", live_inst, true);
    jbuf_putc(&jb, '}');

    char human[256];
    snprintf(human, sizeof(human),
             "%s (%s) | ewok-cli %s | uptime %llus | %d packages, %d entities (%d running)",
             ewok_os_name(), ewok_arch_name(), EWOK_CLI_VERSION,
             (unsigned long long)(up_ms / 1000u),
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
#elif defined(__linux__)
    DIR* proc_dir = opendir("/proc");
    if (proc_dir != NULL) {
        struct dirent* de;
        while ((de = readdir(proc_dir)) != NULL) {
            if (!isdigit((unsigned char)de->d_name[0])) continue;
            int pid = atoi(de->d_name);
            if (pid <= 0) continue;
            char stat_path[64], cmd_path[64];
            snprintf(stat_path, sizeof(stat_path), "/proc/%d/stat", pid);
            snprintf(cmd_path, sizeof(cmd_path), "/proc/%d/cmdline", pid);
            char* sbuf = ewok_read_file(stat_path, NULL);
            if (!sbuf) continue;
            int ppid = 0;
            char state_ch = '?';
            char comm[64] = {0};
            char* lp = strchr(sbuf, '(');
            char* rp = strrchr(sbuf, ')');
            if (lp && rp && rp > lp) {
                size_t cl = (size_t)(rp - lp - 1);
                if (cl >= sizeof(comm)) cl = sizeof(comm) - 1;
                memcpy(comm, lp + 1, cl);
                comm[cl] = '\0';
                (void)sscanf(rp + 2, "%c %d", &state_ch, &ppid);
            }
            free(sbuf);
            const char* st = (state_ch == 'R') ? "running" :
                             (state_ch == 'S' || state_ch == 'I') ? "sleeping" :
                             (state_ch == 'Z') ? "zombie" :
                             (state_ch == 'D') ? "block" : "wait";
            size_t clen = 0;
            char* cbuf = ewok_read_file(cmd_path, &clen);
            char cmd[192] = {0};
            if (cbuf && clen > 0) {
                size_t copy = clen < sizeof(cmd) - 1 ? clen : sizeof(cmd) - 1;
                for (size_t k = 0; k < copy; k++)
                    cmd[k] = (cbuf[k] == '\0') ? ' ' : cbuf[k];
                while (copy > 0 && cmd[copy - 1] == ' ') copy--;
                cmd[copy] = '\0';
            }
            free(cbuf);
            if (cmd[0] == '\0')
                snprintf(cmd, sizeof(cmd), "[%s]", comm);

            if (n > 0) jbuf_putc(&jb, ',');
            jbuf_putc(&jb, '{');
            jbuf_json_kv_int(&jb, "pid", pid, false);
            jbuf_json_kv_int(&jb, "ppid", ppid, true);
            jbuf_json_kv_str(&jb, "state", st, true);
            jbuf_json_kv_str(&jb, "cmd", cmd, true);
            jbuf_putc(&jb, '}');

            char p1[16], p2[16];
            snprintf(p1, sizeof(p1), "%d", pid);
            snprintf(p2, sizeof(p2), "%d", ppid);
            const char* row[] = { p1, p2, st, cmd };
            ewok_tbl_add_row(&tbl, row);
            n++;
        }
        closedir(proc_dir);
    }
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
    const char* mode_str = ewok_ctx_get_kv(ctx, "mode");
    if (!mode_str && ctx->npos >= 1)
        mode_str = ctx->pos[0];

#ifdef EWOK_HAVE_LIBDESK
    desk_conn_t* dc = desk_connect(NULL);
    if (!dc) {
        ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "deskd_unavailable",
                      "failed to connect to deskd", NULL);
        return EWOK_EXIT_RUNTIME;
    }
    if (mode_str && mode_str[0]) {
        unsigned int req_w = 0, req_h = 0;
        if (sscanf(mode_str, "%ux%u", &req_w, &req_h) != 2 ||
            req_w < 320 || req_h < 240 || req_w > 5120 || req_h > 5120) {
            desk_disconnect(dc);
            ewok_emit_err(ctx, EWOK_EXIT_PARAMS, "invalid_mode",
                          "expected --mode <width>x<height> (e.g. 920x540)", NULL);
            return EWOK_EXIT_PARAMS;
        }
        int32_t rc = desk_set_display_mode(dc, 0, req_w, req_h);
        if (rc != 0) {
            desk_disconnect(dc);
            ewok_emit_err(ctx, EWOK_EXIT_RUNTIME, "display_mode_failed",
                          "failed to set display mode", NULL);
            return EWOK_EXIT_RUNTIME;
        }
    }
    desk_display_t di;
    if (desk_get_display(dc, 0, &di) == 0) {
        w = di.width;
        h = di.height;
        scale = di.scale;
        rot = di.rotation;
    }
    desk_disconnect(dc);
#else
    (void)mode_str;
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
