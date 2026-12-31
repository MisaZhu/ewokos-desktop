/* test_deskvncd.c — encoder regression tests for sbin/deskvncd.
 *
 * Runs encode_fb_update() against a fake capture, decodes the emitted RFB
 * rectangles the way a viewer does (one inflate stream per encoding) and
 * compares the result with the source framebuffer. */
#include <stdarg.h>
#include <stdint.h>
#include <sys/shm.h>

#define shmat(id, addr, flags) fake_shmat(id)
#define shmdt(ptr)             ((void)(ptr), 0)
static void* fake_shmat(int id);

#define main deskvncd_main
#include "../sbin/deskvncd/deskvncd.c"
#undef main

static int g_pass, g_fail;
#define CHECK(c) do { if (c) g_pass++; else { g_fail++; \
    printf("FAIL %s:%d: %s\n", __FILE__, __LINE__, #c); } } while (0)

/* ---- fakes ---- */
static uint32_t* g_fb;
static uint32_t  g_w, g_h, g_flags;
static int       g_injected_up;
static int       g_injected_motion;
static int32_t   g_last_motion_x, g_last_motion_y;

static void* fake_shmat(int id) { (void)id; return g_fb; }
void slog(const char* fmt, ...) { (void)fmt; }
static uint32_t g_fake_time_us;
uint32_t desk_time_us(void) { return g_fake_time_us += 10u; }
desk_conn_t* desk_connect_ex(const char* n, uint32_t f) { (void)n; (void)f; return NULL; }
void desk_disconnect(desk_conn_t* c) { (void)c; }
int32_t desk_get_display(desk_conn_t* c, uint32_t i, desk_display_t* out) {
    (void)c; (void)i; memset(out, 0, sizeof(*out));
    out->width = g_w; out->height = g_h;
    return DESK_OK;
}
int32_t desk_inject_input(desk_conn_t* c, uint32_t kind, uint32_t flags,
        int32_t a, int32_t b, int32_t x, int32_t y) {
    (void)c; (void)flags; (void)x; (void)y;
    if (kind == DESK_INJECT_PTR_MOTION) {
        g_injected_motion++;
        g_last_motion_x = a;
        g_last_motion_y = b;
    }
    if ((kind == DESK_INJECT_KEY && a == 30 && b == 0) ||
            (kind == DESK_INJECT_PTR_BUTTON && b == 0))
        g_injected_up++;
    return DESK_OK;
}
int32_t desk_capture_frame(desk_conn_t* c, int32_t win, uint32_t disp, uint32_t flags,
        uint32_t mw, uint32_t mh, desk_rep_capture_frame_t* out) {
    (void)c; (void)win; (void)disp; (void)flags; (void)mw; (void)mh;
    memset(out, 0, sizeof(*out));
    out->shm_id = 1; out->width = g_w; out->height = g_h;
    out->stride = g_w * 4u; out->flags = g_flags;
    return DESK_OK;
}

/* ---- viewer side ---- */
static uint32_t* g_view;
static z_stream  g_inf[2];

static uint32_t rd32(const uint8_t* p) {
    return (uint32_t)p[0] << 24 | (uint32_t)p[1] << 16 | (uint32_t)p[2] << 8 | p[3];
}
static uint32_t cpx(const uint8_t** p) {
    uint32_t v = (uint32_t)(*p)[0] | (uint32_t)(*p)[1] << 8 | (uint32_t)(*p)[2] << 16;
    *p += 3;
    return v;
}

static bool decode_zrle(const uint8_t* p, const uint8_t* end,
        uint32_t rx, uint32_t ry, uint32_t rw, uint32_t rh) {
    for (uint32_t ty = 0; ty < rh; ty += 64u) for (uint32_t tx = 0; tx < rw; tx += 64u) {
        uint32_t tw = rw - tx < 64u ? rw - tx : 64u, th = rh - ty < 64u ? rh - ty : 64u;
        uint32_t px[4096], pal[128], n = tw * th, i = 0;
        if (p >= end) return false;
        uint32_t sub = *p++;
        if (sub == 0u) {
            while (i < n) px[i++] = cpx(&p);
        } else if (sub == 1u) {
            uint32_t c = cpx(&p);
            while (i < n) px[i++] = c;
        } else if (sub <= 16u) {
            for (uint32_t k = 0; k < sub; k++) pal[k] = cpx(&p);
            uint32_t bits = sub == 2u ? 1u : sub <= 4u ? 2u : 4u;
            for (uint32_t y = 0; y < th; y++) {
                uint32_t sh = 8u;
                for (uint32_t x = 0; x < tw; x++) {
                    sh -= bits;
                    uint32_t k = (*p >> sh) & ((1u << bits) - 1u);
                    if (k >= sub) return false;
                    px[i++] = pal[k];
                    if (sh == 0u) { p++; sh = 8u; }
                }
                if (sh != 8u) p++;
            }
        } else if (sub >= 128u) {
            uint32_t np = sub - 128u;
            for (uint32_t k = 0; k < np; k++) pal[k] = cpx(&p);
            while (i < n) {
                uint32_t run = 1u, c, k = 0;
                if (np == 0u) c = cpx(&p);
                else {
                    k = *p++;
                    if ((k & 127u) >= np) return false;
                    c = pal[k & 127u];
                }
                if (np == 0u || (k & 128u)) {
                    uint8_t b;
                    do { b = *p++; run += b; } while (b == 255u);
                }
                if (i + run > n) return false;
                while (run--) px[i++] = c;
            }
        } else {
            return false;
        }
        for (uint32_t y = 0; y < th; y++)
            memcpy(g_view + (size_t)(ry + ty + y) * g_w + rx + tx, px + y * tw, tw * 4u);
    }
    return p == end;
}

static bool view_apply(const uint8_t* p, size_t len) {
    const uint8_t* end = p + len;
    uint32_t n = (uint32_t)p[2] << 8 | p[3];
    p += 4;
    while (n--) {
        uint32_t x = p[0] << 8 | p[1], y = p[2] << 8 | p[3];
        uint32_t w = p[4] << 8 | p[5], h = p[6] << 8 | p[7], enc = rd32(p + 8);
        p += 12;
        if (x + w > g_w || y + h > g_h) return false;
        uint32_t zl = rd32(p);
        p += 4;
        size_t cap = (size_t)w * h * 4u + 65536u;
        uint8_t* out = malloc(cap);
        z_stream* z = &g_inf[enc == RFB_ENC_ZLIB ? VNC_Z_ZLIB : VNC_Z_ZRLE];
        z->next_in = (Bytef*)p; z->avail_in = zl;
        z->next_out = out; z->avail_out = (uInt)cap;
        int rc = inflate(z, Z_SYNC_FLUSH);
        size_t got = cap - z->avail_out;
        bool ok = rc == Z_OK && z->avail_in == 0;
        if (ok && enc == RFB_ENC_ZRLE)
            ok = decode_zrle(out, out + got, x, y, w, h);
        else if (ok) {
            ok = got == (size_t)w * h * 4u;
            for (uint32_t r = 0; ok && r < h; r++)
                memcpy(g_view + (size_t)(y + r) * g_w + x, out + (size_t)r * w * 4u, w * 4u);
        }
        free(out);
        if (!ok) return false;
        p += zl;
    }
    return p == end;
}

static bool same(void) {
    for (size_t i = 0; i < (size_t)g_w * g_h; i++)
        if ((g_fb[i] ^ g_view[i]) & 0xFFFFFFu) return false;
    return true;
}

static vnc_client_t* start(uint32_t w, uint32_t h) {
    g_w = w; g_h = h; g_flags = 0;
    g_fb = calloc((size_t)w * h, 4u);
    g_view = calloc((size_t)w * h, 4u);
    vnc_client_t* cl = calloc(1, sizeof(*cl));
    cl->fd = -1;
    cl->desk = (desk_conn_t*)cl; /* opaque to the fakes */
    cl->cap_shm_id = -1;
    cl->cap_w = w; cl->cap_h = h;
    cl->prev_fb = calloc((size_t)w * h, 4u);
    pf_set_default(&cl->pf);
    cl->allow_zlib = cl->client_wants_zrle = cl->client_prefers_zrle = true;
    zrle_pool_init(cl);
    update_active_encoding(cl);
    for (int i = 0; i < 2; i++) {
        memset(&g_inf[i], 0, sizeof(g_inf[i]));
        inflateInit(&g_inf[i]);
    }
    return cl;
}

static void stop(vnc_client_t* cl) {
    zrle_pool_destroy(cl);
    for (int i = 0; i < 2; i++) {
        inflateEnd(&g_inf[i]);
        if (cl->z_ready[i]) deflateEnd(&cl->zs[i]);
    }
    free(cl->prev_fb); free(cl->raw_buf); free(cl->z_buf); free(cl->enc_buf);
    free(cl); free(g_fb); free(g_view);
}

static bool step(vnc_client_t* cl, bool inc, uint16_t x, uint16_t y, uint16_t w, uint16_t h) {
    cl->enc_len = 0;
    int rc = encode_fb_update(cl, inc, x, y, w, h);
    return rc >= 0 && (cl->enc_len == 0 || view_apply(cl->enc_buf, cl->enc_len));
}

static void noise(uint32_t colors) {
    uint32_t s = 12345u + colors;
    for (size_t i = 0; i < (size_t)g_w * g_h; i++) {
        s = s * 1664525u + 1013904223u;
        g_fb[i] = colors ? ((s >> 8) % colors) * 0x030507u : s & 0xFFFFFFu;
    }
}

int main(void) {
    /* Palette sizes across every ZRLE sub-encoding, plus incompressible noise. */
    static const uint32_t k_cols[] = { 1, 2, 3, 4, 5, 16, 17, 64, 65, 0 };
    vnc_client_t* cl = start(800, 480);
    for (size_t i = 0; i < sizeof(k_cols) / sizeof(k_cols[0]); i++) {
        noise(k_cols[i]);
        CHECK(step(cl, false, 0, 0, 800, 480) && same());
    }

    /* Requests whose x+w / y+h wrap 16 bits must be clamped, not wrapped. */
    CHECK(step(cl, false, 700, 400, 65535, 65535) && same());
    CHECK(step(cl, true, 799, 479, 65000, 65100) && same());

    /* A sub-region request consumes deskd's damage; later full requests must
     * still deliver what was outside it, even when deskd says "unchanged". */
    CHECK(step(cl, true, 0, 0, 800, 480) && same());
    g_fb[470 * 800 + 790] ^= 0xFFFFFFu;
    CHECK(step(cl, true, 0, 0, 64, 64) && !same());
    g_flags = DESK_CAPTURE_REP_UNCHANGED;
    CHECK(step(cl, true, 0, 0, 800, 480) && same());
    CHECK(!cl->diff_debt);
    g_flags = 0;

    /* A small pending request must not swallow a later, larger one. */
    cl->fb_req_pending = false;
    merge_fb_request(cl, true, 0, 0, 64, 64);
    merge_fb_request(cl, true, 0, 0, 800, 480);
    CHECK(cl->fb_req_inc && cl->req_w == 800u && cl->req_h == 480u);
    merge_fb_request(cl, false, 10, 10, 65535, 65535);
    CHECK(!cl->fb_req_inc && cl->req_x == 0u && cl->req_w == 65535u);
    cl->fb_req_pending = false;

    /* Switching encodings back and forth keeps both inflate streams valid. */
    for (int i = 0; i < 4; i++) {
        cl->client_wants_zrle = cl->client_prefers_zrle = (i & 1) != 0;
        cl->client_wants_zlib = (i & 1) == 0;
        update_active_encoding(cl);
        CHECK(cl->use_zlib == ((i & 1) == 0));
        noise(i == 0 ? 0u : 40u + (uint32_t)i);
        CHECK(step(cl, false, 0, 0, 800, 480) && same());
    }

    /* Hostile pixel formats fall back to the default. */
    uint8_t wire[16];
    pf_encode_wire(&cl->pf, wire);
    wire[10] = 200;
    pf_decode_wire(&cl->pf, wire, false);
    CHECK(cl->pf.red_shift <= 31u);

    /* 16-bit white packs to 0xFFFF and 32-bit formats may pack to 0xFFFFFFFF:
     * neither may be mistaken for "no previous colour". */
    for (size_t i = 0; i < (size_t)g_w * g_h; i++) g_fb[i] = 0xFFFFFFFFu;
    uint8_t tile[64 * 64 * 4 + 1024];
    rfb_pf_t odd = cl->pf;
    odd.is_native_xrgb32 = false;
    odd.bpp = 32; odd.depth = 32; odd.cpixel_bytes = 4;
    odd.red_max = 65535; odd.green_max = 65535; odd.blue_max = 65535;
    odd.red_shift = 16; odd.green_shift = 8; odd.blue_shift = 0;
    size_t tl = zrle_encode_one_tile(&odd, g_fb, g_w, 0, 0, 64, 64, 0xFFFFFFu, tile);
    CHECK(tl == 5u && tile[0] == 1u);

    /* Pure pointer motion coalesces within VNC_PTR_PACE_US; button press flushes
     * the exact latest coordinate before firing. */
    g_injected_motion = 0;
    cl->disp_w = g_w; cl->disp_h = g_h;
    cl->ptr_x = 0; cl->ptr_y = 0; cl->ptr_buttons = 0;
    cl->ptr_motion_pending = false; cl->last_ptr_inject_us = 0;
    handle_pointer_event(cl, 0, 10, 10);
    handle_pointer_event(cl, 0, 20, 20);
    handle_pointer_event(cl, 0, 30, 30);
    CHECK(g_injected_motion == 1 && cl->ptr_motion_pending);
    handle_pointer_event(cl, 1, 40, 45);
    CHECK(g_injected_motion == 2 && !cl->ptr_motion_pending &&
          g_last_motion_x == 40 && g_last_motion_y == 45);

    /* Bandwidth-aware probe pacing: small frames keep base FPS, big drag frames
     * stretch up to VNC_BW_MAX_US so Wi-Fi/wland is not saturated. */
    cl->frame_interval_us = 33333u;
    cl->last_input_us = g_fake_time_us;
    cl->last_tx_bytes = 4096u;
    CHECK(probe_interval_us(cl, g_fake_time_us) == 33333u);
    cl->last_tx_bytes = 45000u;
    CHECK(probe_interval_us(cl, g_fake_time_us) > 33333u &&
          probe_interval_us(cl, g_fake_time_us) <= VNC_BW_MAX_US);
    cl->last_tx_bytes = 200000u;
    CHECK(probe_interval_us(cl, g_fake_time_us) == VNC_BW_MAX_US);
    /* Passive viewers (no recent local input) still respect bandwidth pacing. */
    cl->ptr_buttons = 0u;
    cl->last_input_us = g_fake_time_us - 1000000u;
    cl->idle_probes = 0u;
    CHECK(probe_interval_us(cl, g_fake_time_us) == VNC_BW_MAX_US);
    cl->last_tx_bytes = 0u;

    /* Disconnect mid-drag releases buttons and keys. */
    cl->ptr_buttons = 1u;
    cl->held_keys[30 >> 3] |= 1u << (30 & 7);
    release_held_input(cl);
    CHECK(g_injected_up == 2 && cl->ptr_buttons == 0u);
    stop(cl);

    /* Changes beyond 4096x2048 on a 5K display. */
    cl = start(5120, 2880);
    CHECK(step(cl, false, 0, 0, 5120, 2880) && same());
    g_fb[(size_t)10 * 5120 + 5000] = 0x123456u;
    g_fb[(size_t)2870 * 5120 + 5110] = 0x654321u;
    CHECK(step(cl, true, 0, 0, 5120, 2880) && same());

    /* More dirty runs than one update can carry are finished by later ones. */
    for (uint32_t y = 0; y < 2880u; y += 32u)
        for (uint32_t x = (y / 32u % 2u) * 64u; x < 5120u; x += 128u)
            g_fb[(size_t)y * 5120 + x] ^= 0xFFFFFFu;
    CHECK(step(cl, true, 0, 0, 5120, 2880));
    g_flags = DESK_CAPTURE_REP_UNCHANGED;
    for (int i = 0; i < 20 && cl->diff_debt; i++)
        CHECK(step(cl, true, 0, 0, 5120, 2880));
    CHECK(same());
    stop(cl);

    printf("test_deskvncd: %d passed, %d failed\n", g_pass, g_fail);
    return g_fail != 0;
}
