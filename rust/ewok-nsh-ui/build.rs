//! Build script for `ewok-nsh-ui`.
//!
//! - When `EWOK_DESK_EXTERNAL_LINK=1` (cross-building for EwokOS or Unkernel/Linux
//!   via `scripts/build-rust-app.sh --mode nsh-ui`), no C compilation happens here.
//! - On host builds (`cargo test` / `cargo run`), compiles `csrc/ewok_dui_shim.c`
//!   together with POSIX `libdui` so pure-Rust NSH UI apps can run directly
//!   against `deskd_host`.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=EWOK_DESK_EXTERNAL_LINK");
    println!("cargo:rerun-if-changed=csrc/ewok_dui_shim.c");

    if env::var("EWOK_DESK_EXTERNAL_LINK").as_deref() == Ok("1") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("ewok-nsh-ui must live under <repo>/rust/ewok-nsh-ui");

    let libs_dir = repo_root.join("libs");
    let sources = [
        manifest_dir.join("csrc/ewok_dui_shim.c"),
        libs_dir.join("libdui/src/dui_draw.c"),
        libs_dir.join("libdui/src/dui_font.c"),
        libs_dir.join("libdui/src/posix/dui_font_posix.c"),
    ];

    for src in &sources {
        println!("cargo:rerun-if-changed={}", src.display());
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let ar = env::var("AR").unwrap_or_else(|_| "ar".to_string());

    let includes = [
        libs_dir.join("protocol/include"),
        libs_dir.join("protocol/include/desk"),
        libs_dir.join("platform/include"),
        libs_dir.join("libdui/include"),
    ];

    let mut objs = Vec::with_capacity(sources.len());
    for (idx, src) in sources.iter().enumerate() {
        let obj = out_dir.join(format!("dui_{idx}.o"));
        let mut cmd = Command::new(&cc);
        cmd.args([
            "-std=gnu11",
            "-O2",
            "-Wall",
            "-Wextra",
            "-Wno-unused-parameter",
            "-Wno-sign-compare",
            "-c",
        ]);
        for inc in &includes {
            cmd.arg(format!("-I{}", inc.display()));
        }
        cmd.arg(src).arg("-o").arg(&obj);
        let status = cmd
            .status()
            .unwrap_or_else(|e| panic!("failed to spawn `{cc}` for {}: {e}", src.display()));
        assert!(status.success(), "`{cc}` failed compiling {}", src.display());
        objs.push(obj);
    }

    let archive = out_dir.join("libewok_nsh_ui_c.a");
    let mut ar_cmd = Command::new(&ar);
    ar_cmd.arg("rcs").arg(&archive);
    for obj in &objs {
        ar_cmd.arg(obj);
    }
    let status = ar_cmd
        .status()
        .unwrap_or_else(|e| panic!("failed to spawn `{ar}`: {e}"));
    assert!(status.success(), "`{ar}` failed building libewok_nsh_ui_c.a");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=ewok_nsh_ui_c");
}
