//! Host binary entrypoint for `rust-paint-demo`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(rust_paint_demo::run(&args));
}
