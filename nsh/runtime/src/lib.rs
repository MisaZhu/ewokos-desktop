//! Pure-EwokOS native NSH runtime (`/bin/nsh`).
//!
//! Runs every NSH app (`.tsx` / `.ts` / `bundle.js` / `bundle.nshc`) in its own
//! strictly isolated OS process directly on `/dev/desk`. `/bin/nsh --zygote`
//! holds one physical copy of the read-only ELF segment (~26.8 MiB) and
//! COW-forks both the privileged `--shell` and every unprivileged app process
//! on demand.

#![allow(unsafe_code)]

/// Single-process NSH app/shell host loop (`MultiAppRuntime` + `AppInstance`).
pub mod app_host;
/// Safe FFI bindings to `libdesk`, `libdui`, and EwokOS VFS (`desk_bridge.c`).
pub mod desk_ffi;
/// Cross-process WebOS-aligned Entity State & Control Bridge (`/tmp/nsh-ctrl/`).
pub mod entity_ctrl;
/// Deep background process hibernation (state snapshot + tombstone store).
pub mod hibernate;
/// Unified HTTP/1.1 & HTTPS (wolfSSL) transport with proxy and chunked support.
pub mod http_transport;
/// Standard OS multi-language Input Source & IME framework.
pub mod ime;
/// Direct-to-shm `PaintedFrame` renderer via `libdui`.
pub mod renderer;
/// In-process `ewok.*` system services (`fs`, `wm`, `display`, `window`, `sys.launch`).
pub mod services;
/// Non-blocking HTTP/1.1 Server-Sent Events (`text/event-stream`) client.
pub mod sse_client;
/// Live `deskd` window and shared-memory surface lifecycle manager.
pub mod surface_mgr;
/// Unified theme registry, validator, and single-source-of-truth resolver.
pub mod theme_registry;
/// Native multi-file `.tsx`/`.ts` compiler (`oxc`) + manifest & cache loader.
pub mod tsx_loader;
/// Lightweight non-blocking RFC 6455 WebSocket client over EwokOS `libsocket`.
pub mod ws_client;

use std::ffi::{CStr, c_char, c_int};
use std::sync::{Arc, Mutex};

use nsh_core::platform::ColorScheme;
use nsh_core::{NO_NATIVE_HEADER, Points, Size};
use nsh_engine::{Bundle, CacheOptions, EngineConfig, LocalEngine, Policy};
use nsh_platform_ewokos::{
    DEFAULT_FONT_SCALE, EwokTextEngine, ImageTable, SourceImageCache, TreeSink, ViewTree,
    ewokos_environment_with_scale, paint_tree,
};

use crate::app_host::{MultiAppRuntime, RuntimeMode, try_spawn_via_zygote};
use crate::desk_ffi::{DeskConn, klog_line, sleep_ms, surf_flag, win_flag, win_type};
use crate::renderer::render_frame;
use crate::tsx_loader::load_session_shell;

/// The `nsh/base` set this binary serves: every always-built part, plus the
/// optional ones this crate's own features ask for.
///
/// `nsh_base::registry()` would link all of them: `nsh-bundler` depends on
/// `nsh-base` with its default features, Cargo unifies the two, and the
/// registry keeps every compiled part alive.
pub fn base_registry() -> nsh_core::element::Registry {
    use nsh_base::parts::{self, Part};
    const PARTS: &[Part] = &[
        parts::core,
        parts::menu,
        parts::overlays,
        parts::select,
        parts::command,
        parts::combobox,
        parts::toast,
        parts::pickers,
        parts::color_picker,
        #[cfg(feature = "emoji-picker")]
        parts::emoji_picker,
        parts::carousel,
        parts::tree,
        parts::fields,
        parts::text_view,
        #[cfg(feature = "editor")]
        parts::editor,
        #[cfg(feature = "editor")]
        parts::diff,
        #[cfg(feature = "rich-editor")]
        parts::rich_editor,
        parts::data_table,
        parts::table,
        parts::dock,
        parts::resizable,
        #[cfg(feature = "plot")]
        parts::plot,
        #[cfg(feature = "term")]
        parts::term,
    ];
    nsh_base::registry_of(PARTS.iter().copied())
}

/// Returns the list of optional NSH capabilities compiled into this `/bin/nsh` binary.
///
/// Exposed both on the CLI (`/bin/nsh --features`) and to apps via `ewok.runtime.info`,
/// so enabling new NSH features via `NSH_FEATURES=...` is discoverable at runtime.
pub fn compiled_features() -> Vec<&'static str> {
    let mut out = Vec::new();
    #[cfg(feature = "tsx")]
    out.push("tsx");
    #[cfg(feature = "svg")]
    out.push("svg");
    #[cfg(feature = "editor")]
    out.push("editor");
    #[cfg(feature = "rich-editor")]
    out.push("rich-editor");
    #[cfg(feature = "term")]
    out.push("term");
    #[cfg(feature = "plot")]
    out.push("plot");
    #[cfg(feature = "highlight")]
    out.push("highlight");
    #[cfg(feature = "emoji-picker")]
    out.push("emoji-picker");
    #[cfg(feature = "math")]
    out.push("math");
    #[cfg(feature = "zlib")]
    out.push("zlib");
    #[cfg(feature = "crypto")]
    out.push("crypto");
    #[cfg(feature = "updater")]
    out.push("updater");
    out
}

const SELF_TEST_BUNDLE: &str = r##"
import { mount, signal } from "nsh";
import { element, insert, prop, text } from "nsh:rt";
function App() {
  const count = signal(42);
  const root = element("View");
  prop(root, "style", {
    width: "100%", height: "100%", padding: 24, gap: 12,
    backgroundColor: "#141926", justifyContent: "center", alignItems: "center",
  });
  const title = element("Text");
  prop(title, "style", { fontSize: 22, fontWeight: "700", color: "#ffffff" });
  insert(title, () => text("EwokOS Native NSH Runtime OK"));
  const sub = element("Text");
  prop(sub, "style", { fontSize: 14, color: "#93c5fd" });
  insert(sub, () => text("Isolated pure-EwokOS QuickJS + Taffy + oxc (" + count() + ")"));
  root.appendChild(title);
  root.appendChild(sub);
  return root;
}
mount(App);
"##;

/// C entry point invoked by `runtime/ewok_abi/main_entry.c`.
#[unsafe(no_mangle)]
pub extern "C" fn nsh_ewokos_main(argc: c_int, argv: *const *const c_char) -> c_int {
    std::panic::set_hook(Box::new(|info| {
        klog_line(&format!("nsh: PANIC (pid={}): {info}", std::process::id()));
    }));
    let mut args = Vec::new();
    for i in 0..argc.max(0) as usize {
        if !argv.is_null() {
            let p = unsafe { *argv.add(i) };
            if !p.is_null()
                && let Ok(s) = unsafe { CStr::from_ptr(p) }.to_str()
            {
                args.push(s.to_string());
            }
        }
    }

    let mut mode = RuntimeMode::App;
    let mut no_zygote = false;
    let mut self_test = false;
    let mut show_features = false;
    let mut cmd_instances: Option<Option<String>> = None;
    let mut cmd_state: Option<String> = None;
    let mut cmd_control: Option<(String, String, Option<String>)> = None;
    let mut target_widget_opt: Option<String> = None;
    let mut expected_rev_opt: Option<u64> = None;
    let mut app_id_override: Option<String> = None;
    let mut restore_path: Option<String> = None;
    let mut targets: Vec<String> = Vec::new();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--shell" => {
                mode = RuntimeMode::Shell;
                i += 1;
            }
            "--standalone" | "-s" => {
                // Harmless alias: every NSH app runs in its own isolated OS process.
                i += 1;
            }
            "--no-zygote" => {
                no_zygote = true;
                i += 1;
            }
            "--self-test" => {
                self_test = true;
                i += 1;
            }
            "--features" => {
                show_features = true;
                i += 1;
            }
            "--instances" => {
                let filter = if i + 1 < args.len() && !args[i + 1].starts_with('-') {
                    i += 1;
                    Some(args[i].clone())
                } else {
                    None
                };
                cmd_instances = Some(filter);
                i += 1;
            }
            "--state" if i + 1 < args.len() => {
                cmd_state = Some(args[i + 1].clone());
                i += 2;
            }
            "--control" if i + 2 < args.len() => {
                let target = args[i + 1].clone();
                let action = args[i + 2].clone();
                let payload = if i + 3 < args.len() && !args[i + 3].starts_with('-') {
                    let p = args[i + 3].clone();
                    i += 4;
                    Some(p)
                } else {
                    i += 3;
                    None
                };
                cmd_control = Some((target, action, payload));
            }
            "--target-widget" if i + 1 < args.len() => {
                target_widget_opt = Some(args[i + 1].clone());
                i += 2;
            }
            "--expected-revision" if i + 1 < args.len() => {
                expected_rev_opt = args[i + 1].parse::<u64>().ok();
                i += 2;
            }
            "--app-id" | "-a" if i + 1 < args.len() => {
                app_id_override = Some(args[i + 1].clone());
                i += 2;
            }
            "--restore" if i + 1 < args.len() => {
                restore_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--help" | "-h" => {
                print_usage();
                return 0;
            }
            s if !s.starts_with('-') => {
                targets.push(s.to_string());
                i += 1;
            }
            _ => i += 1,
        }
    }

    if let Some(filter) = cmd_instances {
        let list = entity_ctrl::list_instances(filter.as_deref(), None, None, None);
        let out = serde_json::json!({ "ok": true, "instances": list });
        println!("{}", out);
        return 0;
    }

    if let Some(target) = cmd_state {
        let is_inst = target.contains('#') || (target.starts_with('p') && target.contains(':'));
        let res = if is_inst {
            entity_ctrl::get_state(Some(&target), None, None, None)
        } else {
            entity_ctrl::get_state(None, Some(&target), None, None)
        };
        println!("{}", res);
        return if res.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            0
        } else {
            1
        };
    }

    if let Some((target, action, payload_str)) = cmd_control {
        let payload = match payload_str {
            Some(s) => match parse_cli_control_payload(&s) {
                Ok(v) => v,
                Err(err) => {
                    println!(
                        "{}",
                        serde_json::json!({ "ok": false, "error": format!("invalid payload: {err}") })
                    );
                    return 1;
                }
            },
            None => serde_json::json!({}),
        };
        let is_inst = target.contains('#') || (target.starts_with('p') && target.contains(':'));
        let mut req = serde_json::json!({
            "action": action,
            "payload": payload,
        });
        if is_inst {
            req["instanceId"] = serde_json::json!(target);
        } else {
            req["entityId"] = serde_json::json!(target);
        }
        if let Some(tw) = target_widget_opt {
            req["targetWidget"] = serde_json::json!(tw);
        }
        if let Some(er) = expected_rev_opt {
            req["expectedRevision"] = serde_json::json!(er);
        }
        let res = entity_ctrl::send_control(&req, std::process::id(), 3000);
        println!("{}", res);
        return if res.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            0
        } else {
            1
        };
    }

    if show_features {
        let feats = compiled_features().join(",");
        println!("{feats}");
        klog_line(&format!("nsh: features={feats}"));
        return 0;
    }

    if self_test {
        return run_self_test();
    }

    if targets.is_empty() {
        match mode {
            RuntimeMode::Shell => {
                let shell_path = load_session_shell();
                if std::path::Path::new(&shell_path).exists() {
                    targets.push(shell_path);
                }
            }
            RuntimeMode::App => {
                print_usage();
                return 1;
            }
        }
    }

    // For CLI app launches, delegate to `/bin/nsh --zygote` when active so each
    // app gets its own strictly isolated OS process via COW fork (0 MB extra
    // read-only ELF pages) instead of loading a second ELF copy via exec.
    if mode == RuntimeMode::App && !no_zygote && !targets.is_empty() {
        let mut all_delegated = true;
        for (idx, target) in targets.iter().enumerate() {
            let mut zargs = Vec::new();
            if idx == 0
                && let Some(ref id) = app_id_override
            {
                zargs.push("--app-id".to_string());
                zargs.push(id.clone());
            }
            if idx == 0
                && let Some(ref rp) = restore_path
            {
                zargs.push("--restore".to_string());
                zargs.push(rp.clone());
            }
            zargs.push(target.clone());
            if try_spawn_via_zygote(&zargs) {
                klog_line(&format!("nsh: delegated '{target}' to zygote (cow-ro)"));
            } else {
                all_delegated = false;
                break;
            }
        }
        if all_delegated {
            return 0;
        }
    }

    // Strict 1:1 process isolation: one NSH process hosts at most one app.
    let target = match targets.first() {
        Some(t) => t.clone(),
        None => {
            print_usage();
            return 1;
        }
    };

    let mut runtime = match MultiAppRuntime::new(mode) {
        Ok(rt) => rt,
        Err(err) => {
            klog_line(&format!("nsh: startup failed: {err}"));
            return 1;
        }
    };

    let restore_snap = restore_path
        .as_deref()
        .and_then(crate::hibernate::consume_resume_file);
    if let Err(err) = runtime.launch_app_with_restore(
        &target,
        app_id_override.as_deref(),
        restore_snap,
    ) {
        klog_line(&format!("nsh: failed to launch '{target}': {err}"));
        if mode != RuntimeMode::Shell {
            return 1;
        }
    }

    runtime.run();
    0
}

fn parse_cli_control_payload(raw: &str) -> Result<serde_json::Value, String> {
    let trimmed = raw.trim();
    // EwokOS `/bin/shell` keeps literal single quotes on argv tokens.
    let unwrapped = trimmed
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
        .unwrap_or(trimmed)
        .trim();
    if unwrapped.is_empty() {
        return Ok(serde_json::json!({}));
    }
    if unwrapped.starts_with('{') {
        return serde_json::from_str::<serde_json::Value>(unwrapped)
            .map_err(|e| e.to_string());
    }
    // Ergonomic `key=value&k2=v2` shorthand for EwokOS shell (zero quote escaping).
    if unwrapped.contains('=') {
        let mut map = serde_json::Map::new();
        for pair in unwrapped.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                let k = k.trim();
                let v = v.trim();
                if k.is_empty() {
                    continue;
                }
                let val = if v == "true" {
                    serde_json::Value::Bool(true)
                } else if v == "false" {
                    serde_json::Value::Bool(false)
                } else if v == "null" {
                    serde_json::Value::Null
                } else if let Ok(n) = v.parse::<i64>() {
                    serde_json::json!(n)
                } else if let Ok(f) = v.parse::<f64>()
                    && f.is_finite()
                {
                    serde_json::json!(f)
                } else {
                    serde_json::Value::String(v.to_string())
                };
                map.insert(k.to_string(), val);
            }
        }
        if !map.is_empty() {
            return Ok(serde_json::Value::Object(map));
        }
    }
    serde_json::from_str::<serde_json::Value>(unwrapped).map_err(|e| e.to_string())
}

fn print_usage() {
    klog_line("usage: /bin/nsh [--zygote|--shell|--no-zygote] [--app-id <id>] <app-dir|file>");
    klog_line("       /bin/nsh --instances [entityId] | --state <target>");
    klog_line("       /bin/nsh --control <target> <action> [json] [--target-widget <w>] [--expected-revision <n>]");
    klog_line("       /bin/nsh --features | --self-test");
}

fn run_self_test() -> c_int {
    klog_line("nsh: running built-in self-test...");
    let w = 480u32;
    let h = 180u32;
    let viewport = Size {
        width: Points(w as f32),
        height: Points(h as f32),
    };
    let tree = Arc::new(Mutex::new(ViewTree::new(viewport)));
    let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
    let sink = TreeSink::new(tree.clone(), wake.clone());
    let text_engine = EwokTextEngine::new(None);

    let mut bundle = Bundle::source(SELF_TEST_BUNDLE.to_string());
    bundle.policy = Policy::development();

    let mut cfg = EngineConfig::new(bundle);
    cfg.viewport = viewport;
    cfg.environment =
        ewokos_environment_with_scale(w, h, ColorScheme::Dark, DEFAULT_FONT_SCALE);
    cfg.header_heights = NO_NATIVE_HEADER;
    cfg.ui_sets = vec![base_registry()];
    cfg.cache = CacheOptions::off();

    let Some(mut engine) = LocalEngine::start(cfg, text_engine.clone(), sink) else {
        klog_line("nsh: self-test FAIL: LocalEngine::start returned None");
        return 1;
    };
    engine.set_wake(wake);
    for _ in 0..4 {
        let _ = engine.pump();
    }

    let mut src_cache = SourceImageCache::default();
    let mut img_table = ImageTable::new();
    let frame = {
        let t = tree.lock().unwrap();
        paint_tree(&t, &text_engine, None, &mut src_cache, &mut img_table)
    };
    let nodes = tree.lock().unwrap().nodes.len();
    klog_line(&format!(
        "nsh: self-test PASS: LocalEngine+QuickJS+Taffy OK (nodes={nodes}, ops={})",
        frame.ops.len()
    ));

    if let Some(desk) = DeskConn::connect("/dev/desk")
        && let Some(mut surf) = desk.create_surface(w, h, surf_flag::OPAQUE)
        && let Some(conf) = desk.create_window(
            &surf,
            win_type::NORMAL,
            win_flag::DECORATED | win_flag::RESIZABLE | win_flag::TAKE_FOCUS,
            120,
            120,
            "EwokOS Native NSH",
            "nsh.selftest",
        )
    {
        render_frame(&surf, &frame, &img_table, None, None);
        desk.commit_surface(&mut surf, &[]);
        desk.show_window(conf.win_id, true);
        klog_line("nsh: self-test window visible on /dev/desk");
        sleep_ms(3000);
        desk.destroy_window(conf.win_id);
        desk.destroy_surface(&surf);
    }
    0
}

/// Portable C FFI image decoder for non-EwokOS ABI layers (Linux/macOS/BSD).
/// Allocates an ARGB8888 pixel buffer owned by Rust; free with `nsh_free_image_argb`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nsh_decode_image_argb(
    path: *const c_char,
    out_w: *mut i32,
    out_h: *mut i32,
) -> *mut u32 {
    if path.is_null() || out_w.is_null() || out_h.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(p) = unsafe { CStr::from_ptr(path) }.to_str() else {
        return std::ptr::null_mut();
    };
    let Some((w, h, mut buf)) = nsh_platform_ewokos::decode_file_argb(p) else {
        return std::ptr::null_mut();
    };
    buf.shrink_to_fit();
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    unsafe {
        *out_w = w as i32;
        *out_h = h as i32;
    }
    ptr
}

/// Frees a pixel buffer returned by `nsh_decode_image_argb`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nsh_free_image_argb(ptr: *mut u32, w: i32, h: i32) {
    if ptr.is_null() || w <= 0 || h <= 0 {
        return;
    }
    let len = (w as usize).saturating_mul(h as usize);
    unsafe {
        let _ = Vec::from_raw_parts(ptr, len, len);
    }
}
