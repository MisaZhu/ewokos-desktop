//! Build script for `ewok-sokol`.
//!
//! - When `EWOK_SOKOL_EXTERNAL_LINK=1` (set by `scripts/build-rust-app.sh` for
//!   EwokOS AArch64 and Unkernel/Linux static musl cross-builds), this script
//!   emits no link directives because the outer script compiles
//!   `csrc/ewok_sokol_shim.c` with the target toolchain and links `libsokol.a`.
//! - On host builds (macOS / Linux), it compiles `libs/libsokol` with
//!   `SDESK_NATIVE_GPU` enabled and links the native Rust `wgpu` GPU backend
//!   (`libsdesk_gpu.a` — Apple Metal on macOS, Vulkan/GLES3 on Linux) so Rust
//!   apps run directly on the hardware GPU.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=EWOK_SOKOL_EXTERNAL_LINK");
    println!("cargo:rerun-if-changed=csrc/ewok_sokol_shim.c");

    if env::var("EWOK_SOKOL_EXTERNAL_LINK").as_deref() == Ok("1") {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("ewok-sokol must live under <repo>/rust/ewok-sokol");

    let sokol_dir = repo_root.join("libs/libsokol");
    let gpu_dir = sokol_dir.join("gpu");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let cc = env::var("CC").unwrap_or_else(|_| "cc".to_string());
    let ar = env::var("AR").unwrap_or_else(|_| "ar".to_string());
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();

    // Ensure the native wgpu GPU backend archive (`libsdesk_gpu.a`) is up to date.
    let gpu_out_dir = if target_os == "macos" {
        sokol_dir.join("build/sdesk-mac")
    } else {
        sokol_dir.join(format!("build/sdesk-{target_os}"))
    };
    let gpu_lib = gpu_out_dir.join("release/libsdesk_gpu.a");

    for dep in [
        gpu_dir.join("Cargo.toml"),
        gpu_dir.join("src/lib.rs"),
        gpu_dir.join("src/renderer.rs"),
        gpu_dir.join("src/pipeline.rs"),
        gpu_dir.join("src/resources.rs"),
        gpu_dir.join("src/cull.rs"),
        gpu_dir.join("src/scene.wgsl"),
        gpu_dir.join("src/cull.wgsl"),
    ] {
        println!("cargo:rerun-if-changed={}", dep.display());
    }

    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".to_string());
    let status = Command::new(&cargo)
        .args([
            "build",
            "--locked",
            "--release",
            "--manifest-path",
            gpu_dir.join("Cargo.toml").to_str().unwrap(),
            "--target-dir",
            gpu_out_dir.to_str().unwrap(),
        ])
        .status()
        .expect("failed to invoke cargo for sdesk-gpu");
    assert!(status.success(), "building libsokol/gpu (sdesk-gpu) failed");
    assert!(
        gpu_lib.exists(),
        "expected GPU archive at {}",
        gpu_lib.display()
    );

    // Compile libsokol core C sources + GPU bridge + ABI shim.
    let c_sources = [
        manifest_dir.join("csrc/ewok_sokol_shim.c"),
        sokol_dir.join("src/sokol_impl.c"),
        sokol_dir.join("src/sokol_desk.c"),
        sokol_dir.join("src/sokol_scene.c"),
        sokol_dir.join("src/sokol_matrix.c"),
        sokol_dir.join("src/sokol_world.c"),
        sokol_dir.join("src/sokol_pass.c"),
        sokol_dir.join("src/frame_cache.c"),
        sokol_dir.join("src/backends/backend_sw_neon.c"),
        sokol_dir.join("src/backends/backend_hw_probes.c"),
        sokol_dir.join("src/backends/backend_gpu.c"),
    ];
    for src in &c_sources {
        println!("cargo:rerun-if-changed={}", src.display());
    }
    println!(
        "cargo:rerun-if-changed={}",
        sokol_dir.join("include/sokol/sokol_scene.h").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        sokol_dir.join("include/sokol/sokol_desk.h").display()
    );

    let includes = [
        sokol_dir.join("include"),
        sokol_dir.join("src"),
        sokol_dir.join("third_party/sokol"),
    ];

    let mut objs = Vec::with_capacity(c_sources.len());
    for (idx, src) in c_sources.iter().enumerate() {
        let obj = out_dir.join(format!("sokol_{idx}.o"));
        let mut cmd = Command::new(&cc);
        cmd.args([
            "-std=gnu11",
            "-O2",
            "-DSDESK_NATIVE_GPU=1",
            "-DSOKOL_DUMMY_BACKEND=1",
            "-Wno-unused-parameter",
            "-c",
        ]);
        for inc in &includes {
            cmd.arg(format!("-I{}", inc.display()));
        }
        cmd.arg(src).arg("-o").arg(&obj);
        let st = cmd
            .status()
            .unwrap_or_else(|e| panic!("failed to run `{cc}` on {}: {e}", src.display()));
        assert!(st.success(), "`{cc}` failed compiling {}", src.display());
        objs.push(obj);
    }

    let archive = out_dir.join("libewok_sokol_c.a");
    let mut ar_cmd = Command::new(&ar);
    ar_cmd.arg("rcs").arg(&archive);
    for obj in &objs {
        ar_cmd.arg(obj);
    }
    let st = ar_cmd.status().expect("failed to run ar");
    assert!(st.success(), "`{ar}` failed building libewok_sokol_c.a");

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!(
        "cargo:rustc-link-search=native={}",
        gpu_out_dir.join("release").display()
    );
    println!("cargo:rustc-link-lib=static=ewok_sokol_c");
    println!("cargo:rustc-link-lib=static=sdesk_gpu");

    if target_os == "macos" {
        for fw in [
            "Metal",
            "QuartzCore",
            "CoreGraphics",
            "Foundation",
            "CoreFoundation",
        ] {
            println!("cargo:rustc-link-lib=framework={fw}");
        }
        println!("cargo:rustc-link-lib=objc");
        println!("cargo:rustc-link-lib=iconv");
    } else if target_os == "linux" {
        println!("cargo:rustc-link-lib=dl");
        println!("cargo:rustc-link-lib=pthread");
        println!("cargo:rustc-link-lib=m");
    }
}
