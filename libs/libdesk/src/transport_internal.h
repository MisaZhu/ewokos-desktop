/* transport_internal.h — Internal pluggable OS transport interface for libdesk.
 *
 * Every OS provides one implementation under libs/libdesk/src/<os>/:
 *   - ewokos/transport_ewokos.c : /dev/desk vdevice + shmat + vfs_block
 *   - posix/transport_posix.c   : AF_UNIX SOCK_STREAM + SCM_RIGHTS + poll()
 *   - future OSes               : add a new src/<os>/transport_<os>.c without
 *                                 modifying client.c or any protocol header.
 */
#ifndef DESK_LIBDESK_TRANSPORT_INTERNAL_H
#define DESK_LIBDESK_TRANSPORT_INTERNAL_H

#include <stdbool.h>
#include <stdint.h>
#include <desk/desk.h>

typedef struct desk_transport desk_transport_t;

/* Opens a connection to `endpoint` (NULL selects the OS default endpoint). */
desk_transport_t* desk_tr_open(const char* endpoint);

/* Closes the connection and unmaps any transport-owned event ring. */
void desk_tr_close(desk_transport_t* tr);

/* Delivers one complete wire request frame (`req_buf`, `req_len`) and reads
 * the wire reply frame into `rep_buf` (capacity `rep_cap`, writes `*out_rep_len`).
 * If the transport supports ancillary handle passing (e.g. POSIX SCM_RIGHTS),
 * up to `max_fds` received handles are stored in `out_fds` and `*out_nfds`.
 * Returns 0 on successful round-trip delivery, -1 on transport failure. */
int desk_tr_call_raw(desk_transport_t* tr,
        const void* req_buf, uint32_t req_len,
        void* rep_buf, uint32_t rep_cap, uint32_t* out_rep_len,
        int* out_fds, int max_fds, int* out_nfds);

/* Fetches and maps the per-connection shared-memory event ring after HELLO.
 * Returns a validated ring header pointer, or NULL on failure. */
desk_evt_ring_hdr_t* desk_tr_attach_event_ring(desk_transport_t* tr,
        uint32_t* out_ring_size);

/* Waits up to `timeout_ms` (0 = non-blocking, <0 = infinite) for an event
 * and pops it into `*ev`. Returns 1 if an event was popped, 0 on timeout,
 * -1 on error. */
int desk_tr_wait_event(desk_transport_t* tr, desk_evt_ring_hdr_t* ring,
        desk_event_t* ev, int timeout_ms);

/* Attaches/detaches a shared-memory pixel buffer returned by a protocol reply.
 * `fd` is >= 0 when supplied via SCM_RIGHTS, or -1 for ID-based attachment. */
void* desk_tr_shm_attach(desk_transport_t* tr, int32_t shm_id, int fd, uint32_t size);
void  desk_tr_shm_detach(desk_transport_t* tr, int32_t shm_id, void* ptr, uint32_t size);

/* Closes an unused ancillary handle returned by desk_tr_call_raw(). */
void desk_tr_close_fd(int fd);

#endif /* DESK_LIBDESK_TRANSPORT_INTERNAL_H */
