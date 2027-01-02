//! Build-time TSX/TS -> QuickJS bytecode pack (`bundle.nshb`) precompiler for
//! EwokOS packages (`package.json` v1).
//!
//! Usage:
//!   `nsh-precompile <apps_src_dir> [<apps_out_dir>]`
//!
//! Compiles every `<apps_src_dir>/<pkg>` containing `package.json` with a
//! launchable entity (`type == "app"` or standalone `type == "widget"`) into
//! `<apps_out_dir>/<pkg>/bundle.nshb` using the exact same `nsh-bundler`
//! (`oxc`) and `nsh-js` (QuickJS-NG) crates linked into `/bin/nsh`.
//!
//! Binary format (`NSHB` v1, little-endian):
//!   - `[0..4]`:   magic `b"NSHB"`
//!   - `[4..8]`:   format version `1u32`
//!   - `[8..12]`:  `ver_len` (`u32`) + `nsh_js::BYTECODE_VERSION` UTF-8
//!   - next `u32`: `entry_len` (`u32`) + `entry_bytecode`
//!   - next `u32`: `chunk_count`
//!   - repeated `chunk_count` times:
//!       `id_len` (`u32`) + `id_utf8` + `bytes_len` (`u32`) + `chunk_bytecode`

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use nsh_core::element::description::SetDescription;
use nsh_js::{BUNDLE_NAME, BYTECODE_VERSION, Strip, compile_chunk_bytecode};
use serde_json::Value;

const MAGIC: &[u8; 4] = b"NSHB";
const FORMAT_VERSION: u32 = 1;

struct LaunchEntry {
    path: PathBuf,
    entity_id: String,
    entity_type: String,
    bindings: Option<Vec<Value>>,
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

fn parse_binding_state_endpoint(raw: &str) -> Option<(&str, Vec<&str>)> {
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
        return Some((target, Vec::new()));
    }
    let path_str = rest.strip_prefix('.')?;
    if path_str.is_empty() {
        return None;
    }
    let path: Vec<&str> = path_str.split('.').collect();
    if path.iter().any(|seg| seg.is_empty()) {
        return None;
    }
    Some((target, path))
}

fn parse_binding_control_endpoint(raw: &str) -> Option<(&str, &str)> {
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
    Some((target, action))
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
                return Err(format!("{}: \"version\" must be a number", path.display()));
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
                "{}: binding[{idx}].from '{}' is invalid",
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
                "{}: binding[{idx}].to '{}' is invalid",
                path.display(),
                to_str
            ));
        }
    }
    Ok((owner, rules_arr))
}

fn resolve_entity_bindings_json(
    pkg_dir: &Path,
    ent: &Value,
    entity_id: &str,
) -> Result<Option<Vec<Value>>, String> {
    if let Some(explicit) = ent.get("bindings").or_else(|| ent.get("binding"))
        && !explicit.is_null()
    {
        let Some(rel) = explicit.as_str() else {
            return Err(format!(
                "{}: entity '{}' \"bindings\" must be a relative path string",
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
    if b1.is_file() && b2.is_file() {
        return Err(format!(
            "{}: ambiguous binding files (both binding.json and bindings.json exist)",
            pkg_dir.display()
        ));
    }
    let candidate = if b1.is_file() {
        b1
    } else if b2.is_file() {
        b2
    } else {
        return Ok(None);
    };
    let raw_text = fs::read_to_string(&candidate)
        .map_err(|e| format!("read {}: {e}", candidate.display()))?;
    let parsed: Value = serde_json::from_str(&raw_text)
        .map_err(|e| format!("parse {}: {e}", candidate.display()))?;
    let (owner, rules) = validate_binding_rules_value(&candidate, parsed)?;
    if let Some(ref own) = owner
        && own != entity_id
    {
        return Ok(None);
    }
    Ok(if rules.is_empty() { None } else { Some(rules) })
}

fn resolve_package_entry(pkg_dir: &Path) -> Result<Option<LaunchEntry>, String> {
    let manifest_path = pkg_dir.join("package.json");
    if !manifest_path.is_file() {
        return Ok(None);
    }
    let text = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
    let pkg: Value = serde_json::from_str(&text)
        .map_err(|e| format!("parse {}: {e}", manifest_path.display()))?;
    let Some(entities) = pkg.get("entities").and_then(Value::as_array) else {
        return Ok(None);
    };
    let launch_ent = entities
        .iter()
        .find(|e| e.get("type").and_then(Value::as_str) == Some("app"))
        .or_else(|| {
            entities.iter().find(|e| {
                e.get("type").and_then(Value::as_str) == Some("widget")
                    && e.get("standalone").and_then(Value::as_bool) == Some(true)
            })
        });
    let Some(ent) = launch_ent else {
        return Ok(None);
    };
    let raw_app_type = ent
        .get("appType")
        .or_else(|| pkg.get("appType"))
        .and_then(Value::as_str)
        .unwrap_or("nsh");
    let is_native = matches!(raw_app_type, "rust" | "c")
        || ent.get("native").and_then(Value::as_bool).unwrap_or(false)
        || pkg.get("native").and_then(Value::as_bool).unwrap_or(false);
    if is_native {
        return Ok(None);
    }
    let Some(entry_rel) = ent.get("entry").and_then(Value::as_str) else {
        return Err(format!(
            "{}: launchable entity missing \"entry\"",
            manifest_path.display()
        ));
    };
    let entry_path = pkg_dir.join(entry_rel);
    if !entry_path.is_file() {
        return Err(format!(
            "{}: entry '{}' does not exist",
            manifest_path.display(),
            entry_rel
        ));
    }
    let fallback_id = pkg_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("app")
        .to_string();
    let entity_id = ent
        .get("id")
        .and_then(Value::as_str)
        .map(ToString::to_string)
        .unwrap_or(fallback_id);
    let entity_type = ent
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("app")
        .to_string();
    let bindings = resolve_entity_bindings_json(pkg_dir, ent, &entity_id)?;
    Ok(Some(LaunchEntry {
        path: entry_path,
        entity_id,
        entity_type,
        bindings,
    }))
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
/// - Level 1: `<apps_root>/<slug>/package.json`
/// - Level 2: `<apps_root>/<cluster>/<sub_slug>/package.json`
fn collect_package_dirs(apps_root: &Path) -> Result<Vec<(String, PathBuf)>, String> {
    let rd = fs::read_dir(apps_root)
        .map_err(|e| format!("read_dir {}: {e}", apps_root.display()))?;
    let mut top_dirs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    top_dirs.sort();

    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for dir in top_dirs {
        let Some(top_name) = dir.file_name().and_then(|n| n.to_str()) else {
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
                .filter_map(|e| e.ok().map(|e| e.path()))
                .filter(|p| p.is_dir())
                .collect();
            sub_dirs.sort();
            for sub in sub_dirs {
                let Some(sub_name) = sub.file_name().and_then(|n| n.to_str()) else {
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
    Ok(out)
}

fn validate_entity_graph(apps_root: &Path) -> Result<(), String> {
    use std::collections::HashMap;

    let mut types: HashMap<String, String> = HashMap::new();
    let mut required_deps: HashMap<String, Vec<String>> = HashMap::new();
    let mut all_deps: HashMap<String, Vec<String>> = HashMap::new();

    for (_slug, dir) in collect_package_dirs(apps_root)? {
        let manifest_path = dir.join("package.json");
        let text = fs::read_to_string(&manifest_path)
            .map_err(|e| format!("read {}: {e}", manifest_path.display()))?;
        let pkg: Value = serde_json::from_str(&text)
            .map_err(|e| format!("parse {}: {e}", manifest_path.display()))?;
        let Some(entities) = pkg.get("entities").and_then(Value::as_array) else {
            continue;
        };
        for e in entities {
            let Some(id) = e.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(kind) = e.get("type").and_then(Value::as_str) else {
                continue;
            };
            types.insert(id.to_string(), kind.to_string());
            let mut req = Vec::new();
            let mut combined = Vec::new();
            if let Some(arr) = e.get("dependsOn").and_then(Value::as_array) {
                for dep in arr {
                    if let Some(dep_id) = dep.as_str() {
                        req.push(dep_id.to_string());
                        combined.push(dep_id.to_string());
                    }
                }
            }
            if let Some(arr) = e.get("optionalDependsOn").and_then(Value::as_array) {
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

    let mut keys: Vec<String> = required_deps.keys().cloned().collect();
    keys.sort();

    for from_id in &keys {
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

    for from_id in &keys {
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
    for id in keys {
        if state.get(&id).copied().unwrap_or(0) == 0 {
            dfs(&id, &all_deps, &mut state, &mut path)?;
        }
    }
    Ok(())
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

fn strip_script_ext(rel: &str) -> String {
    for ext in [".tsx", ".ts", ".jsx", ".js"] {
        if let Some(stem) = rel.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    rel.to_string()
}

fn compile_shared_modules(
    shared_dir: &Path,
    ui_sets: &[SetDescription],
) -> Result<Vec<(String, String)>, String> {
    if !shared_dir.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    collect_source_files(shared_dir, shared_dir, &mut files);
    let mut out = Vec::with_capacity(files.len());
    for (abs, rel) in files {
        let src = fs::read_to_string(&abs)
            .map_err(|e| format!("read {}: {e}", abs.display()))?;
        let compiled = nsh_bundler::compile_module(&format!("../shared/{rel}"), &src, ui_sets)
            .map_err(|e| format!("compile ../shared/{rel}: {e}"))?;
        let stem = strip_script_ext(&rel);
        out.push((format!("../shared/{stem}"), compiled));
    }
    Ok(out)
}

fn encode_nshb(entry: &[u8], chunks: &[(String, Vec<u8>)]) -> Vec<u8> {
    let ver_bytes = BYTECODE_VERSION.as_bytes();
    let total_chunks_bytes: usize = chunks
        .iter()
        .map(|(id, b)| 8 + id.len() + b.len())
        .sum();
    let mut out = Vec::with_capacity(24 + ver_bytes.len() + entry.len() + total_chunks_bytes);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(ver_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(ver_bytes);
    out.extend_from_slice(&(entry.len() as u32).to_le_bytes());
    out.extend_from_slice(entry);
    out.extend_from_slice(&(chunks.len() as u32).to_le_bytes());
    for (id, bytes) in chunks {
        out.extend_from_slice(&(id.len() as u32).to_le_bytes());
        out.extend_from_slice(id.as_bytes());
        out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        out.extend_from_slice(bytes);
    }
    out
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

fn extract_relative_imports(js: &str) -> Vec<String> {
    let bytes = js.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            i += 2;
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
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

fn compile_app(
    apps_root: &Path,
    rel_slug: &str,
    app_dir: &Path,
    out_dir: &Path,
    shared: &[(String, String)],
    ui_sets: &[SetDescription],
) -> Result<Option<(usize, usize)>, String> {
    use std::collections::{HashSet, VecDeque};

    let Some(launch) = resolve_package_entry(app_dir)? else {
        return Ok(None);
    };
    let entry = &launch.path;
    let entry_rel = entry
        .strip_prefix(app_dir)
        .ok()
        .and_then(|p| p.to_str())
        .unwrap_or("App.tsx")
        .replace('\\', "/");
    let entry_in_subdir = entry_rel.contains('/');
    let entry_stem = strip_script_ext(&entry_rel);
    let pkg_depth = if rel_slug.contains('/') { 2usize } else { 1usize };

    let mut all_files = Vec::new();
    collect_source_files(app_dir, app_dir, &mut all_files);

    let mut chunk_sources: Vec<(String, String)> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut bfs_queue: VecDeque<(PathBuf, String, String)> = VecDeque::new();

    let has_shared_bindings = shared.iter().any(|(id, _)| id == "../shared/bindings");
    let shared_prefix = if pkg_depth >= 2 { "../../shared" } else { "../shared" };
    let has_root_bindings = launch.bindings.as_ref().is_some_and(|b| !b.is_empty());
    let bindings_field = match launch.bindings.as_ref() {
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
        serde_json::to_string(&launch.entity_id).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(&launch.entity_type).unwrap_or_else(|_| "\"app\"".to_string()),
        bindings_field,
        bindings_auto_import,
    );
    seen_ids.insert("__ewok_root_meta".to_string());
    chunk_sources.push(("__ewok_root_meta".to_string(), meta_src));

    let entry_code = if entry_in_subdir {
        for (abs, rel) in all_files {
            let src = fs::read_to_string(&abs)
                .map_err(|e| format!("read {}: {e}", abs.display()))?;
            let compiled = nsh_bundler::compile_module(&rel, &src, ui_sets)
                .map_err(|e| format!("compile {rel}: {e}"))?;
            let stem = strip_script_ext(&rel);
            seen_ids.insert(stem.clone());
            bfs_queue.push_back((abs, stem.clone(), compiled.clone()));
            chunk_sources.push((stem, compiled));
        }
        format!("import \"./__ewok_root_meta\";\nimport \"./{entry_stem}\";\n")
    } else {
        let entry_src = fs::read_to_string(entry)
            .map_err(|e| format!("read {}: {e}", entry.display()))?;
        let code = nsh_bundler::compile_module(&entry_rel, &entry_src, ui_sets)
            .map_err(|e| format!("compile {entry_rel}: {e}"))?;
        bfs_queue.push_back((entry.to_path_buf(), BUNDLE_NAME.to_string(), code.clone()));
        for (abs, rel) in all_files {
            if abs == *entry {
                continue;
            }
            let src = fs::read_to_string(&abs)
                .map_err(|e| format!("read {}: {e}", abs.display()))?;
            let compiled = nsh_bundler::compile_module(&rel, &src, ui_sets)
                .map_err(|e| format!("compile {rel}: {e}"))?;
            let stem = strip_script_ext(&rel);
            seen_ids.insert(stem.clone());
            bfs_queue.push_back((abs, stem.clone(), compiled.clone()));
            chunk_sources.push((stem, compiled));
        }
        format!("import \"./__ewok_root_meta\";\n{code}")
    };

    // Inject canonical shared chunks (`../shared/<stem>` for level-1 packages,
    // `../../shared/<stem>` for level-2 nested standalone widgets inside a cluster).
    for (id, code) in shared {
        let mapped_id = if pkg_depth >= 2 {
            format!("../{id}")
        } else {
            id.clone()
        };
        seen_ids.insert(mapped_id.clone());
        chunk_sources.push((mapped_id, code.clone()));
    }

    // Transitive BFS for external relative imports (e.g. a cluster app importing
    // a standalone top-level `../foo-service/FooService`, or a nested standalone
    // widget importing sibling `../foo-service/FooService` / external `../../bar-service/BarService`).
    let norm_apps_root = normalize_fs_path(apps_root);
    let norm_shared = normalize_fs_path(&apps_root.join("shared"));
    while let Some((cur_abs, cur_chunk_id, cur_code)) = bfs_queue.pop_front() {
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
            if !norm_target.starts_with(&norm_apps_root) || norm_target.starts_with(&norm_shared) {
                continue;
            }
            let src = fs::read_to_string(&norm_target)
                .map_err(|e| format!("read {}: {e}", norm_target.display()))?;
            let ext = norm_target
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("ts");
            let compile_name = format!("{target_stem}.{ext}");
            let compiled = nsh_bundler::compile_module(&compile_name, &src, ui_sets)
                .map_err(|e| format!("compile {compile_name}: {e}"))?;
            seen_ids.insert(target_stem.clone());
            chunk_sources.push((target_stem.clone(), compiled.clone()));
            bfs_queue.push_back((norm_target, target_stem, compiled));
        }
    }

    let mut all_refs: Vec<(&str, &str)> = Vec::with_capacity(1 + chunk_sources.len());
    all_refs.push((BUNDLE_NAME, entry_code.as_str()));
    for (id, code) in &chunk_sources {
        all_refs.push((id.as_str(), code.as_str()));
    }

    // Strip source text while retaining line/column debug info for clean stack traces.
    let mut bytecodes = compile_chunk_bytecode(&entry_code, &all_refs, Strip::Source, ui_sets)
        .map_err(|e| format!("quickjs bytecode for {}: {}", app_dir.display(), e.message))?;

    let entry_bc = bytecodes.remove(0);
    let chunk_bcs: Vec<(String, Vec<u8>)> = chunk_sources
        .into_iter()
        .zip(bytecodes)
        .map(|((id, _), bc)| (id, bc))
        .collect();

    let packed = encode_nshb(&entry_bc, &chunk_bcs);
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("mkdir {}: {e}", out_dir.display()))?;
    let out_file = out_dir.join("bundle.nshb");
    fs::write(&out_file, &packed)
        .map_err(|e| format!("write {}: {e}", out_file.display()))?;

    Ok(Some((packed.len(), chunk_bcs.len())))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args.len() > 2 {
        eprintln!("usage: nsh-precompile <apps_src_dir> [<apps_out_dir>]");
        return ExitCode::FAILURE;
    }

    let src_root = PathBuf::from(&args[0]);
    let out_root = PathBuf::from(args.get(1).unwrap_or(&args[0]));
    if !src_root.is_dir() {
        eprintln!("nsh-precompile: {} is not a directory", src_root.display());
        return ExitCode::FAILURE;
    }

    if let Err(e) = validate_entity_graph(&src_root) {
        eprintln!("nsh-precompile: entity graph validation failed: {e}");
        return ExitCode::FAILURE;
    }

    let t0 = Instant::now();
    let ui_sets: Vec<SetDescription> = vec![nsh_base::registry().into()];
    let shared = match compile_shared_modules(&src_root.join("shared"), &ui_sets) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("nsh-precompile: {e}");
            return ExitCode::FAILURE;
        }
    };

    let pkg_dirs = match collect_package_dirs(&src_root) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("nsh-precompile: {e}");
            return ExitCode::FAILURE;
        }
    };

    let mut app_count = 0usize;
    let mut total_bytes = 0usize;
    for (rel_slug, app_dir) in pkg_dirs {
        let out_dir = out_root.join(&rel_slug);
        match compile_app(&src_root, &rel_slug, &app_dir, &out_dir, &shared, &ui_sets) {
            Ok(Some((bytes, chunks))) => {
                app_count += 1;
                total_bytes += bytes;
                eprintln!(
                    "nsh-precompile: {rel_slug} -> bundle.nshb ({:.1} KiB, {chunks} chunks)",
                    bytes as f64 / 1024.0
                );
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("nsh-precompile: failed on {rel_slug}: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    eprintln!(
        "nsh-precompile: compiled {app_count} packages ({:.1} KiB total, bytecode v{BYTECODE_VERSION}) in {:.1} ms",
        total_bytes as f64 / 1024.0,
        t0.elapsed().as_secs_f64() * 1000.0
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn precompiles_all_workspace_apps_cleanly() {
        let apps_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps");
        if !apps_dir.is_dir() {
            return;
        }
        validate_entity_graph(&apps_dir)
            .unwrap_or_else(|e| panic!("workspace entity graph validation failed: {e}"));

        let tmp = env::temp_dir().join(format!("nsh_precompile_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let ui_sets: Vec<SetDescription> = vec![nsh_base::registry().into()];
        let shared = compile_shared_modules(&apps_dir.join("shared"), &ui_sets).unwrap();

        let mut count = 0usize;
        for (rel_slug, p) in collect_package_dirs(&apps_dir).unwrap() {
            let res = compile_app(&apps_dir, &rel_slug, &p, &tmp.join(&rel_slug), &shared, &ui_sets)
                .unwrap_or_else(|e| panic!("failed to precompile {rel_slug}: {e}"));
            if let Some((bytes, _)) = res {
                assert!(bytes > 32);
                count += 1;
            }
        }
        let _ = fs::remove_dir_all(&tmp);
        assert!(count >= 10, "expected at least 10 packages precompiled, got {count}");
    }

    #[test]
    fn precompiles_fractal_inside_outside_and_hybrid_layouts() {
        let ui_sets: Vec<SetDescription> = vec![nsh_base::registry().into()];
        let base = env::temp_dir().join(format!("nsh_fractal_precompile_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);

        // Case 1: All inside cluster (`demo/` contains `demo-service/`, `demo-widget/` (standalone), `demo-skill/`)
        let c1 = base.join("inside");
        fs::create_dir_all(c1.join("shared")).unwrap();
        fs::create_dir_all(c1.join("demo/demo-service")).unwrap();
        fs::create_dir_all(c1.join("demo/demo-widget")).unwrap();
        fs::create_dir_all(c1.join("demo/demo-skill")).unwrap();
        fs::write(c1.join("shared/util.ts"), "export const TAG = \"ewok\";\n").unwrap();
        fs::write(
            c1.join("demo/demo-service/package.json"),
            r#"{"name":"@ewok/demo-service","version":"1.0.0","entities":[{"id":"os.service.Demo","type":"service","entry":"DemoService.ts"}]}"#,
        ).unwrap();
        fs::write(
            c1.join("demo/demo-service/DemoService.ts"),
            "import { TAG } from \"../../shared/util\";\nexport const label = () => `${TAG}:inside`;\n",
        ).unwrap();
        fs::write(
            c1.join("demo/demo-widget/package.json"),
            r#"{"name":"@ewok/demo-widget","version":"1.0.0","entities":[{"id":"os.widget.Demo","type":"widget","standalone":true,"entry":"DemoWidget.tsx","dependsOn":["os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c1.join("demo/demo-widget/DemoWidget.tsx"),
            "import { Text } from \"nsh\";\nimport { TAG } from \"../../shared/util\";\nimport { label } from \"../demo-service/DemoService\";\nexport function DemoWidget() { return <Text>{`${TAG}:${label()}`}</Text>; }\n",
        ).unwrap();
        fs::write(
            c1.join("demo/demo-skill/package.json"),
            r#"{"name":"@ewok/demo-skill","version":"1.0.0","entities":[{"id":"os.skill.Demo","type":"skill","entry":"SKILL.md"}]}"#,
        ).unwrap();
        fs::write(c1.join("demo/demo-skill/SKILL.md"), "# Demo Skill\n").unwrap();
        fs::write(
            c1.join("demo/package.json"),
            r#"{"name":"@ewok/demo","version":"1.0.0","entities":[{"id":"os.app.Demo","type":"app","entry":"Demo.tsx","dependsOn":["os.widget.Demo","os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c1.join("demo/Demo.tsx"),
            "import { View } from \"nsh\";\nimport { DemoWidget } from \"./demo-widget/DemoWidget\";\nexport function Demo() { return <View><DemoWidget /></View>; }\n",
        ).unwrap();

        validate_entity_graph(&c1).expect("inside cluster graph valid");
        let shared1 = compile_shared_modules(&c1.join("shared"), &ui_sets).unwrap();
        let mut compiled_slugs = Vec::new();
        for (slug, dir) in collect_package_dirs(&c1).unwrap() {
            if let Some((bytes, _)) = compile_app(&c1, &slug, &dir, &base.join("out1").join(&slug), &shared1, &ui_sets)
                .unwrap_or_else(|e| panic!("inside layout failed on {slug}: {e}"))
            {
                assert!(bytes > 32);
                compiled_slugs.push(slug);
            }
        }
        assert_eq!(compiled_slugs, vec!["demo".to_string(), "demo/demo-widget".to_string()]);

        // Case 2: All moved outside to top-level `/apps/` (`demo/`, `demo-service/`, `demo-widget/`, `demo-skill/`)
        let c2 = base.join("outside");
        fs::create_dir_all(c2.join("shared")).unwrap();
        fs::create_dir_all(c2.join("demo")).unwrap();
        fs::create_dir_all(c2.join("demo-service")).unwrap();
        fs::create_dir_all(c2.join("demo-widget")).unwrap();
        fs::create_dir_all(c2.join("demo-skill")).unwrap();
        fs::write(c2.join("shared/util.ts"), "export const TAG = \"ewok\";\n").unwrap();
        fs::write(
            c2.join("demo-service/package.json"),
            r#"{"name":"@ewok/demo-service","version":"1.0.0","entities":[{"id":"os.service.Demo","type":"service","entry":"DemoService.ts"}]}"#,
        ).unwrap();
        fs::write(
            c2.join("demo-service/DemoService.ts"),
            "import { TAG } from \"../shared/util\";\nexport const label = () => `${TAG}:outside`;\n",
        ).unwrap();
        fs::write(
            c2.join("demo-widget/package.json"),
            r#"{"name":"@ewok/demo-widget","version":"1.0.0","entities":[{"id":"os.widget.Demo","type":"widget","standalone":true,"entry":"DemoWidget.tsx","dependsOn":["os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c2.join("demo-widget/DemoWidget.tsx"),
            "import { Text } from \"nsh\";\nimport { TAG } from \"../shared/util\";\nimport { label } from \"../demo-service/DemoService\";\nexport function DemoWidget() { return <Text>{`${TAG}:${label()}`}</Text>; }\n",
        ).unwrap();
        fs::write(
            c2.join("demo-skill/package.json"),
            r#"{"name":"@ewok/demo-skill","version":"1.0.0","entities":[{"id":"os.skill.Demo","type":"skill","entry":"SKILL.md"}]}"#,
        ).unwrap();
        fs::write(c2.join("demo-skill/SKILL.md"), "# Demo Skill\n").unwrap();
        fs::write(
            c2.join("demo/package.json"),
            r#"{"name":"@ewok/demo","version":"1.0.0","entities":[{"id":"os.app.Demo","type":"app","entry":"Demo.tsx","dependsOn":["os.widget.Demo","os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c2.join("demo/Demo.tsx"),
            "import { View } from \"nsh\";\nimport { DemoWidget } from \"../demo-widget/DemoWidget\";\nexport function Demo() { return <View><DemoWidget /></View>; }\n",
        ).unwrap();

        validate_entity_graph(&c2).expect("outside graph valid");
        let shared2 = compile_shared_modules(&c2.join("shared"), &ui_sets).unwrap();
        let mut compiled_slugs2 = Vec::new();
        for (slug, dir) in collect_package_dirs(&c2).unwrap() {
            if let Some((bytes, _)) = compile_app(&c2, &slug, &dir, &base.join("out2").join(&slug), &shared2, &ui_sets)
                .unwrap_or_else(|e| panic!("outside layout failed on {slug}: {e}"))
            {
                assert!(bytes > 32);
                compiled_slugs2.push(slug);
            }
        }
        assert_eq!(compiled_slugs2, vec!["demo".to_string(), "demo-widget".to_string()]);

        // Case 3: Hybrid (`demo-widget/` inside `demo/`, while `demo-service/` is standalone at top-level for cross-app reuse)
        let c3 = base.join("hybrid");
        fs::create_dir_all(c3.join("shared")).unwrap();
        fs::create_dir_all(c3.join("demo-service")).unwrap();
        fs::create_dir_all(c3.join("demo/demo-widget")).unwrap();
        fs::write(c3.join("shared/util.ts"), "export const TAG = \"ewok\";\n").unwrap();
        fs::write(
            c3.join("demo-service/package.json"),
            r#"{"name":"@ewok/demo-service","version":"1.0.0","entities":[{"id":"os.service.Demo","type":"service","entry":"DemoService.ts"}]}"#,
        ).unwrap();
        fs::write(
            c3.join("demo-service/DemoService.ts"),
            "import { TAG } from \"../shared/util\";\nexport const label = () => `${TAG}:hybrid`;\n",
        ).unwrap();
        fs::write(
            c3.join("demo/demo-widget/package.json"),
            r#"{"name":"@ewok/demo-widget","version":"1.0.0","entities":[{"id":"os.widget.Demo","type":"widget","standalone":true,"entry":"DemoWidget.tsx","dependsOn":["os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c3.join("demo/demo-widget/DemoWidget.tsx"),
            "import { Text } from \"nsh\";\nimport { TAG } from \"../../shared/util\";\nimport { label } from \"../../demo-service/DemoService\";\nexport function DemoWidget() { return <Text>{`${TAG}:${label()}`}</Text>; }\n",
        ).unwrap();
        fs::write(
            c3.join("demo/package.json"),
            r#"{"name":"@ewok/demo","version":"1.0.0","entities":[{"id":"os.app.Demo","type":"app","entry":"Demo.tsx","dependsOn":["os.widget.Demo","os.service.Demo"]}]}"#,
        ).unwrap();
        fs::write(
            c3.join("demo/Demo.tsx"),
            "import { View } from \"nsh\";\nimport { DemoWidget } from \"./demo-widget/DemoWidget\";\nexport function Demo() { return <View><DemoWidget /></View>; }\n",
        ).unwrap();

        validate_entity_graph(&c3).expect("hybrid graph valid");
        let shared3 = compile_shared_modules(&c3.join("shared"), &ui_sets).unwrap();
        let mut compiled_slugs3 = Vec::new();
        for (slug, dir) in collect_package_dirs(&c3).unwrap() {
            if let Some((bytes, _)) = compile_app(&c3, &slug, &dir, &base.join("out3").join(&slug), &shared3, &ui_sets)
                .unwrap_or_else(|e| panic!("hybrid layout failed on {slug}: {e}"))
            {
                assert!(bytes > 32);
                compiled_slugs3.push(slug);
            }
        }
        assert_eq!(compiled_slugs3, vec!["demo".to_string(), "demo/demo-widget".to_string()]);

        let _ = fs::remove_dir_all(&base);
    }
}
