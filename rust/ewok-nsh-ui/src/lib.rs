//! Layer-2 Pure-Rust declarative UI host over `ewok-desk` + `libdui` +
//! `nsh-platform-ewokos` + `nsh-core` + `nsh-base` (**zero QuickJS / zero JS / zero TSX**).
//!
//! Apps written with `ewok-nsh-ui` compile as native `appType: "rust"` static
//! ELFs that directly use NSH's built-in Rust UI components (`nsh_base::button`,
//! `switch`, `progress`, `checkbox`, `slider`, `tabs`, `theme`, reactive
//! `signal()`, and Tailwind/builder styles) on EwokOS and Unkernel.

#![allow(unsafe_code)]

use std::ffi::{CString, c_char};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use ewok_desk::ColorScheme as DeskColorScheme;
pub use nsh_base;
pub use nsh_core;

use ewok_desk::{DeskConn, Event, Rect, Surface, button as desk_btn, lifecycle as desk_lc};
use ewok_rt::log;
use nsh_core::element::{Component, NoEvent, Root};
use nsh_core::platform::{ColorScheme as NshColorScheme, Lifecycle};
use nsh_core::{Points, ROOT_ID, Size};
use nsh_engine::{App, CacheOptions, EngineConfig, LocalEngine};
use nsh_platform_ewokos::paint::{DrawCmd, FontRole, PaintedFrame};
use nsh_platform_ewokos::raster::{ImageTable, SourceImageCache};
use nsh_platform_ewokos::{
    EwokEnvironmentOptions, EwokTextEngine, InputController, KeyAction, PointerAction, TreeSink,
    ViewTree, WireModifiers, ewokos_environment_full, paint_root_with_scheme,
};

unsafe extern "C" {
    fn ewok_nsh_ui_clear(
        pixels: *mut u32,
        w: i32,
        h: i32,
        stride_bytes: u32,
        argb: u32,
    );
    fn ewok_nsh_ui_set_clip(x: i32, y: i32, w: i32, h: i32);
    fn ewok_nsh_ui_clear_clip();
    fn ewok_nsh_ui_set_clip_rrect(x: i32, y: i32, w: i32, h: i32, r: i32);
    fn ewok_nsh_ui_clear_clip_rrect();
    fn ewok_nsh_ui_fill_rrect(
        pixels: *mut u32,
        w: i32,
        h: i32,
        stride_bytes: u32,
        x: i32,
        y: i32,
        rw: i32,
        rh: i32,
        radius: i32,
        argb: u32,
    );
    fn ewok_nsh_ui_gradient(
        pixels: *mut u32,
        w: i32,
        h: i32,
        stride_bytes: u32,
        x: i32,
        y: i32,
        rw: i32,
        rh: i32,
        radius: i32,
        c0: u32,
        c1: u32,
        horizontal: u8,
    );
    fn ewok_nsh_ui_stroke_rrect(
        pixels: *mut u32,
        w: i32,
        h: i32,
        stride_bytes: u32,
        x: i32,
        y: i32,
        rw: i32,
        rh: i32,
        radius: i32,
        thickness: i32,
        argb: u32,
    );
    fn ewok_nsh_ui_shadow(
        pixels: *mut u32,
        w: i32,
        h: i32,
        stride_bytes: u32,
        x: i32,
        y: i32,
        rw: i32,
        rh: i32,
        radius: i32,
        blur: i32,
        dx: i32,
        dy: i32,
        argb: u32,
    );
    fn ewok_nsh_ui_draw_text(
        pixels: *mut u32,
        w: i32,
        h: i32,
        stride_bytes: u32,
        x: i32,
        y: i32,
        argb: u32,
        size: i32,
        bold: u8,
        role: i32,
        has_clip: u8,
        cx: i32,
        cy: i32,
        cw: i32,
        ch: i32,
        text: *const c_char,
    );
    fn ewok_nsh_ui_blit_argb(
        pixels: *mut u32,
        w: i32,
        h: i32,
        stride_bytes: u32,
        src: *const u32,
        sw: u32,
        sh: u32,
        dx: i32,
        dy: i32,
        has_clip: u8,
        cx: i32,
        cy: i32,
        cw: i32,
        ch: i32,
    );
}

/// Configuration for launching a pure-Rust declarative UI application.
#[derive(Clone, Debug)]
pub struct UiAppConfig {
    /// Window title shown in the native titlebar and taskbar.
    pub title: String,
    /// Desktop application identifier (e.g. `"os.app.RustNshUiDemo"`).
    pub app_id: String,
    /// Initial window content width in logical points (scaled by display HiDPI factor).
    pub width: u32,
    /// Initial window content height in logical points (scaled by display HiDPI factor).
    pub height: u32,
    /// Optional initial window position `(x, y)` in logical points.
    pub position: Option<(i32, i32)>,
    /// Optional explicit window color scheme override (`None` follows system theme).
    pub color_scheme: Option<DeskColorScheme>,
}

impl UiAppConfig {
    /// Creates a new configuration with sensible desktop defaults (`640 × 440` logical pt).
    pub fn new(title: impl Into<String>, app_id: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            app_id: app_id.into(),
            width: 640,
            height: 440,
            position: None,
            color_scheme: None,
        }
    }

    /// Sets the initial content window dimensions in logical points.
    pub const fn with_size(mut self, width: u32, height: u32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    /// Sets the initial window position `(x, y)` in logical points.
    pub const fn with_position(mut self, x: i32, y: i32) -> Self {
        self.position = Some((x, y));
        self
    }

    /// Forces a per-window color scheme instead of following system theme.
    pub const fn with_color_scheme(mut self, scheme: DeskColorScheme) -> Self {
        self.color_scheme = Some(scheme);
        self
    }
}

fn ewokos_task_runtime() -> tokio::runtime::Handle {
    static RT: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("ewok-nsh-ui")
            .enable_time()
            .build()
            .expect("ewokos tokio timer runtime starts")
    })
    .handle()
    .clone()
}

fn to_nsh_scheme(s: DeskColorScheme) -> NshColorScheme {
    match s {
        DeskColorScheme::Dark => NshColorScheme::Dark,
        DeskColorScheme::Light => NshColorScheme::Light,
    }
}

fn wire_modifiers_from_desk(mods: u32) -> WireModifiers {
    WireModifiers(mods)
}

fn desk_button_to_wire(btn: u32) -> u32 {
    if (btn & desk_btn::LEFT) != 0 {
        1
    } else if (btn & desk_btn::MIDDLE) != 0 {
        2
    } else if (btn & desk_btn::RIGHT) != 0 {
        3
    } else {
        0
    }
}

fn desk_keycode_name(keycode: u32) -> &'static str {
    match keycode {
        1 => "Escape",
        14 => "Backspace",
        15 => "Tab",
        28 => "Enter",
        57 => "Space",
        103 => "ArrowUp",
        105 => "ArrowLeft",
        106 => "ArrowRight",
        108 => "ArrowDown",
        111 => "Delete",
        _ => "Unidentified",
    }
}

#[inline]
fn intersect_clip(a: [i32; 4], b: [i32; 4]) -> [i32; 4] {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    [x0, y0, (x1 - x0).max(0), (y1 - y0).max(0)]
}

#[inline]
fn rects_intersect(a: [i32; 4], b: [i32; 4]) -> bool {
    a[2] > 0
        && a[3] > 0
        && b[2] > 0
        && b[3] > 0
        && a[0] < b[0] + b[2]
        && a[0] + a[2] > b[0]
        && a[1] < b[1] + b[3]
        && a[1] + a[3] > b[1]
}

#[inline]
fn union_rect(a: Option<Rect>, b: Rect) -> Option<Rect> {
    if b.w <= 0 || b.h <= 0 {
        return a;
    }
    match a {
        None => Some(b),
        Some(r) => {
            let x0 = r.x.min(b.x);
            let y0 = r.y.min(b.y);
            let x1 = (r.x + r.w).max(b.x + b.w);
            let y1 = (r.y + r.h).max(b.y + b.h);
            Some(Rect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0)))
        }
    }
}

#[inline]
fn clamp_rect(r: Rect, w: i32, h: i32) -> Option<Rect> {
    let x0 = r.x.clamp(0, w);
    let y0 = r.y.clamp(0, h);
    let x1 = (r.x + r.w).clamp(0, w);
    let y1 = (r.y + r.h).clamp(0, h);
    if x1 > x0 && y1 > y0 {
        Some(Rect::new(x0, y0, x1 - x0, y1 - y0))
    } else {
        None
    }
}

/// Computes the conservative bounding damage rectangle between two consecutive
/// painted frames.
///
/// Returns `Ok(None)` when the frames are pixel-identical (caller can skip
/// rasterizing and committing completely), `Ok(Some(rect))` for localized
/// updates, or `Err(())` when a full-surface repaint is required (clear color
/// changed or clip structure shifted).
fn diff_frame_damage(
    prev: Option<&PaintedFrame>,
    next: &PaintedFrame,
    w: i32,
    h: i32,
) -> Result<Option<Rect>, ()> {
    let Some(prev) = prev else {
        return Err(());
    };
    if prev.clear != next.clear {
        return Err(());
    }
    if prev.ops == next.ops {
        return Ok(None);
    }

    // Find common prefix and suffix to isolate changed op range quickly.
    let mut prefix = 0usize;
    let min_len = prev.ops.len().min(next.ops.len());
    while prefix < min_len && prev.ops[prefix] == next.ops[prefix] {
        prefix += 1;
    }
    let mut prev_end = prev.ops.len();
    let mut next_end = next.ops.len();
    while prev_end > prefix && next_end > prefix && prev.ops[prev_end - 1] == next.ops[next_end - 1]
    {
        prev_end -= 1;
        next_end -= 1;
    }

    let mut dmg: Option<Rect> = None;
    for op in &prev.ops[prefix..prev_end] {
        match op.bounds() {
            Some([x, y, bw, bh]) => {
                // Pad by 2 px for anti-aliased edge coverage.
                dmg = union_rect(dmg, Rect::new(x - 2, y - 2, bw + 4, bh + 4));
            }
            None => return Err(()),
        }
    }
    for op in &next.ops[prefix..next_end] {
        match op.bounds() {
            Some([x, y, bw, bh]) => {
                dmg = union_rect(dmg, Rect::new(x - 2, y - 2, bw + 4, bh + 4));
            }
            None => return Err(()),
        }
    }

    match dmg.and_then(|r| clamp_rect(r, w, h)) {
        Some(r) => {
            // If damage covers > 70% of the surface, full commit avoids clip overhead.
            let area = (r.w as i64) * (r.h as i64);
            let full = (w.max(1) as i64) * (h.max(1) as i64);
            if area * 10 >= full * 7 {
                Err(())
            } else {
                Ok(Some(r))
            }
        }
        None => Ok(None),
    }
}

/// Renders a `PaintedFrame` into an `ewok_desk::Surface` via `libdui`.
///
/// When `dirty_clip` is `Some(r)`, clears and draws only operations overlapping
/// `r`, cutting CPU cost on localized reactive state updates.
pub fn render_frame_to_surface(
    surface: &mut Surface,
    frame: &PaintedFrame,
    images: &ImageTable,
    dirty_clip: Option<Rect>,
) {
    let w = surface.width() as i32;
    let h = surface.height() as i32;
    let stride = surface.stride_bytes();
    let pixels = surface.pixels_mut();
    if pixels.is_empty() || w <= 0 || h <= 0 {
        return;
    }
    let ptr = pixels.as_mut_ptr();

    let base_clip = dirty_clip.and_then(|r| clamp_rect(r, w, h));
    unsafe {
        ewok_nsh_ui_clear_clip();
        if let Some(c) = base_clip {
            ewok_nsh_ui_set_clip(c.x, c.y, c.w, c.h);
            ewok_nsh_ui_fill_rrect(ptr, w, h, stride, c.x, c.y, c.w, c.h, 0, frame.clear);
        } else {
            ewok_nsh_ui_clear(ptr, w, h, stride, frame.clear);
        }
    }

    let mut clip_stack: Vec<([i32; 4], Option<[i32; 5]>)> = Vec::with_capacity(16);
    if let Some(c) = base_clip {
        clip_stack.push(([c.x, c.y, c.w, c.h], None));
    }

    for op in &frame.ops {
        let active_clip = clip_stack.last().map(|c| c.0);
        let active_rclip = clip_stack.last().and_then(|c| c.1);
        match op {
            DrawCmd::ClipPush { x, y, w: cw, h: ch, radius } => {
                let rect = [*x, *y, *cw, *ch];
                let eff = match active_clip {
                    Some(prev) => intersect_clip(prev, rect),
                    None => rect,
                };
                let eff_rr = if *radius > 0 {
                    Some([*x, *y, *cw, *ch, *radius])
                } else {
                    active_rclip
                };
                if clip_stack.len() < 16 {
                    clip_stack.push((eff, eff_rr));
                }
                unsafe {
                    ewok_nsh_ui_set_clip(eff[0], eff[1], eff[2], eff[3]);
                    if let Some([rx, ry, rw, rh, rr]) = eff_rr {
                        ewok_nsh_ui_set_clip_rrect(rx, ry, rw, rh, rr);
                    } else {
                        ewok_nsh_ui_clear_clip_rrect();
                    }
                }
            }
            DrawCmd::ClipPop => {
                let min_len = usize::from(base_clip.is_some());
                if clip_stack.len() > min_len {
                    clip_stack.pop();
                }
                unsafe {
                    if let Some((prev, prev_rr)) = clip_stack.last().copied() {
                        ewok_nsh_ui_set_clip(prev[0], prev[1], prev[2], prev[3]);
                        if let Some([rx, ry, rw, rh, rr]) = prev_rr {
                            ewok_nsh_ui_set_clip_rrect(rx, ry, rw, rh, rr);
                        } else {
                            ewok_nsh_ui_clear_clip_rrect();
                        }
                    } else {
                        ewok_nsh_ui_clear_clip();
                    }
                }
            }
            DrawCmd::Shadow { x, y, w: rw, h: rh, radius, blur, dx, dy, color } => {
                if let Some(c) = active_clip
                    && let Some(b) = op.bounds()
                    && !rects_intersect(b, c)
                {
                    continue;
                }
                unsafe {
                    ewok_nsh_ui_shadow(ptr, w, h, stride, *x, *y, *rw, *rh, *radius, *blur, *dx, *dy, *color);
                }
            }
            DrawCmd::Rect { x, y, w: rw, h: rh, radius, fill } => {
                if let Some(c) = active_clip
                    && !rects_intersect([*x, *y, *rw, *rh], c)
                {
                    continue;
                }
                unsafe {
                    ewok_nsh_ui_fill_rrect(ptr, w, h, stride, *x, *y, *rw, *rh, *radius, *fill);
                }
            }
            DrawCmd::Gradient { x, y, w: rw, h: rh, radius, c0, c1, horizontal } => {
                if let Some(c) = active_clip
                    && !rects_intersect([*x, *y, *rw, *rh], c)
                {
                    continue;
                }
                unsafe {
                    ewok_nsh_ui_gradient(
                        ptr,
                        w,
                        h,
                        stride,
                        *x,
                        *y,
                        *rw,
                        *rh,
                        *radius,
                        *c0,
                        *c1,
                        u8::from(*horizontal),
                    );
                }
            }
            DrawCmd::Border { x, y, w: rw, h: rh, radius, stroke_w, stroke } => {
                if let Some(c) = active_clip
                    && !rects_intersect([*x, *y, *rw, *rh], c)
                {
                    continue;
                }
                unsafe {
                    ewok_nsh_ui_stroke_rrect(
                        ptr,
                        w,
                        h,
                        stride,
                        *x,
                        *y,
                        *rw,
                        *rh,
                        *radius,
                        (*stroke_w).max(1),
                        *stroke,
                    );
                }
            }
            DrawCmd::Text { x, y, text, color, size, bold, role, .. } => {
                if text.is_empty() {
                    continue;
                }
                if let Some(c) = active_clip
                    && let Some(b) = op.bounds()
                    && !rects_intersect(b, c)
                {
                    continue;
                }
                let Ok(c_text) = CString::new(&**text) else {
                    continue;
                };
                let role_id = match role {
                    FontRole::Mono => 1,
                    FontRole::Title => 2,
                    FontRole::Ui => 0,
                };
                let (hc, cx, cy, cw, ch) = match active_clip {
                    Some([cx, cy, cw, ch]) => (1u8, cx, cy, cw, ch),
                    None => (0u8, 0, 0, 0, 0),
                };
                unsafe {
                    ewok_nsh_ui_draw_text(
                        ptr,
                        w,
                        h,
                        stride,
                        *x,
                        *y,
                        *color,
                        *size as i32,
                        u8::from(*bold),
                        role_id,
                        hc,
                        cx,
                        cy,
                        cw,
                        ch,
                        c_text.as_ptr(),
                    );
                }
            }
            DrawCmd::Image { id, x, y, w: iw, h: ih } => {
                if let Some(c) = active_clip
                    && !rects_intersect([*x, *y, *iw as i32, *ih as i32], c)
                {
                    continue;
                }
                if let Some((sw, sh, data)) = images.get_strip(*id) {
                    let (hc, cx, cy, cw, ch) = match active_clip {
                        Some([cx, cy, cw, ch]) => (1u8, cx, cy, cw, ch),
                        None => (0u8, 0, 0, 0, 0),
                    };
                    unsafe {
                        ewok_nsh_ui_blit_argb(
                            ptr,
                            w,
                            h,
                            stride,
                            data.as_ptr().cast::<u32>(),
                            sw,
                            sh,
                            *x,
                            *y,
                            hc,
                            cx,
                            cy,
                            cw,
                            ch,
                        );
                    }
                }
            }
        }
    }

    unsafe { ewok_nsh_ui_clear_clip() };
}

/// Runs a pure-Rust NSH component as a standalone native Desk application.
///
/// Connects to `deskd`, mounts `C` inside `nsh_engine::LocalEngine` using
/// `App::Rust` (zero QuickJS), handles input/resize/theme events, and presents
/// anti-aliased frames directly into shared memory via `libdui`.
pub fn run<C>(cfg: UiAppConfig) -> i32
where
    C: Component<Props = (), Event = NoEvent> + 'static,
{
    let conn = match DeskConn::connect(None) {
        Ok(c) => c,
        Err(e) => {
            log::error(&format!("ewok-nsh-ui: {e}"));
            return 1;
        }
    };

    let display = conn.display(0).unwrap_or_default();
    let ui_scale = if display.scale_milli >= 500 {
        display.scale()
    } else {
        1.0
    };
    let refresh_hz = if display.refresh_hz >= 30 {
        display.refresh_hz
    } else {
        60
    };

    let (mut sys_scheme, mut accent_argb) = match conn.theme() {
        Ok(t) => (t.color_scheme, t.accent_argb),
        Err(_) => (DeskColorScheme::Dark, 0xFF0A_84FF),
    };
    let eff_scheme = |sys: DeskColorScheme| cfg.color_scheme.unwrap_or(sys);

    let phys_w = ((cfg.width as f32) * ui_scale).round().max(160.0) as u32;
    let phys_h = ((cfg.height as f32) * ui_scale).round().max(120.0) as u32;
    let mut wb = conn
        .window(&cfg.title)
        .app_id(&cfg.app_id)
        .size(phys_w, phys_h);
    if let Some((lx, ly)) = cfg.position {
        let px_x = ((lx as f32) * ui_scale).round() as i32;
        let px_y = ((ly as f32) * ui_scale).round() as i32;
        wb = wb.position(px_x, px_y);
    }
    if let Some(ov) = cfg.color_scheme {
        wb = wb.color_scheme(ov);
    }
    let mut win = match wb.build() {
        Ok(w) => w,
        Err(e) => {
            log::error(&format!("ewok-nsh-ui: window create failed: {e}"));
            return 1;
        }
    };
    let min_w = (320.0 * ui_scale).round() as i32;
    let min_h = (240.0 * ui_scale).round() as i32;
    let _ = win.set_size_hints(min_w, min_h, 0, 0);

    let init_w = win.width().max(1);
    let init_h = win.height().max(1);
    let viewport = Size {
        width: Points(init_w as f32),
        height: Points(init_h as f32),
    };

    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let dirty_flag = Arc::new(Mutex::new(true));
    let dirty_wake = Arc::clone(&dirty_flag);
    let sink = TreeSink::new(
        Arc::clone(&tree),
        Arc::new(move || {
            if let Ok(mut d) = dirty_wake.lock() {
                *d = true;
            }
        }),
    );

    let mut engine_cfg = EngineConfig::new(App::Rust(Root::of::<C>()));
    engine_cfg.viewport = viewport;
    engine_cfg.cache = CacheOptions::off();
    engine_cfg.runtime = Some(ewokos_task_runtime());
    engine_cfg.environment = ewokos_environment_full(&EwokEnvironmentOptions {
        width: init_w,
        height: init_h,
        color_scheme: to_nsh_scheme(eff_scheme(sys_scheme)),
        accent_argb,
        ui_scale,
        idiom: None,
        safe_area_px: [0, 0, 0, 0],
        keyboard_height_px: 0,
        keyboard_duration_ms: 0,
        lifecycle: Lifecycle::Active,
    });

    let text_engine = EwokTextEngine::from_builtin().unwrap_or_else(|| EwokTextEngine::new(None));
    let mut engine = match LocalEngine::start(engine_cfg, text_engine.clone(), sink) {
        Some(e) => e,
        None => {
            log::error("ewok-nsh-ui: LocalEngine::start returned None");
            return 1;
        }
    };
    let control = engine.control();

    let mut input = InputController::new();
    input.set_ui_scale(ui_scale);
    input.set_refresh_hz(refresh_hz);
    input.set_smooth_scroll(true);

    let mut source_images = SourceImageCache::default();
    let mut images = ImageTable::default();
    let mut last_frame: Option<PaintedFrame>;
    let mut swap_idx: usize = 0;
    let mut buf_full_dirty: [bool; 2] = [true, true];
    let mut buf_damage: [Option<Rect>; 2] = [None, None];
    let mut current_lifecycle: u32 = desk_lc::ACTIVE;
    let mut bg_since: Option<Instant> = None;
    const BG_RECLAIM_GRACE: Duration = Duration::from_millis(1500);

    engine.pump();
    {
        let mut t = tree.lock().unwrap();
        let _ = t.take_dirty_roots();
        images.begin_frame();
        let frame = paint_root_with_scheme(
            &t,
            ROOT_ID,
            (win.width() as f32, win.height() as f32),
            false,
            to_nsh_scheme(eff_scheme(sys_scheme)),
            &text_engine,
            None,
            &mut source_images,
            &mut images,
        );
        render_frame_to_surface(win.surface_mut(), &frame, &images, None);
        images.end_frame();
        last_frame = Some(frame);
        buf_full_dirty[swap_idx] = false;
        buf_damage[swap_idx] = None;
        swap_idx ^= 1;
    }
    let _ = win.show();
    let _ = win.present();
    *dirty_flag.lock().unwrap() = false;

    let mut next_scroll_tick: Option<Instant> = None;

    let nsh_lifecycle_for = |raw: u32| match raw {
        desk_lc::ACTIVE => Lifecycle::Active,
        desk_lc::INACTIVE => Lifecycle::Inactive,
        _ => Lifecycle::Background,
    };

    loop {
        let timeout = if next_scroll_tick.is_some() {
            8
        } else if win.is_surface_reclaimed() {
            1000
        } else if bg_since.is_some() {
            200
        } else {
            32
        };
        let first_ev = match conn.wait_event(timeout) {
            Ok(ev) => ev,
            Err(_) => break,
        };

        let mut events = Vec::with_capacity(8);
        if let Some(ev) = first_ev {
            events.push(ev);
        }
        while let Some(ev) = conn.peek_event() {
            events.push(ev);
            if events.len() >= 32 {
                break;
            }
        }

        let mut should_exit = false;
        let mut force_repaint = false;
        let mut needs_surface_restore = false;

        for ev in events {
            match ev {
                Event::Close { win_id, .. } if win_id == win.id() => {
                    should_exit = true;
                }
                Event::Lifecycle { win_id, state, .. } if win_id == win.id() => {
                    if state != current_lifecycle {
                        current_lifecycle = state;
                        control.set_environment(ewokos_environment_full(&EwokEnvironmentOptions {
                            width: win.width().max(1),
                            height: win.height().max(1),
                            color_scheme: to_nsh_scheme(eff_scheme(sys_scheme)),
                            accent_argb,
                            ui_scale,
                            idiom: None,
                            safe_area_px: [0, 0, 0, 0],
                            keyboard_height_px: 0,
                            keyboard_duration_ms: 0,
                            lifecycle: nsh_lifecycle_for(state),
                        }));
                    }
                    match state {
                        desk_lc::ACTIVE | desk_lc::INACTIVE => {
                            bg_since = None;
                            if win.is_surface_reclaimed() {
                                needs_surface_restore = true;
                            }
                        }
                        desk_lc::BACKGROUND => {
                            if bg_since.is_none() {
                                bg_since = Some(Instant::now());
                            }
                        }
                        desk_lc::SUSPENDED => {
                            bg_since = Some(Instant::now() - BG_RECLAIM_GRACE);
                        }
                        _ => {}
                    }
                }
                Event::Configure(conf) if conf.win_id == win.id() => {
                    if let Ok(resized) = win.apply_configure(conf)
                        && resized
                    {
                        let nw = win.width().max(1);
                        let nh = win.height().max(1);
                        let new_vp = Size {
                            width: Points(nw as f32),
                            height: Points(nh as f32),
                        };
                        tree.lock().unwrap().set_viewport(new_vp);
                        control.resize(new_vp);
                        last_frame = None;
                        buf_full_dirty = [true, true];
                        buf_damage = [None, None];
                        swap_idx = 0;
                        force_repaint = true;
                    }
                }
                Event::ThemeChanged {
                    color_scheme,
                    accent_argb: new_accent,
                    ..
                } => {
                    sys_scheme = color_scheme;
                    if new_accent != 0 {
                        accent_argb = new_accent;
                    }
                    control.set_environment(ewokos_environment_full(&EwokEnvironmentOptions {
                        width: win.width().max(1),
                        height: win.height().max(1),
                        color_scheme: to_nsh_scheme(eff_scheme(sys_scheme)),
                        accent_argb,
                        ui_scale,
                        idiom: None,
                        safe_area_px: [0, 0, 0, 0],
                        keyboard_height_px: 0,
                        keyboard_duration_ms: 0,
                        lifecycle: nsh_lifecycle_for(current_lifecycle),
                    }));
                    buf_full_dirty = [true, true];
                    buf_damage = [None, None];
                    force_repaint = true;
                }
                Event::FocusIn { win_id } if win_id == win.id() => {
                    bg_since = None;
                    if win.is_surface_reclaimed() {
                        needs_surface_restore = true;
                    }
                    let mut t = tree.lock().unwrap();
                    input.handle_window_focus(&mut t, &control, true);
                }
                Event::FocusOut { win_id } if win_id == win.id() => {
                    let mut t = tree.lock().unwrap();
                    input.handle_window_blur(&mut t, &control);
                }
                Event::PointerEnter { x, y, .. } => {
                    if win.is_surface_reclaimed() {
                        bg_since = None;
                        needs_surface_restore = true;
                    }
                    let (lx, ly) = win.to_local(x, y);
                    let mut t = tree.lock().unwrap();
                    input.handle_pointer(
                        &mut t,
                        &control,
                        PointerAction::Move,
                        lx,
                        ly,
                        0,
                        WireModifiers::default(),
                    );
                }
                Event::PointerMotion { x, y, modifiers, .. } => {
                    let (lx, ly) = win.to_local(x, y);
                    let mut t = tree.lock().unwrap();
                    input.handle_pointer(
                        &mut t,
                        &control,
                        PointerAction::Move,
                        lx,
                        ly,
                        0,
                        wire_modifiers_from_desk(modifiers),
                    );
                }
                Event::PointerLeave { .. } => {
                    let mut t = tree.lock().unwrap();
                    input.handle_window_focus(&mut t, &control, false);
                }
                Event::PointerButton {
                    x,
                    y,
                    button: btn,
                    buttons,
                    modifiers,
                    ..
                } => {
                    if win.is_surface_reclaimed() {
                        bg_since = None;
                        needs_surface_restore = true;
                    }
                    let (lx, ly) = win.to_local(x, y);
                    let action = if (buttons & btn) != 0 {
                        PointerAction::Down
                    } else {
                        PointerAction::Up
                    };
                    let mut t = tree.lock().unwrap();
                    input.handle_pointer(
                        &mut t,
                        &control,
                        action,
                        lx,
                        ly,
                        desk_button_to_wire(btn),
                        wire_modifiers_from_desk(modifiers),
                    );
                }
                Event::PointerAxis {
                    x,
                    y,
                    axis,
                    value,
                    modifiers,
                    ..
                } => {
                    let (lx, ly) = win.to_local(x, y);
                    let (dx, dy) = if axis == 1 { (value, 0) } else { (0, value) };
                    let mut t = tree.lock().unwrap();
                    input.handle_wheel(
                        &mut t,
                        &control,
                        lx,
                        ly,
                        dx,
                        dy,
                        wire_modifiers_from_desk(modifiers),
                    );
                }
                Event::KeyPress {
                    keycode,
                    modifiers,
                    ..
                } => {
                    let mut t = tree.lock().unwrap();
                    input.handle_key(
                        &mut t,
                        &control,
                        KeyAction::Down,
                        desk_keycode_name(keycode),
                        None,
                        wire_modifiers_from_desk(modifiers),
                    );
                }
                Event::KeyRelease {
                    keycode,
                    modifiers,
                    ..
                } => {
                    let mut t = tree.lock().unwrap();
                    input.handle_key(
                        &mut t,
                        &control,
                        KeyAction::Up,
                        desk_keycode_name(keycode),
                        None,
                        wire_modifiers_from_desk(modifiers),
                    );
                }
                Event::TextInput { text, .. } => {
                    let mut t = tree.lock().unwrap();
                    input.handle_key(
                        &mut t,
                        &control,
                        KeyAction::Down,
                        "Unidentified",
                        Some(&text),
                        WireModifiers::default(),
                    );
                }
                _ => {}
            }
        }

        if should_exit {
            break;
        }

        // Foreground restore: reallocate SHM and immediately paint cached frame
        // so returning from background/minimize never flashes black.
        if needs_surface_restore && win.is_surface_reclaimed() {
            if win.restore_surface().unwrap_or(false) {
                buf_full_dirty = [true, true];
                buf_damage = [None, None];
                swap_idx = 0;
                if let Some(ref cached) = last_frame {
                    render_frame_to_surface(win.surface_mut(), cached, &images, None);
                    let _ = win.present();
                    buf_full_dirty[swap_idx] = false;
                    swap_idx ^= 1;
                } else {
                    force_repaint = true;
                }
            }
        }

        // Background SHM reclaim: once the window has remained in BACKGROUND
        // past the grace period (or immediately on SUSPENDED), release 100% of
        // its SHM framebuffer while preserving app state & cached frame.
        if !win.is_surface_reclaimed()
            && let Some(since) = bg_since
            && since.elapsed() >= BG_RECLAIM_GRACE
        {
            let freed_kb = win.shm_bytes() / 1024;
            if win.reclaim_surface().unwrap_or(false) {
                log::info(&format!(
                    "ewok-nsh-ui: reclaimed background SHM ({} KB freed)",
                    freed_kb
                ));
                source_images.clear();
                next_scroll_tick = None;
                continue;
            }
        }

        // While SHM is reclaimed in background, skip scrolling & frame painting.
        if win.is_surface_reclaimed() {
            continue;
        }

        {
            let mut t = tree.lock().unwrap();
            next_scroll_tick = input.tick_scroll(&mut t, &control, Instant::now());
        }

        let frame_requested = {
            let mut t = tree.lock().unwrap();
            t.sync_root_sizes(&control);
            std::mem::take(&mut t.frame_requested)
        };
        if frame_requested {
            control.frame();
        }
        let _ = engine.pump();
        for _ in 0..4 {
            let (new_roots, actions_dispatched) = {
                let mut t = tree.lock().unwrap();
                let pending = !t.pending_root_sizes.is_empty();
                t.sync_root_sizes(&control);
                let actions = t.drain_pending_actions(&control);
                (pending, actions)
            };
            if !new_roots && !actions_dispatched {
                break;
            }
            let _ = engine.pump();
        }

        let (dirty_all, dirty_roots) = {
            let mut t = tree.lock().unwrap();
            t.take_dirty_roots()
        };
        let flagged = {
            let mut f = dirty_flag.lock().unwrap();
            let v = *f;
            *f = false;
            v
        };

        if force_repaint || flagged || dirty_all || !dirty_roots.is_empty() {
            let w = win.width() as i32;
            let h = win.height() as i32;
            let frame = {
                let t = tree.lock().unwrap();
                images.begin_frame();
                paint_root_with_scheme(
                    &t,
                    ROOT_ID,
                    (w as f32, h as f32),
                    false,
                    to_nsh_scheme(eff_scheme(sys_scheme)),
                    &text_engine,
                    None,
                    &mut source_images,
                    &mut images,
                )
            };

            let diff = if force_repaint {
                Err(())
            } else {
                diff_frame_damage(last_frame.as_ref(), &frame, w, h)
            };

            match diff {
                Ok(None) if !buf_full_dirty[swap_idx] && buf_damage[swap_idx].is_none() => {
                    // Frame is identical to what's already presented; skip raster & commit.
                    images.end_frame();
                }
                Ok(new_dmg) => {
                    if let Some(d) = new_dmg {
                        buf_damage[0] = union_rect(buf_damage[0], d);
                        buf_damage[1] = union_rect(buf_damage[1], d);
                    }
                    let draw_clip = if buf_full_dirty[swap_idx] {
                        None
                    } else {
                        buf_damage[swap_idx]
                    };
                    render_frame_to_surface(win.surface_mut(), &frame, &images, draw_clip);
                    images.end_frame();
                    let commit_rect = draw_clip.or(new_dmg);
                    if let Some(r) = commit_rect {
                        let _ = win.present_damage(&[r]);
                    } else {
                        let _ = win.present();
                    }
                    buf_full_dirty[swap_idx] = false;
                    buf_damage[swap_idx] = None;
                    swap_idx ^= 1;
                    last_frame = Some(frame);
                }
                Err(()) => {
                    buf_full_dirty = [true, true];
                    buf_damage = [None, None];
                    render_frame_to_surface(win.surface_mut(), &frame, &images, None);
                    images.end_frame();
                    let _ = win.present();
                    buf_full_dirty[swap_idx] = false;
                    swap_idx ^= 1;
                    last_frame = Some(frame);
                }
            }
        }
    }

    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_frame_damage_detects_identical_and_localized_changes() {
        let base_ops = vec![
            DrawCmd::Rect {
                x: 10,
                y: 10,
                w: 100,
                h: 40,
                radius: 8,
                fill: 0xFF222222,
            },
            DrawCmd::Rect {
                x: 10,
                y: 60,
                w: 80,
                h: 24,
                radius: 6,
                fill: 0xFF38BDF8,
            },
        ];
        let base = PaintedFrame {
            clear: 0xFF101010,
            ops: base_ops.clone(),
            hash: 1,
            scrolls: Vec::new(),
        };

        assert_eq!(diff_frame_damage(Some(&base), &base, 640, 480), Ok(None));

        let mut updated_ops = base_ops;
        updated_ops[1] = DrawCmd::Rect {
            x: 10,
            y: 60,
            w: 120,
            h: 24,
            radius: 6,
            fill: 0xFF22C55E,
        };
        let updated = PaintedFrame {
            clear: 0xFF101010,
            ops: updated_ops,
            hash: 2,
            scrolls: Vec::new(),
        };
        let dmg = diff_frame_damage(Some(&base), &updated, 640, 480)
            .expect("localized change")
            .expect("non-empty damage");
        // Includes DrawCmd::Rect AA padding + 2px conservative damage margin.
        assert!(dmg.x <= 8 && dmg.y <= 58);
        assert!(dmg.x + dmg.w >= 132 && dmg.y + dmg.h >= 86);
        assert!(dmg.w < 140 && dmg.h < 40);
    }
}
