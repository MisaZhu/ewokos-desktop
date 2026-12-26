//! Cross-process WebOS-aligned Entity State & Control Bridge (`/tmp/nsh-ctrl/`).
//!
//! Each running isolated NSH process publishes its live entity tree (root App or
//! standalone Widget plus all nested `<Widget>` / `<Application>` children under
//! `hosted[]`) into `/tmp/nsh-ctrl/state.<pid>.json`.
//!
//! Agents, Shell, or `/bin/nsh --instances|--state|--control` query live state
//! snapshots directly and send control RPCs through race-free `write_ready_file`
//! mailbox files (`0600 -> write -> close -> chmod 0644`), completely immune to
//! EwokOS `ramfsd`'s open-fd `unlink()` hazard.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Directory holding per-process live state snapshots and control RPC mailboxes.
pub const CTRL_DIR: &str = "/tmp/nsh-ctrl";

static REQ_SEQ: AtomicU32 = AtomicU32::new(1);

fn ensure_pid_prefix(pid: u32, raw: &str) -> String {
    if raw.starts_with('p') && raw.contains(':') {
        raw.to_string()
    } else {
        format!("p{pid}:{raw}")
    }
}

fn qualify_envelope(env: &mut Value, pid: u32, win_id: i32) {
    let Some(obj) = env.as_object_mut() else {
        return;
    };
    obj.insert("pid".to_string(), json!(pid));
    if win_id > 0 {
        obj.insert("winId".to_string(), json!(win_id));
    }
    if let Some(id) = obj.get("instanceId").and_then(Value::as_str) {
        let q = ensure_pid_prefix(pid, id);
        obj.insert("instanceId".to_string(), json!(q));
    }
    if let Some(hid) = obj.get("hostInstanceId").and_then(Value::as_str) {
        let q = ensure_pid_prefix(pid, hid);
        obj.insert("hostInstanceId".to_string(), json!(q));
    }
    if let Some(hosted) = obj.get_mut("hosted").and_then(Value::as_array_mut) {
        for child in hosted {
            qualify_envelope(child, pid, win_id);
        }
    }
}

fn qualify_response(resp: &mut Value, pid: u32, win_id: i32) {
    let Some(obj) = resp.as_object_mut() else {
        return;
    };
    obj.insert("pid".to_string(), json!(pid));
    if win_id > 0 {
        obj.insert("winId".to_string(), json!(win_id));
    }
    if let Some(id) = obj.get("instanceId").and_then(Value::as_str) {
        let q = ensure_pid_prefix(pid, id);
        obj.insert("instanceId".to_string(), json!(q));
    }
    if let Some(cands) = obj.get_mut("candidates").and_then(Value::as_array_mut) {
        for c in cands {
            if let Some(co) = c.as_object_mut()
                && let Some(id) = co.get("instanceId").and_then(Value::as_str)
            {
                let q = ensure_pid_prefix(pid, id);
                co.insert("instanceId".to_string(), json!(q));
            }
        }
    }
    if let Some(w) = obj.get_mut("widget") {
        qualify_response(w, pid, win_id);
    }
}

/// Persists this process's live `{ root, hosted[] }` state snapshot in place.
/// Overwrites in-place (`O_TRUNC`), never unlinking while the process is alive.
pub fn write_state_snapshot(
    pid: u32,
    win_id: i32,
    app_id: &str,
    short_id: &str,
    mut root: Value,
) -> bool {
    write_state_snapshot_in(Path::new(CTRL_DIR), pid, win_id, app_id, short_id, &mut root)
}

pub(crate) fn write_state_snapshot_in(
    dir: &Path,
    pid: u32,
    win_id: i32,
    app_id: &str,
    short_id: &str,
    root: &mut Value,
) -> bool {
    let _ = fs::create_dir_all(dir);
    qualify_envelope(root, pid, win_id);
    let doc = json!({
        "pid": pid,
        "winId": win_id,
        "appId": app_id,
        "shortId": short_id,
        "root": root,
    });
    let Ok(text) = serde_json::to_string(&doc) else {
        return false;
    };
    let path = dir.join(format!("state.{pid}.json"));
    fs::write(&path, text.as_bytes()).is_ok()
}

/// Removes this process's state snapshot on clean shutdown.
pub fn remove_state_snapshot(pid: u32) {
    let _ = fs::remove_file(Path::new(CTRL_DIR).join(format!("state.{pid}.json")));
}

fn parse_pid_from_instance_id(instance_id: &str) -> Option<u32> {
    let rest = instance_id.strip_prefix('p')?;
    let colon = rest.find(':')?;
    rest[..colon].parse::<u32>().ok().filter(|&p| p > 0)
}

fn read_live_docs_in(dir: &Path, check_liveness: bool) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("state.") && n.ends_with(".json"))
        })
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for path in paths {
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let pid_str = fname
            .strip_prefix("state.")
            .and_then(|s| s.strip_suffix(".json"))
            .unwrap_or("");
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        if check_liveness && !crate::desk_ffi::pid_alive(pid) {
            let _ = fs::remove_file(&path);
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(doc) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        out.push(doc);
    }
    out
}

fn flatten_envelopes(
    env: &Value,
    pid: u32,
    win_id: i32,
    short_id: &str,
    out: &mut Vec<Value>,
) {
    let Some(obj) = env.as_object() else {
        return;
    };
    let hosted_arr = obj.get("hosted").and_then(Value::as_array);
    let hosted_count = hosted_arr.map_or(0, Vec::len);
    let mut flat = json!({
        "pid": pid,
        "winId": win_id,
        "shortId": short_id,
        "instanceId": obj.get("instanceId").cloned().unwrap_or(Value::Null),
        "entityId": obj.get("entityId").cloned().unwrap_or(Value::Null),
        "type": obj.get("type").cloned().unwrap_or(Value::Null),
        "revision": obj.get("revision").cloned().unwrap_or(json!(0)),
        "state": obj.get("state").cloned().unwrap_or_else(|| json!({})),
        "controlParams": obj.get("controlParams").cloned().unwrap_or_else(|| json!([])),
        "hostedCount": hosted_count,
    });
    if let Some(region) = obj.get("region") {
        flat["region"] = region.clone();
    }
    if let Some(host_inst) = obj.get("hostInstanceId") {
        flat["hostInstanceId"] = host_inst.clone();
    }
    out.push(flat);
    if let Some(kids) = hosted_arr {
        for kid in kids {
            flatten_envelopes(kid, pid, win_id, short_id, out);
        }
    }
}

/// Lists all live running entity instances (both root Apps/Widgets and nested
/// embedded `<Widget>` / `<Application>` instances) across all NSH processes.
pub fn list_instances(
    entity_filter: Option<&str>,
    type_filter: Option<&str>,
    pid_filter: Option<u32>,
    win_id_filter: Option<i32>,
) -> Vec<Value> {
    list_instances_in(
        Path::new(CTRL_DIR),
        true,
        entity_filter,
        type_filter,
        pid_filter,
        win_id_filter,
    )
}

pub(crate) fn list_instances_in(
    dir: &Path,
    check_liveness: bool,
    entity_filter: Option<&str>,
    type_filter: Option<&str>,
    pid_filter: Option<u32>,
    win_id_filter: Option<i32>,
) -> Vec<Value> {
    let docs = read_live_docs_in(dir, check_liveness);
    let mut all = Vec::new();
    for doc in docs {
        let pid = doc.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
        let win_id = doc.get("winId").and_then(Value::as_i64).unwrap_or(0) as i32;
        let short_id = doc.get("shortId").and_then(Value::as_str).unwrap_or("");
        if let Some(pf) = pid_filter
            && pid != pf
        {
            continue;
        }
        if let Some(wf) = win_id_filter
            && win_id != wf
        {
            continue;
        }
        if let Some(root) = doc.get("root") {
            flatten_envelopes(root, pid, win_id, short_id, &mut all);
        }
    }
    all.into_iter()
        .filter(|item| {
            if let Some(ef) = entity_filter {
                let eid = item.get("entityId").and_then(Value::as_str).unwrap_or("");
                let sid = item.get("shortId").and_then(Value::as_str).unwrap_or("");
                let is_root = item.get("hostInstanceId").is_none();
                let matches = eid.eq_ignore_ascii_case(ef)
                    || (is_root && sid.eq_ignore_ascii_case(ef));
                if !matches {
                    return false;
                }
            }
            if let Some(tf) = type_filter {
                let t = item.get("type").and_then(Value::as_str).unwrap_or("");
                if !t.eq_ignore_ascii_case(tf) {
                    return false;
                }
            }
            true
        })
        .collect()
}

fn find_envelope_recursive<'a>(env: &'a Value, instance_id: &str) -> Option<&'a Value> {
    if env.get("instanceId").and_then(Value::as_str) == Some(instance_id) {
        return Some(env);
    }
    if let Some(kids) = env.get("hosted").and_then(Value::as_array) {
        for kid in kids {
            if let Some(found) = find_envelope_recursive(kid, instance_id) {
                return Some(found);
            }
        }
    }
    None
}

fn collect_envelopes_by_entity<'a>(
    env: &'a Value,
    entity_query: &str,
    short_id: &str,
    is_root: bool,
    out: &mut Vec<&'a Value>,
) {
    let eid = env.get("entityId").and_then(Value::as_str).unwrap_or("");
    if eid.eq_ignore_ascii_case(entity_query)
        || (is_root && !short_id.is_empty() && short_id.eq_ignore_ascii_case(entity_query))
    {
        out.push(env);
    }
    if let Some(kids) = env.get("hosted").and_then(Value::as_array) {
        for kid in kids {
            collect_envelopes_by_entity(kid, entity_query, short_id, false, out);
        }
    }
}

/// Reads the live state envelope (with recursive `hosted[]`) matching an
/// `instanceId`, `entityId` (or `shortId`), `winId`, or `pid`.
pub fn get_state(
    instance_id: Option<&str>,
    entity_id: Option<&str>,
    win_id: Option<i32>,
    pid: Option<u32>,
) -> Value {
    get_state_in(Path::new(CTRL_DIR), true, instance_id, entity_id, win_id, pid)
}

pub(crate) fn get_state_in(
    dir: &Path,
    check_liveness: bool,
    instance_id: Option<&str>,
    entity_id: Option<&str>,
    win_id: Option<i32>,
    pid: Option<u32>,
) -> Value {
    let docs = read_live_docs_in(dir, check_liveness);
    if let Some(iid) = instance_id.filter(|s| !s.trim().is_empty()) {
        for doc in &docs {
            if let Some(root) = doc.get("root")
                && let Some(found) = find_envelope_recursive(root, iid)
            {
                let mut res = found.clone();
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("ok".to_string(), json!(true));
                }
                return res;
            }
        }
        return json!({ "ok": false, "error": format!("instance '{iid}' not found") });
    }

    if let Some(wid) = win_id.filter(|&w| w > 0) {
        for doc in &docs {
            if doc.get("winId").and_then(Value::as_i64) == Some(wid as i64)
                && let Some(root) = doc.get("root")
            {
                let mut res = root.clone();
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("ok".to_string(), json!(true));
                }
                return res;
            }
        }
        return json!({ "ok": false, "error": format!("window {wid} has no registered entity state") });
    }

    if let Some(tp) = pid.filter(|&p| p > 0) {
        for doc in &docs {
            if doc.get("pid").and_then(Value::as_u64) == Some(tp as u64)
                && let Some(root) = doc.get("root")
            {
                let mut res = root.clone();
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("ok".to_string(), json!(true));
                }
                return res;
            }
        }
        return json!({ "ok": false, "error": format!("pid {tp} has no registered entity state") });
    }

    if let Some(eid) = entity_id.filter(|s| !s.trim().is_empty()) {
        let mut matches = Vec::new();
        for doc in &docs {
            let short_id = doc.get("shortId").and_then(Value::as_str).unwrap_or("");
            if let Some(root) = doc.get("root") {
                collect_envelopes_by_entity(root, eid, short_id, true, &mut matches);
            }
        }
        if matches.is_empty() {
            return json!({ "ok": false, "error": format!("no running instance for entity '{eid}'") });
        }
        if matches.len() == 1 {
            let mut res = matches[0].clone();
            if let Some(obj) = res.as_object_mut() {
                obj.insert("ok".to_string(), json!(true));
            }
            return res;
        }
        let cands: Vec<Value> = matches
            .iter()
            .map(|m| {
                json!({
                    "instanceId": m.get("instanceId").cloned().unwrap_or(Value::Null),
                    "entityId": m.get("entityId").cloned().unwrap_or(Value::Null),
                    "pid": m.get("pid").cloned().unwrap_or(Value::Null),
                    "winId": m.get("winId").cloned().unwrap_or(Value::Null),
                    "region": m.get("region").cloned().unwrap_or(Value::Null),
                })
            })
            .collect();
        return json!({
            "ok": false,
            "error": "ambiguous_target",
            "message": format!("multiple running instances match '{eid}'; specify instanceId"),
            "candidates": cands,
        });
    }

    json!({ "ok": false, "error": "missing target (instanceId, entityId, winId, or pid)" })
}

fn is_ready_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    (meta.permissions().mode() & 0o044) == 0o044
}

/// Drains ready control requests addressed to `my_pid` from `/tmp/nsh-ctrl/`.
/// Zero open-fd `unlink()` race: skips any file until `chmod(0644)` is visible.
pub fn poll_incoming_requests(my_pid: u32) -> Vec<Value> {
    poll_incoming_requests_in(Path::new(CTRL_DIR), my_pid)
}

pub(crate) fn poll_incoming_requests_in(dir: &Path, my_pid: u32) -> Vec<Value> {
    let prefix = format!("req.{my_pid}.");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix) && n.ends_with(".json"))
        })
        .collect();
    paths.sort();

    let mut out = Vec::new();
    for path in paths {
        if !is_ready_file(&path) {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        if fs::remove_file(&path).is_err() {
            continue;
        }
        if let Ok(req) = serde_json::from_str::<Value>(&text) {
            out.push(req);
        }
    }
    out
}

/// Writes the target process's control response back to `reply_path` atomically.
pub fn write_control_reply(reply_path: &str, pid: u32, win_id: i32, mut response: Value) -> bool {
    write_control_reply_in(Path::new(CTRL_DIR), reply_path, pid, win_id, &mut response)
}

pub(crate) fn write_control_reply_in(
    dir: &Path,
    reply_path: &str,
    pid: u32,
    win_id: i32,
    response: &mut Value,
) -> bool {
    let dir_str = dir.to_string_lossy();
    if !reply_path.starts_with(dir_str.as_ref()) || reply_path.contains("..") {
        return false;
    }
    qualify_response(response, pid, win_id);
    let Ok(text) = serde_json::to_string(response) else {
        return false;
    };
    crate::desk_ffi::write_ready_file(reply_path, text.as_bytes())
}

/// Resolves target PID + normalized `instanceId` and dispatches a cross-process
/// control request, waiting up to `timeout_ms` for the verified reply.
pub fn send_control(args: &Value, caller_pid: u32, timeout_ms: u64) -> Value {
    send_control_in(Path::new(CTRL_DIR), true, args, caller_pid, timeout_ms)
}

pub(crate) fn send_control_in(
    dir: &Path,
    check_liveness: bool,
    args: &Value,
    caller_pid: u32,
    timeout_ms: u64,
) -> Value {
    let action = args
        .get("action")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if action.is_empty() {
        return json!({ "ok": false, "error": "missing action" });
    }

    let instance_id = args.get("instanceId").and_then(Value::as_str).map(str::trim);
    let entity_id = args.get("entityId").and_then(Value::as_str).map(str::trim);
    let win_id = args.get("winId").and_then(Value::as_i64).map(|v| v as i32);
    let explicit_pid = args.get("pid").and_then(Value::as_u64).map(|v| v as u32);

    // Resolve exact target PID & canonical instanceId from live snapshots.
    let (target_pid, resolved_instance_id) =
        if let Some(iid) = instance_id.filter(|s| !s.is_empty()) {
            let state = get_state_in(dir, check_liveness, Some(iid), None, None, None);
            if state.get("ok").and_then(Value::as_bool) != Some(true) {
                // Fallback to direct PID prefix if snapshot just updated.
                if let Some(p) = parse_pid_from_instance_id(iid) {
                    (p, Some(iid.to_string()))
                } else {
                    return state;
                }
            } else {
                let p = state.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
                (p, Some(iid.to_string()))
            }
        } else {
            let state = get_state_in(dir, check_liveness, None, entity_id, win_id, explicit_pid);
            if state.get("ok").and_then(Value::as_bool) != Some(true) {
                return state;
            }
            let p = state.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
            let iid = state
                .get("instanceId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            (p, iid)
        };

    if target_pid == 0 {
        return json!({ "ok": false, "action": action, "error": "target process not found" });
    }
    if target_pid == caller_pid {
        return json!({
            "ok": false,
            "action": action,
            "error": "self_target_forbidden: call dispatchEntityControl() locally inside the same process"
        });
    }

    let _ = fs::create_dir_all(dir);
    let seq = REQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let req_path = dir.join(format!("req.{target_pid}.{caller_pid}.{seq}.json"));
    let reply_path = dir.join(format!("rep.{caller_pid}.{seq}.json"));
    let reply_path_str = reply_path.to_string_lossy().to_string();

    let mut payload_obj = json!({
        "reqId": format!("{caller_pid}.{seq}"),
        "replyPath": reply_path_str,
        "action": action,
        "payload": args.get("payload").cloned().unwrap_or_else(|| json!({})),
    });
    if let Some(iid) = resolved_instance_id {
        payload_obj["instanceId"] = json!(iid);
    }
    if let Some(tw) = args.get("targetWidget").and_then(Value::as_str) {
        payload_obj["targetWidget"] = json!(tw);
    }
    if let Some(er) = args.get("expectedRevision").and_then(Value::as_u64) {
        payload_obj["expectedRevision"] = json!(er);
    }

    let Ok(req_text) = serde_json::to_string(&payload_obj) else {
        return json!({ "ok": false, "action": action, "error": "serialize control request failed" });
    };
    let req_path_str = req_path.to_string_lossy().to_string();
    if !crate::desk_ffi::write_ready_file(&req_path_str, req_text.as_bytes()) {
        return json!({ "ok": false, "action": action, "error": "failed to enqueue control request" });
    }

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(100));
    while Instant::now() < deadline {
        if is_ready_file(&reply_path) {
            if let Ok(text) = fs::read_to_string(&reply_path) {
                let _ = fs::remove_file(&reply_path);
                if let Ok(resp) = serde_json::from_str::<Value>(&text) {
                    return resp;
                }
                return json!({ "ok": false, "action": action, "error": "malformed control reply" });
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let _ = fs::remove_file(&req_path);
    json!({
        "ok": false,
        "action": action,
        "error": format!("control request to pid {target_pid} timed out after {timeout_ms}ms"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_lists_root_and_embedded_instances_and_disambiguates_targets() {
        let dir = std::env::temp_dir().join(format!(
            "ewok_ctrl_test_{}_{}",
            std::process::id(),
            REQ_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Process 164: Hello App hosting embedded Weather Widget (Shanghai)
        let mut hello_root = json!({
            "instanceId": "os.app.Hello#0",
            "entityId": "os.app.Hello",
            "type": "app",
            "revision": 2,
            "state": { "tab": "general", "count": 3 },
            "controlParams": [{ "key": "increment" }],
            "hosted": [{
                "instanceId": "os.widget.Weather#1",
                "entityId": "os.widget.Weather",
                "type": "widget",
                "region": "weather",
                "hostInstanceId": "os.app.Hello#0",
                "revision": 1,
                "state": { "scene": "rain", "city": "上海", "temp": 13 },
                "controlParams": [{ "key": "setScene" }, { "key": "setCity" }],
                "hosted": []
            }]
        });
        assert!(write_state_snapshot_in(
            &dir,
            164,
            8,
            "os.app.Hello",
            "hello",
            &mut hello_root
        ));

        // Process 170: Standalone Desktop Weather Widget (San Francisco)
        let mut weather_root = json!({
            "instanceId": "os.widget.Weather#0",
            "entityId": "os.widget.Weather",
            "type": "widget",
            "revision": 1,
            "state": { "scene": "sunny", "city": "旧金山", "temp": 21 },
            "controlParams": [{ "key": "setScene" }, { "key": "setCity" }],
            "hosted": []
        });
        assert!(write_state_snapshot_in(
            &dir,
            170,
            12,
            "os.widget.Weather",
            "weather",
            &mut weather_root
        ));

        // All 3 instances visible in flat registry
        let all = list_instances_in(&dir, false, None, None, None, None);
        assert_eq!(all.len(), 3);

        // Filtering by os.widget.Weather returns BOTH embedded (p164) and standalone (p170)
        let weathers = list_instances_in(&dir, false, Some("os.widget.Weather"), None, None, None);
        assert_eq!(weathers.len(), 2);

        // Querying ambiguous entityId returns `ambiguous_target` with both candidates
        let amb = get_state_in(&dir, false, None, Some("os.widget.Weather"), None, None);
        assert_eq!(amb["ok"], false);
        assert_eq!(amb["error"], "ambiguous_target");
        assert_eq!(amb["candidates"].as_array().unwrap().len(), 2);

        // Querying exact instanceId returns the exact embedded Weather inside Hello
        let embedded = get_state_in(
            &dir,
            false,
            Some("p164:os.widget.Weather#1"),
            None,
            None,
            None,
        );
        assert_eq!(embedded["ok"], true);
        assert_eq!(embedded["state"]["city"], "上海");
        assert_eq!(embedded["hostInstanceId"], "p164:os.app.Hello#0");

        // Querying Hello by shortId returns root envelope with `hosted[]` intact
        let hello = get_state_in(&dir, false, None, Some("hello"), None, None);
        assert_eq!(hello["ok"], true);
        assert_eq!(hello["hosted"][0]["instanceId"], "p164:os.widget.Weather#1");

        // Mailbox roundtrip: background worker polls req.164.* and writes reply
        let dir_bg = dir.clone();
        let worker = std::thread::spawn(move || {
            for _ in 0..50 {
                let reqs = poll_incoming_requests_in(&dir_bg, 164);
                if let Some(req) = reqs.into_iter().next() {
                    let reply_path = req["replyPath"].as_str().unwrap();
                    let mut rep = json!({
                        "ok": true,
                        "instanceId": "os.widget.Weather#1",
                        "entityId": "os.widget.Weather",
                        "action": req["action"],
                        "changed": true,
                        "revision": 2,
                        "state": { "scene": "snow", "city": "东京", "temp": -2 }
                    });
                    assert!(write_control_reply_in(&dir_bg, reply_path, 164, 8, &mut rep));
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            panic!("worker never received control request");
        });

        let reply = send_control_in(
            &dir,
            false,
            &json!({
                "instanceId": "p164:os.widget.Weather#1",
                "action": "setCity",
                "payload": { "city": "东京" }
            }),
            999,
            1000,
        );
        worker.join().unwrap();
        assert_eq!(reply["ok"], true);
        assert_eq!(reply["instanceId"], "p164:os.widget.Weather#1");
        assert_eq!(reply["state"]["city"], "东京");

        let _ = fs::remove_dir_all(&dir);
    }
}
