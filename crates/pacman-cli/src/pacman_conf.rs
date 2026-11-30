//! `pacman-conf` — query `pacman.conf` / `rustman.conf` directives (`src/pacman/pacman-conf.c`).

use std::path::PathBuf;

use alpm_rs::db::db_usage;
use alpm_rs::signing::siglevel;

use crate::conf::{ConfigOverrides, PacmanConfig, RepoSection};

pub fn run_pacman_conf(args: &[String]) -> i32 {
    let mut config_file: Option<PathBuf> = None;
    let mut rootdir: Option<PathBuf> = None;
    let mut sysroot: Option<PathBuf> = None;
    let mut repo_name: Option<String> = None;
    let mut repo_list = false;
    let mut verbose = false;
    let mut directives: Vec<String> = Vec::new();

    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        match arg.as_str() {
            "-h" | "--help" => {
                println!("rustman-conf - query rustman configuration file (rustman.conf)");
                println!("usage:  rustman-conf [options] [<directive>...]");
                println!("        rustman-conf (--repo-list|--help|--version)");
                println!("options:");
                println!("  -c, --config=<path>  set an alternate configuration file");
                println!("  -R, --rootdir=<path> set an alternate installation root");
                println!("  -S, --sysroot=<path> set an alternate system root");
                println!("  -r, --repo=<remote>  query options for a specific repo");
                println!("  -v, --verbose        always show directive names");
                println!("  -l, --repo-list      list configured repositories");
                println!("  -h, --help           display this help information");
                println!("  -V, --version        display version information");
                return 0;
            }
            "-V" | "--version" => {
                println!("rustman-conf (rustman) v{}", env!("CARGO_PKG_VERSION"));
                return 0;
            }
            "-l" | "--repo-list" => repo_list = true,
            "-v" | "--verbose" => verbose = true,
            "-c" | "--config" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("error: option '{arg}' requires an argument");
                    return 1;
                };
                config_file = Some(PathBuf::from(v));
            }
            "-R" | "--rootdir" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("error: option '{arg}' requires an argument");
                    return 1;
                };
                rootdir = Some(PathBuf::from(v));
            }
            "-S" | "--sysroot" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("error: option '{arg}' requires an argument");
                    return 1;
                };
                sysroot = Some(PathBuf::from(v));
            }
            "-r" | "--repo" => {
                i += 1;
                let Some(v) = args.get(i) else {
                    eprintln!("error: option '{arg}' requires an argument");
                    return 1;
                };
                repo_name = Some(v.clone());
            }
            s if s.starts_with("--config=") => {
                config_file = Some(PathBuf::from(&s["--config=".len()..]));
            }
            s if s.starts_with("--rootdir=") => {
                rootdir = Some(PathBuf::from(&s["--rootdir=".len()..]));
            }
            s if s.starts_with("--sysroot=") => {
                sysroot = Some(PathBuf::from(&s["--sysroot=".len()..]));
            }
            s if s.starts_with("--repo=") => {
                repo_name = Some(s["--repo=".len()..].to_string());
            }
            s if s.starts_with('-') => {
                eprintln!("error: unrecognized option '{s}'");
                return 1;
            }
            other => directives.push(other.to_string()),
        }
        i += 1;
    }

    let ov = ConfigOverrides {
        root_dir: rootdir,
        sysroot,
        ..Default::default()
    };
    let cfg = match PacmanConfig::load(config_file.as_deref(), &ov) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error parsing config: {e}");
            return 1;
        }
    };

    if repo_list {
        for r in &cfg.repos {
            if repo_name.as_deref().map_or(true, |rn| rn == r.name) {
                println!("{}", r.name);
            }
        }
        return 0;
    }

    if let Some(rn) = &repo_name {
        let Some(repo) = cfg.repos.iter().find(|r| &r.name == rn) else {
            eprintln!("error: repo '{rn}' not configured");
            return 1;
        };
        if directives.is_empty() {
            dump_repo(repo, verbose);
        } else {
            for d in &directives {
                if !show_repo_directive(repo, d, verbose) {
                    eprintln!("warning: unknown directive '{d}'");
                    return 1;
                }
            }
        }
        return 0;
    }

    if directives.is_empty() {
        dump_all(&cfg, verbose);
        return 0;
    }

    let sep = if directives.len() > 1 {
        verbose = true;
        '\n'
    } else {
        '\n'
    };
    let _ = sep;
    for d in &directives {
        if !show_global_directive(&cfg, d, verbose) {
            eprintln!("warning: unknown directive '{d}'");
            return 1;
        }
    }
    0
}

fn show_str(directive: &str, val: &str, verbose: bool) {
    if verbose {
        println!("{directive} = {val}");
    } else {
        println!("{val}");
    }
}

fn show_bool(directive: &str, val: bool) {
    if val {
        println!("{directive}");
    }
}

fn siglevel_tokens(level: u32, pkg_only: bool) -> Vec<&'static str> {
    let mut out = Vec::new();
    if level & siglevel::USE_DEFAULT != 0 {
        return out;
    }
    if level & siglevel::PACKAGE != 0 {
        out.push(if level & siglevel::PACKAGE_OPTIONAL != 0 {
            "PackageOptional"
        } else {
            "PackageRequired"
        });
        out.push(if level & siglevel::PACKAGE_UNKNOWN_OK != 0 {
            "PackageTrustAll"
        } else {
            "PackageTrustedOnly"
        });
    } else {
        out.push("PackageNever");
    }
    if !pkg_only {
        if level & siglevel::DATABASE != 0 {
            out.push(if level & siglevel::DATABASE_OPTIONAL != 0 {
                "DatabaseOptional"
            } else {
                "DatabaseRequired"
            });
            out.push(if level & siglevel::DATABASE_UNKNOWN_OK != 0 {
                "DatabaseTrustAll"
            } else {
                "DatabaseTrustedOnly"
            });
        } else {
            out.push("DatabaseNever");
        }
    }
    out
}

fn usage_tokens(usage: u32) -> Vec<&'static str> {
    if usage == db_usage::ALL {
        return vec!["All"];
    }
    let mut out = Vec::new();
    if usage & db_usage::SYNC != 0 {
        out.push("Sync");
    }
    if usage & db_usage::SEARCH != 0 {
        out.push("Search");
    }
    if usage & db_usage::INSTALL != 0 {
        out.push("Install");
    }
    if usage & db_usage::UPGRADE != 0 {
        out.push("Upgrade");
    }
    out
}

fn dump_repo(repo: &RepoSection, verbose: bool) {
    for u in usage_tokens(repo.usage) {
        show_str("Usage", u, verbose);
    }
    for s in siglevel_tokens(repo.siglevel, false) {
        show_str("SigLevel", s, verbose);
    }
    for cs in &repo.cache_servers {
        show_str("CacheServer", cs, verbose);
    }
    for s in &repo.servers {
        show_str("Server", s, verbose);
    }
}

fn show_repo_directive(repo: &RepoSection, dir: &str, verbose: bool) -> bool {
    match dir.to_ascii_lowercase().as_str() {
        "usage" => {
            for u in usage_tokens(repo.usage) {
                show_str("Usage", u, verbose);
            }
        }
        "siglevel" => {
            for s in siglevel_tokens(repo.siglevel, false) {
                show_str("SigLevel", s, verbose);
            }
        }
        "server" => {
            for s in &repo.servers {
                show_str("Server", s, verbose);
            }
        }
        "cacheserver" => {
            for s in &repo.cache_servers {
                show_str("CacheServer", s, verbose);
            }
        }
        _ => return false,
    }
    true
}

fn dump_all(cfg: &PacmanConfig, verbose: bool) {
    println!("[options]");
    show_str("RootDir", &cfg.root_dir.to_string_lossy(), verbose);
    show_str("DBPath", &cfg.db_path.to_string_lossy(), verbose);
    for d in &cfg.cache_dirs {
        show_str("CacheDir", &d.to_string_lossy(), verbose);
    }
    for d in &cfg.hook_dirs {
        show_str("HookDir", &d.to_string_lossy(), verbose);
    }
    show_str("GPGDir", &cfg.gpg_dir.to_string_lossy(), verbose);
    show_str("LogFile", &cfg.log_file.to_string_lossy(), verbose);
    if let Some(init) = &cfg.init_system {
        show_str("InitSystem", init, verbose);
    }
    for a in &cfg.assume_installed {
        show_str("AssumeInstalled", a, verbose);
    }
    for p in &cfg.hold_pkg {
        show_str("HoldPkg", p, verbose);
    }
    for p in &cfg.ignore_pkg {
        show_str("IgnorePkg", p, verbose);
    }
    for g in &cfg.ignore_group {
        show_str("IgnoreGroup", g, verbose);
    }
    for p in &cfg.no_upgrade {
        show_str("NoUpgrade", p, verbose);
    }
    for p in &cfg.no_extract {
        show_str("NoExtract", p, verbose);
    }
    for a in &cfg.architectures {
        show_str("Architecture", a, verbose);
    }
    if let Some(xc) = &cfg.xfer_command {
        show_str("XferCommand", xc, verbose);
    }
    show_bool("UseSyslog", cfg.usesyslog);
    show_bool("Color", cfg.color);
    show_bool("CheckSpace", cfg.checkspace);
    show_bool("VerbosePkgLists", cfg.verbose_pkg_lists);
    show_bool("DisableDownloadTimeout", cfg.disable_dl_timeout);
    show_bool("ILoveCandy", cfg.chomp);
    show_bool("NoProgressBar", cfg.noprogressbar);
    show_str(
        "ParallelDownloads",
        &cfg.parallel_downloads.to_string(),
        verbose,
    );
    if cfg.clean_method.keep_installed {
        show_str("CleanMethod", "KeepInstalled", verbose);
    }
    if cfg.clean_method.keep_current {
        show_str("CleanMethod", "KeepCurrent", verbose);
    }
    for s in siglevel_tokens(cfg.siglevel, false) {
        show_str("SigLevel", s, verbose);
    }
    for s in siglevel_tokens(cfg.local_file_siglevel, true) {
        show_str("LocalFileSigLevel", s, verbose);
    }
    for s in siglevel_tokens(cfg.remote_file_siglevel, true) {
        show_str("RemoteFileSigLevel", s, verbose);
    }

    for r in &cfg.repos {
        println!("[{}]", r.name);
        dump_repo(r, verbose);
    }
}

fn show_global_directive(cfg: &PacmanConfig, dir: &str, verbose: bool) -> bool {
    match dir.to_ascii_lowercase().as_str() {
        "rootdir" => show_str("RootDir", &cfg.root_dir.to_string_lossy(), verbose),
        "dbpath" => show_str("DBPath", &cfg.db_path.to_string_lossy(), verbose),
        "cachedir" => {
            for d in &cfg.cache_dirs {
                show_str("CacheDir", &d.to_string_lossy(), verbose);
            }
        }
        "hookdir" => {
            for d in &cfg.hook_dirs {
                show_str("HookDir", &d.to_string_lossy(), verbose);
            }
        }
        "gpgdir" => show_str("GPGDir", &cfg.gpg_dir.to_string_lossy(), verbose),
        "logfile" => show_str("LogFile", &cfg.log_file.to_string_lossy(), verbose),
        "architecture" => {
            for a in &cfg.architectures {
                show_str("Architecture", a, verbose);
            }
        }
        "initsystem" => {
            if let Some(init) = &cfg.init_system {
                show_str("InitSystem", init, verbose);
            }
        }
        "assumeinstalled" => {
            for a in &cfg.assume_installed {
                show_str("AssumeInstalled", a, verbose);
            }
        }
        "holdpkg" => {
            if let Some(init) = &cfg.init_system {
        show_str("InitSystem", init, verbose);
    }
    for a in &cfg.assume_installed {
        show_str("AssumeInstalled", a, verbose);
    }
    for p in &cfg.hold_pkg {
                show_str("HoldPkg", p, verbose);
            }
        }
        "ignorepkg" => {
            for p in &cfg.ignore_pkg {
                show_str("IgnorePkg", p, verbose);
            }
        }
        "ignoregroup" => {
            for g in &cfg.ignore_group {
                show_str("IgnoreGroup", g, verbose);
            }
        }
        "noupgrade" => {
            for p in &cfg.no_upgrade {
                show_str("NoUpgrade", p, verbose);
            }
        }
        "noextract" => {
            for p in &cfg.no_extract {
                show_str("NoExtract", p, verbose);
            }
        }
        "paralleldownloads" => {
            show_str(
                "ParallelDownloads",
                &cfg.parallel_downloads.to_string(),
                verbose,
            );
        }
        "color" => show_bool("Color", cfg.color),
        "checkspace" => show_bool("CheckSpace", cfg.checkspace),
        "verbosepkglists" => show_bool("VerbosePkgLists", cfg.verbose_pkg_lists),
        "ilovecandy" => show_bool("ILoveCandy", cfg.chomp),
        _ => return false,
    }
    true
}
