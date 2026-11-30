//! Filesystem mountpoint & disk space check (`lib/libalpm/diskspace.c`).

use std::ffi::CString;
use std::fs;
use std::path::Path;

use crate::error::{AlpmError, Errno, Result};
use crate::package::Package;
use crate::util::{fnmatch_patterns, safe_root_join};

#[derive(Clone, Debug)]
struct MountPoint {
    mount_dir: String,
    bsize: u64,
    bavail: u64,
    read_only: bool,
    blocks_delta: i64,
    used: bool,
}

fn read_mount_points() -> Vec<MountPoint> {
    let Ok(text) = fs::read_to_string("/proc/mounts") else {
        return Vec::new();
    };
    let mut mounts: Vec<MountPoint> = text
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let _dev = parts.next()?;
            let dir = parts.next()?.replace("\\040", " ");
            Some(MountPoint {
                mount_dir: dir,
                bsize: 4096,
                bavail: 0,
                read_only: false,
                blocks_delta: 0,
                used: false,
            })
        })
        .collect();
    // Sort longest paths first so child mountpoints match before parents
    mounts.sort_by(|a, b| b.mount_dir.cmp(&a.mount_dir));
    mounts
}

fn match_mount_idx(mounts: &[MountPoint], path: &str) -> Option<usize> {
    for (idx, mp) in mounts.iter().enumerate() {
        if path.starts_with(&mp.mount_dir) {
            if mp.mount_dir.ends_with('/') {
                return Some(idx);
            }
            let rest = &path[mp.mount_dir.len()..];
            if rest.is_empty() || rest.starts_with('/') {
                return Some(idx);
            }
        }
    }
    None
}

fn load_statvfs(mp: &mut MountPoint) -> bool {
    let Ok(cpath) = CString::new(mp.mount_dir.as_str()) else {
        return false;
    };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(cpath.as_ptr(), &mut st) };
    if rc != 0 {
        return false;
    }
    mp.bsize = if st.f_frsize > 0 {
        st.f_frsize
    } else {
        st.f_bsize.max(1)
    };
    mp.bavail = st.f_bavail;
    mp.read_only = (st.f_flag & libc::ST_RDONLY) != 0;
    true
}

pub fn check_diskspace(
    root_dir: &Path,
    no_extract: &[String],
    installs: &[&Package],
    removals: &[&Package],
) -> Result<()> {
    let mut mounts = read_mount_points();
    if mounts.is_empty() {
        return Ok(());
    }

    let abs_root = fs::canonicalize(root_dir).unwrap_or_else(|_| root_dir.to_path_buf());

    for pkg in removals {
        for f in &pkg.files.files {
            if f.name.ends_with('/') {
                continue;
            }
            if let Ok(full) = safe_root_join(&abs_root, &f.name) {
                let s = full.to_string_lossy();
                if let Ok(meta) = fs::symlink_metadata(&full) {
                    if meta.is_file() {
                        if let Some(idx) = match_mount_idx(&mounts, &s) {
                            if !mounts[idx].used && !load_statvfs(&mut mounts[idx]) {
                                continue;
                            }
                            mounts[idx].used = true;
                            let blk = meta.len().div_ceil(mounts[idx].bsize) as i64;
                            mounts[idx].blocks_delta -= blk;
                        }
                    }
                }
            }
        }
    }

    for pkg in installs {
        for f in &pkg.files.files {
            if f.name.ends_with('/') || fnmatch_patterns(no_extract, &f.name) {
                continue;
            }
            if let Ok(full) = safe_root_join(&abs_root, &f.name) {
                let s = full.to_string_lossy();
                if let Some(idx) = match_mount_idx(&mounts, &s) {
                    if !mounts[idx].used && !load_statvfs(&mut mounts[idx]) {
                        continue;
                    }
                    mounts[idx].used = true;
                    let sz = if f.size > 0 { f.size } else { 0 };
                    let blk = sz.div_ceil(mounts[idx].bsize) as i64;
                    mounts[idx].blocks_delta += blk;
                }
            }
        }
    }

    for mp in &mounts {
        if !mp.used || mp.blocks_delta <= 0 {
            continue;
        }
        if mp.read_only {
            return Err(AlpmError::with_detail(
                Errno::DiskSpace,
                format!("Partition {} is mounted read only", mp.mount_dir),
            ));
        }
        if (mp.blocks_delta as u64) > mp.bavail {
            return Err(AlpmError::with_detail(
                Errno::DiskSpace,
                format!("Partition {} is full", mp.mount_dir),
            ));
        }
    }

    Ok(())
}
