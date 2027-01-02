//! Host binary entrypoint for `rust-service-demo`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(rust_service_demo::run(&args));
}
