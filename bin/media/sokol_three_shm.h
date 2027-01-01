/* sokol_three_shm.h — Zero-Copy Binary SHM Protocol: Three.js Core (NSH) -> libsokol.
 *
 * Allows any NSH app running genuine `three.core.js` (Three.js r184) inside
 * QuickJS-NG to upload `THREE.BufferGeometry` meshes once (cached by meshId)
 * and stream `THREE.Scene` world transforms, camera, lights, and materials at
 * 60-120 FPS to `/bin/desk-sokol3d` without JSON serialization or /tmp churn.
 */
#ifndef SOKOL_THREE_SHM_H
#define SOKOL_THREE_SHM_H

#include <stdint.h>

#define EWOK_THREE_SHM_MAGIC    0x35445448u /* HTD5: expanded frame slots */
#define EWOK_THREE_SHM_SIZE     (2u * 1024u * 1024u) /* 2 MiB */
#define EWOK_THREE_MAX_MESHES   128u
#define EWOK_THREE_MAX_VERTS    16384u
#define EWOK_THREE_MAX_INDICES  49152u
#define EWOK_THREE_MAX_NODES    2048u
#define EWOK_THREE_MAX_LIGHTS   4u

/* Node material flags */
#define EWOK_THREE_FLAG_DOUBLE_SIDED  (1u << 0)
#define EWOK_THREE_FLAG_VERTEX_COLOR  (1u << 1)
#define EWOK_THREE_FLAG_CAST          (1u << 2)
#define EWOK_THREE_FLAG_RECEIVE       (1u << 3)
#define EWOK_THREE_FLAG_LINEAR        (1u << 4)
#define EWOK_THREE_FLAG_ADDITIVE      (1u << 5)
#define EWOK_THREE_FLAG_BLEND         (1u << 6)
#define EWOK_THREE_FLAG_FLAT          (1u << 7)

typedef struct {
    uint32_t enabled;
    float    dir[3];
    float    color[3];
    float    intensity;
} ewok_three_light_t;

typedef struct {
    uint16_t mesh_id;
    uint8_t  shade;   /* ssc_shade_mode_t */
    uint8_t  flags;   /* EWOK_THREE_FLAG_* */
    float    matrix[16]; /* Column-major worldMatrix matching THREE.Matrix4.elements */
    float    albedo[3];
    float    emissive[3];
    float    metallic;
    float    roughness;
    float    opacity;
} ewok_three_node_t;

_Static_assert(sizeof(ewok_three_node_t) == 104, "ThreeNodeC ABI");

typedef struct {
    float    cam_pos[3];
    float    cam_target[3];
    float    cam_up[3];
    float    fov_deg;
    float    znear;
    float    zfar;
    uint32_t bg_top_argb;
    uint32_t bg_bottom_argb;
    uint32_t show_grid;
    float    time_sec;
    float    ambient_sky[3];
    float    ambient_ground[3];
    ewok_three_light_t lights[EWOK_THREE_MAX_LIGHTS];
    uint32_t node_count;
    ewok_three_node_t nodes[EWOK_THREE_MAX_NODES];
} ewok_three_frame_t;

typedef struct {
    uint32_t magic;
    /* One-time mesh upload mailbox (JS writes, bumps mesh_seq; desk-sokol3d copies, sets mesh_ack). */
    volatile uint32_t mesh_seq;
    volatile uint32_t mesh_ack;
    uint32_t mesh_id;
    uint32_t vertex_count;
    uint32_t index_count;
    uint32_t has_colors;
    /* Lock-free double-buffered per-frame scene mailbox (JS writes frames[next & 1], bumps frame_seq). */
    volatile uint32_t frame_seq;
    volatile uint32_t frame_ack;
    ewok_three_frame_t frames[2];
    /* Packed mesh upload payload (~688 KiB). */
    float    pos[EWOK_THREE_MAX_VERTS * 3u];
    float    nrm[EWOK_THREE_MAX_VERTS * 3u];
    float    col[EWOK_THREE_MAX_VERTS * 3u];
    uint16_t idx[EWOK_THREE_MAX_INDICES];
} ewok_three_shm_t;

_Static_assert(sizeof(ewok_three_frame_t) == 220u + 104u * EWOK_THREE_MAX_NODES, "ThreeFrameC ABI");
_Static_assert(sizeof(ewok_three_shm_t) <= EWOK_THREE_SHM_SIZE, "Three SHM overflow");

#endif /* SOKOL_THREE_SHM_H */
