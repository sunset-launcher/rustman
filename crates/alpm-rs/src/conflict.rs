//! Package & file conflict detection (`lib/libalpm/conflict.c`).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::Path;

use crate::be_local::LocalDb;
use crate::deps::Depend;
use crate::error::{AlpmError, Errno, Result};
use crate::package::Package;
use crate::util::{fnmatch_patterns, safe_root_join};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileConflict {
    pub target: String,
    pub file: String,
    pub owner: Option<String>,
}

pub fn packages_conflict(a: &Package, b: &Package) -> bool {
    if a.name == b.name {
        return false;
    }
    a.conflicts
        .iter()
        .any(|c| Depend::parse(c).satisfied_by_pkg(b))
        || b.conflicts
            .iter()
            .any(|c| Depend::parse(c).satisfied_by_pkg(a))
}

pub fn check_file_conflicts(
    root_dir: &Path,
    no_extract: &[String],
    no_upgrade: &[String],
    overwrite_globs: &[String],
    local: &LocalDb,
    installs: &[(&Package, Option<&Package>)],
    removals: &[&Package],
) -> Result<()> {
    let mut replacing_or_removing: HashSet<&str> = HashSet::new();
    for (p, _) in installs {
        replacing_or_removing.insert(p.name.as_str());
    }
    for r in removals {
        replacing_or_removing.insert(r.name.as_str());
    }

    let mut tx_files: BTreeMap<String, String> = BTreeMap::new();
    let mut conflicts: Vec<FileConflict> = Vec::new();

    for (inst, old_pkg) in installs {
        for f in &inst.files.files {
            if f.name.ends_with('/') {
                continue;
            }
            let rel = f.name.trim_start_matches('/');
            if fnmatch_patterns(no_extract, rel) {
                continue;
            }
            if let Some(prev) = tx_files.get(rel) {
                if prev != &inst.name {
                    conflicts.push(FileConflict {
                        target: inst.name.clone(),
                        file: format!("/{rel}"),
                        owner: Some(prev.clone()),
                    });
                }
                continue;
            }
            tx_files.insert(rel.to_string(), inst.name.clone());

            let is_backup_or_noupgrade =
                fnmatch_patterns(no_upgrade, rel) || inst.need_backup(rel).is_some();

            let mut owned_by_other = false;
            for lpkg in local.packages.values() {
                if replacing_or_removing.contains(lpkg.name.as_str()) {
                    continue;
                }
                if lpkg.files.contains(rel) {
                    owned_by_other = true;
                    if !fnmatch_patterns(overwrite_globs, rel) {
                        conflicts.push(FileConflict {
                            target: inst.name.clone(),
                            file: format!("/{rel}"),
                            owner: Some(lpkg.name.clone()),
                        });
                    }
                    break;
                }
            }

            if !owned_by_other && !is_backup_or_noupgrade {
                if let Ok(dest) = safe_root_join(root_dir, rel) {
                    if let Ok(meta) = fs::symlink_metadata(&dest) {
                        let owned_by_self =
                            old_pkg.is_some_and(|old| old.files.contains(rel));
                        if !owned_by_self
                            && !meta.is_dir()
                            && !fnmatch_patterns(overwrite_globs, rel)
                        {
                            conflicts.push(FileConflict {
                                target: inst.name.clone(),
                                file: format!("/{rel}"),
                                owner: None,
                            });
                        }
                    }
                }
            }
        }
    }

    if conflicts.is_empty() {
        Ok(())
    } else {
        let lines: Vec<String> = conflicts
            .into_iter()
            .map(|c| match c.owner {
                Some(o) => format!("{}: {} exists in filesystem (owned by {o})", c.target, c.file),
                None => format!("{}: {} exists in filesystem", c.target, c.file),
            })
            .collect();
        Err(AlpmError::with_detail(
            Errno::FileConflicts,
            format!("failed to commit transaction (conflicting files)\n{}", lines.join("\n")),
        ))
    }
}
