/* transport_ewokos.c — EwokOS /dev/desk vdevice transport backend for libdesk. */
#include "../transport_internal.h"

#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/shm.h>
#include <unistd.h>

#include <ewoksys/proto.h>
#include <ewoksys/vfs.h>
#include <ewoksys/vfsc.h>

struct desk_transport {
    int                  fd;
    desk_evt_ring_hdr_t* ring;
    uint32_t             ring_size;
    uint32_t             evt_node;
};

desk_transport_t* desk_tr_open(const char* endpoint) {
    if (endpoint == NULL || endpoint[0] == '\0')
        endpoint = DESK_DEV_PATH;
    int fd = open(endpoint, O_RDWR);
    if (fd < 0)
        return NULL;
    desk_transport_t* tr = (desk_transport_t*)calloc(1, sizeof(*tr));
    if (tr == NULL) {
        close(fd);
        return NULL;
    }
    tr->fd = fd;
    return tr;
}

void desk_tr_close(desk_transport_t* tr) {
    if (tr == NULL) return;
    if (tr->ring != NULL) {
        shmdt(tr->ring);
        tr->ring = NULL;
    }
    if (tr->fd >= 0) {
        close(tr->fd);
        tr->fd = -1;
    }
    free(tr);
}

int desk_tr_call_raw(desk_transport_t* tr,
        const void* req_buf, uint32_t req_len,
        void* rep_buf, uint32_t rep_cap, uint32_t* out_rep_len,
        int* out_fds, int max_fds, int* out_nfds) {
    (void)out_fds;
    (void)max_fds;
    if (out_nfds != NULL) *out_nfds = 0;
    if (out_rep_len != NULL) *out_rep_len = 0;
    if (tr == NULL || tr->fd < 0 || req_buf == NULL || req_len < DESK_MSG_HEADER_SIZE)
        return -1;

    proto_t in, out;
    PF->init(&in)->add(&in, req_buf, req_len);
    PF->init(&out);
    int rc = vfs_fcntl(tr->fd, DESK_CNTL_CALL, &in, &out);
    PF->clear(&in);
    if (rc != 0) {
        PF->clear(&out);
        return -1;
    }

    int32_t sz = 0;
    void* data = proto_read(&out, &sz);
    if (data == NULL || sz < (int32_t)DESK_MSG_HEADER_SIZE) {
        PF->clear(&out);
        return -1;
    }
    uint32_t copy = ((uint32_t)sz < rep_cap) ? (uint32_t)sz : rep_cap;
    if (rep_buf != NULL && copy > 0u)
        memcpy(rep_buf, data, copy);
    if (out_rep_len != NULL)
        *out_rep_len = copy;
    PF->clear(&out);
    return 0;
}

desk_evt_ring_hdr_t* desk_tr_attach_event_ring(desk_transport_t* tr,
        uint32_t* out_ring_size) {
    if (out_ring_size != NULL) *out_ring_size = 0;
    if (tr == NULL || tr->fd < 0) return NULL;

    proto_t out;
    PF->init(&out);
    if (vfs_fcntl(tr->fd, DESK_CNTL_GET_EVT_RING, NULL, &out) == 0) {
        desk_evt_ring_info_t info;
        if (proto_read_to(&out, &info, sizeof(info)) == (int32_t)sizeof(info) &&
                info.shm_id > 0 &&
                info.ring_size >= DESK_EVT_RING_BYTES(DESK_EVT_RING_MIN_SLOTS)) {
            void* ring = shmat(info.shm_id, 0, 0);
            if (ring != NULL && ring != (void*)-1 &&
                    desk_evt_ring_check((desk_evt_ring_hdr_t*)ring, info.ring_size) == 0) {
                tr->ring = (desk_evt_ring_hdr_t*)ring;
                tr->ring_size = info.ring_size;
                tr->evt_node = info.evt_node;
                if (out_ring_size != NULL) *out_ring_size = info.ring_size;
            } else if (ring != NULL && ring != (void*)-1) {
                shmdt(ring);
            }
        }
    }
    PF->clear(&out);
    return tr->ring;
}

int desk_tr_wait_event(desk_transport_t* tr, desk_evt_ring_hdr_t* ring,
        desk_event_t* ev, int timeout_ms) {
    if (tr == NULL || ring == NULL || ev == NULL)
        return -1;
    if (desk_evt_ring_pop(ring, ev))
        return 1;
    if (timeout_ms == 0)
        return 0;

    if (tr->evt_node != 0) {
        vfs_clear_poll_events(tr->evt_node, VFS_EVT_RD);
        if (desk_evt_ring_pop(ring, ev))
            return 1;
        if (timeout_ms < 0) {
            vfs_block(tr->evt_node, VFS_EVT_RD);
        } else {
            vfs_block_by_node_timeout(tr->evt_node, VFS_EVT_RD,
                    (uint32_t)timeout_ms * 1000u);
        }
    } else {
        usleep((uint32_t)(timeout_ms < 0 ? 10 : timeout_ms) * 1000u);
    }
    if (desk_evt_ring_pop(ring, ev))
        return 1;
    return 0;
}

void* desk_tr_shm_attach(desk_transport_t* tr, int32_t shm_id, int fd, uint32_t size) {
    (void)tr;
    (void)fd;
    (void)size;
    if (shm_id <= 0) return NULL;
    void* p = shmat(shm_id, 0, 0);
    if (p == (void*)-1) return NULL;
    return p;
}

void desk_tr_shm_detach(desk_transport_t* tr, int32_t shm_id, void* ptr, uint32_t size) {
    (void)tr;
    (void)shm_id;
    (void)size;
    if (ptr != NULL && ptr != (void*)-1)
        shmdt(ptr);
}

void desk_tr_close_fd(int fd) {
    if (fd >= 0)
        close(fd);
}
