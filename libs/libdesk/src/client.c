/* libdesk — OS-agnostic Desk Protocol v1.3 client implementation.
 *
 * All wire marshaling, surface swapchain state, and event-ring reads live here.
 * OS-specific transport details live in src/<os>/transport_<os>.c via
 * transport_internal.h, and OS time comes from <desk_os/desk_os.h>.
 */
#include <desk/client.h>
#include <desk_os/desk_os.h>
#include "transport_internal.h"

#include <stdlib.h>
#include <string.h>

struct desk_conn {
    desk_transport_t*    tr;
    uint32_t             seq;
    int32_t              status;
    desk_rep_hello_t     hello;
    bool                 hello_ok;
    desk_evt_ring_hdr_t* ring;
    uint32_t             ring_size;
    /* Stashed SCM_RIGHTS fd from the most recent CAPTURE_FRAME reply (POSIX). */
    int32_t              cap_fd_shm_id;
    int                  cap_fd;
};

static uint32_t surface_byte_size(uint32_t stride, uint32_t height, uint32_t format) {
    uint64_t bytes = (uint64_t)stride * (uint64_t)height;
    if (format == DESK_FORMAT_NV12)
        bytes += (uint64_t)stride * (uint64_t)((height + 1u) / 2u);
    if (bytes > 0x7FFFFFFFull)
        return 0u;
    return (uint32_t)bytes;
}

uint32_t desk_time_us(void) {
    return (uint32_t)desk_os_time_us();
}

int32_t desk_last_status(desk_conn_t* c) {
    return c != NULL ? c->status : DESK_ERR_INVAL;
}

const desk_rep_hello_t* desk_hello_reply(desk_conn_t* c) {
    return (c != NULL && c->hello_ok) ? &c->hello : NULL;
}

static int32_t desk_call_internal(desk_conn_t* c, uint16_t type, uint16_t req_flags,
        const void* payload, uint32_t payload_len,
        void* reply, uint32_t reply_cap, uint32_t* reply_len,
        int* out_fds, int max_fds, int* out_nfds) {
    if (out_nfds != NULL) *out_nfds = 0;
    if (c == NULL || c->tr == NULL)
        return DESK_ERR_INVAL;
    if (payload_len > DESK_MAX_MSG_SIZE - DESK_MSG_HEADER_SIZE)
        return DESK_ERR_TOOBIG;

    uint32_t total = (DESK_MSG_HEADER_SIZE + payload_len + 7u) & ~7u;
    if (total > DESK_MAX_MSG_SIZE)
        return DESK_ERR_TOOBIG;

    unsigned char req_stack[512];
    unsigned char* req = (total <= sizeof(req_stack))
            ? req_stack
            : (unsigned char*)malloc(total);
    if (req == NULL)
        return DESK_ERR_NOMEM;
    memset(req, 0, total);
    desk_msg_hdr_init((desk_msg_hdr_t*)req, type, ++c->seq, total);
    ((desk_msg_hdr_t*)req)->flags |= req_flags;
    if (payload != NULL && payload_len > 0u)
        memcpy(req + DESK_MSG_HEADER_SIZE, payload, payload_len);

    uint32_t raw_cap = DESK_MSG_HEADER_SIZE + reply_cap;
    if (raw_cap < DESK_MSG_HEADER_SIZE) raw_cap = DESK_MAX_MSG_SIZE;
    if (raw_cap > DESK_MAX_MSG_SIZE) raw_cap = DESK_MAX_MSG_SIZE;
    unsigned char rep_stack[512];
    unsigned char* rep = (raw_cap <= sizeof(rep_stack))
            ? rep_stack
            : (unsigned char*)malloc(raw_cap);
    if (rep == NULL) {
        if (req != req_stack) free(req);
        return DESK_ERR_NOMEM;
    }

    uint32_t raw_len = 0;
    int nfds = 0;
    int rc = desk_tr_call_raw(c->tr, req, total, rep, raw_cap, &raw_len,
            out_fds, max_fds, &nfds);
    if (req != req_stack)
        free(req);

    int32_t status = -100;
    if (rc == 0 && raw_len >= DESK_MSG_HEADER_SIZE) {
        desk_msg_hdr_t hdr;
        memcpy(&hdr, rep, sizeof(hdr));
        if (hdr.magic == DESK_MSG_MAGIC &&
                (hdr.flags & DESK_MSG_FLAG_REPLY) != 0 &&
                hdr.type == type &&
                hdr.size >= DESK_MSG_HEADER_SIZE) {
            status = hdr.status;
            uint32_t avail = raw_len - DESK_MSG_HEADER_SIZE;
            uint32_t plen = hdr.size - DESK_MSG_HEADER_SIZE;
            if (plen > avail) plen = avail;
            if (reply != NULL && reply_cap > 0u) {
                uint32_t copy = plen < reply_cap ? plen : reply_cap;
                if (copy > 0u)
                    memcpy(reply, rep + DESK_MSG_HEADER_SIZE, copy);
            }
            if (reply_len != NULL)
                *reply_len = plen;
        }
    }

    if (rep != rep_stack)
        free(rep);

    if (status != DESK_OK) {
        for (int i = 0; i < nfds; i++)
            desk_tr_close_fd(out_fds[i]);
        nfds = 0;
    }
    if (out_nfds != NULL)
        *out_nfds = nfds;
    c->status = status;
    return status;
}

int32_t desk_call(desk_conn_t* c, uint16_t type,
        const void* payload, uint32_t payload_len,
        void* reply, uint32_t reply_cap, uint32_t* reply_len) {
    return desk_call_internal(c, type, 0u, payload, payload_len,
            reply, reply_cap, reply_len, NULL, 0, NULL);
}

desk_conn_t* desk_connect_ex(const char* dev_path, uint32_t conn_flags) {
    desk_transport_t* tr = desk_tr_open(dev_path);
    if (tr == NULL)
        return NULL;

    desk_conn_t* c = (desk_conn_t*)calloc(1, sizeof(*c));
    if (c == NULL) {
        desk_tr_close(tr);
        return NULL;
    }
    c->tr = tr;
    c->cap_fd = -1;
    c->cap_fd_shm_id = -1;

    /* 1. HELLO must be the first protocol request on a connection. */
    desk_req_hello_t hreq;
    memset(&hreq, 0, sizeof(hreq));
    hreq.client_version = DESK_VERSION;
    hreq.client_caps = DESK_CAP_ALL_V11;
    hreq.client_caps_hi = DESK_CAP2_ALL_V13;
    hreq.conn_flags = conn_flags;
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_HELLO, &hreq, sizeof(hreq),
            &c->hello, sizeof(c->hello), &rlen);
    if (st != DESK_OK || rlen < sizeof(c->hello)) {
        desk_tr_close(tr);
        free(c);
        return NULL;
    }
    c->hello_ok = true;

    /* 2. Attach the per-connection event ring. */
    c->ring = desk_tr_attach_event_ring(c->tr, &c->ring_size);
    if (c->ring == NULL) {
        desk_tr_close(tr);
        free(c);
        return NULL;
    }
    return c;
}

desk_conn_t* desk_connect(const char* dev_path) {
    return desk_connect_ex(dev_path, 0u);
}

void desk_disconnect(desk_conn_t* c) {
    if (c == NULL)
        return;
    if (c->cap_fd >= 0) {
        desk_tr_close_fd(c->cap_fd);
        c->cap_fd = -1;
    }
    desk_req_disconnect_t req;
    memset(&req, 0, sizeof(req));
    if (c->hello_ok)
        desk_call(c, DESK_REQ_DISCONNECT, &req, sizeof(req), NULL, 0, NULL);
    if (c->tr != NULL)
        desk_tr_close(c->tr);
    free(c);
}

int32_t desk_get_display(desk_conn_t* c, uint32_t index, desk_display_t* out) {
    desk_req_get_display_t req;
    memset(&req, 0, sizeof(req));
    req.index = index;
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_GET_DISPLAY, &req, sizeof(req),
            out, sizeof(desk_display_t), &rlen);
    if (st == DESK_OK && rlen < sizeof(desk_display_t))
        return DESK_ERR_INVAL;
    return st;
}

int32_t desk_set_display_config(desk_conn_t* c, uint32_t index,
        uint32_t change_mask, desk_rotation_t rotation, uint32_t scale) {
    desk_req_set_display_config_t req;
    memset(&req, 0, sizeof(req));
    req.display_index = index;
    req.change_mask = change_mask;
    req.rotation = rotation;
    req.scale = scale;
    return desk_call(c, DESK_REQ_SET_DISPLAY_CONFIG, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_set_display_mode(desk_conn_t* c, uint32_t index,
        uint32_t width, uint32_t height) {
    desk_req_set_display_mode_t req;
    memset(&req, 0, sizeof(req));
    req.display_index = index;
    req.width = width;
    req.height = height;
    req.refresh_hz = 0;
    return desk_call(c, DESK_REQ_SET_DISPLAY_MODE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_surface_create_ex(desk_conn_t* c, uint32_t w, uint32_t h,
        uint32_t format, uint32_t flags, desk_surface_t* out) {
    if (c == NULL || out == NULL ||
            w < DESK_MIN_SURFACE_SIDE || h < DESK_MIN_SURFACE_SIDE ||
            w > DESK_MAX_SURFACE_SIDE || h > DESK_MAX_SURFACE_SIDE)
        return DESK_ERR_INVAL;
    desk_req_surface_create_t req;
    memset(&req, 0, sizeof(req));
    req.width = w;
    req.height = h;
    req.format = (format == 0u) ? DESK_FORMAT_ARGB8888 : format;
    req.flags = flags;
    desk_rep_surface_create_t rep;
    uint32_t rlen = 0;
    int fds[DESK_TRANSPORT_MAX_FDS];
    int nfds = 0;
    int32_t st = desk_call_internal(c, DESK_REQ_SURFACE_CREATE, 0u,
            &req, sizeof(req), &rep, sizeof(rep), &rlen,
            fds, (int)DESK_TRANSPORT_MAX_FDS, &nfds);
    if (st != DESK_OK)
        return st;
    if (rlen < sizeof(rep)) {
        for (int i = 0; i < nfds; i++) desk_tr_close_fd(fds[i]);
        return DESK_ERR_INVAL;
    }

    uint32_t byte_sz = surface_byte_size(rep.desc.stride, rep.desc.height, rep.desc.format);
    int fd0 = (nfds >= 1) ? fds[0] : -1;
    int fd1 = (nfds >= 2) ? fds[1] : -1;
    for (int i = 2; i < nfds; i++)
        desk_tr_close_fd(fds[i]);

    void* pixels = desk_tr_shm_attach(c->tr, rep.desc.shm_id, fd0, byte_sz);
    if (pixels == NULL) {
        if (fd0 >= 0) desk_tr_close_fd(fd0);
        if (fd1 >= 0) desk_tr_close_fd(fd1);
        desk_req_surface_destroy_t dreq;
        memset(&dreq, 0, sizeof(dreq));
        dreq.surface_id = rep.surface_id;
        desk_call(c, DESK_REQ_SURFACE_DESTROY, &dreq, sizeof(dreq), NULL, 0, NULL);
        return DESK_ERR_NOMEM;
    }

    int32_t back_id = -1;
    void* back_px = NULL;
    if ((rep.desc.flags & DESK_SURFACE_FLAG_DOUBLE_BUFFER) != 0 &&
            (int32_t)rep.desc.reserved[0] > 0) {
        back_id = (int32_t)rep.desc.reserved[0];
        back_px = desk_tr_shm_attach(c->tr, back_id, fd1, byte_sz);
        if (back_px == NULL) {
            if (fd1 >= 0) desk_tr_close_fd(fd1);
            desk_tr_shm_detach(c->tr, rep.desc.shm_id, pixels, byte_sz);
            desk_req_surface_destroy_t dreq;
            memset(&dreq, 0, sizeof(dreq));
            dreq.surface_id = rep.surface_id;
            desk_call(c, DESK_REQ_SURFACE_DESTROY, &dreq, sizeof(dreq), NULL, 0, NULL);
            return DESK_ERR_NOMEM;
        }
    } else if (fd1 >= 0) {
        desk_tr_close_fd(fd1);
    }

    memset(out, 0, sizeof(*out));
    out->id = rep.surface_id;
    out->width = rep.desc.width;
    out->height = rep.desc.height;
    out->stride = rep.desc.stride;
    out->format = rep.desc.format;
    out->flags = rep.desc.flags;
    out->shm_id = rep.desc.shm_id;
    out->back_shm_id = back_id;
    out->bufs[0] = pixels;
    out->bufs[1] = back_px;
    out->draw_idx = 0;
    out->pixels = pixels;
    out->gpu_flags = rep.desc.reserved[1];
    out->frame_id = 0;
    out->used = true;
    return DESK_OK;
}

int32_t desk_surface_create(desk_conn_t* c, uint32_t w, uint32_t h,
        uint32_t flags, desk_surface_t* out) {
    return desk_surface_create_ex(c, w, h, DESK_FORMAT_ARGB8888, flags, out);
}

int32_t desk_surface_commit(desk_conn_t* c, desk_surface_t* s,
        const desk_rect_t* damage, uint32_t damage_count) {
    if (s == NULL || !s->used)
        return DESK_ERR_INVAL;
    if (damage_count > DESK_DAMAGE_MAX)
        return DESK_ERR_INVAL;
    desk_req_surface_commit_t req;
    memset(&req, 0, sizeof(req));
    req.surface_id = s->id;
    req.frame_id = ++s->frame_id;
    req.damage_count = damage_count;
    req.reserved = (s->bufs[1] != NULL) ? s->draw_idx : 0u;
    if (damage != NULL && damage_count > 0u)
        memcpy(req.damage, damage, damage_count * sizeof(desk_rect_t));
    int32_t st = desk_call(c, DESK_REQ_SURFACE_COMMIT, &req, sizeof(req), NULL, 0, NULL);
    if (st == DESK_OK && s->bufs[1] != NULL) {
        s->draw_idx ^= 1u;
        s->pixels = s->bufs[s->draw_idx];
    }
    return st;
}

int32_t desk_surface_destroy(desk_conn_t* c, desk_surface_t* s) {
    if (s == NULL || !s->used)
        return DESK_ERR_INVAL;
    desk_req_surface_destroy_t req;
    memset(&req, 0, sizeof(req));
    req.surface_id = s->id;
    int32_t st = desk_call(c, DESK_REQ_SURFACE_DESTROY, &req, sizeof(req), NULL, 0, NULL);
    uint32_t byte_sz = surface_byte_size(s->stride, s->height, s->format);
    if (s->bufs[0] != NULL)
        desk_tr_shm_detach(c != NULL ? c->tr : NULL, s->shm_id, s->bufs[0], byte_sz);
    if (s->bufs[1] != NULL)
        desk_tr_shm_detach(c != NULL ? c->tr : NULL, s->back_shm_id, s->bufs[1], byte_sz);
    s->bufs[0] = NULL;
    s->bufs[1] = NULL;
    s->pixels = NULL;
    s->used = false;
    return st;
}

int32_t desk_subsurface_create(desk_conn_t* c, int32_t parent_win_id,
        const desk_surface_t* s, int32_t x, int32_t y,
        uint32_t width, uint32_t height, int32_t z_order, uint32_t flags,
        int32_t* out_subsurf_id) {
    if (s == NULL || !s->used || out_subsurf_id == NULL)
        return DESK_ERR_INVAL;
    desk_req_subsurface_create_t req;
    memset(&req, 0, sizeof(req));
    req.parent_win_id = parent_win_id;
    req.surface_id = s->id;
    req.x = x;
    req.y = y;
    req.width = width;
    req.height = height;
    req.z_order = z_order;
    req.flags = flags;
    desk_rep_subsurface_create_t rep;
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_SUBSURFACE_CREATE, &req, sizeof(req),
            &rep, sizeof(rep), &rlen);
    if (st != DESK_OK)
        return st;
    if (rlen < sizeof(rep))
        return DESK_ERR_INVAL;
    *out_subsurf_id = rep.subsurf_id;
    return DESK_OK;
}

int32_t desk_subsurface_destroy(desk_conn_t* c, int32_t subsurf_id) {
    desk_req_subsurface_destroy_t req;
    memset(&req, 0, sizeof(req));
    req.subsurf_id = subsurf_id;
    return desk_call(c, DESK_REQ_SUBSURFACE_DESTROY, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_subsurface_set_rect(desk_conn_t* c, int32_t subsurf_id,
        int32_t x, int32_t y, uint32_t width, uint32_t height, uint32_t flags) {
    desk_req_subsurface_set_rect_t req;
    memset(&req, 0, sizeof(req));
    req.subsurf_id = subsurf_id;
    req.x = x;
    req.y = y;
    req.width = width;
    req.height = height;
    req.flags = flags;
    return desk_call(c, DESK_REQ_SUBSURFACE_SET_RECT, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_subsurface_set_surface(desk_conn_t* c, int32_t subsurf_id,
        int32_t surface_id) {
    desk_req_subsurface_set_surface_t req;
    memset(&req, 0, sizeof(req));
    req.subsurf_id = subsurf_id;
    req.surface_id = surface_id;
    return desk_call(c, DESK_REQ_SUBSURFACE_SET_SURFACE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_query_gpu(desk_conn_t* c, desk_rep_query_gpu_t* out) {
    if (out == NULL)
        return DESK_ERR_INVAL;
    desk_req_query_gpu_t req;
    memset(&req, 0, sizeof(req));
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_QUERY_GPU, &req, sizeof(req),
            out, sizeof(*out), &rlen);
    if (st == DESK_OK && rlen < sizeof(*out))
        return DESK_ERR_INVAL;
    return st;
}

int32_t desk_win_create(desk_conn_t* c, const desk_surface_t* s,
        uint32_t type, uint32_t flags, int32_t x, int32_t y,
        const char* title, const char* app_id,
        desk_win_configure_t* out_conf) {
    if (s == NULL || !s->used)
        return DESK_ERR_INVAL;
    desk_req_win_create_t req;
    memset(&req, 0, sizeof(req));
    req.surface_id = s->id;
    req.type = type;
    req.flags = flags;
    req.x = x;
    req.y = y;
    if (title != NULL)
        strncpy(req.title, title, DESK_MAX_TITLE - 1);
    if (app_id != NULL)
        strncpy(req.app_id, app_id, DESK_MAX_APP_ID - 1);
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_WIN_CREATE, &req, sizeof(req),
            out_conf, sizeof(desk_win_configure_t), &rlen);
    if (st == DESK_OK && rlen < sizeof(desk_win_configure_t))
        return DESK_ERR_INVAL;
    return st;
}

int32_t desk_win_destroy(desk_conn_t* c, int32_t win_id) {
    desk_req_win_destroy_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    return desk_call(c, DESK_REQ_WIN_DESTROY, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_show_ex(desk_conn_t* c, int32_t win_id, uint32_t mode) {
    desk_req_win_show_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.show = mode;
    return desk_call(c, DESK_REQ_WIN_SHOW, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_show(desk_conn_t* c, int32_t win_id, bool show) {
    return desk_win_show_ex(c, win_id, show ? DESK_WIN_SHOW_NORMAL : DESK_WIN_SHOW_HIDE);
}

int32_t desk_win_set_title(desk_conn_t* c, int32_t win_id, const char* title) {
    desk_req_win_set_title_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    if (title != NULL)
        strncpy(req.title, title, DESK_MAX_TITLE - 1);
    return desk_call(c, DESK_REQ_WIN_SET_TITLE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_flags(desk_conn_t* c, int32_t win_id, uint32_t flags) {
    desk_req_win_set_flags_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.flags = flags;
    return desk_call(c, DESK_REQ_WIN_SET_FLAGS, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_state(desk_conn_t* c, int32_t win_id, uint32_t state) {
    desk_req_win_set_state_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.state = state;
    return desk_call(c, DESK_REQ_WIN_SET_STATE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_surface(desk_conn_t* c, int32_t win_id, int32_t surface_id) {
    desk_req_win_set_surface_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.surface_id = surface_id;
    return desk_call(c, DESK_REQ_WIN_SET_SURFACE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_raise(desk_conn_t* c, int32_t win_id) {
    desk_req_win_raise_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    return desk_call(c, DESK_REQ_WIN_RAISE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_request_focus(desk_conn_t* c, int32_t win_id) {
    desk_req_win_request_focus_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    return desk_call(c, DESK_REQ_WIN_REQUEST_FOCUS, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_cursor(desk_conn_t* c, int32_t win_id, uint32_t cursor_id) {
    desk_req_win_set_cursor_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.cursor_id = cursor_id;
    return desk_call(c, DESK_REQ_WIN_SET_CURSOR, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_list(desk_conn_t* c, uint32_t start, uint32_t max_count,
        uint32_t filter, desk_win_info_t* out, uint32_t out_cap, uint32_t* total) {
    if (c == NULL)
        return DESK_ERR_INVAL;
    if (total != NULL)
        *total = 0;
    desk_req_win_list_t req;
    memset(&req, 0, sizeof(req));
    req.start_index = (start > 0x7FFFFFFFu) ? 0x7FFFFFFF : (int32_t)start;
    req.max_count = max_count > DESK_WIN_LIST_MAX_COUNT ? DESK_WIN_LIST_MAX_COUNT : max_count;
    req.filter = filter;

    uint32_t cap = (uint32_t)sizeof(desk_rep_win_list_t) +
            DESK_WIN_LIST_MAX_COUNT * (uint32_t)sizeof(desk_win_info_t);
    unsigned char* buf = (unsigned char*)calloc(1, cap);
    if (buf == NULL)
        return DESK_ERR_NOMEM;
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_WIN_LIST, &req, sizeof(req), buf, cap, &rlen);
    if (st == DESK_OK) {
        desk_rep_win_list_t rep;
        if (rlen < sizeof(rep)) {
            st = DESK_ERR_INVAL;
        } else {
            memcpy(&rep, buf, sizeof(rep));
            uint32_t n = rep.count;
            if ((uint64_t)sizeof(rep) + (uint64_t)n * sizeof(desk_win_info_t) > (uint64_t)rlen)
                n = (rlen - (uint32_t)sizeof(rep)) / (uint32_t)sizeof(desk_win_info_t);
            if (n > out_cap)
                n = out_cap;
            if (out != NULL && n > 0u)
                memcpy(out, buf + sizeof(rep), (size_t)n * sizeof(desk_win_info_t));
            if (total != NULL)
                *total = rep.total;
        }
    }
    free(buf);
    return st;
}

int32_t desk_win_subscribe(desk_conn_t* c, bool enable, uint32_t filter) {
    desk_req_win_subscribe_t req;
    memset(&req, 0, sizeof(req));
    req.enable = enable ? 1u : 0u;
    req.filter = filter;
    return desk_call(c, DESK_REQ_WIN_SUBSCRIBE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_get_text(desk_conn_t* c, int32_t win_id, uint32_t field,
        char* out, uint32_t out_cap, uint32_t* out_len) {
    if (out != NULL && out_cap > 0u)
        out[0] = 0;
    if (out_len != NULL)
        *out_len = 0;
    desk_req_win_get_text_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.field = field;

    uint32_t cap = (uint32_t)sizeof(desk_rep_win_text_t) + DESK_MAX_TITLE;
    unsigned char* buf = (unsigned char*)calloc(1, cap);
    if (buf == NULL)
        return DESK_ERR_NOMEM;
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_WIN_GET_TEXT, &req, sizeof(req), buf, cap, &rlen);
    if (st == DESK_OK) {
        desk_rep_win_text_t rep;
        if (rlen < sizeof(rep)) {
            st = DESK_ERR_INVAL;
        } else {
            memcpy(&rep, buf, sizeof(rep));
            uint32_t avail = rlen - (uint32_t)sizeof(rep);
            uint32_t n = rep.len < avail ? rep.len : avail;
            if (out_len != NULL)
                *out_len = n;
            if (out != NULL && out_cap > 0u) {
                uint32_t copy = n < out_cap - 1u ? n : out_cap - 1u;
                if (copy > 0u)
                    memcpy(out, buf + sizeof(rep), copy);
                out[copy] = 0;
            }
        }
    }
    free(buf);
    return st;
}

int32_t desk_win_activate(desk_conn_t* c, int32_t win_id) {
    desk_req_win_activate_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    return desk_call(c, DESK_REQ_WIN_ACTIVATE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_request_close(desk_conn_t* c, int32_t win_id) {
    desk_req_win_request_close_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.reason = DESK_WIN_CLOSE_WM;
    return desk_call(c, DESK_REQ_WIN_REQUEST_CLOSE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_geometry(desk_conn_t* c, int32_t win_id,
        int32_t x, int32_t y, int32_t w, int32_t h) {
    desk_req_win_set_geometry_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.x = x;
    req.y = y;
    req.width = w;
    req.height = h;
    return desk_call(c, DESK_REQ_WIN_SET_GEOMETRY, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_strut(desk_conn_t* c, int32_t win_id,
        uint32_t edge, int32_t size) {
    desk_req_win_set_strut_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.edge = edge;
    req.size = size;
    return desk_call(c, DESK_REQ_WIN_SET_STRUT, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_parent(desk_conn_t* c, int32_t win_id,
        int32_t parent_win_id, uint32_t flags) {
    desk_req_win_set_parent_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.parent_win_id = parent_win_id;
    req.flags = flags;
    return desk_call(c, DESK_REQ_WIN_SET_PARENT, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_interactive_move(desk_conn_t* c, int32_t win_id) {
    desk_req_win_interactive_move_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    return desk_call(c, DESK_REQ_WIN_INTERACTIVE_MOVE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_interactive_resize(desk_conn_t* c, int32_t win_id, uint32_t edges) {
    desk_req_win_interactive_resize_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.edges = edges;
    return desk_call(c, DESK_REQ_WIN_INTERACTIVE_RESIZE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_pointer_grab(desk_conn_t* c, int32_t win_id, bool enable) {
    desk_req_pointer_grab_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.enable = enable ? 1u : 0u;
    return desk_call(c, DESK_REQ_POINTER_GRAB, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_pointer_lock(desk_conn_t* c, int32_t win_id, bool enable) {
    desk_req_pointer_lock_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.enable = enable ? 1u : 0u;
    return desk_call(c, DESK_REQ_POINTER_LOCK, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_pointer_warp(desk_conn_t* c, int32_t x, int32_t y) {
    desk_req_pointer_warp_t req;
    memset(&req, 0, sizeof(req));
    req.x = x;
    req.y = y;
    return desk_call(c, DESK_REQ_POINTER_WARP, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_key_grab(desk_conn_t* c, uint32_t keycode, uint32_t modifiers,
        bool enable, uint32_t grab_id) {
    desk_req_key_grab_t req;
    memset(&req, 0, sizeof(req));
    req.keycode = keycode;
    req.modifiers = modifiers;
    req.enable = enable ? 1u : 0u;
    req.grab_id = grab_id;
    return desk_call(c, DESK_REQ_KEY_GRAB, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_gesture_grab(desk_conn_t* c, uint32_t kind, uint32_t fingers,
        bool enable, uint32_t grab_id) {
    desk_req_gesture_grab_t req;
    memset(&req, 0, sizeof(req));
    req.kind = kind;
    req.fingers = fingers;
    req.enable = enable ? 1u : 0u;
    req.grab_id = grab_id;
    return desk_call(c, DESK_REQ_GESTURE_GRAB, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_gesture_handoff(desk_conn_t* c, int32_t win_id, uint32_t kind,
        int32_t start_x, int32_t start_y) {
    desk_req_gesture_handoff_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.kind = kind;
    req.start_x = start_x;
    req.start_y = start_y;
    return desk_call(c, DESK_REQ_GESTURE_HANDOFF, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_clipboard_set(desk_conn_t* c, const char* mime,
        const void* data, uint32_t data_len) {
    if (mime == NULL)
        return DESK_ERR_INVAL;
    uint32_t mime_len = (uint32_t)strlen(mime);
    uint32_t payload = (uint32_t)sizeof(desk_req_clipboard_set_t) + mime_len + data_len;
    if (payload > DESK_MAX_MSG_SIZE - DESK_MSG_HEADER_SIZE)
        return DESK_ERR_TOOBIG;
    if (payload < (uint32_t)sizeof(desk_req_clipboard_set_t) + mime_len)
        return DESK_ERR_INVAL;
    if (mime_len + data_len > DESK_MAX_CLIPBOARD)
        return DESK_ERR_TOOBIG;

    unsigned char* buf = (unsigned char*)calloc(1, payload);
    if (buf == NULL)
        return DESK_ERR_NOMEM;
    desk_req_clipboard_set_t* req = (desk_req_clipboard_set_t*)buf;
    req->mime_len = mime_len;
    req->data_len = data_len;
    unsigned char* p = buf + sizeof(desk_req_clipboard_set_t);
    memcpy(p, mime, mime_len);
    if (data != NULL && data_len > 0u)
        memcpy(p + mime_len, data, data_len);

    int32_t st = desk_call_internal(c, DESK_REQ_CLIPBOARD_SET, DESK_MSG_FLAG_VARIABLE,
            buf, payload, NULL, 0, NULL, NULL, 0, NULL);
    free(buf);
    return st;
}

int32_t desk_clipboard_get(desk_conn_t* c, const char* mime,
        void* out_data, uint32_t cap, uint32_t* out_len) {
    if (mime == NULL || out_len == NULL)
        return DESK_ERR_INVAL;
    uint32_t mime_len = (uint32_t)strlen(mime);
    uint32_t payload = (uint32_t)sizeof(desk_req_clipboard_get_t) + mime_len;
    if (payload > DESK_MAX_MSG_SIZE - DESK_MSG_HEADER_SIZE)
        return DESK_ERR_TOOBIG;

    unsigned char* req_buf = (unsigned char*)calloc(1, payload);
    if (req_buf == NULL)
        return DESK_ERR_NOMEM;
    ((desk_req_clipboard_get_t*)req_buf)->mime_len = mime_len;
    memcpy(req_buf + sizeof(desk_req_clipboard_get_t), mime, mime_len);

    uint32_t rcap = DESK_MAX_MSG_SIZE - DESK_MSG_HEADER_SIZE;
    unsigned char* rep_buf = (unsigned char*)malloc(rcap);
    if (rep_buf == NULL) {
        free(req_buf);
        return DESK_ERR_NOMEM;
    }
    uint32_t rlen = 0;
    int32_t st = desk_call_internal(c, DESK_REQ_CLIPBOARD_GET, DESK_MSG_FLAG_VARIABLE,
            req_buf, payload, rep_buf, rcap, &rlen, NULL, 0, NULL);
    free(req_buf);
    if (st == DESK_OK) {
        if (rlen < sizeof(desk_rep_clipboard_get_t)) {
            st = DESK_ERR_INVAL;
        } else {
            desk_rep_clipboard_get_t rep;
            memcpy(&rep, rep_buf, sizeof(rep));
            uint32_t off = (uint32_t)sizeof(rep) + rep.mime_len;
            uint32_t avail = (off <= rlen) ? (rlen - off) : 0u;
            uint32_t actual = rep.data_len < avail ? rep.data_len : avail;
            uint32_t copy = actual < cap ? actual : cap;
            if (copy > 0u && out_data != NULL)
                memcpy(out_data, rep_buf + off, copy);
            *out_len = rep.data_len;
        }
    }
    free(rep_buf);
    return st;
}

int32_t desk_dnd_start(desk_conn_t* c, int32_t win_id, uint32_t actions,
        uint32_t flags, const void* data, uint32_t data_len) {
    if (c == NULL)
        return DESK_ERR_INVAL;
    if (data_len > DESK_MAX_DND_INLINE)
        return DESK_ERR_TOOBIG;
    uint32_t payload = (uint32_t)sizeof(desk_req_dnd_start_t) + data_len;
    unsigned char* buf = (unsigned char*)calloc(1, payload);
    if (buf == NULL)
        return DESK_ERR_NOMEM;
    desk_req_dnd_start_t* req = (desk_req_dnd_start_t*)buf;
    req->win_id = win_id;
    req->actions = actions;
    req->flags = flags;
    req->data_len = data_len;
    if (data != NULL && data_len > 0u)
        memcpy(buf + sizeof(desk_req_dnd_start_t), data, data_len);

    int32_t st = desk_call_internal(c, DESK_REQ_DND_START, DESK_MSG_FLAG_VARIABLE,
            buf, payload, NULL, 0, NULL, NULL, 0, NULL);
    free(buf);
    return st;
}

int32_t desk_text_input_state(desk_conn_t* c, int32_t win_id, bool active,
        uint32_t purpose, int32_t cx, int32_t cy, int32_t cw, int32_t ch) {
    desk_req_text_input_state_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.active = active ? 1u : 0u;
    req.purpose = purpose;
    req.cursor_x = cx;
    req.cursor_y = cy;
    req.cursor_w = cw;
    req.cursor_h = ch;
    return desk_call(c, DESK_REQ_TEXT_INPUT_STATE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_ime_commit(desk_conn_t* c, int32_t win_id,
        const char* text, uint32_t len) {
    if (len > DESK_MAX_TEXT_INPUT)
        return DESK_ERR_TOOBIG;
    desk_req_ime_commit_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.len = len;
    if (text != NULL && len > 0u)
        memcpy(req.text, text, len);
    return desk_call(c, DESK_REQ_IME_COMMIT, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_ime_preedit(desk_conn_t* c, int32_t win_id,
        const char* text, uint32_t len, int32_t cursor_begin, int32_t cursor_end) {
    if (len > DESK_MAX_IME_PREEDIT)
        return DESK_ERR_TOOBIG;
    desk_req_ime_preedit_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.len = len;
    req.cursor_begin = cursor_begin;
    req.cursor_end = cursor_end;
    if (text != NULL && len > 0u)
        memcpy(req.text, text, len);
    return desk_call(c, DESK_REQ_IME_PREEDIT, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_ime_set_active(desk_conn_t* c, bool active, uint32_t flags) {
    desk_req_ime_set_active_t req;
    memset(&req, 0, sizeof(req));
    req.active = active ? 1u : 0u;
    req.flags = flags;
    return desk_call(c, DESK_REQ_IME_SET_ACTIVE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_notify(desk_conn_t* c, uint32_t flags,
        const char* title, const char* body, uint32_t* out_id) {
    uint32_t tl = title != NULL ? (uint32_t)strlen(title) : 0u;
    uint32_t bl = body != NULL ? (uint32_t)strlen(body) : 0u;
    uint32_t payload = (uint32_t)sizeof(desk_req_notify_t) + tl + bl;
    if (payload > DESK_MAX_MSG_SIZE - DESK_MSG_HEADER_SIZE)
        return DESK_ERR_TOOBIG;
    unsigned char* buf = (unsigned char*)calloc(1, payload);
    if (buf == NULL)
        return DESK_ERR_NOMEM;
    desk_req_notify_t* req = (desk_req_notify_t*)buf;
    req->flags = flags;
    req->title_len = tl;
    req->body_len = bl;
    unsigned char* p = buf + sizeof(desk_req_notify_t);
    if (tl > 0u) memcpy(p, title, tl);
    if (bl > 0u) memcpy(p + tl, body, bl);

    desk_rep_notify_t rep;
    uint32_t rlen = 0;
    int32_t st = desk_call_internal(c, DESK_REQ_NOTIFY, DESK_MSG_FLAG_VARIABLE,
            buf, payload, &rep, sizeof(rep), &rlen, NULL, 0, NULL);
    free(buf);
    if (st == DESK_OK && out_id != NULL && rlen >= sizeof(rep))
        *out_id = rep.notify_id;
    return st;
}

int32_t desk_set_display_power(desk_conn_t* c, uint32_t index, uint32_t power_state) {
    desk_req_set_display_power_t req;
    memset(&req, 0, sizeof(req));
    req.display_index = index;
    req.power_state = power_state;
    return desk_call(c, DESK_REQ_SET_DISPLAY_POWER, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_ack_configure(desk_conn_t* c, int32_t win_id, uint32_t epoch) {
    desk_req_win_ack_configure_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.epoch = epoch;
    return desk_call(c, DESK_REQ_WIN_ACK_CONFIGURE, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_size_hints(desk_conn_t* c, int32_t win_id,
        int32_t min_w, int32_t min_h, int32_t max_w, int32_t max_h,
        int32_t step_w, int32_t step_h) {
    desk_req_win_set_size_hints_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.min_w = min_w;
    req.min_h = min_h;
    req.max_w = max_w;
    req.max_h = max_h;
    req.step_w = step_w;
    req.step_h = step_h;
    return desk_call(c, DESK_REQ_WIN_SET_SIZE_HINTS, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_backdrop(desk_conn_t* c, int32_t win_id,
        uint32_t style, uint32_t radius, uint32_t tint_argb, uint32_t corner_radius) {
    desk_req_win_set_backdrop_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.style = style;
    req.radius = radius;
    req.tint_argb = tint_argb;
    req.corner_radius = corner_radius;
    return desk_call(c, DESK_REQ_WIN_SET_BACKDROP, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_regions(desk_conn_t* c, int32_t win_id, uint32_t flags,
        const desk_rect_t* opaque, uint32_t opaque_count,
        const desk_rect_t* input, uint32_t input_count) {
    if (opaque_count > DESK_REGION_MAX || input_count > DESK_REGION_MAX)
        return DESK_ERR_INVAL;
    desk_req_win_set_regions_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.flags = flags;
    req.opaque_count = opaque_count;
    req.input_count = input_count;
    if (opaque != NULL && opaque_count > 0u)
        memcpy(req.opaque, opaque, opaque_count * sizeof(desk_rect_t));
    if (input != NULL && input_count > 0u)
        memcpy(req.input, input, input_count * sizeof(desk_rect_t));
    return desk_call(c, DESK_REQ_WIN_SET_REGIONS, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_transform(desk_conn_t* c, int32_t win_id, uint32_t flags,
        int32_t tx, int32_t ty, int32_t scale_x, int32_t scale_y,
        uint32_t opacity, uint32_t duration_ms) {
    desk_req_win_set_transform_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    req.flags = flags;
    req.tx = tx;
    req.ty = ty;
    req.scale_x = scale_x;
    req.scale_y = scale_y;
    req.opacity = opacity;
    req.duration_ms = duration_ms;
    return desk_call(c, DESK_REQ_WIN_SET_TRANSFORM, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_inject_input(desk_conn_t* c, uint32_t kind, uint32_t flags,
        int32_t a, int32_t b, int32_t c_arg, int32_t d_arg) {
    desk_req_inject_input_t req;
    memset(&req, 0, sizeof(req));
    req.kind = kind;
    req.flags = flags;
    req.a = a;
    req.b = b;
    req.c = c_arg;
    req.d = d_arg;
    return desk_call(c, DESK_REQ_INJECT_INPUT, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_capture_frame(desk_conn_t* c, int32_t target_win_id,
        uint32_t display_index, uint32_t flags, uint32_t max_w, uint32_t max_h,
        desk_rep_capture_frame_t* out) {
    if (c == NULL || out == NULL)
        return DESK_ERR_INVAL;
    if (c->cap_fd >= 0) {
        desk_tr_close_fd(c->cap_fd);
        c->cap_fd = -1;
        c->cap_fd_shm_id = -1;
    }
    desk_req_capture_frame_t req;
    memset(&req, 0, sizeof(req));
    req.target_win_id = target_win_id;
    req.display_index = display_index;
    req.flags = flags;
    req.max_w = max_w;
    req.max_h = max_h;
    uint32_t rlen = 0;
    int fds[DESK_TRANSPORT_MAX_FDS];
    int nfds = 0;
    int32_t st = desk_call_internal(c, DESK_REQ_CAPTURE_FRAME, 0u,
            &req, sizeof(req), out, sizeof(*out), &rlen,
            fds, (int)DESK_TRANSPORT_MAX_FDS, &nfds);
    if (st == DESK_OK && rlen < sizeof(*out)) {
        for (int i = 0; i < nfds; i++) desk_tr_close_fd(fds[i]);
        return -100;
    }
    if (st == DESK_OK && nfds >= 1) {
        c->cap_fd = fds[0];
        c->cap_fd_shm_id = out->shm_id;
        for (int i = 1; i < nfds; i++) desk_tr_close_fd(fds[i]);
    } else {
        for (int i = 0; i < nfds; i++) desk_tr_close_fd(fds[i]);
    }
    return st;
}

void* desk_capture_map(desk_conn_t* c, const desk_rep_capture_frame_t* rep) {
    if (c == NULL || rep == NULL || rep->shm_id <= 0 || rep->stride == 0u || rep->height == 0u)
        return NULL;
    int fd = -1;
    if (c->cap_fd >= 0 && c->cap_fd_shm_id == rep->shm_id) {
        fd = c->cap_fd;
        c->cap_fd = -1;
        c->cap_fd_shm_id = -1;
    }
    uint32_t sz = rep->stride * rep->height;
    void* p = desk_tr_shm_attach(c->tr, rep->shm_id, fd, sz);
    if (p == NULL && fd >= 0)
        desk_tr_close_fd(fd);
    return p;
}

void desk_capture_unmap(desk_conn_t* c, void* ptr, uint32_t size) {
    if (ptr == NULL) return;
    desk_tr_shm_detach(c != NULL ? c->tr : NULL, -1, ptr, size);
}

int32_t desk_set_theme(desk_conn_t* c, uint32_t flags, const char* theme_name,
        uint32_t color_scheme, uint32_t accent_argb) {
    desk_req_set_theme_t req;
    memset(&req, 0, sizeof(req));
    req.flags = flags;
    req.color_scheme = color_scheme;
    req.accent_argb = accent_argb;
    if (theme_name != NULL && theme_name[0] != '\0')
        strncpy(req.theme_name, theme_name, sizeof(req.theme_name) - 1u);
    return desk_call(c, DESK_REQ_SET_THEME, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_get_theme(desk_conn_t* c, desk_rep_get_theme_t* out) {
    if (out == NULL)
        return DESK_ERR_INVAL;
    desk_req_get_theme_t req;
    memset(&req, 0, sizeof(req));
    uint32_t rlen = 0;
    int32_t st = desk_call(c, DESK_REQ_GET_THEME, &req, sizeof(req),
            out, sizeof(*out), &rlen);
    if (st == DESK_OK && rlen < sizeof(*out))
        return -100;
    return st;
}

int32_t desk_set_insets(desk_conn_t* c, uint32_t display_index, uint32_t flags,
        int32_t safe_top, int32_t safe_bottom, int32_t safe_left, int32_t safe_right,
        int32_t keyboard_height, uint32_t keyboard_anim_ms) {
    desk_req_set_insets_t req;
    memset(&req, 0, sizeof(req));
    req.display_index = display_index;
    req.flags = flags;
    req.safe_top = safe_top;
    req.safe_bottom = safe_bottom;
    req.safe_left = safe_left;
    req.safe_right = safe_right;
    req.keyboard_height = keyboard_height;
    req.keyboard_anim_ms = keyboard_anim_ms;
    return desk_call(c, DESK_REQ_SET_INSETS, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_set_wm_policy(desk_conn_t* c, uint32_t mode, uint32_t flags,
        const desk_rect_t* min_target) {
    desk_req_set_wm_policy_t req;
    memset(&req, 0, sizeof(req));
    req.mode = mode;
    req.flags = flags;
    if (min_target != NULL)
        req.min_target = *min_target;
    return desk_call(c, DESK_REQ_SET_WM_POLICY, &req, sizeof(req), NULL, 0, NULL);
}

int32_t desk_win_set_min_target(desk_conn_t* c, int32_t win_id,
        const desk_rect_t* rect) {
    desk_req_win_set_min_target_t req;
    memset(&req, 0, sizeof(req));
    req.win_id = win_id;
    if (rect != NULL)
        req.rect = *rect;
    return desk_call(c, DESK_REQ_WIN_SET_MIN_TARGET, &req, sizeof(req), NULL, 0, NULL);
}

bool desk_peek_event(desk_conn_t* c, desk_event_t* ev) {
    if (c == NULL || c->ring == NULL)
        return false;
    return desk_evt_ring_pop(c->ring, ev);
}

int desk_wait_event(desk_conn_t* c, desk_event_t* ev, int timeout_ms) {
    if (c == NULL || c->tr == NULL || ev == NULL || c->ring == NULL)
        return -1;
    return desk_tr_wait_event(c->tr, c->ring, ev, timeout_ms);
}
