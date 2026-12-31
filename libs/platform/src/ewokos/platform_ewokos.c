/* platform_ewokos.c — EwokOS implementation of the Desk Multi-OS PAL. */
#include <desk_os/desk_os.h>

#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/shm.h>
#include <sys/stat.h>
#include <unistd.h>

#include <ewoksys/kernel_tic.h>
#include <ewoksys/klog.h>
#include <ewoksys/proc.h>
#include <ewoksys/semaphore.h>
#include <ewoksys/vfs.h>

/* ---- Time & Sleep --------------------------------------------------------- */

uint64_t desk_os_time_us(void) {
    uint64_t ns = 0;
    if (kernel_tic_nsec(&ns) == 0)
        return ns / 1000ull;
    return (uint64_t)kernel_tic_ms(0) * 1000ull;
}

uint64_t desk_os_time_ms(void) {
    return (uint64_t)kernel_tic_ms(0);
}

void desk_os_sleep_us(uint64_t us) {
    while (us > 0u) {
        uint32_t chunk = (us > 500000u) ? 500000u : (uint32_t)us;
        usleep(chunk);
        us -= chunk;
    }
}

void desk_os_sleep_ms(uint32_t ms) {
    desk_os_sleep_us((uint64_t)ms * 1000ull);
}

/* ---- Logging -------------------------------------------------------------- */

void desk_os_log(const char* fmt, ...) {
    char buf[512];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(buf, sizeof(buf), fmt, ap);
    va_end(ap);
    klog("%s", buf);
}

void desk_os_log_write(const char* buf, size_t len) {
    if (buf == NULL || len == 0) return;
    char tmp[512];
    size_t pos = 0;
    while (pos < len) {
        size_t chunk = len - pos;
        if (chunk > sizeof(tmp) - 1u) chunk = sizeof(tmp) - 1u;
        memcpy(tmp, buf + pos, chunk);
        tmp[chunk] = '\0';
        klog("%s", tmp);
        pos += chunk;
    }
}

/* ---- Filesystem ----------------------------------------------------------- */

uint8_t* desk_os_readfile(const char* path, int* out_size) {
    if (out_size != NULL) *out_size = 0;
    if (path == NULL || path[0] == '\0') return NULL;
    int sz = 0;
    uint8_t* data = vfs_readfile(path, &sz);
    if (data == NULL || sz < 0) {
        if (data != NULL) free(data);
        return NULL;
    }
    /* vfs_readfile allocates sz + 1 and NUL-terminates, but ensure NUL safety. */
    if (out_size != NULL) *out_size = sz;
    return data;
}

int desk_os_write_ready_file(const char* path, const uint8_t* data, size_t len) {
    if (path == NULL || (data == NULL && len > 0u))
        return -1;
    int fd = open(path, O_CREAT | O_WRONLY | O_TRUNC, 0600);
    if (fd < 0)
        return -1;
    size_t off = 0;
    while (off < len) {
        ssize_t w = write(fd, data + off, len - off);
        if (w <= 0) {
            close(fd);
            (void)unlink(path);
            return -1;
        }
        off += (size_t)w;
    }
    if (close(fd) != 0) {
        (void)unlink(path);
        return -1;
    }
    return chmod(path, 0644) == 0 ? 0 : -1;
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

int desk_os_shm_alloc(uint32_t size, desk_os_shm_t* out) {
    static uint32_t s_seq = 1u;
    if (out == NULL || size == 0u) return -1;
    desk_os_shm_reset(out);

    for (int tries = 0; tries < 16; tries++) {
        uint32_t s = __atomic_fetch_add(&s_seq, 1u, __ATOMIC_RELAXED);
        key_t key = (key_t)(0x4445534Bu + (((uint32_t)getpid() & 0xffffu) << 16) + (s & 0xffffu));
        if (key == 0 || key == IPC_PRIVATE) key = (key_t)(s | 1u);
        int32_t id = shmget(key, (int)size, 0666 | IPC_CREAT | IPC_EXCL);
        if (id > 0) {
            void* p = shmat(id, NULL, 0);
            if (p != NULL && p != (void*)-1) {
                memset(p, 0, size);
                out->id = id;
                out->fd = -1;
                out->size = size;
                out->ptr = p;
                return 0;
            }
            shmctl(id, IPC_RMID, NULL);
        }
    }
    return -1;
}

int desk_os_shm_attach_id(int32_t shm_id, uint32_t size, desk_os_shm_t* out) {
    if (out == NULL || shm_id <= 0) return -1;
    desk_os_shm_reset(out);
    void* p = shmat(shm_id, NULL, 0);
    if (p == NULL || p == (void*)-1)
        return -1;
    out->id = shm_id;
    out->fd = -1;
    out->size = size;
    out->ptr = p;
    return 0;
}

int desk_os_shm_attach_fd(int fd, int32_t shm_id, uint32_t size, desk_os_shm_t* out) {
    (void)fd;
    return desk_os_shm_attach_id(shm_id, size, out);
}

void desk_os_shm_detach(desk_os_shm_t* seg) {
    if (seg == NULL) return;
    if (seg->ptr != NULL && seg->ptr != (void*)-1)
        shmdt(seg->ptr);
    desk_os_shm_reset(seg);
}

void desk_os_shm_free(desk_os_shm_t* seg) {
    if (seg == NULL) return;
    if (seg->ptr != NULL && seg->ptr != (void*)-1)
        shmdt(seg->ptr);
    if (seg->id > 0)
        shmctl(seg->id, IPC_RMID, NULL);
    desk_os_shm_reset(seg);
}

/* ---- Counting Semaphore --------------------------------------------------- */

struct desk_os_sem {
    int32_t sem_id;
};

desk_os_sem_t* desk_os_sem_create(uint32_t initial_count) {
    int32_t id = semaphore_alloc_count((int32_t)initial_count);
    if (id <= 0) return NULL;
    desk_os_sem_t* s = (desk_os_sem_t*)malloc(sizeof(*s));
    if (s == NULL) return NULL;
    s->sem_id = id;
    return s;
}

void desk_os_sem_destroy(desk_os_sem_t* sem) {
    if (sem == NULL) return;
    free(sem);
}

int desk_os_sem_wait(desk_os_sem_t* sem) {
    if (sem == NULL) return -1;
    while (semaphore_enter(sem->sem_id) != SEM_RES_ACQUIRED) {
        /* retry until acquired */
    }
    return 0;
}

void desk_os_sem_post(desk_os_sem_t* sem) {
    if (sem == NULL) return;
    semaphore_quit(sem->sem_id);
}

/* ---- Process & Diagnostics ------------------------------------------------ */

bool desk_os_pid_alive(int32_t pid) {
    if (pid <= 0) return false;
    procinfo_t info;
    if (proc_info(pid, &info) != 0) return false;
    return info.state != UNUSED && info.state != ZOMBIE;
}

int32_t desk_os_proc_uid(int32_t pid) {
    if (pid <= 0) return 65534;
    procinfo_t info;
    if (proc_info(pid, &info) == 0)
        return (int32_t)info.uid;
    return 65534;
}

int desk_os_proc_cmd(int32_t pid, char* out, size_t cap) {
    if (out == NULL || cap == 0u) return -1;
    out[0] = '\0';
    if (pid <= 0) return -1;
    procinfo_t info;
    if (proc_info(pid, &info) != 0) return -1;
    strncpy(out, info.cmd, cap - 1u);
    out[cap - 1u] = '\0';
    return 0;
}

int32_t desk_os_spawn_detached(const char* const* argv, int argc) {
    if (argv == NULL || argc <= 0 || argv[0] == NULL) return -1;
    int pid = fork();
    if (pid < 0) return -1;
    if (pid == 0) {
        proc_detach();
        setenv("X_APP_NAME", argv[0], 1);
        char* cargv[32];
        int n = argc < 31 ? argc : 31;
        for (int i = 0; i < n; i++) cargv[i] = (char*)argv[i];
        cargv[n] = NULL;
        execv(cargv[0], cargv);
        _exit(127);
    }
    return (int32_t)pid;
}

extern void ewok_heap_stat(uint32_t* blocks, uint32_t* free_blocks,
        uint32_t* used_bytes, uint32_t* free_bytes,
        uint32_t* free_list_len, uint32_t* free_list_max);

void desk_os_heap_stat(desk_os_heap_info_t* out) {
    if (out == NULL) return;
    uint32_t blocks = 0, free_blocks = 0, used_b = 0, free_b = 0;
    uint32_t fl = 0, flm = 0;
    ewok_heap_stat(&blocks, &free_blocks, &used_b, &free_b, &fl, &flm);
    out->used_kb = used_b / 1024u;
    out->free_kb = free_b / 1024u;
    out->blocks = blocks;
    out->free_blocks = free_blocks;
}
