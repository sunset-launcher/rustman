//! `-S` / `--sync` operation (`src/pacman/sync.c`).

use std::collections::{BTreeMap, BTreeSet};

use alpm_rs::be_local::LocalDb;
use alpm_rs::be_sync::{find_sync_pkg, SyncDb};
use alpm_rs::deps::Depend;
use alpm_rs::dload::{clean_cache, ensure_packages_cached, sync_databases};
use alpm_rs::package::Package;
use alpm_rs::sync::{resolve_sync_with_prompts, PackageSource, ResolveOptions};
use alpm_rs::trans::execute_transaction;

use crate::app::{make_dl_config, make_trans_context, make_trans_options, print_targets_formatted, CliOpts};
use crate::callback::{
    confirm_prompt, format_mib, print_plan_summary, prompt_provider, render_dl_progress,
    CliTransCallbacks,
};
use crate::color::ColorStrings;
use crate::conf::PacmanConfig;
use crate::package::print_pkg_info;

pub fn run(cfg: &PacmanConfig, opts: &CliOpts, col: &ColorStrings) -> Result<(), String> {
    let repos = cfg.db_repos();
    let dl_cfg = make_dl_config(cfg);

    if opts.clean > 0 {
        let local = LocalDb::load(&cfg.local_dir()).map_err(|e| e.to_string())?;
        let sync_dbs = SyncDb::load_all(&cfg.sync_dir(), &repos, ".db", None).unwrap_or_default();
        let all = opts.clean >= 2;
        for d in &cfg.cache_dirs {
            println!("Cache directory: {}", d.display());
        }
        let prompt = if all {
            "Do you want to remove ALL files from cache?"
        } else {
            "Do you want to remove all other packages from cache?"
        };
        if confirm_prompt(col, prompt, all, opts.noconfirm) {
            let (cnt, bytes) = clean_cache(&cfg.cache_dirs, &local, &sync_dbs, cfg.clean_method, all)
                .map_err(|e| e.to_string())?;
            println!("removed {cnt} package(s), freed {}", format_mib(bytes));
        }
        return Ok(());
    }

    let show_bar = !opts.quiet && !cfg.noprogressbar && !opts.noprogressbar;
    let chomp = cfg.chomp;
    let dl_cb = |name: &str, cur: u64, tot: Option<u64>| {
        if show_bar {
            render_dl_progress(chomp, name, cur, tot);
        }
    };
    let dl_progress: Option<alpm_rs::dload::ProgressCb<'_>> =
        if show_bar { Some(&dl_cb) } else { None };

    if opts.refresh > 0 {
        println!(
            "{}{}::{} Synchronizing package databases...",
            col.colon, col.title, col.nocolor
        );
        sync_databases(
            &cfg.sync_dir(),
            &repos,
            ".db",
            opts.refresh >= 2,
            &dl_cfg,
            dl_progress,
        )
        .map_err(|e| format!("failed to synchronize all databases ({e})"))?;
    }

    let sync_dbs = SyncDb::load_all(&cfg.sync_dir(), &repos, ".db", Some(&cfg.gpg_dir))
        .map_err(|e| e.to_string())?;
    let mut local = LocalDb::load(&cfg.local_dir()).map_err(|e| e.to_string())?;

    if opts.search {
        let mut any_match = false;
        for db in &sync_dbs {
            let hits = db.search(&opts.targets).map_err(|e| e.to_string())?;
            for pkg in hits {
                any_match = true;
                if opts.quiet {
                    println!("{}", pkg.name);
                } else {
                    let inst_tag = match local.get(&pkg.name) {
                        Some(lp) if lp.version == pkg.version => " [installed]".to_string(),
                        Some(lp) => format!(" [installed: {}]", lp.version),
                        None => String::new(),
                    };
                    println!(
                        "{}{}/{}{} {}{}{}{}",
                        col.repo,
                        db.name,
                        col.nocolor,
                        pkg.name,
                        col.version,
                        pkg.version,
                        col.nocolor,
                        inst_tag,
                    );
                    println!("    {}", pkg.desc);
                }
            }
        }
        return if any_match { Ok(()) } else { Err(String::new()) };
    }

    if opts.info > 0 {
        if opts.targets.is_empty() {
            for db in &sync_dbs {
                for pkg in db.packages.values() {
                    print_pkg_info(pkg, true, opts.info, None, None, col);
                }
            }
        } else {
            for t in &opts.targets {
                let pkg = find_sync_pkg(&sync_dbs, t)
                    .ok_or_else(|| format!("package '{t}' was not found"))?;
                print_pkg_info(pkg, true, opts.info, None, None, col);
            }
        }
        return Ok(());
    }

    if opts.list {
        let filter: BTreeSet<&str> = opts.targets.iter().map(String::as_str).collect();
        for db in &sync_dbs {
            if !filter.is_empty() && !filter.contains(db.name.as_str()) {
                continue;
            }
            for pkg in db.packages.values() {
                if opts.quiet {
                    println!("{}", pkg.name);
                } else {
                    let inst = if local.get(&pkg.name).is_some() {
                        " [installed]"
                    } else {
                        ""
                    };
                    println!("{} {} {}{}", db.name, pkg.name, pkg.version, inst);
                }
            }
        }
        return Ok(());
    }

    if opts.groups > 0 {
        if opts.targets.is_empty() {
            let mut groups: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for db in &sync_dbs {
                for pkg in db.packages.values() {
                    for g in &pkg.groups {
                        groups.entry(g.clone()).or_default().push(pkg.name.clone());
                    }
                }
            }
            for (g, pkgs) in groups {
                if opts.groups >= 2 {
                    for p in pkgs {
                        println!("{g} {p}");
                    }
                } else {
                    println!("{g}");
                }
            }
        } else {
            for g in &opts.targets {
                let mut found = false;
                for db in &sync_dbs {
                    for p in db.find_group(g) {
                        found = true;
                        if opts.quiet {
                            println!("{}", p.name);
                        } else {
                            println!("{g} {}", p.name);
                        }
                    }
                }
                if !found {
                    return Err(format!("group '{g}' was not found"));
                }
            }
        }
        return Ok(());
    }

    if opts.targets.is_empty() && opts.sysupgrade == 0 {
        if opts.refresh > 0 {
            return Ok(());
        }
        return Err("no targets specified (use -h for help)".into());
    }

    if opts.sysupgrade > 0 {
        println!(
            "{}{}::{} Starting full system upgrade...",
            col.colon, col.title, col.nocolor
        );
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
        sysupgrade: opts.sysupgrade > 0,
        allow_downgrade: opts.sysupgrade >= 2,
        needed: opts.needed,
        nodeps: opts.nodeps,
        as_deps,
        ignore_pkgs: cfg.ignore_pkg.clone(),
        ignore_groups: cfg.ignore_group.clone(),
        assume_installed,
        init_system: cfg.init_system.clone(),
    };

    let noconfirm = opts.noconfirm;
    let mut choose_cb = |dep: &Depend, cands: &[&Package]| prompt_provider(col, dep, cands, noconfirm);
    let mut conflict_cb = |newp: &str, oldp: &str| {
        confirm_prompt(
            col,
            &format!("{newp} and {oldp} are in conflict. Remove {oldp}?"),
            false,
            noconfirm,
        )
    };
    let mut replace_cb = |oldp: &Package, newp: &Package| {
        let repo = newp.origin_db.as_deref().unwrap_or("sync");
        confirm_prompt(
            col,
            &format!("Replace {} with {repo}/{}?", oldp.name, newp.name),
            true,
            noconfirm,
        )
    };
    let mut ignore_cb = |pkg: &Package| {
        confirm_prompt(
            col,
            &format!("{} is in IgnorePkg/IgnoreGroup. Install anyway?", pkg.name),
            true,
            noconfirm,
        )
    };
    let mut opt_choose: Option<alpm_rs::sync::ProviderChooser<'_>> = Some(&mut choose_cb);
    let mut opt_conflict: Option<alpm_rs::sync::ConflictPrompter<'_>> = Some(&mut conflict_cb);
    let mut opt_replace: Option<alpm_rs::sync::ReplacePrompter<'_>> = Some(&mut replace_cb);
    let mut opt_ignore: Option<alpm_rs::sync::IgnorePrompter<'_>> = Some(&mut ignore_cb);

    let mut plan = resolve_sync_with_prompts(
        &opts.targets,
        &local,
        &sync_dbs,
        &res_opts,
        &mut opt_choose,
        &mut opt_conflict,
        &mut opt_replace,
        &mut opt_ignore,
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
    let prompt_msg = if opts.downloadonly {
        "Proceed with download?"
    } else {
        "Proceed with installation?"
    };
    if !confirm_prompt(col, prompt_msg, true, opts.noconfirm) {
        return Ok(());
    }

    if opts.downloadonly {
        let sync_pkgs: Vec<&Package> = plan
            .installs
            .iter()
            .filter(|i| matches!(i.source, PackageSource::Sync))
            .map(|i| &i.pkg)
            .collect();
        ensure_packages_cached(&cfg.cache_dirs, &repos, &sync_pkgs, &dl_cfg, dl_progress)
            .map_err(|e| e.to_string())?;
        return Ok(());
    }

    let tx_opts = make_trans_options(cfg, opts);
    let ctx = make_trans_context(cfg, &repos, &dl_cfg, &tx_opts);
    let mut cb = CliTransCallbacks {
        quiet: opts.quiet,
        col,
    };
    execute_transaction(&ctx, &mut local, &mut plan, dl_progress, &mut cb).map_err(|e| e.to_string())
}
