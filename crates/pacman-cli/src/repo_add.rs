//! `repo-add` / `repo-remove` / `rustman-repo-add` — create or update `.db.tar.*` and `.files.tar.*` repositories.

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use alpm_rs::be_package::{open_tar_reader, pkg_load};
use alpm_rs::package::{parse_sections, Package, PkgFrom};
use alpm_rs::util::{base64_encode, md5_file, normalize_archive_path, sha256_file};
use alpm_rs::version::vercmp;

fn write_db_tar<W: Write>(
    writer: W,
    pkgs: &BTreeMap<String, Package>,
    include_files: bool,
) -> io::Result<()> {
    let mut builder = tar::Builder::new(writer);
    for pkg in pkgs.values() {
        let dir = pkg.dir_name();
        let mut dh = tar::Header::new_gnu();
        dh.set_entry_type(tar::EntryType::Directory);
        dh.set_size(0);
        dh.set_mode(0o755);
        dh.set_cksum();
        builder.append_data(&mut dh, format!("{dir}/"), io::empty())?;

        let desc = pkg.to_sync_desc();
        let bytes = desc.as_bytes();
        let mut fh = tar::Header::new_gnu();
        fh.set_size(bytes.len() as u64);
        fh.set_mode(0o644);
        fh.set_cksum();
        builder.append_data(&mut fh, format!("{dir}/desc"), bytes)?;

        if include_files && !pkg.files.files.is_empty() {
            let ftxt = pkg.to_sync_files();
            let fbytes = ftxt.as_bytes();
            let mut ffh = tar::Header::new_gnu();
            ffh.set_size(fbytes.len() as u64);
            ffh.set_mode(0o644);
            ffh.set_cksum();
            builder.append_data(&mut ffh, format!("{dir}/files"), fbytes)?;
        }
    }
    builder.finish()?;
    Ok(())
}

fn load_existing(db_path: &Path) -> io::Result<BTreeMap<String, Package>> {
    let mut pkgs = BTreeMap::new();
    if !db_path.is_file() {
        return Ok(pkgs);
    }
    let reader = open_tar_reader(db_path)?;
    let mut ar = tar::Archive::new(reader);
    let mut by_dir: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    for entry in ar.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type().is_dir() {
            continue;
        }
        let p = entry.path()?.to_path_buf();
        let norm = normalize_archive_path(&p);
        let Some((dir, fname)) = norm.rsplit_once('/') else {
            continue;
        };
        if matches!(fname, "desc" | "depends" | "files") {
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            let sec = parse_sections(&text);
            let m = by_dir.entry(dir.to_string()).or_default();
            for (k, v) in sec {
                m.insert(k, v);
            }
        }
    }
    for sec in by_dir.into_values() {
        let pkg = Package::from_sections(&sec, PkgFrom::SyncDb);
        if !pkg.name.is_empty() {
            pkgs.insert(pkg.name.clone(), pkg);
        }
    }
    Ok(pkgs)
}

fn db_symlink_path(db_tar: &Path) -> Option<(PathBuf, String)> {
    let fname = db_tar.file_name()?.to_string_lossy().into_owned();
    if let Some(idx) = fname.find(".db.tar") {
        return Some((db_tar.with_file_name(format!("{}.db", &fname[..idx])), fname));
    }
    if let Some(idx) = fname.find(".files.tar") {
        return Some((
            db_tar.with_file_name(format!("{}.files", &fname[..idx])),
            fname,
        ));
    }
    None
}

fn write_compressed_db(
    db_path: &Path,
    pkgs: &BTreeMap<String, Package>,
    include_files: bool,
    copy_db: bool,
) -> io::Result<()> {
    let tmp = db_path.with_file_name(format!(
        ".{}.tmp.{}",
        db_path.file_name().unwrap_or_default().to_string_lossy(),
        std::process::id()
    ));
    let name_str = db_path.to_string_lossy();
    let res = (|| -> io::Result<()> {
        let f = File::create(&tmp)?;
        if name_str.ends_with(".gz") {
            let mut gz = flate2::write::GzEncoder::new(f, flate2::Compression::default());
            write_db_tar(&mut gz, pkgs, include_files)?;
            gz.finish()?;
        } else if name_str.ends_with(".tar") {
            write_db_tar(f, pkgs, include_files)?;
        } else {
            let mut enc = zstd::stream::write::Encoder::new(f, 3)?;
            write_db_tar(&mut enc, pkgs, include_files)?;
            enc.finish()?;
        }
        fs::rename(&tmp, db_path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res?;

    if let Some((sym_path, target_name)) = db_symlink_path(db_path) {
        let _ = fs::remove_file(&sym_path);
        if copy_db {
            fs::copy(db_path, &sym_path)?;
        } else {
            symlink(&target_name, &sym_path)?;
        }
    }
    Ok(())
}

pub fn run_repo_tool(args: &[String], remove_mode: bool) -> i32 {
    let mut quiet = false;
    let mut only_add_new = false;
    let mut prevent_downgrade = false;
    let mut rm_old_pkgfile = false;
    let mut include_sigs = true;
    let mut copy_db = false;
    let mut pos: Vec<String> = Vec::new();

    for a in args {
        match a.as_str() {
            "-q" | "--quiet" => quiet = true,
            "-n" | "--new" => only_add_new = true,
            "-p" | "--prevent-downgrade" => prevent_downgrade = true,
            "-R" | "--remove" => rm_old_pkgfile = true,
            "--include-sigs" => include_sigs = true,
            "--copy-db" => copy_db = true,
            "--nocolor" => {}
            "-h" | "--help" => {
                println!("usage: repo-add [-q] [-n] [-p] [-R] [--include-sigs] [--copy-db] <repo.db.tar.*> <pkg.pkg.tar.*>...");
                println!("       repo-remove [-q] [--copy-db] <repo.db.tar.*> <pkgname>...");
                return 0;
            }
            _ => pos.push(a.clone()),
        }
    }

    if pos.len() < 2 {
        eprintln!("usage: repo-add [-q] <repo.db.tar.*> <pkg.pkg.tar.*>...");
        return 2;
    }

    let db_path = PathBuf::from(&pos[0]);
    if let Some(parent) = db_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Err(e) = fs::create_dir_all(parent) {
            eprintln!("error: cannot create {}: {e}", parent.display());
            return 1;
        }
    }

    let mut pkgs = match load_existing(&db_path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("error: reading {}: {e}", db_path.display());
            return 1;
        }
    };

    if remove_mode {
        for name in &pos[1..] {
            if let Some(old) = pkgs.remove(name) {
                if !quiet {
                    println!("==> Removing package '{name}'...");
                }
                if rm_old_pkgfile && !old.filename.is_empty() {
                    if let Some(parent) = db_path.parent() {
                        let _ = fs::remove_file(parent.join(&old.filename));
                    }
                }
            } else {
                eprintln!("warning: package '{name}' not found in repository");
            }
        }
    } else {
        for p_str in &pos[1..] {
            let pkg_path = Path::new(p_str);
            let mut info = match pkg_load(pkg_path) {
                Ok(i) => i,
                Err(e) => {
                    eprintln!("error: reading {}: {e}", pkg_path.display());
                    return 1;
                }
            };
            if let Some(existing) = pkgs.get(&info.pkg.name) {
                if only_add_new {
                    if !quiet {
                        eprintln!("warning: An entry for '{}' already existed", info.pkg.dir_name());
                    }
                    continue;
                }
                if prevent_downgrade && vercmp(&existing.version, &info.pkg.version) == Ordering::Greater {
                    if !quiet {
                        eprintln!(
                            "warning: Skipping '{}': newer version '{}' already in database",
                            info.pkg.name, existing.version
                        );
                    }
                    continue;
                }
                if rm_old_pkgfile && !existing.filename.is_empty() && existing.filename != info.pkg.filename {
                    if let Some(parent) = db_path.parent() {
                        let _ = fs::remove_file(parent.join(&existing.filename));
                    }
                }
            }
            info.pkg.md5sum = md5_file(pkg_path).unwrap_or_default();
            info.pkg.sha256sum = sha256_file(pkg_path).unwrap_or_default();
            if include_sigs {
                let sig_path = PathBuf::from(format!("{}.sig", pkg_path.display()));
                if sig_path.is_file() {
                    if let Ok(sig_bytes) = fs::read(&sig_path) {
                        info.pkg.base64_sig = base64_encode(&sig_bytes);
                    }
                }
            }
            if !quiet {
                println!("==> Adding package '{}'...", pkg_path.display());
            }
            pkgs.insert(info.pkg.name.clone(), info.pkg);
        }
    }

    let db_fname = db_path.file_name().unwrap_or_default().to_string_lossy();
    let is_files_db = db_fname.contains(".files.tar");
    if let Err(e) = write_compressed_db(&db_path, &pkgs, is_files_db, copy_db) {
        eprintln!("error: writing {}: {e}", db_path.display());
        return 1;
    }

    // Also update sibling .files.tar.* if adding/removing against .db.tar.* and sibling exists,
    // or create .files.tar.* alongside when adding packages like upstream repo-add!
    if let Some(files_name) = db_fname.find(".db.tar").map(|idx| {
        format!("{}.files.tar{}", &db_fname[..idx], &db_fname[idx + ".db.tar".len()..])
    }) {
        let files_path = db_path.with_file_name(files_name);
        if let Err(e) = write_compressed_db(&files_path, &pkgs, true, copy_db) {
            eprintln!("warning: writing {}: {e}", files_path.display());
        }
    }

    0
}
