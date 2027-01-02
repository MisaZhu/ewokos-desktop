/* rust_zygote_entry.c — Event-driven COW Zygote supervisor & libdl plugin
 * loader entry for `/bin/rust-zygote`.
 *
 * Design:
 *   1. In `--zygote` mode, stays single-threaded in C (before Rust TLS / Tokio
 *      starts), holding ONE shared read-only physical copy of `ewok-nsh-ui` +
 *      `nsh-core` + `nsh-base` + `nsh-engine` + `libdui` + `.rodata` font
 *      metrics (~4 MB).
 *   2. Parks at 0% CPU via EwokOS `proc_block_timeout(RUST_ZYGOTE_WAKE_TOKEN)`
 *      and wakes in microseconds via `proc_wakeup_by` cross-core IPI whenever
 *      any launcher drops a request file into `/tmp/rust.zygote.d/r.*`.
 *   3. Calls `fork()` (sharing all RO pages via hardware COW) + `proc_detach()`
 *      in the child, initializes the child's TLS + 1 MiB guarded stack, and
 *      hands off to `ewok_rust_main()` which calls `dlopen(so_path)` and runs
 *      the thin (~20-50 KB) `#![no_std]` `.so` plugin in full process isolation.
 */
#include <dirent.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#if defined(__ewokos__)
#include <ewoksys/klog.h>
#include <ewoksys/proc.h>
#include <ewoksys/syscall.h>
#include <sys/mman.h>
#else
#include <sys/wait.h>
#endif

#define RUST_ZYGOTE_PID_PATH    "/tmp/rust.zygote.pid"
#define RUST_ZYGOTE_QUEUE_DIR   "/tmp/rust.zygote.d"
/* Scoped kernel wake token ("RZYG") distinct from nsh-zygote ("ZYGO"). */
#define RUST_ZYGOTE_WAKE_TOKEN  ((uintptr_t)0x525A5947u)

/* ---- Portable libdl + wake wrappers called from Rust ---------------------- */

void* ewok_dl_open(const char* path) {
    if (path == NULL || path[0] == '\0') return NULL;
    return dlopen(path, RTLD_NOW | RTLD_LOCAL);
}

void* ewok_dl_sym(void* handle, const char* symbol) {
    if (handle == NULL || symbol == NULL) return NULL;
    return dlsym(handle, symbol);
}

int32_t ewok_dl_close(void* handle) {
    if (handle == NULL) return 0;
    return (int32_t)dlclose(handle);
}

const char* ewok_dl_error(void) {
    const char* err = dlerror();
    return err != NULL ? err : "";
}

void ewok_rust_zygote_wakeup(int32_t pid) {
#if defined(__ewokos__)
    if (pid > 0) {
        proc_wakeup_by(pid, (ewokos_addr_t)RUST_ZYGOTE_WAKE_TOKEN);
    }
#else
    (void)pid;
#endif
}

#ifndef EWOK_RUST_ZYGOTE_HOST_LIB

extern int32_t ewok_rust_main(int32_t argc, const char* const* argv);

static int32_t g_ewok_rust_argc = 0;
static const char* const* g_ewok_rust_argv = NULL;

int32_t ewok_rust_argc(void) {
    return g_ewok_rust_argc;
}

const char* const* ewok_rust_argv(void) {
    return g_ewok_rust_argv;
}

#if defined(__ewokos__)
extern void ewok_tls_init_current_thread(void);
extern void ewok_set_main_stack_bounds(void* base, size_t size);

#define EWOK_RUST_MAIN_STACK_BYTES (1024u * 1024u)

#if defined(__aarch64__)
extern int32_t ewok_rust_call_on_stack(int32_t argc, const char* const* argv,
                                       uintptr_t new_sp,
                                       int32_t (*fn)(int32_t, const char* const*));
__asm__(
    ".text\n"
    ".align 2\n"
    ".global ewok_rust_call_on_stack\n"
    ".type ewok_rust_call_on_stack, %function\n"
    "ewok_rust_call_on_stack:\n"
    "    stp x29, x30, [sp, #-32]!\n"
    "    str x19, [sp, #16]\n"
    "    mov x29, sp\n"
    "    mov x19, sp\n"
    "    mov sp, x2\n"
    "    blr x3\n"
    "    mov sp, x19\n"
    "    ldr x19, [sp, #16]\n"
    "    ldp x29, x30, [sp], #32\n"
    "    ret\n"
    ".size ewok_rust_call_on_stack, .-ewok_rust_call_on_stack\n"
);

static int32_t run_on_large_stack(int32_t argc, const char* const* argv) {
    int pg = getpagesize();
    size_t guard = (pg > 0) ? (size_t)pg : 4096u;
    size_t map_len = guard + EWOK_RUST_MAIN_STACK_BYTES;
    void* mapped = mmap(NULL, map_len, PROT_READ | PROT_WRITE,
                        MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mapped != MAP_FAILED && mapped != NULL) {
        (void)mprotect(mapped, guard, PROT_NONE);
        uintptr_t usable_base = (uintptr_t)mapped + guard;
        uintptr_t top = (usable_base + EWOK_RUST_MAIN_STACK_BYTES) & ~(uintptr_t)15u;
        ewok_set_main_stack_bounds((void*)usable_base, EWOK_RUST_MAIN_STACK_BYTES);
        int32_t rc = ewok_rust_call_on_stack(argc, argv, top, ewok_rust_main);
        ewok_set_main_stack_bounds(NULL, 0);
        (void)munmap(mapped, map_len);
        return rc;
    }

    void* heap_stk = malloc(EWOK_RUST_MAIN_STACK_BYTES);
    if (heap_stk != NULL) {
        uintptr_t usable_base = (uintptr_t)heap_stk;
        uintptr_t top = (usable_base + EWOK_RUST_MAIN_STACK_BYTES) & ~(uintptr_t)15u;
        ewok_set_main_stack_bounds((void*)usable_base, EWOK_RUST_MAIN_STACK_BYTES);
        int32_t rc = ewok_rust_call_on_stack(argc, argv, top, ewok_rust_main);
        ewok_set_main_stack_bounds(NULL, 0);
        free(heap_stk);
        return rc;
    }

    return ewok_rust_main(argc, argv);
}
#else
static int32_t run_on_large_stack(int32_t argc, const char* const* argv) {
    return ewok_rust_main(argc, argv);
}
#endif
#endif /* __ewokos__ */

/* ---- Event-driven COW Zygote supervisor ----------------------------------- */

static void write_text_ready(const char* path, const char* text) {
    (void)unlink(path);
    int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return;
    size_t len = strlen(text);
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, text + off, len - off);
        if (n <= 0) break;
        off += (size_t)n;
    }
    close(fd);
    (void)chmod(path, 0644);
}

static void spawn_queued_plugin(char* line) {
    const char* argv_buf[20];
    int argc_buf = 0;
    argv_buf[argc_buf++] = "/bin/rust-zygote";
    argv_buf[argc_buf++] = "--no-zygote";

    char* p = line;
    while (*p != '\0' && argc_buf < 19) {
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
        if (*p == '\0') break;
        char* start = p;
        while (*p != '\0' && *p != ' ' && *p != '\t' && *p != '\r' && *p != '\n') p++;
        if (*p != '\0') *p++ = '\0';
        if (strcmp(start, "--zygote") == 0) {
            return;
        }
        if (strcmp(start, "--no-zygote") == 0 || strcmp(start, "--direct") == 0) {
            continue;
        }
        argv_buf[argc_buf++] = start;
    }
    if (argc_buf <= 2) return;
    argv_buf[argc_buf] = NULL;

    pid_t pid = fork();
    if (pid < 0) {
#if defined(__ewokos__)
        klog("rust-zygote: fork failed for %s\n", argv_buf[2]);
#endif
        return;
    }
    if (pid == 0) {
#if defined(__ewokos__)
        proc_detach();
#endif
        g_ewok_rust_argc = (int32_t)argc_buf;
        g_ewok_rust_argv = argv_buf;
#if defined(__ewokos__)
        ewok_tls_init_current_thread();
        int rc = (int)run_on_large_stack((int32_t)argc_buf, argv_buf);
#else
        int rc = (int)ewok_rust_main((int32_t)argc_buf, argv_buf);
#endif
        _exit(rc);
    }
#if defined(__ewokos__)
    klog("rust-zygote: forked plugin pid=%d (%s, cow-ro=on)\n", (int)pid, argv_buf[2]);
#endif
}

static void poll_queue_dir(void) {
    DIR* dir = opendir(RUST_ZYGOTE_QUEUE_DIR);
    if (dir == NULL) return;

    struct dirent* ent;
    while ((ent = readdir(dir)) != NULL) {
        if (ent->d_name[0] == '\0' || ent->d_name[0] == '.') continue;

        char full_path[256];
        int pn = snprintf(full_path, sizeof(full_path), "%s/%s",
                          RUST_ZYGOTE_QUEUE_DIR, ent->d_name);
        if (pn <= 0 || (size_t)pn >= sizeof(full_path)) continue;

        struct stat st;
        if (stat(full_path, &st) != 0) continue;
        /* Only consume requests once the writer finished and marked 0644. */
        if ((st.st_mode & 0044) != 0044) continue;

        int fd = open(full_path, O_RDONLY);
        if (fd < 0) continue;
        char buf[512];
        ssize_t n = read(fd, buf, sizeof(buf) - 1);
        close(fd);
        (void)unlink(full_path);

        if (n <= 0) continue;
        buf[n] = '\0';
        char* nl = strchr(buf, '\n');
        if (nl != NULL) *nl = '\0';
        if (buf[0] != '\0') {
            spawn_queued_plugin(buf);
        }
    }
    closedir(dir);
}

static int run_rust_zygote_supervisor(void) {
    char pid_buf[32];
    snprintf(pid_buf, sizeof(pid_buf), "%d\n", (int)getpid());
    write_text_ready(RUST_ZYGOTE_PID_PATH, pid_buf);
    (void)mkdir(RUST_ZYGOTE_QUEUE_DIR, 0777);
    (void)chmod(RUST_ZYGOTE_QUEUE_DIR, 0777);
#if defined(__ewokos__)
    klog("rust-zygote: ready pid=%d (cow-ro=on, proc_wakeup_by)\n", (int)getpid());
#endif

    for (;;) {
        poll_queue_dir();
#if defined(__ewokos__)
        proc_block_timeout((ewokos_addr_t)RUST_ZYGOTE_WAKE_TOKEN, 500000u);
#else
        while (waitpid(-1, NULL, WNOHANG) > 0) {}
        usleep(50000);
#endif
    }
    return 0;
}

int main(int argc, char** argv) {
    if (argc >= 2 && strcmp(argv[1], "--zygote") == 0) {
        return run_rust_zygote_supervisor();
    }
    g_ewok_rust_argc = (int32_t)argc;
    g_ewok_rust_argv = (const char* const*)argv;
#if defined(__ewokos__)
    ewok_tls_init_current_thread();
    return (int)run_on_large_stack((int32_t)argc, (const char* const*)argv);
#else
    return (int)ewok_rust_main((int32_t)argc, (const char* const*)argv);
#endif
}

#endif /* EWOK_RUST_ZYGOTE_HOST_LIB */
