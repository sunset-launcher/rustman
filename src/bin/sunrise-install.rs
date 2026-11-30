//! Interactive and scriptable installer for Sunrise Linux (`archinstall`-style).

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const LOGO_BANNER: &str = "\x1b[38;5;220m        \\   |   /\x1b[0m
\x1b[38;5;220m      '. \\  |  / .'\x1b[0m      \x1b[1;38;5;220mSunrise Linux 0.1.0 Installer\x1b[0m
\x1b[38;5;214m    --  .dMMMMMb.  --\x1b[0m    InitSystem : \x1b[1;38;5;214msinit\x1b[0m (no systemd)
\x1b[38;5;208m       dMMMMMMMMMb\x1b[0m       PkgManager : \x1b[1;38;5;208mrustman\x1b[0m (sunrise + artix + arch)
\x1b[38;5;202m   ====dMMMMMMMMMMMb====\x1b[0m
\x1b[38;5;214m   ~~~~~~~~~~~~~~~~~~~~~\x1b[0m";

#[derive(Clone, Debug)]
struct DiskInfo {
    name: String,
    size: String,
    model: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Profile {
    Minimal,
    Workstation,
}

impl Profile {
    fn as_str(&self) -> &'static str {
        match self {
            Profile::Minimal => "minimal (base + sinit + rustman + linux-lts + network)",
            Profile::Workstation => "workstation (minimal + dev tools, git, curl, htop, tmux)",
        }
    }

    fn base_packages(&self) -> Vec<&'static str> {
        let mut pkgs = vec![
            "base",
            "udev",
            "kmod",
            "linux-lts",
            "mkinitcpio",
            "grub",
            "efibootmgr",
            "dhcpcd",
            "iproute2",
            "iputils",
            "inetutils",
            "busybox",
            "sudo",
            "nano",
            "less",
            "which",
            "e2fsprogs",
            "dosfstools",
            "openssh",
            "rustman",
            "sinit",
            "sunrise-base",
        ];
        if *self == Profile::Workstation {
            pkgs.extend(["git", "curl", "wget", "base-devel", "htop", "tree", "tmux"]);
        }
        pkgs
    }
}

#[derive(Clone, Debug)]
struct InstallConfig {
    disk: Option<String>,
    uefi: bool,
    swap_mb: u64,
    hostname: String,
    root_password: String,
    username: Option<String>,
    user_password: String,
    timezone: String,
    locale: String,
    profile: Profile,
    extra_pkgs: Vec<String>,
    rustman_conf: PathBuf,
    offline: bool,
    auto_yes: bool,
}

impl Default for InstallConfig {
    fn default() -> Self {
        Self {
            disk: None,
            uefi: Path::new("/sys/firmware/efi").is_dir(),
            swap_mb: 1024,
            hostname: "sunrise".to_string(),
            root_password: String::new(),
            username: None,
            user_password: String::new(),
            timezone: "UTC".to_string(),
            locale: "en_US.UTF-8".to_string(),
            profile: Profile::Minimal,
            extra_pkgs: Vec::new(),
            rustman_conf: PathBuf::from("/etc/rustman/rustman.conf"),
            offline: false,
            auto_yes: false,
        }
    }
}

/// Ensures virtual filesystems and target mountpoints are cleanly unmounted on drop or finish.
struct MountGuard {
    target: PathBuf,
    mounted: bool,
}

impl MountGuard {
    fn unmount_now(&mut self) {
        if !self.mounted {
            return;
        }
        for sub in ["run", "sys", "proc", "dev", "boot/efi"] {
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
        self.mounted = false;
    }
}

impl Drop for MountGuard {
    fn drop(&mut self) {
        self.unmount_now();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg = InstallConfig::default();
    let mut interactive = true;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let next = |idx: &mut usize| -> Result<String, String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| format!("missing value for {flag}"))
        };
        let res: Result<(), String> = (|| match flag {
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "--disk" => {
                cfg.disk = Some(next(&mut i)?);
                interactive = false;
                Ok(())
            }
            "--hostname" => {
                cfg.hostname = next(&mut i)?;
                Ok(())
            }
            "--root-password" => {
                cfg.root_password = next(&mut i)?;
                Ok(())
            }
            "--user" => {
                cfg.username = Some(next(&mut i)?);
                Ok(())
            }
            "--user-password" => {
                cfg.user_password = next(&mut i)?;
                Ok(())
            }
            "--timezone" => {
                cfg.timezone = next(&mut i)?;
                Ok(())
            }
            "--locale" => {
                cfg.locale = next(&mut i)?;
                Ok(())
            }
            "--swap-mb" => {
                cfg.swap_mb = next(&mut i)?
                    .parse::<u64>()
                    .map_err(|_| "invalid --swap-mb value".to_string())?;
                Ok(())
            }
            "--profile" => {
                cfg.profile = match next(&mut i)?.as_str() {
                    "minimal" => Profile::Minimal,
                    "workstation" => Profile::Workstation,
                    other => return Err(format!("unknown profile '{other}' (use minimal|workstation)")),
                };
                Ok(())
            }
            "--extra-pkg" => {
                cfg.extra_pkgs.push(next(&mut i)?);
                Ok(())
            }
            "--config" => {
                cfg.rustman_conf = PathBuf::from(next(&mut i)?);
                Ok(())
            }
            "--offline" => {
                cfg.offline = true;
                Ok(())
            }
            "--yes" => {
                cfg.auto_yes = true;
                Ok(())
            }
            other => Err(format!("unknown argument '{other}' (try --help)")),
        })();

        if let Err(e) = res {
            eprintln!("sunrise-install: {e}");
            std::process::exit(2);
        }
        i += 1;
    }

    let exit_code = if interactive {
        run_tui(&mut cfg)
    } else {
        run_cli_install(&cfg)
    };
    if exit_code != 0 {
        std::process::exit(exit_code);
    }
}

fn print_help() {
    println!(
        "usage: sunrise-install [options]
Interactive guided installer (archinstall-style) when called with no disk flags.

Options:
  --disk <dev>            Target block device (e.g. /dev/vda, /dev/sda, /dev/nvme0n1)
  --hostname <name>       System hostname (default: sunrise)
  --root-password <pw>    Password for root user
  --user <name>           Optional wheel/sudo user to create
  --user-password <pw>    Password for optional user
  --timezone <tz>         Zoneinfo path (default: UTC, e.g. Europe/Kyiv)
  --locale <locale>       System locale (default: en_US.UTF-8)
  --swap-mb <MiB>         Swapfile size in MiB (0 to disable, default: 1024)
  --profile <name>        minimal | workstation (default: minimal)
  --extra-pkg <pkg>       Additional package to install (repeatable)
  --config <path>         rustman.conf path (default: /etc/rustman/rustman.conf)
  --offline               Reuse already-synced /var/lib/pacman/sync databases
  --yes                   Skip confirmation prompt before wiping target disk"
    );
}

fn run_tui(cfg: &mut InstallConfig) -> i32 {
    loop {
        println!("\n{LOGO_BANNER}");
        println!("==================================================================");
        let firmware = if cfg.uefi { "UEFI" } else { "BIOS (Legacy)" };
        let disk_str = cfg
            .disk
            .as_deref()
            .unwrap_or("<not selected>");
        let pw_str = if cfg.root_password.is_empty() {
            "[not set]"
        } else {
            "[set]"
        };
        let user_str = match &cfg.username {
            Some(u) => format!("{u} (wheel + sudo)"),
            None => "none".to_string(),
        };
        let extra_str = if cfg.extra_pkgs.is_empty() {
            "(none)".to_string()
        } else {
            cfg.extra_pkgs.join(" ")
        };

        println!("  1. Disk & Partitioning : {disk_str}");
        println!("  2. Bootloader / Mode   : GRUB ({firmware})");
        println!(
            "  3. Swap                : {}",
            if cfg.swap_mb == 0 {
                "disabled".to_string()
            } else {
                format!("{} MiB (/swapfile)", cfg.swap_mb)
            }
        );
        println!("  4. Hostname            : {}", cfg.hostname);
        println!("  5. Root password       : {pw_str}");
        println!("  6. User account        : {user_str}");
        println!("  7. Timezone            : {}", cfg.timezone);
        println!("  8. Locale              : {}", cfg.locale);
        println!("  9. Profile             : {}", cfg.profile.as_str());
        println!(" 10. Extra packages      : {extra_str}");
        println!("------------------------------------------------------------------");
        println!("  I. Install Sunrise Linux       Q. Quit");
        println!("==================================================================");

        let choice = prompt("Select an option: ");
        match choice.trim().to_ascii_lowercase().as_str() {
            "1" => select_disk_tui(cfg),
            "2" => println!("Boot mode auto-detected as {firmware}."),
            "3" => {
                let s = prompt("Swapfile size in MiB (0 to disable) [1024]: ");
                if let Ok(v) = s.trim().parse::<u64>() {
                    cfg.swap_mb = v;
                }
            }
            "4" => {
                let h = prompt("Hostname [sunrise]: ");
                if !h.trim().is_empty() {
                    cfg.hostname = h.trim().to_string();
                }
            }
            "5" => {
                let pw = prompt("Enter root password: ");
                if !pw.is_empty() {
                    cfg.root_password = pw;
                }
            }
            "6" => {
                let u = prompt("Username (leave blank for none): ");
                let u = u.trim().to_string();
                if u.is_empty() {
                    cfg.username = None;
                    cfg.user_password.clear();
                } else {
                    let pw = prompt(&format!("Password for {u}: "));
                    cfg.username = Some(u);
                    cfg.user_password = pw;
                }
            }
            "7" => {
                let tz = prompt("Timezone (e.g. UTC, Europe/Kyiv, America/New_York) [UTC]: ");
                if !tz.trim().is_empty() {
                    cfg.timezone = tz.trim().to_string();
                }
            }
            "8" => {
                let loc = prompt("Locale [en_US.UTF-8]: ");
                if !loc.trim().is_empty() {
                    cfg.locale = loc.trim().to_string();
                }
            }
            "9" => {
                let p = prompt("Profile (1=minimal, 2=workstation) [1]: ");
                cfg.profile = if p.trim() == "2" || p.trim().eq_ignore_ascii_case("workstation") {
                    Profile::Workstation
                } else {
                    Profile::Minimal
                };
            }
            "10" => {
                let e = prompt("Extra packages (space-separated, blank to clear): ");
                cfg.extra_pkgs = e.split_whitespace().map(str::to_string).collect();
            }
            "i" | "install" => {
                if cfg.disk.is_none() {
                    println!("Please select a target disk first (option 1).");
                    continue;
                }
                if cfg.root_password.is_empty() {
                    let pw = prompt("Enter root password before installing: ");
                    if pw.is_empty() {
                        println!("Root password cannot be empty.");
                        continue;
                    }
                    cfg.root_password = pw;
                }
                if confirm_install(cfg) {
                    return match perform_install(cfg) {
                        Ok(()) => 0,
                        Err(e) => {
                            eprintln!("\nInstallation failed: {e}");
                            1
                        }
                    };
                }
            }
            "q" | "quit" | "exit" => return 0,
            _ => println!("Unknown selection."),
        }
    }
}

fn run_cli_install(cfg: &InstallConfig) -> i32 {
    if cfg.disk.is_none() {
        eprintln!("sunrise-install: --disk is required in non-interactive mode");
        return 2;
    }
    if cfg.root_password.is_empty() {
        eprintln!("sunrise-install: --root-password is required in non-interactive mode");
        return 2;
    }
    if !cfg.auto_yes && !confirm_install(cfg) {
        eprintln!("Installation cancelled.");
        return 1;
    }
    match perform_install(cfg) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("sunrise-install: {e}");
            1
        }
    }
}

fn confirm_install(cfg: &InstallConfig) -> bool {
    let disk = cfg.disk.as_deref().unwrap_or("?");
    let firmware = if cfg.uefi { "UEFI" } else { "BIOS" };
    println!("\n=== Installation Summary ===");
    println!("  Target disk : {disk} (ALL DATA ON THIS DISK WILL BE ERASED)");
    println!("  Boot mode   : GRUB ({firmware}) + sinit PID 1");
    println!("  Hostname    : {}", cfg.hostname);
    println!("  Profile     : {}", cfg.profile.as_str());
    if !cfg.extra_pkgs.is_empty() {
        println!("  Extra pkgs  : {}", cfg.extra_pkgs.join(" "));
    }
    let ans = prompt(&format!("Type 'YES' to wipe {disk} and install Sunrise Linux: "));
    ans.trim() == "YES"
}

fn select_disk_tui(cfg: &mut InstallConfig) {
    let disks = list_disks();
    if disks.is_empty() {
        println!("No block disks found via lsblk.");
        return;
    }
    println!("\nAvailable disks:");
    for (idx, d) in disks.iter().enumerate() {
        println!("  {}) {}  [{}]  {}", idx + 1, d.name, d.size, d.model);
    }
    let pick = prompt("Enter disk number (or blank to cancel): ");
    if let Ok(n) = pick.trim().parse::<usize>() {
        if (1..=disks.len()).contains(&n) {
            cfg.disk = Some(disks[n - 1].name.clone());
        }
    }
}

fn list_disks() -> Vec<DiskInfo> {
    let out = match Command::new("lsblk")
        .args(["-dnP", "-o", "NAME,SIZE,MODEL,TYPE"])
        .output()
    {
        Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout).into_owned(),
        _ => return Vec::new(),
    };
    out.lines()
        .filter_map(|line| {
            let ty = extract_kv(line, "TYPE")?;
            if ty != "disk" {
                return None;
            }
            Some(DiskInfo {
                name: extract_kv(line, "NAME")?,
                size: extract_kv(line, "SIZE").unwrap_or_default(),
                model: extract_kv(line, "MODEL").unwrap_or_default(),
            })
        })
        .collect()
}

fn extract_kv(line: &str, key: &str) -> Option<String> {
    let pat = format!("{key}=\"");
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    let end = rest.find('"')?;
    Some(rest[..end].trim().to_string())
}

fn prompt(msg: &str) -> String {
    print!("{msg}");
    let _ = io::stdout().flush();
    let mut line = String::new();
    let stdin = io::stdin();
    let _ = stdin.lock().read_line(&mut line);
    line.trim_end_matches(&['\r', '\n'][..]).to_string()
}

fn is_root_uid() -> Result<bool, String> {
    let out = Command::new("id")
        .arg("-u")
        .output()
        .map_err(|e| format!("failed to run id: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim() == "0")
}

fn partition_path(disk: &str, num: u8) -> String {
    let needs_p = disk
        .chars()
        .last()
        .is_some_and(|c| c.is_ascii_digit());
    if needs_p {
        format!("{disk}p{num}")
    } else {
        format!("{disk}{num}")
    }
}

fn run_checked(cmd: &mut Command, desc: &str) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("{desc}: failed to spawn: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{desc}: exited with status {status}"))
    }
}

fn run_with_stdin(prog: &str, args: &[&str], input: &str, desc: &str) -> Result<(), String> {
    let mut child = Command::new(prog)
        .args(args)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{desc}: failed to spawn {prog}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .map_err(|e| format!("{desc}: stdin write failed: {e}"))?;
    }
    let status = child
        .wait()
        .map_err(|e| format!("{desc}: wait failed: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{desc}: exited with status {status}"))
    }
}

fn blkid_uuid(part: &str) -> Result<String, String> {
    let out = Command::new("blkid")
        .args(["-s", "UUID", "-o", "value", part])
        .output()
        .map_err(|e| format!("blkid {part} failed: {e}"))?;
    if !out.status.success() {
        return Err(format!("blkid {part} failed with {}", out.status));
    }
    let uuid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if uuid.is_empty() {
        return Err(format!("empty UUID for {part}"));
    }
    Ok(uuid)
}

fn wait_for_block_devices(paths: &[&str]) -> Result<(), String> {
    for _ in 0..50 {
        if paths.iter().all(|p| Path::new(p).exists()) {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err(format!(
        "timed out waiting for partitions: {}",
        paths.join(", ")
    ))
}

fn perform_install(cfg: &InstallConfig) -> Result<(), String> {
    if !is_root_uid()? {
        return Err("run sunrise-install as root".to_string());
    }
    let disk = cfg
        .disk
        .as_deref()
        .ok_or_else(|| "no target disk specified".to_string())?;
    if !Path::new(disk).exists() {
        return Err(format!("disk '{disk}' does not exist"));
    }

    let target = PathBuf::from("/mnt");
    let mut guard = MountGuard {
        target: target.clone(),
        mounted: false,
    };

    // Best-effort cleanup in case of an earlier aborted run
    let _ = Command::new("swapoff").arg("-a").status();
    let _ = Command::new("umount").args(["-R", "/mnt"]).status();

    println!("\n==> Partitioning {disk}...");
    run_checked(Command::new("wipefs").args(["-af", disk]), "wipefs")?;

    let sfdisk_script = if cfg.uefi {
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

    println!("==> Formatting filesystems...");
    if cfg.uefi {
        run_checked(
            Command::new("mkfs.fat").args(["-F32", "-n", "SUNRISE_EFI", &part1]),
            "mkfs.fat",
        )?;
    }
    run_checked(
        Command::new("mkfs.ext4").args(["-F", "-L", "SUNRISE_ROOT", &part2]),
        "mkfs.ext4",
    )?;

    println!("==> Mounting {part2} on /mnt...");
    fs::create_dir_all(&target).map_err(|e| format!("mkdir /mnt: {e}"))?;
    run_checked(Command::new("mount").args([&part2, "/mnt"]), "mount root")?;
    guard.mounted = true;

    if cfg.uefi {
        fs::create_dir_all(target.join("boot/efi")).map_err(|e| format!("mkdir /mnt/boot/efi: {e}"))?;
        run_checked(
            Command::new("mount").args([&part1, "/mnt/boot/efi"]),
            "mount efi",
        )?;
    }

    // Mount virtual filesystems BEFORE rustman -S (just like pacstrap) so alpm hooks
    // such as mkinitcpio (/dev/stdin) and etmpfiles (/proc) work inside chroot.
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

    bootstrap_packages(cfg, &target)?;
    configure_target(cfg, &target, disk, &part1, &part2)?;

    guard.unmount_now();
    println!("\n==> Sunrise Linux installation complete!");
    println!("==> Remove the installation media and run 'reboot'.");
    Ok(())
}

fn bootstrap_packages(cfg: &InstallConfig, target: &Path) -> Result<(), String> {
    for d in [
        "var/lib/pacman/sync",
        "var/cache/pacman/pkg",
        "etc/rustman",
        "var/log",
    ] {
        fs::create_dir_all(target.join(d)).map_err(|e| format!("mkdir {d}: {e}"))?;
    }

    let conf_dir = cfg
        .rustman_conf
        .parent()
        .unwrap_or_else(|| Path::new("/etc/rustman"));
    for file in ["rustman.conf", "mirrorlist", "mirrorlist-arch"] {
        let src = conf_dir.join(file);
        if src.is_file() {
            fs::copy(&src, target.join("etc/rustman").join(file))
                .map_err(|e| format!("copy {}: {e}", src.display()))?;
        }
    }

    let conf_str = cfg.rustman_conf.to_string_lossy().into_owned();
    let root_str = target.to_string_lossy().into_owned();
    let db_str = target.join("var/lib/pacman").to_string_lossy().into_owned();
    let cache_str = target.join("var/cache/pacman/pkg").to_string_lossy().into_owned();
    let log_str = target.join("var/log/rustman.log").to_string_lossy().into_owned();

    if cfg.offline {
        if let Ok(entries) = fs::read_dir("/var/lib/pacman/sync") {
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_file() {
                    let _ = fs::copy(&p, target.join("var/lib/pacman/sync").join(ent.file_name()));
                }
            }
        }
    } else {
        println!("==> Synchronizing rustman repositories...");
        run_checked(
            Command::new("rustman").args([
                "--config",
                &conf_str,
                "--root",
                &root_str,
                "--dbpath",
                &db_str,
                "--cachedir",
                &cache_str,
                "--logfile",
                &log_str,
                "-Sy",
                "--noconfirm",
            ]),
            "rustman -Sy",
        )?;
    }

    let mut pkgs: Vec<String> = cfg
        .profile
        .base_packages()
        .into_iter()
        .map(str::to_string)
        .collect();
    for extra in &cfg.extra_pkgs {
        if !pkgs.contains(extra) {
            pkgs.push(extra.clone());
        }
    }

    println!("==> Installing Sunrise Linux packages ({} requested)...", pkgs.len());
    let mut cmd = Command::new("rustman");
    cmd.args([
        "--config",
        &conf_str,
        "--root",
        &root_str,
        "--dbpath",
        &db_str,
        "--cachedir",
        &cache_str,
        "--logfile",
        &log_str,
        "-S",
        "--noconfirm",
    ]);
    cmd.args(&pkgs);
    run_checked(&mut cmd, "rustman -S")
}

fn configure_target(
    cfg: &InstallConfig,
    target: &Path,
    disk: &str,
    part1: &str,
    part2: &str,
) -> Result<(), String> {
    println!("==> Configuring target system...");
    let root_uuid = blkid_uuid(part2)?;
    let mut fstab = format!(
        "# /etc/fstab: static file system information (generated by sunrise-install)\n\
         UUID={root_uuid}  /  ext4  rw,relatime  0 1\n"
    );
    if cfg.uefi {
        let efi_uuid = blkid_uuid(part1)?;
        fstab.push_str(&format!(
            "UUID={efi_uuid}  /boot/efi  vfat  rw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro  0 2\n"
        ));
    }

    if cfg.swap_mb > 0 {
        let swap_path = target.join("swapfile");
        let count_arg = format!("count={}", cfg.swap_mb);
        run_checked(
            Command::new("dd").args([
                "if=/dev/zero",
                &format!("of={}", swap_path.display()),
                "bs=1M",
                &count_arg,
                "status=none",
            ]),
            "create swapfile",
        )?;
        run_checked(
            Command::new("chmod").args(["600", &swap_path.to_string_lossy()]),
            "chmod swapfile",
        )?;
        run_checked(
            Command::new("mkswap").arg(&swap_path),
            "mkswap",
        )?;
        fstab.push_str("/swapfile  none  swap  defaults  0 0\n");
    }

    fs::write(target.join("etc/fstab"), fstab).map_err(|e| format!("write fstab: {e}"))?;
    fs::write(target.join("etc/hostname"), format!("{}\n", cfg.hostname))
        .map_err(|e| format!("write hostname: {e}"))?;
    if target.join("etc/sinit/conf.d").is_dir() {
        fs::write(
            target.join("etc/sinit/conf.d/hostname"),
            format!("hostname=\"{}\"\n", cfg.hostname),
        )
        .map_err(|e| format!("write sinit hostname: {e}"))?;
    }
    fs::write(
        target.join("etc/hosts"),
        format!(
            "127.0.0.1   localhost\n::1         localhost\n127.0.1.1   {0}.localdomain {0}\n",
            cfg.hostname
        ),
    )
    .map_err(|e| format!("write hosts: {e}"))?;
    fs::write(
        target.join("etc/resolv.conf.tail"),
        "nameserver 1.1.1.1\nnameserver 8.8.8.8\n",
    )
    .map_err(|e| format!("write resolv.conf.tail: {e}"))?;

    // Enable selected locale in /etc/locale.gen
    let locale_gen_path = target.join("etc/locale.gen");
    if let Ok(content) = fs::read_to_string(&locale_gen_path) {
        let target_comment = format!("#{}", cfg.locale);
        let updated: String = content
            .lines()
            .map(|l| {
                if l.starts_with(&target_comment) {
                    l.trim_start_matches('#').to_string()
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        let _ = fs::write(&locale_gen_path, updated);
    }
    fs::write(target.join("etc/locale.conf"), format!("LANG={}\n", cfg.locale))
        .map_err(|e| format!("write locale.conf: {e}"))?;

    // Configure GRUB defaults to boot Sunrise with sinit as PID 1
    let default_grub = target.join("etc/default/grub");
    let mut grub_lines: Vec<String> = fs::read_to_string(&default_grub)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect();
    set_grub_kv(&mut grub_lines, "GRUB_DISTRIBUTOR", "\"Sunrise\"");
    set_grub_kv(
        &mut grub_lines,
        "GRUB_CMDLINE_LINUX_DEFAULT",
        "\"loglevel=3 console=tty0 console=ttyS0,115200n8 init=/usr/bin/init\"",
    );
    fs::create_dir_all(target.join("etc/default")).map_err(|e| format!("mkdir etc/default: {e}"))?;
    fs::write(&default_grub, grub_lines.join("\n") + "\n")
        .map_err(|e| format!("write /etc/default/grub: {e}"))?;

    let grub_install_cmd = if cfg.uefi {
        "grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Sunrise --recheck".to_string()
    } else {
        format!("grub-install --target=i386-pc {}", shell_quote(disk))
    };

    let user_block = match &cfg.username {
        Some(u) => format!(
            "useradd -m -G wheel -s /bin/bash {uq}\n\
             printf '%s:%s\\n' {uq} {upw} | chpasswd\n\
             mkdir -p /etc/sudoers.d\n\
             printf '%%wheel ALL=(ALL:ALL) ALL\\n' > /etc/sudoers.d/10-wheel\n\
             chmod 440 /etc/sudoers.d/10-wheel\n",
            uq = shell_quote(u),
            upw = shell_quote(&cfg.user_password),
        ),
        None => String::new(),
    };

    let chroot_script = format!(
        "set -eu\n\
         export PATH=/usr/bin:/usr/sbin:/bin:/sbin\n\
         ln -sf sinit /usr/bin/init\n\
         if [ -x /usr/bin/busybox ] && [ ! -e /usr/bin/syslogd ]; then ln -sfn busybox /usr/bin/syslogd; fi\n\
         if [ -e /usr/share/zoneinfo/{tz_raw} ]; then ln -sf /usr/share/zoneinfo/{tz_raw} /etc/localtime; fi\n\
         command -v hwclock >/dev/null 2>&1 && hwclock --systohc 2>/dev/null || true\n\
         command -v locale-gen >/dev/null 2>&1 && locale-gen || true\n\
         printf 'root:%s\\n' {root_pw} | chpasswd\n\
         {user_block}\
         command -v ldconfig >/dev/null 2>&1 && ldconfig || true\n\
         command -v update-ca-trust >/dev/null 2>&1 && update-ca-trust || true\n\
         command -v esysusers >/dev/null 2>&1 && esysusers || true\n\
         for d in /usr/lib/modules/*; do [ -d \"$d\" ] && depmod -a \"$(basename \"$d\")\"; done\n\
         mkinitcpio -P\n\
         {grub_install_cmd}\n\
         grub-mkconfig -o /boot/grub/grub.cfg\n",
        tz_raw = cfg.timezone,
        root_pw = shell_quote(&cfg.root_password),
        user_block = user_block,
        grub_install_cmd = grub_install_cmd,
    );

    println!("==> Running chroot setup (locale, passwords, mkinitcpio, GRUB)...");
    run_with_stdin(
        "chroot",
        &[&target.to_string_lossy(), "/usr/bin/sh"],
        &chroot_script,
        "chroot setup",
    )
}

fn set_grub_kv(lines: &mut Vec<String>, key: &str, value: &str) {
    let prefix = format!("{key}=");
    let comment_prefix = format!("#{key}=");
    let replacement = format!("{key}={value}");
    for line in lines.iter_mut() {
        let trimmed = line.trim_start();
        if trimmed.starts_with(&prefix) || trimmed.starts_with(&comment_prefix) {
            *line = replacement;
            return;
        }
    }
    lines.push(replacement);
}

fn shell_quote(s: &str) -> String {
    let escaped = s.replace('\'', "'\\''");
    format!("'{escaped}'")
}
