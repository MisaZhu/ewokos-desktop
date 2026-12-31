/* desk_os/desk_os.h — Multi-OS Platform Abstraction Layer (PAL) umbrella header.
 *
 * Isolates all OS-specific primitives (time, logging, filesystem, shared memory,
 * counting semaphores, process queries) behind a tiny, freestanding-friendly C11
 * interface so protocol, libdesk, libdui, deskd, deskhold, ewok CLI, and NSH
 * build cleanly across EwokOS, Linux (Unkernel/Desktop/Embedded), BSD, macOS,
 * and future operating systems without #ifdef clutter in core logic.
 */
#ifndef DESK_OS_H
#define DESK_OS_H

#if defined(__ewokos__) && !defined(DESK_OS_EWOKOS)
#define DESK_OS_EWOKOS 1
#endif

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* ---- Monotonic Time & Sleep ----------------------------------------------- */

uint64_t desk_os_time_us(void);
uint64_t desk_os_time_ms(void);
void     desk_os_sleep_us(uint64_t us);
void     desk_os_sleep_ms(uint32_t ms);

/* ---- Logging -------------------------------------------------------------- */

void desk_os_log(const char* fmt, ...)
#if defined(__GNUC__) || defined(__clang__)
    __attribute__((format(printf, 1, 2)))
#endif
;
void desk_os_log_write(const char* buf, size_t len);

/* ---- Filesystem Helpers --------------------------------------------------- */

/* Reads an entire file into a heap-allocated buffer of (*out_size + 1) bytes
 * with a trailing NUL byte. Caller must free() the returned pointer.
 * Returns NULL on error (or empty file when *out_size == 0). */
uint8_t* desk_os_readfile(const char* path, int* out_size);

/* Atomically publishes an IPC/state file so readers never observe partial data
 * or unlink an open inode. Returns 0 on success, -1 on failure. */
int desk_os_write_ready_file(const char* path, const uint8_t* data, size_t len);

/* Recursively creates directory components (mkdir -p). Returns 0 on success. */
int desk_os_mkdir_p(const char* path, uint32_t mode);

/* ---- Shared Memory -------------------------------------------------------- */

typedef struct desk_os_shm {
    int32_t  id;    /* positive opaque wire id (> 0 when valid, -1 otherwise) */
    int      fd;    /* OS backing fd (>= 0 for FD-passing transports, -1 otherwise) */
    uint32_t size;  /* mapped size in bytes */
    void*    ptr;   /* local virtual mapping (NULL when unmapped) */
} desk_os_shm_t;

static inline void desk_os_shm_reset(desk_os_shm_t* seg) {
    if (seg == NULL) return;
    seg->id = -1;
    seg->fd = -1;
    seg->size = 0;
    seg->ptr = NULL;
}

/* Server-side: allocates & maps a zero-filled shared memory segment.
 * Populates id (> 0), size, ptr, and fd (>= 0 on POSIX/FD-capable OSes).
 * Returns 0 on success, -1 on failure. */
int  desk_os_shm_alloc(uint32_t size, desk_os_shm_t* out);

/* Client-side: attaches an existing shared memory segment by opaque wire id
 * (EwokOS shmat or POSIX named-SHM fallback). Returns 0 on success, -1 on error. */
int  desk_os_shm_attach_id(int32_t shm_id, uint32_t size, desk_os_shm_t* out);

/* Client-side: attaches a shared memory segment from an OS fd received via
 * SCM_RIGHTS (or similar handle-passing mechanism). Does not close `fd` on
 * failure; on success closes `fd` after mmap unless kept internally.
 * Returns 0 on success, -1 on failure. */
int  desk_os_shm_attach_fd(int fd, int32_t shm_id, uint32_t size, desk_os_shm_t* out);

/* Client-side: unmaps local virtual memory without destroying server backing. */
void desk_os_shm_detach(desk_os_shm_t* seg);

/* Server-side: unmaps local virtual memory and releases the backing segment. */
void desk_os_shm_free(desk_os_shm_t* seg);

/* ---- Counting Semaphore (for multi-core strip workers) -------------------- */

typedef struct desk_os_sem desk_os_sem_t;

/* Allocates a private counting semaphore initialized to `initial_count`. */
desk_os_sem_t* desk_os_sem_create(uint32_t initial_count);
void           desk_os_sem_destroy(desk_os_sem_t* sem);
/* Blocks until a permit is acquired. Returns 0 on success, -1 on error. */
int            desk_os_sem_wait(desk_os_sem_t* sem);
/* Releases one permit. */
void           desk_os_sem_post(desk_os_sem_t* sem);

/* ---- Process & Diagnostics ------------------------------------------------ */

bool    desk_os_pid_alive(int32_t pid);
int32_t desk_os_proc_uid(int32_t pid);
int     desk_os_proc_cmd(int32_t pid, char* out, size_t cap);
int32_t desk_os_spawn_detached(const char* const* argv, int argc);

typedef struct desk_os_heap_info {
    uint32_t used_kb;
    uint32_t free_kb;
    uint32_t blocks;
    uint32_t free_blocks;
} desk_os_heap_info_t;

void desk_os_heap_stat(desk_os_heap_info_t* out);

#ifdef __cplusplus
}
#endif

#endif /* DESK_OS_H */
