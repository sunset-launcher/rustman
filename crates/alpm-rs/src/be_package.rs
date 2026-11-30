//! Package archive backend (`.pkg.tar.{zst,gz,xz,tar}`) (`lib/libalpm/be_package.c`).

use std::fs::{self, File};
use std::io::{self, Cursor, Read};
use std::path::Path;

use flate2::read::GzDecoder;
use tar::Archive;

use crate::error::{AlpmError, Errno, Result};
use crate::filelist::{FileEntry, FileList};
use crate::package::{Backup, Package, PkgFrom, PkgReason, PkgXData};
use crate::util::normalize_archive_path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compression {
    Zstd,
    Gzip,
    Xz,
    Plain,
}

pub fn detect_compression(path: &Path) -> io::Result<Compression> {
    let mut f = File::open(path)?;
    let mut magic = [0u8; 6];
    let n = f.read(&mut magic)?;
    if n >= 4 && magic[..4] == [0x28, 0xb5, 0x2f, 0xfd] {
        return Ok(Compression::Zstd);
    }
    if n >= 2 && magic[..2] == [0x1f, 0x8b] {
        return Ok(Compression::Gzip);
    }
    if n >= 6 && magic[..6] == [0xfd, 0x37, 0x7a, 0x58, 0x5a, 0x00] {
        return Ok(Compression::Xz);
    }
    Ok(Compression::Plain)
}

pub fn open_tar_reader(path: &Path) -> io::Result<Box<dyn Read>> {
    match detect_compression(path)? {
        Compression::Zstd => Ok(Box::new(zstd::stream::read::Decoder::new(File::open(
            path,
        )?)?)),
        Compression::Gzip => Ok(Box::new(GzDecoder::new(File::open(path)?))),
        Compression::Xz => {
            let mut f = io::BufReader::new(File::open(path)?);
            let mut out = Vec::new();
            lzma_rs::xz_decompress(&mut f, &mut out)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("xz: {e}")))?;
            Ok(Box::new(Cursor::new(out)))
        }
        Compression::Plain => Ok(Box::new(File::open(path)?)),
    }
}

pub fn is_metadata_entry(norm: &str) -> bool {
    matches!(
        norm,
        ".PKGINFO" | ".MTREE" | ".INSTALL" | ".CHANGELOG" | ".BUILDINFO"
    )
}

#[derive(Clone, Debug, Default)]
pub struct PkgArchiveInfo {
    pub pkg: Package,
    pub install_script: Option<String>,
    pub changelog: Option<String>,
    pub mtree_bytes: Option<Vec<u8>>,
}

pub fn parse_pkginfo(text: &str) -> Package {
    let mut p = Package {
        reason: PkgReason::Explicit,
        origin: PkgFrom::File,
        ..Default::default()
    };
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r').trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim();
        match key {
            "pkgname" => p.name = val.to_string(),
            "pkgbase" => p.base = val.to_string(),
            "pkgver" => p.version = val.to_string(),
            "pkgdesc" => p.desc = val.to_string(),
            "url" => p.url = val.to_string(),
            "builddate" => p.builddate = val.parse().unwrap_or(0),
            "packager" => p.packager = val.to_string(),
            "size" => p.isize = val.parse().unwrap_or(0),
            "arch" => p.arch = val.to_string(),
            "license" => p.licenses.push(val.to_string()),
            "group" => p.groups.push(val.to_string()),
            "depend" => p.depends.push(val.to_string()),
            "optdepend" => p.optdepends.push(val.to_string()),
            "makedepend" => p.makedepends.push(val.to_string()),
            "checkdepend" => p.checkdepends.push(val.to_string()),
            "conflict" => p.conflicts.push(val.to_string()),
            "provides" => p.provides.push(val.to_string()),
            "replaces" => p.replaces.push(val.to_string()),
            "backup" => p.backup.push(Backup {
                name: val.trim_start_matches('/').to_string(),
                hash: String::new(),
            }),
            "xdata" => {
                if let Some((xk, xv)) = val.split_once('=') {
                    p.xdata.push(PkgXData {
                        name: xk.to_string(),
                        value: xv.to_string(),
                    });
                }
            }
            _ => {}
        }
    }
    if p.base.is_empty() {
        p.base = p.name.clone();
    }
    p
}

pub fn pkg_load(path: &Path) -> Result<PkgArchiveInfo> {
    let reader = open_tar_reader(path)
        .map_err(|e| AlpmError::with_detail(Errno::PkgOpen, format!("{}: {e}", path.display())))?;
    let mut ar = Archive::new(reader);
    let mut pkginfo_text = None;
    let mut install_script = None;
    let mut changelog = None;
    let mut mtree_bytes = None;
    let mut file_entries = Vec::new();

    for entry in ar
        .entries()
        .map_err(|e| AlpmError::with_detail(Errno::Libarchive, e.to_string()))?
    {
        let mut entry = entry
            .map_err(|e| AlpmError::with_detail(Errno::Libarchive, e.to_string()))?;
        let ep = entry
            .path()
            .map_err(|e| AlpmError::with_detail(Errno::Libarchive, e.to_string()))?
            .to_path_buf();
        let norm = normalize_archive_path(&ep);
        if norm == ".PKGINFO" {
            let mut s = String::new();
            entry.read_to_string(&mut s)?;
            pkginfo_text = Some(s);
        } else if norm == ".INSTALL" {
            let mut s = String::new();
            entry.read_to_string(&mut s)?;
            install_script = Some(s);
        } else if norm == ".CHANGELOG" {
            let mut s = String::new();
            entry.read_to_string(&mut s)?;
            changelog = Some(s);
        } else if norm == ".MTREE" {
            let mut b = Vec::new();
            entry.read_to_end(&mut b)?;
            mtree_bytes = Some(b);
        } else if !is_metadata_entry(&norm) && !norm.is_empty() {
            let is_dir = entry.header().entry_type().is_dir();
            let mode = entry.header().mode().unwrap_or(0o644)
                | if is_dir {
                    libc::S_IFDIR
                } else if entry.header().entry_type().is_symlink() {
                    libc::S_IFLNK
                } else {
                    libc::S_IFREG
                };
            let size = entry.header().size().unwrap_or(0);
            let name = if is_dir && !norm.ends_with('/') {
                format!("{norm}/")
            } else {
                norm
            };
            file_entries.push(FileEntry { name, size, mode });
        }
    }

    let text = pkginfo_text.ok_or_else(|| {
        AlpmError::with_detail(
            Errno::PkgInvalid,
            format!("{}: missing .PKGINFO", path.display()),
        )
    })?;
    let mut pkg = parse_pkginfo(&text);
    pkg.files = FileList {
        files: file_entries,
    };
    pkg.files.sort();
    pkg.size = fs::metadata(path)?.len();
    pkg.filename = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    pkg.origin = PkgFrom::File;
    pkg.origin_file = Some(path.to_path_buf());
    pkg.has_scriptlet = install_script.is_some();
    pkg.has_changelog = changelog.is_some();

    Ok(PkgArchiveInfo {
        pkg,
        install_script,
        changelog,
        mtree_bytes,
    })
}
