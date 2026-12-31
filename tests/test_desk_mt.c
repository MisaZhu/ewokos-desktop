/* test_desk_mt.c — The strip pool must run every row exactly once even when two
 * threads (compositor + window capture) dispatch jobs concurrently. */
#include "desk_mt.h"

#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>

#define ROWS   256
#define ROUNDS 20000

typedef struct { uint32_t hits[ROWS]; } job_t;

static int g_bad;

static void mark(int32_t y0, int32_t y1, void* ctx) {
    job_t* j = (job_t*)ctx;
    for (int32_t y = y0; y < y1; y++)
        __atomic_add_fetch(&j->hits[y], 1u, __ATOMIC_RELAXED);
}

static void* caller(void* arg) {
    (void)arg;
    static _Thread_local job_t j;
    for (int r = 0; r < ROUNDS; r++) {
        memset(&j, 0, sizeof(j));
        desk_mt_parallel_rows(0, ROWS, 16, mark, &j);
        for (int y = 0; y < ROWS; y++)
            if (__atomic_load_n(&j.hits[y], __ATOMIC_RELAXED) != 1u)
                __atomic_add_fetch(&g_bad, 1, __ATOMIC_RELAXED);
    }
    return NULL;
}

int main(void) {
    desk_mt_init();
    pthread_t t;
    if (pthread_create(&t, NULL, caller, NULL) != 0) return 1;
    (void)caller(NULL);
    pthread_join(t, NULL);
    printf("test_desk_mt: %d rows dropped or repeated\n", g_bad);
    return g_bad == 0 ? 0 : 1;
}
