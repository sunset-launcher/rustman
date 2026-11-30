fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(pacman_cli::app::run_pacman(&args));
}
