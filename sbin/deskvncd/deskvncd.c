/* deskvncd — Lightweight native RFB 3.8 (VNC) server for EwokOS Desktop.
 *
 * Captures the composited display from deskd via DESK_REQ_CAPTURE_FRAME (SHM),
 * computes 64x64 dirty tiles against the previous frame, merges adjacent dirty
 * tiles per row, compresses them with RFB Zlib (encoding 6) or Raw (encoding 0),
 * and injects remote pointer / wheel / keyboard events via DESK_REQ_INJECT_INPUT.
 *
 * Compatible with macOS Screen Sharing (vnc://<ip>:5900), TigerVNC, RealVNC,
 * and noVNC.
 *
 * Usage:
 *   deskvncd [-p <port>] [-f <fps>] [-s <max_w>x<max_h>] [--no-zlib]
 */

#include <arpa/inet.h>
#include <errno.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <netinet/tcp.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/shm.h>
#include <sys/socket.h>
#include <unistd.h>
#include <zlib.h>
#include <ewoksys/klog.h>

#include <desk/client.h>
#include <desk/input.h>
#include <desk/protocol.h>
#include <desk/window.h>

#define VNC_DEFAULT_PORT   5900
#define VNC_DEFAULT_FPS    60
#define VNC_DEFAULT_PASS   "ewokos"
#define VNC_TILE_SIZE      32
#define VNC_MAX_RECT_H     256
#define VNC_RX_CAP         65536
#define VNC_WRITE_TIMEOUT  5000 /* ms */
#define VNC_HS_TIMEOUT     60000 /* ms */

/* RFB 3.8 protocol constants */
#define RFB_SEC_INVALID    0
#define RFB_SEC_NONE       1
#define RFB_SEC_VNC_AUTH   2

#define RFB_C2S_SET_PF     0
#define RFB_C2S_SET_ENC    2
#define RFB_C2S_FB_REQ     3
#define RFB_C2S_KEY_EVT    4
#define RFB_C2S_PTR_EVT    5
#define RFB_C2S_CUT_TEXT   6

#define RFB_S2C_FB_UPDATE  0

#define RFB_ENC_RAW        0
#define RFB_ENC_COPYRECT   1
#define RFB_ENC_ZLIB       6
#define RFB_ENC_ZRLE       16
#define RFB_ENC_DESK_SIZE  (-223)

typedef struct {
    uint8_t  bpp;
    uint8_t  depth;
    uint8_t  big_endian;
    uint8_t  true_color;
    uint16_t red_max;
    uint16_t green_max;
    uint16_t blue_max;
    uint8_t  red_shift;
    uint8_t  green_shift;
    uint8_t  blue_shift;
    bool     is_native_xrgb32;
    uint8_t  cpixel_bytes;   /* RFC 6143 ZRLE CPIXEL byte length (1, 2, 3, or 4) */
    bool     cpixel_high24;  /* true when 3-byte CPIXEL uses bits 31..8 instead of 23..0 */
} rfb_pf_t;

typedef struct {
    uint16_t x, y, w, h;
} vnc_rect_t;

typedef struct {
    int        fd;
    int        rfb_minor;
    const char* password;
    rfb_pf_t   pf;
    bool       allow_zlib;
    bool       use_zlib;
    bool       use_zrle;
    bool       client_wants_zrle;
    bool       client_wants_zlib;
    bool       client_prefers_zrle;
    bool       supports_copyrect;
    bool       supports_desk_size;
    bool       z_ready;
    z_stream   zs;

    /* Display & capture state */
    desk_conn_t* desk;
    uint32_t   disp_w;
    uint32_t   disp_h;
    uint32_t   cap_w;
    uint32_t   cap_h;
    uint32_t   max_w;
    uint32_t   max_h;
    int32_t    cap_shm_id;
    const uint32_t* cap_shm_ptr;
    uint32_t*  prev_fb;
    bool       have_prev;

    /* Scratch buffers for encoding tiles/strips and coalescing one frame TX */
    uint8_t*   raw_buf;
    size_t     raw_cap;
    uint8_t*   z_buf;
    size_t     z_cap;
    uint8_t*   tx_buf;
    size_t     tx_cap;
    size_t     tx_len;

    /* FramebufferUpdateRequest state */
    bool       fb_req_pending;
    bool       fb_req_inc;
    uint16_t   req_x, req_y, req_w, req_h;
    uint32_t   last_frame_us;
    uint32_t   frame_interval_us;

    /* Periodic live telemetry */
    uint32_t   stat_t0_us;
    uint32_t   stat_frames;
    uint32_t   stat_copyrects;
    uint64_t   stat_bytes;
    uint64_t   stat_cap_us;
    uint64_t   stat_enc_us;
    uint64_t   stat_tx_us;

    /* Input state */
    int32_t    ptr_x;
    int32_t    ptr_y;
    uint8_t    ptr_buttons;
    uint32_t   key_mods;
    uint32_t   last_input_us;

    /* Stream RX buffer */
    uint8_t    rx[VNC_RX_CAP];
    size_t     rx_len;
} vnc_client_t;

/* ---- Big-endian helpers --------------------------------------------------- */

static inline uint16_t rd_be16(const uint8_t* p) {
    return (uint16_t)(((uint16_t)p[0] << 8) | (uint16_t)p[1]);
}

static inline uint32_t rd_be32(const uint8_t* p) {
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) |
           ((uint32_t)p[2] << 8)  | (uint32_t)p[3];
}

static inline void wr_be16(uint8_t* p, uint16_t v) {
    p[0] = (uint8_t)(v >> 8);
    p[1] = (uint8_t)(v & 0xFFu);
}

static inline void wr_be32(uint8_t* p, uint32_t v) {
    p[0] = (uint8_t)(v >> 24);
    p[1] = (uint8_t)((v >> 16) & 0xFFu);
    p[2] = (uint8_t)((v >> 8) & 0xFFu);
    p[3] = (uint8_t)(v & 0xFFu);
}

/* ---- Socket helpers ------------------------------------------------------- */

static void set_nonblock(int fd) {
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags >= 0)
        (void)fcntl(fd, F_SETFL, flags | O_NONBLOCK);
}

static int process_rx_messages(vnc_client_t* cl);

/* Non-blocking RX drain safe to invoke between TX chunks so incoming
 * RFB_C2S_PTR_EVT drag events are injected into deskd without stalling
 * behind multi-packet Wi-Fi frame transmission. Returns 0 on ok, -1 on EOF/err. */
static int drain_client_rx_nonblock(vnc_client_t* cl) {
    while (cl->rx_len < VNC_RX_CAP) {
        ssize_t n = read(cl->fd, cl->rx + cl->rx_len, VNC_RX_CAP - cl->rx_len);
        if (n == 0)
            return -1;
        if (n < 0) {
            if (errno == EINTR)
                continue;
            if (errno == EAGAIN || errno == EWOULDBLOCK)
                return 0;
            return -1;
        }
        cl->rx_len += (size_t)n;
        if (process_rx_messages(cl) != 0)
            return -1;
    }
    return 0;
}

/* Chunked non-blocking frame TX (16 KiB slices) that services POLLIN between
 * chunks and while waiting for POLLOUT, preventing large VNC frames from
 * starving pointer drag injection or overwhelming SDIO Wi-Fi TX queues. */
static int sock_write_all_rx(vnc_client_t* cl, const void* data, size_t len) {
    const uint8_t* p = (const uint8_t*)data;
    size_t sent = 0;
    const size_t chunk_max = 16384u;
    while (sent < len) {
        size_t want = len - sent;
        if (want > chunk_max)
            want = chunk_max;
        ssize_t n = write(cl->fd, p + sent, want);
        if (n > 0) {
            sent += (size_t)n;
            if (sent < len) {
                if (drain_client_rx_nonblock(cl) != 0)
                    return -1;
            }
            continue;
        }
        if (n < 0 && errno == EINTR)
            continue;
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
            struct pollfd pfd;
            pfd.fd = cl->fd;
            pfd.events = POLLOUT | POLLIN;
            pfd.revents = 0;
            int pr = poll(&pfd, 1, VNC_WRITE_TIMEOUT);
            if (pr <= 0)
                return -1;
            if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 &&
                    (pfd.revents & (POLLIN | POLLOUT)) == 0)
                return -1;
            if ((pfd.revents & POLLIN) != 0) {
                if (drain_client_rx_nonblock(cl) != 0)
                    return -1;
            }
            continue;
        }
        return -1;
    }
    return 0;
}

static int sock_write_all(int fd, const void* data, size_t len) {
    const uint8_t* p = (const uint8_t*)data;
    size_t sent = 0;
    while (sent < len) {
        ssize_t n = write(fd, p + sent, len - sent);
        if (n > 0) {
            sent += (size_t)n;
            continue;
        }
        if (n < 0 && errno == EINTR)
            continue;
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
            struct pollfd pfd;
            pfd.fd = fd;
            pfd.events = POLLOUT;
            pfd.revents = 0;
            int pr = poll(&pfd, 1, VNC_WRITE_TIMEOUT);
            if (pr <= 0 || (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0)
                return -1;
            continue;
        }
        return -1;
    }
    return 0;
}

static int sock_read_exact(int fd, void* dst, size_t len, int timeout_ms) {
    uint8_t* p = (uint8_t*)dst;
    size_t got = 0;
    while (got < len) {
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int pr = poll(&pfd, 1, timeout_ms);
        if (pr <= 0)
            return -1;
        if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 &&
                (pfd.revents & POLLIN) == 0)
            return -1;
        ssize_t n = read(fd, p + got, len - got);
        if (n > 0) {
            got += (size_t)n;
            continue;
        }
        if (n < 0 && errno == EINTR)
            continue;
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK))
            continue;
        return -1;
    }
    return 0;
}

static int open_listen_socket(int port) {
    while (1) {
        int fd = socket(AF_INET, SOCK_STREAM, 0);
        if (fd < 0) {
            usleep(200000);
            continue;
        }
        int opt = 1;
        (void)setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &opt, sizeof(opt));

        struct sockaddr_in addr;
        memset(&addr, 0, sizeof(addr));
        addr.sin_family = AF_INET;
        addr.sin_addr.s_un.s_addr = htonl(INADDR_ANY);
        addr.sin_port = htons((uint16_t)port);

        if (bind(fd, (struct sockaddr*)&addr, sizeof(addr)) == 0 &&
                listen(fd, 4) == 0) {
            return fd;
        }
        close(fd);
        usleep(200000);
    }
}

/* ---- Pixel format handling ------------------------------------------------ */

static void pf_update_fastpath(rfb_pf_t* pf) {
    pf->is_native_xrgb32 = (pf->bpp == 32 &&
                            pf->big_endian == 0 &&
                            pf->true_color != 0 &&
                            pf->red_max == 255 &&
                            pf->green_max == 255 &&
                            pf->blue_max == 255 &&
                            pf->red_shift == 16 &&
                            pf->green_shift == 8 &&
                            pf->blue_shift == 0);
    pf->cpixel_high24 = false;
    if (pf->true_color != 0 && pf->bpp == 32 && pf->depth <= 24) {
        uint32_t mask = ((uint32_t)pf->red_max << pf->red_shift) |
                        ((uint32_t)pf->green_max << pf->green_shift) |
                        ((uint32_t)pf->blue_max << pf->blue_shift);
        if ((mask & 0xFF000000u) == 0u) {
            pf->cpixel_bytes = 3;
            pf->cpixel_high24 = false;
        } else if ((mask & 0x000000FFu) == 0u) {
            pf->cpixel_bytes = 3;
            pf->cpixel_high24 = true;
        } else {
            pf->cpixel_bytes = 4;
        }
    } else {
        pf->cpixel_bytes = (uint8_t)(pf->bpp / 8u);
        if (pf->cpixel_bytes == 0) pf->cpixel_bytes = 4;
    }
}

static void pf_set_default(rfb_pf_t* pf) {
    memset(pf, 0, sizeof(*pf));
    pf->bpp = 32;
    pf->depth = 24;
    pf->big_endian = 0;
    pf->true_color = 1;
    pf->red_max = 255;
    pf->green_max = 255;
    pf->blue_max = 255;
    pf->red_shift = 16;
    pf->green_shift = 8;
    pf->blue_shift = 0;
    pf_update_fastpath(pf);
}

static void pf_encode_wire(const rfb_pf_t* pf, uint8_t out[16]) {
    memset(out, 0, 16);
    out[0] = pf->bpp;
    out[1] = pf->depth;
    out[2] = pf->big_endian;
    out[3] = pf->true_color;
    wr_be16(out + 4, pf->red_max);
    wr_be16(out + 6, pf->green_max);
    wr_be16(out + 8, pf->blue_max);
    out[10] = pf->red_shift;
    out[11] = pf->green_shift;
    out[12] = pf->blue_shift;
}

static void pf_decode_wire(rfb_pf_t* pf, const uint8_t in[16]) {
    pf->bpp = in[0];
    pf->depth = in[1];
    pf->big_endian = in[2];
    pf->true_color = in[3];
    pf->red_max = rd_be16(in + 4);
    pf->green_max = rd_be16(in + 6);
    pf->blue_max = rd_be16(in + 8);
    pf->red_shift = in[10];
    pf->green_shift = in[11];
    pf->blue_shift = in[12];
    if (pf->bpp != 8 && pf->bpp != 16 && pf->bpp != 32)
        pf_set_default(pf);
    else
        pf_update_fastpath(pf);
}

static size_t convert_rect_pixels(const vnc_client_t* cl,
        const uint32_t* fb, uint32_t stride_px,
        uint16_t rx, uint16_t ry, uint16_t rw, uint16_t rh,
        uint8_t* dst) {
    const rfb_pf_t* pf = &cl->pf;
    if (pf->is_native_xrgb32) {
        size_t row_bytes = (size_t)rw * 4u;
        for (uint16_t y = 0; y < rh; y++) {
            const uint32_t* src = fb + (size_t)(ry + y) * stride_px + rx;
            memcpy(dst + (size_t)y * row_bytes, src, row_bytes);
        }
        return (size_t)rh * row_bytes;
    }

    size_t bpp_bytes = (size_t)(pf->bpp / 8u);
    uint8_t* out = dst;
    uint32_t rmax = pf->red_max;
    uint32_t gmax = pf->green_max;
    uint32_t bmax = pf->blue_max;
    uint8_t rsh = pf->red_shift;
    uint8_t gsh = pf->green_shift;
    uint8_t bsh = pf->blue_shift;
    bool be = (pf->big_endian != 0);

    for (uint16_t y = 0; y < rh; y++) {
        const uint32_t* src = fb + (size_t)(ry + y) * stride_px + rx;
        for (uint16_t x = 0; x < rw; x++) {
            uint32_t px = src[x];
            uint32_t r = (px >> 16) & 0xFFu;
            uint32_t g = (px >> 8) & 0xFFu;
            uint32_t b = px & 0xFFu;
            uint32_t rv = (rmax == 255u) ? r : ((r * rmax + 127u) / 255u);
            uint32_t gv = (gmax == 255u) ? g : ((g * gmax + 127u) / 255u);
            uint32_t bv = (bmax == 255u) ? b : ((b * bmax + 127u) / 255u);
            uint32_t val = (rv << rsh) | (gv << gsh) | (bv << bsh);

            if (bpp_bytes == 4u) {
                if (be) {
                    out[0] = (uint8_t)(val >> 24);
                    out[1] = (uint8_t)(val >> 16);
                    out[2] = (uint8_t)(val >> 8);
                    out[3] = (uint8_t)val;
                } else {
                    out[0] = (uint8_t)val;
                    out[1] = (uint8_t)(val >> 8);
                    out[2] = (uint8_t)(val >> 16);
                    out[3] = (uint8_t)(val >> 24);
                }
                out += 4;
            } else if (bpp_bytes == 2u) {
                if (be) {
                    out[0] = (uint8_t)(val >> 8);
                    out[1] = (uint8_t)val;
                } else {
                    out[0] = (uint8_t)val;
                    out[1] = (uint8_t)(val >> 8);
                }
                out += 2;
            } else {
                *out++ = (uint8_t)val;
            }
        }
    }
    return (size_t)(out - dst);
}

/* ---- X11 KeySym -> DESK_KEY_* (USB HID Usage Page 0x07) ------------------- */

static uint32_t keysym_to_desk_key(uint32_t sym, uint8_t* out_ascii, uint32_t* out_mod_bit) {
    *out_ascii = 0;
    *out_mod_bit = 0;

    if (sym >= 'a' && sym <= 'z') {
        *out_ascii = (uint8_t)sym;
        return DESK_KEY_A + (sym - 'a');
    }
    if (sym >= 'A' && sym <= 'Z') {
        *out_ascii = (uint8_t)sym;
        return DESK_KEY_A + (sym - 'A');
    }
    if (sym >= '1' && sym <= '9') {
        *out_ascii = (uint8_t)sym;
        return DESK_KEY_1 + (sym - '1');
    }
    if (sym == '0') {
        *out_ascii = '0';
        return DESK_KEY_0;
    }

    /* Printable ASCII punctuation */
    if (sym >= 0x20u && sym <= 0x7Eu) {
        *out_ascii = (uint8_t)sym;
        switch (sym) {
        case ' ':  return DESK_KEY_SPACE;
        case '!':  return DESK_KEY_1;
        case '@':  return DESK_KEY_2;
        case '#':  return DESK_KEY_3;
        case '$':  return DESK_KEY_4;
        case '%':  return DESK_KEY_5;
        case '^':  return DESK_KEY_6;
        case '&':  return DESK_KEY_7;
        case '*':  return DESK_KEY_8;
        case '(':  return DESK_KEY_9;
        case ')':  return DESK_KEY_0;
        case '-': case '_':  return DESK_KEY_MINUS;
        case '=': case '+':  return DESK_KEY_EQUAL;
        case '[': case '{':  return DESK_KEY_LEFTBRACE;
        case ']': case '}':  return DESK_KEY_RIGHTBRACE;
        case '\\': case '|': return DESK_KEY_BACKSLASH;
        case ';': case ':':  return DESK_KEY_SEMICOLON;
        case '\'': case '"': return DESK_KEY_APOSTROPHE;
        case '`': case '~':  return DESK_KEY_GRAVE;
        case ',': case '<':  return DESK_KEY_COMMA;
        case '.': case '>':  return DESK_KEY_DOT;
        case '/': case '?':  return DESK_KEY_SLASH;
        default: return DESK_KEY_NONE;
        }
    }

    /* X11 special keysyms (0xFF00..0xFFFF) */
    switch (sym) {
    case 0xFF08u: return DESK_KEY_BACKSPACE;
    case 0xFF09u: return DESK_KEY_TAB;
    case 0xFF0Du: return DESK_KEY_ENTER;
    case 0xFF1Bu: return DESK_KEY_ESC;
    case 0xFF50u: return DESK_KEY_HOME;
    case 0xFF51u: return DESK_KEY_LEFT;
    case 0xFF52u: return DESK_KEY_UP;
    case 0xFF53u: return DESK_KEY_RIGHT;
    case 0xFF54u: return DESK_KEY_DOWN;
    case 0xFF55u: return DESK_KEY_PAGEUP;
    case 0xFF56u: return DESK_KEY_PAGEDOWN;
    case 0xFF57u: return DESK_KEY_END;
    case 0xFF63u: return DESK_KEY_INSERT;
    case 0xFFFFu: return DESK_KEY_DELETE;

    case 0xFFBEu: return DESK_KEY_F1;
    case 0xFFBFu: return DESK_KEY_F2;
    case 0xFFC0u: return DESK_KEY_F3;
    case 0xFFC1u: return DESK_KEY_F4;
    case 0xFFC2u: return DESK_KEY_F5;
    case 0xFFC3u: return DESK_KEY_F6;
    case 0xFFC4u: return DESK_KEY_F7;
    case 0xFFC5u: return DESK_KEY_F8;
    case 0xFFC6u: return DESK_KEY_F9;
    case 0xFFC7u: return DESK_KEY_F10;
    case 0xFFC8u: return DESK_KEY_F11;
    case 0xFFC9u: return DESK_KEY_F12;

    case 0xFF8Du: return DESK_KEY_KP_ENTER;
    case 0xFFAAu: *out_ascii = '*'; return DESK_KEY_KP_STAR;
    case 0xFFABu: *out_ascii = '+'; return DESK_KEY_KP_PLUS;
    case 0xFFADu: *out_ascii = '-'; return DESK_KEY_KP_MINUS;
    case 0xFFAEu: *out_ascii = '.'; return DESK_KEY_KP_DOT;
    case 0xFFAFu: *out_ascii = '/'; return DESK_KEY_KP_SLASH;
    case 0xFFB0u: *out_ascii = '0'; return DESK_KEY_KP_0;
    case 0xFFB1u: *out_ascii = '1'; return DESK_KEY_KP_1;
    case 0xFFB2u: *out_ascii = '2'; return DESK_KEY_KP_2;
    case 0xFFB3u: *out_ascii = '3'; return DESK_KEY_KP_3;
    case 0xFFB4u: *out_ascii = '4'; return DESK_KEY_KP_4;
    case 0xFFB5u: *out_ascii = '5'; return DESK_KEY_KP_5;
    case 0xFFB6u: *out_ascii = '6'; return DESK_KEY_KP_6;
    case 0xFFB7u: *out_ascii = '7'; return DESK_KEY_KP_7;
    case 0xFFB8u: *out_ascii = '8'; return DESK_KEY_KP_8;
    case 0xFFB9u: *out_ascii = '9'; return DESK_KEY_KP_9;

    case 0xFFE1u: *out_mod_bit = DESK_MOD_SHIFT; return DESK_KEY_LEFTSHIFT;
    case 0xFFE2u: *out_mod_bit = DESK_MOD_SHIFT; return DESK_KEY_RIGHTSHIFT;
    case 0xFFE3u: *out_mod_bit = DESK_MOD_CTRL;  return DESK_KEY_LEFTCTRL;
    case 0xFFE4u: *out_mod_bit = DESK_MOD_CTRL;  return DESK_KEY_RIGHTCTRL;
    case 0xFFE5u: *out_mod_bit = DESK_MOD_CAPS;  return DESK_KEY_CAPSLOCK;
    case 0xFFE7u: *out_mod_bit = DESK_MOD_META;  return DESK_KEY_LEFTMETA;
    case 0xFFE8u: *out_mod_bit = DESK_MOD_META;  return DESK_KEY_RIGHTMETA;
    case 0xFFE9u: *out_mod_bit = DESK_MOD_ALT;   return DESK_KEY_LEFTALT;
    case 0xFFEAu: *out_mod_bit = DESK_MOD_ALT;   return DESK_KEY_RIGHTALT;
    case 0xFFEB:  *out_mod_bit = DESK_MOD_META;  return DESK_KEY_LEFTMETA;
    case 0xFFEC:  *out_mod_bit = DESK_MOD_META;  return DESK_KEY_RIGHTMETA;
    default: return DESK_KEY_NONE;
    }
}

/* ---- Capture & frame encoding --------------------------------------------- */

static void client_release_capture(vnc_client_t* cl) {
    if (cl->cap_shm_ptr != NULL) {
        shmdt((void*)cl->cap_shm_ptr);
        cl->cap_shm_ptr = NULL;
    }
    cl->cap_shm_id = -1;
}

static bool client_capture(vnc_client_t* cl, desk_rep_capture_frame_t* out_rep) {
    if (cl->desk == NULL)
        return false;
    uint32_t cap_flags = DESK_CAPTURE_INCLUDE_CURSOR;
    if (cl->supports_copyrect)
        cap_flags |= DESK_CAPTURE_WITH_COPYRECT;
    int32_t rc = desk_capture_frame(cl->desk, 0, 0, cap_flags,
            cl->max_w, cl->max_h, out_rep);
    if (rc != DESK_OK || out_rep->shm_id <= 0 || out_rep->width == 0 || out_rep->height == 0)
        return false;

    if (out_rep->shm_id != cl->cap_shm_id || cl->cap_shm_ptr == NULL) {
        client_release_capture(cl);
        const uint32_t* p = (const uint32_t*)shmat(out_rep->shm_id, 0, 0);
        if (p == NULL || p == (const uint32_t*)-1)
            return false;
        cl->cap_shm_id = out_rep->shm_id;
        cl->cap_shm_ptr = p;
    }
    return true;
}

static bool ensure_scratch(vnc_client_t* cl, size_t raw_need) {
    if (raw_need > cl->raw_cap) {
        uint8_t* nb = (uint8_t*)realloc(cl->raw_buf, raw_need);
        if (nb == NULL)
            return false;
        cl->raw_buf = nb;
        cl->raw_cap = raw_need;
    }
    if (cl->use_zrle || cl->use_zlib) {
        size_t z_need = compressBound((uLong)raw_need) + 64u;
        if (z_need > cl->z_cap) {
            uint8_t* zb = (uint8_t*)realloc(cl->z_buf, z_need);
            if (zb == NULL)
                return false;
            cl->z_buf = zb;
            cl->z_cap = z_need;
        }
    }
    return true;
}

static bool tx_reserve(vnc_client_t* cl, size_t extra) {
    size_t need = cl->tx_len + extra;
    if (need <= cl->tx_cap)
        return true;
    size_t cap = cl->tx_cap ? cl->tx_cap : 65536u;
    while (cap < need)
        cap *= 2u;
    uint8_t* nb = (uint8_t*)realloc(cl->tx_buf, cap);
    if (nb == NULL)
        return false;
    cl->tx_buf = nb;
    cl->tx_cap = cap;
    return true;
}

static bool tx_append(vnc_client_t* cl, const void* data, size_t len) {
    if (len == 0)
        return true;
    if (!tx_reserve(cl, len))
        return false;
    memcpy(cl->tx_buf + cl->tx_len, data, len);
    cl->tx_len += len;
    return true;
}

/* ---- RFC 6143 ZRLE (encoding 16) encoder ---------------------------------- */

static inline uint32_t pf_pack_pixel(const rfb_pf_t* pf, uint32_t px) {
    if (pf->is_native_xrgb32)
        return px & 0x00FFFFFFu;
    uint32_t r = (px >> 16) & 0xFFu;
    uint32_t g = (px >> 8) & 0xFFu;
    uint32_t b = px & 0xFFu;
    uint32_t rv = (pf->red_max == 255u)   ? r : ((r * pf->red_max   + 127u) / 255u);
    uint32_t gv = (pf->green_max == 255u) ? g : ((g * pf->green_max + 127u) / 255u);
    uint32_t bv = (pf->blue_max == 255u)  ? b : ((b * pf->blue_max  + 127u) / 255u);
    return (rv << pf->red_shift) | (gv << pf->green_shift) | (bv << pf->blue_shift);
}

static inline uint8_t* zrle_put_cpixel(uint8_t* out, const rfb_pf_t* pf, uint32_t val) {
    if (pf->cpixel_bytes == 3u) {
        if (!pf->cpixel_high24) {
            if (!pf->big_endian) {
                out[0] = (uint8_t)val;
                out[1] = (uint8_t)(val >> 8);
                out[2] = (uint8_t)(val >> 16);
            } else {
                out[0] = (uint8_t)(val >> 16);
                out[1] = (uint8_t)(val >> 8);
                out[2] = (uint8_t)val;
            }
        } else {
            if (!pf->big_endian) {
                out[0] = (uint8_t)(val >> 8);
                out[1] = (uint8_t)(val >> 16);
                out[2] = (uint8_t)(val >> 24);
            } else {
                out[0] = (uint8_t)(val >> 24);
                out[1] = (uint8_t)(val >> 16);
                out[2] = (uint8_t)(val >> 8);
            }
        }
        return out + 3;
    }
    if (pf->cpixel_bytes == 4u) {
        if (!pf->big_endian) {
            out[0] = (uint8_t)val;
            out[1] = (uint8_t)(val >> 8);
            out[2] = (uint8_t)(val >> 16);
            out[3] = (uint8_t)(val >> 24);
        } else {
            out[0] = (uint8_t)(val >> 24);
            out[1] = (uint8_t)(val >> 16);
            out[2] = (uint8_t)(val >> 8);
            out[3] = (uint8_t)val;
        }
        return out + 4;
    }
    if (pf->cpixel_bytes == 2u) {
        if (!pf->big_endian) {
            out[0] = (uint8_t)val;
            out[1] = (uint8_t)(val >> 8);
        } else {
            out[0] = (uint8_t)(val >> 8);
            out[1] = (uint8_t)val;
        }
        return out + 2;
    }
    out[0] = (uint8_t)val;
    return out + 1;
}

static size_t zrle_encode_rect(const vnc_client_t* cl,
        const uint32_t* fb, uint32_t stride_px,
        uint16_t rx, uint16_t ry, uint16_t rw, uint16_t rh,
        uint8_t* dst) {
    const rfb_pf_t* pf = &cl->pf;
    const uint32_t cpb = pf->cpixel_bytes;
    uint8_t* out = dst;
    uint32_t tile_px[64 * 64];

    for (uint16_t ty = 0; ty < rh; ty = (uint16_t)(ty + 64u)) {
        uint16_t th = (uint16_t)(rh - ty);
        if (th > 64u) th = 64u;
        for (uint16_t tx = 0; tx < rw; tx = (uint16_t)(tx + 64u)) {
            uint16_t tw = (uint16_t)(rw - tx);
            if (tw > 64u) tw = 64u;
            const uint32_t npix = (uint32_t)tw * (uint32_t)th;

            /* Pack tile pixels and count up to 17 distinct colors */
            uint32_t pal[16];
            uint32_t ncolors = 0;
            bool too_many = false;
            uint32_t idx = 0;

            if (pf->is_native_xrgb32) {
                for (uint16_t y = 0; y < th; y++) {
                    const uint32_t* src = fb + (size_t)(ry + ty + y) * stride_px + (rx + tx);
                    for (uint16_t x = 0; x < tw; x++) {
                        uint32_t c = src[x] & 0x00FFFFFFu;
                        tile_px[idx++] = c;
                        if (!too_many) {
                            uint32_t k = 0;
                            for (; k < ncolors; k++) {
                                if (pal[k] == c) break;
                            }
                            if (k == ncolors) {
                                if (ncolors < 16u) pal[ncolors++] = c;
                                else too_many = true;
                            }
                        }
                    }
                }
            } else {
                for (uint16_t y = 0; y < th; y++) {
                    const uint32_t* src = fb + (size_t)(ry + ty + y) * stride_px + (rx + tx);
                    for (uint16_t x = 0; x < tw; x++) {
                        uint32_t c = pf_pack_pixel(pf, src[x]);
                        tile_px[idx++] = c;
                        if (!too_many) {
                            uint32_t k = 0;
                            for (; k < ncolors; k++) {
                                if (pal[k] == c) break;
                            }
                            if (k == ncolors) {
                                if (ncolors < 16u) pal[ncolors++] = c;
                                else too_many = true;
                            }
                        }
                    }
                }
            }

            /* 1. Solid tile (subencoding = 1): 1 + cpb bytes total! */
            if (!too_many && ncolors == 1u) {
                *out++ = 1u;
                out = zrle_put_cpixel(out, pf, pal[0]);
                continue;
            }

            /* 2. Packed palette (subencoding = 2..16): 1/2/4 bpp row-aligned */
            if (!too_many && ncolors >= 2u && ncolors <= 16u) {
                *out++ = (uint8_t)ncolors;
                for (uint32_t k = 0; k < ncolors; k++)
                    out = zrle_put_cpixel(out, pf, pal[k]);

                if (ncolors == 2u) {
                    for (uint16_t y = 0; y < th; y++) {
                        const uint32_t* row = tile_px + (size_t)y * tw;
                        uint8_t b = 0;
                        int bit = 7;
                        for (uint16_t x = 0; x < tw; x++) {
                            if (row[x] == pal[1]) b |= (uint8_t)(1u << bit);
                            if (--bit < 0) { *out++ = b; b = 0; bit = 7; }
                        }
                        if (bit != 7) *out++ = b;
                    }
                } else if (ncolors <= 4u) {
                    for (uint16_t y = 0; y < th; y++) {
                        const uint32_t* row = tile_px + (size_t)y * tw;
                        uint8_t b = 0;
                        int shift = 6;
                        for (uint16_t x = 0; x < tw; x++) {
                            uint32_t c = row[x];
                            uint8_t pi = (c == pal[0]) ? 0u : (c == pal[1]) ? 1u : (c == pal[2]) ? 2u : 3u;
                            b |= (uint8_t)(pi << shift);
                            shift -= 2;
                            if (shift < 0) { *out++ = b; b = 0; shift = 6; }
                        }
                        if (shift != 6) *out++ = b;
                    }
                } else {
                    for (uint16_t y = 0; y < th; y++) {
                        const uint32_t* row = tile_px + (size_t)y * tw;
                        uint8_t b = 0;
                        bool hi = true;
                        for (uint16_t x = 0; x < tw; x++) {
                            uint32_t c = row[x];
                            uint8_t pi = 0;
                            for (uint32_t k = 0; k < ncolors; k++) {
                                if (pal[k] == c) { pi = (uint8_t)k; break; }
                            }
                            if (hi) { b = (uint8_t)(pi << 4); hi = false; }
                            else    { *out++ = (uint8_t)(b | pi); hi = true; }
                        }
                        if (!hi) *out++ = b;
                    }
                }
                continue;
            }

            /* 3. Estimate Plain RLE (subencoding = 128) vs Raw (subencoding = 0) */
            size_t raw_bytes = 1u + (size_t)npix * cpb;
            size_t rle_bytes = 1u;
            for (uint32_t i = 0; i < npix; ) {
                uint32_t c = tile_px[i];
                uint32_t run = 1u;
                while (i + run < npix && tile_px[i + run] == c)
                    run++;
                rle_bytes += cpb + ((run - 1u) / 255u) + 1u;
                if (rle_bytes >= raw_bytes)
                    break;
                i += run;
            }

            if (rle_bytes < raw_bytes) {
                *out++ = 128u;
                for (uint32_t i = 0; i < npix; ) {
                    uint32_t c = tile_px[i];
                    uint32_t run = 1u;
                    while (i + run < npix && tile_px[i + run] == c)
                        run++;
                    out = zrle_put_cpixel(out, pf, c);
                    uint32_t rem = run - 1u;
                    while (rem >= 255u) {
                        *out++ = 255u;
                        rem -= 255u;
                    }
                    *out++ = (uint8_t)rem;
                    i += run;
                }
            } else {
                *out++ = 0u;
                if (pf->is_native_xrgb32 && pf->cpixel_bytes == 3u) {
                    for (uint32_t i = 0; i < npix; i++) {
                        uint32_t v = tile_px[i];
                        out[0] = (uint8_t)v;
                        out[1] = (uint8_t)(v >> 8);
                        out[2] = (uint8_t)(v >> 16);
                        out += 3;
                    }
                } else if (pf->is_native_xrgb32 && pf->cpixel_bytes == 4u) {
                    memcpy(out, tile_px, (size_t)npix * 4u);
                    out += (size_t)npix * 4u;
                } else {
                    for (uint32_t i = 0; i < npix; i++)
                        out = zrle_put_cpixel(out, pf, tile_px[i]);
                }
            }
        }
    }
    return (size_t)(out - dst);
}

static bool tile_differs(const uint32_t* cur, const uint32_t* prev,
        uint32_t stride_px, uint16_t x, uint16_t y, uint16_t w, uint16_t h) {
    uint16_t pairs = w >> 1;
    bool odd = (w & 1u) != 0;
    for (uint16_t row = 0; row < h; row++) {
        size_t off = (size_t)(y + row) * stride_px + x;
        const uint64_t* a64 = (const uint64_t*)(cur + off);
        const uint64_t* b64 = (const uint64_t*)(prev + off);
        for (uint16_t p = 0; p < pairs; p++) {
            if (a64[p] != b64[p])
                return true;
        }
        if (odd && cur[off + w - 1u] != prev[off + w - 1u])
            return true;
    }
    return false;
}

static void copy_rect_to_prev(uint32_t* prev, const uint32_t* cur,
        uint32_t stride_px, uint16_t x, uint16_t y, uint16_t w, uint16_t h) {
    size_t row_bytes = (size_t)w * 4u;
    for (uint16_t row = 0; row < h; row++) {
        size_t off = (size_t)(y + row) * stride_px + x;
        memcpy(prev + off, cur + off, row_bytes);
    }
}

/* Overlap-safe in-place CopyRect on prev_fb matching RFB CopyRect semantics. */
static void copy_rect_in_place(uint32_t* buf, uint32_t stride_px,
        uint16_t src_x, uint16_t src_y, uint16_t dst_x, uint16_t dst_y,
        uint16_t w, uint16_t h) {
    size_t row_bytes = (size_t)w * 4u;
    if (dst_y > src_y) {
        for (int32_t row = (int32_t)h - 1; row >= 0; row--) {
            memmove(buf + (size_t)(dst_y + row) * stride_px + dst_x,
                    buf + (size_t)(src_y + row) * stride_px + src_x,
                    row_bytes);
        }
    } else {
        for (uint16_t row = 0; row < h; row++) {
            memmove(buf + (size_t)(dst_y + row) * stride_px + dst_x,
                    buf + (size_t)(src_y + row) * stride_px + src_x,
                    row_bytes);
        }
    }
}

/* Fast 24-sample verification (~2 us) confirming that cur[dst] matches
 * prev[src] before committing a CopyRect so rapidly-changing content (e.g.
 * fullscreen animation inside a moved window) never pays a useless CopyRect. */
static bool verify_copyrect_match(const uint32_t* cur, const uint32_t* prev,
        uint32_t stride_px, int32_t ptr_y,
        uint16_t src_x, uint16_t src_y, uint16_t dst_x, uint16_t dst_y,
        uint16_t w, uint16_t h) {
    uint32_t samples = 0, matches = 0;
    for (uint32_t ri = 1; ri <= 3; ri++) {
        uint16_t ry = (uint16_t)(((uint32_t)h * ri) / 4u);
        int32_t abs_dy = (int32_t)dst_y + (int32_t)ry;
        if (h > 120u && abs_dy >= ptr_y - 36 && abs_dy <= ptr_y + 44)
            continue;
        size_t doff = (size_t)(dst_y + ry) * stride_px + dst_x;
        size_t soff = (size_t)(src_y + ry) * stride_px + src_x;
        for (uint32_t ci = 1; ci <= 8; ci++) {
            uint16_t rx = (uint16_t)(((uint32_t)w * ci) / 9u);
            samples++;
            if (cur[doff + rx] == prev[soff + rx])
                matches++;
        }
    }
    return samples > 0 && matches * 2u >= samples;
}

static bool row_differs(const uint32_t* cur, const uint32_t* prev,
        uint32_t stride_px, uint16_t x, uint16_t y, uint16_t w) {
    size_t off = (size_t)y * stride_px + x;
    const uint32_t* a = cur + off;
    const uint32_t* b = prev + off;
    uint16_t pairs = w >> 1;
    for (uint16_t p = 0; p < pairs; p++) {
        if (((const uint64_t*)a)[p] != ((const uint64_t*)b)[p])
            return true;
    }
    return ((w & 1u) != 0) && (a[w - 1u] != b[w - 1u]);
}

/* Tighten a 32x32-tile dirty rect to the exact differing pixel bounding box so
 * narrow 6-12px exposed drag trails don't pay for full 32px-wide Zlib strips. */
static bool trim_dirty_rect(const uint32_t* cur, const uint32_t* prev,
        uint32_t stride_px, vnc_rect_t* r) {
    uint16_t x0 = r->x, y0 = r->y;
    uint16_t x1 = (uint16_t)(x0 + r->w);
    uint16_t y1 = (uint16_t)(y0 + r->h);

    while (y0 < y1 && !row_differs(cur, prev, stride_px, x0, y0, (uint16_t)(x1 - x0)))
        y0++;
    if (y0 >= y1)
        return false;
    while (y1 > y0 && !row_differs(cur, prev, stride_px, x0, (uint16_t)(y1 - 1u), (uint16_t)(x1 - x0)))
        y1--;

    uint16_t min_x = x1, max_x = x0;
    for (uint16_t y = y0; y < y1; y++) {
        size_t off = (size_t)y * stride_px;
        const uint32_t* a = cur + off;
        const uint32_t* b = prev + off;
        uint16_t lx = x0;
        while (lx < min_x && a[lx] == b[lx])
            lx++;
        if (lx < min_x)
            min_x = lx;
        uint16_t rx = x1;
        while (rx > max_x && a[rx - 1u] == b[rx - 1u])
            rx--;
        if (rx > max_x)
            max_x = rx;
        if (min_x == x0 && max_x == x1)
            break;
    }
    if (min_x >= max_x)
        return false;
    r->x = min_x;
    r->y = y0;
    r->w = (uint16_t)(max_x - min_x);
    r->h = (uint16_t)(y1 - y0);
    return true;
}

static int send_fb_update(vnc_client_t* cl) {
    uint32_t frame_start_us = desk_time_us();

    desk_rep_capture_frame_t rep;
    if (!client_capture(cl, &rep))
        return 0; /* transient; retry next tick */
    uint32_t after_cap_us = desk_time_us();

    uint32_t w = rep.width;
    uint32_t h = rep.height;
    uint32_t stride_px = rep.stride / 4u;
    const uint32_t* cur = cl->cap_shm_ptr;

    /* Zero-cost skip when deskd reports no composite frame since last capture */
    if (cl->fb_req_inc && cl->have_prev && w == cl->cap_w && h == cl->cap_h &&
            (rep.flags & DESK_CAPTURE_REP_UNCHANGED) != 0) {
        return 0;
    }

    /* Handle live display resolution change cleanly */
    if (w != cl->cap_w || h != cl->cap_h) {
        size_t new_pixels = (size_t)stride_px * (size_t)h;
        uint32_t* new_prev = (uint32_t*)calloc(new_pixels, sizeof(uint32_t));
        if (new_prev == NULL)
            return -1;
        free(cl->prev_fb);
        cl->prev_fb = new_prev;
        cl->cap_w = w;
        cl->cap_h = h;
        cl->have_prev = false;
        desk_display_t disp;
        if (desk_get_display(cl->desk, 0, &disp) == DESK_OK && disp.width > 0 && disp.height > 0) {
            cl->disp_w = disp.width;
            cl->disp_h = disp.height;
        } else {
            cl->disp_w = w;
            cl->disp_h = h;
        }
        if (cl->supports_desk_size) {
            uint8_t msg[16];
            msg[0] = RFB_S2C_FB_UPDATE;
            msg[1] = 0;
            wr_be16(msg + 2, 1);
            wr_be16(msg + 4, 0);
            wr_be16(msg + 6, 0);
            wr_be16(msg + 8, (uint16_t)w);
            wr_be16(msg + 10, (uint16_t)h);
            wr_be32(msg + 12, (uint32_t)(int32_t)RFB_ENC_DESK_SIZE);
            if (sock_write_all(cl->fd, msg, sizeof(msg)) != 0)
                return -1;
            cl->fb_req_pending = false;
            cl->last_frame_us = frame_start_us;
            slog("deskvncd: sent DesktopSize resize %ux%u\n", w, h);
            return 1;
        }
        /* Client does not support DesktopSize; disconnect so it reconnects at new geometry */
        slog("deskvncd: geometry changed to %ux%u, reconnecting client\n", w, h);
        return -1;
    }

    /* Clamp requested area */
    uint16_t rx0 = cl->req_x;
    uint16_t ry0 = cl->req_y;
    uint16_t rx1 = (uint16_t)(rx0 + cl->req_w);
    uint16_t ry1 = (uint16_t)(ry0 + cl->req_h);
    if (rx0 >= w || ry0 >= h || cl->req_w == 0 || cl->req_h == 0) {
        rx0 = 0; ry0 = 0;
        rx1 = (uint16_t)w; ry1 = (uint16_t)h;
    } else {
        if (rx1 > w) rx1 = (uint16_t)w;
        if (ry1 > h) ry1 = (uint16_t)h;
    }

    bool full = (!cl->fb_req_inc || !cl->have_prev);

    /* Optional RFB CopyRect (encoding 1): when deskd reports a translated
     * window rect, shift prev_fb in place first so tile_differs() skips the
     * entire moved window interior and only Zlib-encodes the narrow exposed
     * wallpaper trail, shadow fringe, and cursor/overlap pixels. */
    bool have_copyrect = false;
    uint16_t cr_sx = 0, cr_sy = 0, cr_dx = 0, cr_dy = 0, cr_w = 0, cr_h = 0;
    if (!full && cl->supports_copyrect &&
            (rep.flags & DESK_CAPTURE_REP_HAS_COPYRECT) != 0) {
        desk_capture_copyrect_t cr;
        memcpy(&cr, (const uint8_t*)cur + (size_t)rep.stride * (size_t)h, sizeof(cr));
        if (cr.magic == DESK_CAPTURE_COPYRECT_MAGIC && cr.w >= 32u && cr.h >= 32u &&
                (uint32_t)cr.src_x + cr.w <= w && (uint32_t)cr.src_y + cr.h <= h &&
                (uint32_t)cr.dst_x + cr.w <= w && (uint32_t)cr.dst_y + cr.h <= h &&
                (cr.src_x != cr.dst_x || cr.src_y != cr.dst_y)) {
            int32_t dl = 0, dt = 0, dr = 0, db = 0;
            if (cr.dst_x < rx0) dl = (int32_t)rx0 - (int32_t)cr.dst_x;
            if (cr.dst_y < ry0) dt = (int32_t)ry0 - (int32_t)cr.dst_y;
            if ((int32_t)cr.dst_x + (int32_t)cr.w > (int32_t)rx1)
                dr = ((int32_t)cr.dst_x + (int32_t)cr.w) - (int32_t)rx1;
            if ((int32_t)cr.dst_y + (int32_t)cr.h > (int32_t)ry1)
                db = ((int32_t)cr.dst_y + (int32_t)cr.h) - (int32_t)ry1;
            int32_t cw = (int32_t)cr.w - dl - dr;
            int32_t ch = (int32_t)cr.h - dt - db;
            if (cw >= 32 && ch >= 32) {
                uint16_t sx = (uint16_t)(cr.src_x + dl);
                uint16_t sy = (uint16_t)(cr.src_y + dt);
                uint16_t dx = (uint16_t)(cr.dst_x + dl);
                uint16_t dy = (uint16_t)(cr.dst_y + dt);
                if (verify_copyrect_match(cur, cl->prev_fb, stride_px, cl->ptr_y,
                        sx, sy, dx, dy, (uint16_t)cw, (uint16_t)ch)) {
                    copy_rect_in_place(cl->prev_fb, stride_px,
                            sx, sy, dx, dy, (uint16_t)cw, (uint16_t)ch);
                    have_copyrect = true;
                    cr_sx = sx; cr_sy = sy;
                    cr_dx = dx; cr_dy = dy;
                    cr_w = (uint16_t)cw; cr_h = (uint16_t)ch;
                }
            }
        }
    }

    /* Collect dirty rectangles in 32px horizontal tile-rows, merging adjacent
     * dirty tiles horizontally AND merging contiguous identical (x, w) spans
     * vertically up to VNC_MAX_RECT_H for fewer Z_SYNC_FLUSH calls and stronger
     * cross-scanline LZ77 compression. */
    vnc_rect_t rects[512];
    uint16_t nrects = 0;

    if (full) {
        if (cl->use_zrle && cl->z_ready) {
            /* Single ZRLE rect splits internally into 64x64 tiles with 1 deflate flush */
            rects[0].x = rx0;
            rects[0].y = ry0;
            rects[0].w = (uint16_t)(rx1 - rx0);
            rects[0].h = (uint16_t)(ry1 - ry0);
            nrects = 1;
        } else {
            /* Split full frame into <=VNC_MAX_RECT_H bands (2 rects on 800x480) */
            for (uint16_t y = ry0; y < ry1 && nrects < 512; y = (uint16_t)(y + VNC_MAX_RECT_H)) {
                uint16_t th = (uint16_t)(ry1 - y);
                if (th > VNC_MAX_RECT_H) th = VNC_MAX_RECT_H;
                rects[nrects].x = rx0;
                rects[nrects].y = y;
                rects[nrects].w = (uint16_t)(rx1 - rx0);
                rects[nrects].h = th;
                nrects++;
            }
        }
    } else {
        /* When deskd reports the exact 64px dirty-tile bounding box since our
         * previous capture, restrict scanning strictly to that sub-region. */
        uint16_t sy0 = ry0, sy1 = ry1, sx0 = rx0, sx1 = rx1;
        if (rx0 == 0 && ry0 == 0 && rx1 == w && ry1 == h &&
                (rep.flags & DESK_CAPTURE_REP_HAS_DIRTY_TILES) != 0) {
            uint16_t dx0 = (uint16_t)(DESK_CAPTURE_DIRTY_TX0(rep.flags) << 6);
            uint16_t dy0 = (uint16_t)(DESK_CAPTURE_DIRTY_TY0(rep.flags) << 6);
            uint16_t dx1 = (uint16_t)(DESK_CAPTURE_DIRTY_TX1(rep.flags) << 6);
            uint16_t dy1 = (uint16_t)(DESK_CAPTURE_DIRTY_TY1(rep.flags) << 6);
            if (have_copyrect) {
                if (cr_dx < dx0) dx0 = cr_dx;
                if (cr_dy < dy0) dy0 = cr_dy;
                if ((uint16_t)(cr_dx + cr_w) > dx1) dx1 = (uint16_t)(cr_dx + cr_w);
                if ((uint16_t)(cr_dy + cr_h) > dy1) dy1 = (uint16_t)(cr_dy + cr_h);
            }
            if (dx0 > sx0) sx0 = dx0;
            if (dy0 > sy0) sy0 = dy0;
            if (dx1 < sx1) sx1 = dx1;
            if (dy1 < sy1) sy1 = dy1;
        }
        for (uint16_t y = sy0; y < sy1; y = (uint16_t)(y + VNC_TILE_SIZE)) {
            uint16_t th = (uint16_t)(sy1 - y);
            if (th > VNC_TILE_SIZE) th = VNC_TILE_SIZE;

            bool in_run = false;
            uint16_t run_x = 0, run_w = 0;

            for (uint16_t x = sx0; x < sx1; x = (uint16_t)(x + VNC_TILE_SIZE)) {
                uint16_t tw = (uint16_t)(sx1 - x);
                if (tw > VNC_TILE_SIZE) tw = VNC_TILE_SIZE;

                bool dirty = tile_differs(cur, cl->prev_fb, stride_px, x, y, tw, th);
                if (dirty) {
                    if (!in_run) {
                        in_run = true;
                        run_x = x;
                        run_w = tw;
                    } else {
                        run_w = (uint16_t)(run_w + tw);
                    }
                } else if (in_run) {
                    bool merged = false;
                    for (uint16_t k = 0; k < nrects; k++) {
                        if (rects[k].x == run_x && rects[k].w == run_w &&
                                (uint32_t)rects[k].y + rects[k].h == y &&
                                (uint32_t)rects[k].h + th <= VNC_MAX_RECT_H) {
                            rects[k].h = (uint16_t)(rects[k].h + th);
                            merged = true;
                            break;
                        }
                    }
                    if (!merged && nrects < 512) {
                        rects[nrects].x = run_x;
                        rects[nrects].y = y;
                        rects[nrects].w = run_w;
                        rects[nrects].h = th;
                        nrects++;
                    }
                    in_run = false;
                }
            }
            if (in_run) {
                bool merged = false;
                for (uint16_t k = 0; k < nrects; k++) {
                    if (rects[k].x == run_x && rects[k].w == run_w &&
                            (uint32_t)rects[k].y + rects[k].h == y &&
                            (uint32_t)rects[k].h + th <= VNC_MAX_RECT_H) {
                        rects[k].h = (uint16_t)(rects[k].h + th);
                        merged = true;
                        break;
                    }
                }
                if (!merged && nrects < 512) {
                    rects[nrects].x = run_x;
                    rects[nrects].y = y;
                    rects[nrects].w = run_w;
                    rects[nrects].h = th;
                    nrects++;
                }
            }
        }
        /* Tighten each dirty rect to its exact differing pixels. */
        uint16_t kept = 0;
        for (uint16_t i = 0; i < nrects; i++) {
            if (trim_dirty_rect(cur, cl->prev_fb, stride_px, &rects[i]))
                rects[kept++] = rects[i];
        }
        nrects = kept;
    }

    uint16_t total_rects = (uint16_t)(nrects + (have_copyrect ? 1u : 0u));
    if (total_rects == 0)
        return 0;

    /* Assemble entire FramebufferUpdate into one coalesced tx_buf so the whole
     * frame ships cleanly with zero fragmentation. */
    cl->tx_len = 0;
    uint8_t fbu_hdr[4];
    fbu_hdr[0] = RFB_S2C_FB_UPDATE;
    fbu_hdr[1] = 0;
    wr_be16(fbu_hdr + 2, total_rects);
    if (!tx_append(cl, fbu_hdr, sizeof(fbu_hdr)))
        return -1;

    if (have_copyrect) {
        uint8_t cr_msg[16];
        wr_be16(cr_msg + 0, cr_dx);
        wr_be16(cr_msg + 2, cr_dy);
        wr_be16(cr_msg + 4, cr_w);
        wr_be16(cr_msg + 6, cr_h);
        wr_be32(cr_msg + 8, RFB_ENC_COPYRECT);
        wr_be16(cr_msg + 12, cr_sx);
        wr_be16(cr_msg + 14, cr_sy);
        if (!tx_append(cl, cr_msg, sizeof(cr_msg)))
            return -1;
        cl->stat_copyrects++;
    }

    uint32_t enc = RFB_ENC_RAW;
    if (cl->use_zrle && cl->z_ready)
        enc = RFB_ENC_ZRLE;
    else if (cl->use_zlib && cl->z_ready)
        enc = RFB_ENC_ZLIB;

    size_t bpp_bytes = (size_t)(cl->pf.bpp / 8u);

    for (uint16_t i = 0; i < nrects; i++) {
        uint16_t x = rects[i].x;
        uint16_t y = rects[i].y;
        uint16_t rw = rects[i].w;
        uint16_t rh = rects[i].h;

        const uint8_t* raw_ptr = NULL;
        size_t raw_len = 0;
        if (enc != RFB_ENC_ZRLE && cl->pf.is_native_xrgb32 && x == 0 && rw == stride_px) {
            /* Zero-copy straight from capture SHM into zlib/TX when full-stride native XRGB32 */
            raw_len = (size_t)rw * (size_t)rh * 4u;
            if (!ensure_scratch(cl, enc == RFB_ENC_ZLIB ? raw_len : 0))
                return -1;
            raw_ptr = (const uint8_t*)(cur + (size_t)y * stride_px);
        } else {
            size_t raw_need;
            if (enc == RFB_ENC_ZRLE) {
                size_t ntiles = (size_t)((rw + 63u) / 64u) * (size_t)((rh + 63u) / 64u);
                raw_need = ntiles * (128u + 16u * (size_t)cl->pf.cpixel_bytes) +
                           (size_t)rw * (size_t)rh * (size_t)cl->pf.cpixel_bytes;
            } else {
                raw_need = (size_t)rw * (size_t)rh * bpp_bytes;
            }
            if (!ensure_scratch(cl, raw_need))
                return -1;

            raw_len = (enc == RFB_ENC_ZRLE)
                ? zrle_encode_rect(cl, cur, stride_px, x, y, rw, rh, cl->raw_buf)
                : convert_rect_pixels(cl, cur, stride_px, x, y, rw, rh, cl->raw_buf);
            raw_ptr = cl->raw_buf;
        }

        uint8_t rhdr[12];
        wr_be16(rhdr + 0, x);
        wr_be16(rhdr + 2, y);
        wr_be16(rhdr + 4, rw);
        wr_be16(rhdr + 6, rh);
        wr_be32(rhdr + 8, enc);
        if (!tx_append(cl, rhdr, sizeof(rhdr)))
            return -1;

        if (enc == RFB_ENC_ZRLE || enc == RFB_ENC_ZLIB) {
            cl->zs.next_in = (Bytef*)raw_ptr;
            cl->zs.avail_in = (uInt)raw_len;
            cl->zs.next_out = cl->z_buf;
            cl->zs.avail_out = (uInt)cl->z_cap;
            int zrc = deflate(&cl->zs, Z_SYNC_FLUSH);
            if (zrc != Z_OK || cl->zs.avail_in != 0)
                return -1;
            uint32_t zlen = (uint32_t)(cl->z_cap - cl->zs.avail_out);
            uint8_t zlen_be[4];
            wr_be32(zlen_be, zlen);
            if (!tx_append(cl, zlen_be, 4) || !tx_append(cl, cl->z_buf, zlen))
                return -1;
        } else {
            if (!tx_append(cl, raw_ptr, raw_len))
                return -1;
        }

        copy_rect_to_prev(cl->prev_fb, cur, stride_px, x, y, rw, rh);
    }

    /* Clear fb_req_pending BEFORE chunked TX so any FramebufferUpdateRequest
     * drained by sock_write_all_rx() during TX is preserved for the next frame. */
    cl->fb_req_pending = false;
    cl->last_frame_us = frame_start_us;

    uint32_t before_tx_us = desk_time_us();
    if (sock_write_all_rx(cl, cl->tx_buf, cl->tx_len) != 0)
        return -1;
    uint32_t after_tx_us = desk_time_us();

    if (full && rx0 == 0 && ry0 == 0 && rx1 == w && ry1 == h)
        cl->have_prev = true;
    else if (full && !cl->have_prev) {
        for (uint32_t y = 0; y < h; y++)
            memcpy(cl->prev_fb + (size_t)y * stride_px,
                   cur + (size_t)y * stride_px, (size_t)w * 4u);
        cl->have_prev = true;
    }

    cl->stat_frames++;
    cl->stat_bytes += cl->tx_len;
    cl->stat_cap_us += (uint32_t)(after_cap_us - frame_start_us);
    cl->stat_enc_us += (uint32_t)(before_tx_us - after_cap_us);
    cl->stat_tx_us  += (uint32_t)(after_tx_us - before_tx_us);
    uint32_t now_us = after_tx_us;
    uint32_t dt_us = now_us - cl->stat_t0_us;
    if (dt_us >= 5000000u && cl->stat_frames > 0) {
        uint32_t fps_x10 = (uint32_t)(((uint64_t)cl->stat_frames * 10000000ull) / dt_us);
        uint32_t avg_kb = (uint32_t)((cl->stat_bytes / cl->stat_frames) / 1024u);
        uint32_t cap_ms = (uint32_t)((cl->stat_cap_us / cl->stat_frames) / 1000u);
        uint32_t enc_ms = (uint32_t)((cl->stat_enc_us / cl->stat_frames) / 1000u);
        uint32_t tx_ms  = (uint32_t)((cl->stat_tx_us  / cl->stat_frames) / 1000u);
        slog("deskvncd: %u.%u fps, avg %u KB/f (%u f, cr=%u, enc=%s, cap=%ums enc=%ums tx=%ums)\n",
             fps_x10 / 10u, fps_x10 % 10u, avg_kb, cl->stat_frames, cl->stat_copyrects,
             (enc == RFB_ENC_ZRLE) ? "zrle" : (enc == RFB_ENC_ZLIB) ? "zlib" : "raw",
             cap_ms, enc_ms, tx_ms);
        cl->stat_t0_us = now_us;
        cl->stat_frames = 0;
        cl->stat_copyrects = 0;
        cl->stat_bytes = 0;
        cl->stat_cap_us = 0;
        cl->stat_enc_us = 0;
        cl->stat_tx_us = 0;
    }
    return 1;
}

/* ---- Standard FIPS 46-3 DES-ECB for RFB Security Type 2 (VNC Auth) -------- */

static uint64_t des_permute(uint64_t in, const uint8_t* tbl, int in_bits, int out_bits) {
    uint64_t out = 0;
    for (int i = 0; i < out_bits; i++) {
        int bit_pos = in_bits - tbl[i];
        out = (out << 1) | ((in >> bit_pos) & 1ull);
    }
    return out;
}

static void vnc_des_encrypt_block(const uint8_t in[8], uint8_t out[8], const uint8_t key8[8]) {
    static const uint8_t IP[64] = {
        58,50,42,34,26,18,10, 2, 60,52,44,36,28,20,12, 4,
        62,54,46,38,30,22,14, 6, 64,56,48,40,32,24,16, 8,
        57,49,41,33,25,17, 9, 1, 59,51,43,35,27,19,11, 3,
        61,53,45,37,29,21,13, 5, 63,55,47,39,31,23,15, 7
    };
    static const uint8_t FP[64] = {
        40, 8,48,16,56,24,64,32, 39, 7,47,15,55,23,63,31,
        38, 6,46,14,54,22,62,30, 37, 5,45,13,53,21,61,29,
        36, 4,44,12,52,20,60,28, 35, 3,43,11,51,19,59,27,
        34, 2,42,10,50,18,58,26, 33, 1,41, 9,49,17,57,25
    };
    static const uint8_t E[48] = {
        32, 1, 2, 3, 4, 5,  4, 5, 6, 7, 8, 9,
         8, 9,10,11,12,13, 12,13,14,15,16,17,
        16,17,18,19,20,21, 20,21,22,23,24,25,
        24,25,26,27,28,29, 28,29,30,31,32, 1
    };
    static const uint8_t P[32] = {
        16, 7,20,21,29,12,28,17,  1,15,23,26, 5,18,31,10,
         2, 8,24,14,32,27, 3, 9, 19,13,30, 6,22,11, 4,25
    };
    static const uint8_t PC1[56] = {
        57,49,41,33,25,17, 9,  1,58,50,42,34,26,18,
        10, 2,59,51,43,35,27, 19,11, 3,60,52,44,36,
        63,55,47,39,31,23,15,  7,62,54,46,38,30,22,
        14, 6,61,53,45,37,29, 21,13, 5,28,20,12, 4
    };
    static const uint8_t PC2[48] = {
        14,17,11,24, 1, 5,  3,28,15, 6,21,10,
        23,19,12, 4,26, 8, 16, 7,27,20,13, 2,
        41,52,31,37,47,55, 30,40,51,45,33,48,
        44,49,39,56,34,53, 46,42,50,36,29,32
    };
    static const uint8_t SH[16] = {
        1,1,2,2,2,2,2,2, 1,2,2,2,2,2,2,1
    };
    static const uint8_t S[8][64] = {
        {14, 4,13, 1, 2,15,11, 8, 3,10, 6,12, 5, 9, 0, 7,
          0,15, 7, 4,14, 2,13, 1,10, 6,12,11, 9, 5, 3, 8,
          4, 1,14, 8,13, 6, 2,11,15,12, 9, 7, 3,10, 5, 0,
         15,12, 8, 2, 4, 9, 1, 7, 5,11, 3,14,10, 0, 6,13},
        {15, 1, 8,14, 6,11, 3, 4, 9, 7, 2,13,12, 0, 5,10,
          3,13, 4, 7,15, 2, 8,14,12, 0, 1,10, 6, 9,11, 5,
          0,14, 7,11,10, 4,13, 1, 5, 8,12, 6, 9, 3, 2,15,
         13, 8,10, 1, 3,15, 4, 2,11, 6, 7,12, 0, 5,14, 9},
        {10, 0, 9,14, 6, 3,15, 5, 1,13,12, 7,11, 4, 2, 8,
         13, 7, 0, 9, 3, 4, 6,10, 2, 8, 5,14,12,11,15, 1,
         13, 6, 4, 9, 8,15, 3, 0,11, 1, 2,12, 5,10,14, 7,
          1,10,13, 0, 6, 9, 8, 7, 4,15,14, 3,11, 5, 2,12},
        { 7,13,14, 3, 0, 6, 9,10, 1, 2, 8, 5,11,12, 4,15,
         13, 8,11, 5, 6,15, 0, 3, 4, 7, 2,12, 1,10,14, 9,
         10, 6, 9, 0,12,11, 7,13,15, 1, 3,14, 5, 2, 8, 4,
          3,15, 0, 6,10, 1,13, 8, 9, 4, 5,11,12, 7, 2,14},
        { 2,12, 4, 1, 7,10,11, 6, 8, 5, 3,15,13, 0,14, 9,
         14,11, 2,12, 4, 7,13, 1, 5, 0,15,10, 3, 9, 8, 6,
          4, 2, 1,11,10,13, 7, 8,15, 9,12, 5, 6, 3, 0,14,
         11, 8,12, 7, 1,14, 2,13, 6,15, 0, 9,10, 4, 5, 3},
        {12, 1,10,15, 9, 2, 6, 8, 0,13, 3, 4,14, 7, 5,11,
         10,15, 4, 2, 7,12, 9, 5, 6, 1,13,14, 0,11, 3, 8,
          9,14,15, 5, 2, 8,12, 3, 7, 0, 4,10, 1,13,11, 6,
          4, 3, 2,12, 9, 5,15,10,11,14, 1, 7, 6, 0, 8,13},
        { 4,11, 2,14,15, 0, 8,13, 3,12, 9, 7, 5,10, 6, 1,
         13, 0,11, 7, 4, 9, 1,10,14, 3, 5,12, 2,15, 8, 6,
          1, 4,11,13,12, 3, 7,14,10,15, 6, 8, 0, 5, 9, 2,
          6,11,13, 8, 1, 4,10, 7, 9, 5, 0,15,14, 2, 3,12},
        {13, 2, 8, 4, 6,15,11, 1,10, 9, 3,14, 5, 0,12, 7,
          1,15,13, 8,10, 3, 7, 4,12, 5, 6,11, 0,14, 9, 2,
          7,11, 4, 1, 9,12,14, 2, 0, 6,10,13,15, 3, 5, 8,
          2, 1,14, 7, 4,10, 8,13,15,12, 9, 0, 3, 5, 6,11}
    };

    /* RFB reverses bits in each key byte before standard DES key schedule */
    uint64_t k = 0;
    for (int i = 0; i < 8; i++) {
        uint8_t b = key8[i];
        uint8_t rev = 0;
        for (int j = 0; j < 8; j++)
            rev = (uint8_t)((rev << 1) | ((b >> j) & 1u));
        k = (k << 8) | rev;
    }

    uint64_t pc1 = des_permute(k, PC1, 64, 56);
    uint32_t C = (uint32_t)((pc1 >> 28) & 0x0FFFFFFFu);
    uint32_t D = (uint32_t)(pc1 & 0x0FFFFFFFu);

    uint64_t subkeys[16];
    for (int r = 0; r < 16; r++) {
        uint8_t sh = SH[r];
        C = ((C << sh) | (C >> (28 - sh))) & 0x0FFFFFFFu;
        D = ((D << sh) | (D >> (28 - sh))) & 0x0FFFFFFFu;
        uint64_t cd = ((uint64_t)C << 28) | (uint64_t)D;
        subkeys[r] = des_permute(cd, PC2, 56, 48);
    }

    uint64_t blk = 0;
    for (int i = 0; i < 8; i++)
        blk = (blk << 8) | in[i];
    blk = des_permute(blk, IP, 64, 64);

    uint32_t L = (uint32_t)(blk >> 32);
    uint32_t R = (uint32_t)(blk & 0xFFFFFFFFu);

    for (int r = 0; r < 16; r++) {
        uint64_t er = des_permute(R, E, 32, 48) ^ subkeys[r];
        uint32_t s_out = 0;
        for (int box = 0; box < 8; box++) {
            uint8_t b6 = (uint8_t)((er >> (42 - box * 6)) & 0x3Fu);
            uint8_t row = (uint8_t)(((b6 & 0x20u) >> 4) | (b6 & 0x01u));
            uint8_t col = (uint8_t)((b6 >> 1) & 0x0Fu);
            s_out = (s_out << 4) | S[box][row * 16 + col];
        }
        uint32_t f = (uint32_t)des_permute(s_out, P, 32, 32);
        uint32_t next_R = L ^ f;
        L = R;
        R = next_R;
    }

    uint64_t pre_fp = ((uint64_t)R << 32) | (uint64_t)L;
    uint64_t ct = des_permute(pre_fp, FP, 64, 64);
    for (int i = 0; i < 8; i++)
        out[i] = (uint8_t)((ct >> (56 - i * 8)) & 0xFFu);
}

static void vnc_des_auth_response(const uint8_t challenge[16], const char* pass, uint8_t out[16]) {
    uint8_t key8[8];
    memset(key8, 0, sizeof(key8));
    if (pass != NULL) {
        size_t n = strlen(pass);
        if (n > 8) n = 8;
        memcpy(key8, pass, n);
    }
    vnc_des_encrypt_block(challenge, out, key8);
    vnc_des_encrypt_block(challenge + 8, out + 8, key8);
}

static void fill_challenge(uint8_t out[16]) {
    uint32_t s = desk_time_us() ^ ((uint32_t)getpid() * 2654435761u);
    for (int i = 0; i < 16; i++) {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        out[i] = (uint8_t)(s & 0xFFu);
    }
}

/* ---- RFB handshake -------------------------------------------------------- */

static void send_sec_failure(int fd, int minor, const char* msg) {
    uint8_t fail[4] = { 0, 0, 0, 1 };
    (void)sock_write_all(fd, fail, 4);
    if (minor >= 8 && msg != NULL) {
        uint32_t len = (uint32_t)strlen(msg);
        uint8_t hdr[4];
        wr_be32(hdr, len);
        (void)sock_write_all(fd, hdr, 4);
        (void)sock_write_all(fd, msg, len);
    }
}

static int rfb_handshake(vnc_client_t* cl) {
    static const char srv_ver[12] = "RFB 003.008\n";
    if (sock_write_all(cl->fd, srv_ver, 12) != 0)
        return -1;

    char cli_ver[13];
    if (sock_read_exact(cl->fd, cli_ver, 12, VNC_HS_TIMEOUT) != 0)
        return -1;
    cli_ver[12] = '\0';
    if (memcmp(cli_ver, "RFB 003.", 8) != 0) {
        slog("deskvncd: bad client version '%s'\n", cli_ver);
        return -1;
    }
    int minor = atoi(cli_ver + 8);
    cl->rfb_minor = minor;

    bool use_pass = (cl->password != NULL && cl->password[0] != '\0');
    uint8_t sec_type = use_pass ? RFB_SEC_VNC_AUTH : RFB_SEC_NONE;

    if (minor >= 7) {
        uint8_t sec_list[2] = { 1, sec_type };
        if (sock_write_all(cl->fd, sec_list, 2) != 0)
            return -1;
        uint8_t chosen = 0;
        if (sock_read_exact(cl->fd, &chosen, 1, VNC_HS_TIMEOUT) != 0) {
            slog("deskvncd: client closed before security choice (minor=%d)\n", minor);
            return -1;
        }
        if (chosen != sec_type) {
            slog("deskvncd: unsupported security choice %u (offered %u)\n", chosen, sec_type);
            return -1;
        }
    } else {
        uint8_t sec33[4];
        wr_be32(sec33, sec_type);
        if (sock_write_all(cl->fd, sec33, 4) != 0)
            return -1;
    }

    if (sec_type == RFB_SEC_VNC_AUTH) {
        uint8_t challenge[16], resp[16], expected[16];
        fill_challenge(challenge);
        if (sock_write_all(cl->fd, challenge, 16) != 0)
            return -1;
        if (sock_read_exact(cl->fd, resp, 16, VNC_HS_TIMEOUT) != 0) {
            slog("deskvncd: auth response timeout/eof\n");
            return -1;
        }
        vnc_des_auth_response(challenge, cl->password, expected);
        if (memcmp(resp, expected, 16) != 0) {
            slog("deskvncd: invalid VNC password\n");
            send_sec_failure(cl->fd, minor, "Invalid password");
            return -1;
        }
        uint8_t ok[4] = { 0, 0, 0, 0 };
        if (sock_write_all(cl->fd, ok, 4) != 0)
            return -1;
    } else if (minor >= 8) {
        uint8_t ok[4] = { 0, 0, 0, 0 };
        if (sock_write_all(cl->fd, ok, 4) != 0)
            return -1;
    }

    /* ClientInit (1 byte: shared-flag) */
    uint8_t shared = 0;
    if (sock_read_exact(cl->fd, &shared, 1, VNC_HS_TIMEOUT) != 0) {
        slog("deskvncd: ClientInit timeout/eof\n");
        return -1;
    }

    /* ServerInit */
    static const char desktop_name[] = "EwokOS Desktop";
    uint32_t name_len = (uint32_t)(sizeof(desktop_name) - 1u);
    uint8_t sinit[24 + sizeof(desktop_name)];
    wr_be16(sinit + 0, (uint16_t)cl->cap_w);
    wr_be16(sinit + 2, (uint16_t)cl->cap_h);
    pf_encode_wire(&cl->pf, sinit + 4);
    wr_be32(sinit + 20, name_len);
    memcpy(sinit + 24, desktop_name, name_len);
    if (sock_write_all(cl->fd, sinit, 24u + name_len) != 0)
        return -1;

    return 0;
}

/* ---- Client-to-server message processing ---------------------------------- */

static void handle_pointer_event(vnc_client_t* cl, uint8_t buttons, uint16_t vx, uint16_t vy) {
    int32_t dx_coord = (int32_t)vx;
    int32_t dy_coord = (int32_t)vy;
    if (cl->cap_w > 0 && cl->disp_w > 0 && cl->cap_w != cl->disp_w)
        dx_coord = (int32_t)(((int64_t)vx * cl->disp_w) / cl->cap_w);
    if (cl->cap_h > 0 && cl->disp_h > 0 && cl->cap_h != cl->disp_h)
        dy_coord = (int32_t)(((int64_t)vy * cl->disp_h) / cl->cap_h);
    if (dx_coord < 0) dx_coord = 0;
    if (dy_coord < 0) dy_coord = 0;
    if (cl->disp_w > 0 && dx_coord >= (int32_t)cl->disp_w) dx_coord = (int32_t)cl->disp_w - 1;
    if (cl->disp_h > 0 && dy_coord >= (int32_t)cl->disp_h) dy_coord = (int32_t)cl->disp_h - 1;

    if (dx_coord != cl->ptr_x || dy_coord != cl->ptr_y) {
        int32_t rel_x = dx_coord - cl->ptr_x;
        int32_t rel_y = dy_coord - cl->ptr_y;
        cl->ptr_x = dx_coord;
        cl->ptr_y = dy_coord;
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_MOTION, 0,
                dx_coord, dy_coord, rel_x, rel_y);
    }

    uint8_t prev = cl->ptr_buttons;
    uint8_t diff = (uint8_t)(buttons ^ prev);
    cl->ptr_buttons = buttons;

    if (diff & 0x01u) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_BUTTON, 0,
                DESK_BTN_LEFT, (buttons & 0x01u) ? 1 : 0, dx_coord, dy_coord);
    }
    if (diff & 0x02u) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_BUTTON, 0,
                DESK_BTN_MIDDLE, (buttons & 0x02u) ? 1 : 0, dx_coord, dy_coord);
    }
    if (diff & 0x04u) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_BUTTON, 0,
                DESK_BTN_RIGHT, (buttons & 0x04u) ? 1 : 0, dx_coord, dy_coord);
    }
    /* Wheel events fire on press edge (RFB buttons 4..7 = bits 3..6).
     * Standard DESK_AXIS_VERTICAL convention: +DESK_AXIS_UNIT scrolls down
     * (increases offset.y), -DESK_AXIS_UNIT scrolls up (decreases offset.y).
     * RFB button 4 (0x08) = Wheel Up, button 5 (0x10) = Wheel Down. */
    if ((diff & 0x08u) && (buttons & 0x08u)) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_AXIS, 0,
                DESK_AXIS_VERTICAL, -DESK_AXIS_UNIT, 0, 0);
    }
    if ((diff & 0x10u) && (buttons & 0x10u)) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_AXIS, 0,
                DESK_AXIS_VERTICAL, DESK_AXIS_UNIT, 0, 0);
    }
    if ((diff & 0x20u) && (buttons & 0x20u)) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_AXIS, 0,
                DESK_AXIS_HORIZONTAL, -DESK_AXIS_UNIT, 0, 0);
    }
    if ((diff & 0x40u) && (buttons & 0x40u)) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_PTR_AXIS, 0,
                DESK_AXIS_HORIZONTAL, DESK_AXIS_UNIT, 0, 0);
    }
}

static void handle_key_event(vnc_client_t* cl, uint8_t down, uint32_t keysym) {
    uint8_t ascii = 0;
    uint32_t mod_bit = 0;
    uint32_t keycode = keysym_to_desk_key(keysym, &ascii, &mod_bit);
    if (mod_bit != 0) {
        if (down)
            cl->key_mods |= mod_bit;
        else
            cl->key_mods &= ~mod_bit;
    }
    /* Suppress printable text when Ctrl/Alt/Meta is held (e.g. Ctrl+C) */
    if ((cl->key_mods & (DESK_MOD_CTRL | DESK_MOD_ALT | DESK_MOD_META)) != 0)
        ascii = 0;
    if (keycode != DESK_KEY_NONE || ascii != 0) {
        (void)desk_inject_input(cl->desk, DESK_INJECT_KEY, 0,
                (int32_t)keycode, down ? 1 : 0, (int32_t)cl->key_mods, (int32_t)ascii);
    }
}

static void update_active_encoding(vnc_client_t* cl) {
    bool prev_zrle = cl->use_zrle;
    bool prev_zlib = cl->use_zlib;

    /* Avoid RFC 6143 vs Apple Screen Sharing CPIXEL size ambiguity when a
     * client requests bpp=32 with depth>24 (Apple expects 3B, RFC says 4B). */
    bool zrle_safe = !(cl->pf.bpp == 32 && cl->pf.depth > 24);
    bool want_zrle = cl->allow_zlib && cl->client_wants_zrle && zrle_safe;
    bool want_zlib = cl->allow_zlib && cl->client_wants_zlib;

    if (want_zrle && (!want_zlib || cl->client_prefers_zrle)) {
        cl->use_zrle = true;
        cl->use_zlib = false;
    } else if (want_zlib) {
        cl->use_zrle = false;
        cl->use_zlib = true;
    } else {
        cl->use_zrle = false;
        cl->use_zlib = false;
    }

    if (cl->use_zrle || cl->use_zlib) {
        if (!cl->z_ready) {
            memset(&cl->zs, 0, sizeof(cl->zs));
            /* 4 KiB sliding window + 16 KiB hash fits inside Cortex-A53's 32 KiB
             * L1D cache for ~2x faster Zlib encoding while remaining 100% standard
             * RFC 1950 zlib for every VNC viewer. */
            if (deflateInit2(&cl->zs, Z_BEST_SPEED, Z_DEFLATED, 12, 7, Z_DEFAULT_STRATEGY) == Z_OK) {
                cl->z_ready = true;
            } else {
                cl->use_zrle = false;
                cl->use_zlib = false;
            }
        } else if (prev_zrle != cl->use_zrle || prev_zlib != cl->use_zlib) {
            (void)deflateReset(&cl->zs);
        }
    }
}

/* Consumes all complete RFB client messages currently buffered in cl->rx.
 * Returns 0 on success, -1 on protocol error. */
static int process_rx_messages(vnc_client_t* cl) {
    size_t pos = 0;
    while (pos < cl->rx_len) {
        const uint8_t* p = cl->rx + pos;
        size_t avail = cl->rx_len - pos;
        uint8_t msg = p[0];

        switch (msg) {
        case RFB_C2S_SET_PF: {
            if (avail < 20u)
                goto done;
            pf_decode_wire(&cl->pf, p + 4);
            update_active_encoding(cl);
            slog("deskvncd: SetPixelFormat bpp=%u depth=%u be=%u tc=%u shift=%u/%u/%u -> %s (cpixel=%u)\n",
                 (unsigned)cl->pf.bpp, (unsigned)cl->pf.depth,
                 (unsigned)cl->pf.big_endian, (unsigned)cl->pf.true_color,
                 (unsigned)cl->pf.red_shift, (unsigned)cl->pf.green_shift, (unsigned)cl->pf.blue_shift,
                 cl->use_zrle ? "ZRLE" : cl->use_zlib ? "Zlib" : "Raw",
                 (unsigned)cl->pf.cpixel_bytes);
            pos += 20u;
            break;
        }
        case RFB_C2S_SET_ENC: {
            if (avail < 4u)
                goto done;
            uint16_t n = rd_be16(p + 2);
            size_t total = 4u + (size_t)n * 4u;
            if (total > VNC_RX_CAP)
                return -1;
            if (avail < total)
                goto done;
            bool client_wants_zrle = false;
            bool client_wants_zlib = false;
            bool client_prefers_zrle = false;
            bool client_copyrect = false;
            bool client_desk_size = false;
            char enc_list[128];
            size_t elen = 0;
            enc_list[0] = '\0';
            for (uint16_t i = 0; i < n; i++) {
                int32_t enc = (int32_t)rd_be32(p + 4u + (size_t)i * 4u);
                if (elen + 12u < sizeof(enc_list)) {
                    int w = snprintf(enc_list + elen, sizeof(enc_list) - elen,
                            "%s%d", i == 0 ? "" : ",", (int)enc);
                    if (w > 0) elen += (size_t)w;
                }
                if (enc == RFB_ENC_ZRLE) {
                    if (!client_wants_zrle && !client_wants_zlib)
                        client_prefers_zrle = true;
                    client_wants_zrle = true;
                } else if (enc == RFB_ENC_ZLIB) {
                    client_wants_zlib = true;
                } else if (enc == RFB_ENC_COPYRECT) {
                    client_copyrect = true;
                } else if (enc == RFB_ENC_DESK_SIZE) {
                    client_desk_size = true;
                }
            }
            cl->supports_copyrect = client_copyrect;
            cl->supports_desk_size = client_desk_size;
            cl->client_wants_zrle = client_wants_zrle;
            cl->client_wants_zlib = client_wants_zlib;
            cl->client_prefers_zrle = client_prefers_zrle;
            update_active_encoding(cl);
            slog("deskvncd: encodings=%u [%s] -> %s (bpp=%u, depth=%u, cpixel=%u, copyRect=%d, deskSize=%d)\n",
                 (unsigned)n, enc_list,
                 cl->use_zrle ? "ZRLE" : cl->use_zlib ? "Zlib" : "Raw",
                 (unsigned)cl->pf.bpp, (unsigned)cl->pf.depth,
                 (unsigned)cl->pf.cpixel_bytes,
                 cl->supports_copyrect ? 1 : 0,
                 cl->supports_desk_size ? 1 : 0);
            pos += total;
            break;
        }
        case RFB_C2S_FB_REQ: {
            if (avail < 10u)
                goto done;
            bool inc = (p[1] != 0);
            uint16_t x = rd_be16(p + 2);
            uint16_t y = rd_be16(p + 4);
            uint16_t w = rd_be16(p + 6);
            uint16_t h = rd_be16(p + 8);
            if (!cl->fb_req_pending || !inc) {
                cl->fb_req_pending = true;
                cl->fb_req_inc = inc;
                cl->req_x = x;
                cl->req_y = y;
                cl->req_w = w;
                cl->req_h = h;
            }
            pos += 10u;
            break;
        }
        case RFB_C2S_KEY_EVT: {
            if (avail < 8u)
                goto done;
            handle_key_event(cl, p[1], rd_be32(p + 4));
            cl->last_input_us = desk_time_us();
            pos += 8u;
            break;
        }
        case RFB_C2S_PTR_EVT: {
            if (avail < 6u)
                goto done;
            uint8_t btn = p[1];
            uint16_t px = rd_be16(p + 2);
            uint16_t py = rd_be16(p + 4);
            pos += 6u;
            /* Coalesce consecutive pure pointer moves with the same button mask */
            while ((btn & 0x78u) == 0 && (cl->rx_len - pos) >= 6u &&
                   cl->rx[pos] == RFB_C2S_PTR_EVT && cl->rx[pos + 1] == btn) {
                px = rd_be16(cl->rx + pos + 2);
                py = rd_be16(cl->rx + pos + 4);
                pos += 6u;
            }
            handle_pointer_event(cl, btn, px, py);
            cl->last_input_us = desk_time_us();
            break;
        }
        case RFB_C2S_CUT_TEXT: {
            if (avail < 8u)
                goto done;
            uint32_t text_len = rd_be32(p + 4);
            if (text_len > (VNC_RX_CAP - 8u)) {
                /* Drain oversized clipboard payload cleanly */
                size_t rem = (size_t)text_len - (avail - 8u);
                pos = cl->rx_len;
                uint8_t sink[512];
                while (rem > 0) {
                    size_t chunk = rem > sizeof(sink) ? sizeof(sink) : rem;
                    if (sock_read_exact(cl->fd, sink, chunk, 2000) != 0)
                        return -1;
                    rem -= chunk;
                }
                break;
            }
            if (avail < 8u + (size_t)text_len)
                goto done;
            pos += 8u + (size_t)text_len;
            break;
        }
        default:
            slog("deskvncd: unknown client message %u\n", (unsigned)msg);
            return -1;
        }
    }

done:
    if (pos > 0) {
        size_t rem = cl->rx_len - pos;
        if (rem > 0)
            memmove(cl->rx, cl->rx + pos, rem);
        cl->rx_len = rem;
    }
    return 0;
}

/* ---- Session lifecycle ---------------------------------------------------- */

static void client_cleanup(vnc_client_t* cl) {
    if (cl->z_ready) {
        deflateEnd(&cl->zs);
        cl->z_ready = false;
    }
    client_release_capture(cl);
    if (cl->desk != NULL) {
        desk_disconnect(cl->desk);
        cl->desk = NULL;
    }
    free(cl->prev_fb);
    cl->prev_fb = NULL;
    free(cl->raw_buf);
    cl->raw_buf = NULL;
    free(cl->z_buf);
    cl->z_buf = NULL;
    free(cl->tx_buf);
    cl->tx_buf = NULL;
    if (cl->fd >= 0) {
        close(cl->fd);
        cl->fd = -1;
    }
}

static void serve_client(int serv_fd, int client_fd,
        uint32_t fps, uint32_t max_w, uint32_t max_h, bool allow_zlib, const char* password) {
    vnc_client_t* cl = (vnc_client_t*)calloc(1, sizeof(vnc_client_t));
    if (cl == NULL) {
        close(client_fd);
        return;
    }
    cl->fd = client_fd;
    cl->password = password;
    cl->cap_shm_id = -1;
    cl->allow_zlib = allow_zlib;
    cl->max_w = max_w;
    cl->max_h = max_h;
    cl->frame_interval_us = (fps > 0) ? (1000000u / fps) : 22222u;
    pf_set_default(&cl->pf);
    set_nonblock(client_fd);
    {
        int one = 1;
        (void)setsockopt(client_fd, IPPROTO_TCP, TCP_NODELAY, &one, sizeof(one));
#ifdef SO_SNDBUF
        int sndbuf = 262144;
        (void)setsockopt(client_fd, SOL_SOCKET, SO_SNDBUF, &sndbuf, sizeof(sndbuf));
#endif
    }

    cl->desk = desk_connect_ex("/dev/desk",
            DESK_CONN_FLAG_CAPTURE | DESK_CONN_FLAG_INPUT_INJECT);
    if (cl->desk == NULL) {
        slog("deskvncd: failed to connect to /dev/desk\n");
        client_cleanup(cl);
        free(cl);
        return;
    }

    desk_display_t disp;
    if (desk_get_display(cl->desk, 0, &disp) == DESK_OK && disp.width > 0 && disp.height > 0) {
        cl->disp_w = disp.width;
        cl->disp_h = disp.height;
    }

    desk_rep_capture_frame_t init_rep;
    if (!client_capture(cl, &init_rep)) {
        slog("deskvncd: initial capture failed\n");
        client_cleanup(cl);
        free(cl);
        return;
    }
    cl->cap_w = init_rep.width;
    cl->cap_h = init_rep.height;
    if (cl->disp_w == 0) cl->disp_w = cl->cap_w;
    if (cl->disp_h == 0) cl->disp_h = cl->cap_h;

    size_t fb_pixels = (size_t)(init_rep.stride / 4u) * (size_t)cl->cap_h;
    cl->prev_fb = (uint32_t*)calloc(fb_pixels, sizeof(uint32_t));
    if (cl->prev_fb == NULL) {
        client_cleanup(cl);
        free(cl);
        return;
    }

    if (rfb_handshake(cl) != 0) {
        slog("deskvncd: rfb handshake failed\n");
        client_cleanup(cl);
        free(cl);
        return;
    }

    cl->stat_t0_us = desk_time_us();
    uint32_t last_takeover_check_us = cl->stat_t0_us;
    slog("deskvncd: client connected (RFB 3.%d, %ux%u -> %ux%u, fps=%u)\n",
            cl->rfb_minor, cl->disp_w, cl->disp_h, cl->cap_w, cl->cap_h, fps);

    while (1) {
        int timeout_ms = 50;
        if (cl->fb_req_pending) {
            uint32_t now = desk_time_us();
            uint32_t elapsed = now - cl->last_frame_us;
            if (!cl->fb_req_inc) {
                timeout_ms = 0;
            } else if (elapsed >= cl->frame_interval_us) {
                /* Poll aggressively (1ms while dragging, 2ms right after input)
                 * so compositor output ships immediately; relax to 10ms when idle. */
                if (cl->ptr_buttons != 0 && (now - cl->last_input_us) < 120000u)
                    timeout_ms = 1;
                else
                    timeout_ms = ((now - cl->last_input_us) < 60000u) ? 2 : 10;
            } else {
                uint32_t rem_ms = (cl->frame_interval_us - elapsed) / 1000u;
                timeout_ms = (int)(rem_ms < 1u ? 1u : rem_ms);
            }
        }

        /* IMPORTANT (EwokOS vfs_poll): vfsd keeps only ONE read-waiter per PID,
         * so polling [cl->fd, serv_fd] lets serv_fd evict cl->fd and forces a
         * full 50ms sleep before waking on every client packet! Always poll
         * ONLY cl->fd here for instant sub-millisecond wakeup, and check
         * serv_fd non-blockingly every 200ms for single-seat takeover. */
        struct pollfd pfd;
        pfd.fd = cl->fd;
        pfd.events = POLLIN;
        pfd.revents = 0;

        int pr = poll(&pfd, 1, timeout_ms);
        if (pr < 0) {
            if (errno == EINTR)
                continue;
            break;
        }

        uint32_t now_chk = desk_time_us();
        if ((now_chk - last_takeover_check_us) >= 200000u) {
            last_takeover_check_us = now_chk;
            struct pollfd spfd;
            spfd.fd = serv_fd;
            spfd.events = POLLIN;
            spfd.revents = 0;
            if (poll(&spfd, 1, 0) > 0 && (spfd.revents & POLLIN) != 0) {
                slog("deskvncd: new client connecting, handing over seat\n");
                break;
            }
        }

        if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 &&
                (pfd.revents & POLLIN) == 0) {
            break;
        }

        if ((pfd.revents & POLLIN) != 0) {
            ssize_t n = read(cl->fd, cl->rx + cl->rx_len, VNC_RX_CAP - cl->rx_len);
            if (n == 0)
                break;
            if (n < 0) {
                if (errno != EINTR && errno != EAGAIN && errno != EWOULDBLOCK)
                    break;
            } else {
                cl->rx_len += (size_t)n;
                if (process_rx_messages(cl) != 0)
                    break;
            }
        }

        if (cl->fb_req_pending) {
            uint32_t now = desk_time_us();
            if (!cl->fb_req_inc || (now - cl->last_frame_us) >= cl->frame_interval_us) {
                int sret = send_fb_update(cl);
                if (sret < 0)
                    break;
                /* Immediately drain any pointer/key input queued while encoding
                 * or transmitting the frame so window drag never stalls on poll(). */
                if (sret > 0 && drain_client_rx_nonblock(cl) != 0)
                    break;
            }
        }
    }

    slog("deskvncd: client disconnected\n");
    client_cleanup(cl);
    free(cl);
}

int main(int argc, char** argv) {
    int port = VNC_DEFAULT_PORT;
    uint32_t fps = VNC_DEFAULT_FPS;
    uint32_t max_w = 0, max_h = 0;
    bool allow_zlib = true;
    const char* password = VNC_DEFAULT_PASS;

    for (int i = 1; i < argc; i++) {
        if (strcmp(argv[i], "-p") == 0 && i + 1 < argc) {
            port = atoi(argv[++i]);
        } else if (strcmp(argv[i], "-P") == 0 && i + 1 < argc) {
            password = argv[++i];
        } else if (strcmp(argv[i], "--no-auth") == 0) {
            password = "";
        } else if (strcmp(argv[i], "-f") == 0 && i + 1 < argc) {
            int v = atoi(argv[++i]);
            if (v >= 1 && v <= 60)
                fps = (uint32_t)v;
        } else if (strcmp(argv[i], "-s") == 0 && i + 1 < argc) {
            unsigned mw = 0, mh = 0;
            if (sscanf(argv[++i], "%ux%u", &mw, &mh) == 2) {
                max_w = mw;
                max_h = mh;
            }
        } else if (strcmp(argv[i], "--no-zlib") == 0) {
            allow_zlib = false;
        } else if (strcmp(argv[i], "-h") == 0 || strcmp(argv[i], "--help") == 0) {
            printf("Usage: deskvncd [-p port] [-P passwd | --no-auth] [-f fps] [-s WxH] [--no-zlib]\n");
            return 0;
        }
    }

    int serv_fd = open_listen_socket(port);
    slog("deskvncd: listening on 0.0.0.0:%d (fps=%u, zlib=%s, auth=%s)\n",
            port, fps, allow_zlib ? "on" : "off",
            (password != NULL && password[0] != '\0') ? "vnc-des" : "none");

    while (1) {
        struct sockaddr_in caddr;
        socklen_t clen = sizeof(caddr);
        int cfd = accept(serv_fd, (struct sockaddr*)&caddr, &clen);
        if (cfd < 0) {
            usleep(50000);
            continue;
        }

        serve_client(serv_fd, cfd, fps, max_w, max_h, allow_zlib, password);
    }
    return 0;
}
