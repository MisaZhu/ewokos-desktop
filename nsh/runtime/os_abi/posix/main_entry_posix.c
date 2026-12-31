/* main_entry_posix.c — Portable POSIX/Linux entry point & COW-fork `--zygote`
 * supervisor for `/bin/nsh`.
 *
 * Mirrors EwokOS `ewok_abi/main_entry.c` with 100% protocol parity:
 *   - `--zygote`: stays strictly single-threaded in C BEFORE initializing
 *     Rust/Tokio/QuickJS/libdesk, so Linux's hardware COW `fork()` shares one
 *     physical copy of the binary across `--shell` and every isolated per-app
 *     child process, launching new apps in milliseconds.
 *   - Writes `/tmp/nsh.zygote.pid`, `/tmp/nsh.shell.pid` (`<pid> <uuid>`),
 *     `/tmp/nsh.capture.d/<pid>`, and polls `/tmp/nsh.zygote.d/` `.req` files with
 *     instant `SIGUSR1` wakeup + 25 ms fallback cadence.
 *   - Reaps exited child processes via `waitpid(-1, ..., WNOHANG)` so zero
 *     zombie processes ever accumulate.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/select.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

#include <desk_os/desk_os.h>

extern int32_t nsh_ewokos_main(int32_t argc, const char* const* argv);

#define ZYGOTE_PID_PATH    "/tmp/nsh.zygote.pid"
#define ZYGOTE_SHELL_PATH  "/tmp/nsh.shell.pid"
#define ZYGOTE_QUEUE_DIR   "/tmp/nsh.zygote.d"
#define ZYGOTE_CAPTURE_DIR "/tmp/nsh.capture.d"
#define NSH_PROCS_DIR      "/tmp/nsh-procs"

static volatile sig_atomic_t g_stop = 0;
static sigset_t g_orig_sigmask;

static void handle_sigusr1(int sig) {
    (void)sig; /* only needs to interrupt pselect() */
}

static void handle_sigterm(int sig) {
    (void)sig;
    g_stop = 1;
}

typedef struct {
    const char* name;
    const char* role_arg;
    bool        is_shell;
    int32_t     pid;
    uint32_t    uuid;
    uint64_t    started_ms;
    uint64_t    next_restart_ms;
    uint32_t    backoff_ms;
} zygote_svc_t;

static void zygote_write_text(const char* path, const char* text) {
    (void)desk_os_write_ready_file(path, (const uint8_t*)text, strlen(text));
}

static bool app_declares_capture_preview(const char* app_path) {
    /* Same rule as ewok_abi/main_entry.c: only a system package under /apps/,
     * looked up by its package directory whatever file inside it was launched. */
    if (app_path == NULL || strncmp(app_path, "/apps/", 6) != 0 || strstr(app_path, "..") != NULL)
        return false;
    size_t name_len = strcspn(app_path + 6, "/");
    char pkg[512];
    int n = snprintf(pkg, sizeof(pkg), "/apps/%.*s/package.json", (int)name_len, app_path + 6);
    if (name_len == 0 || n <= 0 || (size_t)n >= sizeof(pkg))
        return false;
    int sz = 0;
    uint8_t* raw = desk_os_readfile(pkg, &sz);
    if (raw == NULL) return false;
    bool found = (strstr((const char*)raw, "\"ewok.window.setCapturePreview\"") != NULL);
    free(raw);
    return found;
}

static bool zygote_spawn_service(zygote_svc_t* svc, uint64_t now_ms) {
    int sync_fds[2] = { -1, -1 };
    bool use_sync = svc->is_shell && (pipe(sync_fds) == 0);

    pid_t pid = fork();
    if (pid < 0) {
        if (use_sync) { close(sync_fds[0]); close(sync_fds[1]); }
        return false;
    }
    if (pid == 0) {
        (void)setsid();
        signal(SIGUSR1, SIG_DFL);
        (void)sigprocmask(SIG_SETMASK, &g_orig_sigmask, NULL);
        signal(SIGTERM, SIG_DFL);
        signal(SIGINT,  SIG_DFL);
        if (use_sync) {
            close(sync_fds[1]);
            char go = 0;
            (void)read(sync_fds[0], &go, 1);
            close(sync_fds[0]);
        }
        const char* child_argv[3] = { "/bin/nsh", svc->role_arg, NULL };
        _exit((int)nsh_ewokos_main(2, child_argv));
    }

    svc->pid        = (int32_t)pid;
    svc->uuid       = (uint32_t)pid;
    svc->started_ms = now_ms;
    svc->next_restart_ms = 0u;

    if (svc->is_shell) {
        char buf[64];
        snprintf(buf, sizeof(buf), "%d %u\n", (int)svc->pid, svc->uuid);
        zygote_write_text(ZYGOTE_SHELL_PATH, buf);
    }
    if (use_sync) {
        close(sync_fds[0]);
        char go = 1;
        (void)write(sync_fds[1], &go, 1);
        close(sync_fds[1]);
    }
    desk_os_log("nsh-zygote: COW-forked %s (pid=%d)\n", svc->name, (int)svc->pid);
    return true;
}

static bool is_forbidden_queue_arg(const char* tok) {
    return strcmp(tok, "--shell") == 0 ||
           strcmp(tok, "--zygote") == 0 ||
           strcmp(tok, "--daemon") == 0 ||
           strcmp(tok, "--app-daemon") == 0 ||
           strcmp(tok, "-d") == 0;
}

static const char* queue_app_target(const char* const* argv, int argc) {
    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "--app-id") == 0 || strcmp(argv[i], "-a") == 0 ||
            strcmp(argv[i], "--restore") == 0) {
            i++;
            continue;
        }
        if (argv[i][0] != '-')
            return argv[i];
    }
    return NULL;
}

static void zygote_spawn_queued_line(char* line) {
    const char* argv_buf[24];
    int argc_buf = 0;
    argv_buf[argc_buf++] = "/bin/nsh";
    /* Always pass --no-zygote to children forked by Zygote so they never
     * re-delegate back into ZYGOTE_QUEUE_DIR. */
    argv_buf[argc_buf++] = "--no-zygote";

    char* p = line;
    while (*p != '\0' && argc_buf < 23) {
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n')
            p++;
        if (*p == '\0')
            break;
        char* start = p;
        while (*p != '\0' && *p != ' ' && *p != '\t' && *p != '\r' && *p != '\n')
            p++;
        if (*p != '\0')
            *p++ = '\0';
        if (is_forbidden_queue_arg(start))
            continue;
        argv_buf[argc_buf++] = start;
    }
    argv_buf[argc_buf] = NULL;
    if (argc_buf <= 2)
        return;

    const char* target = queue_app_target(argv_buf, argc_buf);
    bool grant_cap = app_declares_capture_preview(target);
    int sync_fds[2] = { -1, -1 };
    bool use_sync = grant_cap && (pipe(sync_fds) == 0);

    pid_t pid = fork();
    if (pid < 0) {
        if (use_sync) { close(sync_fds[0]); close(sync_fds[1]); }
        return;
    }
    if (pid == 0) {
        (void)setsid();
        signal(SIGUSR1, SIG_DFL);
        (void)sigprocmask(SIG_SETMASK, &g_orig_sigmask, NULL);
        signal(SIGTERM, SIG_DFL);
        signal(SIGINT,  SIG_DFL);
        if (use_sync) {
            close(sync_fds[1]);
            char go = 0;
            (void)read(sync_fds[0], &go, 1);
            close(sync_fds[0]);
        }
        _exit((int)nsh_ewokos_main(argc_buf, argv_buf));
    }

    if (grant_cap) {
        (void)desk_os_mkdir_p(ZYGOTE_CAPTURE_DIR, 0755);
        char cpath[128], buf[64];
        snprintf(cpath, sizeof(cpath), "%s/%d", ZYGOTE_CAPTURE_DIR, (int)pid);
        snprintf(buf, sizeof(buf), "%d %u\n", (int)pid, (uint32_t)pid);
        zygote_write_text(cpath, buf);
    }
    if (use_sync) {
        close(sync_fds[0]);
        char go = 1;
        (void)write(sync_fds[1], &go, 1);
        close(sync_fds[1]);
    }
    desk_os_log("nsh-zygote: COW-forked app '%s' (pid=%d, cap=%d)\n",
                target ? target : argv_buf[2], (int)pid, grant_cap ? 1 : 0);
}

static void zygote_drain_queue(void) {
    DIR* d = opendir(ZYGOTE_QUEUE_DIR);
    if (d == NULL) return;
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL) {
        if (ent->d_name[0] == '\0' || ent->d_name[0] == '.') continue;
        if (strstr(ent->d_name, ".tmp.") != NULL) continue;

        char full[512];
        int n = snprintf(full, sizeof(full), "%s/%s", ZYGOTE_QUEUE_DIR, ent->d_name);
        if (n <= 0 || (size_t)n >= sizeof(full)) continue;

        /* Match ewok_abi/main_entry.c: accept any ready queue file (r.<pid>.<seq>
         * from Shell/Dock/Spotlight or *.req from CLI) once mode 0044 is set. */
        struct stat st;
        if (stat(full, &st) != 0 || !S_ISREG(st.st_mode) || (st.st_mode & 0044) != 0044)
            continue;

        int sz = 0;
        uint8_t* raw = desk_os_readfile(full, &sz);
        unlink(full);
        if (raw == NULL || sz <= 0) { free(raw); continue; }

        zygote_spawn_queued_line((char*)raw);
        free(raw);
    }
    closedir(d);
}

static void zygote_reap_children(zygote_svc_t* shell) {
    int st = 0;
    for (;;) {
        pid_t dead = waitpid(-1, &st, WNOHANG);
        if (dead <= 0) break;
        if (shell != NULL && (int32_t)dead == shell->pid)
            shell->pid = -1;
        char cpath[128];
        snprintf(cpath, sizeof(cpath), "%s/%d", ZYGOTE_CAPTURE_DIR, (int)dead);
        unlink(cpath);
    }
}

static int run_zygote_supervisor(void) {
    signal(SIGPIPE, SIG_IGN);
    signal(SIGUSR1, handle_sigusr1);
    signal(SIGTERM, handle_sigterm);
    signal(SIGINT,  handle_sigterm);

    /* Keep these blocked except inside pselect(), so a wakeup that lands between
     * the queue scan and the wait is never lost. */
    sigset_t block;
    sigemptyset(&block);
    sigaddset(&block, SIGUSR1);
    sigaddset(&block, SIGTERM);
    sigaddset(&block, SIGINT);
    (void)sigprocmask(SIG_BLOCK, &block, &g_orig_sigmask);

    (void)desk_os_mkdir_p(ZYGOTE_QUEUE_DIR, 0777);
    (void)desk_os_mkdir_p(ZYGOTE_CAPTURE_DIR, 0755);
    (void)desk_os_mkdir_p(NSH_PROCS_DIR, 0777);

    char pid_buf[32];
    snprintf(pid_buf, sizeof(pid_buf), "%d\n", (int)getpid());
    zygote_write_text(ZYGOTE_PID_PATH, pid_buf);

    zygote_svc_t shell = {
        "nsh-shell", "--shell", true, -1, 0u, 0u, 0u, 500u
    };

    uint64_t now = desk_os_time_ms();
    zygote_spawn_service(&shell, now);

    while (!g_stop) {
        zygote_reap_children(&shell);
        zygote_drain_queue();

        now = desk_os_time_ms();
        if (shell.pid > 0 && desk_os_pid_alive(shell.pid)) {
            if (shell.backoff_ms > 500u && now >= shell.started_ms + 15000u)
                shell.backoff_ms = 500u;
        } else {
            if (shell.next_restart_ms == 0u) {
                desk_os_log("nsh-zygote: %s exited, restarting in %u ms\n",
                            shell.name, shell.backoff_ms);
                shell.next_restart_ms = now + shell.backoff_ms;
                shell.backoff_ms = (shell.backoff_ms < 4000u) ? (shell.backoff_ms * 2u) : 4000u;
            } else if (now >= shell.next_restart_ms) {
                zygote_spawn_service(&shell, now);
            }
        }

        /* SIGUSR1 wakes this immediately; the timeout only covers child exits
         * and queue writers that do not signal. */
        struct timespec ts = { 0, 100 * 1000 * 1000 };
        (void)pselect(0, NULL, NULL, NULL, &ts, &g_orig_sigmask);
    }

    if (shell.pid > 0)
        kill((pid_t)shell.pid, SIGTERM);
    unlink(ZYGOTE_PID_PATH);
    unlink(ZYGOTE_SHELL_PATH);
    return 0;
}

int main(int argc, char** argv) {
    signal(SIGPIPE, SIG_IGN);
    if (argc >= 2 && strcmp(argv[1], "--zygote") == 0)
        return run_zygote_supervisor();
    return (int)nsh_ewokos_main((int32_t)argc, (const char* const*)argv);
}
