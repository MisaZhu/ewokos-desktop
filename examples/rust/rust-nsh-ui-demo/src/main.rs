//! Host / Linux CLI launcher for `rust-nsh-ui-demo`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(rust_nsh_ui_demo::run(&args));
}
