//! Transaction lifecycle, DB lock (`db.lck`), signature checks, diskspace check, and execution (`lib/libalpm/trans.c`).

use std::cmp::Ordering;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::add::install_single_pkg;
use crate::be_local::LocalDb;
use crate::be_package::pkg_load;
use crate::conflict::check_file_conflicts;
use crate::db::DbRepo;
use crate::diskspace::check_diskspace;
use crate::dload::{ensure_packages_cached, DownloadConfig, ProgressCb};
use crate::error::{AlpmError, Errno, Result};
use crate::hook::{run_hooks, HookWhen};
use crate::log::log_action;
use crate::package::{Package, Validation};
use crate::remove::remove_single_pkg;
use crate::signing::{check_siglevel_policy, decode_signature, read_detached_sig_file};
use crate::sync::{PackageSource, TransactionPlan};
use crate::version::vercmp;

pub struct DbLock {
    path: PathBuf,
}

impl DbLock {
    pub fn acquire(db_path: &Path) -> Result<Self> {
        fs::create_dir_all(db_path)?;
        let lock_path = db_path.join("db.lck");
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock_path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    AlpmError::with_detail(
                        Errno::HandleLock,
                        format!(
                            "{}\n  if you're sure a package manager is not already running, you can remove {}",
                            lock_path.display(),
                            lock_path.display()
                        ),
                    )
                } else {
                    AlpmError::from(e)
                }
            })?;
        let _ = writeln!(f, "{}", std::process::id());
        Ok(DbLock { path: lock_path })
    }
}

impl Drop for DbLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Clone, Debug, Default)]
pub struct TransOptions {
    pub dbonly: bool,
    pub noscriptlet: bool,
    pub nosave: bool,
    pub check_space: bool,
    pub overwrite_globs: Vec<String>,
    pub hook_dirs: Vec<PathBuf>,
    pub quiet: bool,
}

pub struct TransContext<'a> {
    pub root_dir: &'a Path,
    pub db_path: &'a Path,
    pub cache_dirs: &'a [PathBuf],
    pub gpg_dir: &'a Path,
    pub log_file: &'a Path,
    pub usesyslog: bool,
    pub architectures: &'a [String],
    pub no_upgrade: &'a [String],
    pub no_extract: &'a [String],
    pub repos: &'a [DbRepo],
    pub default_siglevel: u32,
    pub local_file_siglevel: u32,
    pub dl_cfg: &'a DownloadConfig,
    pub opts: &'a TransOptions,
}

pub trait TransCallbacks {
    fn on_step(&mut self, _idx: usize, _total: usize, _verb: &str, _name: &str, _ver: &str) {}
    fn on_hook(&mut self, _msg: &str) {}
    fn on_warning(&mut self, _msg: &str) {}
}

pub fn execute_transaction(
    ctx: &TransContext<'_>,
    local: &mut LocalDb,
    plan: &mut TransactionPlan,
    dl_progress: Option<ProgressCb<'_>>,
    cb: &mut dyn TransCallbacks,
) -> Result<()> {
    // 1. Download sync packages (in parallel if configured)
    let sync_pkgs: Vec<&Package> = plan
        .installs
        .iter()
        .filter(|i| matches!(i.source, PackageSource::Sync))
        .map(|i| &i.pkg)
        .collect();

    let downloaded = if sync_pkgs.is_empty() {
        Vec::new()
    } else {
        ensure_packages_cached(ctx.cache_dirs, ctx.repos, &sync_pkgs, ctx.dl_cfg, dl_progress)?
    };
    let mut dl_iter = downloaded.into_iter();

    let mut pkg_paths: Vec<PathBuf> = Vec::with_capacity(plan.installs.len());
    for inst in &mut plan.installs {
        let (archive_path, sig_level) = match &inst.source {
            PackageSource::LocalFile(p) => (p.clone(), ctx.local_file_siglevel),
            PackageSource::Sync => {
                let (_, p, _) = dl_iter.next().expect("downloaded item count matches");
                let repo_sig = inst
                    .pkg
                    .origin_db
                    .as_deref()
                    .and_then(|rn| ctx.repos.iter().find(|r| r.name == rn))
                    .map_or(ctx.default_siglevel, |r| r.siglevel);
                (p, repo_sig)
            }
        };

        // PGP signature verification if requested by SigLevel
        let sig_bytes = if !inst.pkg.base64_sig.is_empty() {
            decode_signature(&inst.pkg.base64_sig)
        } else {
            read_detached_sig_file(&archive_path)
        };
        check_siglevel_policy(ctx.gpg_dir, &archive_path, sig_bytes.as_deref(), sig_level, false)?;

        let info = pkg_load(&archive_path)?;
        if !ctx.architectures.is_empty()
            && !info.pkg.arch.is_empty()
            && info.pkg.arch != "any"
            && !ctx.architectures.iter().any(|a| a == &info.pkg.arch)
        {
            return Err(AlpmError::with_detail(
                Errno::PkgInvalidArch,
                format!(
                    "package {}-{}-{} does not have a valid architecture",
                    info.pkg.name, info.pkg.version, info.pkg.arch
                ),
            ));
        }
        let repo = inst.pkg.origin_db.clone();
        let size = inst.pkg.size;
        let md5sum = inst.pkg.md5sum.clone();
        let sha256sum = inst.pkg.sha256sum.clone();
        let base64_sig = inst.pkg.base64_sig.clone();
        let filename = inst.pkg.filename.clone();
        let reason = inst.reason;

        let mut validation = inst.pkg.validation;
        if !sha256sum.is_empty() {
            validation |= Validation::SHA256SUM;
        }
        if sig_bytes.is_some() {
            validation |= Validation::SIGNATURE;
        }
        if validation == 0 {
            validation |= Validation::NONE;
        }

        inst.pkg = info.pkg;
        inst.pkg.origin_db = repo.or(inst.pkg.origin_db.clone());
        if size > 0 {
            inst.pkg.size = size;
        }
        if !md5sum.is_empty() {
            inst.pkg.md5sum = md5sum;
        }
        if !sha256sum.is_empty() {
            inst.pkg.sha256sum = sha256sum;
        }
        if !base64_sig.is_empty() {
            inst.pkg.base64_sig = base64_sig;
        }
        if !filename.is_empty() {
            inst.pkg.filename = filename;
        }
        inst.pkg.reason = reason;
        inst.pkg.validation = validation;
        inst.install_script = info.install_script;
        inst.changelog = info.changelog;
        inst.mtree_bytes = info.mtree_bytes;
        pkg_paths.push(archive_path);
    }

    // 2. Conflict & diskspace checks
    let conflict_pairs: Vec<(&Package, Option<&Package>)> = plan
        .installs
        .iter()
        .map(|i| (&i.pkg, i.old_pkg.as_ref()))
        .collect();
    let rem_refs: Vec<&Package> = plan.removals.iter().collect();
    check_file_conflicts(
        ctx.root_dir,
        ctx.no_extract,
        ctx.no_upgrade,
        &ctx.opts.overwrite_globs,
        local,
        &conflict_pairs,
        &rem_refs,
    )?;

    if ctx.opts.check_space && !ctx.opts.dbonly {
        let inst_refs: Vec<&Package> = plan.installs.iter().map(|i| &i.pkg).collect();
        let mut all_rem: Vec<&Package> = rem_refs.clone();
        for inst in &plan.installs {
            if let Some(old) = &inst.old_pkg {
                all_rem.push(old);
            }
        }
        check_diskspace(ctx.root_dir, ctx.no_extract, &inst_refs, &all_rem)?;
    }

    // 3. Acquire DB lock & run PreTransaction hooks
    let _lock = DbLock::acquire(ctx.db_path)?;
    log_action(ctx.log_file, ctx.usesyslog, "ALPM", "transaction started");

    run_hooks(
        ctx.root_dir,
        &ctx.opts.hook_dirs,
        ctx.no_extract,
        HookWhen::PreTransaction,
        plan,
        &mut |m| cb.on_hook(m),
    )?;

    // 4. Execute removals & installs
    let total_ops = plan.removals.len() + plan.installs.len();
    let mut step = 0usize;

    for rem in &plan.removals {
        step += 1;
        cb.on_step(step, total_ops, "removing", &rem.name, &rem.version);
        remove_single_pkg(ctx, local, rem, None, &mut |w| cb.on_warning(w))?;
        log_action(
            ctx.log_file,
            ctx.usesyslog,
            "ALPM",
            &format!("removed {} ({})", rem.name, rem.version),
        );
    }

    for (idx, inst) in plan.installs.iter().enumerate() {
        step += 1;
        let path = &pkg_paths[idx];
        let verb = match &inst.old_pkg {
            None => "installing",
            Some(old) => match vercmp(&inst.pkg.version, &old.version) {
                Ordering::Greater => "upgrading",
                Ordering::Less => "downgrading",
                Ordering::Equal => "reinstalling",
            },
        };
        cb.on_step(step, total_ops, verb, &inst.pkg.name, &inst.pkg.version);
        install_single_pkg(ctx, local, inst, path, &mut |w| cb.on_warning(w))?;

        let log_msg = match &inst.old_pkg {
            None => format!("installed {} ({})", inst.pkg.name, inst.pkg.version),
            Some(old) => format!(
                "{} {} ({} -> {})",
                match vercmp(&inst.pkg.version, &old.version) {
                    Ordering::Greater => "upgraded",
                    Ordering::Less => "downgraded",
                    Ordering::Equal => "reinstalled",
                },
                inst.pkg.name,
                old.version,
                inst.pkg.version
            ),
        };
        log_action(ctx.log_file, ctx.usesyslog, "ALPM", &log_msg);
    }

    // 5. Run PostTransaction hooks
    run_hooks(
        ctx.root_dir,
        &ctx.opts.hook_dirs,
        ctx.no_extract,
        HookWhen::PostTransaction,
        plan,
        &mut |m| cb.on_hook(m),
    )?;
    log_action(ctx.log_file, ctx.usesyslog, "ALPM", "transaction completed");
    Ok(())
}
