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

/// If `dir` contains a `package.json` declaring a native (`appType: "rust"` / `"c"`
/// or `"native": true`) application — in either `entities[]` or legacy `ewokos{}`
/// format — returns the resolved executable or `.so` plugin path.
/// Returns `None` for NSH (TSX/JS) packages or non-package directories.
pub fn resolve_native_package_entry(dir: &Path) -> Option<String> {
    if !dir.is_dir() {
        return None;
    }
    let text = fs::read_to_string(dir.join("package.json")).ok()?;
    let pkg: Value = serde_json::from_str(&text).ok()?;
    let meta = primary_launch_entity(&pkg)
        .or_else(|| pkg.get("entities").and_then(Value::as_array).and_then(|a| a.first()))
        .or_else(|| pkg.get("ewokos"))
        .unwrap_or(&pkg);
    let raw_app_type = meta
        .get("appType")
        .or_else(|| pkg.get("appType"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_native = matches!(raw_app_type, "rust" | "c")
        || meta.get("native").and_then(Value::as_bool).unwrap_or(false)
        || pkg.get("native").and_then(Value::as_bool).unwrap_or(false);
    if !is_native {
        return None;
    }
    let fallback_name = dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("app");
    let entry = meta
        .get("binary")
        .or_else(|| meta.get("entry"))
        .or_else(|| pkg.get("binary"))
        .or_else(|| pkg.get("entry"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_name);
    if entry.starts_with('/') {
        Some(entry.to_string())
    } else {
        let base = dir.to_string_lossy();
        let trimmed = base.trim_end_matches('/');
        Some(format!("{trimmed}/{entry}"))
    }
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

fn is_skip_nested_dir(name: &str) -> bool {
    name.is_empty()
        || name.starts_with('.')
        || matches!(
            name,
            "node_modules" | "assets" | "references" | "scripts" | "res"
        )
}

/// Collects all fractal package directories under `apps_root`:
/// - Level 1: `<apps_root>/<slug>/package.json` (standalone app, widget, service, or skill)
/// - Level 2: `<apps_root>/<cluster>/<sub_slug>/package.json` (nested entity inside a cluster)
///
/// Returns `(rel_slug, dir_path)` sorted deterministically by `rel_slug`.
pub fn collect_package_dirs(apps_root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(rd) = fs::read_dir(apps_root) else {
        return Vec::new();
    };
    let mut top_dirs: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    top_dirs.sort();

    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for dir in top_dirs {
        let Some(top_name) = dir.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if top_name.is_empty() || top_name == "shared" || top_name.starts_with('.') {
            continue;
        }
        if dir.join("package.json").is_file() {
            out.push((top_name.to_string(), dir.clone()));
        }
        if let Ok(sub_rd) = fs::read_dir(&dir) {
            let mut sub_dirs: Vec<PathBuf> = sub_rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            sub_dirs.sort();
            for sub in sub_dirs {
                let Some(sub_name) = sub.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if is_skip_nested_dir(sub_name) {
                    continue;
                }
                if sub.join("package.json").is_file() {
                    out.push((format!("{top_name}/{sub_name}"), sub));
                }
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Scans `/apps/*/package.json` and `/apps/*/*/package.json` and returns the flat
/// entity registry across all four EwokOS entity classes (`app`, `widget`, `service`, `skill`).
pub fn discover_entities_registry(
    filter_type: Option<&str>,
    filter_package: Option<&str>,
) -> Vec<Value> {
    discover_entities_in_root(Path::new("/apps"), filter_type, filter_package)
}

/// Scans an explicit `apps_root` for fractal `package.json` manifests (both top-level
/// standalone entities and nested entities inside app/widget clusters) and emits every
/// declared `app` / `widget` / `service` / `skill` entity in flat registry order.
pub fn discover_entities_in_root(
    apps_root: &Path,
    filter_type: Option<&str>,
    filter_package: Option<&str>,
) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let prefix = apps_root.to_string_lossy();
    let prefix = prefix.trim_end_matches('/');

    for (rel_slug, p) in collect_package_dirs(apps_root) {
        let Some(pkg) = read_package(&p) else {
            continue;
        };
        let pkg_name = pkg
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&rel_slug)
            .to_string();
        if let Some(want_pkg) = filter_package
            && pkg_name != want_pkg
            && rel_slug != want_pkg
        {
            continue;
        }
        let pkg_ver = pkg
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.0.0")
            .to_string();
        let pkg_dir = format!("{prefix}/{rel_slug}");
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
                    "appType",
                    "native",
                    "icon",
                    "accent",
                    "category",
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
                if !obj.contains_key("appType")
                    && let Some(v) = pkg.get("appType")
                {
                    obj.insert("appType".to_string(), v.clone());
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
            if !p.join("package.json").is_file() {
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
                let inferred_app_type = if short_id.starts_with("rust-") { "rust" } else { "c" };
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
                    "appType": inferred_app_type,
                    "native": true,
                    "xapp": true,
                });
                if let Some(uri) = icon_file
                    && let Some(obj) = entry.as_object_mut()
                {
                    obj.insert("iconFile".to_string(), Value::String(uri));
                }
                entries.push(entry);
            }
        }
    }

    // Fractal package scan: discover every launchable `app` or `standalone: true` `widget`
    // at both top-level `/apps/<slug>/package.json` and nested `/apps/<cluster>/<sub_slug>/package.json`.
    for (rel_slug, p) in collect_package_dirs(apps_root) {
        let Some(pkg) = read_package(&p) else {
            continue;
        };
        let Some(m) = primary_launch_entity(&pkg) else {
            continue;
        };
        let fallback_slug = rel_slug.rsplit('/').next().unwrap_or(&rel_slug);
        let entity_type = m.get("type").and_then(Value::as_str).unwrap_or("app");
        let id = m
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or(fallback_slug)
            .to_string();
        let short_id = m
            .get("shortId")
            .and_then(Value::as_str)
            .unwrap_or(fallback_slug)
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
            .unwrap_or(&rel_slug);
        let pkg_version = pkg
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("0.0.0");
        let raw_app_type = m
            .get("appType")
            .or_else(|| pkg.get("appType"))
            .and_then(Value::as_str)
            .unwrap_or("nsh");
        let app_type = match raw_app_type {
            "rust" => "rust",
            "c" => "c",
            _ => "nsh",
        };
        let is_native_app = app_type == "rust" || app_type == "c"
            || m.get("native").and_then(Value::as_bool).unwrap_or(false);
        let path = if is_native_app {
            let entry = m
                .get("binary")
                .or_else(|| m.get("entry"))
                .and_then(Value::as_str)
                .unwrap_or(fallback_slug);
            if entry.starts_with('/') {
                entry.to_string()
            } else {
                format!("{apps_root_prefix}/{rel_slug}/{entry}")
            }
        } else {
            format!("{apps_root_prefix}/{rel_slug}")
        };
        let mut entry_val = json!({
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
            "appType": app_type,
            "native": is_native_app,
        });
        if is_native_app
            && let Some(uri) = discover_icon_file(&p.join("res").join("icon.png"), fallback_slug)
            && let Some(obj) = entry_val.as_object_mut()
        {
            obj.insert("iconFile".to_string(), Value::String(uri));
        }
        entries.push(entry_val);
    }

    // Optional native binary app entries (rust / c) in /etc/desk/apps.json.
    if let Some(json_path) = apps_json_path
        && let Ok(text) = fs::read_to_string(json_path)
        && let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&text)
    {
        for mut item in arr {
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
            if let Some(obj) = item.as_object_mut()
                && !obj.contains_key("appType")
            {
                let is_native = obj.get("native").and_then(Value::as_bool).unwrap_or(false);
                obj.insert(
                    "appType".to_string(),
                    Value::String(if is_native { "c" } else { "nsh" }.to_string()),
                );
            }
            let item_id = item.get("id").and_then(Value::as_str).unwrap_or("");
            let item_short = item.get("shortId").and_then(Value::as_str).unwrap_or("");
            let item_path = item.get("path").and_then(Value::as_str).unwrap_or("");
            if let Some(pos) = entries.iter().position(|existing| {
                let eid = existing.get("id").and_then(Value::as_str).unwrap_or("");
                let eshort = existing
                    .get("shortId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let epath = existing.get("path").and_then(Value::as_str).unwrap_or("");
                (!item_id.is_empty() && eid.eq_ignore_ascii_case(item_id))
                    || (!item_short.is_empty() && eshort.eq_ignore_ascii_case(item_short))
                    || (!item_path.is_empty() && epath == item_path)
            }) {
                // Explicit `/etc/desk/apps.json` metadata overrides heuristic X-app scans
                // (e.g. standalone native Rust binaries without a `package.json`), while
                // `package.json` remains authoritative when both exist.
                if entries[pos].get("xapp").and_then(Value::as_bool) == Some(true) {
                    entries[pos] = item;
                }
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

    let root_bindings = resolve_entity_bindings_json(&root_dir, entity, true)?;

    let mut bundle = load_bundle(
        &root_dir,
        explicit_file.as_deref(),
        entry_rel,
        &entity_id,
        &entity_type,
        root_bindings.as_deref(),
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
    root_bindings: Option<&[Value]>,
) -> Result<Bundle, String> {
    if let Some(file) = explicit_file {
        return load_single_entry(root, file, root_entity_id, root_entity_type, root_bindings);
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
        return compile_tsx_project(root, &entry, root_entity_id, root_entity_type, root_bindings);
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
    root_bindings: Option<&[Value]>,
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
            compile_tsx_project(root, file, root_entity_id, root_entity_type, root_bindings)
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
    if let Ok(rd) = fs::read_dir(root) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension().and_then(|e| e.to_str()) == Some("json")
                && file_stamp(&p).0 > art_mtime
            {
                return true;
            }
        }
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

fn normalize_chunk_id(base: &str, name: &str) -> String {
    if !name.starts_with('.') {
        return name.to_owned();
    }
    let mut directory = base.rsplit_once('/').map_or("", |(dir, _)| dir);
    let mut rest = name;
    loop {
        if let Some(next) = rest.strip_prefix("./") {
            rest = next;
        } else if let Some(next) = rest.strip_prefix("../") {
            let last = directory.rsplit('/').next().unwrap_or("");
            if directory.is_empty() || matches!(last, "." | "..") {
                break;
            }
            directory = directory.rsplit_once('/').map_or("", |(dir, _)| dir);
            rest = next;
        } else {
            break;
        }
    }
    if directory.is_empty() {
        rest.to_owned()
    } else {
        format!("{directory}/{rest}")
    }
}

fn normalize_fs_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn resolve_relative_script(from_file: &Path, spec: &str) -> Option<PathBuf> {
    let dir = from_file.parent()?;
    let raw = normalize_fs_path(&dir.join(spec));
    if raw.is_file() {
        return Some(raw);
    }
    for ext in ["tsx", "ts", "jsx", "js"] {
        let mut os = raw.as_os_str().to_os_string();
        os.push(".");
        os.push(ext);
        let cand = PathBuf::from(os);
        if cand.is_file() {
            return Some(cand);
        }
    }
    for idx in ["index.tsx", "index.ts", "index.jsx", "index.js"] {
        let cand = raw.join(idx);
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

/// Extracts static ES relative module specifiers (`from "./..."`, `from "../..."`,
/// `import "./..."`, `import "../..."`) from already-compiled JS module text.
fn extract_relative_imports(js: &str) -> Vec<String> {
    let bytes = js.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        // Skip line comments
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Skip block comments
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        // Match keyword `from` or `import` at identifier boundary
        let kw_len = if bytes[i..].starts_with(b"from") {
            4
        } else if bytes[i..].starts_with(b"import") {
            6
        } else {
            0
        };
        if kw_len > 0 {
            let prev_ok = i == 0
                || !(bytes[i - 1].is_ascii_alphanumeric() || bytes[i - 1] == b'_' || bytes[i - 1] == b'$');
            let next_pos = i + kw_len;
            let next_ok = next_pos < bytes.len()
                && !(bytes[next_pos].is_ascii_alphanumeric() || bytes[next_pos] == b'_' || bytes[next_pos] == b'$');
            if prev_ok && next_ok {
                let mut j = next_pos;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && (bytes[j] == b'"' || bytes[j] == b'\'') {
                    let q = bytes[j];
                    j += 1;
                    let start = j;
                    while j < bytes.len() && bytes[j] != q && bytes[j] != b'\n' {
                        if bytes[j] == b'\\' && j + 1 < bytes.len() {
                            j += 2;
                        } else {
                            j += 1;
                        }
                    }
                    if j < bytes.len() && bytes[j] == q {
                        if let Ok(spec) = std::str::from_utf8(&bytes[start..j])
                            && (spec.starts_with("./") || spec.starts_with("../"))
                        {
                            out.push(spec.to_string());
                        }
                        i = j + 1;
                        continue;
                    }
                }
            }
        }
        i += 1;
    }
    out
}

/// Resolves `(apps_root, shared_dir, pkg_depth)` for any fractal package directory:
/// - Level 1 (`/apps/<pkg>`): `pkg_depth = 1`, canonical shared prefix `../shared`
/// - Level 2 (`/apps/<cluster>/<sub_pkg>`): `pkg_depth = 2`, canonical shared prefix `../../shared`
fn resolve_fractal_root(pkg_root: &Path) -> (Option<PathBuf>, Option<PathBuf>, usize) {
    let norm = normalize_fs_path(pkg_root);
    if let Some(p1) = norm.parent() {
        let s1 = p1.join("shared");
        if s1.is_dir() {
            return (Some(p1.to_path_buf()), Some(s1), 1);
        }
        if let Some(p2) = p1.parent() {
            let s2 = p2.join("shared");
            if s2.is_dir() {
                return (Some(p2.to_path_buf()), Some(s2), 2);
            }
            if p2 == Path::new("/apps") {
                return (Some(p2.to_path_buf()), None, 2);
            }
        }
        if p1 == Path::new("/apps") {
            return (Some(p1.to_path_buf()), None, 1);
        }
        return (Some(p1.to_path_buf()), None, 1);
    }
    let fallback = PathBuf::from("/apps/shared");
    (
        Some(PathBuf::from("/apps")),
        fallback.is_dir().then_some(fallback),
        1,
    )
}

/// BFS transitive collector for external relative imports (e.g. a cluster app importing
/// a top-level `../foo-service/FooService`, or a nested standalone widget importing a
/// sibling `../foo-service/FooService` or top-level `../../bar-service/BarService`).
#[cfg(feature = "tsx")]
fn collect_external_relative_chunks(
    apps_root: &Path,
    shared_dir: Option<&Path>,
    initial_queue: Vec<(PathBuf, String, String)>,
    seen_ids: &mut std::collections::HashSet<String>,
    ui_sets: &[SetDescription],
    out_chunks: &mut Vec<Chunk>,
) -> Result<(), String> {
    use std::collections::VecDeque;

    let norm_apps_root = normalize_fs_path(apps_root);
    let norm_shared = shared_dir.map(normalize_fs_path);
    let mut queue: VecDeque<(PathBuf, String, String)> = initial_queue.into_iter().collect();

    while let Some((cur_abs, cur_chunk_id, cur_code)) = queue.pop_front() {
        for spec in extract_relative_imports(&cur_code) {
            let target_chunk = normalize_chunk_id(&cur_chunk_id, &spec);
            let target_stem = strip_script_ext(&target_chunk);
            if seen_ids.contains(&target_stem) {
                continue;
            }
            let Some(target_abs) = resolve_relative_script(&cur_abs, &spec) else {
                continue;
            };
            let norm_target = normalize_fs_path(&target_abs);
            if !norm_target.starts_with(&norm_apps_root) {
                continue;
            }
            if let Some(ref sdir) = norm_shared
                && norm_target.starts_with(sdir)
            {
                continue;
            }
            let ext = norm_target
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("ts");
            let compile_name = format!("{target_stem}.{ext}");
            let compiled = compile_file_cached(&norm_target, &compile_name, ui_sets)?;
            seen_ids.insert(target_stem.clone());
            out_chunks.push(Chunk::source(target_stem.clone(), compiled.clone()));
            queue.push_back((norm_target, target_stem, compiled));
        }
    }
    Ok(())
}

fn is_safe_relative_package_path(rel: &str) -> bool {
    let trimmed = rel.trim();
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains('\\') {
        return false;
    }
    for comp in Path::new(trimmed).components() {
        match comp {
            std::path::Component::ParentDir
            | std::path::Component::RootDir
            | std::path::Component::Prefix(_) => return false,
            _ => {}
        }
    }
    true
}

/// Parses `"<target>.state"` or `"<target>.state.<path>"` into `(target, path_segments)`.
pub fn parse_binding_state_endpoint(raw: &str) -> Option<(String, Vec<String>)> {
    let s = raw.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let idx = if let Some(pos) = s.find(".state.") {
        pos
    } else if s.ends_with(".state") {
        s.len() - ".state".len()
    } else {
        return None;
    };
    let target = &s[..idx];
    if target.is_empty() || target.split('.').any(str::is_empty) {
        return None;
    }
    let rest = &s[idx + ".state".len()..];
    if rest.is_empty() {
        return Some((target.to_string(), Vec::new()));
    }
    let path_str = rest.strip_prefix('.')?;
    if path_str.is_empty() {
        return None;
    }
    let path: Vec<String> = path_str.split('.').map(ToString::to_string).collect();
    if path.iter().any(String::is_empty) {
        return None;
    }
    Some((target.to_string(), path))
}

/// Parses `"<target>.control.<action>"` into `(target, action)`.
pub fn parse_binding_control_endpoint(raw: &str) -> Option<(String, String)> {
    let s = raw.trim();
    if s.is_empty() || s.chars().any(char::is_whitespace) {
        return None;
    }
    let idx = s.find(".control.")?;
    let target = &s[..idx];
    let action = &s[idx + ".control.".len()..];
    if target.is_empty()
        || target.split('.').any(str::is_empty)
        || action.is_empty()
        || action.contains('.')
    {
        return None;
    }
    Some((target.to_string(), action.to_string()))
}

fn validate_binding_rules_value(
    path: &Path,
    raw: Value,
) -> Result<(Option<String>, Vec<Value>), String> {
    let (owner, rules_arr) = match raw {
        Value::Array(arr) => (None, arr),
        Value::Object(mut obj) => {
            if let Some(v) = obj.get("version")
                && !v.is_number()
            {
                return Err(format!(
                    "{}: \"version\" must be a number",
                    path.display()
                ));
            }
            let owner = match obj.get("owner") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
                _ => {
                    return Err(format!(
                        "{}: \"owner\" must be a non-empty string",
                        path.display()
                    ));
                }
            };
            let Some(Value::Array(arr)) = obj.remove("bindings") else {
                return Err(format!(
                    "{}: expected top-level array or object with \"bindings\": [...]",
                    path.display()
                ));
            };
            (owner, arr)
        }
        _ => {
            return Err(format!(
                "{}: expected top-level JSON array or object with \"bindings\": [...]",
                path.display()
            ));
        }
    };

    let mut seen_ids = std::collections::HashSet::new();
    for (idx, rule) in rules_arr.iter().enumerate() {
        let Some(obj) = rule.as_object() else {
            return Err(format!(
                "{}: binding[{idx}] must be a JSON object",
                path.display()
            ));
        };
        if let Some(id_val) = obj.get("id") {
            let Some(id_str) = id_val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                return Err(format!(
                    "{}: binding[{idx}].id must be a non-empty string",
                    path.display()
                ));
            };
            if !seen_ids.insert(id_str.to_string()) {
                return Err(format!(
                    "{}: duplicate binding id '{id_str}'",
                    path.display()
                ));
            }
        }
        let Some(from_str) = obj.get("from").and_then(Value::as_str) else {
            return Err(format!(
                "{}: binding[{idx}] missing string \"from\"",
                path.display()
            ));
        };
        if parse_binding_state_endpoint(from_str).is_none() {
            return Err(format!(
                "{}: binding[{idx}].from '{}' is invalid (expected \"<target>.state\" or \"<target>.state.<path>\")",
                path.display(),
                from_str
            ));
        }
        let Some(to_str) = obj.get("to").and_then(Value::as_str) else {
            return Err(format!(
                "{}: binding[{idx}] missing string \"to\"",
                path.display()
            ));
        };
        if parse_binding_control_endpoint(to_str).is_none() {
            return Err(format!(
                "{}: binding[{idx}].to '{}' is invalid (expected \"<target>.control.<action>\")",
                path.display(),
                to_str
            ));
        }
        for bool_field in ["enabled", "syncInitial", "skipUndefined", "fanOut"] {
            if let Some(v) = obj.get(bool_field)
                && !v.is_boolean()
            {
                return Err(format!(
                    "{}: binding[{idx}].{bool_field} must be a boolean",
                    path.display()
                ));
            }
        }
        if let Some(v) = obj.get("param")
            && v.as_str().map(str::trim).unwrap_or("").is_empty()
        {
            return Err(format!(
                "{}: binding[{idx}].param must be a non-empty string",
                path.display()
            ));
        }
        if let Some(v) = obj.get("params")
            && !v.is_object()
        {
            return Err(format!(
                "{}: binding[{idx}].params must be a JSON object",
                path.display()
            ));
        }
        if let Some(v) = obj.get("map") {
            let Some(m) = v.as_object() else {
                return Err(format!(
                    "{}: binding[{idx}].map must be a JSON object of string paths",
                    path.display()
                ));
            };
            if m.values().any(|mv| mv.as_str().map(str::trim).unwrap_or("").is_empty()) {
                return Err(format!(
                    "{}: binding[{idx}].map values must be non-empty strings",
                    path.display()
                ));
            }
        }
        if let Some(v) = obj.get("when")
            && !v.is_object()
        {
            return Err(format!(
                "{}: binding[{idx}].when must be a JSON object",
                path.display()
            ));
        }
        for num_field in ["debounceMs", "throttleMs"] {
            if let Some(v) = obj.get(num_field) {
                let ok = v.as_f64().is_some_and(|n| n.is_finite() && n >= 0.0);
                if !ok {
                    return Err(format!(
                        "{}: binding[{idx}].{num_field} must be a non-negative number",
                        path.display()
                    ));
                }
            }
        }
    }
    Ok((owner, rules_arr))
}

/// Discovers and validates an entity's `binding.json` / `bindings.json` file:
/// 1. Explicit `entity["bindings"]` (or `entity["binding"]`) relative path inside `pkg_dir`.
/// 2. Implicit `pkg_dir/binding.json` or `pkg_dir/bindings.json` (fails if both exist without
///    explicit disambiguation in `package.json`).
pub fn resolve_entity_bindings_json(
    pkg_dir: &Path,
    entity: Option<&Value>,
    is_primary_or_sole: bool,
) -> Result<Option<Vec<Value>>, String> {
    let entity_id = entity
        .and_then(|e| e.get("id"))
        .and_then(Value::as_str)
        .unwrap_or("");

    if let Some(ent) = entity
        && let Some(explicit) = ent.get("bindings").or_else(|| ent.get("binding"))
        && !explicit.is_null()
    {
        let Some(rel) = explicit.as_str() else {
            return Err(format!(
                "{}: entity '{}' \"bindings\" must be a relative path string (e.g. \"binding.json\")",
                pkg_dir.display(),
                entity_id
            ));
        };
        if !is_safe_relative_package_path(rel) {
            return Err(format!(
                "{}: entity '{}' has unsafe bindings path '{}'",
                pkg_dir.display(),
                entity_id,
                rel
            ));
        }
        let full = pkg_dir.join(rel.trim());
        if !full.is_file() {
            return Err(format!(
                "{}: entity '{}' bindings file '{}' does not exist",
                pkg_dir.display(),
                entity_id,
                rel
            ));
        }
        let raw_text = fs::read_to_string(&full)
            .map_err(|e| format!("read {}: {e}", full.display()))?;
        let parsed: Value = serde_json::from_str(&raw_text)
            .map_err(|e| format!("parse {}: {e}", full.display()))?;
        let (_owner, rules) = validate_binding_rules_value(&full, parsed)?;
        return Ok(if rules.is_empty() { None } else { Some(rules) });
    }

    let b1 = pkg_dir.join("binding.json");
    let b2 = pkg_dir.join("bindings.json");
    let has_b1 = b1.is_file();
    let has_b2 = b2.is_file();
    if has_b1 && has_b2 {
        return Err(format!(
            "{}: ambiguous binding files (both binding.json and bindings.json exist); keep one or set \"bindings\" in package.json",
            pkg_dir.display()
        ));
    }
    let candidate = if has_b1 {
        b1
    } else if has_b2 {
        b2
    } else {
        return Ok(None);
    };

    let raw_text = fs::read_to_string(&candidate)
        .map_err(|e| format!("read {}: {e}", candidate.display()))?;
    let parsed: Value = serde_json::from_str(&raw_text)
        .map_err(|e| format!("parse {}: {e}", candidate.display()))?;
    let (owner, rules) = validate_binding_rules_value(&candidate, parsed)?;
    if let Some(ref own) = owner {
        if !entity_id.is_empty() && own != entity_id {
            return Ok(None);
        }
    } else if !is_primary_or_sole {
        return Ok(None);
    }
    Ok(if rules.is_empty() { None } else { Some(rules) })
}

#[cfg(feature = "tsx")]
fn compile_tsx_project(
    root: &Path,
    entry: &Path,
    root_entity_id: &str,
    root_entity_type: &str,
    root_bindings: Option<&[Value]>,
) -> Result<Bundle, String> {
    use std::collections::HashSet;

    let ui_sets: Vec<SetDescription> = vec![crate::base_registry().into()];
    let entry_rel = entry
        .strip_prefix(root)
        .ok()
        .and_then(|p| p.to_str())
        .unwrap_or("App.tsx")
        .replace('\\', "/");
    let entry_in_subdir = entry_rel.contains('/');
    let entry_stem = strip_script_ext(&entry_rel);

    let (apps_root, shared_dir, pkg_depth) = resolve_fractal_root(root);
    let shared_prefix = if pkg_depth >= 2 { "../../shared" } else { "../shared" };
    let has_shared_bindings = shared_dir
        .as_ref()
        .is_some_and(|d| d.join("bindings.ts").is_file());

    let mut all_files = Vec::new();
    collect_source_files(root, root, &mut all_files);

    let mut chunks = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut bfs_seeds: Vec<(PathBuf, String, String)> = Vec::new();

    let has_root_bindings = root_bindings.is_some_and(|b| !b.is_empty());
    let bindings_field = match root_bindings {
        Some(rules) if !rules.is_empty() => format!(
            ", bindings: {}",
            serde_json::to_string(rules).unwrap_or_else(|_| "[]".to_string())
        ),
        _ => String::new(),
    };
    let bindings_auto_import = if has_root_bindings && has_shared_bindings {
        format!("import \"{shared_prefix}/bindings\";\n")
    } else {
        String::new()
    };
    let meta_src = format!(
        "globalThis.__EWOK_ROOT_ENTITY = {{ id: {}, type: {}{} }};\n{}",
        serde_json::to_string(root_entity_id).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(root_entity_type).unwrap_or_else(|_| "\"app\"".to_string()),
        bindings_field,
        bindings_auto_import,
    );
    seen_ids.insert("__ewok_root_meta".to_string());
    chunks.push(Chunk::source("__ewok_root_meta", meta_src));

    let entry_code = if entry_in_subdir {
        // Compile all package files (including the nested entry) as package-relative
        // chunks so relative imports (`../service/...`, `../../shared/...`) resolve
        // identically to the real filesystem under QuickJS `normalize_chunk`.
        for (abs, rel) in all_files {
            let code = compile_file_cached(&abs, &rel, &ui_sets)?;
            let stem = strip_script_ext(&rel);
            seen_ids.insert(stem.clone());
            bfs_seeds.push((abs, stem.clone(), code.clone()));
            chunks.push(Chunk::source(stem, code));
        }
        format!("import \"./__ewok_root_meta\";\nimport \"./{entry_stem}\";\n")
    } else {
        let code = compile_file_cached(entry, &entry_rel, &ui_sets)?;
        bfs_seeds.push((entry.to_path_buf(), "__bundle__".to_string(), code.clone()));
        for (abs, rel) in all_files {
            if abs == entry {
                continue;
            }
            let c = compile_file_cached(&abs, &rel, &ui_sets)?;
            let stem = strip_script_ext(&rel);
            seen_ids.insert(stem.clone());
            bfs_seeds.push((abs, stem.clone(), c.clone()));
            chunks.push(Chunk::source(stem, c));
        }
        format!("import \"./__ewok_root_meta\";\n{code}")
    };

    // Inject system shared modules from `/apps/shared/*.{ts,tsx}` under canonical
    // `../shared/<stem>` (level-1 package) or `../../shared/<stem>` (level-2 nested
    // standalone package inside a cluster) so every relative import collapses to one
    // canonical shared chunk instance.
    if let Some(ref sdir) = shared_dir {
        let mut shared_files = Vec::new();
        collect_source_files(sdir, sdir, &mut shared_files);
        for (abs, rel) in shared_files {
            let code = compile_file_cached(&abs, &format!("{shared_prefix}/{rel}"), &ui_sets)?;
            let stem = strip_script_ext(&rel);
            let id = format!("{shared_prefix}/{stem}");
            seen_ids.insert(id.clone());
            chunks.push(Chunk::source(id, code));
        }
    }

    // Resolve any transitive external relative imports (e.g. sibling services/widgets
    // moved outside a cluster to top-level `/apps/`, or sibling services inside the
    // same cluster when launching a nested standalone widget directly).
    if let Some(ref aroot) = apps_root {
        collect_external_relative_chunks(
            aroot,
            shared_dir.as_deref(),
            bfs_seeds,
            &mut seen_ids,
            &ui_sets,
            &mut chunks,
        )?;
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
    _root_bindings: Option<&[Value]>,
) -> Result<Bundle, String> {
    Err(format!(
        "cannot compile {} (runtime built without `tsx` feature)",
        entry.display()
    ))
}

/// Validates the static `package.json` entity dependency graph & `binding.json` files across `apps_root`:
/// 1. Every ID in `dependsOn` (required dependency) must exist in an installed `package.json`.
///    Missing targets are only allowed in `optionalDependsOn`.
/// 2. A `widget` entity must NEVER depend on an `app` entity (`widget -> app` forbidden across
///    both `dependsOn` and `optionalDependsOn`).
/// 3. No cycles (`A -> A` or `A -> B -> ... -> A`) may exist across `dependsOn` + `optionalDependsOn`.
/// 4. Every entity's `binding.json` / `bindings.json` (or explicit `entity.bindings`) must be valid
///    JSON with valid endpoints, and any explicit canonical `os.*` entity reference must match
///    installed entity contracts (`stateParams` / `controlParams` when declared).
pub fn validate_entity_graph(apps_root: &Path) -> Result<(), String> {
    use std::collections::{HashMap, HashSet};

    let mut types: HashMap<String, String> = HashMap::new();
    let mut required_deps: HashMap<String, Vec<String>> = HashMap::new();
    let mut optional_deps: HashMap<String, HashSet<String>> = HashMap::new();
    let mut all_deps: HashMap<String, Vec<String>> = HashMap::new();
    let mut state_keys: HashMap<String, HashSet<String>> = HashMap::new();
    let mut control_keys: HashMap<String, HashSet<String>> = HashMap::new();
    let mut entity_bindings_map: Vec<(String, Vec<Value>)> = Vec::new();

    let pkg_dirs = collect_package_dirs(apps_root);
    for (_slug, dir) in pkg_dirs {
        let Some(pkg) = read_package(&dir) else {
            continue;
        };
        let Some(entities) = pkg.get("entities").and_then(Value::as_array) else {
            continue;
        };
        let primary_id = primary_launch_entity(&pkg)
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let sole = entities.len() == 1;
        for ent in entities {
            let Some(id) = ent.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(kind) = ent.get("type").and_then(Value::as_str) else {
                continue;
            };
            types.insert(id.to_string(), kind.to_string());
            let mut req = Vec::new();
            let mut opt = HashSet::new();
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
                        opt.insert(dep_id.to_string());
                        combined.push(dep_id.to_string());
                    }
                }
            }
            if let Some(arr) = ent.get("stateParams").and_then(Value::as_array) {
                let mut sk = HashSet::new();
                for sp in arr {
                    if let Some(k) = sp.get("key").and_then(Value::as_str) {
                        sk.insert(k.to_string());
                    }
                }
                if !sk.is_empty() {
                    state_keys.insert(id.to_string(), sk);
                }
            }
            if let Some(arr) = ent.get("controlParams").and_then(Value::as_array) {
                let mut ck = HashSet::new();
                for cp in arr {
                    if let Some(k) = cp.get("key").and_then(Value::as_str) {
                        ck.insert(k.to_string());
                    }
                    if let Some(aliases) = cp.get("aliases").and_then(Value::as_array) {
                        for a in aliases {
                            if let Some(as_str) = a.as_str() {
                                ck.insert(as_str.to_string());
                            }
                        }
                    }
                }
                if !ck.is_empty() {
                    control_keys.insert(id.to_string(), ck);
                }
            }
            required_deps.insert(id.to_string(), req);
            optional_deps.insert(id.to_string(), opt);
            all_deps.insert(id.to_string(), combined);

            let is_primary_or_sole = sole || primary_id.as_deref() == Some(id);
            if let Some(rules) = resolve_entity_bindings_json(&dir, Some(ent), is_primary_or_sole)?
            {
                entity_bindings_map.push((id.to_string(), rules));
            }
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

    // Rule 4: Validate explicit canonical entity references inside `binding.json`.
    let is_canonical_entity = |target: &str| {
        (target.starts_with("os.app.") || target.starts_with("os.widget."))
            && target.split('.').count() >= 3
    };
    for (owner_id, rules) in entity_bindings_map {
        let opt_set = optional_deps.get(&owner_id);
        for rule in rules {
            let Some(obj) = rule.as_object() else {
                continue;
            };
            if let Some(from_str) = obj.get("from").and_then(Value::as_str)
                && let Some((target, path_segs)) = parse_binding_state_endpoint(from_str)
                && is_canonical_entity(&target)
            {
                if !types.contains_key(&target) {
                    let is_opt = opt_set.is_some_and(|s| s.contains(&target));
                    if !is_opt {
                        return Err(format!(
                            "binding in '{owner_id}' references unknown entity '{target}' in from='{from_str}'"
                        ));
                    }
                } else if let Some(first_key) = path_segs.first()
                    && let Some(declared) = state_keys.get(&target)
                    && !declared.contains(first_key)
                {
                    return Err(format!(
                        "binding in '{owner_id}' references undeclared state key '{first_key}' on '{target}' in from='{from_str}'"
                    ));
                }
            }
            if let Some(to_str) = obj.get("to").and_then(Value::as_str)
                && let Some((target, action)) = parse_binding_control_endpoint(to_str)
                && is_canonical_entity(&target)
            {
                if !types.contains_key(&target) {
                    let is_opt = opt_set.is_some_and(|s| s.contains(&target));
                    if !is_opt {
                        return Err(format!(
                            "binding in '{owner_id}' references unknown entity '{target}' in to='{to_str}'"
                        ));
                    }
                } else if let Some(declared) = control_keys.get(&target)
                    && !declared.contains(&action)
                {
                    return Err(format!(
                        "binding in '{owner_id}' references undeclared control action '{action}' on '{target}' in to='{to_str}'"
                    ));
                }
            }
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

    if !apps_root.is_dir() {
        return Err(format!(
            "[load_error] read apps root {}: directory does not exist",
            apps_root.display()
        ));
    }

    let mut found: Option<(String, PathBuf, String, String, Value, bool)> = None;
    for (rel_slug, dir) in collect_package_dirs(apps_root) {
        let Some(pkg) = read_package(&dir) else {
            continue;
        };
        let Some(entities) = pkg.get("entities").and_then(Value::as_array) else {
            continue;
        };
        let primary_id = primary_launch_entity(&pkg)
            .and_then(|e| e.get("id"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let sole = entities.len() == 1;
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
                let is_primary_or_sole = sole || primary_id.as_deref() == Some(entity_id);
                found = Some((
                    rel_slug,
                    dir,
                    target_type,
                    entry_rel,
                    ent.clone(),
                    is_primary_or_sole,
                ));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }

    let Some((rel_slug, pkg_dir, target_type, entry_rel, ent_val, is_primary_or_sole)) = found
    else {
        return Err(format!(
            "[not_found] entity '{entity_id}' is not installed"
        ));
    };

    let embedded_bindings = if service_channel {
        None
    } else {
        resolve_entity_bindings_json(&pkg_dir, Some(&ent_val), is_primary_or_sole)
            .map_err(|e| format!("[load_error] {e}"))?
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

    // For a nested entity inside a cluster (e.g. `music/music-player-widget`), compile
    // from the enclosing cluster root (`apps/music`) under `__pkg/music/<rel>` so both
    // sibling imports (`../music-service/...`) and shared imports (`../../shared/...`)
    // resolve identically whether nested or promoted to top-level `/apps/`.
    let (compile_root, compile_slug, entry_from_root) = match rel_slug.split_once('/') {
        Some((cluster, sub)) => (
            apps_root.join(cluster),
            cluster.to_string(),
            format!("{sub}/{}", entry_rel.replace('\\', "/")),
        ),
        None => (
            pkg_dir.clone(),
            rel_slug.clone(),
            entry_rel.replace('\\', "/"),
        ),
    };

    let ui_sets: Vec<SetDescription> = vec![crate::base_registry().into()];
    let mut chunks = Vec::new();
    let mut seen_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut bfs_seeds: Vec<(PathBuf, String, String)> = Vec::new();

    // Bridge `/apps/shared/*` under `__pkg/shared/<stem>` so `../shared/*` (from
    // depth 0 inside `__pkg/<pkg>/File.tsx`) and `../../shared/*` (from depth 1
    // inside `__pkg/<cluster>/<sub-entity>/File.tsx`) resolve to canonical shared modules.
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
            seen_ids.insert(id.clone());
            chunks.push(Chunk::source(id, code));
        }
    }

    // Compile all source files of the target package (or enclosing cluster) under
    // isolated `__pkg/<compile_slug>/<stem>`.
    let mut pkg_files = Vec::new();
    collect_source_files(&compile_root, &compile_root, &mut pkg_files);
    for (abs, rel) in pkg_files {
        let code = compile_file_cached(&abs, &format!("__pkg/{compile_slug}/{rel}"), &ui_sets)?;
        let stem = strip_script_ext(&rel);
        let id = format!("__pkg/{compile_slug}/{stem}");
        seen_ids.insert(id.clone());
        bfs_seeds.push((abs, id.clone(), code.clone()));
        chunks.push(Chunk::source(id, code));
    }

    // Also pull in any transitive external relative imports (e.g. a top-level widget
    // importing a top-level `../foo-service/FooService`, or a nested widget importing
    // an external `../../bar-service/BarService`).
    collect_external_relative_chunks(
        apps_root,
        shared_dir.is_dir().then_some(shared_dir.as_path()),
        bfs_seeds,
        &mut seen_ids,
        &ui_sets,
        &mut chunks,
    )?;

    let entry_stem = strip_script_ext(&entry_from_root);
    let bindings_prop = match embedded_bindings {
        Some(ref rules) if !rules.is_empty() => format!(
            ", bindings: {}",
            serde_json::to_string(rules).unwrap_or_else(|_| "[]".to_string())
        ),
        _ => String::new(),
    };
    let shim = format!(
        "import * as __mod from \"../__pkg/{compile_slug}/{entry_stem}\";\n\
         export const __ewokEntity = {{ id: {}, type: {}, pkg: {}, chunkPrefix: {}{} }};\n\
         export default __mod;\n",
        serde_json::to_string(entity_id).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(&target_type).unwrap_or_else(|_| "\"widget\"".to_string()),
        serde_json::to_string(&rel_slug).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(&format!("__pkg/{compile_slug}/"))
            .unwrap_or_else(|_| "\"\"".to_string()),
        bindings_prop,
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

        // Native rust package declared via `package.json` with `appType: "rust"`.
        fs::create_dir_all(tmp.join("rust-paint")).unwrap();
        fs::write(tmp.join("rust-paint/rust-paint"), b"ELF").unwrap();
        fs::write(
            tmp.join("rust-paint/package.json"),
            r#"{
              "name": "@ewok/rust-paint",
              "version": "0.1.0",
              "entities": [
                {"id":"os.app.RustPaint","type":"app","appType":"rust","shortId":"rust-paint","name":"Rust Paint","entry":"rust-paint","dockOrder":55}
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

        assert_eq!(apps.len(), 4);
        assert_eq!(apps[0]["id"], "os.app.Finder");
        assert_eq!(apps[0]["shortId"], "finder");
        assert_eq!(apps[0]["appType"], "nsh");
        assert_eq!(apps[0]["native"], false);

        assert_eq!(apps[1]["id"], "os.app.RustPaint");
        assert_eq!(apps[1]["shortId"], "rust-paint");
        assert_eq!(apps[1]["appType"], "rust");
        assert_eq!(apps[1]["native"], true);
        assert!(apps[1]["path"].as_str().unwrap().ends_with("/rust-paint/rust-paint"));

        assert_eq!(apps[2]["id"], "os.widget.Weather");
        assert_eq!(apps[2]["entityType"], "widget");
        assert_eq!(apps[2]["appType"], "nsh");

        assert_eq!(apps[3]["shortId"], "xterm");
        assert_eq!(apps[3]["appType"], "c");
        assert_eq!(apps[3]["native"], true);
        assert_eq!(apps[3]["xapp"], true);

        // 4 from finder + 1 from weather + 1 from ops-skill + 1 from rust-paint = 7 total entities
        assert_eq!(entities.len(), 7);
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

        // Allowed: app embeds top-level standalone widget (`apps/weather-widget/`)
        let chunks = load_embedded_entity_chunks(
            &apps_root,
            "os.app.Hello",
            "app",
            "ext/os.widget.Weather.js",
            true,
        )
        .expect("app embedding top-level standalone widget must succeed");
        assert_eq!(chunks.last().unwrap().id, "ext/os.widget.Weather.js");
        assert!(chunks.iter().any(|c| c.id == "__pkg/weather-widget/WeatherWidget"));
        assert!(chunks.iter().any(|c| c.id == "__pkg/weather-widget/weather-service/WeatherService"));

        // Allowed: app embeds nested cluster widget (`apps/music/music-player-widget/`)
        // and resolves sibling `../music-service/MusicService` under `__pkg/music/...`
        let nested_chunks = load_embedded_entity_chunks(
            &apps_root,
            "os.app.Hello",
            "app",
            "ext/os.widget.MusicPlayer.js",
            true,
        )
        .expect("app embedding nested cluster widget must succeed");
        assert_eq!(nested_chunks.last().unwrap().id, "ext/os.widget.MusicPlayer.js");
        assert!(nested_chunks.iter().any(|c| c.id == "__pkg/music/music-player-widget/MusicPlayerWidget"));
        assert!(nested_chunks.iter().any(|c| c.id == "__pkg/music/music-service/MusicService"));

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

    #[cfg(feature = "tsx")]
    #[test]
    fn fractal_entities_work_inside_outside_and_hybrid_in_runtime_and_embed() {
        let base = std::env::temp_dir().join(format!("nsh_fractal_rt_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // 1) Inside cluster: `demo/demo-widget/` (standalone) imports sibling `../demo-service/DemoService` + `../../shared/util`
        let c_in = base.join("inside");
        fs::create_dir_all(c_in.join("shared")).unwrap();
        fs::create_dir_all(c_in.join("demo/demo-service")).unwrap();
        fs::create_dir_all(c_in.join("demo/demo-widget")).unwrap();
        fs::create_dir_all(c_in.join("demo/demo-skill")).unwrap();
        fs::write(c_in.join("shared/util.ts"), "export const TAG = \"ewok\";\n").unwrap();
        fs::write(
            c_in.join("demo/demo-service/package.json"),
            r#"{"name":"@ewok/demo-service","version":"1.0.0","entities":[{"id":"os.service.Demo","type":"service","entry":"DemoService.ts"}]}"#,
        ).unwrap();
        fs::write(
            c_in.join("demo/demo-service/DemoService.ts"),
            "import { TAG } from \"../../shared/util\";\nexport const label = () => `${TAG}:inside`;\n",
        ).unwrap();
        fs::write(
            c_in.join("demo/demo-widget/package.json"),
            r#"{"name":"@ewok/demo-widget","version":"1.0.0","entities":[{"id":"os.widget.Demo","type":"widget","standalone":true,"entry":"DemoWidget.tsx","dependsOn":["os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c_in.join("demo/demo-widget/DemoWidget.tsx"),
            "import { Text } from \"nsh\";\nimport { TAG } from \"../../shared/util\";\nimport { label } from \"../demo-service/DemoService\";\nexport function DemoWidget() { return <Text>{`${TAG}:${label()}`}</Text>; }\n",
        ).unwrap();
        fs::write(
            c_in.join("demo/demo-skill/package.json"),
            r#"{"name":"@ewok/demo-skill","version":"1.0.0","entities":[{"id":"os.skill.Demo","type":"skill","entry":"SKILL.md"}]}"#,
        ).unwrap();
        fs::write(c_in.join("demo/demo-skill/SKILL.md"), "# Demo\n").unwrap();
        fs::write(
            c_in.join("demo/package.json"),
            r#"{"name":"@ewok/demo","version":"1.0.0","entities":[{"id":"os.app.Demo","type":"app","entry":"Demo.tsx","dependsOn":["os.widget.Demo","os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c_in.join("demo/Demo.tsx"),
            "import { View } from \"nsh\";\nimport { DemoWidget } from \"./demo-widget/DemoWidget\";\nexport function Demo() { return <View><DemoWidget /></View>; }\n",
        ).unwrap();

        assert!(validate_entity_graph(&c_in).is_ok());
        // Direct standalone launch of nested `demo/demo-widget` pulls sibling `../demo-service/DemoService` + `../../shared/util`
        let loaded_w = load_app(c_in.join("demo/demo-widget").to_str().unwrap(), None)
            .expect("nested standalone widget must load");
        assert!(loaded_w.bundle.chunks.iter().any(|c| c.id == "../demo-service/DemoService"));
        assert!(loaded_w.bundle.chunks.iter().any(|c| c.id == "../../shared/util"));
        // Dynamic embed of nested widget & service
        let emb_w = load_embedded_entity_chunks(&c_in, "os.app.Host", "app", "ext/os.widget.Demo.js", true)
            .expect("embed nested widget");
        assert!(emb_w.iter().any(|c| c.id == "__pkg/demo/demo-service/DemoService"));
        let emb_s = load_embedded_entity_chunks(&c_in, "os.app.Host", "app", "ext/svc.os.service.Demo.js", true)
            .expect("load nested service");
        assert!(emb_s.iter().any(|c| c.id == "__pkg/demo/demo-service/DemoService"));

        // 2) Outside standalone + Hybrid: `demo-service/` at top-level `/apps/demo-service/`,
        //    `demo-widget/` at `/apps/demo/demo-widget/` (hybrid) AND `other-widget/` at `/apps/other-widget/` (fully outside)
        let c_out = base.join("outside_hybrid");
        fs::create_dir_all(c_out.join("shared")).unwrap();
        fs::create_dir_all(c_out.join("demo-service")).unwrap();
        fs::create_dir_all(c_out.join("demo/demo-widget")).unwrap();
        fs::create_dir_all(c_out.join("other-widget")).unwrap();
        fs::create_dir_all(c_out.join("demo-skill")).unwrap();
        fs::write(c_out.join("shared/util.ts"), "export const TAG = \"ewok\";\n").unwrap();
        fs::write(
            c_out.join("demo-service/package.json"),
            r#"{"name":"@ewok/demo-service","version":"1.0.0","entities":[{"id":"os.service.Demo","type":"service","entry":"DemoService.ts"}]}"#,
        ).unwrap();
        fs::write(
            c_out.join("demo-service/DemoService.ts"),
            "import { TAG } from \"../shared/util\";\nexport const label = () => `${TAG}:reused`;\n",
        ).unwrap();
        fs::write(
            c_out.join("demo/demo-widget/package.json"),
            r#"{"name":"@ewok/demo-widget","version":"1.0.0","entities":[{"id":"os.widget.Demo","type":"widget","standalone":true,"entry":"DemoWidget.tsx","dependsOn":["os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c_out.join("demo/demo-widget/DemoWidget.tsx"),
            "import { Text } from \"nsh\";\nimport { TAG } from \"../../shared/util\";\nimport { label } from \"../../demo-service/DemoService\";\nexport function DemoWidget() { return <Text>{`${TAG}:${label()}`}</Text>; }\n",
        ).unwrap();
        fs::write(
            c_out.join("demo/package.json"),
            r#"{"name":"@ewok/demo","version":"1.0.0","entities":[{"id":"os.app.Demo","type":"app","entry":"Demo.tsx","dependsOn":["os.widget.Demo","os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c_out.join("demo/Demo.tsx"),
            "import { View } from \"nsh\";\nimport { DemoWidget } from \"./demo-widget/DemoWidget\";\nexport function Demo() { return <View><DemoWidget /></View>; }\n",
        ).unwrap();
        fs::write(
            c_out.join("other-widget/package.json"),
            r#"{"name":"@ewok/other-widget","version":"1.0.0","entities":[{"id":"os.widget.Other","type":"widget","standalone":true,"entry":"OtherWidget.tsx","dependsOn":["os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c_out.join("other-widget/OtherWidget.tsx"),
            "import { Text } from \"nsh\";\nimport { label } from \"../demo-service/DemoService\";\nexport function OtherWidget() { return <Text>{label()}</Text>; }\n",
        ).unwrap();
        fs::write(
            c_out.join("demo-skill/package.json"),
            r#"{"name":"@ewok/demo-skill","version":"1.0.0","entities":[{"id":"os.skill.Demo","type":"skill","entry":"SKILL.md"}]}"#,
        ).unwrap();
        fs::write(c_out.join("demo-skill/SKILL.md"), "# Demo Skill\n").unwrap();

        assert!(validate_entity_graph(&c_out).is_ok());

        // App `demo/` transitively pulls top-level `../demo-service/DemoService` via `./demo-widget/DemoWidget`
        let loaded_app = load_app(c_out.join("demo").to_str().unwrap(), None)
            .expect("hybrid cluster app must load");
        assert!(loaded_app.bundle.chunks.iter().any(|c| c.id == "../demo-service/DemoService"));
        assert!(loaded_app.bundle.chunks.iter().any(|c| c.id == "../shared/util"));

        // Nested standalone widget `demo/demo-widget` pulls top-level `../../demo-service/DemoService` + `../../shared/util`
        let loaded_hw = load_app(c_out.join("demo/demo-widget").to_str().unwrap(), None)
            .expect("hybrid nested standalone widget must load");
        assert!(loaded_hw.bundle.chunks.iter().any(|c| c.id == "../../demo-service/DemoService"));
        assert!(loaded_hw.bundle.chunks.iter().any(|c| c.id == "../../shared/util"));

        // Top-level standalone widget `other-widget` reuses top-level `../demo-service/DemoService`
        let loaded_ow = load_app(c_out.join("other-widget").to_str().unwrap(), None)
            .expect("standalone top-level widget must load");
        assert!(loaded_ow.bundle.chunks.iter().any(|c| c.id == "../demo-service/DemoService"));

        // Dynamic embed of BOTH hybrid nested widget AND top-level widget pulls `__pkg/demo-service/DemoService`
        let emb_hw = load_embedded_entity_chunks(&c_out, "os.app.Host", "app", "ext/os.widget.Demo.js", true)
            .expect("embed hybrid nested widget");
        assert!(emb_hw.iter().any(|c| c.id == "__pkg/demo-service/DemoService"));
        let emb_ow = load_embedded_entity_chunks(&c_out, "os.app.Host", "app", "ext/os.widget.Other.js", true)
            .expect("embed top-level widget reusing top-level service");
        assert!(emb_ow.iter().any(|c| c.id == "__pkg/demo-service/DemoService"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn binding_json_discovery_validation_and_injection() {
        let base = std::env::temp_dir().join(format!(
            "ewok_binding_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("shared")).unwrap();
        fs::create_dir_all(base.join("src-widget")).unwrap();
        fs::create_dir_all(base.join("dst-widget")).unwrap();
        fs::create_dir_all(base.join("composite-widget")).unwrap();
        fs::create_dir_all(base.join("host-app")).unwrap();

        fs::write(base.join("shared/bindings.ts"), "export const READY = true;\n").unwrap();
        fs::write(
            base.join("src-widget/package.json"),
            r#"{"name":"@ewok/src-widget","version":"1.0.0","entities":[{"id":"os.widget.Src","type":"widget","entry":"Src.tsx","stateParams":[{"key":"city","type":"string"}]}]}"#,
        ).unwrap();
        fs::write(
            base.join("src-widget/Src.tsx"),
            "import { Text } from \"nsh\";\nexport function Src() { return <Text>src</Text>; }\n",
        ).unwrap();

        fs::write(
            base.join("dst-widget/package.json"),
            r#"{"name":"@ewok/dst-widget","version":"1.0.0","entities":[{"id":"os.widget.Dst","type":"widget","entry":"Dst.tsx","controlParams":[{"key":"setCity"}]}]}"#,
        ).unwrap();
        fs::write(
            base.join("dst-widget/Dst.tsx"),
            "import { Text } from \"nsh\";\nexport function Dst() { return <Text>dst</Text>; }\n",
        ).unwrap();

        // Embedded composite widget using implicit `binding.json`
        fs::write(
            base.join("composite-widget/package.json"),
            r#"{"name":"@ewok/composite-widget","version":"1.0.0","entities":[{"id":"os.widget.Composite","type":"widget","entry":"Composite.tsx","dependsOn":["os.widget.Src","os.widget.Dst"]}]}"#,
        ).unwrap();
        fs::write(
            base.join("composite-widget/Composite.tsx"),
            "import { View } from \"nsh\";\nexport function Composite() { return <View />; }\n",
        ).unwrap();
        fs::write(
            base.join("composite-widget/binding.json"),
            r#"{"version":1,"bindings":[{"id":"inner","from":"os.widget.Src.state.city","to":"os.widget.Dst.control.setCity","param":"city"}]}"#,
        ).unwrap();

        // Root host app using explicit `bindings` path in `package.json`
        fs::write(
            base.join("host-app/package.json"),
            r#"{"name":"@ewok/host-app","version":"1.0.0","entities":[{"id":"os.app.Host","type":"app","entry":"Host.tsx","bindings":"custom.binding.json","dependsOn":["os.widget.Composite"]}]}"#,
        ).unwrap();
        fs::write(
            base.join("host-app/Host.tsx"),
            "import { View } from \"nsh\";\nexport function Host() { return <View />; }\n",
        ).unwrap();
        fs::write(
            base.join("host-app/custom.binding.json"),
            r#"[{"id":"outer","from":"panel.state.city","to":"self.control.onCity","param":"city"}]"#,
        ).unwrap();

        // 1) Valid graph & binding contracts pass
        validate_entity_graph(&base).expect("valid binding.json files must pass");

        // 2) Root app injects `bindings` + auto-imports `../shared/bindings`
        let loaded = load_app(base.join("host-app").to_str().unwrap(), None)
            .expect("host app with binding.json must load");
        let meta_chunk = loaded
            .bundle
            .chunks
            .iter()
            .find(|c| c.id == "__ewok_root_meta")
            .expect("root meta chunk");
        let meta_src = format!("{:?}", meta_chunk.code);
        assert!(meta_src.contains("bindings:"), "root meta must include bindings: {meta_src}");
        assert!(
            meta_src.contains("../shared/bindings"),
            "root meta must auto-import ../shared/bindings: {meta_src}"
        );

        // 3) Embedded widget injects `bindings` into `__ewokEntity`
        let emb = load_embedded_entity_chunks(
            &base,
            "os.app.Host",
            "app",
            "ext/os.widget.Composite.js",
            true,
        )
        .expect("embedded composite widget must load");
        let shim = emb
            .iter()
            .find(|c| c.id == "ext/os.widget.Composite.js")
            .expect("embedded shim chunk");
        let shim_src = format!("{:?}", shim.code);
        assert!(
            shim_src.contains("os.widget.Src.state.city"),
            "embedded shim must include bindings from binding.json: {shim_src}"
        );

        // 4) Undeclared control action on canonical entity ID fails static validation
        fs::write(
            base.join("composite-widget/binding.json"),
            r#"{"bindings":[{"from":"os.widget.Src.state.city","to":"os.widget.Dst.control.nonExistent"}]}"#,
        ).unwrap();
        let err = validate_entity_graph(&base).unwrap_err();
        assert!(err.contains("undeclared control action"), "unexpected err: {err}");

        // 5) Undeclared state key on canonical entity ID fails static validation
        fs::write(
            base.join("composite-widget/binding.json"),
            r#"{"bindings":[{"from":"os.widget.Src.state.typoKey","to":"os.widget.Dst.control.setCity"}]}"#,
        ).unwrap();
        let err = validate_entity_graph(&base).unwrap_err();
        assert!(err.contains("undeclared state key"), "unexpected err: {err}");

        // 6) Ambiguous `binding.json` + `bindings.json` fails static validation
        fs::write(
            base.join("composite-widget/binding.json"),
            r#"{"bindings":[{"from":"a.state.x","to":"b.control.y"}]}"#,
        ).unwrap();
        fs::write(
            base.join("composite-widget/bindings.json"),
            r#"{"bindings":[{"from":"a.state.x","to":"b.control.y"}]}"#,
        ).unwrap();
        let err = validate_entity_graph(&base).unwrap_err();
        assert!(err.contains("ambiguous binding files"), "unexpected err: {err}");
        let _ = fs::remove_file(base.join("composite-widget/bindings.json"));

        // 7) Path traversal in explicit `bindings` fails static validation
        fs::write(
            base.join("host-app/package.json"),
            r#"{"name":"@ewok/host-app","version":"1.0.0","entities":[{"id":"os.app.Host","type":"app","entry":"Host.tsx","bindings":"../escape.json"}]}"#,
        ).unwrap();
        let err = validate_entity_graph(&base).unwrap_err();
        assert!(err.contains("unsafe bindings path"), "unexpected err: {err}");

        let _ = fs::remove_dir_all(&base);
    }
}
