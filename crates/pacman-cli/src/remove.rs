//! `-R` / `--remove` operation (`src/pacman/remove.c`).

use alpm_rs::be_local::LocalDb;
use alpm_rs::sync::{resolve_remove, RemoveOptions, TransactionPlan};
use alpm_rs::trans::execute_transaction;

use crate::app::{make_dl_config, make_trans_context, make_trans_options, print_targets_formatted, CliOpts};
use crate::callback::{confirm_prompt, print_plan_summary, CliTransCallbacks};
use crate::color::ColorStrings;
use crate::conf::PacmanConfig;

pub fn run(cfg: &PacmanConfig, opts: &CliOpts, col: &ColorStrings) -> Result<(), String> {
    if opts.targets.is_empty() {
        return Err("no targets specified (use -h for help)".into());
    }
    let mut local = LocalDb::load(&cfg.local_dir()).map_err(|e| e.to_string())?;
    let rem_opts = RemoveOptions {
        cascade: opts.cascade,
        recursive: opts.recursive,
        unneeded: opts.unneeded,
        nodeps: opts.nodeps,
        hold_pkg: cfg.hold_pkg.clone(),
    };
    let (removals, warnings) =
        resolve_remove(&opts.targets, &local, &rem_opts).map_err(|e| e.to_string())?;
    for w in &warnings {
        eprintln!("{}warning:{} {w}", col.warn, col.nocolor);
    }
    if removals.is_empty() {
        println!(" there is nothing to do");
        return Ok(());
    }

    let mut plan = TransactionPlan {
        installs: Vec::new(),
        removals,
        warnings,
    };

    if opts.print_only {
        print_targets_formatted(&plan, cfg, opts.print_format.as_deref());
        return Ok(());
    }

    print_plan_summary(&plan, cfg.verbose_pkg_lists, col);

    if !confirm_prompt(
        col,
        "Do you want to remove these packages?",
        true,
        opts.noconfirm,
    ) {
        return Ok(());
    }

    let repos = cfg.db_repos();
    let dl_cfg = make_dl_config(cfg);
    let tx_opts = make_trans_options(cfg, opts);
    let ctx = make_trans_context(cfg, &repos, &dl_cfg, &tx_opts);
    let mut cb = CliTransCallbacks {
        quiet: opts.quiet,
        col,
    };
    execute_transaction(&ctx, &mut local, &mut plan, None, &mut cb).map_err(|e| e.to_string())
}
