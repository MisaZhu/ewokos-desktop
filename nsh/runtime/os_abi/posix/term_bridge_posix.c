/* term_bridge_posix.c — Native POSIX/Linux PTY terminal bridge for `/bin/nsh`.
 *
 * Implements the exact `ewok_term_*` FFI contract using standard POSIX 98 PTYs
 * (`posix_openpt`, `grantpt`, `unlockpt`, `ptsname`, `TIOCSWINSZ`, `setsid`,
 * `TIOCSCTTY`) and a lightweight background `poll()` reader thread draining
 * PTY master output into per-session lock-free-checked ring buffers.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif
#if defined(__APPLE__) && !defined(_DARWIN_C_SOURCE)
#define _DARWIN_C_SOURCE /* SIGWINCH, TIOCSCTTY alongside _XOPEN_SOURCE */
#endif
#ifndef _XOPEN_SOURCE
#define _XOPEN_SOURCE 600
#endif

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/wait.h>
#include <termios.h>
#include <unistd.h>

#include <desk_os/desk_os.h>

#define POSIX_TERM_MAX_SESSIONS 8
#define POSIX_TERM_OUT_BUF_SZ   65536

typedef struct {
    uint8_t  data[POSIX_TERM_OUT_BUF_SZ];
    uint32_t head;
    uint32_t tail;
    uint32_t count;
} pterm_ring_t;

typedef struct {
    bool         active;
    bool         closed;
    bool         exited;
    bool         exit_notified;
    int32_t      sid;
    int          master_fd;
    pid_t        child_pid;
    int32_t      exit_code;
    uint16_t     cols;
    uint16_t     rows;
    char         slave_path[64];
    pterm_ring_t out_ring;
} pterm_session_t;

static pthread_mutex_t  g_lock = PTHREAD_MUTEX_INITIALIZER;
static pterm_session_t  g_sessions[POSIX_TERM_MAX_SESSIONS];
static volatile int     g_thread_started = 0;
static volatile int     g_thread_stop    = 0;
static volatile int32_t g_active_count   = 0;
static volatile int32_t g_pending_flags  = 0;

static void ring_push(pterm_ring_t* r, const uint8_t* src, size_t n) {
    for (size_t i = 0; i < n; i++) {
        if (r->count == POSIX_TERM_OUT_BUF_SZ) {
            r->head = (r->head + 1u) % POSIX_TERM_OUT_BUF_SZ;
            r->count--;
        }
        r->data[r->tail] = src[i];
        r->tail = (r->tail + 1u) % POSIX_TERM_OUT_BUF_SZ;
        r->count++;
    }
    if (n > 0)
        __atomic_store_n(&g_pending_flags, 1, __ATOMIC_RELEASE);
}

static size_t ring_pop(pterm_ring_t* r, uint8_t* dst, size_t cap) {
    size_t n = 0;
    while (n < cap && r->count > 0) {
        dst[n++] = r->data[r->head];
        r->head = (r->head + 1u) % POSIX_TERM_OUT_BUF_SZ;
        r->count--;
    }
    return n;
}

static void refresh_flags_locked(void) {
    int32_t active = 0, pending = 0;
    for (int i = 0; i < POSIX_TERM_MAX_SESSIONS; i++) {
        pterm_session_t* s = &g_sessions[i];
        if (!s->active) continue;
        if (!s->closed && !s->exited) active++;
        if (s->out_ring.count > 0 || (s->exited && !s->exit_notified))
            pending = 1;
    }
    __atomic_store_n(&g_active_count, active, __ATOMIC_RELEASE);
    __atomic_store_n(&g_pending_flags, pending, __ATOMIC_RELEASE);
}

static void* pterm_reader_thread(void* arg) {
    (void)arg;
    while (!g_thread_stop) {
        struct pollfd pfds[POSIX_TERM_MAX_SESSIONS];
        int map[POSIX_TERM_MAX_SESSIONS];
        nfds_t nf = 0;

        pthread_mutex_lock(&g_lock);
        for (int i = 0; i < POSIX_TERM_MAX_SESSIONS; i++) {
            pterm_session_t* s = &g_sessions[i];
            if (s->active && !s->closed && s->master_fd >= 0) {
                pfds[nf].fd = s->master_fd;
                pfds[nf].events = POLLIN;
                pfds[nf].revents = 0;
                map[nf] = i;
                nf++;
            }
            if (s->active && !s->exited && s->child_pid > 0) {
                int st = 0;
                pid_t r = waitpid(s->child_pid, &st, WNOHANG);
                if (r == s->child_pid) {
                    s->exited = true;
                    s->exit_code = WIFEXITED(st) ? WEXITSTATUS(st)
                                 : (WIFSIGNALED(st) ? (128 + WTERMSIG(st)) : -1);
                    s->child_pid = -1;
                    refresh_flags_locked();
                }
            }
        }
        pthread_mutex_unlock(&g_lock);

        if (nf == 0) {
            struct timespec ts = { 0, 50 * 1000 * 1000 };
            nanosleep(&ts, NULL);
            continue;
        }

        int pr = poll(pfds, nf, 30);
        if (pr <= 0) continue;

        uint8_t buf[4096];
        for (nfds_t k = 0; k < nf; k++) {
            if (pfds[k].revents == 0) continue;
            int idx = map[k];
            /* Non-blocking read under the lock: the session may have been closed
             * and its fd number reused since poll() returned. */
            pthread_mutex_lock(&g_lock);
            pterm_session_t* s = &g_sessions[idx];
            if (s->active && s->master_fd == pfds[k].fd) {
                ssize_t n = read(pfds[k].fd, buf, sizeof(buf));
                if (n > 0) {
                    ring_push(&s->out_ring, buf, (size_t)n);
                } else if (n == 0 || (n < 0 && errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR)) {
                    close(s->master_fd);
                    s->master_fd = -1;
                }
                refresh_flags_locked();
            }
            pthread_mutex_unlock(&g_lock);
        }
    }
    return NULL;
}

static void ensure_reader_thread_locked(void) {
    if (g_thread_started) return;
    pthread_t th;
    if (pthread_create(&th, NULL, pterm_reader_thread, NULL) == 0) {
        g_thread_started = 1;
        pthread_detach(th);
    }
}

static const char* pick_shell(const char* requested) {
    if (requested != NULL && requested[0] != '\0' && access(requested, X_OK) == 0)
        return requested;
    const char* env_sh = getenv("SHELL");
    if (env_sh != NULL && env_sh[0] != '\0' && access(env_sh, X_OK) == 0)
        return env_sh;
    static const char* const k_shells[] = { "/bin/bash", "/bin/ash", "/bin/sh" };
    for (size_t i = 0; i < sizeof(k_shells) / sizeof(k_shells[0]); i++) {
        if (access(k_shells[i], X_OK) == 0)
            return k_shells[i];
    }
    return "/bin/sh";
}

int32_t ewok_term_spawn(uint16_t cols, uint16_t rows, const char* shell_path, const char* cwd) {
    if (cols == 0) cols = 80;
    if (rows == 0) rows = 24;

    int master_fd = posix_openpt(O_RDWR | O_NOCTTY);
    if (master_fd < 0) return -1;
    if (grantpt(master_fd) != 0 || unlockpt(master_fd) != 0) {
        close(master_fd);
        return -1;
    }
    const char* slave_name = ptsname(master_fd);
    if (slave_name == NULL || slave_name[0] == '\0') {
        close(master_fd);
        return -1;
    }
    char slave_path[64];
    snprintf(slave_path, sizeof(slave_path), "%s", slave_name);

    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_col = cols;
    ws.ws_row = rows;
    (void)ioctl(master_fd, TIOCSWINSZ, &ws);

    int fl = fcntl(master_fd, F_GETFL, 0);
    if (fl >= 0) (void)fcntl(master_fd, F_SETFL, fl | O_NONBLOCK);
    (void)fcntl(master_fd, F_SETFD, FD_CLOEXEC);

    const char* sh = pick_shell(shell_path);

    pthread_mutex_lock(&g_lock);
    int slot = -1;
    for (int i = 0; i < POSIX_TERM_MAX_SESSIONS; i++) {
        if (!g_sessions[i].active) { slot = i; break; }
    }
    if (slot < 0) {
        pthread_mutex_unlock(&g_lock);
        close(master_fd);
        return -1;
    }
    pterm_session_t* s = &g_sessions[slot];
    memset(s, 0, sizeof(*s));
    s->active    = true;
    s->sid       = slot + 1;
    s->master_fd = master_fd;
    s->child_pid = -1;
    s->cols      = cols;
    s->rows      = rows;
    snprintf(s->slave_path, sizeof(s->slave_path), "%s", slave_path);
    ensure_reader_thread_locked();
    pthread_mutex_unlock(&g_lock);

    pid_t pid = fork();
    if (pid < 0) {
        pthread_mutex_lock(&g_lock);
        close(s->master_fd);
        s->master_fd = -1;
        s->active = false;
        refresh_flags_locked();
        pthread_mutex_unlock(&g_lock);
        return -1;
    }
    if (pid == 0) {
        (void)setsid();
        (void)signal(SIGPIPE, SIG_DFL);
        int sfd = open(slave_path, O_RDWR);
        if (sfd < 0) _exit(127);
#ifdef TIOCSCTTY
        (void)ioctl(sfd, TIOCSCTTY, 0);
#endif
        (void)ioctl(sfd, TIOCSWINSZ, &ws);
        dup2(sfd, STDIN_FILENO);
        dup2(sfd, STDOUT_FILENO);
        dup2(sfd, STDERR_FILENO);
        if (sfd > STDERR_FILENO) close(sfd);
        if (cwd != NULL && cwd[0] != '\0') (void)chdir(cwd);
        setenv("TERM", "xterm-256color", 1);
        setenv("COLORTERM", "truecolor", 1);
        execl(sh, sh, "-i", (char*)NULL);
        execl(sh, sh, (char*)NULL);
        _exit(127);
    }

    pthread_mutex_lock(&g_lock);
    s->child_pid = pid;
    refresh_flags_locked();
    int32_t sid = s->sid;
    pthread_mutex_unlock(&g_lock);
    return sid;
}

int32_t ewok_term_write(int32_t sid, const uint8_t* data, size_t len) {
    if (sid < 1 || sid > POSIX_TERM_MAX_SESSIONS || data == NULL || len == 0) return 0;
    pthread_mutex_lock(&g_lock);
    pterm_session_t* s = &g_sessions[sid - 1];
    int fd = (s->active && !s->closed) ? s->master_fd : -1;
    pthread_mutex_unlock(&g_lock);
    if (fd < 0) return -1;
    /* The pty input queue holds a few KiB; wait for the shell to drain it so a
     * large paste is not cut short. Bounded, as this runs on the UI thread. */
    size_t off = 0;
    uint64_t deadline = desk_os_time_ms() + 1000u;
    while (off < len) {
        ssize_t w = write(fd, data + off, len - off);
        if (w > 0) {
            off += (size_t)w;
            continue;
        }
        if (w < 0 && errno == EINTR) continue;
        if (w < 0 && errno != EAGAIN && errno != EWOULDBLOCK) break;
        uint64_t now = desk_os_time_ms();
        if (now >= deadline) break;
        struct pollfd p = { .fd = fd, .events = POLLOUT, .revents = 0 };
        (void)poll(&p, 1, (int)(deadline - now));
    }
    return (off == 0) ? -1 : (int32_t)off;
}

int32_t ewok_term_resize(int32_t sid, uint16_t cols, uint16_t rows) {
    if (sid < 1 || sid > POSIX_TERM_MAX_SESSIONS || cols == 0 || rows == 0) return -1;
    pthread_mutex_lock(&g_lock);
    pterm_session_t* s = &g_sessions[sid - 1];
    if (!s->active || s->closed || s->master_fd < 0) {
        pthread_mutex_unlock(&g_lock);
        return -1;
    }
    s->cols = cols;
    s->rows = rows;
    struct winsize ws;
    memset(&ws, 0, sizeof(ws));
    ws.ws_col = cols;
    ws.ws_row = rows;
    (void)ioctl(s->master_fd, TIOCSWINSZ, &ws);
    if (s->child_pid > 0)
        (void)kill(-s->child_pid, SIGWINCH);
    pthread_mutex_unlock(&g_lock);
    return 0;
}

int32_t ewok_term_poll_output(int32_t sid, uint8_t* out_buf, size_t cap) {
    if (sid < 1 || sid > POSIX_TERM_MAX_SESSIONS || out_buf == NULL || cap == 0) return 0;
    pthread_mutex_lock(&g_lock);
    pterm_session_t* s = &g_sessions[sid - 1];
    size_t got = s->active ? ring_pop(&s->out_ring, out_buf, cap) : 0u;
    refresh_flags_locked();
    pthread_mutex_unlock(&g_lock);
    return (int32_t)got;
}

int32_t ewok_term_poll_exit(int32_t sid, int32_t* out_code) {
    if (sid < 1 || sid > POSIX_TERM_MAX_SESSIONS) return 0;
    pthread_mutex_lock(&g_lock);
    pterm_session_t* s = &g_sessions[sid - 1];
    int32_t exited = 0;
    if (s->active && s->exited && !s->exit_notified) { /* reported exactly once */
        exited = 1;
        s->exit_notified = true;
        if (out_code != NULL) *out_code = s->exit_code;
        refresh_flags_locked();
    }
    pthread_mutex_unlock(&g_lock);
    return exited;
}

int32_t ewok_term_close(int32_t sid) {
    if (sid < 1 || sid > POSIX_TERM_MAX_SESSIONS) return -1;
    pthread_mutex_lock(&g_lock);
    pterm_session_t* s = &g_sessions[sid - 1];
    if (s->active) {
        s->closed = true;
        if (s->master_fd >= 0) {
            close(s->master_fd);
            s->master_fd = -1;
        }
        if (s->child_pid > 0) {
            kill(-s->child_pid, SIGHUP);
            kill(s->child_pid, SIGKILL);
            while (waitpid(s->child_pid, NULL, 0) < 0 && errno == EINTR) {}
            s->child_pid = -1;
        }
        s->active = false;
        refresh_flags_locked();
    }
    pthread_mutex_unlock(&g_lock);
    return 0;
}

void ewok_term_shutdown_all(void) {
    for (int i = 1; i <= POSIX_TERM_MAX_SESSIONS; i++)
        (void)ewok_term_close(i);
}

int32_t ewok_term_active_count(void) {
    return __atomic_load_n(&g_active_count, __ATOMIC_ACQUIRE);
}

int32_t ewok_term_has_events(void) {
    return __atomic_load_n(&g_pending_flags, __ATOMIC_ACQUIRE);
}

int32_t ewok_term_shell_pid(int32_t sid) {
    if (sid < 1 || sid > POSIX_TERM_MAX_SESSIONS) return -1;
    pthread_mutex_lock(&g_lock);
    pterm_session_t* s = &g_sessions[sid - 1];
    int32_t pid = (s->active && s->child_pid > 0) ? (int32_t)s->child_pid : -1;
    pthread_mutex_unlock(&g_lock);
    return pid;
}

int32_t ewok_term_dev_path(char* out_buf, size_t cap) {
    if (out_buf == NULL || cap == 0) return -1;
    pthread_mutex_lock(&g_lock);
    const char* p = "/dev/ptmx";
    for (int i = 0; i < POSIX_TERM_MAX_SESSIONS; i++) {
        if (g_sessions[i].active && g_sessions[i].slave_path[0] != '\0') {
            p = g_sessions[i].slave_path;
            break;
        }
    }
    int n = snprintf(out_buf, cap, "%s", p);
    pthread_mutex_unlock(&g_lock);
    return (n > 0) ? n : -1;
}
