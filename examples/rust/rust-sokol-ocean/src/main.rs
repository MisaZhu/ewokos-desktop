fn main() {
    let args: Vec<String> = std::env::args().collect();
    std::process::exit(rust_sokol_ocean::run(&args));
}
