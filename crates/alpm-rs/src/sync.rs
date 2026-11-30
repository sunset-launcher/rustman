//! Transaction target resolution: sync, sysupgrade, local upgrade, and removal (`lib/libalpm/sync.c`).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::PathBuf;

use crate::be_local::LocalDb;
use crate::be_package::pkg_load;
use crate::be_sync::{find_sync_pkg, find_sync_satisfiers, SyncDb};
use crate::conflict::packages_conflict;
use crate::db::db_usage;
use crate::deps::{DepMod, Depend};
use crate::error::{AlpmError, Errno, Result};
use crate::graph::sort_by_deps;
use crate::package::{Package, PkgReason};
use crate::version::vercmp;

#[derive(Clone, Debug)]
pub struct AssumeInstalled {
    pub name: String,
    pub version: String,
}

impl AssumeInstalled {
    pub fn parse(spec: &str) -> Self {
        match spec.split_once('=') {
            Some((n, v)) => AssumeInstalled {
                name: n.trim().to_string(),
                version: v.trim().to_string(),
            },
            None => AssumeInstalled {
                name: spec.trim().to_string(),
                version: String::new(),
            },
        }
    }

    pub fn satisfies(&self, dep: &Depend) -> bool {
        if self.name != dep.name {
            return false;
        }
        if self.version.is_empty() {
            dep.mod_op == DepMod::Any
        } else {
            dep.matches_version(&self.version)
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct ResolveOptions {
    pub sysupgrade: bool,
    pub allow_downgrade: bool,
    pub needed: bool,
    pub nodeps: u8,
    pub as_deps: Option<bool>,
    pub ignore_pkgs: Vec<String>,
    pub ignore_groups: Vec<String>,
    pub assume_installed: Vec<AssumeInstalled>,
    pub init_system: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct RemoveOptions {
    pub cascade: bool,
    pub recursive: u8,
    pub unneeded: bool,
    pub nodeps: u8,
    pub hold_pkg: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum PackageSource {
    Sync,
    LocalFile(PathBuf),
}

#[derive(Clone, Debug)]
pub struct PlannedInstall {
    pub pkg: Package,
    pub source: PackageSource,
    pub install_script: Option<String>,
    pub changelog: Option<String>,
    pub mtree_bytes: Option<Vec<u8>>,
    pub old_pkg: Option<Package>,
    pub reason: PkgReason,
}

#[derive(Clone, Debug, Default)]
pub struct TransactionPlan {
    pub installs: Vec<PlannedInstall>,
    pub removals: Vec<Package>,
    pub warnings: Vec<String>,
}

pub type ProviderChooser<'a> = &'a mut dyn FnMut(&Depend, &[&Package]) -> usize;
pub type ConflictPrompter<'a> = &'a mut dyn FnMut(&str, &str) -> bool;
pub type ReplacePrompter<'a> = &'a mut dyn FnMut(&Package, &Package) -> bool;
pub type IgnorePrompter<'a> = &'a mut dyn FnMut(&Package) -> bool;

fn check_sinit_conflict(pkg: &Package, opts: &ResolveOptions) -> Result<()> {
    if opts.init_system.as_deref() == Some("sinit")
        && matches!(
            pkg.name.as_str(),
            "systemd" | "systemd-sysvcompat" | "systemd-ukify" | "systemd-resolvconf"
        )
    {
        return Err(AlpmError::with_detail(
            Errno::ConflictingDeps,
            format!(
                "{} conflicts with sunrise init (sinit)",
                pkg.name
            ),
        ));
    }
    Ok(())
}

fn should_ignore(pkg: &Package, opts: &ResolveOptions) -> bool {
    opts.ignore_pkgs.iter().any(|p| p == &pkg.name)
        || pkg
            .groups
            .iter()
            .any(|g| opts.ignore_groups.iter().any(|ig| ig == g))
}

fn dep_satisfied_by_pkg(dep: &Depend, pkg: &Package, nodeps: u8) -> bool {
    if nodeps >= 2 {
        return true;
    }
    if nodeps == 1 {
        return dep.bare().satisfied_by_pkg(pkg);
    }
    dep.satisfied_by_pkg(pkg)
}

fn dep_satisfied_in_pool<'a>(
    dep: &Depend,
    pool: impl IntoIterator<Item = &'a Package>,
    nodeps: u8,
) -> Option<&'a Package> {
    pool.into_iter()
        .find(|p| dep_satisfied_by_pkg(dep, p, nodeps))
}

pub fn resolve_sync(
    targets: &[String],
    local: &LocalDb,
    sync_dbs: &[SyncDb],
    opts: &ResolveOptions,
    mut choose_provider: Option<ProviderChooser<'_>>,
    mut confirm_conflict: Option<ConflictPrompter<'_>>,
) -> Result<TransactionPlan> {
    resolve_sync_with_prompts(
        targets,
        local,
        sync_dbs,
        opts,
        &mut choose_provider,
        &mut confirm_conflict,
        &mut None,
        &mut None,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_sync_with_prompts(
    targets: &[String],
    local: &LocalDb,
    sync_dbs: &[SyncDb],
    opts: &ResolveOptions,
    choose_provider: &mut Option<ProviderChooser<'_>>,
    confirm_conflict: &mut Option<ConflictPrompter<'_>>,
    confirm_replace: &mut Option<ReplacePrompter<'_>>,
    confirm_ignore: &mut Option<IgnorePrompter<'_>>,
) -> Result<TransactionPlan> {
    let mut plan = TransactionPlan::default();
    let mut planned: BTreeMap<String, PlannedInstall> = BTreeMap::new();
    let mut remove_map: BTreeMap<String, Package> = BTreeMap::new();

    for target in targets {
        if let Some(spkg) = find_sync_pkg(sync_dbs, target) {
            check_sinit_conflict(spkg, opts)?;
            if should_ignore(spkg, opts) {
                let install = confirm_ignore
                    .as_deref_mut()
                    .map_or(true, |cb| cb(spkg));
                if !install {
                    plan.warnings
                        .push(format!("ignoring package {}-{}", spkg.name, spkg.version));
                    continue;
                }
            }
            if opts.needed {
                if let Some(lpkg) = local.get(&spkg.name) {
                    if vercmp(&spkg.version, &lpkg.version) == Ordering::Equal {
                        plan.warnings.push(format!(
                            "{}-{} is up to date -- skipping",
                            lpkg.name, lpkg.version
                        ));
                        continue;
                    }
                }
            }
            insert_sync_target(spkg, local, &mut planned, opts.as_deps, true);
            continue;
        }

        let mut group_pkgs: Vec<&Package> = Vec::new();
        let mut seen_names = HashSet::new();
        for db in sync_dbs {
            if db.usage & db_usage::INSTALL == 0 {
                continue;
            }
            for p in db.find_group(target) {
                if seen_names.insert(p.name.clone()) {
                    group_pkgs.push(p);
                }
            }
        }
        if !group_pkgs.is_empty() {
            for spkg in group_pkgs {
                if opts.needed {
                    if let Some(lpkg) = local.get(&spkg.name) {
                        if vercmp(&spkg.version, &lpkg.version) == Ordering::Equal {
                            plan.warnings.push(format!(
                                "{}-{} is up to date -- skipping",
                                lpkg.name, lpkg.version
                            ));
                            continue;
                        }
                    }
                }
                if should_ignore(spkg, opts) {
                    let install = confirm_ignore
                        .as_deref_mut()
                        .is_some_and(|cb| cb(spkg));
                    if !install {
                        plan.warnings
                            .push(format!("ignoring package {}-{}", spkg.name, spkg.version));
                        continue;
                    }
                }
                insert_sync_target(spkg, local, &mut planned, opts.as_deps, true);
            }
            continue;
        }

        let dep = Depend::parse(target);
        let cands = find_sync_satisfiers(sync_dbs, &dep, db_usage::INSTALL);
        if cands.is_empty() {
            return Err(AlpmError::with_detail(
                Errno::PkgNotFound,
                format!("target not found: {target}"),
            ));
        }
        let chosen = pick_provider(&dep, &cands, local, choose_provider);
        if opts.needed {
            if let Some(lpkg) = local.get(&chosen.name) {
                if vercmp(&chosen.version, &lpkg.version) == Ordering::Equal {
                    plan.warnings.push(format!(
                        "{}-{} is up to date -- skipping",
                        lpkg.name, lpkg.version
                    ));
                    continue;
                }
            }
        }
        insert_sync_target(chosen, local, &mut planned, opts.as_deps, true);
    }

    if opts.sysupgrade {
        for lpkg in local.packages.values() {
            if planned.contains_key(&lpkg.name) || remove_map.contains_key(&lpkg.name) {
                continue;
            }
            'repo_loop: for db in sync_dbs {
                if db.usage & db_usage::UPGRADE == 0 {
                    continue;
                }
                for spkg in db.packages.values() {
                    let is_replacer = spkg
                        .replaces
                        .iter()
                        .any(|r| Depend::parse(r).satisfied_by_pkg_literal(lpkg));
                    if is_replacer {
                        if should_ignore(spkg, opts) || should_ignore(lpkg, opts) {
                            plan.warnings.push(format!(
                                "ignoring package replacement ({}-{} => {}-{})",
                                lpkg.name, lpkg.version, spkg.name, spkg.version
                            ));
                            continue;
                        }
                        let do_replace = confirm_replace
                            .as_deref_mut()
                            .map_or(true, |cb| cb(lpkg, spkg));
                        if !do_replace {
                            continue;
                        }
                        let reason = match opts.as_deps {
                            Some(true) => PkgReason::Depend,
                            Some(false) => PkgReason::Explicit,
                            None => lpkg.reason,
                        };
                        planned.entry(spkg.name.clone()).or_insert_with(|| PlannedInstall {
                            pkg: spkg.clone(),
                            source: PackageSource::Sync,
                            install_script: None,
                            changelog: None,
                            mtree_bytes: None,
                            old_pkg: local.get(&spkg.name).cloned(),
                            reason,
                        });
                        remove_map.insert(lpkg.name.clone(), lpkg.clone());
                        break 'repo_loop;
                    }
                }
                if let Some(spkg) = db.get(&lpkg.name) {
                    let cmp = vercmp(&spkg.version, &lpkg.version);
                    if cmp == Ordering::Greater {
                        if should_ignore(spkg, opts) || should_ignore(lpkg, opts) {
                            plan.warnings.push(format!(
                                "{}: ignoring package upgrade ({} => {})",
                                lpkg.name, lpkg.version, spkg.version
                            ));
                        } else {
                            insert_sync_target(spkg, local, &mut planned, opts.as_deps, false);
                        }
                    } else if cmp == Ordering::Less {
                        if opts.allow_downgrade {
                            if should_ignore(spkg, opts) || should_ignore(lpkg, opts) {
                                plan.warnings.push(format!(
                                    "{}: ignoring package downgrade ({} => {})",
                                    lpkg.name, lpkg.version, spkg.version
                                ));
                            } else {
                                plan.warnings.push(format!(
                                    "{}: downgrading from version {} to version {}",
                                    lpkg.name, lpkg.version, spkg.version
                                ));
                                insert_sync_target(spkg, local, &mut planned, opts.as_deps, false);
                            }
                        } else {
                            plan.warnings.push(format!(
                                "{}: local ({}) is newer than {} ({})",
                                lpkg.name, lpkg.version, db.name, spkg.version
                            ));
                        }
                    }
                    break;
                }
            }
        }
    }

    resolve_transitive_deps(
        &mut planned,
        &remove_map,
        local,
        sync_dbs,
        opts,
        choose_provider,
    )?;

    finalize_plan(
        planned,
        remove_map,
        local,
        opts,
        confirm_conflict,
        &mut plan,
    )?;

    Ok(plan)
}

pub fn resolve_upgrade_files(
    files: &[PathBuf],
    local: &LocalDb,
    sync_dbs: &[SyncDb],
    opts: &ResolveOptions,
    mut choose_provider: Option<ProviderChooser<'_>>,
    mut confirm_conflict: Option<ConflictPrompter<'_>>,
) -> Result<TransactionPlan> {
    let mut plan = TransactionPlan::default();
    let mut planned: BTreeMap<String, PlannedInstall> = BTreeMap::new();
    let remove_map: BTreeMap<String, Package> = BTreeMap::new();

    for path in files {
        let info = pkg_load(path)?;
        let pkg = info.pkg;
        if opts.needed {
            if let Some(lpkg) = local.get(&pkg.name) {
                if vercmp(&pkg.version, &lpkg.version) == Ordering::Equal {
                    plan.warnings.push(format!(
                        "{}-{} is up to date -- skipping",
                        lpkg.name, lpkg.version
                    ));
                    continue;
                }
            }
        }
        let old_pkg = local.get(&pkg.name).cloned();
        let reason = match opts.as_deps {
            Some(true) => PkgReason::Depend,
            Some(false) => PkgReason::Explicit,
            None => old_pkg.as_ref().map_or(PkgReason::Explicit, |p| p.reason),
        };
        planned.insert(
            pkg.name.clone(),
            PlannedInstall {
                pkg,
                source: PackageSource::LocalFile(path.clone()),
                install_script: info.install_script,
                changelog: info.changelog,
                mtree_bytes: info.mtree_bytes,
                old_pkg,
                reason,
            },
        );
    }

    resolve_transitive_deps(
        &mut planned,
        &remove_map,
        local,
        sync_dbs,
        opts,
        &mut choose_provider,
    )?;

    finalize_plan(
        planned,
        remove_map,
        local,
        opts,
        &mut confirm_conflict,
        &mut plan,
    )?;

    Ok(plan)
}

fn insert_sync_target(
    spkg: &Package,
    local: &LocalDb,
    planned: &mut BTreeMap<String, PlannedInstall>,
    as_deps: Option<bool>,
    explicit_target: bool,
) {
    let old_pkg = local.get(&spkg.name).cloned();
    let reason = match as_deps {
        Some(true) => PkgReason::Depend,
        Some(false) => PkgReason::Explicit,
        None => {
            if let Some(old) = &old_pkg {
                old.reason
            } else if explicit_target {
                PkgReason::Explicit
            } else {
                PkgReason::Depend
            }
        }
    };
    planned.insert(
        spkg.name.clone(),
        PlannedInstall {
            pkg: spkg.clone(),
            source: PackageSource::Sync,
            install_script: None,
            changelog: None,
            mtree_bytes: None,
            old_pkg,
            reason,
        },
    );
}

fn pick_provider<'a>(
    dep: &Depend,
    cands: &[&'a Package],
    local: &LocalDb,
    choose_provider: &mut Option<ProviderChooser<'_>>,
) -> &'a Package {
    if cands.len() == 1 {
        return cands[0];
    }
    if let Some(already) = cands.iter().find(|p| local.get(&p.name).is_some()) {
        return already;
    }
    if let Some(cb) = choose_provider.as_deref_mut() {
        let idx = cb(dep, cands);
        if idx < cands.len() {
            return cands[idx];
        }
    }
    cands[0]
}

fn resolve_transitive_deps(
    planned: &mut BTreeMap<String, PlannedInstall>,
    remove_map: &BTreeMap<String, Package>,
    local: &LocalDb,
    sync_dbs: &[SyncDb],
    opts: &ResolveOptions,
    choose_provider: &mut Option<ProviderChooser<'_>>,
) -> Result<()> {
    if opts.nodeps >= 2 {
        return Ok(());
    }
    let mut queue: Vec<String> = planned.keys().cloned().collect();
    let mut visited: HashSet<String> = HashSet::new();

    while let Some(name) = queue.pop() {
        if !visited.insert(name.clone()) {
            continue;
        }
        let Some(item) = planned.get(&name).cloned() else {
            continue;
        };
        for dep_str in &item.pkg.depends {
            let dep = Depend::parse(dep_str);
            if opts.assume_installed.iter().any(|a| a.satisfies(&dep)) {
                continue;
            }
            if dep_satisfied_in_pool(&dep, planned.values().map(|p| &p.pkg), opts.nodeps).is_some()
            {
                continue;
            }
            let remaining_local = local
                .packages
                .values()
                .filter(|p| !planned.contains_key(&p.name) && !remove_map.contains_key(&p.name));
            if dep_satisfied_in_pool(&dep, remaining_local, opts.nodeps).is_some() {
                continue;
            }

            let lookup_dep = if opts.nodeps == 1 {
                dep.bare()
            } else {
                dep.clone()
            };
            let cands =
                find_sync_satisfiers(sync_dbs, &lookup_dep, db_usage::INSTALL | db_usage::UPGRADE);
            if cands.is_empty() {
                return Err(AlpmError::with_detail(
                    Errno::UnsatisfiedDeps,
                    format!(
                        "could not satisfy dependency '{}' required by {}",
                        dep, item.pkg.name
                    ),
                ));
            }
            let chosen = pick_provider(&dep, &cands, local, choose_provider);
            let old_pkg = local.get(&chosen.name).cloned();
            let reason = match opts.as_deps {
                Some(false) => PkgReason::Explicit,
                _ => old_pkg.as_ref().map_or(PkgReason::Depend, |p| p.reason),
            };
            planned.insert(
                chosen.name.clone(),
                PlannedInstall {
                    pkg: chosen.clone(),
                    source: PackageSource::Sync,
                    install_script: None,
                    changelog: None,
                    mtree_bytes: None,
                    old_pkg,
                    reason,
                },
            );
            queue.push(chosen.name.clone());
        }
    }
    Ok(())
}

fn finalize_plan(
    planned: BTreeMap<String, PlannedInstall>,
    mut remove_map: BTreeMap<String, Package>,
    local: &LocalDb,
    opts: &ResolveOptions,
    confirm_conflict: &mut Option<ConflictPrompter<'_>>,
    plan: &mut TransactionPlan,
) -> Result<()> {
    let installs_vec: Vec<PlannedInstall> = planned.values().cloned().collect();

    for i in 0..installs_vec.len() {
        for j in (i + 1)..installs_vec.len() {
            if packages_conflict(&installs_vec[i].pkg, &installs_vec[j].pkg) {
                return Err(AlpmError::with_detail(
                    Errno::ConflictingDeps,
                    format!(
                        "unresolvable package conflict detected: {} and {} are in conflict",
                        installs_vec[i].pkg.name, installs_vec[j].pkg.name
                    ),
                ));
            }
        }
    }

    for inst in &installs_vec {
        check_sinit_conflict(&inst.pkg, opts)?;
        for lpkg in local.packages.values() {
            if planned.contains_key(&lpkg.name) || remove_map.contains_key(&lpkg.name) {
                continue;
            }
            if packages_conflict(&inst.pkg, lpkg) {
                let remove_ok = confirm_conflict
                    .as_deref_mut()
                    .is_some_and(|cb| cb(&inst.pkg.name, &lpkg.name));
                if remove_ok {
                    remove_map.insert(lpkg.name.clone(), lpkg.clone());
                } else {
                    return Err(AlpmError::with_detail(
                        Errno::ConflictingDeps,
                        format!("{} and {} are in conflict", inst.pkg.name, lpkg.name),
                    ));
                }
            }
        }
    }

    if opts.nodeps < 2 {
        let mut final_state: Vec<Package> = local
            .packages
            .values()
            .filter(|p| !planned.contains_key(&p.name) && !remove_map.contains_key(&p.name))
            .cloned()
            .collect();
        for inst in &installs_vec {
            final_state.push(inst.pkg.clone());
        }
        for pkg in &final_state {
            for dep_str in &pkg.depends {
                let dep = Depend::parse(dep_str);
                if opts.assume_installed.iter().any(|a| a.satisfies(&dep)) {
                    continue;
                }
                if dep_satisfied_in_pool(&dep, final_state.iter(), opts.nodeps).is_none() {
                    return Err(AlpmError::with_detail(
                        Errno::UnsatisfiedDeps,
                        format!(
                            "installing/removing packages breaks dependency '{}' required by {}",
                            dep, pkg.name
                        ),
                    ));
                }
            }
        }
    }

    plan.installs = sort_by_deps(installs_vec, |p| &p.pkg);
    let mut rems = sort_by_deps(remove_map.into_values().collect(), |p| p);
    rems.reverse();
    plan.removals = rems;
    Ok(())
}

pub fn resolve_remove(
    targets: &[String],
    local: &LocalDb,
    opts: &RemoveOptions,
) -> Result<(Vec<Package>, Vec<String>)> {
    let mut warnings = Vec::new();
    let mut selected: BTreeMap<String, Package> = BTreeMap::new();

    for t in targets {
        if let Some(pkg) = local.get(t) {
            selected.insert(pkg.name.clone(), pkg.clone());
        } else {
            let group_pkgs = local.find_group(t);
            if group_pkgs.is_empty() {
                return Err(AlpmError::with_detail(
                    Errno::PkgNotFound,
                    format!("target not found: {t}"),
                ));
            }
            for pkg in group_pkgs {
                selected.insert(pkg.name.clone(), pkg.clone());
            }
        }
    }

    if opts.unneeded {
        let mut changed = true;
        while changed {
            changed = false;
            let keys: Vec<String> = selected.keys().cloned().collect();
            for k in keys {
                let pkg = &selected[&k];
                let needed_by_remaining = local.packages.values().any(|other| {
                    !selected.contains_key(&other.name)
                        && other
                            .depends
                            .iter()
                            .any(|d| Depend::parse(d).satisfied_by_pkg(pkg))
                });
                if needed_by_remaining {
                    selected.remove(&k);
                    changed = true;
                }
            }
        }
    }

    if opts.cascade {
        let mut changed = true;
        while changed {
            changed = false;
            let current: Vec<Package> = selected.values().cloned().collect();
            for other in local.packages.values() {
                if selected.contains_key(&other.name) {
                    continue;
                }
                let depends_on_selected = other.depends.iter().any(|d| {
                    let dep = Depend::parse(d);
                    current
                        .iter()
                        .any(|rm| dep_satisfied_by_pkg(&dep, rm, opts.nodeps))
                });
                if depends_on_selected {
                    selected.insert(other.name.clone(), other.clone());
                    changed = true;
                }
            }
        }
    }

    if opts.nodeps < 2 {
        let remaining: Vec<&Package> = local
            .packages
            .values()
            .filter(|p| !selected.contains_key(&p.name))
            .collect();
        for rem in &remaining {
            for dep_str in &rem.depends {
                let dep = Depend::parse(dep_str);
                let satisfied_by_remaining = remaining
                    .iter()
                    .any(|p| dep_satisfied_by_pkg(&dep, p, opts.nodeps));
                if !satisfied_by_remaining {
                    if let Some(victim) = selected
                        .values()
                        .find(|rm| dep_satisfied_by_pkg(&dep, rm, opts.nodeps))
                    {
                        return Err(AlpmError::with_detail(
                            Errno::UnsatisfiedDeps,
                            format!(
                                "failed to prepare transaction (could not satisfy dependencies)\n:: removing {} breaks dependency '{}' required by {}",
                                victim.name, dep, rem.name
                            ),
                        ));
                    }
                }
            }
        }
    }

    if opts.recursive > 0 {
        let include_explicit = opts.recursive >= 2;
        let mut changed = true;
        while changed {
            changed = false;
            let mut dep_candidates: BTreeSet<String> = BTreeSet::new();
            for pkg in selected.values() {
                for dep_str in &pkg.depends {
                    let dep = Depend::parse(dep_str);
                    if let Some(sat) = local.find_satisfier(&dep) {
                        if !selected.contains_key(&sat.name)
                            && (include_explicit || sat.reason == PkgReason::Depend)
                        {
                            dep_candidates.insert(sat.name.clone());
                        }
                    }
                }
            }
            for cand_name in dep_candidates {
                let Some(cand) = local.get(&cand_name) else {
                    continue;
                };
                let still_required = local.packages.values().any(|other| {
                    !selected.contains_key(&other.name)
                        && other
                            .depends
                            .iter()
                            .any(|d| Depend::parse(d).satisfied_by_pkg(cand))
                });
                if !still_required {
                    selected.insert(cand.name.clone(), cand.clone());
                    changed = true;
                }
            }
        }
    }

    for pkg in selected.values() {
        if opts.hold_pkg.iter().any(|h| h == &pkg.name) {
            warnings.push(format!("{} is designated as a HoldPkg.", pkg.name));
        }
    }

    let mut ordered = sort_by_deps(selected.into_values().collect(), |p| p);
    ordered.reverse();
    Ok((ordered, warnings))
}
