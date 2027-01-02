//! Coastal ocean scene: atmospheric sky dome, volcanic basalt headland & reef,
//! striped coastal lighthouse with subtle volumetric beacon, weathered wooden
//! pier, and 4-point wave-riding navigation buoy.

use crate::ocean::{
    ISLAND_CENTER, OceanMesh, REEF_CENTER, SeaState, fbm3, sample_surface_world, seabed_elevation,
};
use ewok_sokol::{AntiAlias, Mat4, Material, Mesh, RawTexture, Scene, ShadeMode, Vec3, Vertex};
use std::f32::consts::{PI, TAU};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightPreset {
    GoldenSunset = 0,
    TropicalNoon = 1,
    MoonlitStorm = 2,
}

impl LightPreset {
    pub fn from_index(idx: usize) -> Self {
        match idx % 3 {
            0 => Self::GoldenSunset,
            1 => Self::TropicalNoon,
            _ => Self::MoonlitStorm,
        }
    }

    pub fn next(self) -> Self {
        Self::from_index((self as usize) + 1)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::GoldenSunset => "SUNSET",
            Self::TropicalNoon => "NOON",
            Self::MoonlitStorm => "MOON",
        }
    }
}

pub struct OceanWorld {
    pub ocean_gpu: OceanMesh,
    pub ocean_cpu: OceanMesh,
    pub sky_dome: Mesh,
    pub island: Mesh,
    pub reef_stack: Mesh,
    pub tower_band: Mesh,
    pub cylinder: Mesh,
    pub cone: Mesh,
    pub box_mesh: Mesh,
    pub sphere: Mesh,
    pub beam_cone: Mesh,
    pub scene: Scene,
    rock_surface: RockSurface,
}

// Keep both the descriptor and pixels at stable addresses for Sokol's
// texture cache, even if the application moves the OceanWorld.
struct RockSurface {
    texture: Box<RawTexture>,
    _pixels: Box<[u32]>,
}

impl RockSurface {
    fn new() -> Self {
        let size = 512;
        let mut pixels = Vec::with_capacity(size * size);
        for y in 0..size {
            for x in 0..size {
                let u = x as f32 * 0.055;
                let v = y as f32 * 0.055;
                let seam = fbm3(u + 0.37 * v, 2.3 * v - 0.65 * u);
                let grit = fbm3(u * 6.7, v * 6.7);
                let fissure = (1.0 - 22.0 * (seam - 0.46).abs()).max(0.0);
                let value = (114.0 + grit * 156.0 + seam * 55.0 - fissure * 99.0).min(255.0);
                pixels.push(0xff000000 | value as u32 * 0x010101);
            }
        }
        let pixels = pixels.into_boxed_slice();
        let texture = Box::new(RawTexture {
            pixels: pixels.as_ptr(),
            width: size as u32,
            height: size as u32,
            generation: 1,
        });
        Self { texture, _pixels: pixels }
    }
}

fn push_tri(indices: &mut Vec<u32>, a: u32, b: u32, c: u32) {
    indices.push(a);
    indices.push(b);
    indices.push(c);
}

fn build_unit_box() -> Mesh {
    let mut verts = Vec::with_capacity(24);
    let mut idx = Vec::with_capacity(36);
    let faces: [(Vec3, Vec3, Vec3, Vec3, Vec3); 6] = [
        // +Y top
        (Vec3::new(-0.5, 0.5, -0.5), Vec3::new(-0.5, 0.5, 0.5), Vec3::new(0.5, 0.5, 0.5), Vec3::new(0.5, 0.5, -0.5), Vec3::UP),
        // -Y bottom
        (Vec3::new(-0.5, -0.5, 0.5), Vec3::new(-0.5, -0.5, -0.5), Vec3::new(0.5, -0.5, -0.5), Vec3::new(0.5, -0.5, 0.5), Vec3::new(0.0, -1.0, 0.0)),
        // +Z front
        (Vec3::new(-0.5, -0.5, 0.5), Vec3::new(0.5, -0.5, 0.5), Vec3::new(0.5, 0.5, 0.5), Vec3::new(-0.5, 0.5, 0.5), Vec3::new(0.0, 0.0, 1.0)),
        // -Z back
        (Vec3::new(0.5, -0.5, -0.5), Vec3::new(-0.5, -0.5, -0.5), Vec3::new(-0.5, 0.5, -0.5), Vec3::new(0.5, 0.5, -0.5), Vec3::new(0.0, 0.0, -1.0)),
        // +X right
        (Vec3::new(0.5, -0.5, 0.5), Vec3::new(0.5, -0.5, -0.5), Vec3::new(0.5, 0.5, -0.5), Vec3::new(0.5, 0.5, 0.5), Vec3::new(1.0, 0.0, 0.0)),
        // -X left
        (Vec3::new(-0.5, -0.5, -0.5), Vec3::new(-0.5, -0.5, 0.5), Vec3::new(-0.5, 0.5, 0.5), Vec3::new(-0.5, 0.5, -0.5), Vec3::new(-1.0, 0.0, 0.0)),
    ];
    for (p0, p1, p2, p3, n) in faces {
        let base = verts.len() as u32;
        for (p, (u, v)) in [(p0, (0.0, 0.0)), (p1, (1.0, 0.0)), (p2, (1.0, 1.0)), (p3, (0.0, 1.0))] {
            verts.push(Vertex { pos: p, normal: n, u, v, r: 1.0, g: 1.0, b: 1.0 });
        }
        push_tri(&mut idx, base, base + 1, base + 2);
        push_tri(&mut idx, base, base + 2, base + 3);
    }
    Mesh::from_u32(verts, idx)
}

fn build_sphere(radius: f32, segs: u32, rings: u32, inward: bool) -> Mesh {
    let mut verts = Vec::with_capacity(((segs + 1) * (rings + 1)) as usize);
    let mut idx = Vec::with_capacity((segs * rings * 6) as usize);
    for iy in 0..=rings {
        let v = iy as f32 / rings as f32;
        let phi = v * PI;
        let (sp, cp) = phi.sin_cos();
        for ix in 0..=segs {
            let u = ix as f32 / segs as f32;
            let theta = u * TAU;
            let (st, ct) = theta.sin_cos();
            let nx = sp * ct;
            let ny = cp;
            let nz = sp * st;
            let n = if inward {
                Vec3::new(-nx, -ny, -nz)
            } else {
                Vec3::new(nx, ny, nz)
            };
            verts.push(Vertex {
                pos: Vec3::new(nx * radius, ny * radius, nz * radius),
                normal: n,
                u,
                v,
                r: 1.0,
                g: 1.0,
                b: 1.0,
            });
        }
    }
    for iy in 0..rings {
        for ix in 0..segs {
            let a = iy * (segs + 1) + ix;
            let b = a + 1;
            let c = a + (segs + 1);
            let d = c + 1;
            if inward {
                push_tri(&mut idx, a, b, c);
                push_tri(&mut idx, b, d, c);
            } else {
                push_tri(&mut idx, a, c, b);
                push_tri(&mut idx, b, c, d);
            }
        }
    }
    Mesh::from_u32(verts, idx)
}

fn build_tapered_cylinder(r_bot: f32, r_top: f32, height: f32, segs: u32, cap_top: bool) -> Mesh {
    let mut verts = Vec::new();
    let mut idx = Vec::new();
    let slope_y = (r_bot - r_top) / height.max(1e-4);

    for iy in 0..=1 {
        let y = if iy == 0 { 0.0 } else { height };
        let r = if iy == 0 { r_bot } else { r_top };
        for ix in 0..=segs {
            let u = ix as f32 / segs as f32;
            let (s, c) = (u * TAU).sin_cos();
            let n = Vec3::new(c, slope_y, s).norm();
            verts.push(Vertex {
                pos: Vec3::new(c * r, y, s * r),
                normal: n,
                u,
                v: iy as f32,
                r: 1.0,
                g: 1.0,
                b: 1.0,
            });
        }
    }
    for ix in 0..segs {
        let a = ix;
        let b = ix + 1;
        let c = (segs + 1) + ix;
        let d = c + 1;
        push_tri(&mut idx, a, c, b);
        push_tri(&mut idx, b, c, d);
    }

    if cap_top && r_top > 0.001 {
        let center = verts.len() as u32;
        verts.push(Vertex {
            pos: Vec3::new(0.0, height, 0.0),
            normal: Vec3::UP,
            u: 0.5,
            v: 0.5,
            r: 1.0,
            g: 1.0,
            b: 1.0,
        });
        let ring0 = verts.len() as u32;
        for ix in 0..=segs {
            let u = ix as f32 / segs as f32;
            let (s, c) = (u * TAU).sin_cos();
            verts.push(Vertex {
                pos: Vec3::new(c * r_top, height, s * r_top),
                normal: Vec3::UP,
                u,
                v: 1.0,
                r: 1.0,
                g: 1.0,
                b: 1.0,
            });
        }
        for ix in 0..segs {
            push_tri(&mut idx, center, ring0 + ix + 1, ring0 + ix);
        }
    }

    Mesh::from_u32(verts, idx)
}

/// Soft tapering volumetric lighthouse beam along `+Z` (fades smoothly to zero).
fn build_light_beam(length: f32, r_near: f32, r_far: f32, segs: u32) -> Mesh {
    let mut verts = Vec::new();
    let mut idx = Vec::new();
    let rings = 6u32;
    for iz in 0..=rings {
        let f = iz as f32 / rings as f32;
        let z = 0.45 + f * length;
        let r = r_near + (r_far - r_near) * f;
        let fade = (1.0 - f) * (1.0 - f) * 0.42;
        for ix in 0..=segs {
            let u = ix as f32 / segs as f32;
            let (s, c) = (u * TAU).sin_cos();
            verts.push(Vertex {
                pos: Vec3::new(c * r, s * r, z),
                normal: Vec3::new(c, s, 0.0).norm(),
                u,
                v: f,
                r: fade,
                g: fade * 0.88,
                b: fade * 0.55,
            });
        }
    }
    for iz in 0..rings {
        for ix in 0..segs {
            let a = iz * (segs + 1) + ix;
            let b = a + 1;
            let c = a + (segs + 1);
            let d = c + 1;
            push_tri(&mut idx, a, b, c);
            push_tri(&mut idx, b, d, c);
        }
    }
    Mesh::from_u32(verts, idx)
}

/// Natural sculpted volcanic basalt headland & coastal reef terrain.
fn build_terrain_patch(cx: f32, cz: f32, radius: f32, grid_n: u32) -> Mesh {
    let side = (grid_n + 1) as usize;
    let mut verts = Vec::with_capacity(side * side);
    let mut idx = Vec::with_capacity((grid_n * grid_n * 6) as usize);
    let eps = radius / grid_n as f32;

    for iz in 0..=grid_n {
        let vz = iz as f32 / grid_n as f32;
        let z = cz + (vz * 2.0 - 1.0) * radius;
        for ix in 0..=grid_n {
            let ux = ix as f32 / grid_n as f32;
            let x = cx + (ux * 2.0 - 1.0) * radius;

            let h = seabed_elevation(x, z);
            let hx = seabed_elevation(x + eps, z) - seabed_elevation(x - eps, z);
            let hz = seabed_elevation(x, z + eps) - seabed_elevation(x, z - eps);
            let n = Vec3::new(-hx, 2.0 * eps, -hz).norm();

            let grit = fbm3(x * 4.1, z * 4.1);
            let cavity = (hx.abs() + hz.abs()) / (eps * 2.0);
            let tex = (0.54 + 0.92 * grit) / (1.0 + 0.14 * cavity);
            let (r, g, b) = if h < -0.35 {
                // Warm coastal sand & coral reef shelf
                (0.62 * tex, 0.55 * tex, 0.40 * tex)
            } else if h < 0.55 {
                // Wet dark tidal volcanic basalt rock
                let t = ((h + 0.35) / 0.90).clamp(0.0, 1.0);
                let base = 0.085 + 0.19 * t;
                (base * tex, (base * 0.98) * tex, (base * 0.95) * tex)
            } else if h < 1.55 || n.y < 0.70 {
                // Sun-bleached warm grey granite & basalt cliff
                (0.32 * tex, 0.29 * tex, 0.25 * tex)
            } else {
                // Salt-scorched grass and lichen on the upper ledges.
                let m = ((h - 1.55) / 0.85).clamp(0.0, 1.0);
                let r = (0.32 - 0.13 * m) * tex;
                let g = (0.29 - 0.09 * m) * tex;
                let b = (0.25 - 0.18 * m) * tex;
                (r, g, b)
            };

            verts.push(Vertex {
                pos: Vec3::new(x, h, z),
                normal: n,
                u: 0.05 + ux * 0.90,
                v: 0.14 + vz * 0.72 + h * 0.038,
                r: r.clamp(0.0, 1.0),
                g: g.clamp(0.0, 1.0),
                b: b.clamp(0.0, 1.0),
            });
        }
    }

    for iz in 0..grid_n {
        for ix in 0..grid_n {
            let a = iz * (grid_n + 1) + ix;
            let b = a + 1;
            let c = a + (grid_n + 1);
            let d = c + 1;
            let max_h = verts[a as usize]
                .pos
                .y
                .max(verts[b as usize].pos.y)
                .max(verts[c as usize].pos.y)
                .max(verts[d as usize].pos.y);
            if max_h < -2.6 {
                continue;
            }
            push_tri(&mut idx, a, c, b);
            push_tri(&mut idx, b, c, d);
        }
    }

    Mesh::from_u32(verts, idx)
}

impl OceanWorld {
    pub fn new() -> Self {
        Self {
            // 180x180 = 64,800 triangles for GPU (evaluated on-GPU in WGSL vertex shader)
            ocean_gpu: OceanMesh::build(180, 112.0),
            ocean_cpu: OceanMesh::build(104, 86.0),
            sky_dome: build_sphere(1050.0, 88, 44, true),
            rock_surface: RockSurface::new(),
            island: build_terrain_patch(ISLAND_CENTER.0, ISLAND_CENTER.1, 6.4, 112),
            reef_stack: build_terrain_patch(REEF_CENTER.0, REEF_CENTER.1, 3.8, 58),
            tower_band: build_tapered_cylinder(1.0, 0.915, 1.0, 28, false),
            cylinder: build_tapered_cylinder(1.0, 1.0, 1.0, 20, true),
            cone: build_tapered_cylinder(1.0, 0.02, 1.0, 24, false),
            box_mesh: build_unit_box(),
            sphere: build_sphere(1.0, 20, 12, false),
            beam_cone: build_light_beam(22.0, 0.18, 1.15, 18),
            scene: Scene::new(),
        }
    }

    /// Populate all scene nodes, lights, shadows, and wave-coupled animations.
    pub fn update(
        &mut self,
        time_sec: f32,
        yaw: f32,
        pitch: f32,
        dist: f32,
        preset: LightPreset,
        sea: SeaState,
        gpu_accel: bool,
        aa: AntiAlias,
    ) {
        if !gpu_accel {
            self.ocean_cpu.update_cpu_waves(time_sec, sea);
        }

        self.scene.clear_nodes();

        // 1. Physically matched Atmosphere + Sun / Moon + Deep Ocean Palette
        let (sun_dir, sun_col, sun_int, sky_amb, ground_amb, bg_top, bg_bot, deep_water, beam_power) =
            match preset {
                LightPreset::GoldenSunset => (
                    // Low golden sun in upper-right sky so the golden glitter path sweeps toward camera
                    Vec3::new(0.49, 0.115, -0.87).norm(),
                    Vec3::new(1.00, 0.51, 0.21),
                    2.25,
                    Vec3::new(0.42, 0.51, 0.67),
                    Vec3::new(0.24, 0.19, 0.18),
                    0xFF17365A,
                    0xFFE88652,
                    Vec3::new(0.009, 0.041, 0.064),
                    0.38,
                ),
                LightPreset::TropicalNoon => (
                    Vec3::new(0.48, 0.72, -0.50).norm(),
                    Vec3::new(1.00, 0.96, 0.88),
                    1.95,
                    Vec3::new(0.50, 0.68, 0.92),
                    Vec3::new(0.22, 0.28, 0.30),
                    0xFF17508A,
                    0xFFB8D1DC,
                    Vec3::new(0.006, 0.053, 0.087),
                    0.0,
                ),
                LightPreset::MoonlitStorm => (
                    // Crisp silver moon ahead-right casting cold silver glitter across stormy dark waves
                    Vec3::new(0.44, 0.158, -0.86).norm(),
                    Vec3::new(0.72, 0.84, 1.00),
                    0.69,
                    Vec3::new(0.18, 0.24, 0.38),
                    Vec3::new(0.08, 0.11, 0.16),
                    0xFF040A18, // starry midnight indigo zenith
                    0xFF162846, // moody stormy horizon
                    Vec3::new(0.005, 0.023, 0.049),
                    1.05,
                ),
            };

        let raw = self.scene.raw_mut();
        raw.time_sec = time_sec;
        raw.antialias = aa as u32;
        raw.show_grid = false;
        raw.gpu_culling = false;
        raw.bg_top_argb = bg_top;
        raw.bg_bottom_argb = bg_bot;
        raw.ambient_sky = sky_amb;
        raw.ambient_ground = ground_amb;
        raw.camera.fov_deg = 48.0;
        raw.camera.znear = 0.2;
        raw.camera.zfar = 1150.0;
        raw.camera.set_orbit(Vec3::new(0.25, 2.15, -2.4), yaw, pitch, dist);
        let cam_pos = raw.camera.position;

        // Slot 0: Primary directional Sun / Moon (owns 1024x1024 hardware PCF shadow map!)
        self.scene.set_light(0, sun_dir, sun_col, sun_int);

        // Keep the beacon local: a rotating directional light would illuminate
        // the entire coast and produce a second moving sun on the water.
        let beam_angle = time_sec * 0.65 + 0.55;
        // Soft hemisphere bounce fill from opposite sky
        self.scene.set_light(
            1,
            Vec3::new(-sun_dir.x, 0.50, -sun_dir.z).norm(),
            sky_amb,
            0.48,
        );

        // 2. Physical Atmospheric Sky Dome (centered on camera)
        {
            let mut mat = Material::default();
            mat.shade = ShadeMode::Sky as u32;
            mat.double_sided = true;
            if let Some(n) = self.scene.add_node(&self.sky_dome, mat) {
                n.position = cam_pos;
            }
        }

        // 3. Natural Volcanic Headland Island & Secondary Sea-Stack Reef
        {
            let mut rock = Material::pbr(Vec3::ONE, 0.0, 0.95);
            rock.shade = ShadeMode::Lambert as u32;
            rock.linear_rgb = true;
            rock.texture = &*self.rock_surface.texture;
            rock.use_vertex_color = true;
            rock.cast_shadow = true;
            rock.receive_shadow = true;
            self.scene.add_node(&self.island, rock);
            self.scene.add_node(&self.reef_stack, rock);
        }

        // 4. Striped Coastal Lighthouse atop the rocky headland
        let lh_x = ISLAND_CENTER.0 - 0.10;
        let lh_z = ISLAND_CENTER.1 - 0.15;
        let lh_base_y = seabed_elevation(lh_x, lh_z) - 0.42;

        // Octagonal-style stone foundation plinth
        {
            let plinth = Material::pbr(Vec3::new(0.42, 0.40, 0.36), 0.04, 0.82);
            if let Some(n) = self.scene.add_node(&self.cylinder, plinth) {
                n.position = Vec3::new(lh_x, lh_base_y, lh_z);
                n.scale = Vec3::new(1.04, 0.86, 1.04);
            }
        }

        // 6 alternating White & Crimson-Red tapered lighthouse bands
        let mut y_cur = lh_base_y + 0.85;
        let mut r_cur = 0.77f32;
        let iron = Material::pbr(Vec3::new(0.115, 0.135, 0.16), 0.35, 0.68);
        for band in 0..6 {
            let is_red = band == 1 || band == 4;
            let col = if is_red {
                Vec3::new(0.45, 0.047, 0.023)
            } else {
                Vec3::new(0.69, 0.65, 0.57)
            };
            let mut mat = Material::pbr(col, 0.0, 0.85);
            mat.linear_rgb = true;
            mat.shade = ShadeMode::Lambert as u32;
            let h = 0.76;
            if let Some(n) = self.scene.add_node(&self.tower_band, mat) {
                n.position = Vec3::new(lh_x, y_cur, lh_z);
                n.scale = Vec3::new(r_cur, h, r_cur);
            }
            if !is_red {
                for side in [-1.0, 1.0] {
                    if let Some(n) = self.scene.add_node(&self.box_mesh, iron) {
                        n.position = Vec3::new(lh_x, y_cur + 0.37, lh_z + side * r_cur * 0.948);
                        n.scale = Vec3::new(0.125, 0.30, 0.072);
                    }
                }
            }
            y_cur += h;
            r_cur *= 0.915;
        }

        // Cast-iron gallery balcony deck
        {
            if let Some(n) = self.scene.add_node(&self.cylinder, iron) {
                n.position = Vec3::new(lh_x, y_cur - 0.03, lh_z);
                n.scale = Vec3::new(0.81, 0.14, 0.81);
            }
            // Gallery balusters, handrail and the lantern glazing bars.
            let step = TAU / 16.0;
            for i in 0..16 {
                let angle = i as f32 * step;
                let (s, c) = angle.sin_cos();
                if let Some(n) = self.scene.add_node(&self.box_mesh, iron) {
                    n.position = Vec3::new(lh_x + c * 0.76, y_cur + 0.31, lh_z + s * 0.76);
                    n.scale = Vec3::new(0.024, 0.42, 0.024);
                }
                if i % 2 == 0 {
                    if let Some(n) = self.scene.add_node(&self.box_mesh, iron) {
                        n.position = Vec3::new(lh_x + c * 0.414, y_cur + 0.5, lh_z + s * 0.414);
                        n.scale = Vec3::new(0.045, 0.80, 0.045);
                    }
                }
                let (s, c) = (angle + step * 0.5).sin_cos();
                if let Some(n) = self.scene.add_node(&self.box_mesh, iron) {
                    n.position = Vec3::new(lh_x + c * 0.745, y_cur + 0.52, lh_z + s * 0.745);
                    n.rotation.y = -angle - step * 0.5;
                    n.scale = Vec3::new(0.028, 0.034, 0.31);
                }
            }
        }

        // Glowing warm-amber glass lantern room
        let lantern_y = y_cur + 0.14;
        {
            let mut glass = Material::pbr(Vec3::new(0.21, 0.29, 0.31), 0.15, 0.15);
            let glow = 0.08 + 1.95 * beam_power;
            glass.emissive = Vec3::new(1.0 * glow, 0.72 * glow, 0.28 * glow);
            glass.cast_shadow = false;
            glass.receive_shadow = false;
            if let Some(n) = self.scene.add_node(&self.cylinder, glass) {
                n.position = Vec3::new(lh_x, lantern_y, lh_z);
                n.scale = Vec3::new(0.41, 0.72, 0.41);
            }
        }

        // Patina-copper conical lantern dome & finial
        {
            let roof = Material::pbr(Vec3::new(0.16, 0.34, 0.30), 0.68, 0.30);
            if let Some(n) = self.scene.add_node(&self.cone, roof) {
                n.position = Vec3::new(lh_x, lantern_y + 0.70, lh_z);
                n.scale = Vec3::new(0.63, 0.51, 0.63);
            }
            if let Some(n) = self.scene.add_node(&self.sphere, roof) {
                n.position = Vec3::new(lh_x, lantern_y + 1.22, lh_z);
                n.scale = Vec3::new(0.075, 0.095, 0.075);
            }
        }

        // Subtle volumetric rotating lighthouse beams (visible at Sunset & Moonlit Storm)
        if beam_power > 0.5 {
            let mut beam_mat = Material::default();
            beam_mat.shade = ShadeMode::Unlit as u32;
            beam_mat.albedo = Vec3::new(1.0, 0.82, 0.44);
            beam_mat.use_vertex_color = true;
            beam_mat.blend = true;
            beam_mat.additive = true;
            beam_mat.double_sided = true;
            beam_mat.opacity = 0.036 * beam_power;
            for dir_sign in [0.0f32, PI] {
                if let Some(n) = self.scene.add_node(&self.beam_cone, beam_mat) {
                    n.position = Vec3::new(lh_x, lantern_y + 0.36, lh_z);
                    n.rotation = Vec3::new(-0.07, beam_angle + dir_sign, 0.0);
                }
            }
        }

        // 5. Proper Weathered Wooden Pier (pilings + longitudinal stringers + flat deck planks!)
        let pier_yaw = -0.36f32; // extends ESE out over the shallow reef
        let (sy, cy) = pier_yaw.sin_cos();
        let pier_fwd = Vec3::new(cy, 0.0, -sy);
        let pier_right = Vec3::new(sy, 0.0, cy);
        let pier_origin = Vec3::new(-1.85, 0.92, -1.65);

        let mut piling_mat = Material::pbr(Vec3::new(0.145, 0.10, 0.072), 0.02, 0.86);
        piling_mat.linear_rgb = true;
        piling_mat.shade = ShadeMode::Lambert as u32;
        let mut plank_mat = piling_mat;

        // 6 pairs of vertical timber pilings + bollards
        for i in 0..6 {
            let dist_p = (i as f32) * 1.10;
            let base = pier_origin.add(pier_fwd.scale(dist_p));
            for side in [-0.62f32, 0.62] {
                let p = base.add(pier_right.scale(side));
                if let Some(n) = self.scene.add_node(&self.cylinder, piling_mat) {
                    n.position = Vec3::new(p.x, -2.5, p.z);
                    n.scale = Vec3::new(0.11, 3.72, 0.11);
                }
            }
        }
        // Two longitudinal wooden stringer beams
        for side in [-0.52f32, 0.52] {
            let mid = pier_origin
                .add(pier_fwd.scale(2.75))
                .add(pier_right.scale(side))
                .add(Vec3::new(0.0, -0.08, 0.0));
            if let Some(n) = self.scene.add_node(&self.box_mesh, piling_mat) {
                n.world_matrix = Mat4::from_basis(
                    pier_right,
                    Vec3::UP,
                    pier_fwd,
                    mid,
                    Vec3::new(0.14, 0.14, 5.95),
                );
                n.use_custom_matrix = true;
            }
        }
        // 18 flat transverse timber deck planks
        for i in 0..18 {
            let dist_p = -0.10 + (i as f32) * 0.335;
            let pos = pier_origin.add(pier_fwd.scale(dist_p));
            plank_mat.albedo = Vec3::new(0.28, 0.20, 0.133).scale(0.78 + 0.44 * fbm3(dist_p * 7.0, 4.1));
            if let Some(n) = self.scene.add_node(&self.box_mesh, plank_mat) {
                n.world_matrix = Mat4::from_basis(
                    pier_right,
                    Vec3::UP,
                    pier_fwd,
                    pos,
                    Vec3::new(1.52, 0.075, 0.317),
                );
                n.use_custom_matrix = true;
            }
        }

        // 6. Wave-Riding Navigation Buoy (4-point physical Gerstner buoyancy & tilt!)
        {
            let bx = 4.6;
            let bz = 1.6;
            let (p_c, n_c) = sample_surface_world(bx, bz, time_sec, sea);
            let (p_x, _) = sample_surface_world(bx + 0.6, bz, time_sec, sea);
            let up = Vec3::new(n_c.x * 0.72, 1.0, n_c.z * 0.72).norm();
            let right = Vec3::new(p_x.x - p_c.x, (p_x.y - p_c.y) * 0.55, p_x.z - p_c.z).norm();
            let fwd = right.cross(up).norm();
            let right = up.cross(fwd).norm();
            let hull_pos = Vec3::new(p_c.x, p_c.y - 0.12, p_c.z);

            let hull_mat = Material::pbr(Vec3::new(0.84, 0.17, 0.13), 0.32, 0.36);
            if let Some(n) = self.scene.add_node(&self.cylinder, hull_mat) {
                n.world_matrix = Mat4::from_basis(right, up, fwd, hull_pos, Vec3::new(0.38, 0.36, 0.38));
                n.use_custom_matrix = true;
            }
            let mast_mat = Material::pbr(Vec3::new(0.92, 0.93, 0.95), 0.45, 0.30);
            if let Some(n) = self.scene.add_node(&self.cone, mast_mat) {
                let mast_pos = hull_pos.add(up.scale(0.35));
                n.world_matrix = Mat4::from_basis(right, up, fwd, mast_pos, Vec3::new(0.17, 0.73, 0.17));
                n.use_custom_matrix = true;
            }
            let blink = if (time_sec * 1.4).sin() > 0.15 { 1.0 } else { 0.18 };
            let mut lamp_mat = Material::pbr(Vec3::new(0.25, 1.0, 0.55), 0.05, 0.2);
            lamp_mat.emissive = Vec3::new(0.22 * blink, 1.35 * blink, 0.55 * blink);
            lamp_mat.cast_shadow = false;
            if let Some(n) = self.scene.add_node(&self.sphere, lamp_mat) {
                let lamp_pos = hull_pos.add(up.scale(1.09));
                n.world_matrix = Mat4::from_basis(right, up, fwd, lamp_pos, Vec3::new(0.08, 0.085, 0.08));
                n.use_custom_matrix = true;
            }
        }

        // 7. Physically-Based GPU Ocean Surface (Mode 15: SSC_SHADE_OCEAN)
        {
            let (sea_amp, chop, foam_gain) = sea.params();
            let mut water = Material::default();
            water.shade = ShadeMode::Ocean as u32;
            water.albedo = deep_water;
            water.emissive = Vec3::new(sea_amp, chop, foam_gain);
            water.metallic = 0.0;
            water.roughness = 0.020; // crisp liquid specular facets
            water.rim_strength = 1.15; // emerald wave-crest SSS
            water.receive_shadow = true;
            water.cast_shadow = false;
            water.double_sided = false;
            let ocean_mesh = if gpu_accel {
                &self.ocean_gpu.mesh
            } else {
                &self.ocean_cpu.mesh
            };
            self.scene.add_node(ocean_mesh, water);
        }
    }
}

impl Default for OceanWorld {
    fn default() -> Self {
        Self::new()
    }
}
