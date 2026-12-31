/* desk_mt.c — Persistent 3-worker pthread pool for 4-core strip compositing.
 *
 * Hybrid lock-free atomic spin + kernel semaphore sleep:
 *   - Workers spin briefly (bounded iteration count, no syscalls) on per-slot
 *     atomic epochs so back-to-back strip dispatches avoid a kernel wakeup.
 *   - After that they park on private kernel counting semaphores (0% idle CPU).
 *
 * The pool runs one job at a time. Callers on different threads (compositor vs.
 * a window capture request) may race for it; the loser runs its job inline.
 */
#include "desk_mt.h"
#include <desk_os/desk_os.h>

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <pthread.h>

#define DESK_MT_WORKERS           3
#define DESK_MT_TOTAL             (DESK_MT_WORKERS + 1)
/* Zero-syscall bounded spin counts: keeps workers hot across back-to-back
 * strips within the same frame (< ~5-15 us) for 100+ fps local compositing. */
#define DESK_MT_WORKER_SPIN_ITERS 512
#define DESK_MT_MAIN_SPIN_ITERS   2048

static inline void desk_mt_cpu_relax(void) {
#if defined(__aarch64__) || defined(__arm__)
    __asm__ __volatile__("yield" ::: "memory");
#elif defined(__x86_64__) || defined(__i386__)
    __asm__ __volatile__("pause" ::: "memory");
#else
    __atomic_signal_fence(__ATOMIC_SEQ_CST);
#endif
}

typedef struct {
    desk_os_sem_t*  work_sem[DESK_MT_TOTAL]; /* index 1..DESK_MT_WORKERS */
    desk_os_sem_t*  done_sem;
    pthread_t       threads[DESK_MT_WORKERS];
    int             worker_ids[DESK_MT_WORKERS];
    bool            initialized;
    int32_t         in_flight; /* atomic: 1 while one caller owns the pool */
    int32_t         remaining;
    int32_t         done_sleeping;
    uint32_t        slot_epoch[DESK_MT_TOTAL];
    int32_t         slot_sleeping[DESK_MT_TOTAL];
    desk_mt_strip_fn fn;
    void*           ctx;
    int32_t         strip_y0[DESK_MT_TOTAL];
    int32_t         strip_y1[DESK_MT_TOTAL];
} desk_mt_pool_t;

static desk_mt_pool_t g_mt;
static int g_mt_max_threads = DESK_MT_TOTAL;

void desk_mt_set_max_threads(int max_threads) {
    if (max_threads < 1) max_threads = 1;
    if (max_threads > DESK_MT_TOTAL) max_threads = DESK_MT_TOTAL;
    __atomic_store_n(&g_mt_max_threads, max_threads, __ATOMIC_RELEASE);
}

static void* desk_mt_worker_main(void* arg) {
    int slot = *(int*)arg; /* 1..DESK_MT_WORKERS */
    desk_os_sem_t* my_sem = g_mt.work_sem[slot];
    uint32_t seen_ep = 0u;

    for (;;) {
        uint32_t cur_ep = __atomic_load_n(&g_mt.slot_epoch[slot], __ATOMIC_ACQUIRE);
        if (cur_ep == seen_ep) {
            for (int iter = 0; iter < DESK_MT_WORKER_SPIN_ITERS; iter++) {
                cur_ep = __atomic_load_n(&g_mt.slot_epoch[slot], __ATOMIC_ACQUIRE);
                if (cur_ep != seen_ep)
                    break;
                desk_mt_cpu_relax();
            }
            while ((cur_ep = __atomic_load_n(&g_mt.slot_epoch[slot], __ATOMIC_ACQUIRE)) == seen_ep) {
                __atomic_store_n(&g_mt.slot_sleeping[slot], 1, __ATOMIC_SEQ_CST);
                cur_ep = __atomic_load_n(&g_mt.slot_epoch[slot], __ATOMIC_SEQ_CST);
                if (cur_ep != seen_ep) {
                    __atomic_store_n(&g_mt.slot_sleeping[slot], 0, __ATOMIC_SEQ_CST);
                    break;
                }
                (void)desk_os_sem_wait(my_sem);
                __atomic_store_n(&g_mt.slot_sleeping[slot], 0, __ATOMIC_SEQ_CST);
            }
        }
        seen_ep = cur_ep;

        desk_mt_strip_fn fn = g_mt.fn;
        void* ctx = g_mt.ctx;
        int32_t y0 = g_mt.strip_y0[slot];
        int32_t y1 = g_mt.strip_y1[slot];

        if (y1 > y0 && fn != NULL) {
            fn(y0, y1, ctx);
        }

        if (__atomic_sub_fetch(&g_mt.remaining, 1, __ATOMIC_SEQ_CST) == 0) {
            if (__atomic_load_n(&g_mt.done_sleeping, __ATOMIC_SEQ_CST) != 0) {
                desk_os_sem_post(g_mt.done_sem);
            }
        }
    }
    return NULL;
}

void desk_mt_init(void) {
    if (g_mt.initialized)
        return;

    g_mt.done_sem = desk_os_sem_create(0);
    if (g_mt.done_sem == NULL)
        return;

    int created = 0;
    for (int i = 0; i < DESK_MT_WORKERS; i++) {
        int slot = i + 1;
        g_mt.work_sem[slot] = desk_os_sem_create(0);
        if (g_mt.work_sem[slot] == NULL)
            break;
        g_mt.worker_ids[i] = slot;
        if (pthread_create(&g_mt.threads[i], NULL, desk_mt_worker_main,
                &g_mt.worker_ids[i]) == 0) {
            created++;
        } else {
            break;
        }
    }
    if (created == DESK_MT_WORKERS) {
        g_mt.initialized = true;
    }
}

void desk_mt_parallel_rows(int32_t y0, int32_t y1, int32_t min_rows,
                           desk_mt_strip_fn fn, void* ctx) {
    if (fn == NULL || y1 <= y0)
        return;
    int32_t rows = y1 - y0;
    if (min_rows < 8) min_rows = 8;

    int max_threads = __atomic_load_n(&g_mt_max_threads, __ATOMIC_ACQUIRE);
    if (!g_mt.initialized || max_threads < 2 || rows < min_rows * 2) {
        fn(y0, y1, ctx);
        return;
    }

    int chunks = rows / min_rows;
    if (chunks > max_threads) chunks = max_threads;
    if (chunks < 2) {
        fn(y0, y1, ctx);
        return;
    }

    if (__atomic_exchange_n(&g_mt.in_flight, 1, __ATOMIC_ACQUIRE) != 0) {
        fn(y0, y1, ctx);
        return;
    }

    int32_t base = rows / chunks;
    int32_t rem  = rows % chunks;
    int32_t cur  = y0;
    for (int i = 0; i < DESK_MT_TOTAL; i++) {
        if (i < chunks) {
            int32_t len = base + (i < rem ? 1 : 0);
            g_mt.strip_y0[i] = cur;
            g_mt.strip_y1[i] = cur + len;
            cur += len;
        } else {
            g_mt.strip_y0[i] = 0;
            g_mt.strip_y1[i] = 0;
        }
    }
    g_mt.fn = fn;
    g_mt.ctx = ctx;

    int32_t n_workers = chunks - 1;
    __atomic_store_n(&g_mt.remaining, n_workers, __ATOMIC_RELEASE);

    for (int slot = 1; slot <= n_workers; slot++) {
        __atomic_add_fetch(&g_mt.slot_epoch[slot], 1u, __ATOMIC_SEQ_CST);
        if (__atomic_load_n(&g_mt.slot_sleeping[slot], __ATOMIC_SEQ_CST) != 0) {
            desk_os_sem_post(g_mt.work_sem[slot]);
        }
    }

    /* Main thread executes strip 0 concurrently with the worker threads. */
    fn(g_mt.strip_y0[0], g_mt.strip_y1[0], ctx);

    /* Fast zero-syscall spin wait on atomic completion; park on done_sem if a
     * worker was preempted. */
    if (__atomic_load_n(&g_mt.remaining, __ATOMIC_ACQUIRE) > 0) {
        for (int iter = 0; iter < DESK_MT_MAIN_SPIN_ITERS; iter++) {
            if (__atomic_load_n(&g_mt.remaining, __ATOMIC_ACQUIRE) == 0)
                break;
            desk_mt_cpu_relax();
        }
        while (__atomic_load_n(&g_mt.remaining, __ATOMIC_ACQUIRE) > 0) {
            __atomic_store_n(&g_mt.done_sleeping, 1, __ATOMIC_SEQ_CST);
            if (__atomic_load_n(&g_mt.remaining, __ATOMIC_SEQ_CST) == 0) {
                __atomic_store_n(&g_mt.done_sleeping, 0, __ATOMIC_SEQ_CST);
                break;
            }
            (void)desk_os_sem_wait(g_mt.done_sem);
            __atomic_store_n(&g_mt.done_sleeping, 0, __ATOMIC_SEQ_CST);
        }
    }

    __atomic_store_n(&g_mt.in_flight, 0, __ATOMIC_RELEASE);
}
