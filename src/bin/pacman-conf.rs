fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(pacman_cli::pacman_conf::run_pacman_conf(&args));
}
