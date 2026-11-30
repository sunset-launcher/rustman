//! `-F` / `--files` operation (`src/pacman/files.c`).

use alpm_rs::be_sync::{find_sync_pkg, search_sync_files, SyncDb};
use alpm_rs::dload::sync_databases;

use crate::app::{make_dl_config, CliOpts};
use crate::color::ColorStrings;
use crate::conf::PacmanConfig;

pub fn run(cfg: &PacmanConfig, opts: &CliOpts, col: &ColorStrings) -> Result<(), String> {
    let repos = cfg.db_repos();
    let dl_cfg = make_dl_config(cfg);

    if opts.refresh > 0 {
        println!(
            "{}{}::{} Synchronizing package databases...",
            col.colon, col.title, col.nocolor
        );
        sync_databases(
            &cfg.sync_dir(),
            &repos,
            ".files",
            opts.refresh >= 2,
            &dl_cfg,
            None,
        )
        .map_err(|e| format!("failed to synchronize files databases ({e})"))?;
        if opts.targets.is_empty() {
            return Ok(());
        }
    }

    let files_dbs = SyncDb::load_all(&cfg.sync_dir(), &repos, ".files", Some(&cfg.gpg_dir))
        .map_err(|e| e.to_string())?;
    if opts.list {
        if opts.targets.is_empty() {
            for db in &files_dbs {
                for pkg in db.packages.values() {
                    for f in pkg.files.names() {
                        if opts.machinereadable {
                            println!("{}\0{}\0{}\0{f}", db.name, pkg.name, pkg.version);
                        } else if opts.quiet {
                            println!("{f}");
                        } else {
                            println!("{} {f}", pkg.name);
                        }
                    }
                }
            }
            return Ok(());
        }
        for t in &opts.targets {
            let pkg = find_sync_pkg(&files_dbs, t)
                .ok_or_else(|| format!("package '{t}' was not found"))?;
            let repo = pkg.origin_db.as_deref().unwrap_or("sync");
            for f in pkg.files.names() {
                if opts.machinereadable {
                    println!("{repo}\0{}\0{}\0{f}", pkg.name, pkg.version);
                } else if opts.quiet {
                    println!("{f}");
                } else {
                    println!("{} {f}", pkg.name);
                }
            }
        }
        return Ok(());
    }

    if opts.targets.is_empty() {
        return Err("no targets specified (use -h for help)".into());
    }
    let mut all_found = true;
    for q in &opts.targets {
        let exact_file = q.contains('/') && !opts.regex;
        let hits = search_sync_files(&files_dbs, q, opts.regex).map_err(|e| e.to_string())?;
        if hits.is_empty() {
            all_found = false;
            continue;
        }
        for (pkg, files) in hits {
            let repo = pkg.origin_db.as_deref().unwrap_or("sync");
            if opts.machinereadable {
                for f in files {
                    println!("{repo}\0{}\0{}\0{f}", pkg.name, pkg.version);
                }
            } else if opts.quiet {
                println!("{repo}/{}", pkg.name);
            } else if exact_file {
                for f in files {
                    println!(
                        "{f} is owned by {}{repo}/{}{} {}{}{}",
                        col.repo, col.nocolor, pkg.name, col.version, pkg.version, col.nocolor
                    );
                }
            } else {
                println!(
                    "{}{repo}/{}{} {}{}{}",
                    col.repo, col.nocolor, pkg.name, col.version, pkg.version, col.nocolor
                );
                for f in files {
                    println!("    {f}");
                }
            }
        }
    }
    if all_found {
        Ok(())
    } else {
        Err(String::new())
    }
}
