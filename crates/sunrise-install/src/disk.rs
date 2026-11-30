//! Disk partitioning, LUKS2 encryption, BTRFS subvolumes, and fstab generation
//! (ported from `archinstall/lib/disk/filesystem.py`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use crate::hardware::{
    blkid_uuid, has_uefi, partition_path, run_checked, run_with_stdin,
};
use crate::models::{DiskConfig, DiskLayoutMode, FilesystemType};

/// Ensures target mountpoints and LUKS mapping are cleanly released on Drop or finish.
pub struct MountGuard {
    pub target: PathBuf,
    pub luks_name: Option<String>,
    pub mounted: bool,
}

impl MountGuard {
    pub fn unmount_now(&mut self) {
        if !self.mounted {
            return;
        }
        for sub in [
            "run",
            "sys",
            "proc",
            "dev",
            "boot/efi",
            "home",
            "var/log",
            "var/cache/pacman/pkg",
            ".snapshots",
        ] {
            let p = self.target.join(sub);
            if p.exists() {
                let _ = Command::new("umount")
                    .args(["-R", &p.to_string_lossy()])
                    .status();
            }
        }
        let _ = Command::new("umount")
            .args(["-R", &self.target.to_string_lossy()])
            .status();
        if let Some(name) = &self.luks_name {
            let _ = Command::new("cryptsetup").args(["close", name]).status();
        }
        self.mounted = false;
    }
}

impl Drop for MountGuard {
    fn drop(&mut self) {
        self.unmount_now();
    }
}

#[derive(Clone, Debug)]
pub struct PreparedStorage {
    pub root_dev: String,
    pub root_uuid: String,
    pub efi_uuid: Option<String>,
    pub luks_part_uuid: Option<String>,
    pub btrfs_opts: Option<String>,
    pub btrfs_subvols: Vec<(String, String)>,
}

pub fn prepare_and_mount(disk_cfg: &DiskConfig) -> Result<(MountGuard, PreparedStorage), String> {
    let target = disk_cfg.mountpoint.clone();
    let mut guard = MountGuard {
        target: target.clone(),
        luks_name: None,
        mounted: false,
    };

    if disk_cfg.mode == DiskLayoutMode::PreMounted {
        let root_src = findmnt_source(&target)?;
        let root_uuid = blkid_uuid(&root_src)?;
        let efi_uuid = findmnt_source(&target.join("boot/efi"))
            .ok()
            .and_then(|s| blkid_uuid(&s).ok());
        guard.mounted = true;
        mount_virtual_fs(&target)?;
        return Ok((
            guard,
            PreparedStorage {
                root_dev: root_src,
                root_uuid,
                efi_uuid,
                luks_part_uuid: None,
                btrfs_opts: None,
                btrfs_subvols: Vec::new(),
            },
        ));
    }

    let disk = disk_cfg
        .disk
        .as_deref()
        .ok_or_else(|| "no target disk selected".to_string())?;
    if !Path::new(disk).exists() {
        return Err(format!("disk '{disk}' does not exist"));
    }

    let uefi = has_uefi();
    let target_str = target.to_string_lossy().into_owned();
    let _ = Command::new("swapoff").arg("-a").status();
    let _ = Command::new("umount").args(["-R", &target_str]).status();
    let _ = Command::new("cryptsetup").args(["close", "cryptroot"]).status();

    println!("==> Partitioning {disk} (GPT, {})...", if uefi { "UEFI" } else { "BIOS" });
    run_checked(Command::new("wipefs").args(["-af", disk]), "wipefs")?;

    let sfdisk_script = if uefi {
        "label: gpt\nsize=512M, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B\ntype=0FC63DAF-8483-4772-8E79-3D69D8477DE4\n"
    } else {
        "label: gpt\nsize=1M, type=21686148-6449-6E6F-744E-656564454649\ntype=0FC63DAF-8483-4772-8E79-3D69D8477DE4\n"
    };
    run_with_stdin("sfdisk", &[disk], sfdisk_script, "sfdisk")?;
    let _ = Command::new("partprobe").arg(disk).status();
    let _ = Command::new("udevadm").arg("settle").status();

    let part1 = partition_path(disk, 1);
    let part2 = partition_path(disk, 2);
    wait_for_block_devices(&[&part1, &part2])?;

    let mut root_dev = part2.clone();
    let mut luks_part_uuid = None;
    if let Some(pw) = &disk_cfg.encryption_password {
        println!("==> Setting up LUKS2 encryption on {part2}...");
        run_with_stdin(
            "cryptsetup",
            &["luksFormat", "--type", "luks2", "--batch-mode", "-q", &part2, "-"],
            pw,
            "cryptsetup luksFormat",
        )?;
        run_with_stdin(
            "cryptsetup",
            &["open", &part2, "cryptroot", "-"],
            pw,
            "cryptsetup open",
        )?;
        guard.luks_name = Some("cryptroot".to_string());
        luks_part_uuid = Some(blkid_uuid(&part2)?);
        root_dev = "/dev/mapper/cryptroot".to_string();
    }

    println!("==> Formatting filesystems...");
    if uefi {
        run_checked(
            Command::new("mkfs.fat").args(["-F32", "-n", "SUNRISE_EFI", &part1]),
            "mkfs.fat",
        )?;
    }

    match disk_cfg.filesystem {
        FilesystemType::Ext4 => run_checked(
            Command::new("mkfs.ext4").args(["-F", "-L", "SUNRISE_ROOT", &root_dev]),
            "mkfs.ext4",
        )?,
        FilesystemType::Btrfs => run_checked(
            Command::new("mkfs.btrfs").args(["-f", "-L", "SUNRISE_ROOT", &root_dev]),
            "mkfs.btrfs",
        )?,
        FilesystemType::Xfs => run_checked(
            Command::new("mkfs.xfs").args(["-f", "-L", "SUNRISE_ROOT", &root_dev]),
            "mkfs.xfs",
        )?,
        FilesystemType::F2fs => run_checked(
            Command::new("mkfs.f2fs").args(["-f", "-l", "SUNRISE_ROOT", &root_dev]),
            "mkfs.f2fs",
        )?,
    }

    fs::create_dir_all(&target).map_err(|e| format!("mkdir {}: {e}", target.display()))?;
    let mut btrfs_opts = None;
    let mut btrfs_subvols = Vec::new();

    if disk_cfg.filesystem == FilesystemType::Btrfs && disk_cfg.btrfs_subvolumes {
        println!("==> Creating BTRFS subvolumes (@, @home, @log, @pkg, @.snapshots)...");
        run_checked(
            Command::new("mount").args([&root_dev, &target_str]),
            "mount btrfs top",
        )?;
        for sv in ["@", "@home", "@log", "@pkg", "@.snapshots"] {
            run_checked(
                Command::new("btrfs").args([
                    "subvolume",
                    "create",
                    &target.join(sv).to_string_lossy(),
                ]),
                &format!("btrfs subvolume create {sv}"),
            )?;
        }
        run_checked(Command::new("umount").arg(&target_str), "umount btrfs top")?;

        let opts_base = if disk_cfg.btrfs_compression {
            "rw,noatime,compress=zstd,space_cache=v2"
        } else {
            "rw,noatime,space_cache=v2"
        };
        btrfs_opts = Some(opts_base.to_string());

        let subvol_mounts = [
            ("@", ""),
            ("@home", "home"),
            ("@log", "var/log"),
            ("@pkg", "var/cache/pacman/pkg"),
            ("@.snapshots", ".snapshots"),
        ];
        for (sv, rel) in subvol_mounts {
            let mnt = if rel.is_empty() {
                target.clone()
            } else {
                let p = target.join(rel);
                fs::create_dir_all(&p).map_err(|e| format!("mkdir {rel}: {e}"))?;
                p
            };
            let opt = format!("{opts_base},subvol=/{sv}");
            run_checked(
                Command::new("mount").args(["-o", &opt, &root_dev, &mnt.to_string_lossy()]),
                &format!("mount subvol {sv}"),
            )?;
            btrfs_subvols.push((sv.to_string(), rel.to_string()));
        }
        guard.mounted = true;
    } else {
        println!("==> Mounting {root_dev} on {target_str}...");
        run_checked(Command::new("mount").args([&root_dev, &target_str]), "mount root")?;
        guard.mounted = true;
    }

    let efi_uuid = if uefi {
        let efi_dir = target.join("boot/efi");
        fs::create_dir_all(&efi_dir).map_err(|e| format!("mkdir boot/efi: {e}"))?;
        run_checked(
            Command::new("mount").args([part1.as_str(), efi_dir.to_string_lossy().as_ref()]),
            "mount efi",
        )?;
        Some(blkid_uuid(&part1)?)
    } else {
        None
    };

    mount_virtual_fs(&target)?;

    let root_uuid = blkid_uuid(&root_dev)?;
    Ok((
        guard,
        PreparedStorage {
            root_dev,
            root_uuid,
            efi_uuid,
            luks_part_uuid,
            btrfs_opts,
            btrfs_subvols,
        },
    ))
}

fn mount_virtual_fs(target: &Path) -> Result<(), String> {
    // Bind /dev, /proc, /sys, /run BEFORE rustman runs so alpm hooks (mkinitcpio /dev/stdin, etmpfiles) succeed.
    for d in ["dev", "proc", "sys", "run"] {
        fs::create_dir_all(target.join(d)).map_err(|e| format!("mkdir {d}: {e}"))?;
    }
    run_checked(
        Command::new("mount").args(["--rbind", "/dev", &target.join("dev").to_string_lossy()]),
        "bind /dev",
    )?;
    for (link, dest) in [
        ("dev/fd", "/proc/self/fd"),
        ("dev/stdin", "/proc/self/fd/0"),
        ("dev/stdout", "/proc/self/fd/1"),
        ("dev/stderr", "/proc/self/fd/2"),
    ] {
        let p = target.join(link);
        if fs::symlink_metadata(&p).is_err() {
            let _ = std::os::unix::fs::symlink(dest, &p);
        }
    }
    run_checked(
        Command::new("mount").args(["-t", "proc", "proc", &target.join("proc").to_string_lossy()]),
        "mount /proc",
    )?;
    run_checked(
        Command::new("mount").args(["-t", "sysfs", "sysfs", &target.join("sys").to_string_lossy()]),
        "mount /sys",
    )?;
    run_checked(
        Command::new("mount").args(["-t", "tmpfs", "tmpfs", &target.join("run").to_string_lossy()]),
        "mount /run",
    )?;
    Ok(())
}

pub fn write_fstab(
    target: &Path,
    fs_type: FilesystemType,
    storage: &PreparedStorage,
    swapfile: bool,
) -> Result<(), String> {
    let mut fstab = String::from(
        "# /etc/fstab: static file system information (generated by sunrise-install)\n",
    );
    if !storage.btrfs_subvols.is_empty() {
        let base_opts = storage
            .btrfs_opts
            .as_deref()
            .unwrap_or("rw,noatime,space_cache=v2");
        for (sv, rel) in &storage.btrfs_subvols {
            let mnt = if rel.is_empty() {
                "/".to_string()
            } else {
                format!("/{rel}")
            };
            fstab.push_str(&format!(
                "UUID={}  {}  btrfs  {},subvol=/{}  0 0\n",
                storage.root_uuid, mnt, base_opts, sv
            ));
        }
    } else {
        fstab.push_str(&format!(
            "UUID={}  /  {}  rw,relatime  0 1\n",
            storage.root_uuid,
            fs_type.as_str()
        ));
    }

    if let Some(efi) = &storage.efi_uuid {
        fstab.push_str(&format!(
            "UUID={efi}  /boot/efi  vfat  rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro  0 2\n"
        ));
    }
    if swapfile {
        fstab.push_str("/swapfile  none  swap  defaults  0 0\n");
    }

    fs::create_dir_all(target.join("etc")).map_err(|e| format!("mkdir etc: {e}"))?;
    fs::write(target.join("etc/fstab"), fstab).map_err(|e| format!("write fstab: {e}"))
}

fn findmnt_source(path: &Path) -> Result<String, String> {
    let out = Command::new("findmnt")
        .args(["-n", "-o", "SOURCE", &path.to_string_lossy()])
        .output()
        .map_err(|e| format!("findmnt failed: {e}"))?;
    if !out.status.success() {
        return Err(format!("{} is not mounted", path.display()));
    }
    let src = String::from_utf8_lossy(&out.stdout).trim().to_string();
    // Strip btrfs subvol suffix like `/dev/vda2[/@]` if present
    Ok(src.split('[').next().unwrap_or(&src).to_string())
}

fn wait_for_block_devices(paths: &[&str]) -> Result<(), String> {
    for _ in 0..50 {
        if paths.iter().all(|p| Path::new(p).exists()) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err(format!(
        "timed out waiting for block devices: {}",
        paths.join(", ")
    ))
}
