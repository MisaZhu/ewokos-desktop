/* zygote_ipc.c — Fast NSH app/widget launch via /tmp/nsh.zygote.d/ and
 * privileged desktop shell control commands via /tmp/nsh.shell.d/c.*. */
#include "ewok.h"
#include "jdom.h"

#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#ifdef __ewokos__
#include <ewoksys/proc.h>
#else
#include <signal.h>
#endif

static int32_t read_zygote_pid(void) {
    char* s = ewok_read_file(EWOK_ZYGOTE_PID_PATH, NULL);
    if (!s) return -1;
    int32_t pid = (int32_t)strtol(s, NULL, 10);
    free(s);
    if (pid <= 0 || !ewok_pid_alive(pid)) return -1;
    return pid;
}

bool ewok_zygote_launch(const char* app_path, const char* app_id_override) {
    if (!app_path || !app_path[0]) return false;

    int32_t zpid = read_zygote_pid();
    if (zpid > 0 && ewok_dir_exists(EWOK_ZYGOTE_DIR)) {
        static uint32_t s_req = 0;
        char req_path[256];
        snprintf(req_path, sizeof(req_path), "%s/ewok_%d_%u.req",
                 EWOK_ZYGOTE_DIR, (int)getpid(), ++s_req);
        char body[512];
        int n = 0;
        if (app_id_override && app_id_override[0]) {
            n = snprintf(body, sizeof(body), "%s\n%s\n", app_path, app_id_override);
        } else {
            n = snprintf(body, sizeof(body), "%s\n", app_path);
        }
        if (n > 0 && (size_t)n < sizeof(body) &&
            ewok_write_ready_file(req_path, body, (size_t)n)) {
#ifdef __ewokos__
            proc_wakeup_by(zpid, EWOK_ZYGOTE_WAKE_TOKEN);
#else
            (void)kill((pid_t)zpid, SIGUSR1);
#endif
            return true;
        }
    }

    /* Fallback: fork + exec /bin/nsh <app_path> directly */
#if defined(__ewokos__) || defined(EWOK_HAVE_LIBDESK)
    int pid = fork();
    if (pid == 0) {
#ifndef __ewokos__
        (void)setsid();
#endif
        char* argv[3];
        argv[0] = (char*)"/bin/nsh";
        argv[1] = (char*)app_path;
        argv[2] = NULL;
        execv("/bin/nsh", argv);
        _exit(127);
    }
    return pid > 0;
#else
    (void)app_id_override;
    return false;
#endif
}

bool ewok_native_launch(const char* bin_path) {
    if (!bin_path || !bin_path[0] || !ewok_file_exists(bin_path)) return false;
#if defined(__ewokos__) || defined(EWOK_HAVE_LIBDESK)
    int pid = fork();
    if (pid == 0) {
#ifndef __ewokos__
        (void)setsid();
#endif
        char* argv[2];
        argv[0] = (char*)bin_path;
        argv[1] = NULL;
        execv(bin_path, argv);
        _exit(127);
    }
    return pid > 0;
#else
    return false;
#endif
}

bool ewok_shell_send_cmd(const char* json_obj) {
    if (!json_obj || !json_obj[0]) return false;
    (void)ewok_mkdir_p(EWOK_SHELL_CTL_DIR, 0755);
    static uint32_t s_seq = 0;
    char req_path[256];
    snprintf(req_path, sizeof(req_path), "%s/c.%d.%u.json",
             EWOK_SHELL_CTL_DIR, (int)getpid(), ++s_seq);
    char body[768];
    int n = snprintf(body, sizeof(body), "%s\n", json_obj);
    if (n <= 0 || (size_t)n >= sizeof(body)) return false;
    return ewok_write_ready_file(req_path, body, (size_t)n);
}

bool ewok_shell_call(const char* json_obj, int timeout_ms,
                     int* out_rc, char* err_buf, size_t err_cap) {
    if (out_rc) *out_rc = -1;
    if (err_buf && err_cap > 0) err_buf[0] = '\0';
    if (!json_obj || json_obj[0] != '{') {
        if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "invalid shell command JSON");
        return false;
    }
    size_t len = strlen(json_obj);
    while (len > 0 && (json_obj[len - 1] == '\n' || json_obj[len - 1] == ' ')) len--;
    if (len < 2 || json_obj[len - 1] != '}') {
        if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "malformed shell command JSON");
        return false;
    }

    (void)ewok_mkdir_p(EWOK_SHELL_CTL_DIR, 0755);
    static uint32_t s_seq = 0;
    uint32_t seq = ++s_seq;
    int32_t pid = (int32_t)getpid();
    char req_path[256], rep_path[256];
    snprintf(req_path, sizeof(req_path), "%s/c.%d.%u.json",
             EWOK_SHELL_CTL_DIR, (int)pid, seq);
    snprintf(rep_path, sizeof(rep_path), "%s/r.%d.%u.json",
             EWOK_SHELL_CTL_DIR, (int)pid, seq);
    (void)unlink(rep_path);

    jbuf_t jb;
    jbuf_init(&jb, len + 128);
    jbuf_putn(&jb, json_obj, len - 1);
    jbuf_json_kv_str(&jb, "replyPath", rep_path, len > 2);
    jbuf_puts(&jb, "}\n");

    bool wrote = ewok_write_ready_file(req_path, jb.data, jb.len);
    jbuf_free(&jb);
    if (!wrote) {
        if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "failed to enqueue shell command");
        return false;
    }

    int wait_ms = (timeout_ms > 0) ? timeout_ms : 1500;
    uint64_t deadline = ewok_now_ms() + (uint64_t)wait_ms;
    while (ewok_now_ms() < deadline) {
        if (ewok_is_ready_file(rep_path)) {
            char* txt = ewok_read_file(rep_path, NULL);
            (void)unlink(rep_path);
            if (!txt) {
                if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "failed to read shell reply");
                return false;
            }
            jval_t* rep = jval_parse(txt);
            free(txt);
            if (!rep) {
                if (err_buf && err_cap > 0) snprintf(err_buf, err_cap, "malformed shell reply");
                return false;
            }
            bool ok = jval_bool(rep, "ok", false);
            int rc = (int)jval_int(rep, "rc", ok ? 0 : -1);
            if (out_rc) *out_rc = rc;
            if (!ok && err_buf && err_cap > 0) {
                snprintf(err_buf, err_cap, "%s", jval_str(rep, "error", "shell command failed"));
            }
            jval_free(rep);
            return ok;
        }
        ewok_sleep_ms(10);
    }

    (void)unlink(req_path);
    if (err_buf && err_cap > 0) {
        snprintf(err_buf, err_cap, "shell command timed out after %d ms", wait_ms);
    }
    return false;
}
