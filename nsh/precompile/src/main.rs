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
    Ok(Some(LaunchEntry {
        path: entry_path,
        entity_id,
        entity_type,
    }))
}

fn validate_entity_graph(apps_root: &Path) -> Result<(), String> {
    use std::collections::HashMap;

    let mut types: HashMap<String, String> = HashMap::new();
    let mut required_deps: HashMap<String, Vec<String>> = HashMap::new();
    let mut all_deps: HashMap<String, Vec<String>> = HashMap::new();

    let rd = fs::read_dir(apps_root)
        .map_err(|e| format!("read_dir {}: {e}", apps_root.display()))?;
    for ent in rd.flatten() {
        let dir = ent.path();
        if !dir.is_dir() {
            continue;
        }
        let manifest_path = dir.join("package.json");
        if !manifest_path.is_file() {
            continue;
        }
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

fn compile_app(
    app_dir: &Path,
    out_dir: &Path,
    shared: &[(String, String)],
    ui_sets: &[SetDescription],
) -> Result<Option<(usize, usize)>, String> {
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

    let mut all_files = Vec::new();
    collect_source_files(app_dir, app_dir, &mut all_files);

    let mut chunk_sources: Vec<(String, String)> = Vec::new();
    let meta_src = format!(
        "globalThis.__EWOK_ROOT_ENTITY = {{ id: {}, type: {} }};\n",
        serde_json::to_string(&launch.entity_id).unwrap_or_else(|_| "\"\"".to_string()),
        serde_json::to_string(&launch.entity_type).unwrap_or_else(|_| "\"app\"".to_string()),
    );
    chunk_sources.push(("__ewok_root_meta".to_string(), meta_src));

    let entry_code = if entry_in_subdir {
        for (abs, rel) in all_files {
            let src = fs::read_to_string(&abs)
                .map_err(|e| format!("read {}: {e}", abs.display()))?;
            let compiled = nsh_bundler::compile_module(&rel, &src, ui_sets)
                .map_err(|e| format!("compile {rel}: {e}"))?;
            let stem = strip_script_ext(&rel);
            chunk_sources.push((stem, compiled));
        }
        format!("import \"./__ewok_root_meta\";\nimport \"./{entry_stem}\";\n")
    } else {
        let entry_src = fs::read_to_string(entry)
            .map_err(|e| format!("read {}: {e}", entry.display()))?;
        let code = nsh_bundler::compile_module(&entry_rel, &entry_src, ui_sets)
            .map_err(|e| format!("compile {entry_rel}: {e}"))?;
        for (abs, rel) in all_files {
            if abs == *entry {
                continue;
            }
            let src = fs::read_to_string(&abs)
                .map_err(|e| format!("read {}: {e}", abs.display()))?;
            let compiled = nsh_bundler::compile_module(&rel, &src, ui_sets)
                .map_err(|e| format!("compile {rel}: {e}"))?;
            let stem = strip_script_ext(&rel);
            chunk_sources.push((stem, compiled));
        }
        format!("import \"./__ewok_root_meta\";\n{code}")
    };

    for (id, code) in shared {
        chunk_sources.push((id.clone(), code.clone()));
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

    let mut entries: Vec<PathBuf> = match fs::read_dir(&src_root) {
        Ok(rd) => rd.filter_map(|e| e.ok().map(|e| e.path())).collect(),
        Err(e) => {
            eprintln!("nsh-precompile: read_dir {}: {e}", src_root.display());
            return ExitCode::FAILURE;
        }
    };
    entries.sort();

    let mut app_count = 0usize;
    let mut total_bytes = 0usize;
    for app_dir in entries {
        let Some(name) = app_dir.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !app_dir.is_dir() || name == "shared" || !app_dir.join("package.json").is_file() {
            continue;
        }
        let out_dir = out_root.join(name);
        match compile_app(&app_dir, &out_dir, &shared, &ui_sets) {
            Ok(Some((bytes, chunks))) => {
                app_count += 1;
                total_bytes += bytes;
                eprintln!(
                    "nsh-precompile: {name} -> bundle.nshb ({:.1} KiB, {chunks} chunks)",
                    bytes as f64 / 1024.0
                );
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("nsh-precompile: failed on {name}: {e}");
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
        let tmp = env::temp_dir().join(format!("nsh_precompile_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();

        let ui_sets: Vec<SetDescription> = vec![nsh_base::registry().into()];
        let shared = compile_shared_modules(&apps_dir.join("shared"), &ui_sets).unwrap();

        let mut count = 0usize;
        for ent in fs::read_dir(&apps_dir).unwrap().flatten() {
            let p = ent.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !p.is_dir() || name == "shared" || !p.join("package.json").is_file() {
                continue;
            }
            let res = compile_app(&p, &tmp.join(name), &shared, &ui_sets)
                .unwrap_or_else(|e| panic!("failed to precompile {name}: {e}"));
            if let Some((bytes, _)) = res {
                assert!(bytes > 32);
                count += 1;
            }
        }
        let _ = fs::remove_dir_all(&tmp);
        assert!(count >= 10, "expected at least 10 packages precompiled, got {count}");
    }
}
