/* sokol3d-demo — Pure-C Interactive 3D Showcase & Capability Verifier for libsokol.
 *
 * Zero NSH / JS / HTML: demonstrates the complete native C API of libsokol
 * across all backends (Vulkan, Metal, WebGPU, GLES3, AArch64 NEON SW):
 *   Scene 0 (PBR + Shadows): Procedural sokol_shape meshes (torus knot, spheres,
 *           columns, textured floor), directional shadow map, PBR metallic/roughness,
 *           additive glow billboards & rune disc.
 *   Scene 1 (Shaders & FX):  Dynamic vertex wave field, holographic crystal,
 *           vortex/water/pool shader effects, wireframe overlay.
 *   Scene 2 (Skinning+TRS):  Multi-joint linear-blend skeletal skinning
 *           (ssc_sample_trs + ssc_joint_matrices + ssc_skin_mesh) with shadows.
 *   Scene 3 (BVH + LOD):     256-object 3D field with 3-tier distance LODs,
 *           BVH frustum culling (ssc_world_create/collect) & optional GPU
 *           compute + indirect culling (scene.gpu_culling).
 *
 * Build modes:
 *   - Native Desktop (EwokOS / Linux-Unkernel): opens a decorated, resizable
 *     libdesk + libdui window with mouse orbit/zoom, clickable HUD pills, and
 *     keyboard shortcuts.
 *   - Standalone / CLI (--verify, --screenshot <file.ppm>, or compiled with
 *     -DSOKOL3D_DEMO_STANDALONE): runs offscreen verification & benchmarks on
 *     macOS / Linux / EwokOS without requiring a running compositor.
 */
#include <math.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "sokol/sokol_desk.h"
#include "sokol/sokol_math.h"
#include "sokol/sokol_scene.h"
#include "sokol/sokol_world.h"

#if !defined(SOKOL3D_DEMO_STANDALONE)
#include <desk/client.h>
#include "dui/dui_draw.h"
#include "dui/font.h"
#include "gfx.h"
#endif

#define SCENE_COUNT    4
#define TEX_SIZE       64
#define SKIN_JOINTS    5
#define SKIN_SEGMENTS  20
#define SKIN_SIDES     12
#define BVH_GRID_N     24 /* 24x24 = 576 objects (triggers GPU compute indirect culling >= 256) */
#define BVH_OBJ_COUNT  (BVH_GRID_N * BVH_GRID_N)
#define TOOLBAR_H      36
#define STATUSBAR_H    28

typedef struct {
    int32_t x, y, w, h;
} ui_rect_t;

typedef struct {
    /* Procedural meshes */
    ssc_mesh_t m_knot;
    ssc_mesh_t m_sphere_hi;
    ssc_mesh_t m_sphere_mid;
    ssc_mesh_t m_sphere_lo;
    ssc_mesh_t m_box;
    ssc_mesh_t m_cyl;
    ssc_mesh_t m_torus;
    ssc_mesh_t m_floor;
    ssc_mesh_t m_quad;
    ssc_mesh_t m_crystal;
    ssc_mesh_t m_wave;

    /* Procedural texture (64x64 ARGB checkerboard + studio grid) */
    uint32_t      tex_pixels[TEX_SIZE * TEX_SIZE];
    ssc_texture_t floor_tex;

    /* Skeletal skinning data (Scene 2) */
    ssc_mesh_t    m_skin;
    ssc_vertex_t* skin_bind;
    ssc_weights_t* skin_weights;
    sm_mat4_t     skin_inv_bind[SKIN_JOINTS];
    int32_t       skin_parents[SKIN_JOINTS];
    ssc_trs_key_t skin_keys[3];

    /* BVH + 3-tier LOD world (Scene 3) */
    ssc_scene_t     bvh_source;
    ssc_world_t*    bvh_world;
    ssc_lod_level_t lod_levels[2];
    ssc_lod_chain_t lod_chains[BVH_OBJ_COUNT + 1];
    ssc_world_stats_t world_stats;

    /* Active render scene & state */
    ssc_scene_t     scene;
    sdesk_ctx_t*    ctx;
    sdesk_backend_info_t binfo;
    sdesk_hw_caps_t hwcaps;
    sdesk_frame_stats_t last_stats;

    int   scene_id;
    int   shade_override; /* 0=Auto, 1=PBR, 2=Wireframe, 3=Normals, 4=Hologram */
    int   light_preset;
    ssc_antialias_t aa;
    bool  gpu_culling;
    bool  paused;
    bool  auto_orbit;
    float yaw;
    float pitch;
    float dist;
    float time_sec;

    uint32_t view_w;
    uint32_t view_h;
    uint32_t fps;
    uint32_t fps_frames;
    uint64_t fps_t0_us;
} demo_t;

static const char* k_scene_names[SCENE_COUNT] = {
    "1:PBR+Shadow",
    "2:FX+Wave",
    "3:Skin+TRS",
    "4:BVH+LOD"
};

#if !defined(SOKOL3D_DEMO_STANDALONE)
static const char* k_shade_names[5] = {
    "Auto", "PBR", "Wire", "Norm", "Holo"
};

static const char* k_aa_names[3] = {
    "None", "Edge", "SSAA4x"
};
#endif

/* ---- Procedural asset builders ------------------------------------------- */

static void build_floor_texture(demo_t* d) {
    for (int y = 0; y < TEX_SIZE; ++y) {
        for (int x = 0; x < TEX_SIZE; ++x) {
            int cx = (x >> 3) & 1;
            int cy = (y >> 3) & 1;
            bool border = (x % 8 == 0) || (y % 8 == 0);
            uint32_t r, g, b;
            if (border) {
                r = 78; g = 104; b = 138;
            } else if ((cx ^ cy) == 0) {
                r = 46; g = 58; b = 78;
            } else {
                r = 62; g = 76; b = 100;
            }
            d->tex_pixels[y * TEX_SIZE + x] = 0xFF000000u | (r << 16) | (g << 8) | b;
        }
    }
    ssc_texture_bind(&d->floor_tex, d->tex_pixels, TEX_SIZE, TEX_SIZE);
}

static bool build_unit_quad(ssc_mesh_t* m) {
    ssc_mesh_init(m);
    if (!ssc_mesh_reserve(m, 4, 6)) return false;
    sm_vec3_t n = sm_v3(0.0f, 0.0f, 1.0f);
    uint16_t v0 = ssc_mesh_push_vertex(m, sm_v3(-0.5f, -0.5f, 0.0f), n, 0.0f, 0.0f, 1.0f, 1.0f, 1.0f);
    uint16_t v1 = ssc_mesh_push_vertex(m, sm_v3( 0.5f, -0.5f, 0.0f), n, 1.0f, 0.0f, 1.0f, 1.0f, 1.0f);
    uint16_t v2 = ssc_mesh_push_vertex(m, sm_v3( 0.5f,  0.5f, 0.0f), n, 1.0f, 1.0f, 1.0f, 1.0f, 1.0f);
    uint16_t v3 = ssc_mesh_push_vertex(m, sm_v3(-0.5f,  0.5f, 0.0f), n, 0.0f, 1.0f, 1.0f, 1.0f, 1.0f);
    return ssc_mesh_push_tri(m, v0, v1, v2) && ssc_mesh_push_tri(m, v0, v2, v3);
}

static bool build_skinned_pillar(demo_t* d) {
    const uint32_t rings = SKIN_SEGMENTS + 1u;
    const uint32_t vcount = rings * SKIN_SIDES;
    const uint32_t icount = SKIN_SEGMENTS * SKIN_SIDES * 6u;
    ssc_mesh_init(&d->m_skin);
    if (!ssc_mesh_reserve(&d->m_skin, vcount, icount)) return false;
    d->skin_bind = (ssc_vertex_t*)calloc(vcount, sizeof(ssc_vertex_t));
    d->skin_weights = (ssc_weights_t*)calloc(vcount, sizeof(ssc_weights_t));
    if (!d->skin_bind || !d->skin_weights) return false;

    const float total_h = 2.6f;
    for (uint32_t r = 0; r < rings; ++r) {
        float t = (float)r / (float)SKIN_SEGMENTS;
        float y = t * total_h;
        float rad = 0.42f * (1.0f - 0.55f * t) + 0.06f * sinf(t * SM_PI * 4.0f);
        float jf = t * (float)(SKIN_JOINTS - 1);
        uint16_t j0 = (uint16_t)jf;
        if (j0 >= SKIN_JOINTS - 1) j0 = SKIN_JOINTS - 2;
        uint16_t j1 = (uint16_t)(j0 + 1);
        float w1 = jf - (float)j0;
        if (w1 < 0.0f) w1 = 0.0f;
        if (w1 > 1.0f) w1 = 1.0f;
        float w0 = 1.0f - w1;

        for (uint32_t s = 0; s < SKIN_SIDES; ++s) {
            float ang = (float)s * (2.0f * SM_PI / (float)SKIN_SIDES);
            float ca = cosf(ang), sa = sinf(ang);
            sm_vec3_t pos = sm_v3(rad * ca, y, rad * sa);
            sm_vec3_t nrm = sm_v3_norm(sm_v3(ca, 0.18f, sa));
            float cr = 0.25f + 0.70f * t;
            float cg = 0.85f - 0.35f * t;
            float cb = 0.95f - 0.55f * t;
            uint16_t idx = ssc_mesh_push_vertex(&d->m_skin, pos, nrm,
                    (float)s / (float)SKIN_SIDES, t, cr, cg, cb);
            d->skin_bind[idx] = d->m_skin.vertices[idx];
            d->skin_weights[idx].joint[0] = j0;
            d->skin_weights[idx].joint[1] = j1;
            d->skin_weights[idx].weight[0] = w0;
            d->skin_weights[idx].weight[1] = w1;
        }
    }
    for (uint32_t r = 0; r < SKIN_SEGMENTS; ++r) {
        for (uint32_t s = 0; s < SKIN_SIDES; ++s) {
            uint32_t s1 = (s + 1u) % SKIN_SIDES;
            uint16_t a = (uint16_t)(r * SKIN_SIDES + s);
            uint16_t b = (uint16_t)(r * SKIN_SIDES + s1);
            uint16_t c = (uint16_t)((r + 1u) * SKIN_SIDES + s1);
            uint16_t e = (uint16_t)((r + 1u) * SKIN_SIDES + s);
            /* Outward-facing CCW winding */
            ssc_mesh_push_tri(&d->m_skin, a, c, b);
            ssc_mesh_push_tri(&d->m_skin, a, e, c);
        }
    }

    const float seg_h = total_h / (float)(SKIN_JOINTS - 1);
    for (int j = 0; j < SKIN_JOINTS; ++j) {
        d->skin_parents[j] = j - 1;
        d->skin_inv_bind[j] = sm_m4_translate(sm_v3(0.0f, -seg_h * (float)j, 0.0f));
    }

    /* Keyframed orbiting beacon TRS keys (loop over 0..4s) */
    d->skin_keys[0] = (ssc_trs_key_t){ 0.0f, sm_v3( 1.5f, 1.3f,  0.0f), sm_v3(0.0f, 0.0f, 0.0f), sm_v3(0.32f, 0.32f, 0.32f) };
    d->skin_keys[1] = (ssc_trs_key_t){ 2.0f, sm_v3(-1.5f, 2.0f,  0.6f), sm_v3(0.6f, 3.14f, 0.4f), sm_v3(0.46f, 0.46f, 0.46f) };
    d->skin_keys[2] = (ssc_trs_key_t){ 4.0f, sm_v3( 1.5f, 1.3f,  0.0f), sm_v3(0.0f, 6.28f, 0.0f), sm_v3(0.32f, 0.32f, 0.32f) };
    return true;
}

static bool build_bvh_world(demo_t* d) {
    ssc_scene_init(&d->bvh_source);
    if (!ssc_scene_reserve(&d->bvh_source, BVH_OBJ_COUNT + 4u)) return false;

    d->lod_levels[0] = (ssc_lod_level_t){ 6.5f, &d->m_sphere_mid };
    d->lod_levels[1] = (ssc_lod_level_t){ 11.5f, &d->m_sphere_lo };

    /* Floor */
    ssc_material_t fm = ssc_material_default();
    fm.albedo = sm_v3(0.85f, 0.90f, 0.96f);
    fm.roughness = 0.78f;
    fm.receive_shadow = true;
    fm.texture = &d->floor_tex;
    int fi = ssc_scene_add_node(&d->bvh_source, &d->m_floor, fm);
    if (fi >= 0) {
        d->bvh_source.nodes[fi].position = sm_v3(0.0f, -0.55f, 0.0f);
        d->bvh_source.nodes[fi].scale = sm_v3(3.8f, 1.0f, 3.8f);
        d->lod_chains[fi] = (ssc_lod_chain_t){ NULL, 0 };
    }

    /* 24x24 = 576 metallic/ceramic spheres with 3-tier distance LOD */
    const float spacing = 0.96f;
    const float half = 0.5f * (float)(BVH_GRID_N - 1) * spacing;
    for (int gz = 0; gz < BVH_GRID_N; ++gz) {
        for (int gx = 0; gx < BVH_GRID_N; ++gx) {
            float fx = (float)gx / (float)(BVH_GRID_N - 1);
            float fz = (float)gz / (float)(BVH_GRID_N - 1);
            ssc_material_t m = ssc_material_default();
            m.albedo = sm_v3(0.25f + 0.70f * fx, 0.35f + 0.55f * (1.0f - fz), 0.90f - 0.55f * fx);
            m.metallic = ((gx + gz) & 1) ? 0.75f : 0.15f;
            m.roughness = ((gx + gz) & 1) ? 0.25f : 0.55f;
            m.cast_shadow = (gx >= 9 && gx <= 14 && gz >= 9 && gz <= 14);
            m.receive_shadow = true;
            int ni = ssc_scene_add_node(&d->bvh_source, &d->m_sphere_hi, m);
            if (ni >= 0) {
                float px = (float)gx * spacing - half;
                float pz = (float)gz * spacing - half;
                float py = 0.35f * sinf(px * 0.65f) * cosf(pz * 0.65f);
                d->bvh_source.nodes[ni].position = sm_v3(px, py, pz);
                d->bvh_source.nodes[ni].scale = sm_v3(0.34f, 0.34f, 0.34f);
                d->lod_chains[ni] = (ssc_lod_chain_t){ d->lod_levels, 2 };
            }
        }
    }

    d->bvh_world = ssc_world_create(&d->bvh_source, d->lod_chains);
    return d->bvh_world != NULL;
}

static bool demo_init_assets(demo_t* d) {
    build_floor_texture(d);
    if (!ssc_mesh_build_torus_knot(&d->m_knot, 96, 16)) return false;
    if (!ssc_mesh_build_sphere(&d->m_sphere_hi, 1.0f, 24, 16, sm_v3(1.0f, 1.0f, 1.0f))) return false;
    if (!ssc_mesh_build_sphere(&d->m_sphere_mid, 1.0f, 12, 8, sm_v3(1.0f, 1.0f, 1.0f))) return false;
    if (!ssc_mesh_build_sphere(&d->m_sphere_lo, 1.0f, 7, 5, sm_v3(1.0f, 1.0f, 1.0f))) return false;
    if (!ssc_mesh_build_box(&d->m_box, 1.0f, 1.0f, 1.0f, 2, sm_v3(1.0f, 1.0f, 1.0f))) return false;
    if (!ssc_mesh_build_cylinder(&d->m_cyl, 0.45f, 1.0f, 20, 4, sm_v3(1.0f, 1.0f, 1.0f))) return false;
    if (!ssc_mesh_build_torus(&d->m_torus, 1.0f, 0.22f, 18, 36, sm_v3(1.0f, 1.0f, 1.0f))) return false;
    if (!ssc_mesh_build_plane(&d->m_floor, 8.0f, 8.0f, 8, sm_v3(1.0f, 1.0f, 1.0f))) return false;
    if (!build_unit_quad(&d->m_quad)) return false;
    if (!ssc_mesh_build_crystal(&d->m_crystal)) return false;
    if (!ssc_mesh_build_wave_field(&d->m_wave, 28, 0.0f)) return false;
    if (!build_skinned_pillar(d)) return false;
    if (!build_bvh_world(d)) return false;
    return true;
}

static void demo_free_assets(demo_t* d) {
    if (d->bvh_world) {
        ssc_world_destroy(d->bvh_world);
        d->bvh_world = NULL;
    }
    ssc_scene_free(&d->bvh_source);
    ssc_scene_free(&d->scene);
    free(d->skin_bind);
    free(d->skin_weights);
    ssc_mesh_free(&d->m_skin);
    ssc_mesh_free(&d->m_wave);
    ssc_mesh_free(&d->m_crystal);
    ssc_mesh_free(&d->m_quad);
    ssc_mesh_free(&d->m_floor);
    ssc_mesh_free(&d->m_torus);
    ssc_mesh_free(&d->m_cyl);
    ssc_mesh_free(&d->m_box);
    ssc_mesh_free(&d->m_sphere_lo);
    ssc_mesh_free(&d->m_sphere_mid);
    ssc_mesh_free(&d->m_sphere_hi);
    ssc_mesh_free(&d->m_knot);
}

/* ---- Scene update (4 capability scenes) ---------------------------------- */

static ssc_shade_mode_t resolve_shade(const demo_t* d, ssc_shade_mode_t natural) {
    if (d->shade_override == 0) return natural;
    switch (d->shade_override) {
    case 1: return SSC_SHADE_PBR_SOLID;
    case 2: return SSC_SHADE_WIREFRAME;
    case 3: return SSC_SHADE_NORMALS;
    case 4: return SSC_SHADE_HOLOGRAM;
    default: return natural;
    }
}

static void apply_common_scene_settings(demo_t* d, ssc_scene_t* sc, sm_vec3_t target) {
    ssc_scene_apply_light_preset(sc, d->light_preset);
    sc->bg_top_argb = 0xFF0A1324u;
    sc->bg_bottom_argb = 0xFF1A2D4Cu;
    sc->show_grid = (d->scene_id == 1);
    sc->antialias = d->aa;
    sc->time_sec = d->time_sec;
    sc->gpu_culling = d->gpu_culling;
    sc->camera.fov_deg = 46.0f;
    sc->camera.znear = 0.1f;
    sc->camera.zfar = 80.0f;
    ssc_camera_set_orbit(&sc->camera, target, d->yaw, d->pitch, d->dist);
}

static void update_scene_pbr(demo_t* d) {
    ssc_scene_t* sc = &d->scene;
    ssc_scene_clear_nodes(sc);
    apply_common_scene_settings(d, sc, sm_v3(0.0f, 0.45f, 0.0f));
    const float t = d->time_sec;

    /* Textured shadow-receiving studio floor */
    ssc_material_t floor_m = ssc_material_default();
    floor_m.albedo = sm_v3(0.95f, 0.96f, 1.0f);
    floor_m.roughness = 0.72f;
    floor_m.receive_shadow = true;
    floor_m.texture = &d->floor_tex;
    int ni = ssc_scene_add_node(sc, &d->m_floor, floor_m);
    if (ni >= 0) sc->nodes[ni].position = sm_v3(0.0f, -0.75f, 0.0f);

    /* Central brushed-gold pedestal */
    ssc_material_t ped_m = ssc_material_default();
    ped_m.shade = resolve_shade(d, SSC_SHADE_PBR_SOLID);
    ped_m.albedo = sm_v3(0.86f, 0.70f, 0.34f);
    ped_m.metallic = 0.85f;
    ped_m.roughness = 0.28f;
    ped_m.cast_shadow = true;
    ped_m.receive_shadow = true;
    ni = ssc_scene_add_node(sc, &d->m_cyl, ped_m);
    if (ni >= 0) {
        sc->nodes[ni].position = sm_v3(0.0f, -0.58f, 0.0f);
        sc->nodes[ni].scale = sm_v3(2.4f, 0.34f, 2.4f);
    }

    /* Hero procedural Torus Knot (vertex colors + PBR metallic + rim) */
    ssc_material_t knot_m = ssc_material_default();
    knot_m.shade = resolve_shade(d, SSC_SHADE_PBR_SOLID);
    knot_m.use_vertex_color = true;
    knot_m.metallic = 0.65f;
    knot_m.roughness = 0.24f;
    knot_m.rim_strength = 0.45f;
    knot_m.cast_shadow = true;
    knot_m.receive_shadow = true;
    ni = ssc_scene_add_node(sc, &d->m_knot, knot_m);
    if (ni >= 0) {
        sc->nodes[ni].position = sm_v3(0.0f, 0.68f + 0.10f * sinf(t * 2.1f), 0.0f);
        sc->nodes[ni].rotation = sm_v3(t * 0.55f, t * 0.85f, t * 0.25f);
        sc->nodes[ni].scale = sm_v3(0.62f, 0.62f, 0.62f);
    }

    /* Four material-comparison pillars around the hero */
    const sm_vec3_t cols[4] = {
        { 0.94f, 0.36f, 0.34f }, /* crimson ceramic */
        { 0.24f, 0.82f, 0.68f }, /* jade */
        { 0.36f, 0.66f, 0.98f }, /* cobalt chrome */
        { 0.96f, 0.78f, 0.26f }  /* brushed brass */
    };
    const float mets[4]   = { 0.05f, 0.35f, 0.92f, 0.85f };
    const float roughs[4] = { 0.65f, 0.38f, 0.14f, 0.26f };
    for (int i = 0; i < 4; ++i) {
        float a = t * 0.45f + (float)i * (0.5f * SM_PI);
        float px = cosf(a) * 2.15f;
        float pz = sinf(a) * 2.15f;

        ssc_material_t sm = ssc_material_default();
        sm.shade = resolve_shade(d, SSC_SHADE_PBR_SOLID);
        sm.albedo = cols[i];
        sm.metallic = mets[i];
        sm.roughness = roughs[i];
        sm.rim_strength = 0.25f;
        sm.cast_shadow = true;
        sm.receive_shadow = true;
        ni = ssc_scene_add_node(sc, (i & 1) ? &d->m_box : &d->m_sphere_hi, sm);
        if (ni >= 0) {
            sc->nodes[ni].position = sm_v3(px, 0.15f + 0.18f * sinf(t * 2.4f + (float)i), pz);
            sc->nodes[ni].rotation = sm_v3(t * 0.4f, a, t * 0.3f);
            float scv = (i & 1) ? 0.62f : 0.38f;
            sc->nodes[ni].scale = sm_v3(scv, scv, scv);
        }
    }

    /* Animated glowing rune disc on the floor */
    ssc_material_t rune_m = ssc_material_default();
    rune_m.shade = SSC_SHADE_RUNE;
    rune_m.albedo = sm_v3(0.32f, 0.80f, 1.0f);
    rune_m.blend = true;
    rune_m.additive = true;
    rune_m.opacity = 0.65f;
    rune_m.double_sided = true;
    ni = ssc_scene_add_node(sc, &d->m_floor, rune_m);
    if (ni >= 0) {
        sc->nodes[ni].position = sm_v3(0.0f, -0.73f, 0.0f);
        sc->nodes[ni].scale = sm_v3(0.32f, 1.0f, 0.32f);
    }

    /* Additive camera-facing glow particles orbiting the torus knot */
    sm_vec3_t fwd = sm_v3_norm(sm_v3_sub(sc->camera.position, sc->camera.target));
    sm_vec3_t right = sm_v3_norm(sm_v3_cross(sc->camera.up, fwd));
    sm_vec3_t up = sm_v3_cross(fwd, right);
    for (int i = 0; i < 12; ++i) {
        float a = t * 1.4f + (float)i * (2.0f * SM_PI / 12.0f);
        float r = 1.45f + 0.20f * sinf(t * 3.0f + (float)i);
        sm_vec3_t pos = sm_v3(cosf(a) * r, 0.65f + 0.45f * sinf(a * 2.0f), sinf(a) * r);
        ssc_material_t gm = ssc_material_default();
        gm.shade = SSC_SHADE_GLOW;
        gm.albedo = (i & 1) ? sm_v3(0.35f, 0.85f, 1.0f) : sm_v3(1.0f, 0.65f, 0.28f);
        gm.blend = true;
        gm.additive = true;
        gm.opacity = 0.85f;
        gm.double_sided = true;
        ni = ssc_scene_add_node(sc, &d->m_quad, gm);
        if (ni >= 0) {
            float sz = 0.38f;
            sm_mat4_t bm = sm_m4_identity();
            bm.m[0] = right.x * sz; bm.m[1] = right.y * sz; bm.m[2] = right.z * sz;
            bm.m[4] = up.x * sz;    bm.m[5] = up.y * sz;    bm.m[6] = up.z * sz;
            bm.m[8] = fwd.x * sz;   bm.m[9] = fwd.y * sz;   bm.m[10] = fwd.z * sz;
            bm.m[12] = pos.x;       bm.m[13] = pos.y;       bm.m[14] = pos.z;
            sc->nodes[ni].world_matrix = bm;
            sc->nodes[ni].use_custom_matrix = true;
        }
    }
}

static void update_scene_fx(demo_t* d) {
    ssc_scene_t* sc = &d->scene;
    ssc_scene_clear_nodes(sc);
    apply_common_scene_settings(d, sc, sm_v3(0.0f, 0.35f, 0.0f));
    const float t = d->time_sec;

    /* Regenerate animated wave field mesh */
    ssc_mesh_build_wave_field(&d->m_wave, 28, t);
    ssc_material_t wm = ssc_material_default();
    wm.shade = resolve_shade(d, SSC_SHADE_PBR_SOLID);
    wm.use_vertex_color = true;
    wm.metallic = 0.35f;
    wm.roughness = 0.30f;
    wm.double_sided = true;
    int ni = ssc_scene_add_node(sc, &d->m_wave, wm);
    if (ni >= 0) {
        sc->nodes[ni].position = sm_v3(0.0f, -0.55f, 0.0f);
        sc->nodes[ni].scale = sm_v3(1.15f, 0.85f, 1.15f);
    }

    /* Central Hologram Crystal + Wireframe Cage */
    ssc_material_t cm = ssc_material_default();
    cm.shade = resolve_shade(d, SSC_SHADE_HOLOGRAM);
    cm.use_vertex_color = true;
    cm.albedo = sm_v3(0.32f, 0.90f, 1.0f);
    cm.rim_strength = 0.85f;
    ni = ssc_scene_add_node(sc, &d->m_crystal, cm);
    if (ni >= 0) {
        sc->nodes[ni].position = sm_v3(0.0f, 0.70f + 0.12f * sinf(t * 2.3f), 0.0f);
        sc->nodes[ni].rotation = sm_v3(0.18f * sinf(t), t * 0.9f, 0.15f * cosf(t));
        sc->nodes[ni].scale = sm_v3(0.58f, 0.58f, 0.58f);
    }

    /* Rotating Normals-visualization Torus */
    ssc_material_t tm = ssc_material_default();
    tm.shade = resolve_shade(d, SSC_SHADE_NORMALS);
    ni = ssc_scene_add_node(sc, &d->m_torus, tm);
    if (ni >= 0) {
        sc->nodes[ni].position = sm_v3(0.0f, 0.70f, 0.0f);
        sc->nodes[ni].rotation = sm_v3(t * 0.7f, t * 0.5f, 0.4f);
        sc->nodes[ni].scale = sm_v3(0.95f, 0.95f, 0.95f);
    }

    /* Outer Wireframe ring */
    ssc_material_t wire_m = ssc_material_default();
    wire_m.shade = SSC_SHADE_WIREFRAME;
    wire_m.albedo = sm_v3(0.45f, 0.92f, 1.0f);
    ni = ssc_scene_add_node(sc, &d->m_torus, wire_m);
    if (ni >= 0) {
        sc->nodes[ni].position = sm_v3(0.0f, 0.70f, 0.0f);
        sc->nodes[ni].rotation = sm_v3(-t * 0.4f, t * 0.9f, 1.1f);
        sc->nodes[ni].scale = sm_v3(1.28f, 1.28f, 1.28f);
    }
}

static void update_scene_skinning(demo_t* d) {
    ssc_scene_t* sc = &d->scene;
    ssc_scene_clear_nodes(sc);
    apply_common_scene_settings(d, sc, sm_v3(0.0f, 1.1f, 0.0f));
    const float t = d->time_sec;

    /* Compute articulated 5-joint hierarchy & linear-blend skinning */
    const float seg_h = 2.6f / (float)(SKIN_JOINTS - 1);
    sm_mat4_t local[SKIN_JOINTS], world[SKIN_JOINTS], palette[SKIN_JOINTS];
    for (int j = 0; j < SKIN_JOINTS; ++j) {
        sm_mat4_t tr = (j == 0) ? sm_m4_identity() : sm_m4_translate(sm_v3(0.0f, seg_h, 0.0f));
        float bend_z = 0.28f * sinf(t * 2.2f - (float)j * 0.55f);
        float bend_x = 0.22f * cosf(t * 1.7f - (float)j * 0.45f);
        float twist_y = 0.24f * sinf(t * 1.3f + (float)j * 0.4f);
        sm_mat4_t rot = sm_m4_mul(sm_m4_rot_y(twist_y), sm_m4_mul(sm_m4_rot_z(bend_z), sm_m4_rot_x(bend_x)));
        local[j] = sm_m4_mul(tr, rot);
    }
    ssc_joint_matrices(d->skin_parents, local, SKIN_JOINTS, world);
    for (int j = 0; j < SKIN_JOINTS; ++j) {
        palette[j] = sm_m4_mul(world[j], d->skin_inv_bind[j]);
    }
    ssc_skin_mesh(&d->m_skin, d->skin_bind, d->skin_weights, palette, SKIN_JOINTS);

    /* Textured shadow floor */
    ssc_material_t fm = ssc_material_default();
    fm.albedo = sm_v3(0.92f, 0.94f, 0.98f);
    fm.roughness = 0.75f;
    fm.receive_shadow = true;
    fm.texture = &d->floor_tex;
    int ni = ssc_scene_add_node(sc, &d->m_floor, fm);
    if (ni >= 0) sc->nodes[ni].position = sm_v3(0.0f, -0.02f, 0.0f);

    /* Skinned pillar casting real-time dynamic shadow */
    ssc_material_t sk_m = ssc_material_default();
    sk_m.shade = resolve_shade(d, SSC_SHADE_PBR_SOLID);
    sk_m.use_vertex_color = true;
    sk_m.metallic = 0.55f;
    sk_m.roughness = 0.28f;
    sk_m.rim_strength = 0.45f;
    sk_m.cast_shadow = true;
    sk_m.receive_shadow = true;
    ssc_scene_add_node(sc, &d->m_skin, sk_m);

    /* Visual joint rings attached to world[j] */
    for (int j = 0; j < SKIN_JOINTS; ++j) {
        ssc_material_t jm = ssc_material_default();
        jm.shade = resolve_shade(d, SSC_SHADE_PBR_SOLID);
        jm.albedo = sm_v3(1.0f, 0.76f, 0.24f);
        jm.emissive = sm_v3(0.22f, 0.12f, 0.02f);
        jm.metallic = 0.88f;
        jm.roughness = 0.20f;
        ni = ssc_scene_add_node(sc, &d->m_torus, jm);
        if (ni >= 0) {
            float r = 0.48f - 0.06f * (float)j;
            sc->nodes[ni].world_matrix = sm_m4_mul(world[j],
                    sm_m4_mul(sm_m4_rot_x(0.5f * SM_PI), sm_m4_scale(sm_v3(r, r, r))));
            sc->nodes[ni].use_custom_matrix = true;
        }
    }

    /* Keyframed TRS orbiting cube via ssc_sample_trs */
    sm_mat4_t trs_mat;
    if (ssc_sample_trs(d->skin_keys, 3, t, true, &trs_mat)) {
        ssc_material_t km = ssc_material_default();
        km.shade = resolve_shade(d, SSC_SHADE_PBR_SOLID);
        km.albedo = sm_v3(0.95f, 0.38f, 0.58f);
        km.metallic = 0.70f;
        km.roughness = 0.20f;
        km.cast_shadow = true;
        ni = ssc_scene_add_node(sc, &d->m_box, km);
        if (ni >= 0) {
            sc->nodes[ni].world_matrix = trs_mat;
            sc->nodes[ni].use_custom_matrix = true;
        }
    }
}

static void update_scene_bvh(demo_t* d) {
    apply_common_scene_settings(d, &d->bvh_source, sm_v3(0.0f, 0.0f, 0.0f));
    d->bvh_source.camera.fov_deg = 52.0f;
    ssc_camera_set_orbit(&d->bvh_source.camera, sm_v3(0.0f, 0.0f, 0.0f),
                         d->yaw, d->pitch, d->dist * 1.65f);
    memset(&d->world_stats, 0, sizeof(d->world_stats));
    ssc_world_collect(d->bvh_world, d->view_w, d->view_h, &d->scene, &d->world_stats);
    if (d->gpu_culling) {
        /* GPU compute + indirect culling activates on shadowless >=256-instance batches */
        for (uint32_t i = 0; i < d->scene.node_count; ++i) {
            d->scene.nodes[i].material.cast_shadow = false;
            d->scene.nodes[i].material.receive_shadow = false;
        }
    }
    if (d->shade_override != 0) {
        ssc_shade_mode_t ov = resolve_shade(d, SSC_SHADE_PBR_SOLID);
        for (uint32_t i = 1; i < d->scene.node_count; ++i) {
            d->scene.nodes[i].material.shade = ov;
        }
    }
}

static void demo_update_scene(demo_t* d) {
    switch (d->scene_id) {
    case 0: update_scene_pbr(d); break;
    case 1: update_scene_fx(d); break;
    case 2: update_scene_skinning(d); break;
    case 3: update_scene_bvh(d); break;
    default: update_scene_pbr(d); break;
    }
}

/* ---- Backend cycling helper ---------------------------------------------- */

#if !defined(SOKOL3D_DEMO_STANDALONE)
static void demo_cycle_backend(demo_t* d) {
    static const sdesk_backend_kind_t order[] = {
        SDESK_BACKEND_VULKAN,
        SDESK_BACKEND_METAL,
        SDESK_BACKEND_WEBGPU,
        SDESK_BACKEND_GLES3,
        SDESK_BACKEND_SW_NEON
    };
    const int n = (int)(sizeof(order) / sizeof(order[0]));
    int cur = -1;
    for (int i = 0; i < n; ++i) {
        if (order[i] == d->binfo.kind) { cur = i; break; }
    }
    for (int step = 1; step <= n; ++step) {
        sdesk_backend_kind_t cand = order[(cur + step) % n];
        if (cand == d->binfo.kind) break;
        if (sdesk_backend_available(cand) && sdesk_switch_backend(d->ctx, cand)) {
            sdesk_get_info(d->ctx, &d->binfo);
            return;
        }
    }
}
#endif

/* ---- PPM image writer (for standalone screenshots & verification) -------- */

static bool write_ppm(const char* path, const uint32_t* argb, uint32_t w, uint32_t h) {
    FILE* f = fopen(path, "wb");
    if (!f) return false;
    fprintf(f, "P6\n%u %u\n255\n", w, h);
    uint8_t* row = (uint8_t*)malloc((size_t)w * 3u);
    if (!row) { fclose(f); return false; }
    for (uint32_t y = 0; y < h; ++y) {
        const uint32_t* src = argb + (size_t)y * w;
        for (uint32_t x = 0; x < w; ++x) {
            uint32_t c = src[x];
            row[x * 3 + 0] = (uint8_t)((c >> 16) & 0xFFu);
            row[x * 3 + 1] = (uint8_t)((c >> 8)  & 0xFFu);
            row[x * 3 + 2] = (uint8_t)( c        & 0xFFu);
        }
        fwrite(row, 1, (size_t)w * 3u, f);
    }
    free(row);
    fclose(f);
    return true;
}

static uint32_t count_nonbg_pixels(const uint32_t* argb, uint32_t w, uint32_t h) {
    uint32_t count = 0;
    for (uint32_t y = 0; y < h; ++y) {
        /* Approximate background vertical gradient */
        float t = (h > 1u) ? (float)y / (float)(h - 1u) : 0.0f;
        int br = (int)(10.0f + 16.0f * t);
        int bg = (int)(19.0f + 26.0f * t);
        int bb = (int)(36.0f + 40.0f * t);
        const uint32_t* row = argb + (size_t)y * w;
        for (uint32_t x = 0; x < w; ++x) {
            uint32_t c = row[x];
            int dr = abs((int)((c >> 16) & 0xFFu) - br);
            int dg = abs((int)((c >> 8)  & 0xFFu) - bg);
            int db = abs((int)( c        & 0xFFu) - bb);
            if (dr + dg + db > 24) ++count;
        }
    }
    return count;
}

/* ---- Standalone CLI verification & screenshot runner --------------------- */

static int run_cli_verify(demo_t* d, const char* req_backend, int only_scene,
                          int frames, const char* shot_prefix) {
    sdesk_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.width = d->view_w;
    cfg.height = d->view_h;
    cfg.requested_backend = req_backend ? sdesk_parse_backend(req_backend) : SDESK_BACKEND_AUTO;
    cfg.target_fps = 0;
    cfg.enable_sokol_gfx = false;
    cfg.headless = true;

    d->ctx = sdesk_create(&cfg);
    if (!d->ctx) {
        fprintf(stderr, "sokol3d-demo: sdesk_create failed\n");
        return 1;
    }
    sdesk_get_info(d->ctx, &d->binfo);
    sdesk_get_hw_caps(d->ctx, &d->hwcaps);

    char caps_json[512];
    sdesk_format_caps_json(d->ctx, caps_json, sizeof(caps_json));
    printf("sokol3d-demo: %s\n", caps_json);

    if (req_backend && cfg.requested_backend != SDESK_BACKEND_AUTO &&
        d->binfo.kind != cfg.requested_backend) {
        fprintf(stderr, "sokol3d-demo: requested backend '%s' unavailable (active='%s')\n",
                req_backend, d->binfo.id);
        sdesk_destroy(d->ctx);
        d->ctx = NULL;
        return 2;
    }

    uint32_t* fb = (uint32_t*)malloc((size_t)d->view_w * d->view_h * sizeof(uint32_t));
    if (!fb) {
        sdesk_destroy(d->ctx);
        d->ctx = NULL;
        return 1;
    }

    int start_sc = (only_scene >= 0 && only_scene < SCENE_COUNT) ? only_scene : 0;
    int end_sc   = (only_scene >= 0 && only_scene < SCENE_COUNT) ? only_scene : (SCENE_COUNT - 1);
    int rc = 0;

    for (int sid = start_sc; sid <= end_sc; ++sid) {
        d->scene_id = sid;
        d->yaw = 0.62f;
        d->pitch = 0.44f;
        d->dist = (sid == 3) ? 6.8f : 4.4f;
        d->time_sec = 0.85f;

        uint64_t sum_us = 0;
        uint32_t min_us = UINT32_MAX, max_us = 0;
        sdesk_frame_stats_t st;
        memset(&st, 0, sizeof(st));

        for (int f = 0; f < frames; ++f) {
            d->time_sec = 0.85f + (float)f * 0.04f;
            d->yaw = 0.62f + (float)f * 0.03f;
            demo_update_scene(d);
            if (!ssc_render(d->ctx, &d->scene, fb, &st)) {
                fprintf(stderr, "sokol3d-demo: ssc_render failed on scene %d\n", sid);
                rc = 1;
                break;
            }
            sum_us += st.draw_us;
            if (st.draw_us < min_us) min_us = st.draw_us;
            if (st.draw_us > max_us) max_us = st.draw_us;
        }
        if (rc != 0) break;

        /* Verify frame reuse on identical pose (frame_cache retains after 3 still frames, reuses on 4th) */
        sdesk_frame_stats_t reuse_st;
        memset(&reuse_st, 0, sizeof(reuse_st));
        for (int rf = 0; rf < 4 && !reuse_st.frame_reused; ++rf) {
            if (!ssc_render_if_changed(d->ctx, &d->scene, fb, &reuse_st)) {
                rc = 1;
                break;
            }
        }
        if (rc != 0 || !reuse_st.frame_reused) {
            fprintf(stderr, "sokol3d-demo: frame reuse failed on scene %d\n", sid);
            rc = 1;
            break;
        }

        uint32_t nonbg = count_nonbg_pixels(fb, d->view_w, d->view_h);
        if (nonbg < 1000u) {
            fprintf(stderr, "sokol3d-demo: scene %d produced too few lit pixels (%u)\n", sid, nonbg);
            rc = 1;
            break;
        }

        double avg_us = (double)sum_us / (double)(frames > 0 ? frames : 1);
        printf("  scene=%d (%s) backend=%s size=%ux%u tris=%u calls=%u indirect=%u "
               "avg_us=%.0f min_us=%u max_us=%u nonbg=%u reuse=ok",
               sid, k_scene_names[sid], d->binfo.id, d->view_w, d->view_h,
               st.triangles_submitted, st.draw_calls, st.indirect_draws,
               avg_us, min_us, max_us, nonbg);
        if (sid == 3) {
            printf(" bvh=(boxes=%u cand=%u sub=%u lod=%u)",
                   d->world_stats.boxes_tested, d->world_stats.candidates,
                   d->world_stats.submitted, d->world_stats.lod_nodes);
        }
        printf(" PASS\n");

        if (shot_prefix && shot_prefix[0]) {
            char path[512];
            if (only_scene >= 0) {
                snprintf(path, sizeof(path), "%s", shot_prefix);
            } else {
                snprintf(path, sizeof(path), "%s_scene%d.ppm", shot_prefix, sid);
            }
            if (write_ppm(path, fb, d->view_w, d->view_h)) {
                printf("  wrote %s\n", path);
            } else {
                fprintf(stderr, "  failed to write %s\n", path);
            }
        }
    }

    free(fb);
    sdesk_destroy(d->ctx);
    d->ctx = NULL;
    if (rc == 0) printf("sokol3d-demo: ALL SCENES PASSED (%s)\n", d->binfo.driver[0] ? d->binfo.driver : d->binfo.display_name);
    return rc;
}

/* ---- Native EwokOS / Linux-Unkernel Desk Window Mode --------------------- */

#if !defined(SOKOL3D_DEMO_STANDALONE)

typedef struct {
    demo_t*        demo;
    desk_conn_t*   conn;
    desk_surface_t surf;
    desk_win_configure_t conf;
    int32_t        win_id;
    gfx_t          g;
    dui_font_t*    font_ui;
    dui_font_t*    font_mono;
    int32_t        w, h;
    bool           in_flight;
    bool           close_req;
    bool           dragging;
    int32_t        drag_x, drag_y;
    ui_rect_t      btn_scene[SCENE_COUNT];
    ui_rect_t      btn_shade;
    ui_rect_t      btn_aa;
    ui_rect_t      btn_backend;
    ui_rect_t      btn_pause;
} win_app_t;

static bool pt_in(const ui_rect_t* r, int32_t x, int32_t y) {
    return x >= r->x && x < r->x + r->w && y >= r->y && y < r->y + r->h;
}

static void resize_window_surface(win_app_t* a, uint32_t nw, uint32_t nh) {
    if (nw < 320u) nw = 320u;
    if (nh < 220u) nh = 220u;
    if (nw == a->surf.width && nh == a->surf.height) return;

    desk_surface_t ns;
    memset(&ns, 0, sizeof(ns));
    uint32_t sflags = DESK_SURFACE_FLAG_DOUBLE_BUFFER;
    if (desk_surface_create(a->conn, nw, nh, sflags, &ns) != DESK_OK) {
        if (desk_surface_create(a->conn, nw, nh, 0u, &ns) != DESK_OK) return;
    }
    if (desk_win_set_surface(a->conn, a->win_id, ns.id) != DESK_OK) {
        desk_surface_destroy(a->conn, &ns);
        return;
    }
    desk_surface_destroy(a->conn, &a->surf);
    a->surf = ns;
    a->w = (int32_t)ns.width;
    a->h = (int32_t)ns.height;
    a->in_flight = false;

    uint32_t vh = (nh > (uint32_t)(TOOLBAR_H + STATUSBAR_H + 32))
                  ? (nh - (uint32_t)(TOOLBAR_H + STATUSBAR_H)) : 64u;
    a->demo->view_w = nw;
    a->demo->view_h = vh;
    sdesk_resize(a->demo->ctx, nw, vh);
}

static void draw_pill(win_app_t* a, ui_rect_t r, const char* label, bool active) {
    uint32_t bg = active ? 0xFF2563EBu : 0xFF1E293Bu;
    uint32_t bd = active ? 0xFF60A5FAu : 0xFF334155u;
    uint32_t fg = active ? 0xFFFFFFFFu : 0xFFCBD5E1u;
    dui_draw_rrect_fill(&a->g, r.x, r.y, r.w, r.h, 6, bg);
    dui_draw_rrect_outline(&a->g, r.x, r.y, r.w, r.h, 6, 1, bd);
    dui_text_draw_box_clipped(&a->g, a->font_ui, 13, r.x + 2, r.y, r.w - 4, r.h,
                              label, fg, DUI_ALIGN_CENTER, true,
                              true, r.x, r.y, r.w, r.h);
}

static void draw_hud(win_app_t* a) {
    demo_t* d = a->demo;
    gfx_init(&a->g, a->surf.pixels, a->surf.width, a->surf.height, a->surf.stride);

    /* Top toolbar */
    gfx_fill(&a->g, 0, 0, a->w, TOOLBAR_H, 0xFF0F172Au);
    gfx_fill(&a->g, 0, TOOLBAR_H - 1, a->w, 1, 0xFF1E293Bu);

    int32_t x = 8;
    const int32_t py = 6, ph = TOOLBAR_H - 12;
    for (int i = 0; i < SCENE_COUNT; ++i) {
        int32_t pw = (a->w >= 720) ? 98 : 76;
        a->btn_scene[i] = (ui_rect_t){ x, py, pw, ph };
        draw_pill(a, a->btn_scene[i], k_scene_names[i], d->scene_id == i);
        x += pw + 5;
    }

    char buf[64];
    int32_t rx = a->w - 8;
    a->btn_pause = (ui_rect_t){ rx - 56, py, 56, ph };
    draw_pill(a, a->btn_pause, d->paused ? "Play" : "Pause", d->paused);
    rx -= 61;

    snprintf(buf, sizeof(buf), "API:%s", d->binfo.id);
    a->btn_backend = (ui_rect_t){ rx - 78, py, 78, ph };
    draw_pill(a, a->btn_backend, buf, d->binfo.gpu_accelerated);
    rx -= 83;

    snprintf(buf, sizeof(buf), "AA:%s", k_aa_names[d->aa]);
    a->btn_aa = (ui_rect_t){ rx - 74, py, 74, ph };
    draw_pill(a, a->btn_aa, buf, d->aa != SSC_AA_NONE);
    rx -= 79;

    snprintf(buf, sizeof(buf), "Sh:%s", k_shade_names[d->shade_override]);
    a->btn_shade = (ui_rect_t){ rx - 66, py, 66, ph };
    if (a->btn_shade.x > x + 4) {
        draw_pill(a, a->btn_shade, buf, d->shade_override != 0);
    } else {
        a->btn_shade = (ui_rect_t){ 0, 0, 0, 0 };
    }

    /* Bottom telemetry bar */
    int32_t sy = a->h - STATUSBAR_H;
    gfx_fill(&a->g, 0, sy, a->w, STATUSBAR_H, 0xFF0F172Au);
    gfx_fill(&a->g, 0, sy, a->w, 1, 0xFF1E293Bu);

    char stat[220];
    if (d->scene_id == 3) {
        snprintf(stat, sizeof(stat),
                 "Pure-C Sokol | %s | %u FPS | draw %.2f ms | tris %u | calls %u (ind %u) | BVH sub %u LOD %u | Drag:Orbit 1-4:Scene B:API",
                 d->binfo.driver[0] ? d->binfo.driver : d->binfo.display_name,
                 d->fps, (double)d->last_stats.draw_us * 0.001,
                 d->last_stats.triangles_submitted, d->last_stats.draw_calls,
                 d->last_stats.indirect_draws, d->world_stats.submitted, d->world_stats.lod_nodes);
    } else {
        snprintf(stat, sizeof(stat),
                 "Pure-C Sokol | %s | %u FPS | draw %.2f ms | tris %u (reused %u) | calls %u | %ux%u | Drag:Orbit 1-4:Scene B:API",
                 d->binfo.driver[0] ? d->binfo.driver : d->binfo.display_name,
                 d->fps, (double)d->last_stats.draw_us * 0.001,
                 d->last_stats.triangles_submitted, d->last_stats.triangles_reused,
                 d->last_stats.draw_calls, d->view_w, d->view_h);
    }
    dui_text_draw_box_clipped(&a->g, a->font_mono ? a->font_mono : a->font_ui, 12,
                              10, sy, a->w - 20, STATUSBAR_H, stat, 0xFF94A3B8u,
                              DUI_ALIGN_LEFT, true, true, 0, sy, a->w, STATUSBAR_H);
}

static void handle_window_event(win_app_t* a, const desk_event_t* ev) {
    demo_t* d = a->demo;
    switch (ev->hdr.type) {
    case DESK_EVT_WIN_CONFIGURE:
        a->conf = ev->u.win_configure.conf;
        if (a->conf.width > 0 && a->conf.height > 0)
            resize_window_surface(a, (uint32_t)a->conf.width, (uint32_t)a->conf.height);
        break;
    case DESK_EVT_WIN_CLOSE:
        a->close_req = true;
        break;
    case DESK_EVT_FRAME_DONE:
        if (ev->u.frame_done.win_id == a->win_id) a->in_flight = false;
        break;
    case DESK_EVT_POINTER_BUTTON:
        if (ev->u.pointer_button.win_id == a->win_id &&
            (ev->u.pointer_button.button & DESK_BTN_LEFT)) {
            int32_t lx = ev->u.pointer_button.x - a->conf.x;
            int32_t ly = ev->u.pointer_button.y - a->conf.y;
            if (ev->u.pointer_button.buttons & DESK_BTN_LEFT) {
                if (ly < TOOLBAR_H) {
                    for (int i = 0; i < SCENE_COUNT; ++i) {
                        if (pt_in(&a->btn_scene[i], lx, ly)) { d->scene_id = i; return; }
                    }
                    if (pt_in(&a->btn_shade, lx, ly)) { d->shade_override = (d->shade_override + 1) % 5; return; }
                    if (pt_in(&a->btn_aa, lx, ly))    { d->aa = (ssc_antialias_t)((d->aa + 1) % 3); return; }
                    if (pt_in(&a->btn_backend, lx, ly)) { demo_cycle_backend(d); return; }
                    if (pt_in(&a->btn_pause, lx, ly)) { d->paused = !d->paused; return; }
                } else if (ly < a->h - STATUSBAR_H) {
                    a->dragging = true;
                    a->drag_x = lx;
                    a->drag_y = ly;
                    d->auto_orbit = false;
                }
            } else {
                a->dragging = false;
            }
        }
        break;
    case DESK_EVT_POINTER_MOTION:
        if (a->dragging && ev->u.pointer_motion.win_id == a->win_id) {
            int32_t lx = ev->u.pointer_motion.x - a->conf.x;
            int32_t ly = ev->u.pointer_motion.y - a->conf.y;
            d->yaw   += (float)(lx - a->drag_x) * 0.008f;
            d->pitch += (float)(ly - a->drag_y) * 0.007f;
            if (d->pitch < -1.1f) d->pitch = -1.1f;
            if (d->pitch >  1.35f) d->pitch = 1.35f;
            a->drag_x = lx;
            a->drag_y = ly;
        }
        break;
    case DESK_EVT_POINTER_LEAVE:
        a->dragging = false;
        break;
    case DESK_EVT_POINTER_AXIS:
        if (ev->u.pointer_axis.win_id == a->win_id &&
            ev->u.pointer_axis.axis == DESK_AXIS_VERTICAL) {
            d->dist += (float)ev->u.pointer_axis.value * (0.35f / (float)DESK_AXIS_UNIT);
            if (d->dist < 1.8f) d->dist = 1.8f;
            if (d->dist > 14.0f) d->dist = 14.0f;
        }
        break;
    case DESK_EVT_KEY_PRESS:
        if (ev->u.key.win_id == a->win_id) {
            switch (ev->u.key.keycode) {
            case DESK_KEY_1: d->scene_id = 0; break;
            case DESK_KEY_2: d->scene_id = 1; break;
            case DESK_KEY_3: d->scene_id = 2; break;
            case DESK_KEY_4: d->scene_id = 3; break;
            case DESK_KEY_S: d->scene_id = (d->scene_id + 1) % SCENE_COUNT; break;
            case DESK_KEY_M: d->shade_override = (d->shade_override + 1) % 5; break;
            case DESK_KEY_L: d->light_preset = (d->light_preset + 1) % 3; break;
            case DESK_KEY_A: d->aa = (ssc_antialias_t)((d->aa + 1) % 3); break;
            case DESK_KEY_B: demo_cycle_backend(d); break;
            case DESK_KEY_C: d->gpu_culling = !d->gpu_culling; break;
            case DESK_KEY_SPACE: d->paused = !d->paused; break;
            case DESK_KEY_R:
                d->yaw = 0.62f; d->pitch = 0.44f; d->dist = 4.4f; d->auto_orbit = true;
                break;
            case DESK_KEY_EQUAL:
                d->dist -= 0.4f; if (d->dist < 1.8f) d->dist = 1.8f;
                break;
            case DESK_KEY_MINUS:
                d->dist += 0.4f; if (d->dist > 14.0f) d->dist = 14.0f;
                break;
            case DESK_KEY_Q:
            case DESK_KEY_ESC:
                a->close_req = true;
                break;
            default: break;
            }
        }
        break;
    default:
        break;
    }
}

static int run_desktop_window(demo_t* d, const char* req_backend) {
    win_app_t a;
    memset(&a, 0, sizeof(a));
    a.demo = d;

    dui_font_init();
    a.font_ui = dui_font_role(DUI_FONT_ROLE_UI);
    a.font_mono = dui_font_role(DUI_FONT_ROLE_MONO);

    for (int i = 0; i < 40 && !a.conn; ++i) {
        a.conn = desk_connect(DESK_DEV_PATH);
        if (!a.conn) usleep(50000);
    }
    if (!a.conn) {
        fprintf(stderr, "sokol3d-demo: cannot connect to %s (use --verify for headless mode)\n", DESK_DEV_PATH);
        return 1;
    }

    uint32_t win_w = 720u, win_h = 420u;
    desk_display_t disp;
    memset(&disp, 0, sizeof(disp));
    if (desk_get_display(a.conn, 0u, &disp) == DESK_OK && disp.width > 0u && disp.height > 0u) {
        if (disp.width <= 840u) {
            win_w = disp.width > 40u ? disp.width - 40u : disp.width;
            win_h = disp.height > 120u ? disp.height - 120u : disp.height;
        } else {
            win_w = 860u;
            win_h = 540u;
        }
    }

    int32_t st = desk_surface_create(a.conn, win_w, win_h, DESK_SURFACE_FLAG_DOUBLE_BUFFER, &a.surf);
    if (st != DESK_OK) st = desk_surface_create(a.conn, win_w, win_h, 0u, &a.surf);
    if (st != DESK_OK) {
        desk_disconnect(a.conn);
        return 1;
    }
    a.w = (int32_t)a.surf.width;
    a.h = (int32_t)a.surf.height;

    st = desk_win_create(a.conn, &a.surf, DESK_WIN_TYPE_NORMAL,
                         DESK_WIN_FLAG_DECORATED | DESK_WIN_FLAG_RESIZABLE |
                         DESK_WIN_FLAG_MAXIMIZABLE | DESK_WIN_FLAG_MINIMIZABLE |
                         DESK_WIN_FLAG_TAKE_FOCUS,
                         -1, -1, "Sokol 3D Showcase (Pure C)", "sokol3d-demo", &a.conf);
    if (st != DESK_OK) {
        desk_surface_destroy(a.conn, &a.surf);
        desk_disconnect(a.conn);
        return 1;
    }
    a.win_id = a.conf.win_id;
    desk_win_set_size_hints(a.conn, a.win_id, 420, 260, 0, 0, 0, 0);

    d->view_w = a.surf.width;
    d->view_h = a.surf.height - (uint32_t)(TOOLBAR_H + STATUSBAR_H);

    sdesk_config_t cfg;
    memset(&cfg, 0, sizeof(cfg));
    cfg.width = d->view_w;
    cfg.height = d->view_h;
    cfg.requested_backend = req_backend ? sdesk_parse_backend(req_backend) : SDESK_BACKEND_AUTO;
    cfg.target_fps = 60;
    cfg.enable_sokol_gfx = false;
    cfg.headless = false;
    d->ctx = sdesk_create(&cfg);
    if (!d->ctx) {
        desk_win_destroy(a.conn, a.win_id);
        desk_surface_destroy(a.conn, &a.surf);
        desk_disconnect(a.conn);
        return 1;
    }
    sdesk_get_info(d->ctx, &d->binfo);
    sdesk_get_hw_caps(d->ctx, &d->hwcaps);

    if (a.conf.width > 0 && a.conf.height > 0 &&
        ((uint32_t)a.conf.width != a.surf.width || (uint32_t)a.conf.height != a.surf.height)) {
        resize_window_surface(&a, (uint32_t)a.conf.width, (uint32_t)a.conf.height);
    }

    desk_win_show(a.conn, a.win_id, true);
    uint64_t prev_us = sdesk_now_us();
    d->fps_t0_us = prev_us;

    while (!a.close_req) {
        desk_event_t ev;
        while (desk_peek_event(a.conn, &ev)) handle_window_event(&a, &ev);
        if (a.close_req) break;

        uint64_t now_us = sdesk_now_us();
        float dt = (float)(now_us - prev_us) * 1e-6f;
        prev_us = now_us;
        if (dt > 0.1f) dt = 0.1f;

        if (!d->paused) {
            d->time_sec += dt;
            if (d->auto_orbit) d->yaw += dt * 0.35f;
        }

        if (!a.in_flight) {
            demo_update_scene(d);
            uint32_t* dst = (uint32_t*)a.surf.pixels + (size_t)TOOLBAR_H * (a.surf.stride / 4u);
            if (a.surf.stride == d->view_w * 4u) {
                ssc_render(d->ctx, &d->scene, dst, &d->last_stats);
            } else {
                ssc_render(d->ctx, &d->scene, NULL, &d->last_stats);
                const uint32_t* src = sdesk_framebuffer_pixels(d->ctx);
                for (uint32_t y = 0; y < d->view_h; ++y) {
                    memcpy((uint8_t*)a.surf.pixels + (size_t)(TOOLBAR_H + y) * a.surf.stride,
                           src + (size_t)y * d->view_w, (size_t)d->view_w * 4u);
                }
            }
            d->fps_frames++;
            if (now_us - d->fps_t0_us >= 1000000ull) {
                d->fps = (uint32_t)((uint64_t)d->fps_frames * 1000000ull / (now_us - d->fps_t0_us));
                d->fps_frames = 0;
                d->fps_t0_us = now_us;
            }
            draw_hud(&a);
            if (desk_surface_commit(a.conn, &a.surf, NULL, 0) == DESK_OK) {
                a.in_flight = true;
            }
        } else {
            int r = desk_wait_event(a.conn, &ev, 16);
            if (r == 1) handle_window_event(&a, &ev);
        }
    }

    sdesk_destroy(d->ctx);
    d->ctx = NULL;
    desk_win_destroy(a.conn, a.win_id);
    desk_surface_destroy(a.conn, &a.surf);
    desk_disconnect(a.conn);
    return 0;
}

#endif /* !SOKOL3D_DEMO_STANDALONE */

static void print_usage(void) {
    printf("Usage: sokol3d-demo [options]\n"
           "  --verify                 Run automated 4-scene Sokol 3D verification\n"
           "  --screenshot <prefix>    Write PPM screenshot(s) during --verify\n"
           "  --backend <id>           auto | vulkan | metal | webgpu | gles3 | sw\n"
           "  --scene <0..3>           Select initial/only scene (0=PBR 1=FX 2=Skin 3=BVH)\n"
           "  --width <px> --height <px>  Offscreen resolution (default 960x540)\n"
           "  --frames <N>             Frames per scene in --verify (default 15)\n"
           "  --aa <none|edge|ssaa4x>  Antialiasing mode\n"
           "  --gpu-cull               Enable GPU compute + indirect culling\n");
}

int main(int argc, char** argv) {
    static demo_t d;
    memset(&d, 0, sizeof(d));
    ssc_scene_init(&d.scene);
    d.scene_id = 0;
    d.light_preset = 0;
#ifdef SDESK_SW_NO_DEFAULT_AA
    d.aa = SSC_AA_NONE;
#else
    d.aa = SSC_AA_EDGE;
#endif
    d.auto_orbit = true;
    d.yaw = 0.62f;
    d.pitch = 0.44f;
    d.dist = 4.4f;
    d.view_w = 960u;
    d.view_h = 540u;

    bool verify = false;
    int only_scene = -1;
    int frames = 15;
    const char* req_backend = getenv("SDESK_BACKEND");
    const char* shot_prefix = NULL;

    for (int i = 1; i < argc; ++i) {
        if (!strcmp(argv[i], "--help") || !strcmp(argv[i], "-h")) {
            print_usage();
            return 0;
        } else if (!strcmp(argv[i], "--verify") || !strcmp(argv[i], "--headless")) {
            verify = true;
        } else if (!strcmp(argv[i], "--screenshot") && i + 1 < argc) {
            shot_prefix = argv[++i];
            verify = true;
        } else if (!strcmp(argv[i], "--backend") && i + 1 < argc) {
            req_backend = argv[++i];
        } else if (!strcmp(argv[i], "--scene") && i + 1 < argc) {
            only_scene = atoi(argv[++i]);
            if (only_scene >= 0 && only_scene < SCENE_COUNT) d.scene_id = only_scene;
        } else if (!strcmp(argv[i], "--width") && i + 1 < argc) {
            d.view_w = (uint32_t)atoi(argv[++i]);
        } else if (!strcmp(argv[i], "--height") && i + 1 < argc) {
            d.view_h = (uint32_t)atoi(argv[++i]);
        } else if (!strcmp(argv[i], "--frames") && i + 1 < argc) {
            frames = atoi(argv[++i]);
        } else if (!strcmp(argv[i], "--aa") && i + 1 < argc) {
            const char* a = argv[++i];
            if (!strcmp(a, "none")) d.aa = SSC_AA_NONE;
            else if (!strcmp(a, "ssaa4x")) d.aa = SSC_AA_SSAA_4X;
            else d.aa = SSC_AA_EDGE;
        } else if (!strcmp(argv[i], "--gpu-cull")) {
            d.gpu_culling = true;
        }
    }

    if (!demo_init_assets(&d)) {
        fprintf(stderr, "sokol3d-demo: asset init failed\n");
        demo_free_assets(&d);
        return 1;
    }

    int rc = 0;
#if defined(SOKOL3D_DEMO_STANDALONE)
    (void)verify;
    rc = run_cli_verify(&d, req_backend, only_scene, frames, shot_prefix);
#else
    if (verify) {
        rc = run_cli_verify(&d, req_backend, only_scene, frames, shot_prefix);
    } else {
        rc = run_desktop_window(&d, req_backend);
    }
#endif

    demo_free_assets(&d);
    return rc;
}
