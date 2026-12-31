/* test_os_bridge_posix.c — nsh POSIX bridge: exec, TCP framing, terminals. */
#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

#include <desk_os/desk_os.h>

int32_t ewok_sys_exec(const char* cmd, const char* cwd, int32_t timeout_ms,
        uint8_t* out, uint32_t cap, int32_t* code, int32_t* timed_out, int32_t* truncated);
int32_t ewok_tcp_send(int32_t fd, const uint8_t* data, uint32_t len);
int32_t ewok_tcp_set_nonblock(int32_t fd, int32_t enable);
int32_t ewok_term_spawn(uint16_t cols, uint16_t rows, const char* shell, const char* cwd);
int32_t ewok_term_write(int32_t sid, const uint8_t* data, size_t len);
int32_t ewok_term_poll_exit(int32_t sid, int32_t* out_code);
int32_t ewok_term_close(int32_t sid);

/* Rust image decoder, not exercised here. */
uint32_t* nsh_decode_image_argb(const char* path, int32_t* out_w, int32_t* out_h) { return 0; }
void      nsh_free_image_argb(uint32_t* ptr, int32_t w, int32_t h) { }

static int g_pass, g_fail;
#define CHECK(c) do { if (c) g_pass++; else { g_fail++; \
    printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); } } while (0)

static void* slow_reader(void* arg) {
    static uint8_t buf[65536];
    size_t total = 0;
    ssize_t n;
    usleep(100000);
    while ((n = read(*(int*)arg, buf, sizeof(buf))) > 0) total += (size_t)n;
    return (void*)total;
}

int main(void) {
    uint8_t out[256];
    int32_t code = 0, to = 0, tr = 0;

    int32_t n = ewok_sys_exec("printf hi; exit 3", NULL, 5000, out, sizeof(out), &code, &to, &tr);
    CHECK(n == 2 && memcmp(out, "hi", 2) == 0 && code == 3 && !to);

    /* Closed stdout must not defeat the timeout; children die with the shell. */
    uint64_t t0 = desk_os_time_ms();
    ewok_sys_exec("exec >/dev/null 2>&1; sleep 8", NULL, 300, out, sizeof(out), &code, &to, &tr);
    CHECK(to && desk_os_time_ms() - t0 < 3000u);
    t0 = desk_os_time_ms();
    ewok_sys_exec("sleep 8 | sleep 8", NULL, 300, out, sizeof(out), &code, &to, &tr);
    CHECK(to && desk_os_time_ms() - t0 < 3000u);
    /* stdin is /dev/null, so readers see EOF rather than hanging. */
    ewok_sys_exec("cat", NULL, 3000, out, sizeof(out), &code, &to, &tr);
    CHECK(!to && code == 0);

    int sv[2];
    CHECK(socketpair(AF_UNIX, SOCK_STREAM, 0, sv) == 0);
    pthread_t th;
    pthread_create(&th, NULL, slow_reader, &sv[1]);
    const uint32_t big = 4u << 20;
    uint8_t* data = calloc(1, big);
    ewok_tcp_set_nonblock(sv[0], 1);
    CHECK(ewok_tcp_send(sv[0], data, big) == (int32_t)big);
    close(sv[0]);
    void* got = NULL;
    pthread_join(th, &got);
    CHECK((size_t)got == big);
    close(sv[1]);
    free(data);

    int32_t sid = ewok_term_spawn(80, 24, "/bin/sh", "/");
    CHECK(sid > 0);
    CHECK(ewok_term_write(sid, (const uint8_t*)"exit 7\n", 7) == 7);
    int reported = 0;
    for (int i = 0; i < 300; i++) {
        if (ewok_term_poll_exit(sid, &code)) {
            reported++;
            CHECK(code == 7);
        }
        if (reported && i > 250) break;
        usleep(10000);
    }
    CHECK(reported == 1);
    CHECK(ewok_term_close(sid) == 0);

    /* A finished detached child is reaped, not reported alive as a zombie. */
    const char* av[] = { "/bin/sh", "-c", "exit 0" };
    int32_t pid = desk_os_spawn_detached(av, 3);
    CHECK(pid > 0);
    bool alive = true;
    for (int i = 0; i < 200 && alive; i++) {
        alive = desk_os_pid_alive(pid);
        usleep(10000);
    }
    CHECK(!alive);
    printf("test_os_bridge_posix: %d passed, %d failed\n", g_pass, g_fail);
    return g_fail != 0;
}
