//! Package file verification (`-Qk` fast check and `-Qkk` `.MTREE` full property check) (`src/pacman/check.c`).

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

use alpm_rs::be_local::LocalDb;
use alpm_rs::mtree::{parse_mtree, MtreeType};
use alpm_rs::package::Package;
use alpm_rs::util::{fnmatch_patterns, md5_file, sha256_file};

pub fn check_pkg_fast(
    pkg: &Package,
    root_dir: &Path,
    no_extract: &[String],
    quiet: bool,
) -> bool {
    let mut errors = 0usize;
    let total = pkg.files.files.len();
    for f in &pkg.files.files {
        let rel = f.name.trim_start_matches('/').trim_end_matches('/');
        if rel.is_empty() {
            continue;
        }
        let full = root_dir.join(rel);
        match fs::symlink_metadata(&full) {
            Err(_) => {
                if fnmatch_patterns(no_extract, rel) {
                    continue;
                }
                errors += 1;
                if quiet {
                    println!("{} {}", pkg.name, full.display());
                } else {
                    eprintln!(
                        "warning: {}: {} (No such file or directory)",
                        pkg.name,
                        full.display()
                    );
                }
            }
            Ok(meta) => {
                let expect_dir = f.name.ends_with('/');
                if expect_dir != meta.is_dir() {
                    errors += 1;
                    if !quiet {
                        eprintln!(
                            "warning: {}: {} (File type mismatch)",
                            pkg.name,
                            full.display()
                        );
                    }
                }
            }
        }
    }
    if !quiet {
        println!(
            "{}: {} total files, {} missing files",
            pkg.name, total, errors
        );
    }
    errors == 0
}

pub fn check_pkg_full(
    pkg: &Package,
    local: &LocalDb,
    root_dir: &Path,
    no_extract: &[String],
    quiet: bool,
) -> bool {
    let Some(mtree_raw) = local.mtree_bytes(pkg) else {
        if !quiet {
            println!("{}: no mtree file", pkg.name);
        }
        return true;
    };
    let entries = match parse_mtree(&mtree_raw) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("error: {}: invalid mtree file ({e})", pkg.name);
            return false;
        }
    };

    let mut total_errors = 0usize;
    let mut file_count = 0usize;

    for ent in &entries {
        if ent.path.starts_with('.') {
            continue;
        }
        file_count += 1;
        let rel = ent.path.trim_start_matches('/').trim_end_matches('/');
        let full = root_dir.join(rel);
        let Ok(meta) = fs::symlink_metadata(&full) else {
            if fnmatch_patterns(no_extract, rel) {
                continue;
            }
            total_errors += 1;
            if quiet {
                println!("{} {}", pkg.name, full.display());
            } else {
                eprintln!(
                    "warning: {}: {} (No such file or directory)",
                    pkg.name,
                    full.display()
                );
            }
            continue;
        };

        let is_backup = pkg.need_backup(rel).is_some();
        let mut file_errs = 0usize;

        let ft_ok = match ent.kind {
            MtreeType::File => meta.is_file(),
            MtreeType::Dir => meta.is_dir(),
            MtreeType::Link => meta.file_type().is_symlink(),
            MtreeType::Other => true,
        };
        if !ft_ok {
            file_errs += 1;
            if !quiet {
                eprintln!(
                    "warning: {}: {} (File type mismatch)",
                    pkg.name,
                    full.display()
                );
            }
        }

        if let Some(uid) = ent.uid {
            if meta.uid() != uid {
                file_errs += 1;
                if !quiet {
                    eprintln!("warning: {}: {} (UID mismatch)", pkg.name, full.display());
                }
            }
        }
        if let Some(gid) = ent.gid {
            if meta.gid() != gid {
                file_errs += 1;
                if !quiet {
                    eprintln!("warning: {}: {} (GID mismatch)", pkg.name, full.display());
                }
            }
        }
        if let Some(mode) = ent.mode {
            let fs_mode = meta.permissions().mode() & 0o7777;
            if fs_mode != mode && ent.kind != MtreeType::Link {
                file_errs += 1;
                if !quiet {
                    eprintln!(
                        "warning: {}: {} (Permissions mismatch)",
                        pkg.name,
                        full.display()
                    );
                }
            }
        }

        if ent.kind == MtreeType::Link && meta.file_type().is_symlink() {
            if let Some(exp_link) = &ent.link {
                if fs::read_link(&full).ok().as_deref() != Some(Path::new(exp_link)) {
                    file_errs += 1;
                    if !quiet {
                        eprintln!(
                            "warning: {}: {} (Symlink path mismatch)",
                            pkg.name,
                            full.display()
                        );
                    }
                }
            }
        }

        if ent.kind == MtreeType::File && meta.is_file() {
            if let Some(sz) = ent.size {
                if meta.len() != sz && !is_backup {
                    file_errs += 1;
                    if !quiet {
                        eprintln!("warning: {}: {} (Size mismatch)", pkg.name, full.display());
                    }
                }
            }
            if let Some(t) = ent.time {
                if meta.mtime() != t && !is_backup {
                    file_errs += 1;
                    if !quiet {
                        eprintln!(
                            "warning: {}: {} (Modification time mismatch)",
                            pkg.name,
                            full.display()
                        );
                    }
                }
            }
            if let Some(sha) = &ent.sha256 {
                if !is_backup && sha256_file(&full).ok().as_deref() != Some(sha.as_str()) {
                    file_errs += 1;
                    if !quiet {
                        eprintln!(
                            "warning: {}: {} (SHA256 checksum mismatch)",
                            pkg.name,
                            full.display()
                        );
                    }
                }
            } else if let Some(md5) = &ent.md5 {
                if !is_backup && md5_file(&full).ok().as_deref() != Some(md5.as_str()) {
                    file_errs += 1;
                    if !quiet {
                        eprintln!(
                            "warning: {}: {} (MD5 checksum mismatch)",
                            pkg.name,
                            full.display()
                        );
                    }
                }
            }
        }

        if file_errs > 0 {
            total_errors += 1;
            if quiet {
                println!("{} {}", pkg.name, full.display());
            }
        }
    }

    if !quiet {
        println!(
            "{}: {} total files, {} altered files",
            pkg.name, file_count, total_errors
        );
    }
    total_errors == 0
}
