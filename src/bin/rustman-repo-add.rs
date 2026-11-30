fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(pacman_cli::repo_add::run_repo_tool(&args, false));
}
