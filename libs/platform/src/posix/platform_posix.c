/* platform_posix.c — Portable POSIX/Linux/BSD/macOS implementation of the Desk PAL.
 *
 * Shared memory strategy (zero-orphan, zero-SysV-IPC dependency):
 *   1. On Linux: tries memfd_create("desk-shm", MFD_CLOEXEC) first (pure RAM,
 *      automatically reclaimed when last FD + mmap closes).
 *   2. Fallback on Linux (if kernel lacks memfd) & macOS/BSD: creates an
 *      unlinked temporary file under $XDG_RUNTIME_DIR / /dev/shm / /tmp and
 *      unlinks it immediately while keeping the FD open for mmap & SCM_RIGHTS.
 *
 * Semaphore strategy:
 *   Uses portable pthread_mutex_t + pthread_cond_t + counter so Linux (musl &
 *   glibc), macOS (where sem_init is removed), and FreeBSD all compile and run
 *   identically with zero deprecation warnings and zero permit stealing.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include <desk_os/desk_os.h>

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#if defined(__linux__)
#include <sys/syscall.h>
#ifndef MFD_CLOEXEC
#define MFD_CLOEXEC 0x0001u
#endif
#endif

/* ---- Time & Sleep --------------------------------------------------------- */

uint64_t desk_os_time_us(void) {
    struct timespec ts;
#if defined(CLOCK_MONOTONIC)
    if (clock_gettime(CLOCK_MONOTONIC, &ts) == 0)
        return (uint64_t)ts.tv_sec * 1000000ull + (uint64_t)(ts.tv_nsec / 1000l);
#endif
    if (clock_gettime(CLOCK_REALTIME, &ts) == 0)
        return (uint64_t)ts.tv_sec * 1000000ull + (uint64_t)(ts.tv_nsec / 1000l);
    return 0ull;
}

uint64_t desk_os_time_ms(void) {
    return desk_os_time_us() / 1000ull;
}

void desk_os_sleep_us(uint64_t us) {
    if (us == 0u) return;
    struct timespec req, rem;
    req.tv_sec = (time_t)(us / 1000000ull);
    req.tv_nsec = (long)((us % 1000000ull) * 1000ull);
    while (nanosleep(&req, &rem) != 0 && errno == EINTR)
        req = rem;
}

void desk_os_sleep_ms(uint32_t ms) {
    desk_os_sleep_us((uint64_t)ms * 1000ull);
}

/* ---- Logging -------------------------------------------------------------- */

void desk_os_log(const char* fmt, ...) {
    va_list ap;
    va_start(ap, fmt);
    vfprintf(stderr, fmt, ap);
    va_end(ap);
    fflush(stderr);
}

void desk_os_log_write(const char* buf, size_t len) {
    if (buf == NULL || len == 0u) return;
    (void)fwrite(buf, 1u, len, stderr);
    fflush(stderr);
}

/* ---- Filesystem ----------------------------------------------------------- */

uint8_t* desk_os_readfile(const char* path, int* out_size) {
    if (out_size != NULL) *out_size = 0;
    if (path == NULL || path[0] == '\0') return NULL;
    FILE* fp = fopen(path, "rb");
    if (fp == NULL) return NULL;
    if (fseek(fp, 0, SEEK_END) != 0) {
        fclose(fp);
        return NULL;
    }
    long sz = ftell(fp);
    if (sz < 0 || sz > 64l * 1024l * 1024l) {
        fclose(fp);
        return NULL;
    }
    rewind(fp);
    uint8_t* buf = (uint8_t*)malloc((size_t)sz + 1u);
    if (buf == NULL) {
        fclose(fp);
        return NULL;
    }
    size_t n = (sz > 0) ? fread(buf, 1u, (size_t)sz, fp) : 0u;
    fclose(fp);
    buf[n] = '\0';
    if (out_size != NULL) *out_size = (int)n;
    return buf;
}

int desk_os_write_ready_file(const char* path, const uint8_t* data, size_t len) {
    if (path == NULL || (data == NULL && len > 0u))
        return -1;
    char tmp[544];
    int n = snprintf(tmp, sizeof(tmp), "%s.tmp.%d", path, (int)getpid());
    if (n <= 0 || (size_t)n >= sizeof(tmp))
        return -1;

    int fd = open(tmp, O_CREAT | O_WRONLY | O_TRUNC | O_CLOEXEC, 0600);
    if (fd < 0)
        return -1;
    size_t off = 0;
    while (off < len) {
        ssize_t w = write(fd, data + off, len - off);
        if (w < 0 && errno == EINTR) continue;
        if (w <= 0) {
            close(fd);
            (void)unlink(tmp);
            return -1;
        }
        off += (size_t)w;
    }
    if (close(fd) != 0) {
        (void)unlink(tmp);
        return -1;
    }
    (void)chmod(tmp, 0644);
    if (rename(tmp, path) != 0) {
        (void)unlink(tmp);
        return -1;
    }
    return 0;
}

int desk_os_mkdir_p(const char* path, uint32_t mode) {
    if (path == NULL || path[0] == '\0') return -1;
    char tmp[512];
    size_t len = strlen(path);
    if (len >= sizeof(tmp)) return -1;
    memcpy(tmp, path, len + 1u);
    for (size_t i = 1; i < len; i++) {
        if (tmp[i] == '/') {
            tmp[i] = '\0';
            (void)mkdir(tmp, (mode_t)mode);
            tmp[i] = '/';
        }
    }
    if (mkdir(tmp, (mode_t)mode) != 0 && errno != EEXIST)
        return -1;
    return 0;
}

/* ---- Shared Memory -------------------------------------------------------- */

static int32_t g_shm_id_seq = 1;

static int create_anonymous_shm_fd(void) {
#if defined(__linux__) && defined(__NR_memfd_create)
    int mfd = (int)syscall(__NR_memfd_create, "desk-shm", MFD_CLOEXEC | MFD_ALLOW_SEALING);
    if (mfd >= 0)
        return mfd;
#endif
    static const char* k_dirs[] = { "/dev/shm", "/tmp" };
    const char* env_dir = getenv("XDG_RUNTIME_DIR");
    const char* dirs[3];
    int ndirs = 0;
    if (env_dir != NULL && env_dir[0] == '/')
        dirs[ndirs++] = env_dir;
    for (int i = 0; i < 2; i++)
        dirs[ndirs++] = k_dirs[i];

    for (int i = 0; i < ndirs; i++) {
        char tmpl[256];
        int n = snprintf(tmpl, sizeof(tmpl), "%s/desk-shm-XXXXXX", dirs[i]);
        if (n <= 0 || (size_t)n >= sizeof(tmpl))
            continue;
        int fd = mkstemp(tmpl);
        if (fd >= 0) {
            (void)unlink(tmpl);
            int flags = fcntl(fd, F_GETFD, 0);
            if (flags >= 0)
                (void)fcntl(fd, F_SETFD, flags | FD_CLOEXEC);
            return fd;
        }
    }
    return -1;
}

int desk_os_shm_alloc(uint32_t size, desk_os_shm_t* out) {
    if (out == NULL || size == 0u) return -1;
    desk_os_shm_reset(out);

    int fd = create_anonymous_shm_fd();
    if (fd < 0)
        return -1;
    while (ftruncate(fd, (off_t)size) != 0) {
        if (errno == EINTR) continue;
        close(fd);
        return -1;
    }
#if defined(__linux__) && defined(F_ADD_SEALS)
    /* The fd is handed to clients: without the seal, ftruncate(fd, 0) in one of
     * them would SIGBUS deskd. Fails harmlessly on the tmpfile fallback. */
    (void)fcntl(fd, F_ADD_SEALS, F_SEAL_SHRINK | F_SEAL_GROW | F_SEAL_SEAL);
#endif
    void* p = mmap(NULL, (size_t)size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (p == MAP_FAILED) {
        close(fd);
        return -1;
    }
    int32_t id = __atomic_fetch_add(&g_shm_id_seq, 1, __ATOMIC_RELAXED);
    if (id <= 0) {
        __atomic_store_n(&g_shm_id_seq, 2, __ATOMIC_RELAXED);
        id = 1;
    }
    out->id = id;
    out->fd = fd;
    out->size = size;
    out->ptr = p;
    return 0;
}

int desk_os_shm_attach_id(int32_t shm_id, uint32_t size, desk_os_shm_t* out) {
    (void)shm_id;
    (void)size;
    if (out != NULL) desk_os_shm_reset(out);
    /* POSIX transport uses SCM_RIGHTS FD passing (desk_os_shm_attach_fd). */
    return -1;
}

int desk_os_shm_attach_fd(int fd, int32_t shm_id, uint32_t size, desk_os_shm_t* out) {
    if (out == NULL || fd < 0) return -1;
    desk_os_shm_reset(out);
    uint32_t map_sz = size;
    if (map_sz == 0u) {
        struct stat st;
        if (fstat(fd, &st) != 0 || st.st_size <= 0)
            return -1;
        map_sz = (uint32_t)st.st_size;
    }
    void* p = mmap(NULL, (size_t)map_sz, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (p == MAP_FAILED)
        return -1;
    /* Mapping retains a kernel reference to the backing object; close fd now
     * so clients never exhaust file descriptors with many surfaces. */
    close(fd);
    out->id = shm_id;
    out->fd = -1;
    out->size = map_sz;
    out->ptr = p;
    return 0;
}

void desk_os_shm_detach(desk_os_shm_t* seg) {
    if (seg == NULL) return;
    if (seg->ptr != NULL && seg->ptr != MAP_FAILED && seg->size > 0u)
        munmap(seg->ptr, (size_t)seg->size);
    if (seg->fd >= 0)
        close(seg->fd);
    desk_os_shm_reset(seg);
}

void desk_os_shm_free(desk_os_shm_t* seg) {
    desk_os_shm_detach(seg);
}

/* ---- Counting Semaphore --------------------------------------------------- */

struct desk_os_sem {
    pthread_mutex_t mu;
    pthread_cond_t  cv;
    uint32_t        count;
};

desk_os_sem_t* desk_os_sem_create(uint32_t initial_count) {
    desk_os_sem_t* s = (desk_os_sem_t*)calloc(1, sizeof(*s));
    if (s == NULL) return NULL;
    if (pthread_mutex_init(&s->mu, NULL) != 0) {
        free(s);
        return NULL;
    }
    if (pthread_cond_init(&s->cv, NULL) != 0) {
        pthread_mutex_destroy(&s->mu);
        free(s);
        return NULL;
    }
    s->count = initial_count;
    return s;
}

void desk_os_sem_destroy(desk_os_sem_t* sem) {
    if (sem == NULL) return;
    pthread_cond_destroy(&sem->cv);
    pthread_mutex_destroy(&sem->mu);
    free(sem);
}

int desk_os_sem_wait(desk_os_sem_t* sem) {
    if (sem == NULL) return -1;
    pthread_mutex_lock(&sem->mu);
    while (sem->count == 0u)
        pthread_cond_wait(&sem->cv, &sem->mu);
    sem->count--;
    pthread_mutex_unlock(&sem->mu);
    return 0;
}

void desk_os_sem_post(desk_os_sem_t* sem) {
    if (sem == NULL) return;
    pthread_mutex_lock(&sem->mu);
    sem->count++;
    pthread_cond_signal(&sem->cv);
    pthread_mutex_unlock(&sem->mu);
}

/* ---- Process & Diagnostics ------------------------------------------------ */

/* Children started by desk_os_spawn_detached(). Tracked by pid so reaping never
 * steals the exit status of a child owned by other code (terminals, zygote). */
#define DETACHED_MAX 64
static pid_t g_detached[DETACHED_MAX];
static pthread_mutex_t g_detached_lock = PTHREAD_MUTEX_INITIALIZER;

static void detached_reap_and_track(pid_t add) {
    pthread_mutex_lock(&g_detached_lock);
    for (int i = 0; i < DETACHED_MAX; i++) {
        if (g_detached[i] > 0 && waitpid(g_detached[i], NULL, WNOHANG) != 0)
            g_detached[i] = 0;
        if (g_detached[i] == 0 && add > 0) {
            g_detached[i] = add;
            add = 0;
        }
    }
    pthread_mutex_unlock(&g_detached_lock);
}

bool desk_os_pid_alive(int32_t pid) {
    if (pid <= 0) return false;
    detached_reap_and_track(0);
    if (kill((pid_t)pid, 0) == 0)
        return true;
    return errno == EPERM;
}

int32_t desk_os_proc_uid(int32_t pid) {
#if defined(__linux__)
    char path[64];
    snprintf(path, sizeof(path), "/proc/%d/status", (int)pid);
    FILE* fp = fopen(path, "r");
    if (fp != NULL) {
        char line[256];
        while (fgets(line, sizeof(line), fp) != NULL) {
            if (strncmp(line, "Uid:", 4) == 0) {
                unsigned uid = 65534u;
                if (sscanf(line + 4, "%u", &uid) == 1) {
                    fclose(fp);
                    return (int32_t)uid;
                }
            }
        }
        fclose(fp);
    }
#else
    (void)pid;
#endif
    return (int32_t)getuid();
}

int desk_os_proc_cmd(int32_t pid, char* out, size_t cap) {
    if (out == NULL || cap == 0u) return -1;
    out[0] = '\0';
#if defined(__linux__)
    char path[64];
    snprintf(path, sizeof(path), "/proc/%d/cmdline", (int)pid);
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return -1;
    ssize_t n = read(fd, out, cap - 1u);
    close(fd);
    if (n <= 0) return -1;
    for (ssize_t i = 0; i < n; i++) {
        if (out[i] == '\0' && i + 1 < n)
            out[i] = ' ';
    }
    out[n] = '\0';
    return 0;
#else
    (void)pid;
    return -1;
#endif
}

int32_t desk_os_spawn_detached(const char* const* argv, int argc) {
    if (argv == NULL || argc <= 0 || argv[0] == NULL) return -1;
    pid_t pid = fork();
    if (pid < 0) return -1;
    if (pid == 0) {
        (void)setsid();
        (void)signal(SIGPIPE, SIG_DFL);
        char* cargv[32];
        int n = argc < 31 ? argc : 31;
        for (int i = 0; i < n; i++) cargv[i] = (char*)argv[i];
        cargv[n] = NULL;
        execvp(cargv[0], cargv);
        _exit(127);
    }
    detached_reap_and_track(pid);
    return (int32_t)pid;
}

void desk_os_heap_stat(desk_os_heap_info_t* out) {
    if (out == NULL) return;
    memset(out, 0, sizeof(*out));
#if defined(__linux__)
    FILE* fp = fopen("/proc/self/statm", "r");
    if (fp != NULL) {
        unsigned long size_pg = 0, rss_pg = 0;
        if (fscanf(fp, "%lu %lu", &size_pg, &rss_pg) == 2) {
            long pgsz = sysconf(_SC_PAGESIZE);
            if (pgsz <= 0) pgsz = 4096;
            out->used_kb = (uint32_t)((rss_pg * (unsigned long)pgsz) / 1024ul);
        }
        fclose(fp);
    }
#endif
}
