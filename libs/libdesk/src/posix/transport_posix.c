/* transport_posix.c — Portable POSIX AF_UNIX + SCM_RIGHTS transport for libdesk.
 *
 * Works unchanged across Linux (Unkernel, Alpine, Debian, Android), FreeBSD,
 * OpenBSD, and macOS:
 *   - Synchronous RPC frames travel as raw Desk Protocol v1.3 byte buffers
 *     (desk_msg_hdr_t + padded payload; hdr.size is the frame length).
 *   - Shared-memory handles (event ring, surfaces, capture frames) and the
 *     event-ring wakeup handle (Linux eventfd or portable pipe read-end) are
 *     delivered via SCM_RIGHTS ancillary FDs attached to the matching reply.
 */
#if defined(__linux__) && !defined(_GNU_SOURCE)
#define _GNU_SOURCE
#endif

#include "../transport_internal.h"
#include <desk_os/desk_os.h>

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

struct desk_transport {
    int                  sock_fd;
    int                  wake_fd;
    pthread_mutex_t      call_mu;
    desk_os_shm_t        ring_shm;
    desk_evt_ring_hdr_t* ring;
    uint32_t             ring_size;
    uint32_t             tr_seq;
};

static const char* resolve_socket_path(const char* endpoint) {
    if (endpoint != NULL && endpoint[0] != '\0' && strcmp(endpoint, DESK_DEV_PATH) != 0)
        return endpoint;
    const char* env = getenv(DESK_SOCK_ENV);
    if (env != NULL && env[0] != '\0')
        return env;
    return DESK_SOCK_PATH;
}

static void set_cloexec(int fd) {
    if (fd < 0) return;
    int fl = fcntl(fd, F_GETFD, 0);
    if (fl >= 0)
        (void)fcntl(fd, F_SETFD, fl | FD_CLOEXEC);
}

static int send_all(int fd, const unsigned char* buf, size_t len) {
    int flags = 0;
#ifdef MSG_NOSIGNAL
    flags |= MSG_NOSIGNAL;
#endif
    size_t off = 0;
    while (off < len) {
        ssize_t n = send(fd, buf + off, len - off, flags);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0) return -1;
        off += (size_t)n;
    }
    return 0;
}

static int recv_exact_with_fds(int sock_fd, unsigned char* buf, size_t len,
        int* out_fds, int max_fds, int* io_nfds) {
    int recv_flags = 0;
#ifdef MSG_CMSG_CLOEXEC
    recv_flags |= MSG_CMSG_CLOEXEC;
#endif
    size_t off = 0;
    while (off < len) {
        struct iovec iov;
        iov.iov_base = buf + off;
        iov.iov_len = len - off;

        union {
            struct cmsghdr align;
            unsigned char  bytes[CMSG_SPACE(sizeof(int) * DESK_TRANSPORT_MAX_FDS)];
        } cbuf;
        memset(&cbuf, 0, sizeof(cbuf));

        struct msghdr msg;
        memset(&msg, 0, sizeof(msg));
        msg.msg_iov = &iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cbuf.bytes;
        msg.msg_controllen = sizeof(cbuf.bytes);

        ssize_t n = recvmsg(sock_fd, &msg, recv_flags);
        if (n < 0) {
            if (errno == EINTR) continue;
            return -1;
        }
        if (n == 0)
            return -1;

        for (struct cmsghdr* cm = CMSG_FIRSTHDR(&msg); cm != NULL; cm = CMSG_NXTHDR(&msg, cm)) {
            if (cm->cmsg_level == SOL_SOCKET && cm->cmsg_type == SCM_RIGHTS) {
                size_t data_len = (size_t)(cm->cmsg_len - CMSG_LEN(0));
                int count = (int)(data_len / sizeof(int));
                const int* fds = (const int*)CMSG_DATA(cm);
                for (int i = 0; i < count; i++) {
                    int rfd = fds[i];
                    set_cloexec(rfd);
                    if (out_fds != NULL && io_nfds != NULL && *io_nfds < max_fds) {
                        out_fds[(*io_nfds)++] = rfd;
                    } else if (rfd >= 0) {
                        close(rfd);
                    }
                }
            }
        }
        off += (size_t)n;
    }
    return 0;
}

desk_transport_t* desk_tr_open(const char* endpoint) {
    const char* path = resolve_socket_path(endpoint);
    if (path == NULL || strlen(path) >= sizeof(((struct sockaddr_un*)0)->sun_path))
        return NULL;

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0)
        return NULL;
    set_cloexec(fd);
#ifdef SO_NOSIGPIPE
    {
        int one = 1;
        (void)setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof(one));
    }
#endif

    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    strncpy(addr.sun_path, path, sizeof(addr.sun_path) - 1u);

    while (connect(fd, (struct sockaddr*)&addr, sizeof(addr)) != 0) {
        if (errno == EINTR) continue;
        close(fd);
        return NULL;
    }

    desk_transport_t* tr = (desk_transport_t*)calloc(1, sizeof(*tr));
    if (tr == NULL) {
        close(fd);
        return NULL;
    }
    tr->sock_fd = fd;
    tr->wake_fd = -1;
    desk_os_shm_reset(&tr->ring_shm);
    pthread_mutex_init(&tr->call_mu, NULL);
    return tr;
}

void desk_tr_close(desk_transport_t* tr) {
    if (tr == NULL) return;
    desk_os_shm_detach(&tr->ring_shm);
    tr->ring = NULL;
    tr->ring_size = 0;
    if (tr->wake_fd >= 0) {
        close(tr->wake_fd);
        tr->wake_fd = -1;
    }
    if (tr->sock_fd >= 0) {
        close(tr->sock_fd);
        tr->sock_fd = -1;
    }
    pthread_mutex_destroy(&tr->call_mu);
    free(tr);
}

int desk_tr_call_raw(desk_transport_t* tr,
        const void* req_buf, uint32_t req_len,
        void* rep_buf, uint32_t rep_cap, uint32_t* out_rep_len,
        int* out_fds, int max_fds, int* out_nfds) {
    if (out_rep_len != NULL) *out_rep_len = 0;
    if (out_nfds != NULL) *out_nfds = 0;
    if (tr == NULL || tr->sock_fd < 0 || req_buf == NULL || req_len < DESK_MSG_HEADER_SIZE)
        return -1;

    pthread_mutex_lock(&tr->call_mu);

    if (send_all(tr->sock_fd, (const unsigned char*)req_buf, (size_t)req_len) != 0) {
        pthread_mutex_unlock(&tr->call_mu);
        return -1;
    }

    int nfds = 0;
    desk_msg_hdr_t hdr;
    if (recv_exact_with_fds(tr->sock_fd, (unsigned char*)&hdr, sizeof(hdr),
            out_fds, max_fds, &nfds) != 0) {
        for (int i = 0; i < nfds; i++) close(out_fds[i]);
        pthread_mutex_unlock(&tr->call_mu);
        return -1;
    }

    if (hdr.magic != DESK_MSG_MAGIC || hdr.size < DESK_MSG_HEADER_SIZE ||
            hdr.size > DESK_MAX_MSG_SIZE) {
        for (int i = 0; i < nfds; i++) close(out_fds[i]);
        pthread_mutex_unlock(&tr->call_mu);
        return -1;
    }

    uint32_t total = hdr.size;
    uint32_t rem = total - DESK_MSG_HEADER_SIZE;

    if (rep_buf != NULL && rep_cap >= DESK_MSG_HEADER_SIZE)
        memcpy(rep_buf, &hdr, DESK_MSG_HEADER_SIZE);

    if (rem > 0u) {
        if (rep_buf != NULL && rep_cap >= total) {
            if (recv_exact_with_fds(tr->sock_fd,
                    (unsigned char*)rep_buf + DESK_MSG_HEADER_SIZE,
                    (size_t)rem, out_fds, max_fds, &nfds) != 0) {
                for (int i = 0; i < nfds; i++) close(out_fds[i]);
                pthread_mutex_unlock(&tr->call_mu);
                return -1;
            }
        } else {
            /* Caller buffer smaller than reply: read into scratch and copy prefix. */
            unsigned char* tmp = (unsigned char*)malloc(rem);
            if (tmp == NULL) {
                for (int i = 0; i < nfds; i++) close(out_fds[i]);
                pthread_mutex_unlock(&tr->call_mu);
                return -1;
            }
            if (recv_exact_with_fds(tr->sock_fd, tmp, (size_t)rem,
                    out_fds, max_fds, &nfds) != 0) {
                free(tmp);
                for (int i = 0; i < nfds; i++) close(out_fds[i]);
                pthread_mutex_unlock(&tr->call_mu);
                return -1;
            }
            if (rep_buf != NULL && rep_cap > DESK_MSG_HEADER_SIZE) {
                uint32_t copy = rep_cap - DESK_MSG_HEADER_SIZE;
                if (copy > rem) copy = rem;
                memcpy((unsigned char*)rep_buf + DESK_MSG_HEADER_SIZE, tmp, copy);
            }
            free(tmp);
        }
    }

    pthread_mutex_unlock(&tr->call_mu);

    if (out_rep_len != NULL)
        *out_rep_len = (total < rep_cap) ? total : rep_cap;
    if (out_nfds != NULL)
        *out_nfds = nfds;
    return 0;
}

desk_evt_ring_hdr_t* desk_tr_attach_event_ring(desk_transport_t* tr,
        uint32_t* out_ring_size) {
    if (out_ring_size != NULL) *out_ring_size = 0;
    if (tr == NULL || tr->sock_fd < 0) return NULL;

    desk_msg_hdr_t req;
    desk_msg_hdr_init(&req, DESK_TRANSPORT_REQ_GET_EVT_RING, ++tr->tr_seq, DESK_MSG_HEADER_SIZE);

    unsigned char rep[DESK_MSG_HEADER_SIZE + sizeof(desk_evt_ring_info_t) + 16u];
    uint32_t rlen = 0;
    int fds[DESK_TRANSPORT_MAX_FDS];
    int nfds = 0;
    if (desk_tr_call_raw(tr, &req, sizeof(req), rep, (uint32_t)sizeof(rep),
            &rlen, fds, (int)DESK_TRANSPORT_MAX_FDS, &nfds) != 0)
        return NULL;

    desk_msg_hdr_t rhdr;
    memcpy(&rhdr, rep, sizeof(rhdr));
    if (rhdr.status != DESK_OK ||
            rlen < DESK_MSG_HEADER_SIZE + sizeof(desk_evt_ring_info_t) ||
            nfds < 1) {
        for (int i = 0; i < nfds; i++) close(fds[i]);
        return NULL;
    }

    desk_evt_ring_info_t info;
    memcpy(&info, rep + DESK_MSG_HEADER_SIZE, sizeof(info));
    if (info.ring_size < DESK_EVT_RING_BYTES(DESK_EVT_RING_MIN_SLOTS)) {
        for (int i = 0; i < nfds; i++) close(fds[i]);
        return NULL;
    }

    if (desk_os_shm_attach_fd(fds[0], info.shm_id, info.ring_size, &tr->ring_shm) != 0) {
        for (int i = 0; i < nfds; i++) close(fds[i]);
        return NULL;
    }
    if (nfds >= 2) {
        tr->wake_fd = fds[1];
        int fl = fcntl(tr->wake_fd, F_GETFL, 0);
        if (fl >= 0) (void)fcntl(tr->wake_fd, F_SETFL, fl | O_NONBLOCK);
    }
    for (int i = 2; i < nfds; i++)
        close(fds[i]);

    if (desk_evt_ring_check((desk_evt_ring_hdr_t*)tr->ring_shm.ptr, info.ring_size) != 0) {
        desk_os_shm_detach(&tr->ring_shm);
        if (tr->wake_fd >= 0) {
            close(tr->wake_fd);
            tr->wake_fd = -1;
        }
        return NULL;
    }

    tr->ring = (desk_evt_ring_hdr_t*)tr->ring_shm.ptr;
    tr->ring_size = info.ring_size;
    if (out_ring_size != NULL) *out_ring_size = info.ring_size;
    return tr->ring;
}

static void drain_wake_fd(int fd) {
    uint8_t sink[64];
    for (int i = 0; i < 16; i++) {
        ssize_t n = read(fd, sink, sizeof(sink));
        if (n <= 0) break;
    }
}

int desk_tr_wait_event(desk_transport_t* tr, desk_evt_ring_hdr_t* ring,
        desk_event_t* ev, int timeout_ms) {
    if (tr == NULL || ring == NULL || ev == NULL)
        return -1;
    if (desk_evt_ring_pop(ring, ev))
        return 1;
    if (timeout_ms == 0)
        return 0;

    if (tr->wake_fd >= 0) {
        drain_wake_fd(tr->wake_fd);
        if (desk_evt_ring_pop(ring, ev))
            return 1;

        struct pollfd pfds[2];
        pfds[0].fd = tr->wake_fd;
        pfds[0].events = POLLIN;
        pfds[0].revents = 0;
        pfds[1].fd = tr->sock_fd;
        pfds[1].events = POLLHUP | POLLERR;
        pfds[1].revents = 0;

        int pr = poll(pfds, 2, timeout_ms);
        if (pr > 0) {
            if (pfds[0].revents & POLLIN)
                drain_wake_fd(tr->wake_fd);
            if (desk_evt_ring_pop(ring, ev))
                return 1;
            if ((pfds[1].revents & (POLLHUP | POLLERR)) != 0 ||
                (pfds[0].revents & (POLLHUP | POLLERR)) != 0)
                return -1;
        }
    } else {
        desk_os_sleep_ms((uint32_t)(timeout_ms < 0 ? 10 : timeout_ms));
    }

    if (desk_evt_ring_pop(ring, ev))
        return 1;
    return 0;
}

void* desk_tr_shm_attach(desk_transport_t* tr, int32_t shm_id, int fd, uint32_t size) {
    (void)tr;
    desk_os_shm_t seg;
    if (fd >= 0) {
        if (desk_os_shm_attach_fd(fd, shm_id, size, &seg) == 0)
            return seg.ptr;
        return NULL;
    }
    if (desk_os_shm_attach_id(shm_id, size, &seg) == 0)
        return seg.ptr;
    return NULL;
}

void desk_tr_shm_detach(desk_transport_t* tr, int32_t shm_id, void* ptr, uint32_t size) {
    (void)tr;
    if (ptr == NULL || ptr == MAP_FAILED) return;
    desk_os_shm_t seg;
    seg.id = shm_id;
    seg.fd = -1;
    seg.size = size;
    seg.ptr = ptr;
    desk_os_shm_detach(&seg);
}

void desk_tr_close_fd(int fd) {
    if (fd >= 0)
        close(fd);
}
