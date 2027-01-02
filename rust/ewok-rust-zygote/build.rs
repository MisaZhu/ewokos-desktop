//! Compiles `csrc/rust_zygote_entry.c` for host (`cargo test`/`cargo run`)
//! builds. Cross-builds (`EWOK_DESK_EXTERNAL_LINK=1`) compile the entry shim
//! directly with the EwokOS / musl toolchain in `scripts/build-rust-app.sh`.

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=csrc/rust_zygote_entry.c");
    println!("cargo:rerun-if-env-changed=EWOK_DESK_EXTERNAL_LINK");

    if env::var_os("EWOK_DESK_EXTERNAL_LINK").is_some() {
        return;
    }

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let mut build = cc::Build::new();
    build
        .file(manifest_dir.join("csrc/rust_zygote_entry.c"))
        .define("EWOK_RUST_ZYGOTE_HOST_LIB", "1")
        .warnings(false);
    build.compile("ewok_rust_zygote_shim");
}
