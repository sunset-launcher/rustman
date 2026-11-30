//! `sunrise-install` — official `archinstall` ported to Rust and adapted
//! for Sunrise Linux (`sinit` + `rustman` + Artix/Sunrise/Arch repositories).

pub mod disk;
pub mod hardware;
pub mod installer;
pub mod menus;
pub mod models;
pub mod sinit_services;
pub mod tui;

use std::fs;
use std::io::{self, BufRead, Write};
use std::path::PathBuf;

use hardware::is_root_uid;
use installer::perform_installation;
use menus::run_guided_menu;
use models::{Bootloader, FilesystemType, SunriseConfig, SwapMode, UserAccount};

pub fn main_entry() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut skip_boot = false;
    let mut silent = false;
    let mut dry_run = false;
    let mut auto_yes = false;
    let mut config_path: Option<PathBuf> = None;

    // Quick CLI overrides (in addition to JSON --config and guided TUI)
    let mut disk_override: Option<String> = None;
    let mut hostname_override: Option<String> = None;
    let mut root_pw_override: Option<String> = None;
    let mut user_name: Option<String> = None;
    let mut user_pw = String::new();
    let mut tz_override: Option<String> = None;
    let mut locale_override: Option<String> = None;
    let mut fs_override: Option<FilesystemType> = None;
    let mut swap_mb_override: Option<u64> = None;
    let mut extra_pkgs: Vec<String> = Vec::new();
    let mut rustman_conf: Option<PathBuf> = None;
    let mut offline = false;

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        let next = |idx: &mut usize| -> Result<String, String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| format!("missing argument for {flag}"))
        };
        let res: Result<(), String> = (|| match flag {
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "--config" => {
                let p = PathBuf::from(next(&mut i)?);
                // If user passes rustman.conf or JSON config, distinguish by extension
                if p.extension().is_some_and(|e| e == "conf") {
                    rustman_conf = Some(p);
                } else {
                    config_path = Some(p);
                }
                Ok(())
            }
            "--rustman-conf" => {
                rustman_conf = Some(PathBuf::from(next(&mut i)?));
                Ok(())
            }
            "--silent" => {
                silent = true;
                Ok(())
            }
            "--dry-run" => {
                dry_run = true;
                Ok(())
            }
            "--offline" => {
                offline = true;
                Ok(())
            }
            "--skip-boot" => {
                skip_boot = true;
                Ok(())
            }
            "--disk" => {
                disk_override = Some(next(&mut i)?);
                silent = true;
                Ok(())
            }
            "--hostname" => {
                hostname_override = Some(next(&mut i)?);
                Ok(())
            }
            "--root-password" => {
                root_pw_override = Some(next(&mut i)?);
                Ok(())
            }
            "--user" => {
                user_name = Some(next(&mut i)?);
                Ok(())
            }
            "--user-password" => {
                user_pw = next(&mut i)?;
                Ok(())
            }
            "--timezone" => {
                tz_override = Some(next(&mut i)?);
                Ok(())
            }
            "--locale" => {
                locale_override = Some(next(&mut i)?);
                Ok(())
            }
            "--filesystem" => {
                let s = next(&mut i)?;
                fs_override = Some(
                    FilesystemType::parse(&s)
                        .ok_or_else(|| format!("unknown filesystem '{s}' (ext4|btrfs|xfs|f2fs)"))?,
                );
                Ok(())
            }
            "--swap-mb" => {
                swap_mb_override = Some(
                    next(&mut i)?
                        .parse::<u64>()
                        .map_err(|_| "invalid --swap-mb".to_string())?,
                );
                Ok(())
            }
            "--extra-pkg" => {
                extra_pkgs.push(next(&mut i)?);
                Ok(())
            }
            "--profile" => {
                let _ = next(&mut i)?;
                Ok(())
            }
            "--yes" => {
                auto_yes = true;
                Ok(())
            }
            other => Err(format!("unknown flag '{other}' (try --help)")),
        })();
        if let Err(e) = res {
            eprintln!("sunrise-install: {e}");
            return 2;
        }
        i += 1;
    }

    let mut cfg = SunriseConfig::new(skip_boot);
    if let Some(p) = &config_path {
        let json = match fs::read_to_string(p) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("sunrise-install: cannot read {}: {e}", p.display());
                return 1;
            }
        };
        if let Err(e) = cfg.apply_json(&json) {
            eprintln!("sunrise-install: invalid JSON config: {e}");
            return 1;
        }
    }
    if skip_boot {
        cfg.bootloader.bootloader = Bootloader::None;
    }
    if offline {
        cfg.offline = true;
    }
    if let Some(rc) = rustman_conf {
        cfg.rustman_conf = rc;
    }
    if let Some(d) = disk_override {
        cfg.disk.disk = Some(d);
    }
    if let Some(h) = hostname_override {
        cfg.hostname = h;
    }
    if let Some(pw) = root_pw_override {
        cfg.auth.root_password = pw;
    }
    if let Some(u) = user_name {
        cfg.auth.users.retain(|x| x.username != u);
        cfg.auth.users.push(UserAccount {
            username: u,
            password: user_pw,
            sudo: true,
        });
    }
    if let Some(tz) = tz_override {
        cfg.timezone = tz;
    }
    if let Some(loc) = locale_override {
        cfg.locale.sys_lang = loc;
    }
    if let Some(fs_ty) = fs_override {
        cfg.disk.filesystem = fs_ty;
    }
    if let Some(sz) = swap_mb_override {
        if sz == 0 {
            cfg.swap.mode = SwapMode::Disabled;
            cfg.swap.size_mb = 0;
        } else {
            cfg.swap.mode = SwapMode::Swapfile;
            cfg.swap.size_mb = sz;
        }
    }
    for ep in extra_pkgs {
        if !cfg.additional_packages.contains(&ep) {
            cfg.additional_packages.push(ep);
        }
    }

    if !silent {
        match run_guided_menu(&mut cfg) {
            Ok(true) => {}
            Ok(false) => {
                println!("Installation aborted.");
                return 0;
            }
            Err(e) => {
                eprintln!("sunrise-install: {e}");
                return 1;
            }
        }
    } else if !auto_yes && !dry_run {
        let disk = cfg.disk.disk.as_deref().unwrap_or("/mnt");
        print!("Type 'YES' to confirm installation to {disk}: ");
        let _ = io::stdout().flush();
        let mut line = String::new();
        let _ = io::stdin().lock().read_line(&mut line);
        if line.trim() != "YES" {
            eprintln!("Installation cancelled.");
            return 1;
        }
    }

    if dry_run {
        println!("{}", cfg.to_json(false));
        return 0;
    }

    match is_root_uid() {
        Ok(true) => {}
        Ok(false) => {
            eprintln!("sunrise-install: run as root");
            return 1;
        }
        Err(e) => {
            eprintln!("sunrise-install: {e}");
            return 1;
        }
    }

    if let Err(e) = perform_installation(&cfg, silent) {
        eprintln!("sunrise-install: {e}");
        return 1;
    }
    0
}

fn print_help() {
    println!(
        "usage: sunrise-install [options]
Guided archinstall-style installer ported to Rust for Sunrise Linux (sinit + rustman).

Options:
  --config <file.json>     Load archinstall-style JSON configuration
  --rustman-conf <path>    Override /etc/rustman/rustman.conf path
  --silent                 Run without interactive TUI menu
  --dry-run                Print resolved JSON configuration and exit
  --offline                Reuse existing /var/lib/pacman/sync databases
  --skip-boot              Do not install a bootloader
  --disk <dev>             Target disk for silent installation (implies --silent)
  --filesystem <fs>        ext4 | btrfs | xfs | f2fs
  --swap-mb <MiB>          Swapfile size in MiB (0 disables swap)
  --hostname <name>        Target hostname (default: sunrise)
  --root-password <pw>     Root password
  --user <name>            Create wheel/sudo user
  --user-password <pw>     Password for user
  --timezone <tz>          Zoneinfo path (default: UTC)
  --locale <locale>        System locale (default: en_US.UTF-8)
  --extra-pkg <pkg>        Extra package to install (repeatable)
  --yes                    Skip confirmation prompt in silent mode"
    );
}
