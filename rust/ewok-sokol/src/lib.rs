//! Safe pure-Rust bindings for `libsokol` (`sokol_desk.h` / `sokol_scene.h`).
//!
//! Automatically engages the hardware GPU backend (`Metal` on macOS, `Vulkan` /
//! `WebGPU` / `GLES3` on Unkernel/Linux, `EwokOS Hardware GPU GLES2` on GPU
//! boards) with transparent NEON fallback on CPU-only targets.

#![allow(missing_docs)]

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr;

pub const SSC_MAX_LIGHTS: usize = 16;
pub const SSC_MAX_NODES: usize = 2048;

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendKind {
    Auto = 0,
    WebGpu = 1,
    Vulkan = 2,
    Gles3 = 3,
    Metal = 4,
    SwNeon = 5,
    Dummy = 6,
}

impl BackendKind {
    pub fn from_name(name: &str) -> Self {
        match name.to_ascii_lowercase().as_str() {
            "webgpu" | "wgpu" => Self::WebGpu,
            "vulkan" | "vk" => Self::Vulkan,
            "gles3" | "gles" | "webgl" | "gl" => Self::Gles3,
            "metal" => Self::Metal,
            "sw" | "neon" | "cpu" => Self::SwNeon,
            "dummy" => Self::Dummy,
            _ => Self::Auto,
        }
    }
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadeMode {
    PbrSolid = 0,
    Wireframe = 1,
    Normals = 2,
    Hologram = 3,
    Unlit = 4,
    Lambert = 5,
    Glow = 6,
    Rune = 7,
    Range = 8,
    Shock = 9,
    Water = 10,
    Vortex = 11,
    Beacon = 12,
    Catcher = 13,
    Pool = 14,
    Ocean = 15,
    Sky = 16,
}

#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AntiAlias {
    None = 0,
    Edge = 1,
    Ssaa4x = 2,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Vec3 {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

impl Vec3 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0, z: 0.0 };
    pub const ONE: Self = Self { x: 1.0, y: 1.0, z: 1.0 };
    pub const UP: Self = Self { x: 0.0, y: 1.0, z: 0.0 };

    #[inline]
    pub const fn new(x: f32, y: f32, z: f32) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn add(self, o: Self) -> Self {
        Self::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }

    #[inline]
    pub fn sub(self, o: Self) -> Self {
        Self::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }

    #[inline]
    pub fn scale(self, s: f32) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }

    #[inline]
    pub fn dot(self, o: Self) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }

    #[inline]
    pub fn cross(self, o: Self) -> Self {
        Self::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }

    #[inline]
    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }

    #[inline]
    pub fn norm(self) -> Self {
        let l = self.len();
        if l > 1e-6 { self.scale(1.0 / l) } else { Self::UP }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Mat4 {
    pub m: [f32; 16],
}

impl Default for Mat4 {
    fn default() -> Self {
        Self::identity()
    }
}

impl Mat4 {
    pub const fn identity() -> Self {
        Self {
            m: [
                1.0, 0.0, 0.0, 0.0,
                0.0, 1.0, 0.0, 0.0,
                0.0, 0.0, 1.0, 0.0,
                0.0, 0.0, 0.0, 1.0,
            ],
        }
    }

    /// Build a column-major transform matrix from basis vectors (right, up, fwd) + translation + scale.
    pub fn from_basis(right: Vec3, up: Vec3, fwd: Vec3, pos: Vec3, scale: Vec3) -> Self {
        Self {
            m: [
                right.x * scale.x, right.y * scale.x, right.z * scale.x, 0.0,
                up.x * scale.y,    up.y * scale.y,    up.z * scale.y,    0.0,
                fwd.x * scale.z,   fwd.y * scale.z,   fwd.z * scale.z,   0.0,
                pos.x,             pos.y,             pos.z,             1.0,
            ],
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Vertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub u: f32,
    pub v: f32,
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

#[repr(C)]
pub struct RawTexture {
    pub pixels: *const u32,
    pub width: u32,
    pub height: u32,
    pub generation: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Material {
    pub shade: u32,
    pub albedo: Vec3,
    pub emissive: Vec3,
    pub metallic: f32,
    pub roughness: f32,
    pub rim_strength: f32,
    pub double_sided: bool,
    pub use_vertex_color: bool,
    pub linear_rgb: bool,
    pub flat: bool,
    pub cast_shadow: bool,
    pub receive_shadow: bool,
    pub blend: bool,
    pub additive: bool,
    pub opacity: f32,
    pub texture: *const RawTexture,
}

impl Default for Material {
    fn default() -> Self {
        Self {
            shade: ShadeMode::PbrSolid as u32,
            albedo: Vec3::ONE,
            emissive: Vec3::ZERO,
            metallic: 0.0,
            roughness: 0.5,
            rim_strength: 0.0,
            double_sided: false,
            use_vertex_color: false,
            linear_rgb: false,
            flat: false,
            cast_shadow: false,
            receive_shadow: false,
            blend: false,
            additive: false,
            opacity: 1.0,
            texture: ptr::null(),
        }
    }
}

impl Material {
    pub fn pbr(albedo: Vec3, metallic: f32, roughness: f32) -> Self {
        Self {
            shade: ShadeMode::PbrSolid as u32,
            albedo,
            metallic,
            roughness,
            cast_shadow: true,
            receive_shadow: true,
            ..Self::default()
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct Light {
    pub enabled: bool,
    pub direction: Vec3,
    pub color: Vec3,
    pub intensity: f32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub position: Vec3,
    pub target: Vec3,
    pub up: Vec3,
    pub fov_deg: f32,
    pub znear: f32,
    pub zfar: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 4.0, 12.0),
            target: Vec3::ZERO,
            up: Vec3::UP,
            fov_deg: 46.0,
            znear: 0.15,
            zfar: 240.0,
        }
    }
}

impl Camera {
    pub fn set_orbit(&mut self, target: Vec3, yaw: f32, pitch: f32, dist: f32) {
        let cp = pitch.cos();
        let sp = pitch.sin();
        let cy = yaw.cos();
        let sy = yaw.sin();
        self.target = target;
        self.position = Vec3::new(
            target.x + dist * cp * sy,
            target.y + dist * sp,
            target.z + dist * cp * cy,
        );
        self.up = Vec3::UP;
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct RawMesh {
    pub vertices: *mut Vertex,
    pub indices: *mut u16,
    pub indices32: *mut u32,
    pub vertex_count: u32,
    pub index_count: u32,
    pub vertex_cap: u32,
    pub index_cap: u32,
    pub owns_memory: bool,
    pub generation: u32,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
    pub bounds_valid: bool,
}

impl Default for RawMesh {
    fn default() -> Self {
        Self {
            vertices: ptr::null_mut(),
            indices: ptr::null_mut(),
            indices32: ptr::null_mut(),
            vertex_count: 0,
            index_count: 0,
            vertex_cap: 0,
            index_cap: 0,
            owns_memory: false,
            generation: 1,
            bounds_min: Vec3::ZERO,
            bounds_max: Vec3::ZERO,
            bounds_valid: false,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Node {
    pub active: bool,
    pub visible: bool,
    pub mesh: *const RawMesh,
    pub material: Material,
    pub position: Vec3,
    pub rotation: Vec3,
    pub scale: Vec3,
    pub world_matrix: Mat4,
    pub use_custom_matrix: bool,
}

impl Default for Node {
    fn default() -> Self {
        Self {
            active: true,
            visible: true,
            mesh: ptr::null(),
            material: Material::default(),
            position: Vec3::ZERO,
            rotation: Vec3::ZERO,
            scale: Vec3::ONE,
            world_matrix: Mat4::identity(),
            use_custom_matrix: false,
        }
    }
}

#[repr(C)]
pub struct RawScene {
    pub camera: Camera,
    pub lights: [Light; SSC_MAX_LIGHTS],
    pub ambient_sky: Vec3,
    pub ambient_ground: Vec3,
    pub bg_top_argb: u32,
    pub bg_bottom_argb: u32,
    pub show_grid: bool,
    pub antialias: u32,
    pub time_sec: f32,
    pub gpu_culling: bool,
    pub nodes: *mut Node,
    pub node_count: u32,
    pub node_capacity: u32,
    pub inline_nodes: [Node; SSC_MAX_NODES],
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Config {
    pub width: u32,
    pub height: u32,
    pub requested_backend: u32,
    pub target_fps: u32,
    pub enable_sokol_gfx: bool,
    pub headless: bool,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct RawBackendInfo {
    pub kind: u32,
    pub id: *const c_char,
    pub display_name: *const c_char,
    pub gpu_accelerated: bool,
    pub sokol_gfx_active: bool,
    pub width: u32,
    pub height: u32,
    pub driver: [u8; 80],
}

#[derive(Debug, Clone)]
pub struct BackendInfo {
    pub kind: BackendKind,
    pub id: String,
    pub display_name: String,
    pub gpu_accelerated: bool,
    pub driver: String,
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameStats {
    pub draw_us: u32,
    pub triangles_submitted: u32,
    pub triangles_rendered: u32,
    pub vertices_submitted: u32,
    pub draw_calls: u32,
    pub triangles_reused: u32,
    pub indirect_draws: u32,
    pub frame_reused: bool,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct PresentTarget {
    pub base: *mut u32,
    pub shm_id: i32,
    pub canvas_w: u32,
    pub canvas_h: u32,
    pub off_x: i32,
    pub off_y: i32,
    pub w: u32,
    pub h: u32,
    pub valid: bool,
}

enum SdeskCtx {}

#[repr(C)]
#[derive(Default)]
struct FrameView {
    pixels: *const u32,
    width: u32,
    height: u32,
    stride_pixels: u32,
}

unsafe extern "C" {
    fn sdesk_create(cfg: *const Config) -> *mut SdeskCtx;
    fn sdesk_destroy(ctx: *mut SdeskCtx);
    fn sdesk_resize(ctx: *mut SdeskCtx, width: u32, height: u32) -> bool;
    fn sdesk_switch_backend(ctx: *mut SdeskCtx, kind: u32) -> bool;
    fn sdesk_backend_available(kind: u32) -> bool;
    fn sdesk_get_info(ctx: *const SdeskCtx, out_info: *mut RawBackendInfo);
    fn sdesk_framebuffer_pixels(ctx: *mut SdeskCtx) -> *mut u32;
    fn sdesk_now_us() -> u64;

    fn ssc_scene_init(scene: *mut RawScene);
    fn ssc_scene_free(scene: *mut RawScene);
    fn ssc_scene_clear_nodes(scene: *mut RawScene);
    fn ssc_mesh_touch(mesh: *mut RawMesh);
    fn ssc_set_present_target(ctx: *mut SdeskCtx, target: *const PresentTarget);
    fn ssc_set_pipeline_depth(ctx: *mut SdeskCtx, depth: u32) -> u32;
    fn ssc_submit(ctx: *mut SdeskCtx, scene: *const RawScene) -> bool;
    fn ssc_acquire(ctx: *mut SdeskCtx, view: *mut FrameView, stats: *mut FrameStats) -> bool;
    fn ssc_release(ctx: *mut SdeskCtx);
    fn ssc_render(
        ctx: *mut SdeskCtx,
        scene: *const RawScene,
        out_argb: *mut u32,
        out_stats: *mut FrameStats,
    ) -> bool;

    fn ewok_sokol_run_xwin(
        title: *const c_char,
        req_w: u32,
        req_h: u32,
        user: *mut c_void,
        on_frame: extern "C" fn(*mut c_void, *mut u32, u32, u32, i32),
        on_drag: extern "C" fn(*mut c_void, i32, i32),
        on_key: extern "C" fn(*mut c_void, i32),
        on_wheel: extern "C" fn(*mut c_void, i32),
    ) -> c_int;
}

const _: () = assert!(size_of::<Vec3>() == 12);
const _: () = assert!(size_of::<Mat4>() == 64);
const _: () = assert!(size_of::<Vertex>() == 44);
const _: () = assert!(size_of::<Light>() == 32);
const _: () = assert!(size_of::<Camera>() == 48);
const _: () = assert!(size_of::<Material>() == 64);
const _: () = assert!(size_of::<Node>() == 184);
const _: () = assert!(size_of::<RawMesh>() == 80);

pub fn now_us() -> u64 {
    unsafe { sdesk_now_us() }
}

pub fn backend_available(kind: BackendKind) -> bool {
    unsafe { sdesk_backend_available(kind as u32) }
}

/// Owned procedural mesh backed by Rust `Vec<Vertex>` and `Vec<u32>`, bound
/// cleanly to `libsokol`'s `ssc_mesh_t` with stable pinned heap addresses.
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    raw: Box<RawMesh>,
}

impl Mesh {
    pub fn from_u32(vertices: Vec<Vertex>, indices: Vec<u32>) -> Self {
        let raw = Box::new(RawMesh::default());
        let mut m = Self { vertices, indices, raw };
        m.sync_raw();
        m
    }

    pub fn sync_raw(&mut self) {
        self.raw.vertices = self.vertices.as_mut_ptr();
        self.raw.indices = ptr::null_mut();
        self.raw.indices32 = self.indices.as_mut_ptr();
        self.raw.vertex_count = self.vertices.len() as u32;
        self.raw.index_count = self.indices.len() as u32;
        self.raw.vertex_cap = self.vertices.capacity() as u32;
        self.raw.index_cap = self.indices.capacity() as u32;
        self.raw.owns_memory = false;
        self.recompute_bounds();
        unsafe { ssc_mesh_touch(&mut *self.raw) };
    }

    pub fn touch(&mut self) {
        self.raw.vertices = self.vertices.as_mut_ptr();
        self.raw.indices32 = self.indices.as_mut_ptr();
        self.raw.vertex_count = self.vertices.len() as u32;
        self.raw.index_count = self.indices.len() as u32;
        self.recompute_bounds();
        unsafe { ssc_mesh_touch(&mut *self.raw) };
    }

    fn recompute_bounds(&mut self) {
        if self.vertices.is_empty() {
            self.raw.bounds_valid = false;
            return;
        }
        let mut lo = Vec3::new(f32::MAX, f32::MAX, f32::MAX);
        let mut hi = Vec3::new(f32::MIN, f32::MIN, f32::MIN);
        for v in &self.vertices {
            lo.x = lo.x.min(v.pos.x);
            lo.y = lo.y.min(v.pos.y);
            lo.z = lo.z.min(v.pos.z);
            hi.x = hi.x.max(v.pos.x);
            hi.y = hi.y.max(v.pos.y);
            hi.z = hi.z.max(v.pos.z);
        }
        self.raw.bounds_min = lo;
        self.raw.bounds_max = hi;
        self.raw.bounds_valid = true;
    }

    pub fn raw_ptr(&self) -> *const RawMesh {
        &*self.raw as *const RawMesh
    }
}

/// Heap-allocated Sokol scene wrapper.
pub struct Scene {
    raw: Box<RawScene>,
}

impl Scene {
    pub fn new() -> Self {
        let mut raw: Box<RawScene> = unsafe {
            let layout = std::alloc::Layout::new::<RawScene>();
            let p = std::alloc::alloc_zeroed(layout) as *mut RawScene;
            assert!(!p.is_null(), "OOM allocating RawScene");
            Box::from_raw(p)
        };
        unsafe { ssc_scene_init(&mut *raw) };
        Self { raw }
    }

    pub fn raw_mut(&mut self) -> &mut RawScene {
        &mut self.raw
    }

    pub fn raw(&self) -> &RawScene {
        &self.raw
    }

    pub fn clear_nodes(&mut self) {
        unsafe { ssc_scene_clear_nodes(&mut *self.raw) };
    }

    pub fn set_light(&mut self, slot: usize, direction: Vec3, color: Vec3, intensity: f32) {
        if slot < SSC_MAX_LIGHTS {
            self.raw.lights[slot] = Light {
                enabled: true,
                direction: direction.norm(),
                color,
                intensity,
            };
        }
    }

    pub fn disable_light(&mut self, slot: usize) {
        if slot < SSC_MAX_LIGHTS {
            self.raw.lights[slot].enabled = false;
        }
    }

    pub fn add_node(&mut self, mesh: &Mesh, material: Material) -> Option<&mut Node> {
        let idx = self.raw.node_count as usize;
        if idx >= self.raw.node_capacity as usize {
            return None;
        }
        self.raw.node_count += 1;
        unsafe {
            let node = &mut *self.raw.nodes.add(idx);
            *node = Node {
                active: true,
                visible: true,
                mesh: mesh.raw_ptr(),
                material,
                ..Node::default()
            };
            Some(node)
        }
    }
}

impl Default for Scene {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for Scene {
    fn drop(&mut self) {
        unsafe { ssc_scene_free(&mut *self.raw) };
    }
}

/// Safe RAII wrapper around `sdesk_ctx_t`.
pub struct SokolContext {
    raw: *mut SdeskCtx,
    width: u32,
    height: u32,
}

impl SokolContext {
    pub fn new(width: u32, height: u32, backend: BackendKind, headless: bool) -> Result<Self, String> {
        let cfg = Config {
            width: width.max(16),
            height: height.max(16),
            requested_backend: backend as u32,
            target_fps: 60,
            enable_sokol_gfx: false,
            headless,
        };
        let raw = unsafe { sdesk_create(&cfg) };
        if raw.is_null() {
            return Err("sdesk_create failed".to_string());
        }
        Ok(Self {
            raw,
            width: cfg.width,
            height: cfg.height,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        if width == self.width && height == self.height {
            return true;
        }
        if unsafe { sdesk_resize(self.raw, width, height) } {
            self.width = width;
            self.height = height;
            true
        } else {
            false
        }
    }

    pub fn switch_backend(&mut self, backend: BackendKind) -> bool {
        unsafe { sdesk_switch_backend(self.raw, backend as u32) }
    }

    pub fn info(&self) -> BackendInfo {
        let mut raw = RawBackendInfo {
            kind: 0,
            id: ptr::null(),
            display_name: ptr::null(),
            gpu_accelerated: false,
            sokol_gfx_active: false,
            width: 0,
            height: 0,
            driver: [0; 80],
        };
        unsafe { sdesk_get_info(self.raw, &mut raw) };
        let id = if raw.id.is_null() {
            "unknown".to_string()
        } else {
            unsafe { CStr::from_ptr(raw.id) }.to_string_lossy().into_owned()
        };
        let display_name = if raw.display_name.is_null() {
            "Sokol".to_string()
        } else {
            unsafe { CStr::from_ptr(raw.display_name) }.to_string_lossy().into_owned()
        };
        let nul = raw.driver.iter().position(|&b| b == 0).unwrap_or(raw.driver.len());
        let driver = String::from_utf8_lossy(&raw.driver[..nul]).into_owned();
        let kind = match raw.kind {
            1 => BackendKind::WebGpu,
            2 => BackendKind::Vulkan,
            3 => BackendKind::Gles3,
            4 => BackendKind::Metal,
            5 => BackendKind::SwNeon,
            6 => BackendKind::Dummy,
            _ => BackendKind::Auto,
        };
        BackendInfo {
            kind,
            id,
            display_name,
            gpu_accelerated: raw.gpu_accelerated,
            driver,
            width: raw.width,
            height: raw.height,
        }
    }

    pub fn set_present_target(&mut self, target: Option<PresentTarget>) {
        unsafe {
            match target {
                Some(t) => ssc_set_present_target(self.raw, &t),
                None => ssc_set_present_target(self.raw, ptr::null()),
            }
        }
    }

    /// Request readback overlap on an idle context. Single-buffer backends return 1.
    pub fn set_pipeline_depth(&mut self, depth: u32) -> u32 {
        unsafe { ssc_set_pipeline_depth(self.raw, depth) }
    }

    /// Submit a scene without waiting for readback. Inputs are consumed before return.
    pub fn submit(&mut self, scene: &Scene) -> bool {
        unsafe { ssc_submit(self.raw, scene.raw()) }
    }

    /// Consume the oldest submission into (pixels, row stride in pixels).
    /// Pass `None` to drain it before resizing. Even a bad output consumes the frame.
    /// The mapped GPU storage is only borrowed between acquire and release.
    pub fn finish_frame(&mut self, output: Option<(&mut [u32], usize)>) -> Result<FrameStats, String> {
        let mut view = FrameView::default();
        let mut stats = FrameStats::default();
        if !unsafe { ssc_acquire(self.raw, &mut view, &mut stats) } {
            return Err("ssc_acquire failed".into());
        }
        let result = if let Some((dst, stride)) = output {
            let (w, h) = (self.width as usize, self.height as usize);
            let pitch = view.stride_pixels as usize;
            if view.width != self.width || view.height != self.height || view.pixels.is_null()
                || pitch < w || stride < w || stride.checked_mul(h).is_none_or(|n| n > dst.len())
            {
                Err("invalid frame dimensions or stride".into())
            } else {
                // SAFETY: the acquired view guarantees h readable rows of w pixels.
                // Skip padding, which need not be initialized on the GPU.
                if pitch == w && stride == w {
                    let pixels = unsafe { std::slice::from_raw_parts(view.pixels, w * h) };
                    dst[..w * h].copy_from_slice(pixels);
                } else {
                    for y in 0..h {
                        let row = unsafe { std::slice::from_raw_parts(view.pixels.add(y * pitch), w) };
                        dst[y * stride..y * stride + w].copy_from_slice(row);
                    }
                }
                Ok(stats)
            }
        } else {
            Ok(stats)
        };
        unsafe { ssc_release(self.raw) };
        result
    }

    pub fn render_into(&mut self, scene: &Scene, out_argb: &mut [u32]) -> Result<FrameStats, String> {
        let need = (self.width as usize) * (self.height as usize);
        if out_argb.len() < need {
            return Err(format!("output buffer too small ({} < {need})", out_argb.len()));
        }
        let mut stats = FrameStats::default();
        let ok = unsafe { ssc_render(self.raw, scene.raw(), out_argb.as_mut_ptr(), &mut stats) };
        if ok {
            Ok(stats)
        } else {
            Err("ssc_render failed".to_string())
        }
    }

    pub fn render_to_framebuffer(&mut self, scene: &Scene) -> Result<FrameStats, String> {
        let mut stats = FrameStats::default();
        let ok = unsafe { ssc_render(self.raw, scene.raw(), ptr::null_mut(), &mut stats) };
        if ok {
            Ok(stats)
        } else {
            Err("ssc_render failed".to_string())
        }
    }

    pub fn framebuffer(&mut self) -> &[u32] {
        let ptr = unsafe { sdesk_framebuffer_pixels(self.raw) };
        if ptr.is_null() {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, (self.width as usize) * (self.height as usize)) }
        }
    }
}

impl Drop for SokolContext {
    fn drop(&mut self) {
        if !self.raw.is_null() {
            unsafe { sdesk_destroy(self.raw) };
            self.raw = ptr::null_mut();
        }
    }
}

/// Callback interface for EwokOS native X desktop (`libx` / `/dev/x`) fallback.
pub trait XWinHandler {
    fn on_frame(&mut self, pixels: &mut [u32], width: u32, height: u32, shm_id: i32);
    fn on_drag(&mut self, dx: i32, dy: i32);
    fn on_key(&mut self, ch: i32);
    fn on_wheel(&mut self, delta: i32);
}

/// Launch a native EwokOS X window (`/dev/x`, compatible with `xapps` X desktop).
/// Returns `Ok(())` on normal close or `Err(())` if not running under EwokOS X.
pub fn run_ewok_xwin<H: XWinHandler>(
    title: &str,
    req_w: u32,
    req_h: u32,
    handler: &mut H,
) -> Result<(), ()> {
    extern "C" fn tramp_frame<H: XWinHandler>(
        user: *mut c_void,
        pixels: *mut u32,
        w: u32,
        h: u32,
        shm_id: i32,
    ) {
        if user.is_null() || pixels.is_null() || w == 0 || h == 0 {
            return;
        }
        let hnd = unsafe { &mut *(user as *mut H) };
        let slice = unsafe { std::slice::from_raw_parts_mut(pixels, (w as usize) * (h as usize)) };
        hnd.on_frame(slice, w, h, shm_id);
    }
    extern "C" fn tramp_drag<H: XWinHandler>(user: *mut c_void, dx: i32, dy: i32) {
        if !user.is_null() {
            unsafe { &mut *(user as *mut H) }.on_drag(dx, dy);
        }
    }
    extern "C" fn tramp_key<H: XWinHandler>(user: *mut c_void, ch: i32) {
        if !user.is_null() {
            unsafe { &mut *(user as *mut H) }.on_key(ch);
        }
    }
    extern "C" fn tramp_wheel<H: XWinHandler>(user: *mut c_void, delta: i32) {
        if !user.is_null() {
            unsafe { &mut *(user as *mut H) }.on_wheel(delta);
        }
    }

    let c_title = CString::new(title).unwrap_or_else(|_| CString::new("Sokol Rust").unwrap());
    let rc = unsafe {
        ewok_sokol_run_xwin(
            c_title.as_ptr(),
            req_w,
            req_h,
            handler as *mut H as *mut c_void,
            tramp_frame::<H>,
            tramp_drag::<H>,
            tramp_key::<H>,
            tramp_wheel::<H>,
        )
    };
    if rc == 0 { Ok(()) } else { Err(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_readback_honors_padding_and_releases_before_resize() {
        for backend in [BackendKind::Auto, BackendKind::SwNeon] {
            let mut ctx = SokolContext::new(131, 80, backend, true).unwrap();
            let mut scene = Scene::new();
            let mut expected = vec![0; 131 * 80];
            let mut dst = vec![0xdeadbeef; 137 * 80];
            ctx.set_pipeline_depth(2);
            for color in [0xff123456, 0xff765432] {
                scene.raw_mut().bg_top_argb = color;
                ctx.render_into(&scene, &mut expected).unwrap();
                assert!(ctx.submit(&scene));
                assert!(!ctx.resize(128, 80));
                ctx.finish_frame(Some((&mut dst, 137))).unwrap();
                for (row, reference) in dst.chunks_exact(137).zip(expected.chunks_exact(131)) {
                    assert_eq!(&row[..131], reference);
                    assert_eq!(&row[131..], &[0xdeadbeef; 6]);
                }
            }
            assert!(ctx.submit(&scene));
            assert!(ctx.finish_frame(Some((&mut dst[..20], 137))).is_err());
            assert!(ctx.submit(&scene));
            ctx.finish_frame(None).unwrap();
            assert!(ctx.resize(128, 80));
            assert!(ctx.submit(&scene));
            ctx.finish_frame(Some((&mut dst, 128))).unwrap();
        }
    }

    #[test]
    fn gpu_context_creates_and_renders_ocean_mode() {
        let mut ctx = SokolContext::new(320, 180, BackendKind::Auto, true).expect("sdesk_create");
        let info = ctx.info();
        assert!(info.width == 320 && info.height == 180);
        #[cfg(target_os = "macos")]
        assert!(info.gpu_accelerated, "expected hardware Metal GPU on macOS, got {:?}", info);

        let mut scene = Scene::new();
        scene.raw_mut().camera.set_orbit(Vec3::ZERO, 0.4, 0.3, 8.0);
        scene.set_light(0, Vec3::new(0.5, 0.35, -0.78), Vec3::new(1.0, 0.85, 0.6), 1.8);
        let mesh = Mesh::from_u32(
            vec![
                Vertex { pos: Vec3::new(-4.0, 0.0, -4.0), normal: Vec3::UP, u: 0.0, v: 0.0, r: 4.0, g: 0.0, b: 1.0 },
                Vertex { pos: Vec3::new( 4.0, 0.0, -4.0), normal: Vec3::UP, u: 1.0, v: 0.0, r: 4.0, g: 0.0, b: 1.0 },
                Vertex { pos: Vec3::new( 4.0, 0.0,  4.0), normal: Vec3::UP, u: 1.0, v: 1.0, r: 4.0, g: 0.0, b: 1.0 },
                Vertex { pos: Vec3::new(-4.0, 0.0,  4.0), normal: Vec3::UP, u: 0.0, v: 1.0, r: 4.0, g: 0.0, b: 1.0 },
            ],
            vec![0, 2, 1, 0, 3, 2],
        );
        let mut mat = Material::default();
        mat.shade = ShadeMode::Ocean as u32;
        mat.albedo = Vec3::new(0.015, 0.085, 0.145);
        mat.emissive = Vec3::new(1.0, 0.9, 1.0);
        mat.roughness = 0.035;
        mat.rim_strength = 1.0;
        mat.receive_shadow = true;
        scene.add_node(&mesh, mat);

        let stats = ctx.render_to_framebuffer(&scene).expect("render");
        assert!(stats.triangles_submitted >= 2);
        let fb = ctx.framebuffer();
        assert_eq!(fb.len(), 320 * 180);
    }
}
