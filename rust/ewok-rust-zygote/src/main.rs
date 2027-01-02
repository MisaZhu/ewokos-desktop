//! Host binary wrapper for `ewok-rust-zygote`.

fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(ewok_rust_zygote::run(&args));
}
