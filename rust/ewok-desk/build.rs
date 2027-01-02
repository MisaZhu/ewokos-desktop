//! Build script for `ewok-desk`.
//!
//! - When `EWOK_DESK_EXTERNAL_LINK=1` (set by `scripts/build-rust-app.sh` for
//!   EwokOS AArch64 and Unkernel/Linux static musl cross-builds), this script
//!   emits no link directives because the outer build script compiles
//!   `csrc/ewok_desk_shim.c` with the target toolchain and links `libdesk.a` /
//!   `libplatform.a` / `libprotocol.a` directly.
//! - On host builds (`cargo test -p ewok-desk` or local host runs), it compiles
//!   `ewok_desk_shim.c` together with the POSIX `libdesk` C sources into a
//!   local static library so Rust apps & tests can talk directly to `deskd_host`.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=EWOK_DESK_EXTERNAL_LINK");
    println!("cargo:rerun-if-changed=csrc/ewok_desk_shim.c");

    if env::var("EWOK_DESK_EXTERNAL_LINK").as_deref() == Ok("1") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("ewok-desk must live under <repo>/rust/ewok-desk");

    let libs_dir = repo_root.join("libs");
    let sources = [
        manifest_dir.join("csrc/ewok_desk_shim.c"),
        libs_dir.join("protocol/src/desk_geometry.c"),
        libs_dir.join("protocol/src/desk_protocol.c"),
        libs_dir.join("platform/src/posix/platform_posix.c"),
        libs_dir.join("libdesk/src/client.c"),
        libs_dir.join("libdesk/src/posix/transport_posix.c"),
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
        libs_dir.join("libdesk/include"),
    ];

    let mut objs = Vec::with_capacity(sources.len());
    for (idx, src) in sources.iter().enumerate() {
        let obj = out_dir.join(format!("desk_{idx}.o"));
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
        assert!(
            status.success(),
            "`{cc}` failed compiling {}",
            src.display()
        );
        objs.push(obj);
    }

    let archive = out_dir.join("libewok_desk_c.a");
    let mut ar_cmd = Command::new(&ar);
    ar_cmd.arg("rcs").arg(&archive);
    for obj in &objs {
        ar_cmd.arg(obj);
    }
    let status = ar_cmd
        .status()
        .unwrap_or_else(|e| panic!("failed to spawn `{ar}`: {e}"));
    assert!(status.success(), "`{ar}` failed building libewok_desk_c.a");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=ewok_desk_c");
}
