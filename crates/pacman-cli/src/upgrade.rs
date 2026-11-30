//! `-U` / `--upgrade` operation (`src/pacman/upgrade.c`).

use std::path::PathBuf;

use alpm_rs::be_local::LocalDb;
use alpm_rs::be_sync::SyncDb;
use alpm_rs::deps::Depend;
use alpm_rs::dload::download_one;
use alpm_rs::package::Package;
use alpm_rs::sync::{resolve_upgrade_files, ResolveOptions};
use alpm_rs::trans::execute_transaction;

use crate::app::{make_dl_config, make_trans_context, make_trans_options, print_targets_formatted, CliOpts};
use crate::callback::{confirm_prompt, print_plan_summary, prompt_provider, CliTransCallbacks};
use crate::color::ColorStrings;
use crate::conf::PacmanConfig;

pub fn run(cfg: &PacmanConfig, opts: &CliOpts, col: &ColorStrings) -> Result<(), String> {
    if opts.targets.is_empty() {
        return Err("no targets specified (use -h for help)".into());
    }
    let repos = cfg.db_repos();
    let dl_cfg = make_dl_config(cfg);
    let mut local = LocalDb::load(&cfg.local_dir()).map_err(|e| e.to_string())?;
    let sync_dbs = SyncDb::load_all(&cfg.sync_dir(), &repos, ".db", None).unwrap_or_default();

    let primary_cache = cfg
        .cache_dirs
        .first()
        .cloned()
        .unwrap_or_else(|| cfg.root_dir.join("var/cache/rustman/pkg"));

    let mut local_paths = Vec::new();
    for t in &opts.targets {
        if t.starts_with("http://") || t.starts_with("https://") || t.starts_with("file://") {
            let fname = t.rsplit('/').next().unwrap_or("package.pkg.tar.zst");
            let base = t.rsplit_once('/').map(|(b, _)| b).unwrap_or("");
            let dest = primary_cache.join(fname);
            download_one(&[base.to_string()], fname, &dest, None, false, &dl_cfg, None)
                .map_err(|e| e.to_string())?;
            local_paths.push(dest);
        } else {
            local_paths.push(PathBuf::from(t));
        }
    }

    if opts.downloadonly {
        return Ok(());
    }

    let as_deps = if opts.asdeps {
        Some(true)
    } else if opts.asexplicit {
        Some(false)
    } else {
        None
    };

    let mut assume_installed: Vec<alpm_rs::sync::AssumeInstalled> = cfg
        .assume_installed
        .iter()
        .map(|s| alpm_rs::sync::AssumeInstalled::parse(s))
        .collect();
    assume_installed.extend(opts.assume_installed.iter().cloned());

    let res_opts = ResolveOptions {
        needed: opts.needed,
        nodeps: opts.nodeps,
        as_deps,
        ignore_pkgs: cfg.ignore_pkg.clone(),
        ignore_groups: cfg.ignore_group.clone(),
        assume_installed,
        init_system: cfg.init_system.clone(),
        ..Default::default()
    };

    let noconfirm = opts.noconfirm;
    let mut choose = |dep: &Depend, cands: &[&Package]| prompt_provider(col, dep, cands, noconfirm);
    let mut conflict_ask = |newp: &str, oldp: &str| {
        confirm_prompt(
            col,
            &format!("{newp} and {oldp} are in conflict. Remove {oldp}?"),
            false,
            noconfirm,
        )
    };

    let mut plan = resolve_upgrade_files(
        &local_paths,
        &local,
        &sync_dbs,
        &res_opts,
        Some(&mut choose),
        Some(&mut conflict_ask),
    )
    .map_err(|e| e.to_string())?;

    for w in &plan.warnings {
        eprintln!("{}warning:{} {w}", col.warn, col.nocolor);
    }
    if plan.installs.is_empty() && plan.removals.is_empty() {
        println!(" there is nothing to do");
        return Ok(());
    }
    if opts.print_only {
        print_targets_formatted(&plan, cfg, opts.print_format.as_deref());
        return Ok(());
    }

    print_plan_summary(&plan, cfg.verbose_pkg_lists, col);
    if !confirm_prompt(col, "Proceed with installation?", true, opts.noconfirm) {
        return Ok(());
    }

    let tx_opts = make_trans_options(cfg, opts);
    let ctx = make_trans_context(cfg, &repos, &dl_cfg, &tx_opts);
    let mut cb = CliTransCallbacks {
        quiet: opts.quiet,
        col,
    };
    execute_transaction(&ctx, &mut local, &mut plan, None, &mut cb).map_err(|e| e.to_string())
}
