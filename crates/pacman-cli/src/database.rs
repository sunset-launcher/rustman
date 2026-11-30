//! `-D` / `--database` operation (`src/pacman/database.c`).

use alpm_rs::be_local::LocalDb;
use alpm_rs::be_sync::SyncDb;
use alpm_rs::package::PkgReason;

use crate::app::CliOpts;
use crate::conf::PacmanConfig;

pub fn run(cfg: &PacmanConfig, opts: &CliOpts) -> Result<(), String> {
    let mut local = LocalDb::load(&cfg.local_dir()).map_err(|e| e.to_string())?;
    if opts.check > 0 {
        let errs = local.validate();
        for e in &errs {
            eprintln!("{e}");
        }
        if opts.check >= 2 {
            let repos = cfg.db_repos();
            let sync_dbs = SyncDb::load_all(&cfg.sync_dir(), &repos, ".db", None)
                .map_err(|e| e.to_string())?;
            for db in &sync_dbs {
                println!(
                    "checked sync database '{}' ({} packages)",
                    db.name,
                    db.packages.len()
                );
            }
        }
        return if errs.is_empty() {
            Ok(())
        } else {
            Err("database validation failed".into())
        };
    }

    let reason = if opts.asdeps {
        PkgReason::Depend
    } else if opts.asexplicit {
        PkgReason::Explicit
    } else {
        return Err("no database operation specified (use --asdeps, --asexplicit, or -k)".into());
    };

    if opts.targets.is_empty() {
        return Err("no targets specified".into());
    }
    for t in &opts.targets {
        if !local.set_reason(t, reason).map_err(|e| e.to_string())? {
            return Err(format!("could not find package '{t}' in local database"));
        }
        if !opts.quiet {
            let label = match reason {
                PkgReason::Explicit => "explicitly installed",
                PkgReason::Depend => "installed as a dependency",
            };
            println!("{t}: install reason has been set to '{label}'");
        }
    }
    Ok(())
}
