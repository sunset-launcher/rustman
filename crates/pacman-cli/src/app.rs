//! Main `pacman` / `rustman` CLI option parser and command dispatcher (`src/pacman/pacman.c`).

use std::path::PathBuf;

use alpm_rs::dload::DownloadConfig;
use alpm_rs::package::Package;
use alpm_rs::sync::{AssumeInstalled, TransactionPlan};
use alpm_rs::trans::{TransContext, TransOptions};

use crate::color::ColorStrings;
use crate::conf::{ConfigOverrides, PacmanConfig};
use crate::{database, deptest, files, query, remove, sync, upgrade};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Sync,
    Query,
    Remove,
    Upgrade,
    Database,
    Files,
    Deptest,
}

#[derive(Clone, Debug, Default)]
pub struct CliOpts {
    pub op: Option<Op>,
    pub help: bool,
    pub version: bool,

    // Global
    pub root: Option<PathBuf>,
    pub sysroot: Option<PathBuf>,
    pub dbpath: Option<PathBuf>,
    pub cachedirs: Vec<PathBuf>,
    pub hookdirs: Vec<PathBuf>,
    pub gpgdir: Option<PathBuf>,
    pub config_file: Option<PathBuf>,
    pub logfile: Option<PathBuf>,
    pub arch: Option<String>,
    pub color: Option<bool>,
    pub verbose: bool,
    pub quiet: bool,
    pub noconfirm: bool,
    pub confirm: bool,
    pub noprogressbar: bool,
    pub disable_dl_timeout: bool,

    // Sync / Upgrade / Remove shared
    pub refresh: u8,
    pub sysupgrade: u8,
    pub clean: u8,
    pub search: bool,
    pub info: u8,
    pub list: bool,
    pub groups: u8,
    pub downloadonly: bool,
    pub needed: bool,
    pub nodeps: u8,
    pub dbonly: bool,
    pub noscriptlet: bool,
    pub print_only: bool,
    pub print_format: Option<String>,
    pub asdeps: bool,
    pub asexplicit: bool,
    pub ignore_pkgs: Vec<String>,
    pub ignore_groups: Vec<String>,
    pub overwrite_globs: Vec<String>,
    pub assume_installed: Vec<AssumeInstalled>,

    // Query
    pub changelog: bool,
    pub explicit: bool,
    pub deps: bool,
    pub foreign: bool,
    pub native: bool,
    pub unrequired: u8,
    pub upgrades: bool,
    pub owns: bool,
    pub file_pkg: bool,
    pub check: u8,

    // Remove
    pub cascade: bool,
    pub recursive: u8,
    pub nosave: bool,
    pub unneeded: bool,

    // Files
    pub regex: bool,
    pub machinereadable: bool,

    pub targets: Vec<String>,
}

fn atty_stdout() -> bool {
    unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 }
}

pub fn parse_args(args: &[String]) -> Result<CliOpts, String> {
    let mut o = CliOpts::default();
    let mut i = 0usize;
    let mut double_dash = false;

    let set_op = |o: &mut CliOpts, new_op: Op| -> Result<(), String> {
        if let Some(prev) = o.op {
            if prev != new_op {
                return Err("only one operation may be used at a time".into());
            }
        }
        o.op = Some(new_op);
        Ok(())
    };

    while i < args.len() {
        let arg = &args[i];
        if double_dash || !arg.starts_with('-') || arg == "-" {
            o.targets.push(arg.clone());
            i += 1;
            continue;
        }
        if arg == "--" {
            double_dash = true;
            i += 1;
            continue;
        }

        if let Some(long) = arg.strip_prefix("--") {
            let (key, inline_val) = match long.split_once('=') {
                Some((k, v)) => (k, Some(v.to_string())),
                None => (long, None),
            };
            let take_val = |idx: &mut usize| -> Result<String, String> {
                if let Some(v) = &inline_val {
                    return Ok(v.clone());
                }
                *idx += 1;
                args.get(*idx)
                    .cloned()
                    .ok_or_else(|| format!("option '--{key}' requires an argument"))
            };

            match key {
                "sync" => set_op(&mut o, Op::Sync)?,
                "query" => set_op(&mut o, Op::Query)?,
                "remove" => set_op(&mut o, Op::Remove)?,
                "upgrade" => set_op(&mut o, Op::Upgrade)?,
                "database" => set_op(&mut o, Op::Database)?,
                "files" => set_op(&mut o, Op::Files)?,
                "deptest" => set_op(&mut o, Op::Deptest)?,
                "help" => o.help = true,
                "version" => o.version = true,
                "root" => o.root = Some(PathBuf::from(take_val(&mut i)?)),
                "sysroot" => o.sysroot = Some(PathBuf::from(take_val(&mut i)?)),
                "dbpath" => o.dbpath = Some(PathBuf::from(take_val(&mut i)?)),
                "cachedir" => o.cachedirs.push(PathBuf::from(take_val(&mut i)?)),
                "hookdir" => o.hookdirs.push(PathBuf::from(take_val(&mut i)?)),
                "gpgdir" => o.gpgdir = Some(PathBuf::from(take_val(&mut i)?)),
                "config" => o.config_file = Some(PathBuf::from(take_val(&mut i)?)),
                "logfile" => o.logfile = Some(PathBuf::from(take_val(&mut i)?)),
                "arch" => o.arch = Some(take_val(&mut i)?),
                "color" => {
                    let v = take_val(&mut i)?;
                    match v.as_str() {
                        "always" => o.color = Some(true),
                        "never" => o.color = Some(false),
                        "auto" => o.color = Some(atty_stdout()),
                        _ => return Err(format!("invalid argument '{v}' for --color")),
                    }
                }
                "verbose" => o.verbose = true,
                "quiet" => o.quiet = true,
                "noconfirm" => o.noconfirm = true,
                "confirm" => {
                    o.confirm = true;
                    o.noconfirm = false;
                }
                "noprogressbar" => o.noprogressbar = true,
                "disable-download-timeout" => o.disable_dl_timeout = true,
                "refresh" => o.refresh = o.refresh.saturating_add(1),
                "sysupgrade" => o.sysupgrade = o.sysupgrade.saturating_add(1),
                "clean" => o.clean = o.clean.saturating_add(1),
                "search" => o.search = true,
                "info" => o.info = o.info.saturating_add(1),
                "list" => o.list = true,
                "groups" => o.groups = o.groups.saturating_add(1),
                "downloadonly" => o.downloadonly = true,
                "needed" => o.needed = true,
                "nodeps" => o.nodeps = o.nodeps.saturating_add(1),
                "dbonly" => o.dbonly = true,
                "noscriptlet" => o.noscriptlet = true,
                "print" => o.print_only = true,
                "print-format" => o.print_format = Some(take_val(&mut i)?),
                "asdeps" => o.asdeps = true,
                "asexplicit" => o.asexplicit = true,
                "ignore" => {
                    for item in take_val(&mut i)?.split(',') {
                        if !item.is_empty() {
                            o.ignore_pkgs.push(item.to_string());
                        }
                    }
                }
                "ignoregroup" => {
                    for item in take_val(&mut i)?.split(',') {
                        if !item.is_empty() {
                            o.ignore_groups.push(item.to_string());
                        }
                    }
                }
                "overwrite" => {
                    for item in take_val(&mut i)?.split(',') {
                        if !item.is_empty() {
                            o.overwrite_globs.push(item.to_string());
                        }
                    }
                }
                "assume-installed" => {
                    o.assume_installed
                        .push(AssumeInstalled::parse(&take_val(&mut i)?));
                }
                "changelog" => o.changelog = true,
                "explicit" => o.explicit = true,
                "deps" => o.deps = true,
                "foreign" => o.foreign = true,
                "native" => o.native = true,
                "unrequired" => o.unrequired = o.unrequired.saturating_add(1),
                "upgrades" => o.upgrades = true,
                "owns" => o.owns = true,
                "file" => o.file_pkg = true,
                "check" => o.check = o.check.saturating_add(1),
                "cascade" => o.cascade = true,
                "recursive" => o.recursive = o.recursive.saturating_add(1),
                "nosave" => o.nosave = true,
                "unneeded" => o.unneeded = true,
                "regex" => o.regex = true,
                "machinereadable" => o.machinereadable = true,
                "debug" | "disable-sandbox" | "disable-sandbox-filesystem"
                | "disable-sandbox-syscalls" => {}
                other => return Err(format!("unrecognized option '--{other}'")),
            }
            i += 1;
            continue;
        }

        let shorts: Vec<char> = arg[1..].chars().collect();
        for (idx, &ch) in shorts.iter().enumerate() {
            let take_short_val = |cur_i: &mut usize| -> Result<String, String> {
                if idx + 1 < shorts.len() {
                    return Err(format!(
                        "option '-{ch}' requires a separate argument when bundled"
                    ));
                }
                *cur_i += 1;
                args.get(*cur_i)
                    .cloned()
                    .ok_or_else(|| format!("option '-{ch}' requires an argument"))
            };
            match ch {
                'S' => set_op(&mut o, Op::Sync)?,
                'Q' => set_op(&mut o, Op::Query)?,
                'R' => set_op(&mut o, Op::Remove)?,
                'U' => set_op(&mut o, Op::Upgrade)?,
                'D' => set_op(&mut o, Op::Database)?,
                'F' => set_op(&mut o, Op::Files)?,
                'T' => set_op(&mut o, Op::Deptest)?,
                'h' => o.help = true,
                'V' => o.version = true,
                'v' => o.verbose = true,
                'q' => o.quiet = true,
                'y' => o.refresh = o.refresh.saturating_add(1),
                'u' => {
                    o.sysupgrade = o.sysupgrade.saturating_add(1);
                    o.upgrades = true;
                    o.unneeded = true;
                }
                'c' => {
                    o.clean = o.clean.saturating_add(1);
                    o.cascade = true;
                    o.changelog = true;
                }
                's' => {
                    o.search = true;
                    o.recursive = o.recursive.saturating_add(1);
                }
                'i' => o.info = o.info.saturating_add(1),
                'l' => o.list = true,
                'g' => o.groups = o.groups.saturating_add(1),
                'w' => o.downloadonly = true,
                'd' => {
                    o.nodeps = o.nodeps.saturating_add(1);
                    o.deps = true;
                }
                'p' => {
                    o.print_only = true;
                    o.file_pkg = true;
                }
                'e' => o.explicit = true,
                'm' => o.foreign = true,
                'n' => {
                    o.native = true;
                    o.nosave = true;
                }
                't' => o.unrequired = o.unrequired.saturating_add(1),
                'o' => o.owns = true,
                'k' => o.check = o.check.saturating_add(1),
                'x' => o.regex = true,
                'b' => o.dbpath = Some(PathBuf::from(take_short_val(&mut i)?)),
                'r' => o.root = Some(PathBuf::from(take_short_val(&mut i)?)),
                other => return Err(format!("invalid option '-{other}'")),
            }
        }
        i += 1;
    }

    Ok(o)
}

fn print_version() {
    println!();
    println!(
        " .--.                  Rustman v{} - alpm-rs v{}",
        env!("CARGO_PKG_VERSION"),
        alpm_rs::alpm_version()
    );
    println!("/ _.-' .-.  .-.  .-.   Oxide Linux native package manager written in Rust");
    println!("\\  '-. '-'  '-'  '-'");
    println!(" '--'");
    println!();
}

fn print_help(op: Option<Op>) {
    match op {
        None => {
            println!("usage:  rustman <operation> [...]");
            println!("operations:");
            println!("    rustman {{-h --help}}");
            println!("    rustman {{-V --version}}");
            println!("    rustman {{-D --database}} <options> <package(s)>");
            println!("    rustman {{-F --files}}    [options] [file(s)]");
            println!("    rustman {{-Q --query}}    [options] [package(s)]");
            println!("    rustman {{-R --remove}}   [options] <package(s)>");
            println!("    rustman {{-S --sync}}     [options] [package(s)]");
            println!("    rustman {{-T --deptest}}  [options] [package(s)]");
            println!("    rustman {{-U --upgrade}}  [options] <file(s)>");
        }
        Some(Op::Sync) => {
            println!("usage:  rustman {{-S --sync}} [options] [package(s)]");
            println!("  -c, --clean          remove old packages from cache (-cc for all)");
            println!("  -d, --nodeps         skip dependency checks");
            println!("  -g, --groups         view group members (-gg for all)");
            println!("  -i, --info           view package info (-ii for extended)");
            println!("  -l, --list <repo>    list packages in repository");
            println!("  -p, --print          print targets without performing operation");
            println!("  -q, --quiet          show less information");
            println!("  -s, --search <str>   search remote repositories");
            println!("  -u, --sysupgrade     upgrade installed packages (-uu allows downgrades)");
            println!("  -w, --downloadonly   download packages without installing");
            println!("  -y, --refresh        refresh package databases (-yy force)");
            println!("      --needed         do not reinstall up-to-date packages");
            println!("      --asdeps / --asexplicit / --overwrite <glob>");
        }
        Some(Op::Query) => {
            println!("usage:  rustman {{-Q --query}} [options] [package(s)]");
            println!("  -c, --changelog      view package changelog");
            println!("  -d, --deps           list dependency-installed packages");
            println!("  -e, --explicit       list explicitly installed packages");
            println!("  -g, --groups         view group members");
            println!("  -i, --info           view package info (-ii for backup files)");
            println!("  -k, --check          check package files (-kk for .MTREE full check)");
            println!("  -l, --list           list files owned by package");
            println!("  -m, --foreign        list foreign packages");
            println!("  -n, --native         list native packages");
            println!("  -o, --owns <file>    query package owning <file>");
            println!("  -p, --file <pkg>     query package file");
            println!("  -q, --quiet          show less information");
            println!("  -s, --search <str>   search local packages");
            println!("  -t, --unrequired     list unrequired packages (-tt ignores optdepends)");
            println!("  -u, --upgrades       list outdated packages");
        }
        Some(Op::Remove) => {
            println!("usage:  rustman {{-R --remove}} [options] <package(s)>");
            println!("  -c, --cascade        remove packages and dependents");
            println!("  -d, --nodeps         skip dependency checks");
            println!("  -n, --nosave         do not create .pacsave files");
            println!("  -p, --print          print targets without removing");
            println!("  -s, --recursive      remove unneeded deps (-ss includes explicit)");
            println!("  -u, --unneeded       remove unneeded packages");
        }
        Some(Op::Upgrade) => {
            println!("usage:  rustman {{-U --upgrade}} [options] <file(s)>");
            println!("  -d, --nodeps / -p, --print / -w, --downloadonly / --needed / --overwrite");
        }
        Some(Op::Database) => {
            println!("usage:  rustman {{-D --database}} <options> <package(s)>");
            println!("  --asdeps / --asexplicit / -k, --check (-kk checks sync dbs)");
        }
        Some(Op::Files) => {
            println!("usage:  rustman {{-F --files}} [options] [file(s)]");
            println!("  -l, --list / -q, --quiet / -x, --regex / -y, --refresh / --machinereadable");
        }
        Some(Op::Deptest) => {
            println!("usage:  rustman {{-T --deptest}} [options] [package(s)]");
        }
    }
}

pub fn print_targets_formatted(
    plan: &TransactionPlan,
    cfg: &PacmanConfig,
    fmt: Option<&str>,
) {
    let tpl = fmt.unwrap_or("%l");
    for rem in &plan.removals {
        println!("{}", format_target_line(tpl, rem, cfg));
    }
    for inst in &plan.installs {
        println!("{}", format_target_line(tpl, &inst.pkg, cfg));
    }
}

fn pkg_location(pkg: &Package, cfg: &PacmanConfig) -> String {
    match pkg.origin {
        alpm_rs::package::PkgFrom::SyncDb => {
            if !pkg.filename.is_empty() {
                if let Some(cached) = alpm_rs::dload::find_in_cachedirs(&cfg.cache_dirs, &pkg.filename) {
                    return format!("file://{}", cached.display());
                }
                if let Some(repo_name) = &pkg.origin_db {
                    if let Some(repo) = cfg.repos.iter().find(|r| &r.name == repo_name) {
                        if let Some(srv) = repo.servers.first() {
                            return format!("{}/{}", srv.trim_end_matches('/'), pkg.filename);
                        }
                    }
                }
            }
            format!("{}-{}", pkg.name, pkg.version)
        }
        alpm_rs::package::PkgFrom::File => pkg
            .origin_file
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| pkg.filename.clone()),
        alpm_rs::package::PkgFrom::LocalDb => format!("{}-{}", pkg.name, pkg.version),
    }
}

fn format_target_line(tpl: &str, pkg: &Package, cfg: &PacmanConfig) -> String {
    let join_list = |xs: &[String]| -> String {
        if xs.is_empty() {
            "None".to_string()
        } else {
            xs.join(" ")
        }
    };
    let size = if pkg.size > 0 { pkg.size } else { pkg.isize };
    tpl.replace("%a", &pkg.arch)
        .replace("%b", &alpm_rs::util::format_date_human(pkg.builddate))
        .replace("%d", &pkg.desc)
        .replace("%e", &pkg.base)
        .replace("%f", &pkg.filename)
        .replace("%g", &pkg.base64_sig)
        .replace("%h", &pkg.sha256sum)
        .replace("%l", &pkg_location(pkg, cfg))
        .replace("%n", &pkg.name)
        .replace("%p", &pkg.packager)
        .replace("%r", pkg.origin_db.as_deref().unwrap_or("local"))
        .replace("%s", &size.to_string())
        .replace("%u", &pkg.url)
        .replace("%v", &pkg.version)
        .replace("%C", &join_list(&pkg.checkdepends))
        .replace("%D", &join_list(&pkg.depends))
        .replace("%G", &join_list(&pkg.groups))
        .replace("%H", &join_list(&pkg.conflicts))
        .replace("%M", &join_list(&pkg.makedepends))
        .replace("%O", &join_list(&pkg.optdepends))
        .replace("%P", &join_list(&pkg.provides))
        .replace("%R", &join_list(&pkg.replaces))
        .replace("%L", &join_list(&pkg.licenses))
}

pub fn make_dl_config(cfg: &PacmanConfig) -> DownloadConfig {
    DownloadConfig {
        parallel_downloads: cfg.parallel_downloads,
        disable_dl_timeout: cfg.disable_dl_timeout,
        xfer_command: cfg.xfer_command.clone(),
        ..Default::default()
    }
}

pub fn make_trans_options(cfg: &PacmanConfig, opts: &CliOpts) -> TransOptions {
    let mut hook_dirs = cfg.hook_dirs.clone();
    hook_dirs.extend(opts.hookdirs.iter().cloned());
    TransOptions {
        dbonly: opts.dbonly,
        noscriptlet: opts.noscriptlet,
        nosave: opts.nosave,
        check_space: cfg.checkspace,
        overwrite_globs: opts.overwrite_globs.clone(),
        hook_dirs,
        quiet: opts.quiet,
    }
}

pub fn make_trans_context<'a>(
    cfg: &'a PacmanConfig,
    repos: &'a [alpm_rs::db::DbRepo],
    dl_cfg: &'a DownloadConfig,
    tx_opts: &'a TransOptions,
) -> TransContext<'a> {
    TransContext {
        root_dir: &cfg.root_dir,
        db_path: &cfg.db_path,
        cache_dirs: &cfg.cache_dirs,
        gpg_dir: &cfg.gpg_dir,
        log_file: &cfg.log_file,
        usesyslog: cfg.usesyslog,
        architectures: &cfg.architectures,
        no_upgrade: &cfg.no_upgrade,
        no_extract: &cfg.no_extract,
        repos,
        default_siglevel: cfg.siglevel,
        local_file_siglevel: cfg.local_file_siglevel,
        dl_cfg,
        opts: tx_opts,
    }
}

pub fn run_pacman(args: &[String]) -> i32 {
    let opts = match parse_args(args) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: {e}");
            return 1;
        }
    };

    if opts.version {
        print_version();
        return 0;
    }
    if opts.help || opts.op.is_none() {
        print_help(opts.op);
        return if opts.help { 0 } else { 1 };
    }

    let ov = ConfigOverrides {
        root_dir: opts.root.clone(),
        sysroot: opts.sysroot.clone(),
        db_path: opts.dbpath.clone(),
        cache_dirs: opts.cachedirs.clone(),
        hook_dirs: opts.hookdirs.clone(),
        gpg_dir: opts.gpgdir.clone(),
        log_file: opts.logfile.clone(),
        arch: opts.arch.clone(),
        color: opts.color,
        ignore_pkgs: opts.ignore_pkgs.clone(),
        ignore_groups: opts.ignore_groups.clone(),
        disable_dl_timeout: opts.disable_dl_timeout,
    };
    let cfg = match PacmanConfig::load(opts.config_file.as_deref(), &ov) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: failed to load config: {e}");
            return 1;
        }
    };
    let col = ColorStrings::new(cfg.color);

    let res = match opts.op.unwrap() {
        Op::Sync => sync::run(&cfg, &opts, &col),
        Op::Query => query::run(&cfg, &opts, &col),
        Op::Remove => remove::run(&cfg, &opts, &col),
        Op::Upgrade => upgrade::run(&cfg, &opts, &col),
        Op::Database => database::run(&cfg, &opts),
        Op::Files => files::run(&cfg, &opts, &col),
        Op::Deptest => return deptest::run(&cfg, &opts),
    };

    match res {
        Ok(()) => 0,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("{}error:{} {msg}", col.err, col.nocolor);
            }
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_bundled_and_long_flags() {
        let args: Vec<String> = ["-Syu", "--noconfirm", "--needed", "--color=never", "vim"]
            .into_iter()
            .map(String::from)
            .collect();
        let o = parse_args(&args).unwrap();
        assert_eq!(o.op, Some(Op::Sync));
        assert_eq!(o.refresh, 1);
        assert_eq!(o.sysupgrade, 1);
        assert!(o.noconfirm);
        assert!(o.needed);
        assert_eq!(o.color, Some(false));
        assert_eq!(o.targets, vec!["vim"]);
    }

    #[test]
    fn reject_two_ops() {
        let args: Vec<String> = ["-S", "-R"].into_iter().map(String::from).collect();
        assert!(parse_args(&args).is_err());
    }
}
