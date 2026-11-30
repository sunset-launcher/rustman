//! Package file removal, `.pacsave` handling, and remove scriptlets (`lib/libalpm/remove.c`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::add::run_scriptlet;
use crate::be_local::LocalDb;
use crate::error::Result;
use crate::log::log_action;
use crate::package::Package;
use crate::trans::TransContext;
use crate::util::{fnmatch_patterns, md5_file, safe_root_join};

fn shift_pacsave(path: &Path) {
    let pacsave = PathBuf::from(format!("{}.pacsave", path.display()));
    if !pacsave.exists() {
        return;
    }
    let mut idx = 1usize;
    loop {
        let candidate = PathBuf::from(format!("{}.pacsave.{idx}", path.display()));
        if !candidate.exists() {
            let _ = fs::rename(&pacsave, &candidate);
            break;
        }
        idx += 1;
    }
}

pub fn remove_single_pkg(
    ctx: &TransContext<'_>,
    local: &mut LocalDb,
    old_pkg: &Package,
    new_pkg: Option<&Package>,
    on_warn: &mut dyn FnMut(&str),
) -> Result<()> {
    let is_true_remove = new_pkg.is_none();
    let scriptlet = local
        .scriptlet_path(old_pkg)
        .and_then(|p| fs::read_to_string(p).ok());

    if is_true_remove && !ctx.opts.noscriptlet {
        if let Some(sc) = &scriptlet {
            run_scriptlet(
                ctx.root_dir,
                sc,
                "pre_remove",
                &old_pkg.version,
                None,
                on_warn,
            );
        }
    }

    if !ctx.opts.dbonly {
        for f in old_pkg.files.files.iter().rev() {
            let raw_file = &f.name;
            let rel_no_slash = raw_file.trim_start_matches('/').trim_end_matches('/');
            if rel_no_slash.is_empty() {
                continue;
            }
            if fnmatch_patterns(ctx.no_upgrade, rel_no_slash) {
                continue;
            }
            if let Some(np) = new_pkg {
                if np.need_backup(rel_no_slash).is_some() && np.files.contains(rel_no_slash) {
                    continue;
                }
            }

            let full = safe_root_join(ctx.root_dir, rel_no_slash)?;
            let Ok(meta) = fs::symlink_metadata(&full) else {
                continue;
            };

            if raw_file.ends_with('/') || meta.is_dir() {
                if let Some(np) = new_pkg {
                    if np.files.contains(rel_no_slash) {
                        continue;
                    }
                }
                let still_owned = local
                    .packages
                    .values()
                    .any(|other| other.name != old_pkg.name && other.files.contains(rel_no_slash));
                if !still_owned {
                    let _ = fs::remove_dir(&full);
                }
            } else {
                let still_owned = local
                    .packages
                    .values()
                    .any(|other| other.name != old_pkg.name && other.files.contains(rel_no_slash));
                if still_owned {
                    continue;
                }
                if is_true_remove {
                    if let Some(b) = old_pkg.need_backup(rel_no_slash) {
                        if !ctx.opts.nosave && !b.hash.is_empty() {
                            if let Ok(cur_hash) = md5_file(&full) {
                                if cur_hash != b.hash {
                                    shift_pacsave(&full);
                                    let pacsave =
                                        PathBuf::from(format!("{}.pacsave", full.display()));
                                    fs::rename(&full, &pacsave)?;
                                    let msg =
                                        format!("{} saved as {}", full.display(), pacsave.display());
                                    on_warn(&msg);
                                    log_action(
                                        ctx.log_file,
                                        ctx.usesyslog,
                                        "ALPM",
                                        &format!("warning: {msg}"),
                                    );
                                    continue;
                                }
                            }
                        }
                    }
                }
                let _ = fs::remove_file(&full);
            }
        }
    }

    if is_true_remove && !ctx.opts.noscriptlet {
        if let Some(sc) = &scriptlet {
            run_scriptlet(
                ctx.root_dir,
                sc,
                "post_remove",
                &old_pkg.version,
                None,
                on_warn,
            );
        }
    }

    local.remove_pkg(&old_pkg.name)?;
    Ok(())
}
