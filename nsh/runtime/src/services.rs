//! Native in-process implementation of EwokOS `ewok.*` host services.
//!
//! Matches `platform/src/services.rs` and `apps/desktop/system.ts` verbatim,
//! answering all 11 services locally with zero TCP/NSP hop and routing NSH
//! app launches into the same unified `/bin/nsh` process.

use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicU32, Ordering};

use nsh_platform_ewokos::services::ServiceRequest;
use serde_json::{Value, json};

use crate::desk_ffi::{
    DeskConn, EwokDisplayInfo, SubCtlShm, SubThreeShm, THREE_MAX_LIGHTS, THREE_MAX_NODES,
    ThreeLightC, ThreeNodeC, gesture, spawn_detached, vfs_list, win_state, win_type,
    wm_policy,
};
use crate::hibernate;
use crate::tsx_loader::{discover_apps_registry, discover_entities_registry, load_session_shell};

static NEXT_SUB_SEQ: AtomicU32 = AtomicU32::new(1);

fn sub_ctl_map() -> &'static Mutex<HashMap<String, SubCtlShm>> {
    static MAP: OnceLock<Mutex<HashMap<String, SubCtlShm>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn sub_three_map() -> &'static Mutex<HashMap<String, SubThreeShm>> {
    static MAP: OnceLock<Mutex<HashMap<String, SubThreeShm>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Actions requested by a service call that must be executed by `MultiAppRuntime`.
#[derive(Debug, Clone)]
pub enum RuntimeAction {
    /// Enable/disable `ewok.wm.windows` event pushes for the calling app.
    SetWmSubscribe {
        /// Whether subscription is enabled.
        enabled: bool,
        /// Filter (`0` = taskbar windows, `1` = all).
        filter: u32,
    },
    /// Bind or clear a wallpaper image under one of the calling app's windows.
    SetSurfaceBackground {
        /// Logical NSH window id (`<Window id="...">`).
        window_id: String,
        /// Optional `{ "image": ..., "fit": ... }` descriptor (`None` clears).
        spec: Option<Value>,
    },
    /// Track a newly attached native Subsurface worker id on the calling app.
    TrackSubsurface {
        /// Control id used for `/tmp/desk-sub-<ctl_id>.cmd/.json`.
        ctl_id: String,
    },
    /// Untrack a detached Subsurface worker id on the calling app.
    UntrackSubsurface {
        /// Control id to remove.
        ctl_id: String,
    },
    /// Track a newly spawned native terminal session id on the calling app.
    TrackTerm {
        /// Positive terminal session id returned by `ewok_term_spawn`.
        sid: i32,
    },
    /// Untrack a closed native terminal session id on the calling app.
    UntrackTerm {
        /// Terminal session id to stop polling.
        sid: i32,
    },
    /// Broadcast a live host event (e.g. `ewok.settings.changed`) to every running app.
    BroadcastEvent {
        /// Event name delivered via `host.on(...)`.
        name: String,
        /// JSON event payload.
        payload: Value,
    },
    /// Configure or clear a live `CAPTURE_FRAME` preview overlay on the calling app's window.
    SetCapturePreview {
        /// Optional preview config (`None` clears).
        preview: Option<crate::surface_mgr::CapturePreview>,
    },
    /// Re-query `deskd` display geometry and push updated `ewok.connected` to all apps.
    RefreshDisplay,
    /// Hot-swap the active session shell (`/apps/desktop` <-> `/apps/desktop-mobile`).
    SwitchShell {
        /// Canonical shell directory path.
        shell: String,
    },
    /// Forward a privileged display/theme control command from an isolated
    /// unprivileged app (e.g. System Settings) to the privileged `--shell` process.
    ForwardShellCommand {
        /// Structured JSON command executed by `--shell` on its privileged connection.
        command: Value,
    },
    /// Persist serializable UI state in memory on the calling app (flushed to
    /// ramfs if/when the app enters deep background hibernation).
    SaveAppState {
        /// Arbitrary JSON payload (capped at `hibernate::MAX_SNAPSHOT_BYTES`).
        state: Value,
    },
    /// Mark the calling app as actively doing background work (e.g. playing
    /// audio/video), blocking deep background process hibernation while `true`.
    SetKeepAlive {
        /// `true` prevents hibernation; `false` allows hibernation when idle.
        active: bool,
    },
    /// Push an updated `ewok.wm.windows` snapshot to subscribed shell/clients
    /// (used when a hibernated tombstone is resumed or discarded).
    RefreshWmWindows,
    /// Publish this process's WebOS-aligned `{ root, hosted[] }` entity state
    /// snapshot into `/tmp/nsh-ctrl/state.<pid>.json`.
    PublishEntityState {
        /// Serialized root entity state envelope (including nested `hosted[]`).
        root: Value,
    },
}

/// Sends one command line to a Subsurface worker (preferring lock-free SHM).
pub fn send_subsurface_cmd(ctl_id: &str, cmd: &str) -> Result<(), String> {
    if ctl_id.is_empty()
        || !ctl_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err("invalid subsurface id".to_string());
    }
    if let Ok(map) = sub_ctl_map().lock()
        && let Some(shm) = map.get(ctl_id)
    {
        return shm.send_cmd(cmd);
    }
    let path = format!("/tmp/desk-sub-{ctl_id}.cmd");
    let mut f = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| format!("open {path}: {e}"))?;
    writeln!(f, "{cmd}").map_err(|e| format!("write {path}: {e}"))?;
    Ok(())
}

/// Result of handling one `ewok.*` service call.
pub struct ServiceOutcome {
    /// Result sent back to the calling app's JS promise.
    pub reply: Result<Value, String>,
    /// Optional side effect to apply on `MultiAppRuntime`.
    pub action: Option<RuntimeAction>,
}

/// Executes a single `ewok.*` service call locally on EwokOS.
#[allow(clippy::too_many_arguments)]
pub fn dispatch_service(
    desk: &DeskConn,
    display: &EwokDisplayInfo,
    caller_win_id: i32,
    caller_instance_id: u32,
    caller_is_shell: bool,
    runtime_is_privileged_shell: bool,
    caller_saved_state: Option<&Value>,
    req: &ServiceRequest,
) -> ServiceOutcome {
    let args = req.call.data();
    match req.name {
        "fs.list" => ServiceOutcome {
            reply: Ok(svc_fs_list(args)),
            action: None,
        },
        "fs.read" => ServiceOutcome {
            reply: Ok(svc_fs_read(args)),
            action: None,
        },
        "fs.write" => ServiceOutcome {
            reply: Ok(svc_fs_write(args)),
            action: None,
        },
        "apps.list" => {
            let role = args.get("role").and_then(Value::as_str);
            let ff = args.get("formFactor").and_then(Value::as_str);
            ServiceOutcome {
                reply: Ok(json!({
                    "ok": true,
                    "apps": discover_apps_registry(role, ff),
                })),
                action: None,
            }
        }
        "entities.list" => {
            let kind = args.get("type").and_then(Value::as_str);
            let pkg = args.get("package").and_then(Value::as_str);
            ServiceOutcome {
                reply: Ok(json!({
                    "ok": true,
                    "entities": discover_entities_registry(kind, pkg),
                })),
                action: None,
            }
        }
        "settings.broadcast" => {
            // Push theme/style/accent/scheme directly to deskd via Desk Protocol v1.3 RPC.
            let theme_name = args
                .get("theme")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let style_touched = args.get("style").is_some()
                || args.get("glassMode").is_some()
                || args.get("arTint").is_some();
            let mut tflags = 0u32;
            let mut scheme = 0u32;
            let mut accent = 0u32;
            if theme_name.is_some() || style_touched {
                tflags |= 1 << 0; // DESK_THEME_FLAG_NAME
            }
            if let Some(cs) = args.get("colorScheme").and_then(Value::as_str) {
                tflags |= 1 << 1; // DESK_THEME_FLAG_COLOR_SCHEME
                scheme = if cs == "dark" { 1 } else { 0 };
            }
            if let Some(hex) = args.get("accent").and_then(Value::as_str)
                && let Some(argb) = parse_hex_argb(hex)
            {
                tflags |= 1 << 2; // DESK_THEME_FLAG_ACCENT
                accent = argb;
            }
            if runtime_is_privileged_shell {
                // Single authoritative writer for /tmp/desk-settings.json & /tmp/desk-theme.txt
                // BEFORE `desk.set_theme` broadcasts DESK_EVT_THEME_CHANGED to all apps.
                let mut merged = std::fs::read_to_string("/tmp/desk-settings.json")
                    .ok()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                if let Some(obj) = args.as_object() {
                    for (k, v) in obj {
                        merged.insert(k.clone(), v.clone());
                    }
                }
                let effective_theme = theme_name
                    .map(str::to_string)
                    .or_else(|| {
                        merged
                            .get("theme")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .or_else(|| desk.get_theme().map(|(_, _, _, n)| n))
                    .unwrap_or_else(|| "macos".to_string());
                if let Ok(settings_json) = serde_json::to_string(&Value::Object(merged.clone())) {
                    let _ = std::fs::write("/tmp/desk-settings.json", settings_json);
                }
                if !effective_theme.is_empty() {
                    let _ = std::fs::write("/tmp/desk-theme.txt", &effective_theme);
                }
                let _ = desk.set_theme(tflags, scheme, accent, Some(effective_theme.as_str()));
                let mut out_payload = args.clone();
                if let Some(obj) = out_payload.as_object_mut() {
                    let rprefs = crate::theme_registry::ThemeResolvePrefs::from_json_map(&merged);
                    obj.insert(
                        "resolvedTheme".to_string(),
                        crate::theme_registry::resolve_theme(&effective_theme, &rprefs),
                    );
                }
                return ServiceOutcome {
                    reply: Ok(json!({ "ok": true })),
                    action: Some(RuntimeAction::BroadcastEvent {
                        name: "ewok.settings.changed".to_string(),
                        payload: out_payload,
                    }),
                };
            } else {
                // Forward atomically to `--shell` without writing /tmp/desk-settings.json
                // concurrently from unprivileged app processes (prevents ramfsd races).
                return ServiceOutcome {
                    reply: Ok(json!({ "ok": true, "delegated": true })),
                    action: Some(RuntimeAction::ForwardShellCommand {
                        command: json!({
                            "op": "theme.set",
                            "flags": tflags,
                            "scheme": scheme,
                            "accent": accent,
                            "theme": theme_name.unwrap_or(""),
                            "broadcast": args,
                        }),
                    }),
                };
            }
        }
        "theme.get" => {
            if let Some((generation, scheme, accent, name)) = desk.get_theme() {
                ServiceOutcome {
                    reply: Ok(json!({
                        "ok": true,
                        "generation": generation,
                        "colorScheme": if scheme == 1 { "dark" } else { "light" },
                        "accentArgb": accent,
                        "theme": name,
                    })),
                    action: None,
                }
            } else {
                ServiceOutcome {
                    reply: Ok(json!({ "ok": false })),
                    action: None,
                }
            }
        }
        "theme.set" => {
            let theme_name = args
                .get("theme")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let style_touched = args.get("style").is_some()
                || args.get("glassMode").is_some()
                || args.get("arTint").is_some();
            let mut tflags = 0u32;
            let mut scheme = 0u32;
            let mut accent = 0u32;
            if theme_name.is_some() || style_touched {
                tflags |= 1 << 0;
            }
            if let Some(cs) = args.get("colorScheme").and_then(Value::as_str) {
                tflags |= 1 << 1;
                scheme = if cs == "dark" { 1 } else { 0 };
            }
            if let Some(hex) = args.get("accent").and_then(Value::as_str)
                && let Some(argb) = parse_hex_argb(hex)
            {
                tflags |= 1 << 2;
                accent = argb;
            }
            if !runtime_is_privileged_shell {
                return ServiceOutcome {
                    reply: Ok(json!({ "ok": true, "delegated": true })),
                    action: Some(RuntimeAction::ForwardShellCommand {
                        command: json!({
                            "op": "theme.set",
                            "flags": tflags,
                            "scheme": scheme,
                            "accent": accent,
                            "theme": theme_name.unwrap_or(""),
                            "broadcast": args,
                        }),
                    }),
                };
            }
            let rc = desk.set_theme(tflags, scheme, accent, theme_name);
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "theme.list" => ServiceOutcome {
            reply: Ok(json!({
                "ok": true,
                "themes": crate::theme_registry::list_themes(),
            })),
            action: None,
        },
        "theme.resolve" => {
            let theme_id = args
                .get("theme")
                .or_else(|| args.get("id"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(|| desk.get_theme().map(|(_, _, _, n)| n))
                .unwrap_or_else(|| "macos".to_string());
            let prefs = args
                .as_object()
                .map(crate::theme_registry::ThemeResolvePrefs::from_json_map)
                .unwrap_or_default();
            ServiceOutcome {
                reply: Ok(crate::theme_registry::resolve_theme(&theme_id, &prefs)),
                action: None,
            }
        }
        "theme.validate" => {
            let raw = if let Some(j) = args.get("json").and_then(Value::as_str) {
                Ok(j.to_string())
            } else if let Some(p) = args.get("path").and_then(Value::as_str) {
                std::fs::read_to_string(p).map_err(|e| format!("Cannot read '{p}': {e}"))
            } else {
                Err("Expected 'json' or 'path'".to_string())
            };
            let reply = match raw {
                Ok(txt) => {
                    let for_install = args
                        .get("forInstall")
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let base = crate::theme_registry::theme_base_dir();
                    let rep = crate::theme_registry::validate_theme_json_in(&base, &txt, for_install);
                    json!({
                        "ok": rep.errors.is_empty(),
                        "id": rep.id,
                        "errors": rep.errors,
                        "warnings": rep.warnings,
                    })
                }
                Err(e) => json!({ "ok": false, "errors": [e], "warnings": [] }),
            };
            ServiceOutcome {
                reply: Ok(reply),
                action: None,
            }
        }
        "theme.install" => {
            let raw = if let Some(j) = args.get("json").and_then(Value::as_str) {
                Ok(j.to_string())
            } else if let Some(p) = args.get("path").and_then(Value::as_str) {
                std::fs::read_to_string(p).map_err(|e| format!("Cannot read '{p}': {e}"))
            } else {
                Err("Expected 'json' or 'path'".to_string())
            };
            let res = match raw {
                Ok(txt) => {
                    let base = crate::theme_registry::theme_base_dir();
                    crate::theme_registry::install_theme_in(&base, &txt)
                }
                Err(e) => json!({ "ok": false, "errors": [e] }),
            };
            let ok = res.get("ok").and_then(Value::as_bool) == Some(true);
            let id = res
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            ServiceOutcome {
                reply: Ok(res),
                action: if ok {
                    Some(RuntimeAction::BroadcastEvent {
                        name: "ewok.theme.catalogChanged".to_string(),
                        payload: json!({ "action": "install", "id": id }),
                    })
                } else {
                    None
                },
            }
        }
        "theme.uninstall" => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or("");
            let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
            let base = crate::theme_registry::theme_base_dir();
            let res = crate::theme_registry::uninstall_theme_in(&base, id, force);
            let ok = res.get("ok").and_then(Value::as_bool) == Some(true);
            ServiceOutcome {
                reply: Ok(res),
                action: if ok {
                    Some(RuntimeAction::BroadcastEvent {
                        name: "ewok.theme.catalogChanged".to_string(),
                        payload: json!({ "action": "uninstall", "id": id }),
                    })
                } else {
                    None
                },
            }
        }
        "theme.export" => {
            let id = args.get("id").and_then(Value::as_str).unwrap_or("");
            let base = crate::theme_registry::theme_base_dir();
            ServiceOutcome {
                reply: Ok(crate::theme_registry::export_theme_in(&base, id)),
                action: None,
            }
        }
        "display.info" => ServiceOutcome {
            reply: Ok(display_info_json(display)),
            action: None,
        },
        "display.setMode" => {
            let Some(w_raw) = args.get("width").and_then(Value::as_u64) else {
                return ServiceOutcome {
                    reply: Ok(json!({ "ok": false, "error": "missing width" })),
                    action: None,
                };
            };
            let Some(h_raw) = args.get("height").and_then(Value::as_u64) else {
                return ServiceOutcome {
                    reply: Ok(json!({ "ok": false, "error": "missing height" })),
                    action: None,
                };
            };
            let w = (w_raw as u32) & !1u32;
            let h = (h_raw as u32) & !1u32;
            let (short_s, long_s) = if w < h { (w, h) } else { (h, w) };
            if short_s < 320
                || long_s < 480
                || w > 5120
                || h > 5120
                || (w as u64) * (h as u64) > (5120u64 * 2880u64)
            {
                return ServiceOutcome {
                    reply: Ok(json!({
                        "ok": false,
                        "error": format!("resolution {w}x{h} out of range (max 5120x5120, <= 5K pixels)"),
                    })),
                    action: None,
                };
            }
            if !runtime_is_privileged_shell {
                // Delegate synchronously to `--shell` and return its real result.
                // Never overwrite /etc/display.json before hardware accepts the mode!
                let reply = match crate::app_host::send_shell_command_sync(
                    json!({
                        "op": "display.setMode",
                        "width": w,
                        "height": h,
                    }),
                    4000,
                ) {
                    Some(v) => v,
                    None => json!({
                        "ok": false,
                        "error": "shell did not respond to display.setMode",
                    }),
                };
                return ServiceOutcome {
                    reply: Ok(reply),
                    action: None,
                };
            }
            let rc = desk.set_display_mode(0, w, h);
            if rc != 0 {
                return ServiceOutcome {
                    reply: Ok(json!({
                        "ok": false,
                        "error": format!("deskd set_display_mode({w}x{h}) failed (rc={rc})"),
                    })),
                    action: None,
                };
            }
            // Persist updated geometry to /etc/display.json (preserving existing keys).
            let mut cfg = std::fs::read_to_string("/etc/display.json")
                .ok()
                .and_then(|s| serde_json::from_str::<Value>(&s).ok())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            cfg.insert("width".to_string(), json!(w));
            cfg.insert("height".to_string(), json!(h));
            cfg.entry("depth".to_string()).or_insert_with(|| json!(32));
            cfg.entry("rotate".to_string()).or_insert_with(|| json!(0));
            let persisted = serde_json::to_string_pretty(&Value::Object(cfg))
                .ok()
                .and_then(|text| {
                    let _ = std::fs::remove_file("/etc/display.json");
                    std::fs::write("/etc/display.json", format!("{text}\n")).ok()
                })
                .is_some();

            let updated = desk.display(0).unwrap_or(*display);
            ServiceOutcome {
                reply: Ok(json!({
                    "ok": true,
                    "persisted": persisted,
                    "display": display_info_json(&updated),
                })),
                action: Some(RuntimeAction::RefreshDisplay),
            }
        }
        "wm.subscribe" => {
            let enabled = args.get("enable").and_then(Value::as_bool).unwrap_or(true);
            let include_all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
            let filter = u32::from(include_all);
            let _ = desk.win_subscribe(enabled, filter);
            let scale = display_scale(display);
            ServiceOutcome {
                reply: Ok(json!({
                    "windows": build_wm_windows_json(desk, filter, scale),
                })),
                action: Some(RuntimeAction::SetWmSubscribe { enabled, filter }),
            }
        }
        "wm.activate" => svc_wm_hibernated_or(args, HibOp::Wake, |id| desk.activate_window(id)),
        "wm.raise" => svc_wm_hibernated_or(args, HibOp::Noop, |id| desk.raise_window(id)),
        "wm.minimize" => svc_wm_hibernated_or(args, HibOp::Noop, |id| {
            desk.set_state(id, win_state::MINIMIZED)
        }),
        "wm.maximize" => svc_wm_hibernated_or(args, HibOp::Wake, |id| {
            desk.set_state(id, win_state::MAXIMIZED)
        }),
        "wm.restore" => svc_wm_hibernated_or(args, HibOp::Wake, |id| {
            desk.set_state(id, win_state::NORMAL)
        }),
        "wm.close" => svc_wm_hibernated_or(args, HibOp::Close, |id| desk.request_close(id)),
        "wm.setGeometry" => {
            let Some(id) = args.get("id").and_then(Value::as_i64) else {
                return ServiceOutcome {
                    reply: Err("wm.setGeometry: missing window id".into()),
                    action: None,
                };
            };
            let s = display_scale(display);
            let x = (args.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let y = (args.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let w = (args.get("width").or_else(|| args.get("w")).and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let h = (args.get("height").or_else(|| args.get("h")).and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let rc = desk.set_geometry(id as i32, x, y, w, h);
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "wm.setPolicy" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: wm.setPolicy requires shell role".to_string()),
                    action: None,
                };
            }
            let mode = match args.get("mode").and_then(Value::as_str).unwrap_or("desktop") {
                "mobile" => wm_policy::MOBILE,
                "kiosk" => wm_policy::KIOSK,
                _ => wm_policy::DESKTOP,
            };
            let mut flags = 0u32;
            if args.get("stripDecorations").and_then(Value::as_bool).unwrap_or(mode != wm_policy::DESKTOP) {
                flags |= wm_policy::FLAG_STRIP_DECORATIONS;
            }
            if args.get("noImplicitMenubar").and_then(Value::as_bool).unwrap_or(mode != wm_policy::DESKTOP) {
                flags |= wm_policy::FLAG_NO_IMPLICIT_MENUBAR;
            }
            if args.get("autoMaximize").and_then(Value::as_bool).unwrap_or(mode != wm_policy::DESKTOP) {
                flags |= wm_policy::FLAG_AUTO_MAXIMIZE;
            }
            let scale = display_scale(display);
            let (mut mx, mut my, mut mw, mut mh) = (0i32, 0i32, 0i32, 0i32);
            if let Some(mt) = args.get("minTarget") {
                mx = (mt.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
                my = (mt.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
                mw = (mt.get("w").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
                mh = (mt.get("h").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
                if mw > 0 && mh > 0 {
                    flags |= wm_policy::FLAG_HAS_MIN_TARGET;
                }
            }
            let rc = desk.set_wm_policy(mode, flags, mx, my, mw, mh);
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "wm.setMinTarget" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: wm.setMinTarget requires shell role".to_string()),
                    action: None,
                };
            }
            let Some(id) = args.get("id").and_then(Value::as_i64) else {
                return ServiceOutcome {
                    reply: Err("wm.setMinTarget: missing window id".into()),
                    action: None,
                };
            };
            let s = display_scale(display);
            let x = (args.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let y = (args.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let w = (args.get("width").or_else(|| args.get("w")).and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let h = (args.get("height").or_else(|| args.get("h")).and_then(Value::as_f64).unwrap_or(0.0) as f32 * s).round() as i32;
            let rc = desk.win_set_min_target(id as i32, x, y, w, h);
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "display.setConfig" => {
            let mut mask = 0u32;
            let mut rot = display.rotation;
            let mut scale = display.scale;
            if let Some(r) = args.get("rotation").and_then(Value::as_u64) {
                mask |= 1 << 1; // DESK_DISPLAY_CHG_ROTATION
                rot = match r {
                    90 | 1 => 1,
                    180 | 2 => 2,
                    270 | 3 => 3,
                    _ => 0,
                };
            }
            if let Some(s) = args.get("scale").and_then(Value::as_f64) {
                mask |= 1 << 2; // DESK_DISPLAY_CHG_SCALE
                scale = if s > 10.0 {
                    s.round() as u32
                } else {
                    (s * 1000.0).round() as u32
                };
            }
            if !runtime_is_privileged_shell && mask != 0 {
                return ServiceOutcome {
                    reply: Ok(json!({ "ok": true, "delegated": true })),
                    action: Some(RuntimeAction::ForwardShellCommand {
                        command: json!({
                            "op": "display.setConfig",
                            "mask": mask,
                            "rotation": rot,
                            "scale": scale,
                        }),
                    }),
                };
            }
            let rc = if mask != 0 {
                desk.set_display_config(0, mask, rot, scale)
            } else {
                0
            };
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: if rc == 0 && mask != 0 {
                    Some(RuntimeAction::RefreshDisplay)
                } else {
                    None
                },
            }
        }
        "display.setInsets" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: display.setInsets requires shell role".to_string()),
                    action: None,
                };
            }
            let scale = display_scale(display);
            let mut flags = 0u32;
            let mut top = 0i32;
            let mut bottom = 0i32;
            let mut left = 0i32;
            let mut right = 0i32;
            let mut kb_h = 0i32;
            let mut kb_ms = 0u32;
            if args.get("top").is_some()
                || args.get("bottom").is_some()
                || args.get("left").is_some()
                || args.get("right").is_some()
            {
                flags |= 1 << 0; // DESK_INSETS_FLAG_SAFE_AREA
                top = (args.get("top").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
                bottom = (args.get("bottom").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
                left = (args.get("left").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
                right = (args.get("right").and_then(Value::as_f64).unwrap_or(0.0) as f32 * scale).round() as i32;
            }
            if let Some(kh) = args.get("keyboardHeight").and_then(Value::as_f64) {
                flags |= 1 << 1; // DESK_INSETS_FLAG_KEYBOARD
                kb_h = (kh as f32 * scale).round() as i32;
                kb_ms = args.get("keyboardAnimMs").and_then(Value::as_u64).unwrap_or(220) as u32;
            }
            let rc = desk.set_insets(0, flags, top, bottom, left, right, kb_h, kb_ms);
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "gesture.grab" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: gesture.grab requires shell role".to_string()),
                    action: None,
                };
            }
            let kind = match args.get("kind").and_then(Value::as_str).unwrap_or("") {
                "edge_bottom" | "edgeSwipeBottom" => gesture::EDGE_SWIPE_BOTTOM,
                "edge_top" | "edgeSwipeTop" => gesture::EDGE_SWIPE_TOP,
                "edge_left" | "edgeSwipeLeft" => gesture::EDGE_SWIPE_LEFT,
                "edge_right" | "edgeSwipeRight" => gesture::EDGE_SWIPE_RIGHT,
                "app_feed" | "appFeed" => gesture::APP_FEED,
                "drag" => gesture::DRAG,
                "swipe" => gesture::SWIPE,
                "pinch" => gesture::PINCH,
                "long_press" | "longPress" => gesture::LONG_PRESS,
                "double_tap" | "doubleTap" => gesture::DOUBLE_TAP,
                _ => args.get("kind").and_then(Value::as_u64).unwrap_or(0) as u32,
            };
            let fingers = args.get("fingers").and_then(Value::as_u64).unwrap_or(1) as u32;
            if let Some(gid) = desk.gesture_grab(kind, fingers) {
                ServiceOutcome {
                    reply: Ok(json!({ "ok": true, "grabId": gid })),
                    action: None,
                }
            } else {
                ServiceOutcome {
                    reply: Ok(json!({ "ok": false })),
                    action: None,
                }
            }
        }
        "gesture.ungrab" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: gesture.ungrab requires shell role".to_string()),
                    action: None,
                };
            }
            let gid = args.get("grabId").and_then(Value::as_u64).unwrap_or(0) as u32;
            let rc = desk.gesture_ungrab(gid);
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "wm.list" => {
            let include_all = args.get("all").and_then(Value::as_bool).unwrap_or(false);
            let filter = u32::from(include_all);
            ServiceOutcome {
                reply: Ok(json!({
                    "selfWinId": caller_win_id,
                    "windows": build_wm_windows_json(desk, filter, display_scale(display)),
                })),
                action: None,
            }
        }
        "window.selfId" => ServiceOutcome {
            reply: Ok(json!({ "winId": caller_win_id })),
            action: None,
        },
        "window.setBackdrop" => ServiceOutcome {
            reply: Ok(svc_window_set_backdrop(desk, caller_win_id, args, display_scale(display))),
            action: None,
        },
        "window.setTransform" => {
            svc_window_set_transform(desk, caller_win_id, args, display_scale(display))
        }
        "window.setRegions" => ServiceOutcome {
            reply: Ok(svc_window_set_regions(desk, caller_win_id, args, display_scale(display))),
            action: None,
        },
        "window.setSizeHints" => ServiceOutcome {
            reply: Ok(svc_window_set_size_hints(desk, caller_win_id, args, display_scale(display))),
            action: None,
        },
        "window.setCursor" => ServiceOutcome {
            reply: Ok(svc_window_set_cursor(desk, caller_win_id, args)),
            action: None,
        },
        "window.startMove" => {
            let wid = resolve_win_id(args, caller_win_id);
            let rc = if wid > 0 { desk.interactive_move(wid) } else { -1 };
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "window.startResize" => {
            let wid = resolve_win_id(args, caller_win_id);
            let edges = args.get("edges").and_then(Value::as_u64).unwrap_or(10) as u32;
            let rc = if wid > 0 { desk.interactive_resize(wid, edges) } else { -1 };
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "window.setCapturePreview" => svc_window_set_capture_preview(args, display_scale(display)),
        "display.setPower" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: display.setPower requires shell role".to_string()),
                    action: None,
                };
            }
            let state = match args.get("state").and_then(Value::as_str).unwrap_or("on") {
                "off" => 2u32,
                "dim" => 1u32,
                _ => 0u32,
            };
            let rc = desk.set_display_power(0, state);
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "window.background" => {
            let window_id = args
                .get("window")
                .or_else(|| args.get("id"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let image = args
                .get("image")
                .or_else(|| args.get("path"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let fit = args
                .get("fit")
                .and_then(Value::as_str)
                .unwrap_or("cover");
            let spec = image.map(|img| json!({ "path": img, "fit": fit }));
            ServiceOutcome {
                reply: Ok(Value::Null),
                action: Some(RuntimeAction::SetSurfaceBackground { window_id, spec }),
            }
        }
        "sys.launch" => svc_sys_launch(args),
        "sys.exec" => ServiceOutcome {
            reply: Ok(svc_sys_exec(args)),
            action: None,
        },
        "sys.hardware" => ServiceOutcome {
            reply: Ok(svc_sys_hardware(desk)),
            action: None,
        },
        "audio.info" => ServiceOutcome {
            reply: Ok(svc_audio_info()),
            action: None,
        },
        "audio.setVolume" => {
            let reply = svc_audio_set_volume(args);
            let action = if reply.get("ok").and_then(Value::as_bool) == Some(true) {
                reply.get("volume").and_then(Value::as_i64).map(|v| {
                    RuntimeAction::BroadcastEvent {
                        name: "ewok.audio.changed".to_string(),
                        payload: json!({ "volume": v }),
                    }
                })
            } else {
                None
            };
            ServiceOutcome {
                reply: Ok(reply),
                action,
            }
        }
        "gpu.info" => ServiceOutcome {
            reply: Ok(svc_gpu_info(desk)),
            action: None,
        },
        "runtime.info" => ServiceOutcome {
            reply: Ok(json!({
                "ok": true,
                "abiVersion": 1,
                "isolation": "per-app-process",
                "zygoteActive": crate::app_host::zygote_is_active(),
                "features": crate::compiled_features(),
            })),
            action: None,
        },
        "session.info" => {
            let shell = load_session_shell();
            let mode = crate::tsx_loader::shell_mode_for_path(&shell);
            ServiceOutcome {
                reply: Ok(json!({
                    "ok": true,
                    "version": 1,
                    "shell": shell,
                    "mode": mode,
                    "formFactor": mode,
                    "isolateShell": true,
                })),
                action: None,
            }
        }
        "session.switchShell" => {
            let req_shell = args
                .get("shell")
                .and_then(Value::as_str)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let req_mode = args
                .get("mode")
                .and_then(Value::as_str)
                .map(|s| s.trim());
            let target: Option<String> = match (req_shell, req_mode) {
                (Some(s), _) => Some(s.to_string()),
                (None, Some("desktop")) => Some("/apps/desktop".to_string()),
                (None, Some("mobile")) => Some("/apps/desktop-mobile".to_string()),
                _ => None,
            };
            match target {
                Some(shell) if crate::tsx_loader::is_valid_shell_target(&shell) => {
                    let mode = crate::tsx_loader::shell_mode_for_path(&shell);
                    let doc = json!({
                        "version": 1,
                        "shell": shell,
                        "mode": mode,
                        "formFactor": mode,
                        "isolateShell": true,
                    });
                    let serialized = serde_json::to_string_pretty(&doc).unwrap_or_default() + "\n";
                    if !runtime_is_privileged_shell {
                        let rep = crate::app_host::send_shell_command_sync(
                            json!({
                                "op": "shell.switch",
                                "shell": shell,
                            }),
                            5000,
                        );
                        let ok = rep
                            .as_ref()
                            .and_then(|v| v.get("ok"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        if !ok {
                            let err = rep
                                .as_ref()
                                .and_then(|v| v.get("error"))
                                .and_then(Value::as_str)
                                .unwrap_or("shell did not respond to switchShell");
                            return ServiceOutcome {
                                reply: Ok(json!({ "ok": false, "error": err })),
                                action: None,
                            };
                        }
                        let _ = std::fs::write("/tmp/desk-session.json", &serialized);
                        let _ = std::fs::write("/etc/desk/session.json", &serialized);
                        return ServiceOutcome {
                            reply: Ok(json!({
                                "ok": true,
                                "shell": shell,
                                "mode": mode,
                            })),
                            action: None,
                        };
                    }
                    if let Err(err) = std::fs::write("/tmp/desk-session.json", &serialized) {
                        return ServiceOutcome {
                            reply: Ok(json!({
                                "ok": false,
                                "error": format!("failed to persist session override: {err}"),
                            })),
                            action: None,
                        };
                    }
                    let _ = std::fs::write("/etc/desk/session.json", &serialized);
                    ServiceOutcome {
                        reply: Ok(json!({
                            "ok": true,
                            "shell": shell,
                            "mode": mode,
                        })),
                        action: Some(RuntimeAction::SwitchShell { shell }),
                    }
                }
                Some(shell) => ServiceOutcome {
                    reply: Ok(json!({
                        "ok": false,
                        "error": format!("invalid or uninstalled shell (must declare role=shell): {shell}"),
                    })),
                    action: None,
                },
                None => ServiceOutcome {
                    reply: Ok(json!({
                        "ok": false,
                        "error": "invalid shell target (expected shell path or desktop/mobile mode)",
                    })),
                    action: None,
                },
            }
        }
        "subsurface.attach" => svc_subsurface_attach(
            caller_win_id,
            caller_instance_id,
            args,
            display_scale(display),
        ),
        "subsurface.cmd" => svc_subsurface_cmd(args, display_scale(display)),
        "subsurface.uploadMesh" => ServiceOutcome {
            reply: Ok(svc_subsurface_upload_mesh(args)),
            action: None,
        },
        "subsurface.renderFrame" => ServiceOutcome {
            reply: Ok(svc_subsurface_render_frame(args)),
            action: None,
        },
        "subsurface.status" => ServiceOutcome {
            reply: Ok(svc_subsurface_status(args)),
            action: None,
        },
        "subsurface.detach" => svc_subsurface_detach(args),
        "state.save" => {
            let state = args.get("state").cloned().unwrap_or(Value::Null);
            ServiceOutcome {
                reply: Ok(json!({ "ok": true })),
                action: Some(RuntimeAction::SaveAppState { state }),
            }
        }
        "state.load" => ServiceOutcome {
            reply: Ok(match caller_saved_state {
                Some(state) if !state.is_null() => json!({ "restored": true, "state": state }),
                _ => json!({ "restored": false, "state": Value::Null }),
            }),
            action: None,
        },
        "lifecycle.setKeepAlive" => {
            let active = args
                .get("active")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            ServiceOutcome {
                reply: Ok(json!({ "ok": true, "active": active })),
                action: Some(RuntimeAction::SetKeepAlive { active }),
            }
        }
        "term.spawn" => {
            let cols = args
                .get("cols")
                .and_then(Value::as_u64)
                .unwrap_or(80)
                .clamp(10, 500) as u16;
            let rows = args
                .get("rows")
                .and_then(Value::as_u64)
                .unwrap_or(24)
                .clamp(4, 200) as u16;
            let shell = args
                .get("shell")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            let cwd = args
                .get("cwd")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            match crate::desk_ffi::term_spawn(cols, rows, shell, cwd) {
                Ok(sid) => {
                    let pid = crate::desk_ffi::term_shell_pid(sid);
                    let dev = crate::desk_ffi::term_dev_path();
                    ServiceOutcome {
                        reply: Ok(json!({
                            "ok": true,
                            "sid": sid,
                            "pid": pid,
                            "dev": dev,
                            "cols": cols,
                            "rows": rows,
                        })),
                        action: Some(RuntimeAction::TrackTerm { sid }),
                    }
                }
                Err(code) => ServiceOutcome {
                    reply: Ok(json!({
                        "ok": false,
                        "error": format!("term_spawn failed (rc={code})"),
                    })),
                    action: None,
                },
            }
        }
        "term.write" => {
            let sid = args.get("sid").and_then(Value::as_i64).unwrap_or(0) as i32;
            let data = args.get("data").and_then(Value::as_str).unwrap_or("");
            let written = if sid > 0 {
                crate::desk_ffi::term_write(sid, data.as_bytes())
            } else {
                -1
            };
            ServiceOutcome {
                reply: Ok(json!({ "ok": written >= 0, "written": written.max(0) })),
                action: None,
            }
        }
        "term.resize" => {
            let sid = args.get("sid").and_then(Value::as_i64).unwrap_or(0) as i32;
            let cols = args
                .get("cols")
                .and_then(Value::as_u64)
                .unwrap_or(80)
                .clamp(10, 500) as u16;
            let rows = args
                .get("rows")
                .and_then(Value::as_u64)
                .unwrap_or(24)
                .clamp(4, 200) as u16;
            let rc = if sid > 0 {
                crate::desk_ffi::term_resize(sid, cols, rows)
            } else {
                -1
            };
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "cols": cols, "rows": rows })),
                action: None,
            }
        }
        "input.key" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: input.key requires shell role".to_string()),
                    action: None,
                };
            }
            let keycode = args.get("keycode").and_then(Value::as_u64).unwrap_or(0) as u32;
            let modifiers = args.get("modifiers").and_then(Value::as_u64).unwrap_or(0) as u32;
            let ascii = args
                .get("ascii")
                .and_then(Value::as_u64)
                .map(|v| v as u32)
                .or_else(|| {
                    args.get("char")
                        .and_then(Value::as_str)
                        .and_then(|s| s.bytes().next())
                        .filter(|&b| (0x20..0x7f).contains(&b))
                        .map(|b| b as u32)
                })
                .unwrap_or(0);
            let tap = args.get("tap").and_then(Value::as_bool).unwrap_or(true);
            let rc = if tap {
                let r1 = desk.inject_key(keycode, true, modifiers, ascii);
                let r2 = desk.inject_key(keycode, false, modifiers, 0);
                if r1 != 0 { r1 } else { r2 }
            } else {
                let pressed = args.get("pressed").and_then(Value::as_bool).unwrap_or(true);
                desk.inject_key(keycode, pressed, modifiers, if pressed { ascii } else { 0 })
            };
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "input.text" => {
            if !caller_is_shell {
                return ServiceOutcome {
                    reply: Err("access denied: input.text requires shell role".to_string()),
                    action: None,
                };
            }
            let text = args.get("text").and_then(Value::as_str).unwrap_or("");
            let win_id = args.get("winId").and_then(Value::as_i64).unwrap_or(0) as i32;
            let rc = if text.is_empty() {
                0
            } else {
                desk.ime_commit(win_id, text)
            };
            ServiceOutcome {
                reply: Ok(json!({ "ok": rc == 0, "rc": rc })),
                action: None,
            }
        }
        "term.close" => {
            let sid = args.get("sid").and_then(Value::as_i64).unwrap_or(0) as i32;
            if sid > 0 {
                let _ = crate::desk_ffi::term_close(sid);
            }
            ServiceOutcome {
                reply: Ok(json!({ "ok": sid > 0 })),
                action: (sid > 0).then_some(RuntimeAction::UntrackTerm { sid }),
            }
        }
        "net.info" => ServiceOutcome {
            reply: Ok(svc_net_info()),
            action: None,
        },
        "net.probe" => ServiceOutcome {
            reply: Ok(svc_net_probe(args)),
            action: None,
        },
        "net.fetch" => ServiceOutcome {
            reply: Ok(svc_net_fetch(args)),
            action: None,
        },
        "ws.connect" => ServiceOutcome {
            reply: Ok(svc_ws_connect(args)),
            action: None,
        },
        "ws.send" => ServiceOutcome {
            reply: Ok(svc_ws_send(args)),
            action: None,
        },
        "ws.poll" => ServiceOutcome {
            reply: Ok(svc_ws_poll(args)),
            action: None,
        },
        "ws.close" => ServiceOutcome {
            reply: Ok(svc_ws_close(args)),
            action: None,
        },
        "sse.open" => ServiceOutcome {
            reply: Ok(svc_sse_open(args)),
            action: None,
        },
        "sse.poll" => ServiceOutcome {
            reply: Ok(svc_sse_poll(args)),
            action: None,
        },
        "sse.close" => ServiceOutcome {
            reply: Ok(svc_sse_close(args)),
            action: None,
        },
        "wifi.state" => ServiceOutcome {
            reply: Ok(svc_wifi_state()),
            action: None,
        },
        "wifi.scan" => ServiceOutcome {
            reply: Ok(svc_wifi_scan()),
            action: None,
        },
        "wifi.list" => ServiceOutcome {
            reply: Ok(svc_wifi_list()),
            action: None,
        },
        "wifi.connect" => ServiceOutcome {
            reply: Ok(svc_wifi_connect(args)),
            action: None,
        },
        "wifi.disconnect" => ServiceOutcome {
            reply: Ok(svc_wifi_disconnect()),
            action: None,
        },
        "bt.state" => ServiceOutcome {
            reply: Ok(svc_bt_state()),
            action: None,
        },
        "bt.devices" => ServiceOutcome {
            reply: Ok(svc_bt_devices()),
            action: None,
        },
        "bt.cmd" => ServiceOutcome {
            reply: Ok(svc_bt_cmd(args)),
            action: None,
        },
        "entity.publishState" => {
            let root = args.get("root").cloned().unwrap_or(Value::Null);
            if root.is_object() {
                ServiceOutcome {
                    reply: Ok(json!({ "ok": true, "pid": std::process::id() })),
                    action: Some(RuntimeAction::PublishEntityState { root }),
                }
            } else {
                ServiceOutcome {
                    reply: Err("entity.publishState: missing root object".to_string()),
                    action: None,
                }
            }
        }
        "entity.controlReply" => {
            let reply_path = args.get("replyPath").and_then(Value::as_str).unwrap_or("");
            let response = args.get("response").cloned().unwrap_or_else(|| json!({}));
            let ok = crate::entity_ctrl::write_control_reply(
                reply_path,
                std::process::id(),
                caller_win_id,
                response,
            );
            ServiceOutcome {
                reply: Ok(json!({ "ok": ok })),
                action: None,
            }
        }
        "entity.instances" => {
            let entity_filter = args.get("entityId").and_then(Value::as_str);
            let type_filter = args.get("type").and_then(Value::as_str);
            let pid_filter = args
                .get("pid")
                .and_then(Value::as_u64)
                .map(|v| v as u32);
            let win_filter = args
                .get("winId")
                .and_then(Value::as_i64)
                .map(|v| v as i32);
            let instances = crate::entity_ctrl::list_instances(
                entity_filter,
                type_filter,
                pid_filter,
                win_filter,
            );
            ServiceOutcome {
                reply: Ok(json!({ "ok": true, "instances": instances })),
                action: None,
            }
        }
        "entity.state" => {
            let instance_id = args.get("instanceId").and_then(Value::as_str);
            let entity_id = args.get("entityId").and_then(Value::as_str);
            let win_id = args
                .get("winId")
                .and_then(Value::as_i64)
                .map(|v| v as i32);
            let pid = args.get("pid").and_then(Value::as_u64).map(|v| v as u32);
            ServiceOutcome {
                reply: Ok(crate::entity_ctrl::get_state(
                    instance_id,
                    entity_id,
                    win_id,
                    pid,
                )),
                action: None,
            }
        }
        "entity.control" => {
            let timeout_ms = args
                .get("timeoutMs")
                .and_then(Value::as_u64)
                .unwrap_or(3000);
            ServiceOutcome {
                reply: Ok(crate::entity_ctrl::send_control(
                    args,
                    std::process::id(),
                    timeout_ms,
                )),
                action: None,
            }
        }
        other => ServiceOutcome {
            reply: Err(format!("unknown service: ewok.{other}")),
            action: None,
        },
    }
}

/// Logical HiDPI UI scale factor (`deskd` milli-units / 1000.0, clamped to `0.5..=3.0`).
pub fn display_scale(d: &EwokDisplayInfo) -> f32 {
    if d.scale >= 250 {
        (d.scale as f32 / 1000.0).clamp(0.5, 3.0)
    } else {
        1.0
    }
}

/// Formats display geometry JSON matching `apps/desktop/system.ts` `Display`.
///
/// `width`, `height`, `radius`, and `safe` are expressed in logical points
/// (`physical / scale`), while `physicalWidth`, `physicalHeight`, and `scale`
/// expose the native framebuffer geometry for Settings / Display diagnostics.
pub fn display_info_json(d: &EwokDisplayInfo) -> Value {
    let shape = match d.shape_type {
        1 => "round",
        2 => "rounded_rect",
        _ => "rect",
    };
    let s = display_scale(d);
    let lw = (d.width as f32 / s).round().max(1.0) as u32;
    let lh = (d.height as f32 / s).round().max(1.0) as u32;
    let sx = (d.safe_x as f32 / s).round() as i32;
    let sy = (d.safe_y as f32 / s).round() as i32;
    let sw = (d.safe_w as f32 / s).round().max(1.0) as i32;
    let sh = (d.safe_h as f32 / s).round().max(1.0) as i32;
    let rad = (d.shape_radius as f32 / s).round() as u32;
    let rot_deg = match d.rotation {
        1 => 90u32,
        2 => 180u32,
        3 => 270u32,
        90 | 180 | 270 => d.rotation,
        _ => 0u32,
    };
    json!({
        "width": lw,
        "height": lh,
        "physicalWidth": d.width,
        "physicalHeight": d.height,
        "scale": s,
        "rotation": rot_deg,
        "shape": shape,
        "radius": rad,
        "safe": {
            "x": sx,
            "y": sy,
            "width": sw,
            "height": sh,
        }
    })
}

/// Builds the `WinInfo[]` JSON array matching `apps/desktop/system.ts` in logical points.
pub fn build_wm_windows_json(desk: &DeskConn, filter: u32, scale: f32) -> Value {
    let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    let list = desk.win_list(filter);
    let mut live_ids = std::collections::HashSet::with_capacity(list.len());
    let mut items = Vec::with_capacity(list.len());
    for w in list {
        live_ids.insert(w.win_id);
        let title = desk.win_get_text(w.win_id, 0);
        let app = desk.win_get_text(w.win_id, 1);
        let state_str = match w.state {
            win_state::MAXIMIZED => "maximized",
            win_state::MINIMIZED => "minimized",
            win_state::FULLSCREEN => "fullscreen",
            _ => "normal",
        };
        items.push(json!({
            "id": w.win_id,
            "title": title,
            "app": app,
            "state": state_str,
            "focused": w.focused != 0,
            "mapped": w.mapped != 0,
            "hibernated": false,
            "x": (w.x as f32 / s).round() as i32,
            "y": (w.y as f32 / s).round() as i32,
            "w": (w.w as f32 / s).round() as i32,
            "h": (w.h as f32 / s).round() as i32,
            "type": w.kind,
        }));
    }
    for snap in hibernate::list_snapshots() {
        if live_ids.contains(&snap.orig_win_id) {
            continue;
        }
        items.push(json!({
            "id": snap.id,
            "title": snap.title,
            "app": snap.app_id,
            "state": "minimized",
            "focused": false,
            "mapped": false,
            "hibernated": true,
            "x": (snap.bounds.x as f32 / s).round() as i32,
            "y": (snap.bounds.y as f32 / s).round() as i32,
            "w": (snap.bounds.w as f32 / s).round() as i32,
            "h": (snap.bounds.h as f32 / s).round() as i32,
            "type": win_type::NORMAL,
        }));
    }
    Value::Array(items)
}

#[derive(Clone, Copy)]
enum HibOp {
    Wake,
    Close,
    Noop,
}

fn svc_wm_hibernated_or(
    args: &Value,
    hib_op: HibOp,
    f: impl FnOnce(i32) -> i32,
) -> ServiceOutcome {
    let Some(id) = args.get("id").and_then(Value::as_i64).map(|v| v as i32) else {
        return ServiceOutcome {
            reply: Err("missing window id".to_string()),
            action: None,
        };
    };
    if hibernate::is_hibernated_win_id(id) {
        return match hib_op {
            HibOp::Noop => ServiceOutcome {
                reply: Ok(Value::Null),
                action: None,
            },
            HibOp::Close => {
                let _ = hibernate::discard_snapshot(id);
                ServiceOutcome {
                    reply: Ok(Value::Null),
                    action: Some(RuntimeAction::RefreshWmWindows),
                }
            }
            HibOp::Wake => {
                if let Some((source_path, resume_path)) = hibernate::prepare_resume(id) {
                    let zargs = vec![
                        "--restore".to_string(),
                        resume_path,
                        source_path.clone(),
                    ];
                    if !crate::app_host::try_spawn_via_zygote(&zargs) {
                        let mut fallback = vec!["--no-zygote".to_string()];
                        fallback.extend(zargs);
                        let _ = spawn_detached("/bin/nsh", &fallback);
                    }
                    ServiceOutcome {
                        reply: Ok(Value::Null),
                        action: Some(RuntimeAction::RefreshWmWindows),
                    }
                } else {
                    // Already claimed by a paired `restore` right before `activate`.
                    ServiceOutcome {
                        reply: Ok(Value::Null),
                        action: None,
                    }
                }
            }
        };
    }
    let rc = f(id);
    ServiceOutcome {
        reply: if rc == 0 {
            Ok(Value::Null)
        } else {
            Err(format!("desk error rc={rc}"))
        },
        action: None,
    }
}

fn is_safe_fs_list_path(path: &str) -> bool {
    if path.is_empty() || !path.starts_with('/') || path.contains('\0') {
        return false;
    }
    if path.split('/').any(|seg| seg == "..") {
        return false;
    }
    true
}

fn is_safe_fs_read_path(path: &str) -> bool {
    if !is_safe_fs_list_path(path) {
        return false;
    }
    // Block reading raw character/block devices under /dev to prevent
    // input/compositor snooping or blocking the single-threaded runtime.
    if path == "/dev" || path.starts_with("/dev/") {
        return false;
    }
    true
}

fn svc_fs_list(args: &Value) -> Value {
    let path = args.get("path").and_then(Value::as_str).unwrap_or("/");
    if !is_safe_fs_list_path(path) {
        return json!({ "ok": false, "path": path, "error": "path not permitted" });
    }
    match vfs_list(path) {
        Ok(entries) => {
            let arr: Vec<Value> = entries
                .into_iter()
                .map(|(name, kind, size, mode)| {
                    json!({
                        "name": name,
                        "kind": kind,
                        "size": size,
                        "mode": mode,
                    })
                })
                .collect();
            json!({ "ok": true, "path": path, "entries": arr })
        }
        Err(err) => json!({ "ok": false, "path": path, "error": err }),
    }
}

fn svc_fs_read(args: &Value) -> Value {
    let Some(path) = args.get("path").and_then(Value::as_str) else {
        return json!({ "ok": false, "path": "", "error": "missing path" });
    };
    if !is_safe_fs_read_path(path) {
        return json!({ "ok": false, "path": path, "error": "path not permitted" });
    }
    let max_bytes = args
        .get("max")
        .and_then(Value::as_u64)
        .unwrap_or(16_384)
        .clamp(1, 65_536) as usize;

    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(_) => return json!({ "ok": false, "path": path, "error": "open failed" }),
    };

    let mut buf = vec![0u8; max_bytes + 1];
    let mut total = 0usize;
    while total < buf.len() {
        match file.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(_) => break,
        }
    }
    let truncated = total > max_bytes;
    let len = total.min(max_bytes);
    let slice = &buf[..len];

    let is_binary = slice
        .iter()
        .any(|&b| b == 0 || (b < 0x09) || (b > 0x0D && b < 0x20));
    if is_binary {
        let mut hex = String::with_capacity(len.min(2048) * 3);
        for (i, &b) in slice.iter().take(2048).enumerate() {
            if i > 0 {
                hex.push(if i % 16 == 0 { '\n' } else { ' ' });
            }
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{b:02x}");
        }
        json!({
            "ok": true,
            "path": path,
            "size": len,
            "binary": true,
            "truncated": truncated || len > 2048,
            "hex": hex,
            "text": hex,
        })
    } else {
        let text = String::from_utf8_lossy(slice).into_owned();
        json!({
            "ok": true,
            "path": path,
            "size": len,
            "binary": false,
            "truncated": truncated,
            "text": text,
        })
    }
}

fn svc_sys_launch(args: &Value) -> ServiceOutcome {
    let Some(program) = args
        .get("path")
        .or_else(|| args.get("program"))
        .and_then(Value::as_str)
    else {
        return ServiceOutcome {
            reply: Err("missing path".to_string()),
            action: None,
        };
    };

    let argv: Vec<String> = args
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();

    // Resolve native Rust/C package directories (e.g. `/apps/rust-sokol-ocean`
    // or legacy `nsh:/apps/rust-sokol-ocean` / `/bin/nsh /apps/rust-sokol-ocean`)
    // directly to their executable / `.so` entry so they are never mistakenly
    // fed to `nsh-zygote` as UTF-8 TSX/JS source.
    let mut native_override: Option<String> = None;
    if let Some((target, app_id)) = resolve_nsh_launch_target(program, &argv) {
        if let Some(entry) = crate::tsx_loader::resolve_native_package_entry(Path::new(&target)) {
            native_override = Some(entry);
        } else {
            let mut zargs = Vec::new();
            if let Some(ref id) = app_id {
                zargs.push("--app-id".to_string());
                zargs.push(id.clone());
            }
            zargs.push(target.clone());
            if crate::app_host::try_spawn_via_zygote(&zargs) {
                return ServiceOutcome {
                    reply: Ok(json!({ "pid": 0, "isolated": true, "zygote": true })),
                    action: None,
                };
            }
            let mut fallback_args = vec!["--no-zygote".to_string()];
            fallback_args.extend(zargs);
            let pid = spawn_detached("/bin/nsh", &fallback_args);
            if pid > 0 {
                return ServiceOutcome {
                    reply: Ok(json!({ "pid": pid, "isolated": true, "zygote": false })),
                    action: None,
                };
            }
            return ServiceOutcome {
                reply: Err(format!("failed to spawn isolated NSH app: {target}")),
                action: None,
            };
        }
    } else if let Some(entry) =
        crate::tsx_loader::resolve_native_package_entry(Path::new(program))
    {
        native_override = Some(entry);
    }

    let launch_program = native_override.as_deref().unwrap_or(program);
    let launch_argv: &[String] = if native_override.is_some()
        && (program == "/bin/nsh" || program == "nsh")
    {
        &[]
    } else {
        &argv
    };

    // Thin `#![no_std]` Rust UI plugins (`.so`) launch through `/bin/rust-zygote`
    // so they share the preloaded UI engine + font `.rodata` via hardware COW.
    if launch_program.ends_with(".so") {
        let mut plugin_args = Vec::with_capacity(launch_argv.len() + 1);
        plugin_args.push(launch_program.to_string());
        plugin_args.extend(launch_argv.iter().cloned());
        let pid = spawn_detached("/bin/rust-zygote", &plugin_args);
        if pid > 0 {
            return ServiceOutcome {
                reply: Ok(json!({ "pid": pid, "plugin": true, "zygote": true })),
                action: None,
            };
        }
        return ServiceOutcome {
            reply: Err(format!(
                "failed to spawn Rust UI plugin via rust-zygote: {launch_program}"
            )),
            action: None,
        };
    }

    let pid = spawn_detached(launch_program, launch_argv);
    if pid > 0 {
        ServiceOutcome {
            reply: Ok(json!({ "pid": pid })),
            action: None,
        }
    } else {
        ServiceOutcome {
            reply: Err(format!("spawn failed: {launch_program}")),
            action: None,
        }
    }
}

/// Detects whether a `sys.launch` request refers to an NSH app that should run
/// in its own isolated `/bin/nsh` process (via Zygote COW).
pub fn resolve_nsh_launch_target(
    program: &str,
    argv: &[String],
) -> Option<(String, Option<String>)> {
    if let Some(rest) = program.strip_prefix("nsh:") {
        return Some((rest.to_string(), None));
    }

    if program == "/bin/nsh" || program == "nsh" {
        let mut target: Option<String> = None;
        let mut app_id: Option<String> = None;
        let mut i = 0;
        while i < argv.len() {
            match argv[i].as_str() {
                "--app-id" | "-a" if i + 1 < argv.len() => {
                    app_id = Some(argv[i + 1].clone());
                    i += 2;
                }
                "--standalone" | "-s" | "--no-zygote" => i += 1,
                s if !s.starts_with('-') => {
                    target = Some(s.to_string());
                    i += 1;
                }
                _ => i += 1,
            }
        }
        return target.map(|t| (t, app_id));
    }

    if looks_like_nsh_app(program) {
        return Some((program.to_string(), None));
    }

    None
}

/// Returns `true` if `path` is an NSH app directory or `.tsx`/`.js`/`.nshc` entry file.
pub fn looks_like_nsh_app(path: &str) -> bool {
    let p = Path::new(path);
    if p.is_file() {
        return matches!(
            p.extension().and_then(|e| e.to_str()),
            Some("tsx" | "ts" | "jsx" | "js" | "nshc")
        );
    }
    if p.is_dir() {
        if crate::tsx_loader::resolve_native_package_entry(p).is_some() {
            return false;
        }
        return p.join("package.json").exists()
            || p.join("app/App.tsx").exists()
            || p.join("App.tsx").exists()
            || p.join("bundle.nshb").exists()
            || p.join("bundle.js").exists()
            || p.join("bundle.nshc").exists();
    }
    false
}

fn svc_gpu_info(desk: &DeskConn) -> Value {
    if let Some(g) = desk.query_gpu() {
        let major = (g.server_version >> 16) & 0xFFFF;
        let minor = g.server_version & 0xFFFF;
        json!({
            "ok": true,
            "deskVersion": format!("{major}.{minor}"),
            "g2dAvailable": g.g2d_available != 0,
            "gpuVersion": g.gpu_version,
            "clockHz": g.clock_hz,
            "clockMHz": g.clock_hz / 1_000_000,
            "pgl3dAvailable": g.pgl_3d_available != 0,
            "subsurfaceSupported": (g.caps_mask & (1u32 << 26)) != 0,
            "swapchainSupported": (g.caps_mask & (1u32 << 27)) != 0,
            "g2dAccel": (g.caps_mask & (1u32 << 28)) != 0,
            "capsMask": g.caps_mask,
            "capsHi": g.caps_hi,
            "backdropBlurSupported": (g.caps_hi & (1u32 << 3)) != 0,
            "regionsSupported": (g.caps_hi & (1u32 << 4)) != 0,
            "captureSupported": (g.caps_hi & (1u32 << 6)) != 0,
            "transformSupported": (g.caps_hi & (1u32 << 8)) != 0,
            "maxSubsurfaces": g.max_subsurfaces,
            "activeSubsurfaces": g.active_subsurfaces,
            "fps": g.compositor_fps,
        })
    } else {
        json!({
            "ok": false,
            "deskVersion": "1.0",
            "g2dAvailable": false,
            "pgl3dAvailable": false,
            "subsurfaceSupported": false,
            "swapchainSupported": false,
            "capsMask": 0,
            "capsHi": 0,
            "backdropBlurSupported": false,
            "regionsSupported": false,
            "captureSupported": false,
            "transformSupported": false,
            "fps": 0,
        })
    }
}

fn decode_rpi_revision(rev: u32) -> Option<(&'static str, &'static str, &'static str, String)> {
    // New-style Raspberry Pi revision code has bit 23 set.
    if (rev & (1 << 23)) == 0 {
        return None;
    }
    let board_type = (rev >> 4) & 0xFF;
    let proc_id = (rev >> 12) & 0xF;
    let mfg_id = (rev >> 16) & 0xF;
    let pcb_rev = rev & 0xF;

    let model = match board_type {
        0x08 => "Raspberry Pi 3 Model B",
        0x0D => "Raspberry Pi 3 Model B+",
        0x0E => "Raspberry Pi 3 Model A+",
        0x11 => "Raspberry Pi 4 Model B",
        0x12 => "Raspberry Pi Zero 2 W",
        0x13 => "Raspberry Pi 400",
        0x14 => "Raspberry Pi Compute Module 4",
        0x17 => "Raspberry Pi 5",
        _ => "Raspberry Pi",
    };
    let soc = match (board_type, proc_id) {
        (0x12, _) => "Broadcom BCM2710A1 (ARM Cortex-A53)",
        (_, 0) => "Broadcom BCM2835 (ARM1176JZF-S)",
        (_, 1) => "Broadcom BCM2836 (ARM Cortex-A7)",
        (_, 2) => "Broadcom BCM2837 (ARM Cortex-A53)",
        (_, 3) => "Broadcom BCM2711 (ARM Cortex-A72)",
        (_, 4) => "Broadcom BCM2712 (ARM Cortex-A76)",
        _ => "Broadcom ARM SoC",
    };
    let manufacturer = match mfg_id {
        0 => "Sony UK",
        1 => "Egoman",
        2 => "Embest",
        3 => "Sony Japan",
        4 => "Embest",
        5 => "Stadium",
        _ => "Raspberry Pi",
    };
    Some((model, soc, manufacturer, format!("1.{pcb_rev}")))
}

fn friendly_board_identity(machine: &str) -> (&'static str, &'static str) {
    match machine {
        "raspberry-pi2w" | "raspi2w" => (
            "Raspberry Pi Zero 2 W",
            "Broadcom BCM2710A1 (ARM Cortex-A53)",
        ),
        "raspi3" | "raspberry-pi3" => ("Raspberry Pi 3", "Broadcom BCM2837 (ARM Cortex-A53)"),
        "raspi4" | "raspberry-pi4" => ("Raspberry Pi 4", "Broadcom BCM2711 (ARM Cortex-A72)"),
        "raspi5" | "raspberry-pi5" => ("Raspberry Pi 5", "Broadcom BCM2712 (ARM Cortex-A76)"),
        "virt" | "aarch64-virt" => ("QEMU ARM64 Virtual Machine", "QEMU Virtual ARMv8-A CPU"),
        "miyoo" => ("Miyoo Mini", "SigmaStar SSD202D (Cortex-A7)"),
        "rk3566" | "rk3568" => ("Rockchip RK356x Board", "Rockchip RK3566/3568 (Cortex-A55)"),
        _ => ("EwokOS Hardware Platform", "ARM64 Processor"),
    }
}

fn svc_audio_info() -> Value {
    let mixer_present = crate::desk_ffi::dev_exists("/dev/audio");
    let hw_present = crate::desk_ffi::dev_exists("/dev/sound0");
    let (volume, active_streams) = crate::desk_ffi::audio_query().unwrap_or((-1, 0));
    let a2dp = query_bt_a2dp_state();
    let format = if a2dp.active {
        format!(
            "Bluetooth A2DP · {} (SBC {} kbps · {} Hz)",
            if a2dp.name.is_empty() { "Audio Sink" } else { &a2dp.name },
            a2dp.kbps,
            a2dp.rate
        )
    } else {
        "48 kHz · 16-bit S16LE · Stereo".to_string()
    };
    json!({
        "ok": true,
        "available": mixer_present || hw_present || a2dp.active,
        "mixerAvailable": mixer_present,
        "hwAvailable": hw_present,
        "btAudioActive": a2dp.active,
        "btAudioStreaming": a2dp.streaming,
        "btAudioName": a2dp.name,
        "btAudioKbps": a2dp.kbps,
        "mixerDev": "/dev/audio",
        "hwDev": if a2dp.active { "/dev/bt0" } else { "/dev/sound0" },
        "volume": if volume >= 0 { volume } else { 100 },
        "volumeKnown": volume >= 0,
        "activeStreams": active_streams.max(0),
        "maxStreams": 16,
        "sampleRate": if a2dp.active && a2dp.rate > 0 { a2dp.rate } else { 48000 },
        "channels": 2,
        "bitDepth": 16,
        "format": format,
    })
}

fn svc_audio_set_volume(args: &Value) -> Value {
    let Some(vol) = args.get("volume").and_then(Value::as_i64) else {
        return json!({ "ok": false, "error": "missing volume (0..100)" });
    };
    match crate::desk_ffi::audio_set_volume(vol as i32) {
        Ok(applied) => json!({ "ok": true, "volume": applied }),
        Err(rc) => json!({
            "ok": false,
            "error": format!("failed to set audio volume (rc={rc})"),
        }),
    }
}

fn svc_sys_hardware(desk: &DeskConn) -> Value {
    let snap: Value = crate::desk_ffi::sys_hardware_json()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));

    let machine = snap
        .get("machine")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let arch = snap
        .get("arch")
        .and_then(Value::as_str)
        .unwrap_or("aarch64");
    let (default_model, default_soc) = friendly_board_identity(machine);

    let mut board_model = default_model.to_string();
    let mut soc_name = default_soc.to_string();
    let mut manufacturer = String::new();
    let mut pcb_rev = String::new();
    let mut board_rev_hex = String::new();
    let mut serial = String::new();
    let mut board_mac = String::new();
    let mut firmware_rev_hex = String::new();
    let mut temp_c: Option<f64> = None;
    let mut temp_max_c: Option<f64> = None;
    let mut core_voltage_v: Option<f64> = None;
    let mut sdram_voltage_v: Option<f64> = None;
    let mut clocks_mhz = serde_json::Map::new();
    let mut arm_mem_bytes: u64 = 0;
    let mut gpu_mem_bytes: u64 = 0;
    let mut active_power: Vec<String> = Vec::new();
    let mut cpu_telemetry_available = false;

    if crate::desk_ffi::dev_exists("/dev/cpu") {
        if let Ok(raw) = crate::desk_ffi::dev_cmd("/dev/cpu", "info") {
            if let Ok(ci) = serde_json::from_str::<Value>(&raw) {
                cpu_telemetry_available = true;
                if let Some(fw) = ci.get("firmware") {
                    if let Some(h) = fw.get("revision_hex").and_then(Value::as_str) {
                        firmware_rev_hex = h.to_string();
                    }
                }
                if let Some(b) = ci.get("board") {
                    if let Some(rev_u) = b.get("revision").and_then(Value::as_u64) {
                        if let Some((m, s, mfg, pcb)) = decode_rpi_revision(rev_u as u32) {
                            board_model = m.to_string();
                            soc_name = s.to_string();
                            manufacturer = mfg.to_string();
                            pcb_rev = pcb;
                        }
                    }
                    if let Some(h) = b.get("revision_hex").and_then(Value::as_str) {
                        board_rev_hex = h.to_string();
                    }
                    if let Some(s) = b.get("serial").and_then(Value::as_str) {
                        serial = s.to_string();
                    }
                    if let Some(m) = b.get("mac").and_then(Value::as_str) {
                        board_mac = m.to_string();
                    }
                }
                if let Some(t) = ci.get("temperature") {
                    if t.get("current_available").and_then(Value::as_bool) == Some(true) {
                        if let Some(mc) = t.get("current_millic").and_then(Value::as_f64) {
                            temp_c = Some((mc / 100.0).round() / 10.0);
                        }
                    }
                    if t.get("max_available").and_then(Value::as_bool) == Some(true) {
                        if let Some(mc) = t.get("max_millic").and_then(Value::as_f64) {
                            temp_max_c = Some((mc / 100.0).round() / 10.0);
                        }
                    }
                }
                if let Some(vs) = ci.get("voltages").and_then(Value::as_array) {
                    for v in vs {
                        let name = v.get("name").and_then(Value::as_str).unwrap_or("");
                        if v.get("current_available").and_then(Value::as_bool) != Some(true) {
                            continue;
                        }
                        if let Some(uv) = v.get("current_uv").and_then(Value::as_f64) {
                            let volts = (uv / 1000.0).round() / 1000.0;
                            if name == "core" {
                                core_voltage_v = Some(volts);
                            } else if name == "sdram_c" {
                                sdram_voltage_v = Some(volts);
                            }
                        }
                    }
                }
                if let Some(cs) = ci.get("clocks").and_then(Value::as_array) {
                    for c in cs {
                        let name = c.get("name").and_then(Value::as_str).unwrap_or("");
                        if c.get("current_available").and_then(Value::as_bool) != Some(true) {
                            continue;
                        }
                        let hz = c.get("current_hz").and_then(Value::as_u64).unwrap_or(0);
                        if hz > 0 && !name.is_empty() && !name.starts_with("id_") {
                            clocks_mhz.insert(name.to_string(), json!((hz + 500_000) / 1_000_000));
                        }
                    }
                }
                if let Some(mem) = ci.get("memory") {
                    arm_mem_bytes = mem
                        .get("arm")
                        .and_then(|x| x.get("size"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                    gpu_mem_bytes = mem
                        .get("gpu")
                        .and_then(|x| x.get("size"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0);
                }
                if let Some(pw) = ci.get("power").and_then(Value::as_array) {
                    for p in pw {
                        if p.get("on").and_then(Value::as_bool) == Some(true) {
                            if let Some(name) = p.get("name").and_then(Value::as_str) {
                                if !name.starts_with("id_") {
                                    active_power.push(name.to_string());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut audio = svc_audio_info();
    if let Some(devs) = snap.get("devices") {
        if let Some(obj) = audio.as_object_mut() {
            let hw_drv = devs
                .get("sound0")
                .and_then(|d| d.get("driver"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let mix_drv = devs
                .get("audio")
                .and_then(|d| d.get("driver"))
                .and_then(Value::as_str)
                .unwrap_or("");
            obj.insert("hwDriver".to_string(), json!(hw_drv));
            obj.insert("mixerDriver".to_string(), json!(mix_drv));
        }
    }

    let gpu = svc_gpu_info(desk);

    json!({
        "ok": true,
        "machine": machine,
        "arch": arch,
        "pageSizeKb": snap.get("pageSizeKb").and_then(Value::as_u64).unwrap_or(4),
        "board": {
            "model": board_model,
            "soc": soc_name,
            "manufacturer": manufacturer,
            "pcbRev": pcb_rev,
            "revisionHex": board_rev_hex,
            "serial": serial,
            "mac": board_mac,
            "firmwareRevisionHex": firmware_rev_hex,
            "telemetryAvailable": cpu_telemetry_available,
            "tempC": temp_c,
            "tempMaxC": temp_max_c,
            "coreVoltageV": core_voltage_v,
            "sdramVoltageV": sdram_voltage_v,
            "clocksMHz": Value::Object(clocks_mhz),
            "armMemBytes": arm_mem_bytes,
            "gpuMemBytes": gpu_mem_bytes,
            "activePowerDomains": active_power,
        },
        "cpu": {
            "cores": snap.get("cores").and_then(Value::as_u64).unwrap_or(1),
            "coreBusy": snap.get("coreBusy").cloned().unwrap_or_else(|| json!([])),
            "uptimeSec": snap.get("uptimeSec").and_then(Value::as_u64).unwrap_or(0),
            "svcTotal": snap.get("svcTotal").and_then(Value::as_u64).unwrap_or(0),
            "taskCount": snap.get("taskCount").and_then(Value::as_u64).unwrap_or(0),
            "procCount": snap.get("procCount").and_then(Value::as_u64).unwrap_or(0),
        },
        "mem": snap.get("mem").cloned().unwrap_or_else(|| json!({})),
        "mmio": snap.get("mmio").cloned().unwrap_or_else(|| json!({})),
        "devices": snap.get("devices").cloned().unwrap_or_else(|| json!({})),
        "audio": audio,
        "gpu": gpu,
        "runtime": {
            "zygoteActive": crate::app_host::zygote_is_active(),
            "isolation": "per-app-process",
        },
    })
}

fn resolve_win_id(args: &Value, caller_win_id: i32) -> i32 {
    args.get("winId")
        .or_else(|| args.get("id"))
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .filter(|&v| v > 0)
        .unwrap_or(caller_win_id)
}

fn parse_argb_hex(s: &str) -> u32 {
    let hex = s.strip_prefix('#').or_else(|| s.strip_prefix("0x")).unwrap_or(s);
    match hex.len() {
        8 => u32::from_str_radix(hex, 16).unwrap_or(0),
        6 => 0xFF00_0000 | u32::from_str_radix(hex, 16).unwrap_or(0),
        _ => 0,
    }
}

fn svc_window_set_backdrop(desk: &DeskConn, caller_win_id: i32, args: &Value, scale: f32) -> Value {
    let wid = resolve_win_id(args, caller_win_id);
    if wid <= 0 {
        return json!({ "ok": false, "error": "window not mapped yet" });
    }
    let style = match args.get("style").and_then(Value::as_str).unwrap_or("none") {
        "blur" => 1u32,
        "acrylic" => 2u32,
        _ => args.get("style").and_then(Value::as_u64).unwrap_or(0) as u32,
    };
    let radius = (args.get("radius").and_then(Value::as_f64).unwrap_or(16.0) * scale as f64)
        .round()
        .max(0.0) as u32;
    let tint = args
        .get("tint")
        .and_then(|v| {
            v.as_u64()
                .map(|n| n as u32)
                .or_else(|| v.as_str().map(parse_argb_hex))
        })
        .unwrap_or(0);
    let corner = (args.get("cornerRadius").and_then(Value::as_f64).unwrap_or(0.0) * scale as f64)
        .round()
        .max(0.0) as u32;
    let rc = desk.set_backdrop(wid, style, radius, tint, corner);
    json!({ "ok": rc == 0, "rc": rc, "winId": wid })
}

fn svc_window_set_transform(
    desk: &DeskConn,
    caller_win_id: i32,
    args: &Value,
    scale: f32,
) -> ServiceOutcome {
    let wid = resolve_win_id(args, caller_win_id);
    if wid <= 0 {
        return ServiceOutcome {
            reply: Ok(json!({ "ok": false, "error": "window not mapped yet" })),
            action: None,
        };
    }
    let reset = args.get("reset").and_then(Value::as_bool).unwrap_or(false);
    let ease = match args.get("ease").and_then(Value::as_str).unwrap_or("out") {
        "none" => 0u32,
        "spring" => 2u32,
        _ => 1u32,
    };
    let flags = ease | if reset { 1u32 << 8 } else { 0u32 };
    let tx = (args.get("tx").and_then(Value::as_f64).unwrap_or(0.0) * scale as f64).round() as i32;
    let ty = (args.get("ty").and_then(Value::as_f64).unwrap_or(0.0) * scale as f64).round() as i32;
    let sx = (args.get("scaleX").and_then(Value::as_f64).unwrap_or(1.0) * 65536.0).round() as i32;
    let sy = (args.get("scaleY").and_then(Value::as_f64).unwrap_or(1.0) * 65536.0).round() as i32;
    let opacity = args
        .get("opacity")
        .and_then(Value::as_f64)
        .map(|v| {
            if v <= 1.0 {
                (v.clamp(0.0, 1.0) * 255.0).round() as u32
            } else {
                v.clamp(0.0, 255.0).round() as u32
            }
        })
        .unwrap_or(255u32);
    let duration_ms = args.get("durationMs").and_then(Value::as_u64).unwrap_or(0) as u32;
    let rc = desk.set_transform(wid, flags, tx, ty, sx, sy, opacity, duration_ms);
    // `deskd` lets an isolated app transform its own windows only; the shell
    // does it for another app's (Mission Control).
    if rc != 0 && wid != caller_win_id {
        return ServiceOutcome {
            reply: Ok(json!({ "ok": true, "delegated": true, "winId": wid })),
            action: Some(RuntimeAction::ForwardShellCommand {
                command: json!({
                    "op": "window.setTransform",
                    "winId": wid,
                    "flags": flags,
                    "tx": tx,
                    "ty": ty,
                    "scaleX": sx,
                    "scaleY": sy,
                    "opacity": opacity,
                    "durationMs": duration_ms,
                }),
            }),
        };
    }
    ServiceOutcome {
        reply: Ok(json!({ "ok": rc == 0, "rc": rc, "winId": wid })),
        action: None,
    }
}

fn parse_rect_array(val: Option<&Value>, scale: f32) -> Vec<[i32; 4]> {
    let Some(arr) = val.and_then(Value::as_array) else {
        return Vec::new();
    };
    let s = scale as f64;
    let mut out = Vec::with_capacity(arr.len().min(4));
    for item in arr.iter().take(4) {
        let x = (item.get("x").and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
        let y = (item.get("y").and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
        let w = (item.get("w").or_else(|| item.get("width")).and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
        let h = (item.get("h").or_else(|| item.get("height")).and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
        out.push([x, y, w, h]);
    }
    out
}

fn svc_window_set_regions(desk: &DeskConn, caller_win_id: i32, args: &Value, scale: f32) -> Value {
    let wid = resolve_win_id(args, caller_win_id);
    if wid <= 0 {
        return json!({ "ok": false, "error": "window not mapped yet" });
    }
    let mut flags = 0u32;
    let opaque = if args.get("opaque").is_some() {
        flags |= 1u32 << 0;
        parse_rect_array(args.get("opaque"), scale)
    } else {
        Vec::new()
    };
    let input = if args.get("input").is_some() {
        flags |= 1u32 << 1;
        parse_rect_array(args.get("input"), scale)
    } else {
        Vec::new()
    };
    let rc = desk.set_regions(wid, flags, &opaque, &input);
    json!({ "ok": rc == 0, "rc": rc, "winId": wid })
}

fn svc_window_set_size_hints(desk: &DeskConn, caller_win_id: i32, args: &Value, scale: f32) -> Value {
    let wid = resolve_win_id(args, caller_win_id);
    if wid <= 0 {
        return json!({ "ok": false, "error": "window not mapped yet" });
    }
    let s = scale as f64;
    let g = |k: &str| {
        let v = args.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        if v > 0.0 { (v * s).round() as i32 } else { 0 }
    };
    let rc = desk.set_size_hints(wid, g("minW"), g("minH"), g("maxW"), g("maxH"), g("stepW"), g("stepH"));
    json!({ "ok": rc == 0, "rc": rc })
}

fn svc_window_set_cursor(desk: &DeskConn, caller_win_id: i32, args: &Value) -> Value {
    let wid = resolve_win_id(args, caller_win_id);
    if wid <= 0 {
        return json!({ "ok": false, "error": "window not mapped yet" });
    }
    let cid = match args.get("cursor").and_then(Value::as_str).unwrap_or("default") {
        "pointer" => 1u32,
        "text" => 2u32,
        "crosshair" => 3u32,
        "move" => 4u32,
        "wait" => 5u32,
        "not-allowed" => 6u32,
        "resize-h" => 7u32,
        "resize-v" => 8u32,
        "resize-d1" => 9u32,
        "resize-d2" => 10u32,
        "hand" => 11u32,
        "hidden" => 0xFFFF_FFFFu32,
        _ => args.get("cursor").and_then(Value::as_u64).unwrap_or(0) as u32,
    };
    let rc = desk.set_cursor(wid, cid);
    json!({ "ok": rc == 0, "rc": rc })
}

fn svc_window_set_capture_preview(args: &Value, scale: f32) -> ServiceOutcome {
    let enabled = args.get("enabled").and_then(Value::as_bool).unwrap_or(true);
    if !enabled {
        return ServiceOutcome {
            reply: Ok(json!({ "ok": true, "enabled": false })),
            action: Some(RuntimeAction::SetCapturePreview { preview: None }),
        };
    }
    let s = scale as f64;
    let target_win_id = args.get("targetWinId").and_then(Value::as_i64).unwrap_or(0) as i32;
    let x = (args.get("x").and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
    let y = (args.get("y").and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
    let w = (args.get("w").or_else(|| args.get("width")).and_then(Value::as_f64).unwrap_or(320.0) * s).round() as i32;
    let h = (args.get("h").or_else(|| args.get("height")).and_then(Value::as_f64).unwrap_or(200.0) * s).round() as i32;
    let radius = (args.get("radius").and_then(Value::as_f64).unwrap_or(12.0) * s).round() as i32;
    let include_cursor = args.get("includeCursor").and_then(Value::as_bool).unwrap_or(true);
    let fps = args.get("fps").and_then(Value::as_u64).unwrap_or(15).clamp(2, 120);
    let preview = crate::surface_mgr::CapturePreview {
        target_win_id,
        x,
        y,
        w: w.max(32),
        h: h.max(32),
        radius: radius.max(0),
        include_cursor,
        interval_us: 1_000_000u64 / fps,
        last_us: 0,
    };
    ServiceOutcome {
        reply: Ok(json!({ "ok": true, "enabled": true, "targetWinId": target_win_id })),
        action: Some(RuntimeAction::SetCapturePreview {
            preview: Some(preview),
        }),
    }
}

fn svc_subsurface_attach(
    caller_win_id: i32,
    caller_instance_id: u32,
    args: &Value,
    scale: f32,
) -> ServiceOutcome {
    let parent_win_id = args
        .get("parentWinId")
        .and_then(Value::as_i64)
        .map(|v| v as i32)
        .filter(|&v| v > 0)
        .unwrap_or(caller_win_id);
    if parent_win_id <= 0 {
        return ServiceOutcome {
            reply: Ok(json!({ "ok": false, "error": "window not mapped yet" })),
            action: None,
        };
    }

    let kind = args.get("kind").and_then(Value::as_str).unwrap_or("");
    let program = match kind {
        "audio" => "/bin/desk-audio",
        "video" => "/bin/desk-video",
        "scene3d" | "3d" => "/bin/desk-3d",
        "sokol3d" | "sokol" | "matrix3d" | "matrix" | "three3d" | "three" => "/bin/desk-sokol3d",
        _ => {
            return ServiceOutcome {
                reply: Err(format!("unknown subsurface engine kind: {kind}")),
                action: None,
            };
        }
    };

    let s = scale as f64;
    let x = (args.get("x").and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
    let y = (args.get("y").and_then(Value::as_f64).unwrap_or(0.0) * s).round() as i32;
    let w = (args
        .get("width")
        .or_else(|| args.get("w"))
        .and_then(Value::as_f64)
        .unwrap_or(480.0)
        * s)
        .round()
        .clamp(32.0, 4096.0) as i32;
    let h = (args
        .get("height")
        .or_else(|| args.get("h"))
        .and_then(Value::as_f64)
        .unwrap_or(320.0)
        * s)
        .round()
        .clamp(32.0, 4096.0) as i32;

    let seq = NEXT_SUB_SEQ.fetch_add(1, Ordering::Relaxed);
    let (ctl_id, shm_opt) = if let Some(shm) = SubCtlShm::create() {
        (format!("shm_{}", shm.shm_id), Some(shm))
    } else {
        (format!("s{caller_instance_id}_{seq}"), None)
    };

    let mut argv = vec![
        parent_win_id.to_string(),
        ctl_id.clone(),
        x.to_string(),
        y.to_string(),
        w.to_string(),
        h.to_string(),
    ];
    if let Some(media) = args.get("media").and_then(Value::as_str)
        && !media.is_empty()
    {
        argv.push(media.to_string());
    }
    if matches!(kind, "three3d" | "three") && args.get("underlay").and_then(Value::as_bool) == Some(true) {
        if argv.len() == 6 {
            argv.push("auto".to_string());
        }
        argv.push("--underlay".to_string());
    }

    let pid = spawn_detached(program, &argv);
    if pid > 0 {
        if let Some(shm) = shm_opt
            && let Ok(mut map) = sub_ctl_map().lock()
        {
            map.insert(ctl_id.clone(), shm);
        }
        ServiceOutcome {
            reply: Ok(json!({
                "ok": true,
                "id": ctl_id,
                "parentWinId": parent_win_id,
                "pid": pid,
                "kind": kind,
            })),
            action: Some(RuntimeAction::TrackSubsurface { ctl_id }),
        }
    } else {
        ServiceOutcome {
            reply: Ok(json!({ "ok": false, "error": format!("spawn failed: {program}") })),
            action: None,
        }
    }
}

fn svc_subsurface_cmd(args: &Value, scale: f32) -> ServiceOutcome {
    let Some(ctl_id) = args.get("id").and_then(Value::as_str) else {
        return ServiceOutcome {
            reply: Err("missing subsurface id".to_string()),
            action: None,
        };
    };
    let Some(cmd) = args.get("cmd").and_then(Value::as_str) else {
        return ServiceOutcome {
            reply: Err("missing cmd".to_string()),
            action: None,
        };
    };
    let scaled_cmd = if let Some(rest) = cmd.strip_prefix("rect ") {
        let nums: Vec<f64> = rest
            .split_whitespace()
            .filter_map(|p| p.parse::<f64>().ok())
            .collect();
        if nums.len() >= 4 {
            let s = scale as f64;
            let x = (nums[0] * s).round() as i32;
            let y = (nums[1] * s).round() as i32;
            let w = (nums[2] * s).round().max(1.0) as i32;
            let h = (nums[3] * s).round().max(1.0) as i32;
            if nums.len() >= 5 {
                format!("rect {x} {y} {w} {h} {}", nums[4].round() as i32)
            } else {
                format!("rect {x} {y} {w} {h}")
            }
        } else {
            cmd.to_string()
        }
    } else {
        cmd.to_string()
    };
    match send_subsurface_cmd(ctl_id, &scaled_cmd) {
        Ok(()) => ServiceOutcome {
            reply: Ok(json!({ "ok": true })),
            action: None,
        },
        Err(e) => ServiceOutcome {
            reply: Ok(json!({ "ok": false, "error": e })),
            action: None,
        },
    }
}

fn svc_subsurface_status(args: &Value) -> Value {
    let Some(ctl_id) = args.get("id").and_then(Value::as_str) else {
        return json!({ "ok": false, "error": "missing subsurface id" });
    };
    if ctl_id.is_empty()
        || !ctl_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return json!({ "ok": false, "error": "invalid subsurface id" });
    }
    if let Ok(map) = sub_ctl_map().lock()
        && let Some(shm) = map.get(ctl_id)
    {
        return match shm.read_status() {
            Some(text) => serde_json::from_str::<Value>(&text)
                .unwrap_or_else(|_| json!({ "ok": false, "pending": true })),
            None => json!({ "ok": false, "pending": true }),
        };
    }
    let path = format!("/tmp/desk-sub-{ctl_id}.json");
    match std::fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .unwrap_or_else(|_| json!({ "ok": false, "pending": true })),
        Err(_) => json!({ "ok": false, "pending": true }),
    }
}

/// Signals a subsurface engine to quit and releases its SHM control entry.
pub fn cleanup_subsurface(ctl_id: &str) {
    let _ = send_subsurface_cmd(ctl_id, "quit");
    if let Ok(mut map) = sub_ctl_map().lock() {
        map.remove(ctl_id);
    }
    if let Ok(mut map) = sub_three_map().lock() {
        map.remove(ctl_id);
    }
}

fn ensure_three_shm(ctl_id: &str) -> Result<i32, String> {
    let mut map = sub_three_map().lock().map_err(|_| "lock poisoned".to_string())?;
    if let Some(existing) = map.get(ctl_id) {
        return Ok(existing.shm_id);
    }
    let shm = SubThreeShm::create().ok_or_else(|| "ewok_three_shm_create failed".to_string())?;
    let sid = shm.shm_id;
    map.insert(ctl_id.to_string(), shm);
    drop(map);
    send_subsurface_cmd(ctl_id, &format!("three_shm {sid}"))?;
    // Give desk-sokol3d one loop tick to attach SHM on very first upload.
    crate::desk_ffi::sleep_ms(12);
    Ok(sid)
}

fn json_f32_vec(v: Option<&Value>) -> Vec<f32> {
    v.and_then(Value::as_array)
        .map(|arr| arr.iter().map(|x| x.as_f64().unwrap_or(0.0) as f32).collect())
        .unwrap_or_default()
}

fn json_f32_3(v: Option<&Value>, def: [f32; 3]) -> [f32; 3] {
    if let Some(arr) = v.and_then(Value::as_array) && arr.len() >= 3 {
        [
            arr[0].as_f64().unwrap_or(def[0] as f64) as f32,
            arr[1].as_f64().unwrap_or(def[1] as f64) as f32,
            arr[2].as_f64().unwrap_or(def[2] as f64) as f32,
        ]
    } else {
        def
    }
}

/// Fast dependency-free Base64 decoder directly into a caller-provided byte slice.
fn decode_base64_into(b64: &str, out: &mut [u8]) -> Option<usize> {
    const LUT: [u8; 256] = {
        let mut t = [0xFFu8; 256];
        let mut i = 0u8;
        while i < 26 {
            t[(b'A' + i) as usize] = i;
            t[(b'a' + i) as usize] = 26 + i;
            i += 1;
        }
        let mut d = 0u8;
        while d < 10 {
            t[(b'0' + d) as usize] = 52 + d;
            d += 1;
        }
        t[b'+' as usize] = 62;
        t[b'/' as usize] = 63;
        t
    };
    let bytes = b64.as_bytes();
    let len = bytes.len();
    if len == 0 {
        return Some(0);
    }
    if len % 4 != 0 {
        return None;
    }
    let mut written = 0usize;
    let mut i = 0usize;
    while i < len {
        let a = LUT[bytes[i] as usize];
        let b = LUT[bytes[i + 1] as usize];
        if a == 0xFF || b == 0xFF {
            return None;
        }
        let c_raw = bytes[i + 2];
        let d_raw = bytes[i + 3];
        if i + 4 != len && (c_raw == b'=' || d_raw == b'=') {
            return None;
        }
        if written >= out.len() {
            return None;
        }
        out[written] = (a << 2) | (b >> 4);
        written += 1;
        if c_raw != b'=' {
            let c = LUT[c_raw as usize];
            if c == 0xFF || written >= out.len() {
                return None;
            }
            out[written] = (b << 4) | (c >> 2);
            written += 1;
            if d_raw != b'=' {
                let d = LUT[d_raw as usize];
                if d == 0xFF || written >= out.len() {
                    return None;
                }
                out[written] = (c << 6) | d;
                written += 1;
            }
        } else if d_raw != b'=' {
            return None;
        }
        i += 4;
    }
    Some(written)
}

fn svc_subsurface_upload_mesh(args: &Value) -> Value {
    let Some(ctl_id) = args.get("id").and_then(Value::as_str) else {
        return json!({ "ok": false, "error": "missing subsurface id" });
    };
    let Some(mesh_id) = args.get("meshId").and_then(Value::as_u64) else {
        return json!({ "ok": false, "error": "missing meshId" });
    };
    let sid = match ensure_three_shm(ctl_id) {
        Ok(id) => id,
        Err(e) => return json!({ "ok": false, "error": e }),
    };

    let Ok(map) = sub_three_map().lock() else {
        return json!({ "ok": false, "error": "lock poisoned" });
    };
    let Some(shm) = map.get(ctl_id) else {
        return json!({ "ok": false, "error": "three shm missing" });
    };

    // Fast binary Base64 path: decodes directly into SHM with zero intermediate Vecs.
    if let (Some(pos_b64), Some(idx_b64)) = (
        args.get("posB64").and_then(Value::as_str),
        args.get("idxB64").and_then(Value::as_str),
    ) {
        let nrm_b64 = args.get("nrmB64").and_then(Value::as_str);
        let col_b64 = args.get("colB64").and_then(Value::as_str);
        let res = shm.upload_mesh_with(
            mesh_id as u32,
            |s| {
                let pos_bytes = unsafe {
                    std::slice::from_raw_parts_mut(s.pos.as_mut_ptr() as *mut u8, s.pos.len() * 4)
                };
                let pb = decode_base64_into(pos_b64, pos_bytes)
                    .ok_or_else(|| "invalid posB64".to_string())?;
                if pb % 12 != 0 {
                    return Err("posB64 length not multiple of 12".to_string());
                }
                let vc = pb / 12;

                if let Some(nb) = nrm_b64 {
                    let nrm_bytes = unsafe {
                        std::slice::from_raw_parts_mut(s.nrm.as_mut_ptr() as *mut u8, s.nrm.len() * 4)
                    };
                    let got = decode_base64_into(nb, nrm_bytes)
                        .ok_or_else(|| "invalid nrmB64".to_string())?;
                    if got < vc * 12 {
                        for i in (got / 12)..vc {
                            s.nrm[i * 3] = 0.0;
                            s.nrm[i * 3 + 1] = 1.0;
                            s.nrm[i * 3 + 2] = 0.0;
                        }
                    }
                } else {
                    for i in 0..vc {
                        s.nrm[i * 3] = 0.0;
                        s.nrm[i * 3 + 1] = 1.0;
                        s.nrm[i * 3 + 2] = 0.0;
                    }
                }

                if let Some(cb) = col_b64 {
                    let col_bytes = unsafe {
                        std::slice::from_raw_parts_mut(s.col.as_mut_ptr() as *mut u8, s.col.len() * 4)
                    };
                    let got = decode_base64_into(cb, col_bytes)
                        .ok_or_else(|| "invalid colB64".to_string())?;
                    s.has_colors = if got >= vc * 12 { 1 } else { 0 };
                } else {
                    s.has_colors = 0;
                }

                let idx_bytes = unsafe {
                    std::slice::from_raw_parts_mut(s.idx.as_mut_ptr() as *mut u8, s.idx.len() * 2)
                };
                let ib = decode_base64_into(idx_b64, idx_bytes)
                    .ok_or_else(|| "invalid idxB64".to_string())?;
                if ib % 2 != 0 {
                    return Err("idxB64 length not multiple of 2".to_string());
                }
                Ok((vc, ib / 2))
            },
            || {
                let _ = send_subsurface_cmd(ctl_id, &format!("three_shm {sid}"));
            },
        );
        return match res {
            Ok((vc, ic)) => json!({ "ok": true, "meshId": mesh_id, "verts": vc, "tris": ic / 3 }),
            Err(e) => json!({ "ok": false, "error": e }),
        };
    }

    // Legacy JSON array fallback.
    let positions = json_f32_vec(args.get("positions"));
    let normals = json_f32_vec(args.get("normals"));
    let colors = args.get("colors").and_then(Value::as_array).map(|arr| {
        arr.iter().map(|x| x.as_f64().unwrap_or(1.0) as f32).collect::<Vec<f32>>()
    });
    let indices: Vec<u16> = args
        .get("indices")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().map(|x| x.as_u64().unwrap_or(0) as u16).collect())
        .unwrap_or_default();

    let res = shm.upload_mesh(
        mesh_id as u32,
        &positions,
        &normals,
        colors.as_deref(),
        &indices,
        || {
            let _ = send_subsurface_cmd(ctl_id, &format!("three_shm {sid}"));
        },
    );
    match res {
        Ok(()) => json!({ "ok": true, "meshId": mesh_id, "verts": positions.len() / 3, "tris": indices.len() / 3 }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// Fast path for an already attached surface. Never allocate SHM or wait for
/// renderer startup while borrowing a QuickJS buffer on the engine thread.
pub(crate) fn submit_three_bytes(ctl_id: &str, packet: &[u8]) -> bool {
    let Ok(map) = sub_three_map().try_lock() else { return false };
    let Some(shm) = map.get(ctl_id) else { return false };
    shm.is_attached() && shm.submit_frame_with(|frame| frame.import_bytes(packet)).is_some()
}

fn svc_subsurface_render_frame(args: &Value) -> Value {
    let Some(ctl_id) = args.get("id").and_then(Value::as_str) else {
        return json!({ "ok": false, "error": "missing subsurface id" });
    };
    if let Err(e) = ensure_three_shm(ctl_id) {
        return json!({ "ok": false, "error": e });
    }

    let Ok(map) = sub_three_map().lock() else {
        return json!({ "ok": false, "error": "lock poisoned" });
    };
    let Some(shm) = map.get(ctl_id) else {
        return json!({ "ok": false, "error": "three shm missing" });
    };
    if !shm.is_attached() {
        let _ = send_subsurface_cmd(ctl_id, &format!("three_shm {}", shm.shm_id));
    }

    let cam = args.get("camera");
    let count = shm.submit_frame_with(|frame| {
        frame.cam_pos = json_f32_3(cam.and_then(|c| c.get("pos")), [0.0, 2.2, 2.6]);
        frame.cam_target = json_f32_3(cam.and_then(|c| c.get("target")), [0.0, 0.6, 0.0]);
        frame.cam_up = json_f32_3(cam.and_then(|c| c.get("up")), [0.0, 1.0, 0.0]);
        frame.fov_deg = cam.and_then(|c| c.get("fov")).and_then(Value::as_f64).unwrap_or(45.0) as f32;
        frame.znear = cam.and_then(|c| c.get("near")).and_then(Value::as_f64).unwrap_or(0.05) as f32;
        frame.zfar = cam.and_then(|c| c.get("far")).and_then(Value::as_f64).unwrap_or(80.0) as f32;
        frame.bg_top_argb = args.get("bgTop").and_then(Value::as_u64).unwrap_or(0xFF10_223A) as u32;
        frame.bg_bottom_argb = args.get("bgBottom").and_then(Value::as_u64).unwrap_or(0xFF07_111E) as u32;
        frame.show_grid = if args.get("showGrid").and_then(Value::as_bool).unwrap_or(false) { 1 } else { 0 };
        frame.time_sec = args.get("time").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        frame.ambient_sky = json_f32_3(args.get("ambientSky"), [0.42, 0.50, 0.62]);
        frame.ambient_ground = json_f32_3(args.get("ambientGround"), [0.22, 0.17, 0.14]);
        for l in &mut frame.lights {
            l.enabled = 0;
        }
        if let Some(larr) = args.get("lights").and_then(Value::as_array) {
            for (i, l) in larr.iter().take(THREE_MAX_LIGHTS).enumerate() {
                frame.lights[i] = ThreeLightC {
                    enabled: 1,
                    dir: json_f32_3(l.get("dir"), [-0.5, 0.8, 0.4]),
                    color: json_f32_3(l.get("color"), [1.0, 0.95, 0.86]),
                    intensity: l.get("intensity").and_then(Value::as_f64).unwrap_or(1.1) as f32,
                };
            }
        }

        // Fast binary Base64 path: decodes 104-byte ThreeNodeC records directly into SHM.
        if let Some(nodes_b64) = args.get("nodesB64").and_then(Value::as_str) {
            let node_bytes = unsafe {
                std::slice::from_raw_parts_mut(
                    frame.nodes.as_mut_ptr() as *mut u8,
                    frame.nodes.len() * std::mem::size_of::<ThreeNodeC>(),
                )
            };
            if let Some(written) = decode_base64_into(nodes_b64, node_bytes) {
                if written % size_of::<ThreeNodeC>() != 0 {
                    return false;
                }
                let n = written / size_of::<ThreeNodeC>();
                for node in &mut frame.nodes[..n] {
                    node.opacity = node.opacity.clamp(0.0, 1.0);
                }
                frame.node_count = n as u32;
                return true;
            }
            return false;
        }

        // Legacy JSON tuple fallback.
        let mut count = 0usize;
        if let Some(narr) = args.get("nodes").and_then(Value::as_array) {
            for n in narr.iter().take(THREE_MAX_NODES) {
                let Some(arr) = n.as_array() else { continue };
                if arr.len() < 27 {
                    continue;
                }
                let mut m = [0.0f32; 16];
                for k in 0..16 {
                    m[k] = arr[3 + k].as_f64().unwrap_or(0.0) as f32;
                }
                frame.nodes[count] = ThreeNodeC {
                    mesh_id: arr[0].as_u64().unwrap_or(0) as u16,
                    shade: arr[1].as_u64().unwrap_or(0) as u8,
                    flags: arr[2].as_u64().unwrap_or(0) as u8,
                    matrix: m,
                    albedo: [
                        arr[19].as_f64().unwrap_or(1.0) as f32,
                        arr[20].as_f64().unwrap_or(1.0) as f32,
                        arr[21].as_f64().unwrap_or(1.0) as f32,
                    ],
                    emissive: [
                        arr[22].as_f64().unwrap_or(0.0) as f32,
                        arr[23].as_f64().unwrap_or(0.0) as f32,
                        arr[24].as_f64().unwrap_or(0.0) as f32,
                    ],
                    metallic: arr[25].as_f64().unwrap_or(0.05) as f32,
                    roughness: arr[26].as_f64().unwrap_or(0.75) as f32,
                    opacity: arr.get(27).and_then(Value::as_f64).unwrap_or(1.0).clamp(0.0, 1.0) as f32,
                };
                count += 1;
            }
        }
        frame.node_count = count as u32;
        true
    });
    match count {
        Some(n) => json!({ "ok": true, "nodes": n }),
        None => json!({ "ok": false, "error": "invalid nodesB64" }),
    }
}

fn svc_fs_write(args: &Value) -> Value {
    let Some(path) = args.get("path").and_then(Value::as_str) else {
        return json!({ "ok": false, "error": "missing path" });
    };
    let Some(text) = args.get("text").and_then(Value::as_str) else {
        return json!({ "ok": false, "error": "missing text" });
    };
    if path.contains("..")
        || (!path.starts_with("/etc/desk/") && !path.starts_with("/tmp/"))
    {
        return json!({ "ok": false, "error": "path not permitted" });
    }
    if text.len() > 256 * 1024 {
        return json!({ "ok": false, "error": "content too large" });
    }
    // Remove first only for on-disk /etc/desk/ (ext2d) so a shorter JSON config
    // never leaves trailing bytes; /tmp/ (ramfsd) supports O_TRUNC natively and
    // must not be unlinked while concurrent readers (e.g. deskd) poll it.
    if !path.starts_with("/tmp/") {
        let _ = std::fs::remove_file(path);
    }
    match OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(path)
    {
        Ok(mut f) => match f.write_all(text.as_bytes()) {
            Ok(()) => json!({ "ok": true, "path": path, "bytes": text.len() }),
            Err(e) => json!({ "ok": false, "path": path, "error": e.to_string() }),
        },
        Err(e) => json!({ "ok": false, "path": path, "error": e.to_string() }),
    }
}

fn svc_subsurface_detach(args: &Value) -> ServiceOutcome {
    let Some(ctl_id) = args.get("id").and_then(Value::as_str) else {
        return ServiceOutcome {
            reply: Ok(json!({ "ok": false })),
            action: None,
        };
    };
    cleanup_subsurface(ctl_id);
    ServiceOutcome {
        reply: Ok(json!({ "ok": true })),
        action: Some(RuntimeAction::UntrackSubsurface {
            ctl_id: ctl_id.to_string(),
        }),
    }
}

fn parse_hex_argb(s: &str) -> Option<u32> {
    let hex = s.trim().strip_prefix('#')?;
    match hex.len() {
        6 => u32::from_str_radix(hex, 16).ok().map(|rgb| 0xFF00_0000 | rgb),
        8 => u32::from_str_radix(hex, 16).ok(),
        _ => None,
    }
}

// ---- Real Network (/dev/net0), Wi-Fi (/dev/wl0), and Bluetooth (/dev/bt0) --

fn svc_net_info() -> Value {
    let has_net0 = crate::desk_ffi::dev_exists("/dev/net0");
    let has_eth0 = crate::desk_ffi::dev_exists("/dev/eth0");
    let has_wl0 = crate::desk_ffi::dev_exists("/dev/wl0");
    if !has_net0 {
        return json!({
            "ok": true,
            "available": false,
            "connected": false,
            "kind": "none",
            "interface": "",
            "linkDev": "",
            "ip": "",
            "netmask": "",
            "gateway": "",
            "broadcast": "",
            "mac": "",
            "interfaces": [],
            "reason": "/dev/net0 not mounted",
        });
    }

    let raw = crate::desk_ffi::dev_cmd("/dev/net0", "ip").unwrap_or_default();
    let ifaces: Vec<Value> = serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();

    let primary = ifaces.iter().find(|entry| {
        let ip = entry.get("ip").and_then(Value::as_str).unwrap_or("");
        !ip.is_empty() && ip != "0.0.0.0" && !ip.starts_with("127.")
    });

    let ip = primary
        .and_then(|e| e.get("ip"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let netmask = primary
        .and_then(|e| e.get("netmask"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let gateway = primary
        .and_then(|e| e.get("gateway"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let broadcast = primary
        .and_then(|e| e.get("broadcast"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let mac = primary
        .and_then(|e| e.get("mac"))
        .and_then(Value::as_str)
        .unwrap_or("");

    let kind = if has_wl0 {
        "wifi"
    } else if has_eth0 {
        "ethernet"
    } else {
        "net"
    };
    let link_dev = if has_wl0 {
        "/dev/wl0"
    } else if has_eth0 {
        "/dev/eth0"
    } else {
        "/dev/net0"
    };

    json!({
        "ok": true,
        "available": true,
        "connected": !ip.is_empty(),
        "kind": kind,
        "interface": "/dev/net0",
        "linkDev": link_dev,
        "ip": ip,
        "netmask": netmask,
        "gateway": gateway,
        "broadcast": broadcast,
        "mac": mac,
        "interfaces": ifaces,
    })
}

fn svc_net_probe(args: &Value) -> Value {
    let host = args
        .get("host")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let port = args
        .get("port")
        .and_then(Value::as_u64)
        .filter(|&p| p > 0 && p <= 65535)
        .unwrap_or(80) as u16;
    let timeout_ms = args
        .get("timeoutMs")
        .and_then(Value::as_i64)
        .unwrap_or(2500)
        .clamp(200, 15000) as i32;
    if host.is_empty() {
        return json!({ "ok": false, "reachable": false, "error": "missing host" });
    }
    match crate::desk_ffi::net_tcp_probe(host, port, timeout_ms) {
        Ok(rtt_ms) => json!({
            "ok": true,
            "reachable": true,
            "host": host,
            "port": port,
            "rttMs": rtt_ms,
        }),
        Err(rc) => json!({
            "ok": true,
            "reachable": false,
            "host": host,
            "port": port,
            "error": format!("connect failed (rc={rc})"),
        }),
    }
}

fn extract_http_headers(args: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(map) = args.get("headers").and_then(Value::as_object) {
        for (k, v) in map {
            let val = match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                Value::Bool(b) => b.to_string(),
                _ => continue,
            };
            if !k.trim().is_empty() {
                out.push((k.trim().to_string(), val));
            }
        }
    }
    out
}

fn svc_sys_exec(args: &Value) -> Value {
    let command = args
        .get("command")
        .or_else(|| args.get("cmd"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if command.is_empty() {
        return json!({ "ok": false, "error": "missing command" });
    }
    let cwd = args
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let timeout_ms = args
        .get("timeoutMs")
        .and_then(Value::as_i64)
        .unwrap_or(10_000)
        .clamp(200, 30_000) as i32;

    match crate::desk_ffi::sys_exec(command, cwd, timeout_ms) {
        Ok(res) => json!({
            "ok": !res.timed_out && res.exit_code == 0,
            "exitCode": res.exit_code,
            "output": res.output,
            "timedOut": res.timed_out,
            "truncated": res.truncated,
        }),
        Err(rc) => json!({
            "ok": false,
            "exitCode": -1,
            "output": "",
            "error": format!("exec failed (rc={rc})"),
        }),
    }
}

fn svc_net_fetch(args: &Value) -> Value {
    let parsed = if let Some(url) = args.get("url").and_then(Value::as_str) {
        match crate::http_transport::ParsedUrl::parse(url) {
            Some(parts) => parts,
            None => {
                return json!({
                    "ok": false,
                    "error": "invalid url (expected http:// or https://)",
                });
            }
        }
    } else {
        let host = args.get("host").and_then(Value::as_str).unwrap_or("").trim();
        let https = args.get("https").and_then(Value::as_bool).unwrap_or(false);
        let port = args
            .get("port")
            .and_then(Value::as_u64)
            .filter(|&p| p > 0 && p <= 65535)
            .unwrap_or(if https { 443 } else { 80 }) as u16;
        let path = args.get("path").and_then(Value::as_str).unwrap_or("/");
        if host.is_empty() {
            return json!({ "ok": false, "error": "missing url or host" });
        }
        crate::http_transport::ParsedUrl {
            https,
            host: host.to_string(),
            port,
            path: path.to_string(),
        }
    };

    let method = args
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .trim()
        .to_uppercase();
    let method = match method.as_str() {
        "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD" => method,
        _ => return json!({ "ok": false, "error": "unsupported HTTP method" }),
    };
    let timeout_ms = args
        .get("timeoutMs")
        .and_then(Value::as_i64)
        .unwrap_or(15_000)
        .clamp(200, 120_000) as i32;
    let body_str = args.get("body").and_then(Value::as_str);
    let headers = extract_http_headers(args);
    let proxy = args
        .get("proxy")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    match crate::http_transport::http_fetch(
        &parsed,
        &method,
        &headers,
        body_str.map(str::as_bytes),
        proxy,
        timeout_ms,
    ) {
        Ok(resp) => {
            let mut hdr_map = serde_json::Map::new();
            for (k, v) in resp.headers {
                hdr_map.insert(k, Value::String(v));
            }
            json!({
                "ok": resp.status > 0,
                "status": resp.status,
                "statusLine": resp.status_line,
                "headers": Value::Object(hdr_map),
                "body": resp.body,
                "latencyMs": resp.latency_ms,
            })
        }
        Err(err) => json!({
            "ok": false,
            "error": err,
        }),
    }
}

fn svc_ws_connect(args: &Value) -> Value {
    let url = args.get("url").and_then(Value::as_str).unwrap_or("").trim();
    if url.is_empty() {
        return json!({ "ok": false, "error": "missing ws url" });
    }
    let timeout_ms = args
        .get("timeoutMs")
        .and_then(Value::as_i64)
        .unwrap_or(5000)
        .clamp(200, 15000) as i32;
    match crate::ws_client::ws_connect(url, timeout_ms) {
        Ok(id) => json!({ "ok": true, "id": id }),
        Err(err) => json!({ "ok": false, "error": err }),
    }
}

fn svc_ws_send(args: &Value) -> Value {
    let id = args.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
    let text = args.get("text").and_then(Value::as_str).unwrap_or("");
    if id == 0 {
        return json!({ "ok": false, "error": "missing ws id" });
    }
    match crate::ws_client::ws_send(id, text) {
        Ok(()) => json!({ "ok": true }),
        Err(err) => json!({ "ok": false, "error": err }),
    }
}

fn svc_ws_poll(args: &Value) -> Value {
    let id = args.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
    if id == 0 {
        return json!({ "ok": false, "connected": false, "messages": [], "closed": true, "error": "missing ws id" });
    }
    match crate::ws_client::ws_poll(id) {
        Ok((messages, closed)) => json!({
            "ok": true,
            "connected": !closed,
            "messages": messages,
            "closed": closed,
        }),
        Err(err) => json!({
            "ok": false,
            "connected": false,
            "messages": [],
            "closed": true,
            "error": err,
        }),
    }
}

fn svc_ws_close(args: &Value) -> Value {
    let id = args.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
    if id > 0 {
        crate::ws_client::ws_close(id);
    }
    json!({ "ok": true })
}

fn svc_sse_open(args: &Value) -> Value {
    let url = args.get("url").and_then(Value::as_str).unwrap_or("").trim();
    if url.is_empty() {
        return json!({ "ok": false, "error": "missing sse url" });
    }
    let method = args
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .trim()
        .to_uppercase();
    let headers = extract_http_headers(args);
    let body = args
        .get("body")
        .and_then(Value::as_str)
        .map(|s| s.as_bytes().to_vec());
    let last_event_id = args
        .get("lastEventId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let proxy = args
        .get("proxy")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let timeout_ms = args
        .get("timeoutMs")
        .and_then(Value::as_i64)
        .unwrap_or(30_000)
        .clamp(200, 120_000) as i32;
    let opts = crate::sse_client::SseOpenOptions {
        url: url.to_string(),
        method,
        headers,
        body,
        last_event_id,
        proxy,
        timeout_ms,
    };
    match crate::sse_client::sse_open_with_options(opts) {
        Ok(id) => json!({ "ok": true, "id": id }),
        Err(err) => json!({ "ok": false, "error": err }),
    }
}

fn svc_sse_poll(args: &Value) -> Value {
    let id = args.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
    if id == 0 {
        return json!({
            "ok": false,
            "connected": false,
            "events": [],
            "closed": true,
            "error": "missing sse id",
        });
    }
    match crate::sse_client::sse_poll(id) {
        Ok((events, closed)) => {
            let list: Vec<Value> = events
                .into_iter()
                .map(|ev| {
                    json!({
                        "event": ev.event,
                        "id": ev.id,
                        "data": ev.data,
                    })
                })
                .collect();
            json!({
                "ok": true,
                "connected": !closed,
                "events": list,
                "closed": closed,
            })
        }
        Err(err) => json!({
            "ok": false,
            "connected": false,
            "events": [],
            "closed": true,
            "error": err,
        }),
    }
}

fn svc_sse_close(args: &Value) -> Value {
    let id = args.get("id").and_then(Value::as_u64).unwrap_or(0) as u32;
    if id > 0 {
        crate::sse_client::sse_close(id);
    }
    json!({ "ok": true })
}

fn svc_wifi_state() -> Value {
    let net = svc_net_info();
    if !crate::desk_ffi::dev_exists("/dev/wl0") {
        return json!({
            "ok": true,
            "available": false,
            "connected": false,
            "state": "unavailable",
            "ssid": "",
            "bssid": "",
            "rssi": 0,
            "channel": 0,
            "auth": "",
            "mac": "",
            "reason": "No Wi-Fi hardware (/dev/wl0 not mounted)",
            "net": net,
        });
    }
    let raw = crate::desk_ffi::dev_cmd("/dev/wl0", "state").unwrap_or_default();
    let parsed = serde_json::from_str::<Value>(&raw).unwrap_or_else(|_| json!({}));
    let state = parsed
        .get("state")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let ssid = parsed.get("ssid").and_then(Value::as_str).unwrap_or("");
    json!({
        "ok": true,
        "available": true,
        "connected": state == "connected" && !ssid.is_empty(),
        "state": state,
        "ssid": ssid,
        "bssid": parsed.get("bssid").and_then(Value::as_str).unwrap_or(""),
        "rssi": parsed.get("rssi").and_then(Value::as_i64).unwrap_or(0),
        "channel": parsed.get("channel").and_then(Value::as_i64).unwrap_or(0),
        "auth": parsed.get("auth").and_then(Value::as_str).unwrap_or(""),
        "cipher": parsed.get("cipher").and_then(Value::as_str).unwrap_or(""),
        "mac": parsed.get("mac").and_then(Value::as_str).unwrap_or(""),
        "type": parsed.get("type").and_then(Value::as_str).unwrap_or(""),
        "rxFrames": parsed.get("rx_frames").and_then(Value::as_u64).unwrap_or(0),
        "txFrames": parsed.get("tx_frames").and_then(Value::as_u64).unwrap_or(0),
        "sdioErrors": parsed.get("sdio_cmd_fails").and_then(Value::as_u64).unwrap_or(0),
        "net": net,
    })
}

fn svc_wifi_scan() -> Value {
    if !crate::desk_ffi::dev_exists("/dev/wl0") {
        return json!({ "ok": false, "available": false, "error": "/dev/wl0 not mounted" });
    }
    match crate::desk_ffi::dev_cmd("/dev/wl0", "scan") {
        Ok(raw) => json!({ "ok": true, "available": true, "reply": raw.trim() }),
        Err(rc) => json!({ "ok": false, "available": true, "error": format!("scan failed rc={rc}") }),
    }
}

fn svc_wifi_list() -> Value {
    if !crate::desk_ffi::dev_exists("/dev/wl0") {
        return json!({ "ok": true, "available": false, "networks": [] });
    }
    let raw = crate::desk_ffi::dev_cmd("/dev/wl0", "list").unwrap_or_default();
    let arr = serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let mut by_ssid: HashMap<String, Value> = HashMap::new();
    for item in arr {
        let ssid = item
            .get("ssid")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if ssid.is_empty() {
            continue;
        }
        let rssi = item.get("rssi").and_then(Value::as_i64).unwrap_or(-100);
        let replace = by_ssid
            .get(&ssid)
            .and_then(|cur| cur.get("rssi").and_then(Value::as_i64))
            .is_none_or(|cur_rssi| rssi > cur_rssi);
        if replace {
            by_ssid.insert(ssid, item);
        }
    }
    let mut networks: Vec<Value> = by_ssid.into_values().collect();
    networks.sort_by(|a, b| {
        let ra = a.get("rssi").and_then(Value::as_i64).unwrap_or(-100);
        let rb = b.get("rssi").and_then(Value::as_i64).unwrap_or(-100);
        rb.cmp(&ra)
    });
    json!({ "ok": true, "available": true, "networks": networks })
}

fn svc_wifi_connect(args: &Value) -> Value {
    if !crate::desk_ffi::dev_exists("/dev/wl0") {
        return json!({ "ok": false, "available": false, "error": "/dev/wl0 not mounted" });
    }
    let ssid = args.get("ssid").and_then(Value::as_str).unwrap_or("").trim();
    let password = args.get("password").and_then(Value::as_str).unwrap_or("");
    if ssid.is_empty() || ssid.chars().any(|c| c.is_control() || c == ' ') {
        return json!({ "ok": false, "available": true, "error": "invalid ssid" });
    }
    if password.chars().any(|c| c.is_control()) {
        return json!({ "ok": false, "available": true, "error": "invalid password" });
    }
    let cmd = if password.is_empty() {
        format!("connect {ssid}")
    } else {
        format!("connect {ssid} {password}")
    };
    match crate::desk_ffi::dev_cmd("/dev/wl0", &cmd) {
        Ok(reply) => json!({ "ok": true, "available": true, "reply": reply.trim() }),
        Err(rc) => json!({ "ok": false, "available": true, "error": format!("connect failed rc={rc}") }),
    }
}

fn svc_wifi_disconnect() -> Value {
    if !crate::desk_ffi::dev_exists("/dev/wl0") {
        return json!({ "ok": false, "available": false, "error": "/dev/wl0 not mounted" });
    }
    match crate::desk_ffi::dev_cmd("/dev/wl0", "disconnect") {
        Ok(reply) => json!({ "ok": true, "available": true, "reply": reply.trim() }),
        Err(rc) => json!({ "ok": false, "available": true, "error": format!("disconnect failed rc={rc}") }),
    }
}

fn parse_bt_kv_i64(line: &str, key: &str) -> Option<i64> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let tok = rest.split_whitespace().next()?;
    tok.parse::<i64>().ok()
}

fn parse_bt_kv_hex(line: &str, key: &str) -> Option<u32> {
    let idx = line.find(key)?;
    let rest = &line[idx + key.len()..];
    let tok = rest.split_whitespace().next()?;
    let hex = tok.strip_prefix("0x").or_else(|| tok.strip_prefix("0X")).unwrap_or(tok);
    u32::from_str_radix(hex, 16).ok()
}

fn is_valid_bt_addr(addr: &str) -> bool {
    let b = addr.as_bytes();
    if b.len() != 17 {
        return false;
    }
    for (i, &ch) in b.iter().enumerate() {
        if i % 3 == 2 {
            if ch != b':' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

#[derive(Default)]
struct BtA2dpSummary {
    active: bool,
    streaming: bool,
    addr: String,
    name: String,
    rate: i64,
    bitpool: i64,
    kbps: i64,
    baud: i64,
}

fn query_bt_a2dp_state() -> BtA2dpSummary {
    let mut s = BtA2dpSummary::default();
    if !crate::desk_ffi::dev_exists("/dev/bt0") {
        return s;
    }
    let raw = crate::desk_ffi::dev_cmd("/dev/bt0", "a2dp_state").unwrap_or_default();
    s.active = parse_bt_kv_i64(&raw, "active=").unwrap_or(0) != 0;
    s.streaming = parse_bt_kv_i64(&raw, "streaming=").unwrap_or(0) != 0;
    s.rate = parse_bt_kv_i64(&raw, "rate=").unwrap_or(0);
    s.bitpool = parse_bt_kv_i64(&raw, "bitpool=").unwrap_or(0);
    s.kbps = parse_bt_kv_i64(&raw, "kbps=").unwrap_or(0);
    s.baud = parse_bt_kv_i64(&raw, "baud=").unwrap_or(0);
    if let Some(pos) = raw.find("addr=") {
        if let Some(tok) = raw[pos + 5..].split_whitespace().next() {
            s.addr = tok.to_string();
        }
    }
    if let Some(pos) = raw.find("name=") {
        s.name = raw[pos + 5..].trim().to_string();
    }
    s
}

fn svc_bt_state() -> Value {
    if !crate::desk_ffi::dev_exists("/dev/bt0") {
        return json!({
            "ok": true,
            "available": false,
            "powered": false,
            "ready": false,
            "scanning": false,
            "deviceCount": 0,
            "pending": 0,
            "a2dpActive": false,
            "a2dpStreaming": false,
            "reason": "No Bluetooth adapter (/dev/bt0 not mounted)",
        });
    }
    let raw = crate::desk_ffi::dev_cmd("/dev/bt0", "state").unwrap_or_default();
    let powered = parse_bt_kv_i64(&raw, "powered=").unwrap_or(0) != 0;
    let ready = parse_bt_kv_i64(&raw, "ready=").unwrap_or(0) != 0;
    let scanning = parse_bt_kv_i64(&raw, "scanning=").unwrap_or(0) != 0;
    let device_count = parse_bt_kv_i64(&raw, "devices=").unwrap_or(0);
    let pending = parse_bt_kv_i64(&raw, "pending=").unwrap_or(0);
    let le_supported = parse_bt_kv_i64(&raw, "le_supported=").unwrap_or(0) != 0;
    let le_state = parse_bt_kv_i64(&raw, "le_state=").unwrap_or(0);
    let hogp_sub = parse_bt_kv_i64(&raw, "hogp_sub=").unwrap_or(0) != 0;
    let a2dp = if powered && ready {
        query_bt_a2dp_state()
    } else {
        BtA2dpSummary::default()
    };
    json!({
        "ok": true,
        "available": true,
        "powered": powered,
        "ready": ready,
        "scanning": scanning,
        "deviceCount": device_count,
        "pending": pending,
        "leSupported": le_supported,
        "leState": le_state,
        "hogpSub": hogp_sub,
        "a2dpActive": a2dp.active,
        "a2dpStreaming": a2dp.streaming,
        "a2dpAddr": a2dp.addr,
        "a2dpName": a2dp.name,
        "a2dpRate": a2dp.rate,
        "a2dpBitpool": a2dp.bitpool,
        "a2dpKbps": a2dp.kbps,
        "a2dpBaud": a2dp.baud,
        "raw": raw.trim(),
    })
}

fn svc_bt_devices() -> Value {
    if !crate::desk_ffi::dev_exists("/dev/bt0") {
        return json!({ "ok": true, "available": false, "devices": [] });
    }
    let raw_live = crate::desk_ffi::dev_cmd("/dev/bt0", "devices").unwrap_or_default();
    let raw_known = crate::desk_ffi::dev_cmd("/dev/bt0", "known").unwrap_or_default();

    #[derive(Clone)]
    struct BtDevRow {
        addr: String,
        name: String,
        cod: u32,
        rssi: i64,
        connected: bool,
        paired: bool,
        le: bool,
        appearance: i64,
        present: bool,
    }

    let mut by_addr: std::collections::HashMap<String, BtDevRow> = std::collections::HashMap::new();

    for line in raw_live.lines() {
        let Some(pos) = line.find("device ") else {
            continue;
        };
        let after = &line[pos + 7..];
        let Some(addr) = after.split_whitespace().next() else {
            continue;
        };
        if !is_valid_bt_addr(addr) {
            continue;
        }
        let cod = parse_bt_kv_hex(line, "class=").unwrap_or(0);
        let rssi = parse_bt_kv_i64(line, "rssi=").unwrap_or(0);
        let connected = parse_bt_kv_i64(line, "connected=").unwrap_or(0) != 0;
        let paired = parse_bt_kv_i64(line, "paired=").unwrap_or(0) != 0;
        let le = parse_bt_kv_i64(line, "le=").unwrap_or(0) != 0;
        let appearance = parse_bt_kv_i64(line, "appearance=").unwrap_or(0);
        let name = line
            .find("name=")
            .map(|i| line[i + 5..].trim())
            .filter(|s| !s.is_empty() && *s != "-")
            .unwrap_or(addr)
            .to_string();
        by_addr.insert(
            addr.to_ascii_uppercase(),
            BtDevRow {
                addr: addr.to_string(),
                name,
                cod,
                rssi,
                connected,
                paired,
                le,
                appearance,
                present: true,
            },
        );
    }

    // Merge persistently paired devices from `known` so "My Devices" matches macOS
    // even when a bonded keyboard/mouse is currently asleep or out of range.
    for line in raw_known.lines() {
        let Some(pos) = line.find("known ") else {
            continue;
        };
        let after = &line[pos + 6..];
        let Some(addr) = after.split_whitespace().next() else {
            continue;
        };
        if !is_valid_bt_addr(addr) {
            continue;
        }
        let paired = parse_bt_kv_i64(line, "paired=").unwrap_or(0) != 0;
        let has_key = parse_bt_kv_i64(line, "key=").unwrap_or(0) != 0;
        if !paired && !has_key {
            continue;
        }
        let known_name = line
            .find("name=")
            .map(|i| line[i + 5..].trim())
            .filter(|s| !s.is_empty() && *s != "-")
            .unwrap_or(addr)
            .to_string();
        let key = addr.to_ascii_uppercase();
        if let Some(existing) = by_addr.get_mut(&key) {
            existing.paired = true;
            if existing.name.eq_ignore_ascii_case(&existing.addr) && !known_name.eq_ignore_ascii_case(addr) {
                existing.name = known_name;
            }
        } else {
            by_addr.insert(
                key,
                BtDevRow {
                    addr: addr.to_string(),
                    name: known_name,
                    cod: 0,
                    rssi: 0,
                    connected: false,
                    paired: true,
                    le: false,
                    appearance: 0,
                    present: false,
                },
            );
        }
    }

    let mut rows: Vec<BtDevRow> = by_addr.into_values().collect();
    rows.sort_by(|a, b| {
        let rank = |d: &BtDevRow| -> u8 {
            if d.connected {
                0
            } else if d.paired && d.present {
                1
            } else if d.paired {
                2
            } else if !d.name.eq_ignore_ascii_case(&d.addr) {
                3
            } else {
                4
            }
        };
        let eff_rssi = |d: &BtDevRow| -> i64 {
            if d.rssi == 0 || d.rssi == 127 {
                -128
            } else {
                d.rssi
            }
        };
        rank(a)
            .cmp(&rank(b))
            .then_with(|| eff_rssi(b).cmp(&eff_rssi(a)))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
    });

    let devices: Vec<Value> = rows
        .into_iter()
        .map(|d| {
            let has_name = !d.name.is_empty() && !d.name.eq_ignore_ascii_case(&d.addr);
            json!({
                "addr": d.addr,
                "name": d.name,
                "hasName": has_name,
                "cod": d.cod,
                "rssi": d.rssi,
                "connected": d.connected,
                "paired": d.paired,
                "le": d.le,
                "appearance": d.appearance,
                "present": d.present,
            })
        })
        .collect();
    json!({ "ok": true, "available": true, "devices": devices })
}

fn svc_bt_cmd(args: &Value) -> Value {
    if !crate::desk_ffi::dev_exists("/dev/bt0") {
        return json!({ "ok": false, "available": false, "error": "/dev/bt0 not mounted" });
    }
    let op = args.get("op").and_then(Value::as_str).unwrap_or("").trim();
    let addr = args.get("addr").and_then(Value::as_str).unwrap_or("").trim();
    let cmd = match op {
        "open" | "close" | "stop" | "a2dp_close" => op.to_string(),
        "scan" => {
            let secs = args
                .get("seconds")
                .and_then(Value::as_i64)
                .unwrap_or(30)
                .clamp(5, 60);
            format!("scan {secs}")
        }
        "connect" | "pair" | "disconnect" | "unpair" | "forget" | "name" | "a2dp_open" => {
            if !is_valid_bt_addr(addr) {
                return json!({ "ok": false, "available": true, "error": "invalid bluetooth address" });
            }
            format!("{op} {addr}")
        }
        _ => return json!({ "ok": false, "available": true, "error": "unsupported bt op" }),
    };
    match crate::desk_ffi::dev_cmd("/dev/bt0", &cmd) {
        Ok(reply) => {
            let trimmed = reply.trim();
            if trimmed.starts_with("scan_busy") {
                return json!({ "ok": true, "available": true, "alreadyScanning": true, "reply": trimmed });
            }
            let first = trimmed.split_whitespace().next().unwrap_or("");
            if first.ends_with("_fail") || first.ends_with("_busy") {
                return json!({ "ok": false, "available": true, "error": trimmed, "reply": trimmed });
            }
            json!({ "ok": true, "available": true, "reply": trimmed })
        }
        Err(rc) => json!({ "ok": false, "available": true, "error": format!("bt cmd failed rc={rc}") }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fs_read_path_guard_blocks_traversal_and_dev_nodes() {
        assert!(is_safe_fs_list_path("/"));
        assert!(is_safe_fs_list_path("/dev"));
        assert!(is_safe_fs_list_path("/etc/desk/settings.json"));
        assert!(!is_safe_fs_list_path(""));
        assert!(!is_safe_fs_list_path("relative/path"));
        assert!(!is_safe_fs_list_path("/dev/../etc/passwd"));
        assert!(is_safe_fs_read_path("/"));
        assert!(is_safe_fs_read_path("/etc/desk/settings.json"));
        assert!(is_safe_fs_read_path("/usr/media/audio"));
        assert!(!is_safe_fs_read_path(""));
        assert!(!is_safe_fs_read_path("relative/path"));
        assert!(!is_safe_fs_read_path("/etc/desk/../../etc/passwd"));
        assert!(!is_safe_fs_read_path("/dev"));
        assert!(!is_safe_fs_read_path("/dev/mouse0"));
        assert!(!is_safe_fs_read_path("/dev/desk"));
    }

    #[test]
    fn decode_base64_into_handles_binary_padding_and_bounds() {
        let mut out = [0u8; 16];
        assert_eq!(decode_base64_into("", &mut out), Some(0));
        // "AAECAw==" -> [0, 1, 2, 3]
        assert_eq!(decode_base64_into("AAECAw==", &mut out), Some(4));
        assert_eq!(&out[..4], &[0, 1, 2, 3]);
        // "AQIDBAU=" -> [1, 2, 3, 4, 5]
        assert_eq!(decode_base64_into("AQIDBAU=", &mut out), Some(5));
        assert_eq!(&out[..5], &[1, 2, 3, 4, 5]);
        // Reject invalid length, invalid characters, and buffer overflow.
        assert_eq!(decode_base64_into("abc", &mut out), None);
        assert_eq!(decode_base64_into("!!!=", &mut out), None);
        assert_eq!(decode_base64_into("AA==AQID", &mut out), None);
        let mut tiny = [0u8; 2];
        assert_eq!(decode_base64_into("AAECAw==", &mut tiny), None);
    }

    #[test]
    fn native_rust_packages_are_not_classified_as_nsh_apps() {
        let base = std::env::temp_dir().join(format!(
            "ewok-nsh-launch-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let ocean = base.join("rust-sokol-ocean");
        let plugin = base.join("rust-ui-plugin-demo");
        let nsh_app = base.join("finder");
        std::fs::create_dir_all(&ocean).unwrap();
        std::fs::create_dir_all(&plugin).unwrap();
        std::fs::create_dir_all(&nsh_app).unwrap();

        std::fs::write(
            ocean.join("package.json"),
            r#"{"name":"@ewok/rust-sokol-ocean","entities":[{"id":"os.app.RustSokolOcean","type":"app","appType":"rust","entry":"rust-sokol-ocean"}]}"#,
        )
        .unwrap();
        std::fs::write(
            plugin.join("package.json"),
            r#"{"name":"rust-ui-plugin-demo","ewokos":{"id":"os.app.RustUiPluginDemo","appType":"rust","entry":"rust-ui-plugin-demo.so"}}"#,
        )
        .unwrap();
        std::fs::write(
            nsh_app.join("package.json"),
            r#"{"name":"@ewok/finder","entities":[{"id":"os.app.Finder","type":"app","entry":"Finder.tsx"}]}"#,
        )
        .unwrap();

        let ocean_s = ocean.to_string_lossy().to_string();
        let plugin_s = plugin.to_string_lossy().to_string();
        let nsh_s = nsh_app.to_string_lossy().to_string();

        assert!(!looks_like_nsh_app(&ocean_s));
        assert!(!looks_like_nsh_app(&plugin_s));
        assert!(looks_like_nsh_app(&nsh_s));
        assert_eq!(
            crate::tsx_loader::resolve_native_package_entry(&ocean).as_deref(),
            Some(format!("{ocean_s}/rust-sokol-ocean").as_str())
        );
        assert_eq!(
            crate::tsx_loader::resolve_native_package_entry(&plugin).as_deref(),
            Some(format!("{plugin_s}/rust-ui-plugin-demo.so").as_str())
        );
        assert_eq!(crate::tsx_loader::resolve_native_package_entry(&nsh_app), None);
        assert_eq!(resolve_nsh_launch_target(&ocean_s, &[]), None);
        assert_eq!(resolve_nsh_launch_target(&plugin_s, &[]), None);
        assert_eq!(
            resolve_nsh_launch_target(&nsh_s, &[]),
            Some((nsh_s.clone(), None))
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
