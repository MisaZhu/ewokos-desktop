/* os_bridge_posix.c — Portable POSIX/Linux OS services bridge for `/bin/nsh`.
 *
 * Implements the OS-specific subset of the `ewok_*` C FFI for Linux (Unkernel,
 * Alpine, Debian, Android), macOS, and BSD:
 *   - VFS directory listing (`opendir`/`readdir`/`lstat`)
 *   - Wallpaper decoding & cached Cover/Contain/Fill/Center scaling via
 *     `nsh_decode_image_argb` (zero C libpng/libjpeg dependency)
 *   - Process launching & zygote `SIGUSR1` wakeup
 *   - Real Linux `/proc` & `uname()` hardware telemetry (`ewok_sys_hardware_json`)
 *   - Standard POSIX BSD sockets (`ewok_net_tcp_probe`, `ewok_net_http_request`,
 *     `ewok_tcp_*`), TLS stubs, and `/bin/sh -c` exec (`ewok_sys_exec`).
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include <arpa/inet.h>
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/time.h>
#include <sys/utsname.h>
#include <sys/wait.h>
#include <unistd.h>

#include <desk_os/desk_os.h>

extern uint32_t* nsh_decode_image_argb(const char* path, int32_t* out_w, int32_t* out_h);
extern void      nsh_free_image_argb(uint32_t* ptr, int32_t w, int32_t h);

/* ---- Zygote Wakeup & Detached Process Launch ------------------------------ */

void ewok_zygote_wakeup(int32_t pid) {
    if (pid > 0)
        (void)kill((pid_t)pid, SIGUSR1);
}

int32_t ewok_spawn_detached(const char* const* argv, int32_t argc) {
    if (argv == NULL || argc <= 0 || argv[0] == NULL)
        return -1;
    return desk_os_spawn_detached(argv, argc);
}

/* ---- Native VFS Directory Listing ----------------------------------------- */

typedef struct {
    char     name[128];
    uint32_t kind; /* 0=unknown, 1=dir, 2=file, 3=link, 4=pipe, 5=char, 6=block */
    uint32_t mode;
    int64_t  size;
} ewok_vfs_entry_t;

int32_t ewok_vfs_list(const char* path, ewok_vfs_entry_t* out, uint32_t cap) {
    if (path == NULL || out == NULL || cap == 0u)
        return -1;
    DIR* d = opendir(path);
    if (d == NULL)
        return -1;
    uint32_t count = 0u;
    struct dirent* ent;
    while ((ent = readdir(d)) != NULL && count < cap) {
        if (strcmp(ent->d_name, ".") == 0 || strcmp(ent->d_name, "..") == 0)
            continue;
        ewok_vfs_entry_t* dst = &out[count];
        memset(dst, 0, sizeof(*dst));
        strncpy(dst->name, ent->d_name, sizeof(dst->name) - 1u);

        char full[1024];
        size_t plen = strlen(path);
        if (plen > 0 && path[plen - 1] == '/')
            snprintf(full, sizeof(full), "%s%s", path, ent->d_name);
        else
            snprintf(full, sizeof(full), "%s/%s", path, ent->d_name);

        struct stat st;
        if (lstat(full, &st) == 0) {
            dst->mode = (uint32_t)(st.st_mode & 07777u);
            dst->size = (int64_t)st.st_size;
            if (S_ISDIR(st.st_mode))       dst->kind = 1u;
            else if (S_ISREG(st.st_mode))  dst->kind = 2u;
            else if (S_ISLNK(st.st_mode))  dst->kind = 3u;
            else if (S_ISFIFO(st.st_mode)) dst->kind = 4u;
            else if (S_ISCHR(st.st_mode))  dst->kind = 5u;
            else if (S_ISBLK(st.st_mode))  dst->kind = 6u;
        }
        count++;
    }
    closedir(d);
    return (int32_t)count;
}

/* ---- Wallpaper Decoder & Cached Scaler ------------------------------------ */

static char      g_bg_path[512];
static int32_t   g_bg_dw = 0, g_bg_dh = 0, g_bg_fit = -1;
static uint32_t* g_bg_scaled = NULL;
static uint64_t  g_bg_last_use_us = 0u;

uint64_t ewok_os_bg_cache_bytes(void) {
    if (g_bg_scaled == NULL || g_bg_dw <= 0 || g_bg_dh <= 0) return 0u;
    return (uint64_t)g_bg_dw * (uint64_t)g_bg_dh * 4u;
}

void ewok_bg_clear(void) {
    free(g_bg_scaled);
    g_bg_scaled = NULL;
    g_bg_path[0] = '\0';
    g_bg_dw = 0;
    g_bg_dh = 0;
    g_bg_fit = -1;
    g_bg_last_use_us = 0u;
}

void ewok_bg_trim(uint64_t idle_us) {
    if (g_bg_scaled == NULL) return;
    uint64_t now = desk_os_time_us();
    if (now > g_bg_last_use_us && (now - g_bg_last_use_us) >= idle_us)
        ewok_bg_clear();
}

static bool bg_prepare(const char* path, int32_t dw, int32_t dh, int32_t fit_mode) {
    if (g_bg_scaled != NULL && g_bg_dw == dw && g_bg_dh == dh &&
        g_bg_fit == fit_mode && strcmp(g_bg_path, path) == 0) {
        g_bg_last_use_us = desk_os_time_us();
        return true;
    }

    int32_t sw = 0, sh = 0;
    uint32_t* src = nsh_decode_image_argb(path, &sw, &sh);
    if (src == NULL || sw <= 0 || sh <= 0)
        return false;

    uint32_t* scaled = (uint32_t*)malloc((size_t)dw * (size_t)dh * 4u);
    if (scaled == NULL) {
        nsh_free_image_argb(src, sw, sh);
        return false;
    }

    /* Compute fit transform: 0=cover, 1=contain, 2=fill/stretch, 3=center. */
    int32_t rx = 0, ry = 0, rw = dw, rh = dh;
    if (fit_mode == 0) { /* cover */
        if ((int64_t)sw * dh > (int64_t)sh * dw) {
            rh = dh;
            rw = (int32_t)(((int64_t)sw * dh + sh / 2) / sh);
        } else {
            rw = dw;
            rh = (int32_t)(((int64_t)sh * dw + sw / 2) / sw);
        }
        rx = (dw - rw) / 2;
        ry = (dh - rh) / 2;
    } else if (fit_mode == 1) { /* contain */
        if ((int64_t)sw * dh > (int64_t)sh * dw) {
            rw = dw;
            rh = (int32_t)(((int64_t)sh * dw + sw / 2) / sw);
        } else {
            rh = dh;
            rw = (int32_t)(((int64_t)sw * dh + sh / 2) / sh);
        }
        rx = (dw - rw) / 2;
        ry = (dh - rh) / 2;
    } else if (fit_mode == 3) { /* center */
        rw = sw; rh = sh;
        rx = (dw - rw) / 2;
        ry = (dh - rh) / 2;
    }
    if (rw < 1) rw = 1;
    if (rh < 1) rh = 1;

    for (int32_t y = 0; y < dh; y++) {
        uint32_t* drow = scaled + (size_t)y * (size_t)dw;
        int32_t ly = y - ry;
        if (ly < 0 || ly >= rh) {
            for (int32_t x = 0; x < dw; x++) drow[x] = 0xFF0E131Du;
            continue;
        }
        int32_t sy = (int32_t)(((int64_t)ly * sh) / rh);
        if (sy < 0) sy = 0;
        if (sy >= sh) sy = sh - 1;
        const uint32_t* srow = src + (size_t)sy * (size_t)sw;
        for (int32_t x = 0; x < dw; x++) {
            int32_t lx = x - rx;
            if (lx < 0 || lx >= rw) {
                drow[x] = 0xFF0E131Du;
            } else {
                int32_t sx = (int32_t)(((int64_t)lx * sw) / rw);
                if (sx < 0) sx = 0;
                if (sx >= sw) sx = sw - 1;
                drow[x] = srow[sx] | 0xFF000000u;
            }
        }
    }

    nsh_free_image_argb(src, sw, sh);
    ewok_bg_clear();
    strncpy(g_bg_path, path, sizeof(g_bg_path) - 1u);
    g_bg_dw = dw;
    g_bg_dh = dh;
    g_bg_fit = fit_mode;
    g_bg_scaled = scaled;
    g_bg_last_use_us = desk_os_time_us();
    return true;
}

int32_t ewok_blit_bg_scaled_rect(const char* path, uint32_t* dst,
                                 int32_t dw, int32_t dh, uint32_t dst_stride_bytes,
                                 int32_t fit_mode,
                                 int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    /* Contract matches ewok_abi/desk_bridge.c: returns 1 on success, 0 on failure. */
    if (path == NULL || path[0] == '\0' || dst == NULL || dw <= 0 || dh <= 0) return 0;

    int32_t x0 = cx < 0 ? 0 : cx;
    int32_t y0 = cy < 0 ? 0 : cy;
    int32_t x1 = (cx + cw > dw) ? dw : (cx + cw);
    int32_t y1 = (cy + ch > dh) ? dh : (cy + ch);
    if (x0 >= x1 || y0 >= y1) return 1;

    if (!bg_prepare(path, dw, dh, fit_mode)) return 0;

    uint32_t dstride_px = dst_stride_bytes / 4u;
    size_t row_bytes = (size_t)(x1 - x0) * 4u;
    for (int32_t y = y0; y < y1; y++) {
        memcpy(dst + (size_t)y * dstride_px + (size_t)x0,
               g_bg_scaled + (size_t)y * (size_t)dw + (size_t)x0,
               row_bytes);
    }
    return 1;
}

/* ---- Device Probe, Hardware Telemetry (/proc) & Audio --------------------- */

int32_t ewok_dev_exists(const char* dev_path) {
    if (dev_path == NULL || dev_path[0] == '\0') return 0;
    if (strcmp(dev_path, "/dev/desk") == 0) {
        const char* sp = getenv("DESK_SOCKET");
        if (sp == NULL || sp[0] == '\0') sp = "/run/desk/desk.sock";
        return (access(sp, F_OK) == 0) ? 1 : 0;
    }
    return (access(dev_path, F_OK) == 0) ? 1 : 0;
}

int32_t ewok_dev_cmd(const char* dev_path, const char* cmd, char* out, uint32_t cap) {
    (void)dev_path;
    (void)cmd;
    if (out != NULL && cap > 0u) out[0] = '\0';
    return -1;
}

static void append_fmt(char* out, uint32_t cap, size_t* pos, const char* fmt, ...) {
    if (*pos + 1u >= cap) return;
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(out + *pos, cap - *pos, fmt, ap);
    va_end(ap);
    if (n > 0) {
        size_t rem = cap - 1u - *pos;
        *pos += ((size_t)n < rem) ? (size_t)n : rem;
    }
}

static void append_json_escaped(char* out, uint32_t cap, size_t* pos, const char* s) {
    if (s == NULL) return;
    for (const unsigned char* p = (const unsigned char*)s; *p != '\0'; p++) {
        if (*p == '"' || *p == '\\')
            append_fmt(out, cap, pos, "\\%c", (char)*p);
        else if (*p >= 0x20u && *p < 0x7Fu)
            append_fmt(out, cap, pos, "%c", (char)*p);
    }
}

#if defined(__linux__)
static uint64_t g_prev_core_total[32];
static uint64_t g_prev_core_idle[32];
static bool     g_prev_core_valid[32];

static void sample_linux_core_busy(long ncpu, int out_busy[32]) {
    for (long i = 0; i < ncpu && i < 32; i++) out_busy[i] = 0;
    FILE* f = fopen("/proc/stat", "r");
    if (f == NULL) return;
    char line[256];
    while (fgets(line, sizeof(line), f) != NULL) {
        if (strncmp(line, "cpu", 3) != 0 || !isdigit((unsigned char)line[3])) continue;
        int idx = atoi(line + 3);
        if (idx < 0 || idx >= ncpu || idx >= 32) continue;
        unsigned long long user = 0, nice = 0, sys = 0, idle = 0, iowait = 0, irq = 0, softirq = 0, steal = 0;
        const char* sp = strchr(line, ' ');
        if (sp == NULL) continue;
        int n = sscanf(sp, "%llu %llu %llu %llu %llu %llu %llu %llu",
                       &user, &nice, &sys, &idle, &iowait, &irq, &softirq, &steal);
        if (n < 4) continue;
        uint64_t idle_all = (uint64_t)(idle + iowait);
        uint64_t total = (uint64_t)(user + nice + sys + idle + iowait + irq + softirq + steal);
        if (g_prev_core_valid[idx] && total > g_prev_core_total[idx]) {
            uint64_t dt = total - g_prev_core_total[idx];
            uint64_t di = (idle_all >= g_prev_core_idle[idx]) ? (idle_all - g_prev_core_idle[idx]) : 0u;
            uint64_t busy = (dt > di) ? (dt - di) : 0u;
            int pct = (int)((busy * 100ull) / dt);
            if (pct < 0) pct = 0;
            if (pct > 100) pct = 100;
            out_busy[idx] = pct;
        }
        g_prev_core_total[idx] = total;
        g_prev_core_idle[idx] = idle_all;
        g_prev_core_valid[idx] = true;
    }
    fclose(f);
}
#endif

int32_t ewok_sys_hardware_json(char* out, uint32_t cap) {
    if (out == NULL || cap < 256u) return -1;
    out[0] = '\0';

    struct utsname u;
    memset(&u, 0, sizeof(u));
    (void)uname(&u);
    const char* machine = u.sysname[0] ? u.sysname : "Linux";
    const char* arch    = u.machine[0] ? u.machine : "aarch64";

    long pg = sysconf(_SC_PAGESIZE);
    if (pg <= 0) pg = 4096;
    long ncpu = sysconf(_SC_NPROCESSORS_ONLN);
    if (ncpu <= 0) ncpu = 1;
    if (ncpu > 32) ncpu = 32;

    uint64_t mem_total = 0u, mem_avail = 0u, mem_free = 0u, mem_shm = 0u;
    uint64_t uptime_sec = desk_os_time_ms() / 1000u;
    int proc_count = 0;
    int core_busy[32];
    for (long i = 0; i < 32; i++) core_busy[i] = 0;

#if defined(__linux__)
    sample_linux_core_busy(ncpu, core_busy);
    {
        FILE* f = fopen("/proc/meminfo", "r");
        if (f != NULL) {
            char line[128];
            while (fgets(line, sizeof(line), f) != NULL) {
                unsigned long long val = 0;
                if (sscanf(line, "MemTotal: %llu kB", &val) == 1)      mem_total = val * 1024ull;
                else if (sscanf(line, "MemAvailable: %llu kB", &val) == 1) mem_avail = val * 1024ull;
                else if (sscanf(line, "MemFree: %llu kB", &val) == 1)  mem_free = val * 1024ull;
                else if (sscanf(line, "Shmem: %llu kB", &val) == 1)    mem_shm = val * 1024ull;
            }
            fclose(f);
        }
        f = fopen("/proc/uptime", "r");
        if (f != NULL) {
            double up = 0.0;
            if (fscanf(f, "%lf", &up) == 1 && up >= 0.0)
                uptime_sec = (uint64_t)up;
            fclose(f);
        }
        DIR* pd = opendir("/proc");
        if (pd != NULL) {
            struct dirent* de;
            while ((de = readdir(pd)) != NULL) {
                if (isdigit((unsigned char)de->d_name[0])) proc_count++;
            }
            closedir(pd);
        }
    }
#endif
    if (mem_avail == 0u) mem_avail = mem_free;
    uint64_t mem_used = (mem_total >= mem_avail) ? (mem_total - mem_avail) : 0u;

    size_t pos = 0;
    append_fmt(out, cap, &pos, "{\"machine\":\"");
    append_json_escaped(out, cap, &pos, machine);
    append_fmt(out, cap, &pos, "\",\"arch\":\"");
    append_json_escaped(out, cap, &pos, arch);
    append_fmt(out, cap, &pos,
        "\",\"pageSizeKb\":%u,\"cores\":%ld,\"uptimeSec\":%llu,\"svcTotal\":0,"
        "\"taskCount\":%d,\"procCount\":%d,\"coreBusy\":[",
        (unsigned)(pg / 1024), ncpu, (unsigned long long)uptime_sec,
        proc_count, proc_count);
    for (long i = 0; i < ncpu; i++)
        append_fmt(out, cap, &pos, "%s%d", i ? "," : "", core_busy[i]);
    append_fmt(out, cap, &pos,
        "],\"mem\":{\"phyTotal\":%llu,\"usable\":%llu,\"managed\":%llu,\"used\":%llu,"
        "\"free\":%llu,\"kernelCore\":0,\"shm\":%llu,\"dmaUsed\":0,"
        "\"firmware\":0,\"kmallocUsed\":0,\"kmallocCap\":0},"
        "\"mmio\":{\"phyBase\":\"0x00000000\",\"size\":0},\"devices\":{"
        "\"disp0\":{\"path\":\"/dev/fb0\",\"present\":%s,\"pid\":0,\"driver\":\"fbdev\"},"
        "\"desk\":{\"path\":\"/run/desk/desk.sock\",\"present\":%s,\"pid\":0,\"driver\":\"deskd\"}"
        "}}",
        (unsigned long long)mem_total,
        (unsigned long long)mem_total,
        (unsigned long long)mem_total,
        (unsigned long long)mem_used,
        (unsigned long long)mem_avail,
        (unsigned long long)mem_shm,
        (access("/dev/fb0", F_OK) == 0) ? "true" : "false",
        ewok_dev_exists("/dev/desk") ? "true" : "false");
    return (int32_t)pos;
}

static int32_t g_soft_vol = 80;

int32_t ewok_audio_query(int32_t* out_vol, int32_t* out_streams) {
    if (out_vol)     *out_vol = g_soft_vol;
    if (out_streams) *out_streams = 0;
    return 0;
}

int32_t ewok_audio_set_volume(int32_t vol) {
    if (vol < 0) vol = 0;
    if (vol > 100) vol = 100;
    g_soft_vol = vol;
    return 0;
}

/* ---- Standard POSIX BSD Sockets & HTTP/TCP -------------------------------- */

static int resolve_host_ipv4(const char* host, struct in_addr* out) {
    if (host == NULL || out == NULL) return -1;
    if (inet_pton(AF_INET, host, out) == 1) return 0;
    struct addrinfo hints, *res = NULL;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(host, NULL, &hints, &res) != 0 || res == NULL)
        return -1;
    *out = ((struct sockaddr_in*)res->ai_addr)->sin_addr;
    freeaddrinfo(res);
    return 0;
}

static void apply_timeouts(int fd, int32_t timeout_ms) {
    if (timeout_ms <= 0) timeout_ms = 5000;
    struct timeval tv;
    tv.tv_sec  = timeout_ms / 1000;
    tv.tv_usec = (timeout_ms % 1000) * 1000;
    (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    (void)setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
}

int32_t ewok_tcp_connect(const char* host, uint16_t port, int32_t timeout_ms) {
    if (host == NULL || port == 0) return -1;
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_port = htons(port);
    if (resolve_host_ipv4(host, &addr.sin_addr) != 0)
        return -2;

    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return -3;
    (void)fcntl(fd, F_SETFD, FD_CLOEXEC);
    int fl = fcntl(fd, F_GETFL, 0);
    if (fl >= 0) (void)fcntl(fd, F_SETFL, fl | O_NONBLOCK);

    int rc = connect(fd, (struct sockaddr*)&addr, sizeof(addr));
    if (rc < 0 && errno != EINPROGRESS) {
        close(fd);
        return -4;
    }
    if (rc < 0) {
        struct pollfd pfd = { .fd = fd, .events = POLLOUT, .revents = 0 };
        int pr = poll(&pfd, 1, timeout_ms > 0 ? timeout_ms : 5000);
        int so_err = 0;
        socklen_t sl = sizeof(so_err);
        if (pr <= 0 || getsockopt(fd, SOL_SOCKET, SO_ERROR, &so_err, &sl) != 0 || so_err != 0) {
            close(fd);
            return -4;
        }
    }
    if (fl >= 0) (void)fcntl(fd, F_SETFL, fl & ~O_NONBLOCK);
    apply_timeouts(fd, timeout_ms);
    return (int32_t)fd;
}

int32_t ewok_net_tcp_probe(const char* host, uint16_t port, int32_t timeout_ms, int32_t* out_rtt_ms) {
    uint64_t t0 = desk_os_time_ms();
    int32_t fd = ewok_tcp_connect(host, port, timeout_ms);
    if (fd < 0) return fd;
    uint64_t dt = desk_os_time_ms() - t0;
    if (out_rtt_ms != NULL) *out_rtt_ms = (int32_t)dt;
    close(fd);
    return 0;
}

int32_t ewok_net_http_request(const char* host, uint16_t port, const char* method,
                              const char* path, const uint8_t* req_body, uint32_t req_body_len,
                              int32_t timeout_ms, uint8_t* out, uint32_t out_cap) {
    if (host == NULL || port == 0 || out == NULL || out_cap < 2u) return -1;
    out[0] = '\0';
    if (method == NULL || method[0] == '\0') method = "GET";
    if (path == NULL || path[0] == '\0') path = "/";

    int32_t fd = ewok_tcp_connect(host, port, timeout_ms);
    if (fd < 0) return fd;

    char hdr[1024];
    int hlen;
    bool needs_empty_cl = (strcmp(method, "POST") == 0 || strcmp(method, "PUT") == 0);
    if (req_body != NULL && req_body_len > 0u) {
        hlen = snprintf(hdr, sizeof(hdr),
            "%s %s HTTP/1.0\r\nHost: %s:%u\r\nUser-Agent: EwokOS-NSH/1.3\r\n"
            "Content-Type: application/json\r\nContent-Length: %u\r\nConnection: close\r\n\r\n",
            method, path, host, (unsigned)port, (unsigned)req_body_len);
    } else if (needs_empty_cl) {
        hlen = snprintf(hdr, sizeof(hdr),
            "%s %s HTTP/1.0\r\nHost: %s:%u\r\nUser-Agent: EwokOS-NSH/1.3\r\n"
            "Content-Length: 0\r\nConnection: close\r\n\r\n",
            method, path, host, (unsigned)port);
    } else {
        hlen = snprintf(hdr, sizeof(hdr),
            "%s %s HTTP/1.0\r\nHost: %s:%u\r\nUser-Agent: EwokOS-NSH/1.3\r\n"
            "Connection: close\r\n\r\n",
            method, path, host, (unsigned)port);
    }
    if (hlen <= 0 || (size_t)hlen >= sizeof(hdr)) { close(fd); return -5; }

    size_t sent = 0;
    while (sent < (size_t)hlen) {
        ssize_t n = send(fd, hdr + sent, (size_t)hlen - sent, 0);
        if (n <= 0) { close(fd); return -6; }
        sent += (size_t)n;
    }
    if (req_body != NULL && req_body_len > 0u) {
        uint32_t bsent = 0;
        while (bsent < req_body_len) {
            ssize_t n = send(fd, req_body + bsent, req_body_len - bsent, 0);
            if (n <= 0) { close(fd); return -6; }
            bsent += (uint32_t)n;
        }
    }

    uint32_t total = 0;
    uint32_t max_read = out_cap - 1u;
    while (total < max_read) {
        ssize_t n = recv(fd, out + total, max_read - total, 0);
        if (n <= 0) break;
        total += (uint32_t)n;
    }
    out[total] = '\0';
    close(fd);
    return (int32_t)total;
}

int32_t ewok_tcp_set_nonblock(int32_t fd, int32_t enable) {
    if (fd < 0) return -1;
    int fl = fcntl(fd, F_GETFL, 0);
    if (fl < 0) return -1;
    if (enable) fl |= O_NONBLOCK; else fl &= ~O_NONBLOCK;
    return fcntl(fd, F_SETFL, fl) == 0 ? 0 : -1;
}

int32_t ewok_tcp_send(int32_t fd, const uint8_t* data, uint32_t len) {
    if (fd < 0 || data == NULL) return -1;
    if (len == 0u) return 0;
    int flags = 0;
#ifdef MSG_NOSIGNAL
    flags |= MSG_NOSIGNAL;
#endif
    /* Sends everything or fails: callers frame WebSocket/HTTP on top of this. */
    uint32_t sent = 0u;
    uint64_t deadline = desk_os_time_ms() + 5000u;
    while (sent < len) {
        ssize_t n = send(fd, data + sent, len - sent, flags);
        if (n > 0) {
            sent += (uint32_t)n;
            deadline = desk_os_time_ms() + 5000u;
            continue;
        }
        if (n < 0 && errno == EINTR) continue;
        if (n < 0 && errno != EAGAIN && errno != EWOULDBLOCK) return -1;
        uint64_t now = desk_os_time_ms();
        if (now >= deadline) return -1;
        struct pollfd p = { .fd = fd, .events = POLLOUT, .revents = 0 };
        (void)poll(&p, 1, (int)(deadline - now));
    }
    return (int32_t)sent;
}

int32_t ewok_tcp_recv(int32_t fd, uint8_t* out, uint32_t cap) {
    if (fd < 0 || out == NULL || cap == 0u) return -1;
    ssize_t n;
    do {
        n = recv(fd, out, cap, 0);
    } while (n < 0 && errno == EINTR);
    if (n < 0) return (errno == EAGAIN || errno == EWOULDBLOCK) ? -2 : -1;
    return (int32_t)n;
}

void ewok_tcp_close(int32_t fd) {
    if (fd >= 0) close(fd);
}

/* TLS stubs (can be backed by rustls/wolfSSL when HTTPS is enabled on Linux). */
int32_t ewok_tls_wrap(int32_t fd, const char* sni_host) { (void)fd; (void)sni_host; return -1; }
int32_t ewok_tls_set_nonblock(int32_t handle, int32_t enable) { (void)handle; (void)enable; return -1; }
int32_t ewok_tls_send(int32_t handle, const uint8_t* data, uint32_t len) { (void)handle; (void)data; (void)len; return -1; }
int32_t ewok_tls_recv(int32_t handle, uint8_t* out, uint32_t cap) { (void)handle; (void)out; (void)cap; return -1; }
void    ewok_tls_close(int32_t handle) { (void)handle; }

/* ---- POSIX Shell Exec with Timeout (`ewok_sys_exec`) ---------------------- */

int32_t ewok_sys_exec(const char* cmd, const char* cwd, int32_t timeout_ms,
                      uint8_t* out, uint32_t out_cap,
                      int32_t* out_exit_code, int32_t* out_timed_out,
                      int32_t* out_truncated) {
    if (out_exit_code) *out_exit_code = -1;
    if (out_timed_out) *out_timed_out = 0;
    if (out_truncated) *out_truncated = 0;
    if (cmd == NULL || cmd[0] == '\0') return -1;
    if (timeout_ms <= 0) timeout_ms = 10000;

    int pfd[2];
    if (pipe(pfd) != 0) return -1;
    (void)fcntl(pfd[0], F_SETFD, FD_CLOEXEC);
    (void)fcntl(pfd[1], F_SETFD, FD_CLOEXEC);

    pid_t pid = fork();
    if (pid < 0) {
        close(pfd[0]);
        close(pfd[1]);
        return -1;
    }
    if (pid == 0) {
        close(pfd[0]);
        (void)setpgid(0, 0); /* so a timeout can kill the whole pipeline */
        (void)signal(SIGPIPE, SIG_DFL);
        int nfd = open("/dev/null", O_RDONLY);
        if (nfd >= 0) {
            dup2(nfd, STDIN_FILENO);
            if (nfd > STDERR_FILENO) close(nfd);
        }
        if (cwd != NULL && cwd[0] != '\0') (void)chdir(cwd);
        dup2(pfd[1], STDOUT_FILENO);
        dup2(pfd[1], STDERR_FILENO);
        if (pfd[1] > STDERR_FILENO) close(pfd[1]);
        execl("/bin/sh", "sh", "-c", cmd, (char*)NULL);
        _exit(127);
    }

    close(pfd[1]);
    int fl = fcntl(pfd[0], F_GETFL, 0);
    if (fl >= 0) (void)fcntl(pfd[0], F_SETFL, fl | O_NONBLOCK);

    uint64_t deadline = desk_os_time_ms() + (uint64_t)timeout_ms;
    uint32_t total = 0u;
    bool eof = false;
    bool timed_out = false;

    while (!eof) {
        uint64_t now = desk_os_time_ms();
        if (now >= deadline) {
            timed_out = true;
            break;
        }
        int rem = (int)(deadline - now);
        if (rem > 100) rem = 100;
        struct pollfd p = { .fd = pfd[0], .events = POLLIN, .revents = 0 };
        int pr = poll(&p, 1, rem);
        if (pr <= 0) continue;
        uint8_t tmp[1024];
        ssize_t n = read(pfd[0], tmp, sizeof(tmp));
        if (n == 0) {
            eof = true;
        } else if (n > 0) {
            if (out != NULL && out_cap > 0u) {
                uint32_t avail = (total < out_cap) ? (out_cap - total) : 0u;
                uint32_t copy = ((uint32_t)n <= avail) ? (uint32_t)n : avail;
                if (copy > 0u) {
                    memcpy(out + total, tmp, copy);
                    total += copy;
                }
                if ((uint32_t)n > avail && out_truncated != NULL)
                    *out_truncated = 1;
            }
        } else if (errno != EAGAIN && errno != EWOULDBLOCK && errno != EINTR) {
            eof = true;
        }
    }

    close(pfd[0]);
    /* EOF only means stdout was closed: the command may still be running. */
    int st = 0;
    pid_t wr = 0;
    while (!timed_out && (wr = waitpid(pid, &st, WNOHANG)) == 0) {
        if (desk_os_time_ms() >= deadline)
            timed_out = true;
        else
            desk_os_sleep_us(5000u);
    }
    if (timed_out) {
        if (kill(-pid, SIGKILL) != 0)
            (void)kill(pid, SIGKILL);
        while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
    }
    if (out_timed_out) *out_timed_out = timed_out ? 1 : 0;
    if (out_exit_code) {
        if (WIFEXITED(st))        *out_exit_code = WEXITSTATUS(st);
        else if (WIFSIGNALED(st)) *out_exit_code = 128 + WTERMSIG(st);
        else                      *out_exit_code = -1;
    }
    return (int32_t)total;
}
