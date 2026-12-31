/* test_posix_transport.c — End-to-end host integration test for the multi-OS
 * POSIX/Linux Desk Protocol v1.3 stack:
 *   1. Verifies built-in zero-dependency TrueType rasterizer on SarasaMonoSC
 *      (Latin + CJK glyphs).
 *   2. Spawns headless `deskd` on a temp AF_UNIX socket.
 *   3. Connects via libdesk (`client.c` + `transport_posix.c`).
 *   4. Verifies HELLO, GET_EVT_RING (SCM_RIGHTS + mmap + wake fd),
 *      SURFACE_CREATE (double-buffered swapchain via SCM_RIGHTS),
 *      WIN_CREATE/SHOW, SURFACE_COMMIT, DESK_EVT_FRAME_DONE wakeup,
 *      and CAPTURE_FRAME pixel readback.
 */
#include <assert.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>

#include <desk/client.h>
#include <desk_os/desk_os.h>
#include <dui/font.h>

static int g_pass = 0;
static int g_fail = 0;

#define CHECK(cond, msg) do { \
    if (cond) { g_pass++; } \
    else { fprintf(stderr, "FAIL: %s (line %d)\n", (msg), __LINE__); g_fail++; } \
} while (0)

/* Captures right after a geometry change: dimensions must match and the frame
 * must already contain the desktop (never a zeroed framebuffer). */
static void check_capture(desk_conn_t* c, uint32_t w, uint32_t h, const char* what) {
    desk_display_t d;
    memset(&d, 0, sizeof(d));
    CHECK(desk_get_display(c, 0, &d) == DESK_OK && d.width == w && d.height == h, what);
    desk_rep_capture_frame_t cap;
    memset(&cap, 0, sizeof(cap));
    int32_t rc = desk_capture_frame(c, 0, 0, 0, 0, 0, &cap);
    CHECK(rc == DESK_OK && cap.width == w && cap.height == h, what);
    if (rc != DESK_OK) return;
    uint32_t* px = (uint32_t*)desk_capture_map(c, &cap);
    CHECK(px != NULL, what);
    if (px == NULL) return;
    uint32_t win_px = 0;
    for (uint32_t i = 0; i < cap.width * cap.height; i++)
        if ((px[i] & 0x00FFFFFFu) == 0x0033AA55u) win_px++;
    CHECK(win_px > 200u * 120u / 2u, what);
    desk_capture_unmap(c, px, cap.stride * cap.height);
}

static void test_mode_switch(desk_conn_t* c) {
    /* Includes equal-byte-size portrait/landscape swaps (800x480 <-> 480x800). */
    static const uint32_t modes[][2] = {
        { 800, 480 }, { 480, 800 }, { 1280, 720 }, { 720, 1280 }, { 800, 480 }
    };
    for (size_t i = 0; i < sizeof(modes) / sizeof(modes[0]); i++) {
        CHECK(desk_set_display_mode(c, 0, modes[i][0], modes[i][1]) == DESK_OK, "set mode");
        check_capture(c, modes[i][0], modes[i][1], "first capture after mode switch");
    }
    CHECK(desk_set_display_mode(c, 0, 100, 100) != DESK_OK, "undersized mode rejected");
    check_capture(c, 800, 480, "rejected mode leaves display intact");

    CHECK(desk_set_display_config(c, 0, DESK_DISPLAY_CHG_ROTATION | DESK_DISPLAY_CHG_SCALE,
            DESK_ROTATE_90, 1) != DESK_OK, "bad scale rejected");
    check_capture(c, 800, 480, "bad scale does not half-apply rotation");
    CHECK(desk_set_display_config(c, 0, DESK_DISPLAY_CHG_ROTATION, DESK_ROTATE_90, 0) == DESK_OK,
            "rotate 90");
    check_capture(c, 480, 800, "first capture after rotation");
    CHECK(desk_set_display_mode(c, 0, 720, 1280) == DESK_OK, "set mode while rotated");
    check_capture(c, 720, 1280, "mode is logical while rotated");
    CHECK(desk_set_display_config(c, 0, DESK_DISPLAY_CHG_ROTATION, DESK_ROTATE_0, 0) == DESK_OK,
            "rotate back");
    check_capture(c, 1280, 720, "capture after rotating back");
}

int main(int argc, char** argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: %s <path/to/deskd_host>\n", argv[0]);
        return 2;
    }
    const char* deskd_bin = argv[1];

    char sock_path[128];
    snprintf(sock_path, sizeof(sock_path), "/tmp/deskd_test_%d.sock", (int)getpid());
    unlink(sock_path);

    /* 1. Test built-in zero-dependency TrueType rasterizer on SarasaMonoSC (Latin + CJK). */
    char cfg_path[128];
    snprintf(cfg_path, sizeof(cfg_path), "/tmp/deskd_fonts_%d.json", (int)getpid());
    FILE* f = fopen(cfg_path, "w");
    assert(f != NULL);
    fprintf(f,
        "{\"default\":\"sarasa\",\"roles\":{\"ui\":\"sarasa\",\"mono\":\"sarasa\",\"title\":\"sarasa\"},"
        "\"families\":[{\"name\":\"sarasa\",\"file\":\"usr/system/fonts/SarasaMonoSC-Regular.ttf\",\"fallback\":[]}]}\n");
    fclose(f);

    bool font_ok = dui_font_init_config(cfg_path);
    CHECK(font_ok, "dui_font_init_config loads SarasaMonoSC-Regular.ttf");
    dui_font_t* ui_font = dui_font_role(DUI_FONT_ROLE_UI);
    CHECK(ui_font != NULL, "dui_font_role(UI) returns valid handle");
    int32_t w_en = dui_text_width(ui_font, 18, "Hello Desk");
    int32_t w_zh = dui_text_width(ui_font, 18, "你好世界");
    CHECK(w_en > 40 && w_en < 300, "Latin text width reasonable");
    CHECK(w_zh > 40 && w_zh < 300, "CJK text width reasonable");

    uint32_t test_canvas[128 * 40];
    for (int i = 0; i < 128 * 40; i++) test_canvas[i] = 0xFF101010u;
    gfx_t tg;
    gfx_init(&tg, test_canvas, 128, 40, 128 * 4);
    dui_text_draw(&tg, ui_font, 18, 4, 8, "Hi 中", 0xFFFFFFFFu);
    int lit_px = 0;
    for (int i = 0; i < 128 * 40; i++) {
        if ((test_canvas[i] & 0x00FFFFFFu) != 0x00101010u) lit_px++;
    }
    CHECK(lit_px > 40, "TrueType rasterizer drew visible Latin + CJK pixels");
    dui_font_shutdown();
    unlink(cfg_path);

    /* 2. Spawn headless deskd on temporary AF_UNIX socket. */
    pid_t srv_pid = fork();
    assert(srv_pid >= 0);
    if (srv_pid == 0) {
        setenv("DESK_HEADLESS", "1", 1);
        setenv("DESK_HEADLESS_W", "640", 1);
        setenv("DESK_HEADLESS_H", "480", 1);
        setenv("DESK_TEST_TRUST_SELF", "1", 1);
        setenv(DESK_SOCK_ENV, sock_path, 1);
        execl(deskd_bin, deskd_bin, (char*)NULL);
        _exit(127);
    }

    setenv(DESK_SOCK_ENV, sock_path, 1);

    desk_conn_t* c = NULL;
    for (int i = 0; i < 100; i++) {
        c = desk_connect_ex(sock_path, DESK_CONN_FLAG_SHELL | DESK_CONN_FLAG_CAPTURE);
        if (c != NULL) break;
        desk_os_sleep_ms(20u);
    }
    CHECK(c != NULL, "desk_connect_ex succeeded over AF_UNIX + SCM_RIGHTS");
    if (c == NULL) goto cleanup;

    const desk_rep_hello_t* hi = desk_hello_reply(c);
    CHECK(hi != NULL && hi->server_version >= DESK_VERSION_V1_3,
          "server negotiated Desk Protocol v1.3");
    desk_display_t disp;
    memset(&disp, 0, sizeof(disp));
    CHECK(desk_get_display(c, 0, &disp) == DESK_OK, "desk_get_display succeeded");
    CHECK(disp.width == 640 && disp.height == 480, "display reported 640x480");

    /* 3. Create double-buffered swapchain surface via SCM_RIGHTS. */
    desk_surface_t surf;
    memset(&surf, 0, sizeof(surf));
    int32_t s_rc = desk_surface_create(c, 200, 120,
            DESK_SURFACE_FLAG_OPAQUE | DESK_SURFACE_FLAG_DOUBLE_BUFFER, &surf);
    CHECK(s_rc == DESK_OK && surf.used, "desk_surface_create (double-buffered) succeeded");
    CHECK(surf.bufs[0] != NULL && surf.bufs[1] != NULL && surf.pixels != NULL,
          "double-buffered swapchain mapped both buffers via SCM_RIGHTS");

    if (s_rc == DESK_OK) {
        uint32_t* px0 = (uint32_t*)surf.pixels;
        for (uint32_t i = 0; i < 200u * 120u; i++)
            px0[i] = 0xFF33AA55u;

        desk_win_configure_t conf;
        memset(&conf, 0, sizeof(conf));
        int32_t w_rc = desk_win_create(c, &surf, DESK_WIN_TYPE_PANEL,
                DESK_WIN_FLAG_POSITION_FIXED | DESK_WIN_FLAG_NO_ANIM,
                40, 40, "POSIX Test", "test.posix", &conf);
        CHECK(w_rc == DESK_OK && conf.win_id > 0, "desk_win_create succeeded");
        CHECK(desk_win_show(c, conf.win_id, true) == DESK_OK, "desk_win_show(true) succeeded");

        desk_rect_t dmg = { 0, 0, 200, 120 };
        CHECK(desk_surface_commit(c, &surf, &dmg, 1) == DESK_OK,
              "desk_surface_commit #1 (buf0) succeeded");

        /* Wait for frame #1, then paint and commit swapped buf1 (verifies full double-buffer flip). */
        bool got_frame_done = false;
        uint64_t deadline = desk_os_time_ms() + 1500u;
        while (desk_os_time_ms() < deadline && !got_frame_done) {
            desk_event_t ev;
            if (desk_wait_event(c, &ev, 50) > 0) {
                if (ev.hdr.type == DESK_EVT_FRAME_DONE &&
                    ev.u.frame_done.win_id == conf.win_id &&
                    ev.u.frame_done.frame_id >= surf.frame_id) {
                    got_frame_done = true;
                }
            }
        }
        uint32_t* px1 = (uint32_t*)surf.pixels;
        for (uint32_t i = 0; i < 200u * 120u; i++)
            px1[i] = 0xFF33AA55u;
        CHECK(desk_surface_commit(c, &surf, &dmg, 1) == DESK_OK,
              "desk_surface_commit #2 (buf1) succeeded");
        got_frame_done = false;
        deadline = desk_os_time_ms() + 1500u;
        while (desk_os_time_ms() < deadline && !got_frame_done) {
            desk_event_t ev;
            if (desk_wait_event(c, &ev, 50) > 0) {
                if (ev.hdr.type == DESK_EVT_FRAME_DONE &&
                    ev.u.frame_done.win_id == conf.win_id &&
                    ev.u.frame_done.frame_id >= surf.frame_id) {
                    got_frame_done = true;
                }
            }
        }
        CHECK(got_frame_done, "received DESK_EVT_FRAME_DONE via mmap ring + wake fd");

        /* Test CAPTURE_FRAME pixel readback via SCM_RIGHTS + mmap! */
        desk_rep_capture_frame_t cap;
        memset(&cap, 0, sizeof(cap));
        int32_t crc = desk_capture_frame(c, 0, 0, 0, 0, 0, &cap);
        CHECK(crc == DESK_OK && cap.width == 640 && cap.height == 480,
              "desk_capture_frame succeeded over AF_UNIX + SCM_RIGHTS");
        if (crc == DESK_OK) {
            uint32_t* cap_px = (uint32_t*)desk_capture_map(c, &cap);
            CHECK(cap_px != NULL, "desk_capture_map mapped capture buffer via SCM_RIGHTS");
            if (cap_px != NULL) {
                int32_t sx = conf.x + 100;
                int32_t sy = conf.y + 60;
                uint32_t sample = cap_px[sy * 640 + sx] & 0x00FFFFFFu;
                if (sample != 0x0033AA55u) {
                    int non_bg = 0;
                    for (uint32_t i = 0; i < 640u * 480u; i++) {
                        if (cap_px[i] != cap_px[0]) non_bg++;
                    }
                    fprintf(stderr, "  debug: conf=(%d,%d %dx%d) sample(%d,%d)=0x%08X non_bg=%d\n",
                            conf.x, conf.y, conf.width, conf.height, sx, sy, cap_px[sy * 640 + sx], non_bg);
                }
                CHECK(sample == 0x0033AA55u,
                      "captured framebuffer pixel matches painted window (0x33AA55)");
                desk_capture_unmap(c, cap_px, cap.stride * cap.height);
            }
        }

        test_mode_switch(c);

        CHECK(desk_win_destroy(c, conf.win_id) == DESK_OK, "desk_win_destroy succeeded");
        CHECK(desk_surface_destroy(c, &surf) == DESK_OK, "desk_surface_destroy succeeded");
    }

    desk_disconnect(c);

cleanup:
    kill(srv_pid, SIGTERM);
    int st = 0;
    waitpid(srv_pid, &st, 0);
    unlink(sock_path);

    printf("test_posix_transport: %d passed, %d failed\n", g_pass, g_fail);
    return g_fail == 0 ? 0 : 1;
}
