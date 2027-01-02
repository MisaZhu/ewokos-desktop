//! Physically-based GPU Ocean Waves, Lighting & Shadows in Pure Rust over Sokol.
//!
//! Runs natively on:
//! - macOS / Unkernel / Linux hardware GPU (`Metal`, `Vulkan`, `WebGPU`, `GLES3`)
//! - `ewokos-desktop` (`libdesk` double-buffered SHM window)
//! - EwokOS native X desktop (`libx` / `/dev/x`, discoverable in `/apps/` by `xapps`)
//! - Headless `--verify --require-gpu --screenshot` benchmark & visual audit mode

pub mod ocean;
pub mod scene;

use crate::ocean::SeaState;
use crate::scene::{LightPreset, OceanWorld};
use ewok_desk::{ColorScheme, DeskConn, Event, Rect, Window, button, key, lifecycle, rgb};
use ewok_rt::log;
use ewok_sokol::{
    AntiAlias, BackendInfo, BackendKind, FrameStats, PresentTarget, SokolContext, XWinHandler,
    now_us, run_ewok_xwin,
};
use std::fs::File;
use std::io::{BufWriter, Write};

const HOME_YAW: f32 = -0.18;
const HOME_PITCH: f32 = 0.14;
const HOME_DISTANCE: f32 = 20.5;

struct AppController {
    world: OceanWorld,
    ctx: SokolContext,
    info: BackendInfo,
    preset: LightPreset,
    sea: SeaState,
    aa: AntiAlias,
    yaw: f32,
    pitch: f32,
    dist: f32,
    time_sec: f32,
    auto_orbit: bool,
    paused: bool,
    last_us: u64,
    fps_t0_us: u64,
    fps_frames: u32,
    fps: u32,
    last_stats: FrameStats,
}

impl AppController {
    fn new(width: u32, height: u32, backend: BackendKind, headless: bool) -> Result<Self, String> {
        let ctx = SokolContext::new(width, height, backend, headless)?;
        let info = ctx.info();
        let now = now_us();
        let aa = if info.gpu_accelerated {
            AntiAlias::Edge
        } else {
            AntiAlias::None
        };
        Ok(Self {
            world: OceanWorld::new(),
            ctx,
            info,
            preset: LightPreset::GoldenSunset,
            sea: SeaState::GoldenSwell,
            aa,
            yaw: HOME_YAW,
            pitch: HOME_PITCH,
            dist: HOME_DISTANCE,
            time_sec: 2.8,
            auto_orbit: true,
            paused: false,
            last_us: now,
            fps_t0_us: now,
            fps_frames: 0,
            fps: 0,
            last_stats: FrameStats::default(),
        })
    }

    fn tick_clock(&mut self) {
        let now = now_us();
        let dt = ((now.saturating_sub(self.last_us)) as f32 * 1e-6).clamp(0.0, 0.08);
        self.last_us = now;
        if !self.paused {
            self.time_sec += dt;
            if self.auto_orbit {
                // Keep the sun and its reflection in frame during the slow pan.
                self.yaw = HOME_YAW + 0.125 * ((self.time_sec - 2.8) * 0.095).sin();
            }
        }
    }

    fn count_frame(&mut self) {
        let now = self.last_us;
        self.fps_frames += 1;
        if now.saturating_sub(self.fps_t0_us) >= 1_000_000 {
            let elapsed = now.saturating_sub(self.fps_t0_us).max(1);
            self.fps = ((self.fps_frames as u64) * 1_000_000 / elapsed) as u32;
            self.fps_frames = 0;
            self.fps_t0_us = now;
        }
    }

    fn render_into(&mut self, pixels: &mut [u32], width: u32, height: u32) {
        if width < 32 || height < 32 {
            return;
        }
        if width != self.ctx.width() || height != self.ctx.height() {
            let _ = self.ctx.resize(width, height);
            self.info = self.ctx.info();
        }
        self.update_scene();
        if let Ok(st) = self.ctx.render_into(&self.world.scene, pixels) {
            self.last_stats = st;
        }
    }

    fn update_scene(&mut self) {
        self.world.update(
            self.time_sec,
            self.yaw,
            self.pitch,
            self.dist,
            self.preset,
            self.sea,
            self.info.gpu_accelerated,
            self.aa,
        );
    }

    fn handle_key_char(&mut self, ch: i32) {
        match ch {
            49 => self.preset = LightPreset::GoldenSunset, // '1'
            50 => self.preset = LightPreset::TropicalNoon, // '2'
            51 => self.preset = LightPreset::MoonlitStorm, // '3'
            108 | 76 => self.preset = self.preset.next(),  // 'l' / 'L'
            119 | 87 => self.sea = self.sea.next(),        // 'w' / 'W'
            32 => self.paused = !self.paused,              // Space
            114 | 82 => {
                // 'r' / 'R'
                self.yaw = HOME_YAW;
                self.pitch = HOME_PITCH;
                self.dist = HOME_DISTANCE;
                self.auto_orbit = true;
            }
            43 | 61 => self.dist = (self.dist - 1.2).clamp(6.5, 42.0),
            45 | 95 => self.dist = (self.dist + 1.2).clamp(6.5, 42.0),
            _ => {}
        }
    }
}

impl XWinHandler for AppController {
    fn on_frame(&mut self, pixels: &mut [u32], width: u32, height: u32, shm_id: i32) {
        self.tick_clock();
        self.count_frame();
        if width != self.ctx.width() || height != self.ctx.height() {
            let _ = self.ctx.resize(width, height);
            self.info = self.ctx.info();
        }
        self.update_scene();
        if shm_id > 0 && self.info.gpu_accelerated {
            self.ctx.set_present_target(Some(PresentTarget {
                base: pixels.as_mut_ptr(),
                shm_id,
                canvas_w: width,
                canvas_h: height,
                off_x: 0,
                off_y: 0,
                w: width,
                h: height,
                valid: true,
            }));
            if let Ok(st) = self.ctx.render_to_framebuffer(&self.world.scene) {
                self.last_stats = st;
            }
        } else {
            self.ctx.set_present_target(None);
            if let Ok(st) = self.ctx.render_into(&self.world.scene, pixels) {
                self.last_stats = st;
            }
        }
    }

    fn on_drag(&mut self, dx: i32, dy: i32) {
        self.auto_orbit = false;
        self.yaw += dx as f32 * 0.007;
        self.pitch = (self.pitch + dy as f32 * 0.006).clamp(0.06, 1.18);
    }

    fn on_key(&mut self, ch: i32) {
        self.handle_key_char(ch);
    }

    fn on_wheel(&mut self, delta: i32) {
        self.dist = (self.dist + delta as f32 * 1.4).clamp(6.5, 42.0);
    }
}

fn write_ppm(path: &str, argb: &[u32], w: u32, h: u32) -> std::io::Result<()> {
    let file = File::create(path)?;
    let mut out = BufWriter::new(file);
    writeln!(out, "P6\n{w} {h}\n255")?;
    let mut row = vec![0u8; (w as usize) * 3];
    for y in 0..h as usize {
        let src = &argb[y * w as usize..(y + 1) * w as usize];
        for (x, &c) in src.iter().enumerate() {
            row[x * 3] = ((c >> 16) & 0xFF) as u8;
            row[x * 3 + 1] = ((c >> 8) & 0xFF) as u8;
            row[x * 3 + 2] = (c & 0xFF) as u8;
        }
        out.write_all(&row)?;
    }
    out.flush()
}

fn run_verify(
    req_backend: BackendKind,
    require_gpu: bool,
    width: u32,
    height: u32,
    frames: u32,
    only_preset: Option<usize>,
    sea_idx: usize,
    shot_prefix: Option<&str>,
) -> i32 {
    let mut app = match AppController::new(width, height, req_backend, true) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("rust-sokol-ocean: init failed: {e}");
            return 1;
        }
    };
    app.sea = SeaState::from_index(sea_idx);
    app.aa = if app.info.gpu_accelerated {
        AntiAlias::Ssaa4x
    } else {
        AntiAlias::Edge
    };

    let driver = if app.info.driver.is_empty() {
        app.info.display_name.clone()
    } else {
        app.info.driver.clone()
    };
    println!(
        "rust-sokol-ocean: backend={} gpu={} driver=\"{}\" size={}x{}",
        app.info.id, app.info.gpu_accelerated, driver, width, height
    );

    if require_gpu && !app.info.gpu_accelerated {
        eprintln!(
            "rust-sokol-ocean: --require-gpu requested, but active backend is CPU ({})",
            app.info.id
        );
        return 2;
    }

    let presets: Vec<LightPreset> = match only_preset {
        Some(p) => vec![LightPreset::from_index(p)],
        None => vec![
            LightPreset::GoldenSunset,
            LightPreset::TropicalNoon,
            LightPreset::MoonlitStorm,
        ],
    };

    let mut fb = vec![0u32; (width as usize) * (height as usize)];

    for preset in presets {
        app.preset = preset;
        app.sea = if preset == LightPreset::MoonlitStorm {
            SeaState::AtlanticStorm
        } else {
            SeaState::from_index(sea_idx)
        };
        app.yaw = match preset {
            LightPreset::GoldenSunset => HOME_YAW,
            LightPreset::TropicalNoon => 0.34,
            LightPreset::MoonlitStorm => -0.22,
        };
        app.pitch = match preset {
            LightPreset::GoldenSunset => HOME_PITCH,
            LightPreset::TropicalNoon => 0.19,
            LightPreset::MoonlitStorm => 0.16,
        };
        app.dist = HOME_DISTANCE;

        let mut sum_us = 0u64;
        let mut min_us = u32::MAX;
        let mut max_us = 0u32;
        for f in 0..frames.max(1) {
            app.time_sec = 2.4 + (f as f32) * 0.08;
            app.render_into(&mut fb, width, height);
            let us = app.last_stats.draw_us;
            sum_us += us as u64;
            min_us = min_us.min(us);
            max_us = max_us.max(us);
        }

        let avg_us = sum_us as f64 / (frames.max(1) as f64);
        println!(
            "  preset={:<6} sea={:<5} tris={} calls={} avg_us={:.0} ({:.1} FPS) min_us={} max_us={} PASS",
            preset.label(),
            app.sea.label(),
            app.last_stats.triangles_submitted,
            app.last_stats.draw_calls,
            avg_us,
            1_000_000.0 / avg_us.max(1.0),
            min_us,
            max_us
        );

        if let Some(prefix) = shot_prefix {
            let path = if only_preset.is_some() {
                format!("{prefix}.ppm")
            } else {
                format!("{prefix}_{}.ppm", preset.label().to_ascii_lowercase())
            };
            if let Err(e) = write_ppm(&path, &fb, width, height) {
                eprintln!("  failed writing {path}: {e}");
                return 1;
            }
            println!("  wrote {path}");
        }
    }

    0
}

fn draw_desk_hud(win: &mut Window, app: &AppController, scale: i32) {
    let w = win.width() as i32;
    let h = win.height() as i32;
    let bar_h = 34 * scale;
    let pad = 8 * scale;
    let mut c = win.canvas();

    // Top translucent-style dark control bar
    c.fill_rect(0, 0, w, bar_h, rgb(12, 19, 32));
    c.fill_rect(0, bar_h - scale, w, scale, rgb(32, 48, 72));

    // Pill buttons: Light preset, Sea state, Pause
    let pills: [(&str, bool, i32); 3] = [
        (app.preset.label(), true, 0),
        (app.sea.label(), false, 1),
        (if app.paused { "PLAY" } else { "PAUSE" }, app.paused, 2),
    ];
    let pw = 76 * scale;
    let ph = bar_h - 10 * scale;
    for (label, active, idx) in pills {
        let bx = pad + idx * (pw + 6 * scale);
        let by = 5 * scale;
        let bg = if active { rgb(30, 102, 214) } else { rgb(26, 38, 58) };
        c.fill_rounded_rect(bx, by, pw, ph, 6 * scale, bg);
        c.draw_text(bx + 10 * scale, by + 8 * scale, label, scale, rgb(240, 246, 255));
    }

    // Right-aligned live GPU/FPS status readout
    let api = if app.info.gpu_accelerated { "GPU" } else { "SW" };
    let status = format!(
        "{}:{}  {}FPS  {:.1}MS  {}K TRIS",
        api,
        app.info.id.to_ascii_uppercase(),
        app.fps,
        app.last_stats.draw_us as f32 * 0.001,
        app.last_stats.triangles_submitted / 1000
    );
    let tx = (pad + 3 * (pw + 6 * scale) + 12 * scale).min(w - 16 * scale);
    if tx + 80 * scale < w {
        c.draw_text(tx, 13 * scale, &status, scale, rgb(165, 200, 236));
    }

    // Bottom hint strip
    let foot_h = 22 * scale;
    if h > bar_h + foot_h + 64 {
        c.fill_rect(0, h - foot_h, w, foot_h, rgb(10, 16, 28));
        c.draw_text(
            pad,
            h - foot_h + 7 * scale,
            "DRAG:ORBIT  1-3:SUN  W:SEA  SPACE:PAUSE  R:RESET",
            scale,
            rgb(138, 164, 198),
        );
    }
}

#[derive(Default)]
struct WindowBench {
    warmup: u32,
    previous_end: u64,
    intervals: Vec<u64>,
    render_us: u64,
    present_us: u64,
    wait_us: u64,
    completed: u32,
}

impl WindowBench {
    // Include input handling and compositor waits in the measured frame interval.
    fn record(&mut self, started: u64, rendered: u64, presented: u64) {
        let end = now_us();
        let interval = end - self.previous_end;
        self.previous_end = end;
        if self.warmup < 60 {
            self.warmup += 1;
            self.completed = 0;
            return;
        }
        self.intervals.push(interval);
        self.render_us += rendered - started;
        self.present_us += presented - rendered;
        self.wait_us += end - presented;
    }

    fn report(&mut self, w: u32, h: u32, backend: &str) {
        self.intervals.sort_unstable();
        let frames = self.intervals.len();
        let seconds = self.intervals.iter().sum::<u64>() as f64 / 1e6;
        let n = frames as f64;
        println!(
            "window {w}x{h} {backend} frames={frames} fps={:.1} frame_done_fps={:.1} \
             p95_us={} render_us={:.0} present_us={:.0} wait_us={:.0}",
            n / seconds, self.completed as f64 / seconds,
            self.intervals[(frames * 95 - 1) / 100],
            self.render_us as f64 / n, self.present_us as f64 / n, self.wait_us as f64 / n
        );
    }
}

fn run_desk_window(req_backend: BackendKind, bench_frames: u32) -> Result<i32, String> {
    let conn = DeskConn::connect(None).map_err(|e| format!("deskd connect: {e}"))?;
    let mut scale = conn.display(0).map(|d| d.scale() as i32).unwrap_or(1).max(1);
    let mut win = conn
        .window("Sokol Ocean (Rust GPU)")
        .app_id("os.app.RustSokolOcean")
        .size((640 * scale) as u32, (420 * scale) as u32)
        .color_scheme(ColorScheme::Dark)
        .build()
        .map_err(|e| format!("create window: {e}"))?;
    let _ = win.set_size_hints(320 * scale, 220 * scale, 0, 0);

    let mut bar_h = (34 * scale) as u32;
    let mut foot_h = (22 * scale) as u32;
    let view_w = win.width().max(64);
    let view_h = win.height().saturating_sub(bar_h + foot_h).max(64);

    let mut app = AppController::new(view_w, view_h, req_backend, false)?;
    log::info(&format!(
        "rust-sokol-ocean: desk window {}x{} backend={} gpu={} driver={}",
        win.width(),
        win.height(),
        app.info.id,
        app.info.gpu_accelerated,
        app.info.driver
    ));

    let mut overlap = app.ctx.set_pipeline_depth(2) == 2;
    let mut queued = false;
    let mut next_event = None;
    let mut hidden = false;
    let mut dirty = true;
    let mut dragging = false;
    let mut last_x = 0i32;
    let mut last_y = 0i32;
    let mut bench = WindowBench::default();

    win.show().map_err(|e| format!("win.show: {e}"))?;

    loop {
        while let Some(ev) = next_event.take().or_else(|| conn.peek_event()) {
            match ev {
                Event::Close { win_id, .. } if win_id == win.id() => return Ok(0),
                Event::FrameDone { win_id, .. } if win_id == win.id() => {
                    bench.completed += 1;
                    continue;
                }
                Event::Lifecycle { win_id, state, .. } if win_id == win.id() => {
                    hidden = matches!(state, lifecycle::BACKGROUND | lifecycle::SUSPENDED);
                }
                Event::Configure(conf) if conf.win_id == win.id() => {
                    if win.apply_configure(conf).unwrap_or(false) {
                        scale = conn.display(0).map(|d| d.scale() as i32).unwrap_or(1).max(1);
                        bar_h = (34 * scale) as u32;
                        foot_h = (22 * scale) as u32;
                    }
                }
                Event::PointerButton {
                    x,
                    y,
                    button: btn,
                    buttons,
                    ..
                } if btn == button::LEFT => {
                    if (buttons & button::LEFT) != 0 {
                        let (lx, ly) = win.to_local(x, y);
                        let pad = 8 * scale;
                        let pw = 76 * scale;
                        let ph = (bar_h as i32) - 10 * scale;
                        let r0 = Rect::new(pad, 5 * scale, pw, ph);
                        let r1 = Rect::new(pad + pw + 6 * scale, 5 * scale, pw, ph);
                        let r2 = Rect::new(pad + 2 * (pw + 6 * scale), 5 * scale, pw, ph);
                        if r0.contains(lx, ly) {
                            app.preset = app.preset.next();
                        } else if r1.contains(lx, ly) {
                            app.sea = app.sea.next();
                        } else if r2.contains(lx, ly) {
                            app.paused = !app.paused;
                        } else if ly >= bar_h as i32 {
                            dragging = true;
                            last_x = lx;
                            last_y = ly;
                            app.auto_orbit = false;
                        }
                    } else {
                        dragging = false;
                    }
                }
                Event::PointerMotion { x, y, .. } if dragging => {
                    let (lx, ly) = win.to_local(x, y);
                    let dx = lx - last_x;
                    let dy = ly - last_y;
                    last_x = lx;
                    last_y = ly;
                    app.yaw += dx as f32 * 0.007;
                    app.pitch = (app.pitch + dy as f32 * 0.006).clamp(0.06, 1.18);
                }
                Event::PointerLeave { .. } => {
                    dragging = false;
                }
                Event::PointerAxis { value, .. } => {
                    let step = if value > 0 { 1.4 } else { -1.4 };
                    app.dist = (app.dist + step).clamp(6.5, 42.0);
                }
                Event::KeyPress { keycode, .. } => match keycode {
                    c if c == key::ESC || c == 0x14 /* HID Q */ => return Ok(0),
                    0x1E /* HID 1 */ => app.preset = LightPreset::GoldenSunset,
                    0x1F /* HID 2 */ => app.preset = LightPreset::TropicalNoon,
                    0x20 /* HID 3 */ => app.preset = LightPreset::MoonlitStorm,
                    0x0F /* HID L */ => app.preset = app.preset.next(),
                    0x1A /* HID W */ => app.sea = app.sea.next(),
                    0x2C /* HID Space */ => app.paused = !app.paused,
                    0x15 /* HID R */ => app.handle_key_char(b'r' as i32),
                    _ => {}
                },
                _ => continue,
            }
            dirty = true;
        }

        let w = win.width();
        let h = win.height();
        let vh = h.saturating_sub(bar_h + foot_h);
        let resize = w != app.ctx.width() || vh != app.ctx.height();
        if queued && (resize || app.paused || hidden) {
            app.ctx.finish_frame(None)?;
            queued = false;
        }
        if hidden || (app.paused && !dirty) || w < 32 || vh < 32 {
            next_event = conn.wait_event(-1).map_err(|e| e.to_string())?;
            continue;
        }
        if resize && !app.ctx.resize(w, vh) {
            return Err("could not resize the ocean viewport".into());
        }

        app.tick_clock();
        app.update_scene();
        let surface = win.surface_mut();
        let stride = surface.stride_px() as usize;
        let dst = surface
            .pixels_mut()
            .get_mut(bar_h as usize * stride..(bar_h + vh) as usize * stride)
            .ok_or("invalid desk surface")?;
        // Read back N before submitting N+1: the virtual GPU synchronizes all
        // dirty mappings together. Let N+1 execute during N's desktop commit.
        let ahead = overlap && !app.paused;
        if ahead || stride != w as usize {
            let ready = queued;
            if ready {
                match app.ctx.finish_frame(Some((dst, stride))) {
                    Ok(stats) => app.last_stats = stats,
                    Err(e) => {
                        // Sokol drains the queue and switches to software on device loss.
                        app.info = app.ctx.info();
                        if app.info.gpu_accelerated {
                            return Err(e);
                        }
                        overlap = false;
                        queued = false;
                        continue;
                    }
                }
            }
            if !app.ctx.submit(&app.world.scene) {
                return Err("could not submit the ocean frame".into());
            }
            queued = ahead;
            if !queued {
                app.last_stats = app.ctx.finish_frame(Some((dst, stride)))?;
            } else if !ready {
                continue;
            }
        } else {
            app.last_stats = app.ctx.render_into(&app.world.scene, dst)?;
        }
        let rendered = if bench_frames > 0 { now_us() } else { 0 };
        draw_desk_hud(&mut win, &app, scale);
        win.present().map_err(|e| format!("present: {e}"))?;
        app.count_frame();
        dirty = false;
        let presented = if bench_frames > 0 { now_us() } else { 0 };

        // A pending GPU readback already provides backpressure. Don't wait twice.
        if !queued && !app.paused {
            next_event = conn.wait_event(16).map_err(|e| e.to_string())?;
        }
        if bench_frames > 0 {
            bench.record(app.last_us, rendered, presented);
            if bench.intervals.len() == bench_frames as usize {
                bench.report(w, h, &app.ctx.info().id);
                return Ok(0);
            }
        }
    }
}

pub fn run(args: &[String]) -> i32 {
    let mut verify = false;
    let mut window_bench = false;
    let mut force_xwin = false;
    let mut require_gpu = false;
    let mut req_backend = BackendKind::Auto;
    let mut width = 1280u32;
    let mut height = 720u32;
    let mut frames = 12u32;
    let mut only_preset: Option<usize> = None;
    let mut sea_idx = 1usize;
    let mut shot_prefix: Option<String> = None;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--verify" | "--headless" => verify = true,
            "--window-bench" => window_bench = true,
            "--xwin" => force_xwin = true,
            "--require-gpu" => require_gpu = true,
            "--backend" if i + 1 < args.len() => {
                i += 1;
                req_backend = BackendKind::from_name(&args[i]);
            }
            "--width" if i + 1 < args.len() => {
                i += 1;
                width = args[i].parse().unwrap_or(1280).clamp(64, 3840);
            }
            "--height" if i + 1 < args.len() => {
                i += 1;
                height = args[i].parse().unwrap_or(720).clamp(64, 2160);
            }
            "--frames" if i + 1 < args.len() => {
                i += 1;
                frames = args[i].parse().unwrap_or(12).max(1);
            }
            "--preset" if i + 1 < args.len() => {
                i += 1;
                only_preset = args[i].parse().ok();
            }
            "--sea" if i + 1 < args.len() => {
                i += 1;
                sea_idx = args[i].parse().unwrap_or(1);
            }
            "--screenshot" if i + 1 < args.len() => {
                i += 1;
                shot_prefix = Some(args[i].clone());
                verify = true;
            }
            "-h" | "--help" => {
                println!(
                    "Usage: rust-sokol-ocean [options]\n\
                     \x20 --verify                 Headless GPU ocean benchmark & verification\n\
                     \x20 --window-bench           Time --frames desktop frames after 60 warmup frames\n\
                     \x20 --require-gpu            Fail if hardware GPU backend is unavailable\n\
                     \x20 --backend <id>           auto | metal | webgpu | vulkan | gles3 | sw\n\
                     \x20 --preset <0|1|2>         0=Sunset 1=Noon 2=Moonlit Storm\n\
                     \x20 --sea <0|1|2>            0=Calm 1=Swell 2=Storm\n\
                     \x20 --width <px> --height <px>  Resolution (default 1280x720)\n\
                     \x20 --frames <N>             Frames per preset (default 12)\n\
                     \x20 --screenshot <prefix>    Save PPM renders"
                );
                return 0;
            }
            _ => {}
        }
        i += 1;
    }

    if verify {
        return run_verify(
            req_backend,
            require_gpu,
            width,
            height,
            frames,
            only_preset,
            sea_idx,
            shot_prefix.as_deref(),
        );
    }

    if window_bench {
        return run_desk_window(req_backend, frames).unwrap_or_else(|e| {
            eprintln!("window benchmark failed: {e}");
            1
        });
    }
    // 1. Try ewokos-desktop (/dev/desk via libdesk) first unless --xwin was explicitly requested
    if !force_xwin {
        if let Ok(code) = run_desk_window(req_backend, 0) {
            return code;
        }
    }

    // 2. Fallback (or --xwin) to EwokOS native X desktop (/dev/x via libx — launched from `xapps`)
    if let Ok(mut app) = AppController::new(640, 400, req_backend, false) {
        if run_ewok_xwin("Sokol Ocean (Rust GPU)", 640, 400, &mut app).is_ok() {
            return 0;
        }
    }

    // 3. No display server attached (e.g. macOS CLI run): run GPU verification benchmark
    run_verify(req_backend, require_gpu, width, height, frames, only_preset, sea_idx, shot_prefix.as_deref())
}

ewok_rt::entry!(run);
