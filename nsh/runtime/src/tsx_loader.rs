//! Native on-device EwokOS package & NSH app loader (`package.json`):
//! 1. Unified npm-compatible `package.json` with top-level `"entities": [...]`
//!    covering `app`, `widget`, `service`, and `skill`.
//!    Decoupled from upstream `nsh`'s own `nsh.json` reader so future `nsh`
//!    upgrades never conflict with EwokOS's package specification.
//! 2. Prebuilt `bundle.nshb` (QuickJS bytecode pack for entry + chunks) fast
//!    path, with on-device `oxc` (`nsh_bundler::compile_module`) + `/tmp/nsh-cache/`
//!    mtime-validated fallback.
//! 3. Nested package layout (`app/`, `service/`, `widget/`, `widgets/`, `skill/`)
//!    with automatic root entry shim and `../shared/*` canonical chunk ids.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use nsh_core::access::Capabilities;
use nsh_core::desktop::{ApplicationOptions, MainWindowOptions};
use nsh_core::element::description::SetDescription;
use nsh_engine::{Bundle, Chunk, Policy};
use serde_json::{Value, json};

use crate::desk_ffi::klog_line;

/// Resolved NSH app ready to launch inside `MultiAppRuntime`.
pub struct LoadedApp {
    /// Logical app id (CLI override, `package.json` `entities[].id`, or directory name).
    pub app_id: String,
    /// Canonical dotted entity id (`package.json` `entities[].id`, e.g. `"os.app.Terminal"`).
    pub entity_id: String,
    /// Entity kind (`"app"` or `"widget"` for standalone widgets).
    pub entity_type: String,
    /// Short alias (e.g. `"finder"`, `"music"`).
    pub short_id: String,
    /// App role: `"app"` (default) or `"shell"`.
    pub role: String,
    /// Human-readable default window title.
    pub title: String,
    /// Package root directory (used for `assets/` resolution).
    pub root_dir: PathBuf,
    /// Whether this app may hibernate (snapshot + exit) after extended background idle.
    pub hibernatable: bool,
    /// Ready-to-run `Bundle` (entry module + sibling chunks + policy).
    pub bundle: Bundle,
}

impl LoadedApp {
    /// Returns `true` when this package's launchable app declares `"role": "shell"`.
    pub fn is_shell(&self) -> bool {
        self.role == "shell"
    }
}

/// Reads `<root>/package.json` and returns it only when it declares top-level `"entities": [...]`.
pub fn read_package(root: &Path) -> Option<Value> {
    let p = root.join("package.json");
    let text = fs::read_to_string(&p).ok()?;
    let v = serde_json::from_str::<Value>(&text).ok()?;
    v.get("entities").and_then(Value::as_array)?;
    Some(v)
}

/// Returns the primary launchable windowed entity from a parsed `package.json`:
/// first `"type": "app"`, otherwise the first `"type": "widget"` with `"standalone": true`.
pub fn primary_launch_entity(pkg: &Value) -> Option<&Value> {
    let entities = pkg.get("entities").and_then(Value::as_array)?;
    entities
        .iter()
        .find(|e| e.get("type").and_then(Value::as_str) == Some("app"))
        .or_else(|| {
            entities.iter().find(|e| {
                e.get("type").and_then(Value::as_str) == Some("widget")
                    && e.get("standalone").and_then(Value::as_bool) == Some(true)
            })
        })
}

/// Returns `true` if `path` is an installed NSH shell package (`package.json`
/// declares a launchable entity with `"role": "shell"`).
pub fn is_valid_shell_target(path: &str) -> bool {
    let p = Path::new(path);
    if !p.is_dir() {
        return false;
    }
    if let Some(pkg) = read_package(p)
        && let Some(ent) = primary_launch_entity(&pkg)
    {
        return ent.get("role").and_then(Value::as_str) == Some("shell");
    }
    false
}

/// Derives the logical session mode string (`"mobile"` or `"desktop"`) for a
/// shell directory path using its manifest `formFactors` or well-known name.
pub fn shell_mode_for_path(path: &str) -> &'static str {
    if path == "/apps/desktop-mobile" {
        return "mobile";
    }
    if path == "/apps/desktop" {
        return "desktop";
    }
    if let Some(pkg) = read_package(Path::new(path))
        && let Some(ent) = primary_launch_entity(&pkg)
        && let Some(arr) = ent.get("formFactors").and_then(Value::as_array)
    {
        let has_mobile = arr.iter().any(|v| v.as_str() == Some("mobile"));
        let has_desktop = arr.iter().any(|v| v.as_str() == Some("desktop"));
        if has_mobile && !has_desktop {
            return "mobile";
        }
    }
    "desktop"
}

/// Reads `/tmp/desk-session.json` (live runtime override) or `/etc/desk/session.json`
/// and returns the configured shell target path (e.g. `"/apps/desktop"` or
/// `"/apps/desktop-mobile"`), falling back cleanly.
pub fn load_session_shell() -> String {
    for path in ["/tmp/desk-session.json", "/etc/desk/session.json"] {
        if let Ok(text) = fs::read_to_string(path)
            && let Ok(v) = serde_json::from_str::<Value>(&text)
        {
            if let Some(shell) = v.get("shell").and_then(Value::as_str)
                && !shell.is_empty()
                && is_valid_shell_target(shell)
            {
                return shell.to_string();
            }
            if let Some(mode) = v
                .get("mode")
                .or_else(|| v.get("formFactor"))
                .and_then(Value::as_str)
            {
                let candidate = if mode == "mobile" {
                    "/apps/desktop-mobile"
                } else {
                    "/apps/desktop"
                };
                if is_valid_shell_target(candidate) {
                    return candidate.to_string();
                }
            }
        }
    }
    if Path::new("/apps/desktop").exists() {
        return "/apps/desktop".to_string();
    }
    if Path::new("/apps/desktop-mobile").exists() {
        return "/apps/desktop-mobile".to_string();
    }
    "/apps/desktop".to_string()
}

/// Curated metadata for native EwokOS X applications discovered under `/apps/<dir>`.
struct XAppMeta {
    name: &'static str,
    category: &'static str,
    dock_order: i64,
    accent: &'static str,
}

fn x_app_meta(dir_name: &str) -> Option<XAppMeta> {
    Some(match dir_name {
        "xterm" => XAppMeta { name: "XTerm", category: "system", dock_order: 110, accent: "#1e293b" },
        "calculator" => XAppMeta { name: "Calculator", category: "utilities", dock_order: 112, accent: "#f59e0b" },
        "calendar" => XAppMeta { name: "Calendar", category: "productivity", dock_order: 114, accent: "#ef4444" },
        "clock" => XAppMeta { name: "Clock", category: "utilities", dock_order: 116, accent: "#f97316" },
        "xfinder" => XAppMeta { name: "XFinder", category: "system", dock_order: 118, accent: "#3b82f6" },
        "ximg" => XAppMeta { name: "XImage", category: "media", dock_order: 120, accent: "#06b6d4" },
        "xread" => XAppMeta { name: "XReader", category: "productivity", dock_order: 122, accent: "#8b5cf6" },
        "SndPlayer" => XAppMeta { name: "Sound Player", category: "media", dock_order: 124, accent: "#ec4899" },
        "xprocs" => XAppMeta { name: "XProcs", category: "system", dock_order: 126, accent: "#10b981" },
        "xcores" => XAppMeta { name: "XCores", category: "system", dock_order: 128, accent: "#14b8a6" },
        "xlog" => XAppMeta { name: "XLog", category: "system", dock_order: 130, accent: "#64748b" },
        "xfonts" => XAppMeta { name: "XFonts", category: "utilities", dock_order: 132, accent: "#6366f1" },
        "xwifi" => XAppMeta { name: "XWiFi", category: "system", dock_order: 134, accent: "#0ea5e9" },
        "xbt" => XAppMeta { name: "XBluetooth", category: "system", dock_order: 136, accent: "#2563eb" },
        "xtheme" => XAppMeta { name: "XTheme", category: "system", dock_order: 138, accent: "#a855f7" },
        "xwm_theme" => XAppMeta { name: "XWM Theme", category: "system", dock_order: 140, accent: "#d946ef" },
        "xeyes" => XAppMeta { name: "XEyes", category: "utilities", dock_order: 142, accent: "#22c55e" },
        "multitouch" => XAppMeta { name: "MultiTouch", category: "utilities", dock_order: 144, accent: "#f43f5e" },
        "xapps" => XAppMeta { name: "XApps", category: "system", dock_order: 146, accent: "#0284c7" },
        "xDemo" => XAppMeta { name: "X Demo", category: "demos", dock_order: 148, accent: "#84cc16" },
        "wDemo" => XAppMeta { name: "Widget Demo", category: "demos", dock_order: 150, accent: "#eab308" },
        _ => return None,
    })
}

fn format_x_app_name(dir_name: &str) -> String {
    let mut out = String::with_capacity(dir_name.len());
    for (idx, part) in dir_name.split(['_', '-']).filter(|s| !s.is_empty()).enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            for c in first.to_uppercase() {
                out.push(c);
            }
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        dir_name.to_string()
    } else {
        out
    }
}

fn discover_icon_file(path: &Path, dir_name: &str) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    let len = meta.len();
    if !meta.is_file() || len == 0 || len > 256 * 1024 {
        return None;
    }
    Some(format!("asset:/__apps__/{dir_name}/res/icon.png"))
}

/// Scans `/apps/*/package.json` and returns the flat entity registry across all
/// four EwokOS entity classes (`app`, `widget`, `service`, `skill`).
pub fn discover_entities_registry(
    filter_type: Option<&str>,
    filter_package: Option<&str>,
) -> Vec<Value> {
    discover_entities_in_root(Path::new("/apps"), filter_type, filter_package)
}

/// Scans an explicit `apps_root` for `*/package.json` and emits every declared
/// `app` / `widget` / `service` / `skill` entity in flat registry order.
pub fn discover_entities_in_root(
    apps_root: &Path,
    filter_type: Option<&str>,
    filter_package: Option<&str>,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let prefix = apps_root.to_string_lossy();
    let prefix = prefix.trim_end_matches('/');

    let Ok(rd) = fs::read_dir(apps_root) else {
        return out;
    };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();

    for p in dirs {
        let dir_name = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if dir_name.is_empty() || dir_name == "shared" || dir_name.starts_with('.') {
            continue;
        }
        let Some(pkg) = read_package(&p) else {
            continue;
        };
        let pkg_name = pkg
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(dir_name)
            .to_string();
        if let Some(want_pkg) = filter_package
            && pkg_name != want_pkg
            && dir_name != want_pkg
        {
            continue;
        }
        let pkg_ver = pkg
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.0.0")
            .to_string();
        let pkg_dir = format!("{prefix}/{dir_name}");
        let Some(entities) = pkg.get("entities").and_then(Value::as_array) else {
            continue;
        };

        for ent in entities {
            let Some(id) = ent.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(kind) = ent.get("type").and_then(Value::as_str) else {
                continue;
            };
            if let Some(want_type) = filter_type
                && kind != want_type
            {
                continue;
            }
            let entry_rel = ent.get("entry").and_then(Value::as_str).unwrap_or("");
            let entry_abs = if entry_rel.is_empty() {
                pkg_dir.clone()
            } else {
                format!("{pkg_dir}/{entry_rel}")
            };
            let mut item = json!({
                "id": id,
                "type": kind,
                "package": pkg_name,
                "version": pkg_ver,
                "packageDir": pkg_dir,
                "entry": entry_abs,
                "name": ent.get("name").and_then(Value::as_str).unwrap_or(id),
                "description": ent.get("description").and_then(Value::as_str).unwrap_or(""),
            });
            if let Some(obj) = item.as_object_mut() {
                for key in [
                    "shortId",
                    "role",
                    "standalone",
                    "runtime",
                    "singleton",
                    "dependsOn",
                    "actions",
                    "queryParams",
                    "stateParams",
                    "controlParams",
                ] {
                    if let Some(v) = ent.get(key) {
                        obj.insert(key.to_string(), v.clone());
                    }
                }
            }
            out.push(item);
        }
    }

    out.sort_by(|a, b| {
        let ta = a.get("type").and_then(Value::as_str).unwrap_or("");
        let tb = b.get("type").and_then(Value::as_str).unwrap_or("");
        ta.cmp(tb).then_with(|| {
            let ia = a.get("id").and_then(Value::as_str).unwrap_or("");
            let ib = b.get("id").and_then(Value::as_str).unwrap_or("");
            ia.cmp(ib)
        })
    });
    out
}

/// Scans `/apps/*/package.json`, native EwokOS X applications (`/apps/<dir>/<dir>`),
/// and optional `/etc/desk/apps.json` native apps to produce the launchable app
/// registry returned by `ewok.apps.list`.
pub fn discover_apps_registry(filter_role: Option<&str>, form_factor: Option<&str>) -> Vec<Value> {
    discover_apps_in_root(
        Path::new("/apps"),
        Some(Path::new("/etc/desk/apps.json")),
        filter_role,
        form_factor,
    )
}

/// Scans an explicit `apps_root` directory (and optional `apps.json` manifest)
/// for EwokOS packages (`package.json`) and native EwokOS X apps (`<dir>/<dir>`).
pub fn discover_apps_in_root(
    apps_root: &Path,
    apps_json_path: Option<&Path>,
    filter_role: Option<&str>,
    form_factor: Option<&str>,
) -> Vec<Value> {
    let mut entries: Vec<Value> = Vec::new();
    let apps_root_str = apps_root.to_string_lossy();
    let apps_root_prefix = apps_root_str.trim_end_matches('/');

    if let Ok(rd) = fs::read_dir(apps_root) {
        for ent in rd.flatten() {
            let p = ent.path();
            if !p.is_dir() {
                continue;
            }
            let dir_name = p
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if dir_name.is_empty() || dir_name == "shared" || dir_name.starts_with('.') {
                continue;
            }
            let Some(pkg) = read_package(&p) else {
                // Native EwokOS X app fallback: `/apps/<dir>/<dir>` executable
                // with optional native PNG icon `/apps/<dir>/res/icon.png`.
                let bin_path = p.join(&dir_name);
                if !bin_path.is_file() {
                    continue;
                }
                if let Some(want_role) = filter_role
                    && want_role != "app"
                {
                    continue;
                }
                let form_factors = vec![
                    "desktop".to_string(),
                    "tablet".to_string(),
                    "mobile".to_string(),
                ];
                if let Some(ff) = form_factor
                    && !form_factors.iter().any(|x| x == ff)
                {
                    continue;
                }
                let meta = x_app_meta(&dir_name);
                let name = meta
                    .as_ref()
                    .map(|m| m.name.to_string())
                    .unwrap_or_else(|| format_x_app_name(&dir_name));
                let category = meta
                    .as_ref()
                    .map(|m| m.category)
                    .unwrap_or("utilities");
                let dock_order = meta.as_ref().map(|m| m.dock_order).unwrap_or(160);
                let accent = meta.as_ref().map(|m| m.accent).unwrap_or("#64748b");
                let icon_png = p.join("res").join("icon.png");
                let icon_file = discover_icon_file(&icon_png, &dir_name);
                let short_id = dir_name.to_ascii_lowercase();
                let mut entry = json!({
                    "id": format!("org.ewokos.x.{short_id}"),
                    "shortId": short_id,
                    "name": name,
                    "role": "app",
                    "entityType": "app",
                    "path": format!("{apps_root_prefix}/{dir_name}/{dir_name}"),
                    "icon": dir_name,
                    "category": category,
                    "formFactors": form_factors,
                    "orientation": "any",
                    "launchMode": "multiInstance",
                    "dockOrder": dock_order,
                    "pinned": false,
                    "accent": accent,
                    "native": true,
                    "xapp": true,
                });
                if let Some(uri) = icon_file
                    && let Some(obj) = entry.as_object_mut()
                {
                    obj.insert("iconFile".to_string(), Value::String(uri));
                }
                entries.push(entry);
                continue;
            };

            // Pure service/skill/library packages have no launchable window entity.
            let Some(m) = primary_launch_entity(&pkg) else {
                continue;
            };
            let entity_type = m.get("type").and_then(Value::as_str).unwrap_or("app");
            let id = m
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or(&dir_name)
                .to_string();
            let short_id = m
                .get("shortId")
                .and_then(Value::as_str)
                .unwrap_or(&dir_name)
                .to_string();
            let name = m
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&short_id)
                .to_string();
            let role = m
                .get("role")
                .and_then(Value::as_str)
                .unwrap_or("app")
                .to_string();
            if let Some(want_role) = filter_role
                && role != want_role
            {
                continue;
            }
            let form_factors: Vec<String> = m
                .get("formFactors")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(ToString::to_string)
                        .collect()
                })
                .unwrap_or_else(|| vec!["desktop".to_string(), "mobile".to_string()]);
            if let Some(ff) = form_factor
                && !form_factors.iter().any(|x| x == ff)
            {
                continue;
            }
            let icon = m
                .get("icon")
                .and_then(Value::as_str)
                .unwrap_or(&short_id)
                .to_string();
            let category = m
                .get("category")
                .and_then(Value::as_str)
                .unwrap_or("utilities")
                .to_string();
            let launch_mode = m
                .get("launchMode")
                .and_then(Value::as_str)
                .unwrap_or("singleInstance")
                .to_string();
            let orientation = m
                .get("orientation")
                .and_then(Value::as_str)
                .unwrap_or("any")
                .to_string();
            let dock_order = m.get("dockOrder").and_then(Value::as_i64).unwrap_or(100);
            let pinned = m.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            let accent = m
                .get("accent")
                .and_then(Value::as_str)
                .unwrap_or("#3b82f6")
                .to_string();
            let pkg_name = pkg
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(&dir_name);
            let pkg_version = pkg
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("0.0.0");
            let path = format!("{apps_root_prefix}/{dir_name}");
            entries.push(json!({
                "id": id,
                "shortId": short_id,
                "name": name,
                "role": role,
                "entityType": entity_type,
                "package": pkg_name,
                "version": pkg_version,
                "path": path,
                "icon": icon,
                "category": category,
                "formFactors": form_factors,
                "orientation": orientation,
                "launchMode": launch_mode,
                "dockOrder": dock_order,
                "pinned": pinned,
                "accent": accent,
                "native": false,
            }));
        }
    }

    // Optional native binary app entries (e.g. /bin/taskmgr) in /etc/desk/apps.json.
    if let Some(json_path) = apps_json_path
        && let Ok(text) = fs::read_to_string(json_path)
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&text)
    {
        for item in arr {
            let role = item.get("role").and_then(Value::as_str).unwrap_or("app");
            if let Some(want_role) = filter_role
                && role != want_role
            {
                continue;
            }
            if let Some(ff) = form_factor
                && let Some(ffs) = item.get("formFactors").and_then(Value::as_array)
                && !ffs.iter().any(|x| x.as_str() == Some(ff))
            {
                continue;
            }
            entries.push(item);
        }
    }

    entries.sort_by(|a, b| {
        let oa = a.get("dockOrder").and_then(Value::as_i64).unwrap_or(100);
        let ob = b.get("dockOrder").and_then(Value::as_i64).unwrap_or(100);
        oa.cmp(&ob).then_with(|| {
            let na = a.get("name").and_then(Value::as_str).unwrap_or("");
            let nb = b.get("name").and_then(Value::as_str).unwrap_or("");
            na.cmp(nb)
        })
    });
    entries
}

/// Loads an NSH package from `target` (either a package directory like `/apps/desktop`
/// containing `package.json`, or a single `.tsx`/`.js`/`.nshb`/`.nshc` file).
pub fn load_app(target: &str, app_id_override: Option<&str>) -> Result<LoadedApp, String> {
    let target_path = Path::new(target);
    if !target_path.exists() {
        return Err(format!("app path does not exist: {target}"));
    }

    let (root_dir, explicit_file) = if target_path.is_dir() {
        (target_path.to_path_buf(), None)
    } else {
        (
            target_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| PathBuf::from(".")),
            Some(target_path.to_path_buf()),
        )
    };

    let pkg = read_package(&root_dir);
    let entity = pkg.as_ref().and_then(primary_launch_entity);
    let dir_name = root_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("app")
        .to_string();

    let manifest_entity_id = entity
        .and_then(|m| m.get("id"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    let app_id = app_id_override
        .map(ToString::to_string)
        .or_else(|| manifest_entity_id.clone())
        .unwrap_or_else(|| dir_name.clone());

    // Preserve canonical dotted entity id (e.g. `os.app.Terminal`) even when Dock
    // launches with a short `--app-id terminal` override.
    let entity_id = app_id_override
        .filter(|s| s.contains('.'))
        .map(ToString::to_string)
        .or(manifest_entity_id)
        .unwrap_or_else(|| app_id.clone());

    let entity_type = entity
        .and_then(|m| m.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("app")
        .to_string();

    let short_id = entity
        .and_then(|m| m.get("shortId"))
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or_else(|| dir_name.clone());

    let role = entity
        .and_then(|m| m.get("role"))
        .and_then(Value::as_str)
        .unwrap_or("app")
        .to_string();

    let title = entity
        .and_then(|m| {
            m.get("window")
                .and_then(|w| w.get("title"))
                .and_then(Value::as_str)
                .or_else(|| m.get("name").and_then(Value::as_str))
        })
        .unwrap_or(&dir_name)
        .to_string();

    let hibernatable = entity
        .and_then(|m| m.get("hibernatable"))
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let entry_rel = entity
        .and_then(|m| m.get("entry"))
        .and_then(Value::as_str);

    let mut bundle = load_bundle(
        &root_dir,
        explicit_file.as_deref(),
        entry_rel,
        &entity_id,
        &entity_type,
    )?;
    apply_entity_manifest(&mut bundle, &app_id, entity)?;

    Ok(LoadedApp {
        app_id,
        entity_id,
        entity_type,
        short_id,
        role,
        title,
        root_dir,
        hibernatable,
        bundle,
    })
}

fn apply_entity_manifest(
    bundle: &mut Bundle,
    app_id: &str,
    entity: Option<&Value>,
) -> Result<(), String> {
    bundle.app_id = Some(app_id.to_string());
    let mut policy = Policy::development();
    // Default-deny: an entity without an explicit `"capabilities"` block in
    // `package.json` receives zero host capabilities instead of `Capabilities::all()`.
    policy.declared = Some(Capabilities::default());

    if let Some(m) = entity {
        if let Some(caps) = m.get("capabilities") {
            let (declared, _dropped) = Capabilities::from_json_lenient(caps)?;
            policy.declared = Some(declared);
        }
        if let Some(window) = m.get("window") {
            bundle.main_window = MainWindowOptions::from_json(window).ok();
        }
        if let Some(application) = m.get("application") {
            bundle.application = ApplicationOptions::from_json(application).ok();
        }
    }

    // Built-in private lifecycle & state-preservation primitives are safe for
    // every app (scoped strictly to the calling process's own snapshot/flag).
    if let Some(ref mut caps) = policy.declared {
        let has_wildcard = caps.host.iter().any(|h| h == "ewok.*" || h == "*");
        if !has_wildcard {
            for builtin in [
                "ewok.state.save",
                "ewok.state.load",
                "ewok.lifecycle.setKeepAlive",
                "ewok.entity.publishState",
                "ewok.entity.controlReply",
            ] {
                if !caps.host.iter().any(|h| h == builtin) {
                    caps.host.push(builtin.to_string());
                }
            }
        }
    }

    bundle.policy = policy;
    Ok(())
}

fn load_bundle(
    root: &Path,
    explicit_file: Option<&Path>,
    entry_rel: Option<&str>,
    root_entity_id: &str,
    root_entity_type: &str,
) -> Result<Bundle, String> {
    if let Some(file) = explicit_file {
        return load_single_entry(root, file, root_entity_id, root_entity_type);
    }

    // Prefer precompiled `bundle.nshb` (QuickJS bytecode pack for entry + chunks)
    // when it exists, matches this runtime's QuickJS `BYTECODE_VERSION`, and is
    // at least as new as the package & shared `.tsx/.ts` source trees.
    let tsx_entry = resolve_entry_file(root, entry_rel);
    let prebuilt_nshb = root.join("bundle.nshb");
    let prebuilt_nshc = root.join("bundle.nshc");
    let prebuilt_js = root.join("bundle.js");

    if prebuilt_nshb.is_file()
        && !sources_newer_than(root, &prebuilt_nshb)
        && !shared_sources_newer_than(root, &prebuilt_nshb)
    {
        match load_nshb(&prebuilt_nshb) {
            Ok(bundle) => return Ok(bundle),
            Err(err) => {
                klog_line(&format!(
                    "nsh: ignoring stale/incompatible {}: {err}",
                    prebuilt_nshb.display()
                ));
            }
        }
    }

    if prebuilt_nshc.is_file() && !sources_newer_than(root, &prebuilt_nshc) {
        let bytes = fs::read(&prebuilt_nshc).map_err(|e| format!("read bundle.nshc: {e}"))?;
        return Ok(unsafe { Bundle::bytecode(bytes) });
    }
    if prebuilt_js.is_file() && !sources_newer_than(root, &prebuilt_js) {
        let code = fs::read_to_string(&prebuilt_js).map_err(|e| format!("read bundle.js: {e}"))?;
        return Ok(Bundle::source(code));
    }

    if let Some(entry) = tsx_entry {
        return compile_tsx_project(root, &entry, root_entity_id, root_entity_type);
    }

    if prebuilt_nshb.is_file() {
        return load_nshb(&prebuilt_nshb);
    }
    if prebuilt_js.is_file() {
        let code = fs::read_to_string(&prebuilt_js).map_err(|e| format!("read bundle.js: {e}"))?;
        return Ok(Bundle::source(code));
    }
    if prebuilt_nshc.is_file() {
        let bytes = fs::read(&prebuilt_nshc).map_err(|e| format!("read bundle.nshc: {e}"))?;
        return Ok(unsafe { Bundle::bytecode(bytes) });
    }

    Err(format!(
        "no launchable entry, bundle.nshb, bundle.js, or bundle.nshc found in {}",
        root.display()
    ))
}

fn resolve_entry_file(root: &Path, entry_rel: Option<&str>) -> Option<PathBuf> {
    if let Some(rel) = entry_rel {
        let p = root.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    for rel in ["app/App.tsx", "App.tsx", "index.tsx"] {
        let p = root.join(rel);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn load_nshb(path: &Path) -> Result<Bundle, String> {
    const MAGIC: &[u8; 4] = b"NSHB";
    const FORMAT_VERSION: u32 = 1;

    let raw = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    let mut pos = 0usize;
    let take_u32 = |pos: &mut usize| -> Result<u32, String> {
        let end = pos.checked_add(4).ok_or_else(|| "nshb overflow".to_string())?;
        let slice = raw
            .get(*pos..end)
            .ok_or_else(|| "truncated nshb header".to_string())?;
        *pos = end;
        Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
    };
    let take_bytes = |pos: &mut usize, len: usize| -> Result<&[u8], String> {
        let end = pos
            .checked_add(len)
            .ok_or_else(|| "nshb length overflow".to_string())?;
        let slice = raw
            .get(*pos..end)
            .ok_or_else(|| "truncated nshb payload".to_string())?;
        *pos = end;
        Ok(slice)
    };

    if take_bytes(&mut pos, 4)? != MAGIC {
        return Err("invalid nshb magic".to_string());
    }
    let fmt_ver = take_u32(&mut pos)?;
    if fmt_ver != FORMAT_VERSION {
        return Err(format!("unsupported nshb format v{fmt_ver}"));
    }
    let bc_ver_len = take_u32(&mut pos)? as usize;
    let bc_ver_bytes = take_bytes(&mut pos, bc_ver_len)?;
    let bc_ver = std::str::from_utf8(bc_ver_bytes)
        .map_err(|_| "invalid utf-8 bytecode version in nshb".to_string())?;
    if bc_ver != nsh_js::BYTECODE_VERSION {
        return Err(format!(
            "bytecode version mismatch (file '{bc_ver}' != runtime '{}')",
            nsh_js::BYTECODE_VERSION
        ));
    }

    let entry_len = take_u32(&mut pos)? as usize;
    let entry_bytes = take_bytes(&mut pos, entry_len)?.to_vec();
    let chunk_count = take_u32(&mut pos)? as usize;
    let mut chunks = Vec::with_capacity(chunk_count);
    for _ in 0..chunk_count {
        let id_len = take_u32(&mut pos)? as usize;
        let id_bytes = take_bytes(&mut pos, id_len)?;
        let id = std::str::from_utf8(id_bytes)
            .map_err(|_| "invalid utf-8 chunk id in nshb".to_string())?
            .to_string();
        let bc_len = take_u32(&mut pos)? as usize;
        let bc = take_bytes(&mut pos, bc_len)?.to_vec();
        // SAFETY: verified magic, format version, and exact `nsh_js::BYTECODE_VERSION`
        // from our own build-time `nsh-precompile` binary.
        chunks.push(unsafe { Chunk::bytecode(id, bc) });
    }

    // SAFETY: verified magic, format version, and exact `nsh_js::BYTECODE_VERSION`.
    let mut bundle = unsafe { Bundle::bytecode(entry_bytes) };
    if !chunks.is_empty() {
        bundle.chunks = Arc::new(chunks);
    }
    Ok(bundle)
}

fn shared_sources_newer_than(root: &Path, artifact: &Path) -> bool {
    let shared_dir = root
        .parent()
        .map(|p| p.join("shared"))
        .filter(|p| p.is_dir())
        .or_else(|| {
            let p = PathBuf::from("/apps/shared");
            p.is_dir().then_some(p)
        });
    shared_dir.is_some_and(|dir| sources_newer_than(&dir, artifact))
}

fn load_single_entry(
    root: &Path,
    file: &Path,
    root_entity_id: &str,
    root_entity_type: &str,
) -> Result<Bundle, String> {
    match file.extension().and_then(|e| e.to_str()) {
        Some("nshb") => load_nshb(file),
        Some("nshc") => {
            let bytes = fs::read(file).map_err(|e| format!("read {}: {e}", file.display()))?;
            Ok(unsafe { Bundle::bytecode(bytes) })
        }
        Some("js") => {
            let code =
                fs::read_to_string(file).map_err(|e| format!("read {}: {e}", file.display()))?;
            Ok(Bundle::source(code))
        }
        Some("tsx" | "ts" | "jsx") => {
            compile_tsx_project(root, file, root_entity_id, root_entity_type)
        }
        _ => Err(format!("unsupported entry file: {}", file.display())),
    }
}

fn file_stamp(path: &Path) -> (u64, u64) {
    let Ok(meta) = fs::metadata(path) else {
        return (0, 0);
    };
    let len = meta.len();
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    (mtime, len)
}

fn sources_newer_than(root: &Path, artifact: &Path) -> bool {
    let (art_mtime, _) = file_stamp(artifact);
    if art_mtime == 0 {
        return false;
    }
    let mut files = Vec::new();
    collect_source_files(root, root, &mut files);
    files
        .iter()
        .any(|(p, _)| file_stamp(p).0 > art_mtime)
}

fn collect_source_files(root: &Path, dir: &Path, out: &mut Vec<(PathBuf, String)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
    entries.sort();

    for path in entries {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.')
            || name == "node_modules"
            || name == "dist"
            || name == "build"
            || name == "assets"
            || name == "skill"
        {
            continue;
        }
        if path.is_dir() {
            collect_source_files(root, &path, out);
            continue;
        }
        if name.contains(".test.") || name.ends_with(".d.ts") || name == "bundle.js" {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        if matches!(ext, "tsx" | "ts" | "jsx" | "js")
            && let Ok(rel) = path.strip_prefix(root)
            && let Some(rel_str) = rel.to_str()
        {
            out.push((path.clone(), rel_str.replace('\\', "/")));
        }
    }
}

#[cfg(feature = "tsx")]
fn compile_tsx_project(
    root: &Path,
    entry: &Path,
    root_entity_id: &str,
    root_entity_type: &str,
) -> Result<Bundle, String> {
    let ui_sets: Vec<SetDescription> = vec![crate::base_registry().into()];
    let entry_rel = entry
        .strip_prefix(root)
        .ok()
        .and_then(|p| p.to_str())
        .unwrap_or("App.tsx")
        .replace('\\', "/");
    let entry_in_subdir = entry_rel.contains('/');
    let entry_stem = strip_script_ext(&entry_rel);

    let mut all_files = Vec::new();
    collect_source_files(root, root, &mut all_files);

    let mut chunks = Vec::new();
    let meta_src = format!(
        "globalThis.__EWOK_ROOT_ENTITY = {{ id: {}, type: {} }};\n",
        serde_json::to_string(root_entity_id).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(root_entity_type).unwrap_or_else(|_| "\"app\"".to_string()),
    );
    chunks.push(Chunk::source("__ewok_root_meta", meta_src));

    let entry_code = if entry_in_subdir {
        // Compile all package files (including the nested entry) as package-relative
        // chunks so relative imports (`../service/...`, `../../shared/...`) resolve
        // identically to the real filesystem under QuickJS `normalize_chunk`.
        for (abs, rel) in all_files {
            let code = compile_file_cached(&abs, &rel, &ui_sets)?;
            let stem = strip_script_ext(&rel);
            chunks.push(Chunk::source(stem, code));
        }
        format!("import \"./__ewok_root_meta\";\nimport \"./{entry_stem}\";\n")
    } else {
        let code = compile_file_cached(entry, &entry_rel, &ui_sets)?;
        for (abs, rel) in all_files {
            if abs == entry {
                continue;
            }
            let c = compile_file_cached(&abs, &rel, &ui_sets)?;
            let stem = strip_script_ext(&rel);
            chunks.push(Chunk::source(stem, c));
        }
        format!("import \"./__ewok_root_meta\";\n{code}")
    };

    // Inject system shared modules from `/apps/shared/*.{ts,tsx}` under canonical
    // `../shared/<stem>` chunk ids, which match `../shared/*`, `../../shared/*`,
    // and `../../../shared/*` after QuickJS `normalize_chunk`.
    let shared_dir = root
        .parent()
        .map(|p| p.join("shared"))
        .filter(|p| p.is_dir())
        .or_else(|| {
            let p = PathBuf::from("/apps/shared");
            p.is_dir().then_some(p)
        });
    if let Some(sdir) = shared_dir {
        let mut shared_files = Vec::new();
        collect_source_files(&sdir, &sdir, &mut shared_files);
        for (abs, rel) in shared_files {
            let code = compile_file_cached(&abs, &format!("../shared/{rel}"), &ui_sets)?;
            let stem = strip_script_ext(&rel);
            chunks.push(Chunk::source(format!("../shared/{stem}"), code));
        }
    }

    let mut bundle = Bundle::source(entry_code);
    if !chunks.is_empty() {
        bundle.chunks = Arc::new(chunks);
    }
    Ok(bundle)
}

#[cfg(not(feature = "tsx"))]
fn compile_tsx_project(
    _root: &Path,
    entry: &Path,
    _root_entity_id: &str,
    _root_entity_type: &str,
) -> Result<Bundle, String> {
    Err(format!(
        "cannot compile {} (runtime built without `tsx` feature)",
        entry.display()
    ))
}

/// Validates the static `package.json` entity dependency graph across `apps_root`:
/// 1. Every ID in `dependsOn` (required dependency) must exist in an installed `package.json`.
///    Missing targets are only allowed in `optionalDependsOn`.
/// 2. A `widget` entity must NEVER depend on an `app` entity (`widget -> app` forbidden across
///    both `dependsOn` and `optionalDependsOn`).
/// 3. No cycles (`A -> A` or `A -> B -> ... -> A`) may exist across `dependsOn` + `optionalDependsOn`.
pub fn validate_entity_graph(apps_root: &Path) -> Result<(), String> {
    use std::collections::HashMap;

    let mut types: HashMap<String, String> = HashMap::new();
    let mut required_deps: HashMap<String, Vec<String>> = HashMap::new();
    let mut all_deps: HashMap<String, Vec<String>> = HashMap::new();

    let Ok(rd) = fs::read_dir(apps_root) else {
        return Ok(());
    };
    let mut dirs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    for dir in dirs {
        let Some(pkg) = read_package(&dir) else {
            continue;
        };
        let Some(entities) = pkg.get("entities").and_then(Value::as_array) else {
            continue;
        };
        for ent in entities {
            let Some(id) = ent.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(kind) = ent.get("type").and_then(Value::as_str) else {
                continue;
            };
            types.insert(id.to_string(), kind.to_string());
            let mut req = Vec::new();
            let mut combined = Vec::new();
            if let Some(arr) = ent.get("dependsOn").and_then(Value::as_array) {
                for dep in arr {
                    if let Some(dep_id) = dep.as_str() {
                        req.push(dep_id.to_string());
                        combined.push(dep_id.to_string());
                    }
                }
            }
            if let Some(arr) = ent.get("optionalDependsOn").and_then(Value::as_array) {
                for dep in arr {
                    if let Some(dep_id) = dep.as_str() {
                        combined.push(dep_id.to_string());
                    }
                }
            }
            required_deps.insert(id.to_string(), req);
            all_deps.insert(id.to_string(), combined);
        }
    }

    // Rule 1: every required `dependsOn` target must exist.
    let mut sorted_ids: Vec<String> = required_deps.keys().cloned().collect();
    sorted_ids.sort();
    for from_id in &sorted_ids {
        if let Some(req_list) = required_deps.get(from_id) {
            for to_id in req_list {
                if !types.contains_key(to_id) {
                    return Err(format!(
                        "missing required dependency: '{from_id}' depends on '{to_id}' which is not installed (move to \"optionalDependsOn\" if optional)"
                    ));
                }
            }
        }
    }

    // Rule 2: widget cannot depend on / embed app (both required & optional).
    for from_id in &sorted_ids {
        if types.get(from_id).map(String::as_str) == Some("widget")
            && let Some(dep_list) = all_deps.get(from_id)
        {
            for to_id in dep_list {
                if types.get(to_id).map(String::as_str) == Some("app") {
                    return Err(format!(
                        "invalid entity nesting: widget '{from_id}' cannot reference app '{to_id}'"
                    ));
                }
            }
        }
    }

    // Rule 3: 3-color DFS cycle detection (0 = unvisited, 1 = visiting, 2 = done).
    fn dfs(
        node: &str,
        deps: &HashMap<String, Vec<String>>,
        state: &mut HashMap<String, u8>,
        path: &mut Vec<String>,
    ) -> Result<(), String> {
        state.insert(node.to_string(), 1);
        path.push(node.to_string());
        if let Some(neighbors) = deps.get(node) {
            for next in neighbors {
                match state.get(next).copied().unwrap_or(0) {
                    1 => {
                        let start = path.iter().position(|p| p == next).unwrap_or(0);
                        let mut cycle: Vec<String> = path[start..].to_vec();
                        cycle.push(next.clone());
                        return Err(format!(
                            "circular entity reference detected: {}",
                            cycle.join(" -> ")
                        ));
                    }
                    0 => {
                        if deps.contains_key(next) {
                            dfs(next, deps, state, path)?;
                        }
                    }
                    _ => {}
                }
            }
        }
        path.pop();
        state.insert(node.to_string(), 2);
        Ok(())
    }

    let mut state: HashMap<String, u8> = HashMap::new();
    let mut path: Vec<String> = Vec::new();
    for id in sorted_ids {
        if state.get(&id).copied().unwrap_or(0) == 0 {
            dfs(&id, &all_deps, &mut state, &mut path)?;
        }
    }
    Ok(())
}

/// On-demand chunk loader for:
/// - UI embedding (`<Widget>` / `<Application>`): `chunk_id = "ext/<entity_id>.js"` (`widget` or `app`)
/// - Headless service loading (`tryLoadService` / `requireService`): `chunk_id = "ext/svc.<entity_id>.js"` (`service`)
///
/// Enforces structured error codes (`[not_found]`, `[policy_denied]`, `[cycle]`, `[type_mismatch]`)
/// so JS callers can distinguish missing optional dependencies from security/cycle violations.
#[cfg(feature = "tsx")]
pub fn load_embedded_entity_chunks(
    apps_root: &Path,
    host_id: &str,
    host_type: &str,
    chunk_id: &str,
    reuse_host_shared: bool,
) -> Result<Vec<Chunk>, String> {
    let Some(raw_id) = nsh_core::js::extension_of_chunk(chunk_id) else {
        return Err(format!("[load_error] unsupported dynamic chunk '{chunk_id}'"));
    };
    let (service_channel, entity_id) = match raw_id.strip_prefix("svc.") {
        Some(sid) if !sid.is_empty() => (true, sid),
        _ => (false, raw_id),
    };
    if entity_id == host_id {
        return Err(format!(
            "[cycle] circular embed forbidden: '{host_id}' cannot reference itself"
        ));
    }

    let rd = fs::read_dir(apps_root)
        .map_err(|e| format!("[load_error] read apps root {}: {e}", apps_root.display()))?;
    let mut dirs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();

    let mut found: Option<(String, PathBuf, String, String)> = None;
    for dir in dirs {
        let Some(pkg_name) = dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if pkg_name == "shared" || pkg_name.starts_with('.') {
            continue;
        }
        let Some(pkg) = read_package(&dir) else {
            continue;
        };
        let Some(entities) = pkg.get("entities").and_then(Value::as_array) else {
            continue;
        };
        for ent in entities {
            if ent.get("id").and_then(Value::as_str) == Some(entity_id) {
                let target_type = ent
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let entry_rel = ent
                    .get("entry")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                found = Some((pkg_name.to_string(), dir.clone(), target_type, entry_rel));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }

    let Some((pkg_name, pkg_dir, target_type, entry_rel)) = found else {
        return Err(format!(
            "[not_found] entity '{entity_id}' is not installed"
        ));
    };

    if service_channel {
        if target_type != "service" {
            return Err(format!(
                "[type_mismatch] entity '{entity_id}' has type '{target_type}', expected 'service'"
            ));
        }
    } else {
        if target_type != "widget" && target_type != "app" {
            return Err(format!(
                "[type_mismatch] entity '{entity_id}' has type '{target_type}' and cannot be embedded as UI"
            ));
        }
        if host_type == "widget" && target_type == "app" {
            return Err(format!(
                "[policy_denied] nesting policy violation: widget '{host_id}' cannot embed app '{entity_id}'"
            ));
        }
    }
    if entry_rel.is_empty() || !pkg_dir.join(&entry_rel).is_file() {
        return Err(format!(
            "[load_error] entity '{entity_id}' entry '{entry_rel}' does not exist in {}",
            pkg_dir.display()
        ));
    }

    let ui_sets: Vec<SetDescription> = vec![crate::base_registry().into()];
    let mut chunks = Vec::new();

    // Bridge `/apps/shared/*` under `__pkg/shared/<stem>` so `../../shared/*` (from
    // depth 1) and `../../../shared/*` (from depth 2) inside `__pkg/<pkg>/...` resolve
    // to the exact same canonical shared modules.
    let shared_dir = apps_root.join("shared");
    if shared_dir.is_dir() {
        let mut shared_files = Vec::new();
        collect_source_files(&shared_dir, &shared_dir, &mut shared_files);
        for (abs, rel) in shared_files {
            let stem = strip_script_ext(&rel);
            let id = format!("__pkg/shared/{stem}");
            let code = if reuse_host_shared {
                format!("export * from \"../../../shared/{stem}\";\n")
            } else {
                compile_file_cached(&abs, &format!("../shared/{rel}"), &ui_sets)?
            };
            chunks.push(Chunk::source(id, code));
        }
    }

    // Compile all source files of the target package under isolated `__pkg/<pkg>/<stem>`.
    let mut pkg_files = Vec::new();
    collect_source_files(&pkg_dir, &pkg_dir, &mut pkg_files);
    for (abs, rel) in pkg_files {
        let code = compile_file_cached(&abs, &format!("__pkg/{pkg_name}/{rel}"), &ui_sets)?;
        let stem = strip_script_ext(&rel);
        chunks.push(Chunk::source(format!("__pkg/{pkg_name}/{stem}"), code));
    }

    let entry_stem = strip_script_ext(&entry_rel.replace('\\', "/"));
    let shim = format!(
        "import * as __mod from \"../__pkg/{pkg_name}/{entry_stem}\";\n\
         export const __ewokEntity = {{ id: {}, type: {}, pkg: {}, chunkPrefix: {} }};\n\
         export default __mod;\n",
        serde_json::to_string(entity_id).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(&target_type).unwrap_or_else(|_| "\"widget\"".to_string()),
        serde_json::to_string(&pkg_name).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(&format!("__pkg/{pkg_name}/")).unwrap_or_else(|_| "\"\"".to_string()),
    );
    chunks.push(Chunk::source(chunk_id.to_string(), shim));
    Ok(chunks)
}

#[cfg(not(feature = "tsx"))]
pub fn load_embedded_entity_chunks(
    _apps_root: &Path,
    _host_id: &str,
    _host_type: &str,
    chunk_id: &str,
    _reuse_host_shared: bool,
) -> Result<Vec<Chunk>, String> {
    Err(format!(
        "cannot load embedded chunk '{chunk_id}' (runtime built without `tsx` feature)"
    ))
}

#[cfg(feature = "tsx")]
fn compile_file_cached(
    abs_path: &Path,
    rel_name: &str,
    ui_sets: &[SetDescription],
) -> Result<String, String> {
    let (mtime, size) = file_stamp(abs_path);
    let cache_path = cache_file_for(abs_path, mtime, size);
    if let Ok(cached) = fs::read_to_string(&cache_path) {
        return Ok(cached);
    }

    let source =
        fs::read_to_string(abs_path).map_err(|e| format!("read {}: {e}", abs_path.display()))?;
    let compiled = nsh_bundler::compile_module(rel_name, &source, ui_sets)
        .map_err(|e| format!("compile {rel_name}: {e}"))?;

    if let Some(parent) = cache_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let _ = fs::write(&cache_path, &compiled);
    klog_line(&format!("nsh: compiled {rel_name} ({} B)", compiled.len()));
    Ok(compiled)
}

#[cfg(feature = "tsx")]
fn cache_file_for(abs_path: &Path, mtime: u64, size: u64) -> PathBuf {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in abs_path.to_string_lossy().as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    PathBuf::from(format!("/tmp/nsh-cache/{hash:016x}_{mtime}_{size}.js"))
}

fn strip_script_ext(rel: &str) -> String {
    for ext in [".tsx", ".ts", ".jsx", ".js"] {
        if let Some(stem) = rel.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    rel.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_packages_entities_and_native_x_apps() {
        let tmp = std::env::temp_dir().join(format!("nsh_discover_pkg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("finder/app")).unwrap();
        fs::write(
            tmp.join("finder/package.json"),
            r#"{
              "name": "@ewok/finder",
              "version": "1.0.0",
              "entities": [
                {"id":"os.service.Finder","type":"service","name":"Finder Service","entry":"service/finderService.ts"},
                {"id":"os.widget.FinderBrowser","type":"widget","name":"Finder Browser","entry":"widgets/browser/FinderBrowserWidget.tsx"},
                {"id":"os.app.Finder","type":"app","shortId":"finder","name":"Finder","role":"app","entry":"app/App.tsx","dockOrder":10,"pinned":true},
                {"id":"os.skill.Finder","type":"skill","name":"finder","entry":"skill/SKILL.md"}
              ]
            }"#,
        )
        .unwrap();

        fs::create_dir_all(tmp.join("weather/widget")).unwrap();
        fs::write(
            tmp.join("weather/package.json"),
            r#"{
              "name": "@ewok/weather",
              "version": "1.0.0",
              "entities": [
                {"id":"os.widget.Weather","type":"widget","standalone":true,"shortId":"weather","name":"Weather","entry":"widget/WeatherWidget.tsx","dockOrder":70}
              ]
            }"#,
        )
        .unwrap();

        // Pure skill package must appear in entities.list, NOT in apps.list.
        fs::create_dir_all(tmp.join("ops-skill")).unwrap();
        fs::write(
            tmp.join("ops-skill/package.json"),
            r#"{
              "name": "@ewok/ops-skill",
              "version": "1.0.0",
              "entities": [
                {"id":"os.skill.Ops","type":"skill","name":"ops","entry":"SKILL.md"}
              ]
            }"#,
        )
        .unwrap();

        fs::create_dir_all(tmp.join("xterm/res")).unwrap();
        fs::write(tmp.join("xterm/xterm"), b"ELF").unwrap();
        fs::write(tmp.join("xterm/res/icon.png"), b"PNG").unwrap();

        // Directory without package.json or matching binary should be ignored.
        fs::create_dir_all(tmp.join("empty_dir")).unwrap();

        let apps = discover_apps_in_root(&tmp, None, Some("app"), Some("desktop"));
        let entities = discover_entities_in_root(&tmp, None, None);

        let _ = fs::remove_dir_all(&tmp);

        assert_eq!(apps.len(), 3);
        assert_eq!(apps[0]["id"], "os.app.Finder");
        assert_eq!(apps[0]["shortId"], "finder");
        assert_eq!(apps[0]["native"], false);

        assert_eq!(apps[1]["id"], "os.widget.Weather");
        assert_eq!(apps[1]["entityType"], "widget");

        assert_eq!(apps[2]["shortId"], "xterm");
        assert_eq!(apps[2]["native"], true);
        assert_eq!(apps[2]["xapp"], true);

        // 4 from finder + 1 from weather + 1 from ops-skill = 6 total entities
        assert_eq!(entities.len(), 6);
        assert!(entities.iter().any(|e| e["id"] == "os.service.Finder" && e["type"] == "service"));
        assert!(entities.iter().any(|e| e["id"] == "os.skill.Ops" && e["type"] == "skill"));
    }

    #[test]
    fn entity_graph_rejects_widget_to_app_and_cycles() {
        let tmp = std::env::temp_dir().join(format!("nsh_entity_graph_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("a")).unwrap();
        fs::create_dir_all(tmp.join("b")).unwrap();

        // Valid: app -> widget, widget -> widget
        fs::write(
            tmp.join("a/package.json"),
            r#"{"name":"@ewok/a","version":"0.1.0","entities":[
                {"id":"os.app.A","type":"app","entry":"App.tsx","dependsOn":["os.widget.A"]},
                {"id":"os.widget.A","type":"widget","entry":"W.tsx","dependsOn":["os.widget.B"]}
            ]}"#,
        )
        .unwrap();
        fs::write(
            tmp.join("b/package.json"),
            r#"{"name":"@ewok/b","version":"0.1.0","entities":[
                {"id":"os.widget.B","type":"widget","entry":"W.tsx"}
            ]}"#,
        )
        .unwrap();
        assert!(validate_entity_graph(&tmp).is_ok());

        // Forbidden: widget -> app
        fs::write(
            tmp.join("b/package.json"),
            r#"{"name":"@ewok/b","version":"0.1.0","entities":[
                {"id":"os.widget.B","type":"widget","entry":"W.tsx","dependsOn":["os.app.A"]}
            ]}"#,
        )
        .unwrap();
        let err = validate_entity_graph(&tmp).unwrap_err();
        assert!(err.contains("cannot reference app"), "unexpected err: {err}");

        // Forbidden: cycle widget.A -> widget.B -> widget.A
        fs::write(
            tmp.join("b/package.json"),
            r#"{"name":"@ewok/b","version":"0.1.0","entities":[
                {"id":"os.widget.B","type":"widget","entry":"W.tsx","dependsOn":["os.widget.A"]}
            ]}"#,
        )
        .unwrap();
        let err = validate_entity_graph(&tmp).unwrap_err();
        assert!(err.contains("circular entity reference"), "unexpected err: {err}");

        // Forbidden: missing required dependency
        fs::write(
            tmp.join("b/package.json"),
            r#"{"name":"@ewok/b","version":"0.1.0","entities":[
                {"id":"os.widget.B","type":"widget","entry":"W.tsx","dependsOn":["os.service.NonExistent"]}
            ]}"#,
        )
        .unwrap();
        let err = validate_entity_graph(&tmp).unwrap_err();
        assert!(err.contains("missing required dependency"), "unexpected err: {err}");

        // Allowed: missing optional dependency
        fs::write(
            tmp.join("b/package.json"),
            r#"{"name":"@ewok/b","version":"0.1.0","entities":[
                {"id":"os.widget.B","type":"widget","entry":"W.tsx","optionalDependsOn":["os.service.NonExistent"]}
            ]}"#,
        )
        .unwrap();
        assert!(validate_entity_graph(&tmp).is_ok());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[cfg(feature = "tsx")]
    #[test]
    fn embedded_entity_loader_enforces_nesting_and_self_cycle() {
        let apps_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps");
        assert!(validate_entity_graph(&apps_root).is_ok());

        // Allowed: app embeds widget
        let chunks = load_embedded_entity_chunks(
            &apps_root,
            "os.app.Hello",
            "app",
            "ext/os.widget.Weather.js",
            true,
        )
        .expect("app embedding widget must succeed");
        assert_eq!(chunks.last().unwrap().id, "ext/os.widget.Weather.js");
        assert!(chunks.iter().any(|c| c.id == "__pkg/weather/widget/WeatherWidget"));
        assert!(chunks.iter().any(|c| c.id == "__pkg/weather/service/weatherService"));

        // Allowed: widget embeds widget (same-level)
        assert!(load_embedded_entity_chunks(
            &apps_root,
            "os.widget.Other",
            "widget",
            "ext/os.widget.Weather.js",
            true,
        )
        .is_ok());

        // Allowed: app embeds app (same-level)
        assert!(load_embedded_entity_chunks(
            &apps_root,
            "os.app.Settings",
            "app",
            "ext/os.app.Hello.js",
            true,
        )
        .is_ok());

        // Allowed: cross-package headless service via `ext/svc.<id>.js`
        let svc_chunks = load_embedded_entity_chunks(
            &apps_root,
            "os.app.Hello",
            "app",
            "ext/svc.os.service.Weather.js",
            true,
        )
        .expect("service channel must load service entity");
        assert_eq!(svc_chunks.last().unwrap().id, "ext/svc.os.service.Weather.js");

        // Missing entity returns structured [not_found]
        let err = load_embedded_entity_chunks(
            &apps_root,
            "os.app.Hello",
            "app",
            "ext/os.widget.DoesNotExist.js",
            true,
        )
        .err()
        .expect("missing entity must return [not_found]");
        assert!(err.starts_with("[not_found]"), "unexpected err: {err}");

        // Forbidden: widget embeds app
        let err = load_embedded_entity_chunks(
            &apps_root,
            "os.widget.Weather",
            "widget",
            "ext/os.app.Hello.js",
            true,
        )
        .err()
        .expect("widget embedding app must be rejected");
        assert!(err.starts_with("[policy_denied]"), "unexpected err: {err}");

        // Forbidden: self-cycle
        let err = load_embedded_entity_chunks(
            &apps_root,
            "os.widget.Weather",
            "widget",
            "ext/os.widget.Weather.js",
            true,
        )
        .err()
        .expect("self-embed must be rejected");
        assert!(err.starts_with("[cycle]"), "unexpected err: {err}");

        // Forbidden: non-UI service entity on UI channel
        let err = load_embedded_entity_chunks(
            &apps_root,
            "os.app.Hello",
            "app",
            "ext/os.service.Weather.js",
            true,
        )
        .err()
        .expect("service cannot be embedded as UI");
        assert!(err.starts_with("[type_mismatch]"), "unexpected err: {err}");
    }
}
