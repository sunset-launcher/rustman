//! `-Q` / `--query` operation (`src/pacman/query.c`).

use std::cmp::Ordering;
use std::path::Path;

use alpm_rs::be_local::LocalDb;
use alpm_rs::be_package::pkg_load;
use alpm_rs::be_sync::{find_sync_pkg, SyncDb};
use alpm_rs::package::{Package, PkgReason};
use alpm_rs::version::vercmp;

use crate::app::CliOpts;
use crate::check::{check_pkg_fast, check_pkg_full};
use crate::color::ColorStrings;
use crate::conf::PacmanConfig;
use crate::package::print_pkg_info;

pub fn run(cfg: &PacmanConfig, opts: &CliOpts, col: &ColorStrings) -> Result<(), String> {
    if opts.file_pkg {
        if opts.targets.is_empty() {
            return Err("no package files specified".into());
        }
        for t in &opts.targets {
            let info = pkg_load(Path::new(t)).map_err(|e| format!("{t}: {e}"))?;
            if opts.changelog {
                if let Some(cl) = &info.changelog {
                    print!("{cl}");
                }
            } else if opts.list {
                for f in info.pkg.files.names() {
                    if opts.quiet {
                        println!("/{f}");
                    } else {
                        println!("{} /{f}", info.pkg.name);
                    }
                }
            } else if opts.info > 0 {
                print_pkg_info(&info.pkg, false, opts.info, None, None, col);
            } else if opts.quiet {
                println!("{}", info.pkg.name);
            } else {
                println!("{} {}", info.pkg.name, info.pkg.version);
            }
        }
        return Ok(());
    }

    let local = LocalDb::load(&cfg.local_dir()).map_err(|e| e.to_string())?;
    let sync_dbs = if opts.foreign || opts.native || opts.upgrades {
        let repos = cfg.db_repos();
        SyncDb::load_all(&cfg.sync_dir(), &repos, ".db", None).unwrap_or_default()
    } else {
        Vec::new()
    };

    if opts.owns {
        if opts.targets.is_empty() {
            return Err("no path(s) specified".into());
        }
        let mut any_missing = false;
        for t in &opts.targets {
            if t.is_empty() {
                eprintln!("error: empty string passed to file owner query");
                any_missing = true;
                continue;
            }
            let is_dir_hint = t.len() > 1 && t.ends_with('/');
            let mut candidate = std::path::PathBuf::from(t);
            if std::fs::symlink_metadata(&candidate).is_err() && !t.contains('/') {
                if let Ok(path_env) = std::env::var("PATH") {
                    for dir in std::env::split_paths(&path_env) {
                        let p = dir.join(t);
                        if std::fs::symlink_metadata(&p).is_ok() {
                            candidate = p;
                            break;
                        }
                    }
                }
            }
            let mut rel = if let Ok(p) = candidate.canonicalize() {
                if let Ok(stripped) = p.strip_prefix(&cfg.root_dir) {
                    stripped.to_string_lossy().into_owned()
                } else {
                    candidate.to_string_lossy().trim_start_matches('/').to_string()
                }
            } else {
                candidate.to_string_lossy().trim_start_matches('/').to_string()
            };
            if is_dir_hint && !rel.ends_with('/') {
                rel.push('/');
            }
            let owners = local.find_owners(&rel);
            if owners.is_empty() {
                eprintln!("error: No package owns {t}");
                any_missing = true;
            } else {
                for o in owners {
                    if opts.quiet {
                        println!("{}", o.name);
                    } else {
                        println!("/{rel} is owned by {} {}", o.name, o.version);
                    }
                }
            }
        }
        return if any_missing { Err(String::new()) } else { Ok(()) };
    }

    if opts.search {
        let hits = local.search(&opts.targets).map_err(|e| e.to_string())?;
        if hits.is_empty() {
            return Err(String::new());
        }
        for pkg in hits {
            if opts.quiet {
                println!("{}", pkg.name);
            } else {
                let grp = if pkg.groups.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", pkg.groups.join(" "))
                };
                println!(
                    "{}local/{}{} {}{}{}{}",
                    col.repo,
                    col.nocolor,
                    pkg.name,
                    col.version,
                    pkg.version,
                    col.nocolor,
                    grp
                );
                println!("    {}", pkg.desc);
            }
        }
        return Ok(());
    }

    if opts.groups > 0 {
        if opts.targets.is_empty() {
            for pkg in local.packages.values() {
                for g in &pkg.groups {
                    println!("{g} {}", pkg.name);
                }
            }
        } else {
            for g in &opts.targets {
                let pkgs = local.find_group(g);
                if pkgs.is_empty() {
                    return Err(format!("group '{g}' was not found"));
                }
                for p in pkgs {
                    if opts.quiet {
                        println!("{}", p.name);
                    } else {
                        println!("{g} {}", p.name);
                    }
                }
            }
        }
        return Ok(());
    }

    let selected: Vec<&Package> = if opts.targets.is_empty() {
        local.packages.values().collect()
    } else {
        let mut out = Vec::new();
        for t in &opts.targets {
            let pkg = local
                .get(t)
                .ok_or_else(|| format!("package '{t}' was not found"))?;
            out.push(pkg);
        }
        out
    };

    let filtered: Vec<&Package> = selected
        .into_iter()
        .filter(|pkg| {
            if opts.explicit && pkg.reason != PkgReason::Explicit {
                return false;
            }
            if opts.deps && pkg.reason != PkgReason::Depend {
                return false;
            }
            if opts.foreign && find_sync_pkg(&sync_dbs, &pkg.name).is_some() {
                return false;
            }
            if opts.native && find_sync_pkg(&sync_dbs, &pkg.name).is_none() {
                return false;
            }
            if opts.unrequired > 0 && !local.is_required_by(pkg, opts.unrequired == 1).is_empty() {
                return false;
            }
            if opts.upgrades {
                let has_upgrade = find_sync_pkg(&sync_dbs, &pkg.name)
                    .is_some_and(|sp| vercmp(&sp.version, &pkg.version) == Ordering::Greater);
                if !has_upgrade {
                    return false;
                }
            }
            true
        })
        .collect();

    if opts.changelog {
        for pkg in filtered {
            if let Some(cl) = local.changelog_bytes(pkg) {
                print!("{cl}");
            } else {
                eprintln!("warning: {}: no changelog file", pkg.name);
            }
        }
        return Ok(());
    }

    if opts.info > 0 {
        for pkg in filtered {
            print_pkg_info(pkg, false, opts.info, Some(&cfg.root_dir), Some(&local), col);
        }
        return Ok(());
    }

    if opts.list {
        for pkg in filtered {
            for f in pkg.files.names() {
                if opts.quiet {
                    println!("/{f}");
                } else {
                    println!("{} /{f}", pkg.name);
                }
            }
        }
        return Ok(());
    }

    if opts.check > 0 {
        let mut ok_all = true;
        for pkg in filtered {
            let ok = if opts.check >= 2 {
                check_pkg_full(pkg, &local, &cfg.root_dir, &cfg.no_extract, opts.quiet)
            } else {
                check_pkg_fast(pkg, &cfg.root_dir, &cfg.no_extract, opts.quiet)
            };
            if !ok {
                ok_all = false;
            }
        }
        return if ok_all { Ok(()) } else { Err(String::new()) };
    }

    if opts.upgrades && filtered.is_empty() {
        return Err(String::new());
    }

    for pkg in filtered {
        if opts.quiet {
            println!("{}", pkg.name);
        } else if opts.upgrades {
            if let Some(sp) = find_sync_pkg(&sync_dbs, &pkg.name) {
                let is_ignored = cfg.ignore_pkg.iter().any(|p| p == &pkg.name)
                    || pkg.groups.iter().any(|g| cfg.ignore_group.iter().any(|ig| ig == g));
                let ign = if is_ignored { " [ignored]" } else { "" };
                println!(
                    "{} {}{}{} -> {}{}{}{}",
                    pkg.name, col.err, pkg.version, col.nocolor, col.version, sp.version, col.nocolor, ign
                );
            }
        } else {
            println!("{} {}", pkg.name, pkg.version);
        }
    }
    Ok(())
}
