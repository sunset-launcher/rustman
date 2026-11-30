//! Package extraction, backup/.pacnew handling, and install scriptlets (`lib/libalpm/add.c`).

use std::ffi::CString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use tar::{Archive, EntryType};

use crate::be_local::LocalDb;
use crate::be_package::{is_metadata_entry, open_tar_reader};
use crate::error::Result;
use crate::log::log_action;
use crate::package::Package;
use crate::remove::remove_single_pkg;
use crate::sync::PlannedInstall;
use crate::trans::TransContext;
use crate::util::{fnmatch_patterns, md5_file, normalize_archive_path, safe_root_join};

pub fn current_install_time() -> i64 {
    if let Ok(s) = std::env::var("SOURCE_DATE_EPOCH") {
        if let Ok(v) = s.trim().parse::<i64>() {
            return v;
        }
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn run_scriptlet(
    root_dir: &Path,
    script_content: &str,
    func: &str,
    ver: &str,
    old_ver: Option<&str>,
    on_warn: &mut dyn FnMut(&str),
) {
    let is_default_root = root_dir == Path::new("/");
    let is_euid_zero = unsafe { libc::geteuid() == 0 };
    let can_chroot = !is_default_root && is_euid_zero && root_dir.join("bin/sh").exists();
    if !Path::new("/bin/sh").exists() && !root_dir.join("bin/sh").exists() {
        return;
    }

    let tmp_dir = if can_chroot {
        root_dir.join("tmp")
    } else {
        std::env::temp_dir()
    };
    let _ = fs::create_dir_all(&tmp_dir);
    let tmp_script = tmp_dir.join(format!("alpm-rs-scriptlet-{}.sh", std::process::id()));
    if fs::write(&tmp_script, script_content).is_err() {
        return;
    }

    let script_arg = if can_chroot {
        format!("/tmp/alpm-rs-scriptlet-{}.sh", std::process::id())
    } else {
        tmp_script.to_string_lossy().into_owned()
    };

    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg("set -e; . \"$1\"; shift; if command -v \"$1\" >/dev/null 2>&1; then \"$@\"; fi")
        .arg("alpm-scriptlet")
        .arg(&script_arg)
        .arg(func)
        .arg(ver)
        .env("RUSTMAN_ROOT", root_dir);
    if let Some(ov) = old_ver {
        cmd.arg(ov);
    }
    if can_chroot {
        if let Ok(rc) = std::ffi::CString::new(root_dir.to_string_lossy().as_bytes()) {
            unsafe {
                cmd.pre_exec(move || {
                    if libc::chroot(rc.as_ptr()) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    if libc::chdir(c"/".as_ptr()) != 0 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
    }

    match cmd.status() {
        Ok(st) if !st.success() => {
            on_warn(&format!("command failed to execute correctly ({func})"));
        }
        Err(e) => {
            on_warn(&format!("failed to run scriptlet {func}: {e}"));
        }
        _ => {}
    }
    let _ = fs::remove_file(&tmp_script);
}

pub fn install_single_pkg(
    ctx: &TransContext<'_>,
    local: &mut LocalDb,
    inst: &PlannedInstall,
    archive_path: &Path,
    on_warn: &mut dyn FnMut(&str),
) -> Result<()> {
    let mut new_pkg = inst.pkg.clone();
    new_pkg.installdate = current_install_time();

    if !ctx.opts.noscriptlet {
        if let Some(sc) = &inst.install_script {
            if let Some(old) = &inst.old_pkg {
                run_scriptlet(
                    ctx.root_dir,
                    sc,
                    "pre_upgrade",
                    &new_pkg.version,
                    Some(&old.version),
                    on_warn,
                );
            } else {
                run_scriptlet(
                    ctx.root_dir,
                    sc,
                    "pre_install",
                    &new_pkg.version,
                    None,
                    on_warn,
                );
            }
        }
    }

    if let Some(old) = &inst.old_pkg {
        remove_single_pkg(ctx, local, old, Some(&new_pkg), on_warn)?;
    }

    if !ctx.opts.dbonly {
        extract_package_archive(ctx, &mut new_pkg, inst.old_pkg.as_ref(), archive_path, on_warn)?;
    }

    local.write_pkg(
        &new_pkg,
        inst.install_script.as_deref(),
        inst.changelog.as_deref(),
        inst.mtree_bytes.as_deref(),
    )?;

    if !ctx.opts.noscriptlet {
        if let Some(sc) = &inst.install_script {
            if let Some(old) = &inst.old_pkg {
                run_scriptlet(
                    ctx.root_dir,
                    sc,
                    "post_upgrade",
                    &new_pkg.version,
                    Some(&old.version),
                    on_warn,
                );
            } else {
                run_scriptlet(
                    ctx.root_dir,
                    sc,
                    "post_install",
                    &new_pkg.version,
                    None,
                    on_warn,
                );
            }
        }
    }

    Ok(())
}

fn apply_entry_metadata(path: &Path, uid: Option<u64>, gid: Option<u64>, mtime: Option<u64>) {
    let Ok(cpath) = CString::new(path.to_string_lossy().as_bytes()) else {
        return;
    };
    if unsafe { libc::geteuid() } == 0 {
        if let (Some(u), Some(g)) = (uid, gid) {
            unsafe {
                libc::lchown(cpath.as_ptr(), u as libc::uid_t, g as libc::gid_t);
            }
        }
    }
    if let Some(mt) = mtime {
        let times = [
            libc::timespec {
                tv_sec: mt as libc::time_t,
                tv_nsec: 0,
            },
            libc::timespec {
                tv_sec: mt as libc::time_t,
                tv_nsec: 0,
            },
        ];
        unsafe {
            libc::utimensat(
                libc::AT_FDCWD,
                cpath.as_ptr(),
                times.as_ptr(),
                libc::AT_SYMLINK_NOFOLLOW,
            );
        }
    }
}

fn extract_package_archive(
    ctx: &TransContext<'_>,
    new_pkg: &mut Package,
    old_pkg: Option<&Package>,
    archive_path: &Path,
    on_warn: &mut dyn FnMut(&str),
) -> Result<()> {
    let reader = open_tar_reader(archive_path)?;
    let mut ar = Archive::new(reader);

    for entry in ar.entries()? {
        let mut entry = entry?;
        let ep = entry.path()?.to_path_buf();
        let norm = normalize_archive_path(&ep);
        if norm.is_empty() || is_metadata_entry(&norm) {
            continue;
        }
        let rel = norm.trim_end_matches('/');
        if fnmatch_patterns(ctx.no_extract, rel) {
            continue;
        }

        let dest = safe_root_join(ctx.root_dir, rel)?;
        let etype = entry.header().entry_type();
        let mode = entry.header().mode().unwrap_or(0o644);
        let entry_uid = entry.header().uid().ok();
        let entry_gid = entry.header().gid().ok();
        let entry_mtime = entry.header().mtime().ok();

        if etype == EntryType::Directory {
            if let Ok(meta) = fs::symlink_metadata(&dest) {
                if !meta.is_dir() {
                    let _ = fs::remove_file(&dest);
                    fs::create_dir_all(&dest)?;
                    let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(mode & 0o7777));
                } else {
                    let fs_mode = meta.mode() & 0o7777;
                    let pkg_mode = mode & 0o7777;
                    if fs_mode != pkg_mode {
                        let msg = format!(
                            "directory permissions differ on {}\nfilesystem: {:o}  package: {:o}",
                            dest.display(),
                            fs_mode,
                            pkg_mode
                        );
                        on_warn(&msg);
                        log_action(
                            ctx.log_file,
                            ctx.usesyslog,
                            "ALPM",
                            &format!(
                                "warning: directory permissions differ on {}, filesystem: {:o}  package: {:o}",
                                dest.display(),
                                fs_mode,
                                pkg_mode
                            ),
                        );
                    }
                }
            } else {
                fs::create_dir_all(&dest)?;
                let _ = fs::set_permissions(&dest, fs::Permissions::from_mode(mode & 0o7777));
            }
            continue;
        }

        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)?;
        }

        let exists = fs::symlink_metadata(&dest).is_ok();
        let in_noupgrade = exists && fnmatch_patterns(ctx.no_upgrade, rel);
        let backup_idx = new_pkg.backup.iter().position(|b| b.name == rel);
        let old_backup_hash = old_pkg
            .and_then(|op| op.need_backup(rel))
            .map(|b| b.hash.clone());
        let need_backup =
            exists && !in_noupgrade && (backup_idx.is_some() || old_backup_hash.is_some());

        let extract_target = if in_noupgrade || need_backup {
            PathBuf::from(format!("{}.pacnew", dest.display()))
        } else {
            dest.clone()
        };

        match etype {
            EntryType::Symlink => {
                if fs::symlink_metadata(&extract_target).is_ok() {
                    let _ = fs::remove_file(&extract_target);
                }
                if let Some(target) = entry.link_name()? {
                    symlink(target, &extract_target)?;
                    apply_entry_metadata(&extract_target, entry_uid, entry_gid, entry_mtime);
                }
            }
            EntryType::Link => {
                if fs::symlink_metadata(&extract_target).is_ok() {
                    let _ = fs::remove_file(&extract_target);
                }
                if let Some(target) = entry.link_name()? {
                    let target_norm = normalize_archive_path(&target);
                    let src = safe_root_join(ctx.root_dir, target_norm.trim_end_matches('/'))?;
                    fs::hard_link(src, &extract_target)?;
                }
            }
            _ => {
                if let Ok(m) = fs::symlink_metadata(&extract_target) {
                    if m.is_dir() {
                        return Err(io::Error::new(
                            io::ErrorKind::AlreadyExists,
                            format!(
                                "cannot overwrite directory with file: {}",
                                extract_target.display()
                            ),
                        )
                        .into());
                    }
                    let _ = fs::remove_file(&extract_target);
                }
                let mut out = File::create(&extract_target)?;
                let mut buf = [0u8; 32 * 1024];
                loop {
                    let n = entry.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buf[..n])?;
                }
                out.flush()?;
                apply_entry_metadata(&extract_target, entry_uid, entry_gid, entry_mtime);
                // Set permissions after lchown so setuid/setgid bits (e.g. sudo 4755) are preserved.
                let _ = fs::set_permissions(
                    &extract_target,
                    fs::Permissions::from_mode(mode & 0o7777),
                );
            }
        }

        let pkg_md5 = if backup_idx.is_some() && extract_target.is_file() {
            md5_file(&extract_target).ok()
        } else {
            None
        };
        if let (Some(idx), Some(h)) = (backup_idx, &pkg_md5) {
            new_pkg.backup[idx].hash = h.clone();
        }

        if in_noupgrade {
            let msg = format!("{} installed as {}", dest.display(), extract_target.display());
            on_warn(&msg);
            log_action(ctx.log_file, ctx.usesyslog, "ALPM", &format!("warning: {msg}"));
        } else if need_backup {
            let hash_local = md5_file(&dest).ok();
            let hash_pkg = pkg_md5.or_else(|| md5_file(&extract_target).ok());
            match (
                hash_local.as_deref(),
                hash_pkg.as_deref(),
                old_backup_hash.as_deref(),
            ) {
                (Some(hl), Some(hp), _) if hl == hp => {
                    fs::rename(&extract_target, &dest)?;
                }
                (_, Some(hp), Some(ho)) if ho == hp => {
                    let _ = fs::remove_file(&extract_target);
                }
                (Some(hl), _, Some(ho)) if ho == hl => {
                    fs::rename(&extract_target, &dest)?;
                }
                _ => {
                    let msg = format!("{} installed as {}", dest.display(), extract_target.display());
                    on_warn(&msg);
                    log_action(ctx.log_file, ctx.usesyslog, "ALPM", &format!("warning: {msg}"));
                }
            }
        }
    }

    Ok(())
}
