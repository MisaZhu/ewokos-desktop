/* deskhold — microkernel session supervisor & boot keeper for EwokOS Desk.
 *
 * init0.rd runs `/bin/deskhold` last, in the foreground, so `/etc/init.rd`
 * (the legacy X / startx stack) never executes. Beyond holding init forever
 * (avoiding EwokOS libc's 32-bit usleep wrap in sleep()), deskhold supervises
 * `/bin/nsh --zygote`:
 *
 *  - `--zygote` keeps a single physical copy of the 26.8 MiB read-only ELF
 *    segment and COW-forks the privileged `--shell` plus every strictly
 *    isolated per-app NSH process on demand.
 *  - If `--zygote` ever exits unexpectedly, deskhold respawns it with bounded
 *    exponential backoff (500 ms -> 4 s, reset after 15 s healthy).
 */
#include <fcntl.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include <ewoksys/kernel_tic.h>
#include <ewoksys/klog.h>
#include <ewoksys/proc.h>
#include <ewoksys/sys.h>
#include <ewoksys/vdevice.h>
#include <ewoksys/vfs.h>

typedef struct {
    const char* name;
    const char* cmdline;
    const char* match_tok;
    int32_t     pid;
    uint32_t    uuid;
    bool        exec_seen;
    uint64_t    started_ms;
    uint64_t    next_restart_ms;
    uint32_t    backoff_ms;
} supervised_t;

static bool child_alive(supervised_t* svc, uint64_t now_ms) {
    if (svc->pid <= 0)
        return false;
    procinfo_t info;
    if (proc_info(svc->pid, &info) != 0)
        return false;
    if (info.state == UNUSED || info.state == ZOMBIE)
        return false;
    if (svc->exec_seen) {
        /* Once proc_exec has finished, track the post-exec UUID + cmd token. */
        if (svc->uuid != 0u && info.uuid != svc->uuid)
            return false;
        return strstr(info.cmd, svc->match_tok) != NULL;
    }
    if (strstr(info.cmd, svc->match_tok) != NULL) {
        svc->exec_seen = true;
        svc->uuid = info.uuid;
        return true;
    }
    /* Loading the large /bin/nsh ELF over a real SD card (e.g. Raspberry Pi
     * Zero 2 W) can take 6-20s before proc_exec replaces info.cmd (and bumps
     * info.uuid). Wait up to 60s while the pre-exec child is still loading. */
    if (svc->uuid != 0u && info.uuid != svc->uuid)
        return false;
    if (now_ms >= svc->started_ms + 60000u)
        return false;
    return true;
}

static bool spawn_service(supervised_t* svc, uint64_t now_ms) {
    int pid = fork();
    if (pid < 0)
        return false;
    if (pid == 0) {
        proc_detach();
        proc_exec(svc->cmdline);
        _exit(127);
    }

    svc->pid = (int32_t)pid;
    svc->uuid = 0u;
    svc->exec_seen = false;
    procinfo_t info;
    if (proc_info(svc->pid, &info) == 0)
        svc->uuid = info.uuid;
    svc->started_ms = now_ms;
    svc->next_restart_ms = 0;
    klog("deskhold: started %s (pid=%d, uuid=%u)\n", svc->name, svc->pid, svc->uuid);
    return true;
}

static char g_diag_buf[32768];
static size_t g_diag_len = 0;

static void diag_append_bytes(const char* data, size_t n) {
    if (data == NULL || n == 0 || g_diag_len + 1 >= sizeof(g_diag_buf))
        return;
    size_t avail = sizeof(g_diag_buf) - 1 - g_diag_len;
    if (n > avail)
        n = avail;
    memcpy(g_diag_buf + g_diag_len, data, n);
    g_diag_len += n;
    g_diag_buf[g_diag_len] = '\0';
}

static void diag_appendf(const char* fmt, ...) {
    if (g_diag_len + 1 >= sizeof(g_diag_buf))
        return;
    va_list ap;
    va_start(ap, fmt);
    size_t avail = sizeof(g_diag_buf) - g_diag_len;
    int n = vsnprintf(g_diag_buf + g_diag_len, avail, fmt, ap);
    va_end(ap);
    if (n <= 0)
        return;
    if ((size_t)n >= avail)
        g_diag_len = sizeof(g_diag_buf) - 1;
    else
        g_diag_len += (size_t)n;
}

static void diag_append_devcmd(const char* label, const char* dev, const char* cmd) {
    char* res = dev_cmd(dev, cmd);
    diag_appendf("[%s]\n", label);
    if (res != NULL) {
        size_t len = strlen(res);
        diag_append_bytes(res, len);
        if (len == 0 || res[len - 1] != '\n')
            diag_append_bytes("\n", 1);
        free(res);
    } else {
        diag_appendf("<unavailable>\n");
    }
}

static void diag_append_devlog(void) {
    int fd = open("/dev/log", O_RDONLY);
    if (fd < 0)
        return;
    char tmp[1024];
    int n = (int)read(fd, tmp, sizeof(tmp));
    close(fd);
    if (n > 0) {
        diag_appendf("[/dev/log]\n");
        diag_append_bytes(tmp, (size_t)n);
        if (tmp[n - 1] != '\n')
            diag_append_bytes("\n", 1);
    }
}

static void diag_flush_file(void) {
    int fd = open("/boot_diag.txt", O_WRONLY | O_CREAT | O_TRUNC, 0666);
    if (fd < 0)
        return;
    size_t off = 0;
    while (off < g_diag_len) {
        ssize_t wr = write(fd, g_diag_buf + off, g_diag_len - off);
        if (wr <= 0)
            break;
        off += (size_t)wr;
    }
    fsync(fd);
    close(fd);
}

static void diag_sleep_sec(uint32_t sec) {
    for (uint32_t i = 0; i < sec * 2u; i++)
        usleep(500000);
}

static int run_boot_diag(void) {
    sys_info_t si;
    memset(&si, 0, sizeof(si));
    sys_get_sys_info(&si);
    diag_appendf("=== boot_diag start t=%llu ms ===\n",
                 (unsigned long long)kernel_tic_ms(0));
    diag_appendf("machine=%s arch=%s cores=%u phy_mb=%llu usable_mb=%llu alloc_top=0x%llx mmio=0x%llx\n",
                 si.machine, si.arch, (unsigned)si.cores,
                 (unsigned long long)(si.total_phy_mem_size >> 20),
                 (unsigned long long)(si.total_usable_mem_size >> 20),
                 (unsigned long long)si.allocable_phy_mem_top,
                 (unsigned long long)si.mmio.phy_base);

    int cfg_sz = 0;
    char* cfg = (char*)vfs_readfile("/etc/wlan/network.json", &cfg_sz);
    diag_appendf("[/etc/wlan/network.json size=%d]\n", cfg_sz);
    if (cfg != NULL && cfg_sz > 0) {
        diag_append_bytes(cfg, (size_t)cfg_sz);
        if (cfg[cfg_sz - 1] != '\n')
            diag_append_bytes("\n", 1);
        free(cfg);
    }
    diag_flush_file();

    static const uint32_t delays_s[] = { 8u, 14u, 22u, 30u };
    for (size_t i = 0; i < sizeof(delays_s) / sizeof(delays_s[0]); i++) {
        diag_sleep_sec(delays_s[i]);
        diag_appendf("\n=== snap %u t=%llu ms ===\n",
                     (unsigned)(i + 1u), (unsigned long long)kernel_tic_ms(0));
        diag_append_devcmd("wl0 state", "/dev/wl0", "state");
        diag_append_devcmd("wl0 log", "/dev/wl0", "log");
        diag_append_devcmd("wl0 list", "/dev/wl0", "list");
        diag_append_devcmd("net0 ip", "/dev/net0", "ip");
        diag_append_devlog();
        diag_flush_file();
    }
    return 0;
}

int main(int argc, char** argv) {
    if (argc >= 2 && strcmp(argv[1], "--boot-diag") == 0)
        return run_boot_diag();

    bool hold_only = (argc >= 2 && strcmp(argv[1], "--hold-only") == 0);
    if (hold_only) {
        for (;;)
            usleep(500000);
        return 0;
    }

    supervised_t zygote = {
        "nsh-zygote", "/bin/nsh --zygote", "--zygote", -1, 0u, false, 0, 0, 500u
    };

    uint64_t now = kernel_tic_ms(0);
    spawn_service(&zygote, now);

    for (;;) {
        usleep(500000);
        now = kernel_tic_ms(0);
        if (child_alive(&zygote, now)) {
            if (zygote.backoff_ms > 500u && now >= zygote.started_ms + 15000u)
                zygote.backoff_ms = 500u;
            continue;
        }
        if (zygote.next_restart_ms == 0) {
            klog("deskhold: %s (pid=%d) exited, restarting in %u ms\n",
                 zygote.name, zygote.pid, zygote.backoff_ms);
            zygote.next_restart_ms = now + zygote.backoff_ms;
            zygote.backoff_ms = (zygote.backoff_ms < 4000u) ? (zygote.backoff_ms * 2u) : 4000u;
            continue;
        }
        if (now >= zygote.next_restart_ms) {
            spawn_service(&zygote, now);
        }
    }
    return 0;
}
