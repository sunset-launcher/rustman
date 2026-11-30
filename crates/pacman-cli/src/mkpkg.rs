//! `rustman-mkpkg` — package a staged `DESTDIR` directory into an Arch `.pkg.tar.zst` archive with `.PKGINFO` and `.MTREE`.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use alpm_rs::util::sha256_file;
use flate2::write::GzEncoder;
use flate2::Compression;

#[derive(Default)]
struct MkpkgOpts {
    dir: Option<PathBuf>,
    out: Option<PathBuf>,
    name: String,
    base: String,
    version: String,
    desc: String,
    url: String,
    arch: String,
    packager: String,
    licenses: Vec<String>,
    groups: Vec<String>,
    depends: Vec<String>,
    optdepends: Vec<String>,
    provides: Vec<String>,
    conflicts: Vec<String>,
    replaces: Vec<String>,
    backup: Vec<String>,
    install_script: Option<PathBuf>,
}

fn collect_paths(root: &Path, cur: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    let mut entries: Vec<PathBuf> = fs::read_dir(cur)?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .collect();
    entries.sort();
    for p in entries {
        let rel = p.strip_prefix(root).unwrap().to_path_buf();
        let meta = fs::symlink_metadata(&p)?;
        out.push(rel);
        if meta.is_dir() {
            collect_paths(root, &p, out)?;
        }
    }
    Ok(())
}

fn escape_mtree(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b == b'\\' || b == b' ' || b == b'\t' || b == b'\n' || b == b'#' {
            out.push_str(&format!("\\{:03o}", b));
        } else {
            out.push(b as char);
        }
    }
    out
}

pub fn run_mkpkg(args: &[String]) -> i32 {
    let mut o = MkpkgOpts {
        arch: std::env::consts::ARCH.to_string(),
        packager: "Sunrise Builder <builder@sunrise.local>".to_string(),
        ..Default::default()
    };

    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        let take = |idx: &mut usize| -> Option<String> {
            *idx += 1;
            args.get(*idx).cloned()
        };
        match a.as_str() {
            "-h" | "--help" => {
                println!("usage: rustman-mkpkg --dir <stagedir> --out <pkg.pkg.tar.zst> --name <pkg> --version <ver> [options]");
                return 0;
            }
            "--dir" => o.dir = take(&mut i).map(PathBuf::from),
            "--out" => o.out = take(&mut i).map(PathBuf::from),
            "--name" => o.name = take(&mut i).unwrap_or_default(),
            "--base" => o.base = take(&mut i).unwrap_or_default(),
            "--version" => o.version = take(&mut i).unwrap_or_default(),
            "--desc" => o.desc = take(&mut i).unwrap_or_default(),
            "--url" => o.url = take(&mut i).unwrap_or_default(),
            "--arch" => o.arch = take(&mut i).unwrap_or_default(),
            "--packager" => o.packager = take(&mut i).unwrap_or_default(),
            "--license" => {
                if let Some(v) = take(&mut i) {
                    o.licenses.push(v);
                }
            }
            "--group" => {
                if let Some(v) = take(&mut i) {
                    o.groups.push(v);
                }
            }
            "--depend" => {
                if let Some(v) = take(&mut i) {
                    o.depends.push(v);
                }
            }
            "--optdepend" => {
                if let Some(v) = take(&mut i) {
                    o.optdepends.push(v);
                }
            }
            "--provides" => {
                if let Some(v) = take(&mut i) {
                    o.provides.push(v);
                }
            }
            "--conflict" => {
                if let Some(v) = take(&mut i) {
                    o.conflicts.push(v);
                }
            }
            "--replaces" => {
                if let Some(v) = take(&mut i) {
                    o.replaces.push(v);
                }
            }
            "--backup" => {
                if let Some(v) = take(&mut i) {
                    o.backup.push(v.trim_start_matches('/').to_string());
                }
            }
            "--install" => o.install_script = take(&mut i).map(PathBuf::from),
            other => {
                eprintln!("error: unknown option '{other}'");
                return 2;
            }
        }
        i += 1;
    }

    let (Some(stage_dir), Some(out_path)) = (o.dir, o.out) else {
        eprintln!("error: --dir and --out are required");
        return 2;
    };
    if o.name.is_empty() || o.version.is_empty() {
        eprintln!("error: --name and --version are required");
        return 2;
    }
    if o.base.is_empty() {
        o.base = o.name.clone();
    }

    let mut rel_paths = Vec::new();
    if let Err(e) = collect_paths(&stage_dir, &stage_dir, &mut rel_paths) {
        eprintln!("error: scanning {}: {e}", stage_dir.display());
        return 1;
    }

    let mut total_size = 0u64;
    for rel in &rel_paths {
        let full = stage_dir.join(rel);
        if let Ok(m) = fs::symlink_metadata(&full) {
            if m.is_file() {
                total_size += m.len();
            }
        }
    }

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let mut pkginfo = format!(
        "# Generated by rustman-mkpkg\npkgname = {}\npkgbase = {}\npkgver = {}\npkgdesc = {}\nurl = {}\nbuilddate = {now}\npackager = {}\nsize = {total_size}\narch = {}\n",
        o.name, o.base, o.version, o.desc, o.url, o.packager, o.arch
    );
    for l in &o.licenses {
        pkginfo.push_str(&format!("license = {l}\n"));
    }
    for g in &o.groups {
        pkginfo.push_str(&format!("group = {g}\n"));
    }
    for d in &o.depends {
        pkginfo.push_str(&format!("depend = {d}\n"));
    }
    for od in &o.optdepends {
        pkginfo.push_str(&format!("optdepend = {od}\n"));
    }
    for p in &o.provides {
        pkginfo.push_str(&format!("provides = {p}\n"));
    }
    for c in &o.conflicts {
        pkginfo.push_str(&format!("conflict = {c}\n"));
    }
    for r in &o.replaces {
        pkginfo.push_str(&format!("replaces = {r}\n"));
    }
    for b in &o.backup {
        pkginfo.push_str(&format!("backup = {b}\n"));
    }

    let install_bytes = match &o.install_script {
        Some(p) => match fs::read(p) {
            Ok(b) => Some(b),
            Err(e) => {
                eprintln!("error: reading {}: {e}", p.display());
                return 1;
            }
        },
        None => None,
    };

    // Build .MTREE
    let mut mtree_txt = String::from("#mtree\n/set type=file uid=0 gid=0 mode=644\n");
    let mut dir_set = BTreeSet::new();
    for rel in &rel_paths {
        let full = stage_dir.join(rel);
        let Ok(meta) = fs::symlink_metadata(&full) else {
            continue;
        };
        let mode = meta.permissions().mode() & 0o7777;
        let mtime = meta.mtime();
        let rel_s = escape_mtree(&rel.to_string_lossy());
        if meta.is_dir() {
            dir_set.insert(rel.clone());
            mtree_txt.push_str(&format!("./{rel_s} time={mtime}.0 mode={mode:o} type=dir\n"));
        } else if meta.file_type().is_symlink() {
            if let Ok(tgt) = fs::read_link(&full) {
                let tgt_s = escape_mtree(&tgt.to_string_lossy());
                mtree_txt.push_str(&format!(
                    "./{rel_s} time={mtime}.0 mode=777 type=link link={tgt_s}\n"
                ));
            }
        } else if meta.is_file() {
            let sha = sha256_file(&full).unwrap_or_default();
            mtree_txt.push_str(&format!(
                "./{rel_s} time={mtime}.0 mode={mode:o} size={} sha256digest={sha}\n",
                meta.len()
            ));
        }
    }

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    if gz.write_all(mtree_txt.as_bytes()).is_err() {
        return 1;
    }
    let Ok(mtree_gz) = gz.finish() else {
        return 1;
    };

    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        let _ = fs::create_dir_all(parent);
    }

    let res = (|| -> io::Result<()> {
        let f = File::create(&out_path)?;
        let mut enc = zstd::stream::write::Encoder::new(f, 3)?;
        let mut ar = tar::Builder::new(&mut enc);
        ar.follow_symlinks(false);

        let mut append_bytes = |name: &str, data: &[u8], mode: u32| -> io::Result<()> {
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_mode(mode);
            h.set_mtime(now);
            h.set_uid(0);
            h.set_gid(0);
            h.set_cksum();
            ar.append_data(&mut h, name, data)
        };

        append_bytes(".PKGINFO", pkginfo.as_bytes(), 0o644)?;
        append_bytes(".MTREE", &mtree_gz, 0o644)?;
        if let Some(ib) = &install_bytes {
            append_bytes(".INSTALL", ib, 0o644)?;
        }

        for rel in &rel_paths {
            let full = stage_dir.join(rel);
            let meta = fs::symlink_metadata(&full)?;
            let rel_str = rel.to_string_lossy();
            let mode = meta.permissions().mode() & 0o7777;
            if meta.is_dir() {
                let mut h = tar::Header::new_gnu();
                h.set_entry_type(tar::EntryType::Directory);
                h.set_size(0);
                h.set_mode(mode);
                h.set_mtime(meta.mtime() as u64);
                h.set_uid(0);
                h.set_gid(0);
                h.set_cksum();
                ar.append_data(&mut h, format!("{rel_str}/"), io::empty())?;
            } else if meta.file_type().is_symlink() {
                let tgt = fs::read_link(&full)?;
                let mut h = tar::Header::new_gnu();
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_size(0);
                h.set_mode(0o777);
                h.set_mtime(meta.mtime() as u64);
                h.set_link_name(tgt)?;
                h.set_cksum();
                ar.append_data(&mut h, rel_str.as_ref(), io::empty())?;
            } else if meta.is_file() {
                let bytes = fs::read(&full)?;
                let mut h = tar::Header::new_gnu();
                h.set_size(bytes.len() as u64);
                h.set_mode(mode);
                h.set_mtime(meta.mtime() as u64);
                h.set_uid(0);
                h.set_gid(0);
                h.set_cksum();
                ar.append_data(&mut h, rel_str.as_ref(), bytes.as_slice())?;
            }
        }
        ar.finish()?;
        drop(ar);
        enc.finish()?;
        Ok(())
    })();

    if let Err(e) = res {
        eprintln!("error: writing {}: {e}", out_path.display());
        return 1;
    }

    println!("==> Built {}", out_path.display());
    0
}
