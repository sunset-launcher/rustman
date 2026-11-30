fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(pacman_cli::vercmp_cli::run_vercmp(&args));
}
