//! `/bin/rust-zygote` — Shared COW UI host and `libdl` plugin launcher for
//! ultra-thin `#![no_std]` Rust `.so` desktop applications.
//!
//! Architecture:
//! - One resident `/bin/rust-zygote --zygote` process holds the read-only
//!   `ewok-nsh-ui` + `nsh-core` + `nsh-base` + `libdui` + `.rodata` font metrics
//!   in memory ONCE (~4 MiB).
//! - Launching `/bin/rust-zygote /apps/<slug>/<slug>.so` either delegates to
//!   the live Zygote supervisor (for instant `< 5 ms` COW `fork()` sharing
//!   100% of read-only engine pages) or loads the `.so` directly in-process
//!   via `dlopen()` as a zero-config fallback.

#![allow(unsafe_code)]

mod host;
mod nsh_backend;

use std::ffi::{CStr, CString, c_char, c_void};
use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};

use ewok_rt::log;
use ewok_ui_abi::{EWOK_UI_ABI_VERSION, EWOK_UI_PLUGIN_ENTRY_SYMBOL, EwokUiPluginMainFn};

/// PID file written by `/bin/rust-zygote --zygote`.
pub const RUST_ZYGOTE_PID_PATH: &str = "/tmp/rust.zygote.pid";
/// Atomic dropbox queue directory watched by `/bin/rust-zygote --zygote`.
pub const RUST_ZYGOTE_QUEUE_DIR: &str = "/tmp/rust.zygote.d";

unsafe extern "C" {
    fn ewok_dl_open(path: *const c_char) -> *mut c_void;
    fn ewok_dl_sym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn ewok_dl_close(handle: *mut c_void) -> i32;
    fn ewok_dl_error() -> *const c_char;
    fn ewok_rust_zygote_wakeup(pid: i32);
}

fn read_zygote_pid() -> Option<u32> {
    let raw = fs::read_to_string(RUST_ZYGOTE_PID_PATH).ok()?;
    let pid = raw.split_whitespace().next()?.parse::<u32>().ok()?;
    (pid > 0).then_some(pid)
}

fn try_spawn_via_zygote(plugin_args: &[String]) -> bool {
    static SEQ: AtomicU32 = AtomicU32::new(1);

    let Some(zpid) = read_zygote_pid() else {
        return false;
    };
    if plugin_args.is_empty() {
        return false;
    }
    if plugin_args.iter().any(|a| {
        a.is_empty()
            || a.contains('\n')
            || a.contains('\r')
            || a.contains(' ')
            || a.contains('\t')
            || a == "--zygote"
    }) {
        return false;
    }
    let _ = fs::create_dir_all(RUST_ZYGOTE_QUEUE_DIR);
    let pid = std::process::id();
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let req_path = format!("{RUST_ZYGOTE_QUEUE_DIR}/r.{pid}.{seq}");
    let line = format!("{}\n", plugin_args.join(" "));
    if ewok_rt::fs_util::write_ready_file(&req_path, line.as_bytes()).is_err() {
        return false;
    }
    unsafe { ewok_rust_zygote_wakeup(zpid as i32) };
    true
}

/// Loads `so_path` via `dlopen` (`libdl` on EwokOS, POSIX `dlopen` on Linux/macOS)
/// and executes its exported `ewok_ui_plugin_main` symbol against [`host::HOST_V1`].
pub fn run_plugin_so(so_path: &str, extra_args: &[String]) -> i32 {
    let Ok(c_path) = CString::new(so_path) else {
        log::error("rust-zygote: invalid plugin path (interior NUL)");
        return 2;
    };
    let Ok(c_sym) = CString::new(EWOK_UI_PLUGIN_ENTRY_SYMBOL) else {
        return 2;
    };

    let handle = unsafe { ewok_dl_open(c_path.as_ptr()) };
    if handle.is_null() {
        let err = unsafe { CStr::from_ptr(ewok_dl_error()) }.to_string_lossy();
        log::error(&format!("rust-zygote: dlopen('{so_path}') failed: {err}"));
        return 1;
    }

    let sym = unsafe { ewok_dl_sym(handle, c_sym.as_ptr()) };
    if sym.is_null() {
        let err = unsafe { CStr::from_ptr(ewok_dl_error()) }.to_string_lossy();
        log::error(&format!(
            "rust-zygote: dlsym('{EWOK_UI_PLUGIN_ENTRY_SYMBOL}') in '{so_path}' failed: {err}"
        ));
        unsafe { ewok_dl_close(handle) };
        return 1;
    }

    let entry: EwokUiPluginMainFn = unsafe { std::mem::transmute(sym) };

    let mut c_args: Vec<CString> = Vec::with_capacity(extra_args.len() + 1);
    c_args.push(c_path);
    for a in extra_args {
        if let Ok(cs) = CString::new(a.as_str()) {
            c_args.push(cs);
        }
    }
    let ptrs: Vec<*const u8> = c_args.iter().map(|s| s.as_ptr().cast::<u8>()).collect();

    let rc = unsafe { entry(&host::HOST_V1, ptrs.len() as i32, ptrs.as_ptr()) };
    unsafe { ewok_dl_close(handle) };
    rc
}

/// CLI entrypoint invoked by `rust_zygote_entry.c` (on EwokOS/Unkernel) and
/// `src/main.rs` (on host).
pub fn run(args: &[String]) -> i32 {
    let mut direct = false;
    let mut positional: Vec<String> = Vec::new();

    for a in args.iter().skip(1) {
        match a.as_str() {
            "--direct" | "--no-zygote" => direct = true,
            "--list-abi" => {
                println!(
                    "ewok-rust-zygote abi_version={} struct_size={}",
                    EWOK_UI_ABI_VERSION, host::HOST_V1.struct_size
                );
                return 0;
            }
            "--help" | "-h" => {
                println!(
                    "Usage: rust-zygote [--zygote | --direct | --list-abi] <plugin.so> [args...]"
                );
                return 0;
            }
            _ => positional.push(a.clone()),
        }
    }

    let Some(so_path) = positional.first() else {
        log::error("rust-zygote: missing <plugin.so> path (try --help)");
        return 2;
    };

    if !direct && try_spawn_via_zygote(&positional) {
        return 0;
    }

    run_plugin_so(so_path, &positional[1..])
}

ewok_rt::entry!(run);

#[cfg(test)]
mod tests {
    use super::*;
    use ewok_ui_abi::{EwokUiTextStyle, EwokUiTree, EwokUiViewStyle, button_variant};

    #[test]
    fn host_vtable_satisfies_abi_v1_and_builds_declarative_tree() {
        assert!(host::HOST_V1.is_compatible());

        let mut builder = host::TreeBuilder::new();
        let tptr = (&mut builder as *mut host::TreeBuilder).cast::<EwokUiTree>();
        let page = EwokUiViewStyle::column();
        let txt = EwokUiTextStyle::body();
        unsafe {
            (host::HOST_V1.push_view)(tptr, &page);
            (host::HOST_V1.add_text)(tptr, b"Hello".as_ptr(), 5, &txt);
            (host::HOST_V1.add_button)(tptr, b"Click".as_ptr(), 5, button_variant::PRIMARY, 42);
            (host::HOST_V1.add_progress)(tptr, 75.0, 12.0, 0x38bdf8);
            (host::HOST_V1.add_switch)(tptr, b"Turbo".as_ptr(), 5, 1, 0x22c55e, 7);
            (host::HOST_V1.pop_view)(tptr);
        }
        let nodes = builder.finish();
        assert_eq!(nodes.len(), 1);
        match &nodes[0] {
            host::UiNode::View { children, .. } => assert_eq!(children.len(), 4),
            other => panic!("expected root View, got {other:?}"),
        }
    }
}
