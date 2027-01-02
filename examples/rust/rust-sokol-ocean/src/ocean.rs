//! Physical 8-component Gerstner / Trochoidal ocean wave model, bathymetry,
//! radial-warped ocean mesh generator, and 4-point buoyancy solver.
//!
//! The wave parameters here are bit-identical to `eval_gerstner_ocean()` in
//! `libs/libsokol/gpu/src/scene.wgsl`, so floating buoys, reef surf, and
//! lighthouse shadows stay perfectly phase-locked with the GPU-displaced water.

use ewok_sokol::{Mesh, Vec3, Vertex};
use std::f32::consts::TAU;

/// 3 sea-state presets controlling wave height, steepness, and whitecap foam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeaState {
    CalmLagoon = 0,
    GoldenSwell = 1,
    AtlanticStorm = 2,
}

impl SeaState {
    pub fn from_index(idx: usize) -> Self {
        match idx % 3 {
            0 => Self::CalmLagoon,
            1 => Self::GoldenSwell,
            _ => Self::AtlanticStorm,
        }
    }

    pub fn next(self) -> Self {
        Self::from_index((self as usize) + 1)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CalmLagoon => "CALM",
            Self::GoldenSwell => "SWELL",
            Self::AtlanticStorm => "STORM",
        }
    }

    /// `(amplitude_scale, choppiness_scale, foam_gain)` passed to GPU `emission.xyz`.
    pub fn params(self) -> (f32, f32, f32) {
        match self {
            Self::CalmLagoon => (0.52, 0.58, 0.45),
            Self::GoldenSwell => (0.84, 1.08, 0.95),
            Self::AtlanticStorm => (1.48, 1.26, 1.45),
        }
    }
}

/// Primary island center `(x, z)` and secondary sea-stack reef `(x, z)`.
pub const ISLAND_CENTER: (f32, f32) = (-4.8, -3.8);
pub const REEF_CENTER: (f32, f32) = (7.2, -9.2);

/// Deterministic smooth hash noise for organic reef & island terrain.
#[inline]
pub fn hash2(ix: i32, iz: i32) -> f32 {
    let mut v = (ix as u32).wrapping_mul(374_761_393).wrapping_add((iz as u32).wrapping_mul(668_265_263));
    v = (v ^ (v >> 13)).wrapping_mul(1_274_126_177);
    ((v >> 8) as f32) / 16_777_216.0
}

#[inline]
pub fn vnoise(x: f32, z: f32) -> f32 {
    let ix = x.floor() as i32;
    let iz = z.floor() as i32;
    let fx = x - ix as f32;
    let fz = z - iz as f32;
    let ux = fx * fx * (3.0 - 2.0 * fx);
    let uz = fz * fz * (3.0 - 2.0 * fz);
    let a = hash2(ix, iz);
    let b = hash2(ix + 1, iz);
    let c = hash2(ix, iz + 1);
    let d = hash2(ix + 1, iz + 1);
    let ab = a + (b - a) * ux;
    let cd = c + (d - c) * ux;
    ab + (cd - ab) * uz
}

#[inline]
pub fn fbm3(x: f32, z: f32) -> f32 {
    0.55 * vnoise(x, z)
        + 0.30 * vnoise(x * 2.13 + 7.4, z * 2.13 - 3.9)
        + 0.15 * vnoise(x * 4.41 - 11.2, z * 4.41 + 5.7)
}

/// Signed terrain elevation above mean sea level (`y = 0`).
/// Positive = natural terraced volcanic headland above water; negative = seabed depth.
pub fn seabed_elevation(x: f32, z: f32) -> f32 {
    // Primary lighthouse rocky headland: broad gentle sloping coastal promontory
    let dx1 = x - ISLAND_CENTER.0;
    let dz1 = z - ISLAND_CENTER.1;
    let ang1 = dz1.atan2(dx1);
    let warp1 = 1.0
        + 0.13 * (ang1 * 3.0 + 0.5).sin()
        + 0.09 * (ang1 * 5.0 - 1.2).cos()
        + 0.055 * (ang1 * 7.0 + 2.1).sin();
    let r1 = (dx1 * dx1 + dz1 * dz1).sqrt() / warp1;
    // Broad coastal skirt + terraced upper rock crown (natural ~2.3m headland)
    let skirt = 3.2 * (-(r1 * r1) / 50.0).exp();
    let crown = 2.6 * (-(r1 * r1) / 10.5).exp();

    // Shallow sandy/coral cove extending east beneath the timber pier
    let dxs = x - (-0.5);
    let dzs = z - (-1.4);
    let shoal = 3.4 * (-(dxs * dxs / 34.0 + dzs * dzs / 24.0)).exp();

    // Secondary craggy sea-stack reef on the right-mid ocean
    let dx2 = x - REEF_CENTER.0;
    let dz2 = z - REEF_CENTER.1;
    let ang2 = dz2.atan2(dx2);
    let warp2 = 1.0 + 0.28 * (ang2 * 4.0 + 1.1).sin() + 0.12 * (ang2 * 6.0).cos();
    let r2 = (dx2 * dx2 + dz2 * dz2).sqrt() / warp2;
    let stack = 7.85 * (-(r2 * r2) / 14.0).exp();

    // Oblique rock strata broken by a second, finer set of fissures. Use
    // the same field for visible relief, water depth and breaking surf.
    let along = 0.91 * x + 0.41 * z;
    let across = 0.91 * z - 0.41 * x;
    let ridge = (fbm3(along * 0.48, across * 1.15) - 0.50).abs();
    let crag = (fbm3(x * 0.57, z * 0.57) - 0.5) * 2.2
        + (0.10 - ridge) * 1.65 + (fbm3(x * 3.1, z * 3.1) - 0.5) * 0.35;
    let base = -7.8 + skirt * 2.07 + crown + shoal + stack;
    let h = base + crag * ((base + 3.5) * 0.46).clamp(0.0, 1.0);
    // Bedded, wave-cut shelves rather than isolated noise spikes.
    let h = h - 0.072 * (h * 10.5 + along * 1.35).sin();
    // Gentle flat rocky crown at the lighthouse foundation
    if r1 < 1.9 {
        let t = (1.0 - r1 / 1.9).clamp(0.0, 1.0);
        let s = t * t * (3.0 - 2.0 * t);
        h * (1.0 - s) + 2.65 * s
    } else {
        h
    }
}

/// Bathymetry info at rest ocean coordinate `(x, z)`:
/// `(water_depth_m, shore_foam_proximity [0..1], wave_damping [0.28..1.0])`.
pub fn bathymetry(x: f32, z: f32) -> (f32, f32, f32) {
    let elev = seabed_elevation(x, z);
    let depth = (-elev).max(0.08);
    // Shoreline foam band peaks right where seabed crosses sea level (-1.6m .. +0.4m)
    let shore_prox = if elev >= -0.05 {
        1.0
    } else {
        ((-elev) / 2.6).clamp(0.0, 1.0)
    };
    let shore = if elev >= -0.05 { 1.0 } else { (1.0 - shore_prox).powf(1.85) };
    let damp = (0.30 + 0.70 * (depth / 3.2).clamp(0.0, 1.0)).clamp(0.28, 1.0);
    (depth, shore, damp)
}

pub struct OceanSample {
    pub disp: Vec3,
    pub normal: Vec3,
    pub crest_foam: f32,
}

const WAVE_DIRS: [(f32, f32); 8] = [
    ( 0.860,  0.510),
    ( 0.940, -0.341),
    ( 0.480,  0.877),
    (-0.348,  0.937),
    ( 0.760, -0.650),
    ( 0.220, -0.975),
    (-0.780, -0.626),
    ( 0.984,  0.178),
];
const WAVE_LENGTHS: [f32; 8] = [19.0, 12.2, 7.6, 5.1, 3.3, 2.25, 1.52, 0.98];
const WAVE_AMPS: [f32; 8] = [0.34, 0.21, 0.125, 0.082, 0.048, 0.030, 0.018, 0.010];
const WAVE_STEEPS: [f32; 8] = [0.42, 0.38, 0.34, 0.30, 0.26, 0.24, 0.20, 0.18];

/// Exact 8-wave Gerstner displacement + analytic normal + crest Jacobian foam.
/// Matches `eval_gerstner_ocean` in `scene.wgsl`.
pub fn eval_gerstner(x: f32, z: f32, t: f32, amp_scale: f32, chop_scale: f32) -> OceanSample {
    let mut disp = Vec3::ZERO;
    let mut tang = Vec3::new(1.0, 0.0, 0.0);
    let mut bita = Vec3::new(0.0, 0.0, 1.0);
    let mut compress = 0.0f32;

    let a_s = amp_scale.max(0.0);
    let q_s = chop_scale.clamp(0.1, 1.35);

    for i in 0..8 {
        let (dx, dz) = WAVE_DIRS[i];
        let k = TAU / WAVE_LENGTHS[i];
        let w = (9.81 * k).sqrt();
        let a = WAVE_AMPS[i] * a_s;
        let qk = (WAVE_STEEPS[i] * q_s * k * a).min(0.145);
        let q = qk / (k * a).max(1e-5);
        let phase = k * (dx * x + dz * z) - w * t;
        let (s, c) = phase.sin_cos();

        disp.x += q * a * dx * c;
        disp.y += a * s;
        disp.z += q * a * dz * c;

        let wa = k * a;
        let qwa_s = q * wa * s;
        let wa_c = wa * c;

        tang.x -= dx * dx * qwa_s;
        tang.y += dx * wa_c;
        tang.z -= dx * dz * qwa_s;

        bita.x -= dx * dz * qwa_s;
        bita.y += dz * wa_c;
        bita.z -= dz * dz * qwa_s;

        compress += qwa_s;
    }

    let normal = bita.cross(tang).norm();
    let jac = tang.x * bita.z - tang.z * bita.x;
    let crest_foam = ((0.935 - jac) * 3.1 + disp.y.max(0.0) * 0.30 + compress * 0.18).clamp(0.0, 1.0);
    OceanSample {
        disp,
        normal,
        crest_foam,
    }
}

/// Sample ocean world surface `(world_pos, surface_normal)` at `(x, z)` taking
/// local bathymetry damping into account (for buoy / raft buoyancy).
pub fn sample_surface_world(x: f32, z: f32, t: f32, sea: SeaState) -> (Vec3, Vec3) {
    let (_, _, damp) = bathymetry(x, z);
    let (amp, chop, _) = sea.params();
    let s = eval_gerstner(x, z, t, amp * damp, chop);
    (Vec3::new(x + s.disp.x, s.disp.y, z + s.disp.z), s.normal)
}

/// Radial-warped rest ocean grid: dense near the island/lighthouse/foreground
/// (~0.16 m cell size) and smoothly stretching out to `half_extent` (~110 m).
///
/// Vertex attributes encode:
/// - `pos`: rest `(x, 0, z)`
/// - `rgb`: `(water_depth, shore_proximity, wave_damping)`
pub struct OceanMesh {
    pub mesh: Mesh,
    rest_xz: Vec<(f32, f32, f32)>, // (x, z, damp)
}

impl OceanMesh {
    pub fn build(grid_n: u32, half_extent: f32) -> Self {
        let side = (grid_n + 1) as usize;
        let vcount = side * side;
        let icount = (grid_n as usize) * (grid_n as usize) * 6;
        let mut vertices = Vec::with_capacity(vcount);
        let mut rest_xz = Vec::with_capacity(vcount);
        let mut indices = Vec::with_capacity(icount);

        let inv_n = 1.0 / (grid_n as f32);
        // Concentrate samples on the rocks and near-field waves.
        let warp = |i: u32| -> f32 {
            let s = i as f32 * inv_n * 2.0 - 1.0;
            // Several progressively wider outer rings keep the horizon
            // covered even when the software path clips off-screen triangles.
            let edge = i.min(grid_n - i);
            if edge < 4 && grid_n >= 32 {
                return s.signum() * [640.0, 384.0, 224.0, 137.0][edge as usize];
            }
            half_extent * (0.18 * s + 0.82 * s.powi(5))
        };

        for iz in 0..=grid_n {
            let z = warp(iz);
            for ix in 0..=grid_n {
                let x = warp(ix);
                let (depth, shore, damp) = bathymetry(x, z);
                vertices.push(Vertex {
                    pos: Vec3::new(x, 0.0, z),
                    normal: Vec3::UP,
                    u: 0.0,
                    v: 0.0,
                    r: depth,
                    g: shore,
                    b: damp,
                });
                rest_xz.push((x, z, damp));
            }
        }

        // Front faces CCW looking from +Y downward (matching Sokol/Three.js convention)
        for iz in 0..grid_n {
            for ix in 0..grid_n {
                let a = iz * (grid_n + 1) + ix;
                let b = a + 1;
                let c = a + (grid_n + 1);
                let d = c + 1;
                indices.push(a);
                indices.push(c);
                indices.push(b);
                indices.push(b);
                indices.push(c);
                indices.push(d);
            }
        }

        Self {
            mesh: Mesh::from_u32(vertices, indices),
            rest_xz,
        }
    }

    /// CPU fallback wave update (only invoked when running on SW NEON / non-WGSL
    /// backends; on GPU Metal/Vulkan/WebGPU the vertex shader displaces waves
    /// directly in VRAM with zero CPU upload).
    pub fn update_cpu_waves(&mut self, t: f32, sea: SeaState) {
        let (amp, chop, _) = sea.params();
        for (v, &(x, z, damp)) in self.mesh.vertices.iter_mut().zip(self.rest_xz.iter()) {
            let r2 = x * x + z * z;
            let fade = ((r2.sqrt() - 24.0) / 60.0).clamp(0.0, 1.0);
            let far_fade = 1.0 - fade * fade * (3.0 - 2.0 * fade);
            let s = eval_gerstner(x, z, t, amp * damp * far_fade, chop);
            v.pos = Vec3::new(x + s.disp.x, s.disp.y, z + s.disp.z);
            v.normal = s.normal;
            v.u = s.crest_foam;
        }
        self.mesh.touch();
    }
}
