//! Official `archinstall` GlobalMenu & submenus ported to Rust TUI for Sunrise Linux.

use std::fs;
use std::path::Path;

use crate::hardware::{has_uefi, list_disks, GfxDriver};
use crate::models::{
    AppConfig, AudioServer, Bootloader, DesktopEnv, DiskLayoutMode, FilesystemType, GreeterType,
    NetworkMode, ProfileKind, SeatAccess, ServerType, SunriseConfig, SwapMode, UserAccount,
};
use crate::tui::{
    confirm_modal, global_menu_step, input_text, select_multi, select_one, show_message,
    GlobalMenuEntry, TermGuard,
};

pub fn run_guided_menu(cfg: &mut SunriseConfig) -> Result<bool, String> {
    let _guard = TermGuard::enter().map_err(|e| format!("failed to enter TUI: {e}"))?;
    let mut cursor = 0usize;
    let subtitle = format!(
        "Sunrise Linux 0.1.0 (sinit + rustman) | Firmware: {}",
        if has_uefi() { "UEFI" } else { "BIOS" }
    );

    loop {
        let entries = build_global_entries(cfg);
        let Some(choice) = global_menu_step("Sunrise Linux Guided Installer", &subtitle, &entries, &mut cursor) else {
            return Ok(false);
        };

        match choice {
            0 => menu_locales(cfg),
            1 => menu_mirrors(cfg),
            2 => menu_disk(cfg),
            3 => menu_swap(cfg),
            4 => menu_bootloader(cfg),
            5 => menu_kernels(cfg),
            6 => {
                if let Some(h) = input_text("Hostname", "Enter system hostname:", &cfg.hostname, false) {
                    if !h.trim().is_empty() {
                        cfg.hostname = h.trim().to_string();
                    }
                }
            }
            7 => menu_auth(cfg),
            8 => menu_profile(cfg),
            9 => menu_apps(cfg),
            10 => menu_network(cfg),
            11 => {
                let cur = cfg.additional_packages.join(" ");
                if let Some(pkgs) = input_text(
                    "Additional packages",
                    "Enter space-separated packages from sunrise/system/world/galaxy/extra:",
                    &cur,
                    false,
                ) {
                    cfg.additional_packages = pkgs.split_whitespace().map(str::to_string).collect();
                }
            }
            12 => menu_timezone(cfg),
            13 => {
                let items = vec![
                    ("Enable NTP time sync (chronyd via sinit)".into(), vec![]),
                    ("Disable NTP".into(), vec![]),
                ];
                if let Some(i) = select_one("Automatic time sync (NTP)", &items, usize::from(!cfg.ntp)) {
                    cfg.ntp = i == 0;
                }
            }
            14 => {} // separator
            15 => menu_save_config(cfg),
            16 => {
                let missing = cfg.missing_requirements();
                if !missing.is_empty() {
                    let mut lines = vec!["The following required settings are incomplete:".to_string(), String::new()];
                    for m in missing {
                        lines.push(format!("  - {m}"));
                    }
                    show_message("Cannot Install Yet", &lines);
                } else {
                    let summary = build_summary_lines(cfg);
                    if confirm_modal("Confirm Installation (ALL TARGET DATA WILL BE ERASED)", &summary) {
                        return Ok(true);
                    }
                }
            }
            17 => return Ok(false),
            _ => {}
        }
    }
}

fn build_global_entries(cfg: &SunriseConfig) -> Vec<GlobalMenuEntry> {
    let missing = cfg.missing_requirements();
    let mut install_prev = if missing.is_empty() {
        vec![
            "Ready to install Sunrise Linux!".into(),
            String::new(),
        ]
    } else {
        let mut v = vec!["Missing required fields:".into(), String::new()];
        for m in &missing {
            v.push(format!(" * {m}"));
        }
        v.push(String::new());
        v
    };
    install_prev.extend(build_summary_lines(cfg));

    vec![
        GlobalMenuEntry {
            label: "Locales".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![
                format!("Keyboard layout : {}", cfg.locale.kb_layout),
                format!("Locale language : {}", cfg.locale.sys_lang),
                format!("Encoding        : {}", cfg.locale.sys_enc),
            ],
        },
        GlobalMenuEntry {
            label: "Mirrors and repositories".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![
                format!("[sunrise]        : {}", enabled_str(cfg.mirrors.enable_sunrise)),
                format!("Artix repos      : {} (system/world/galaxy)", enabled_str(cfg.mirrors.enable_artix)),
                format!("Arch [extra]     : {}", enabled_str(cfg.mirrors.enable_arch_extra)),
                format!("Artix [lib32]    : {}", enabled_str(cfg.mirrors.enable_lib32)),
                format!("Arch [multilib]  : {}", enabled_str(cfg.mirrors.enable_multilib)),
                format!("ParallelDownloads: {}", cfg.parallel_downloads),
            ],
        },
        GlobalMenuEntry {
            label: "Disk configuration".into(),
            configured: cfg.disk.mode == DiskLayoutMode::PreMounted || cfg.disk.disk.is_some(),
            mandatory: true,
            separator: false,
            preview: vec![
                format!(
                    "Mode       : {}",
                    if cfg.disk.mode == DiskLayoutMode::PreMounted {
                        "Pre-mounted (/mnt)"
                    } else {
                        "Best-effort default partition layout"
                    }
                ),
                format!(
                    "Disk       : {}",
                    cfg.disk.disk.as_deref().unwrap_or("<not selected>")
                ),
                format!("Filesystem : {}", cfg.disk.filesystem.as_str()),
                format!(
                    "BTRFS      : subvols={}, compress={}",
                    cfg.disk.btrfs_subvolumes, cfg.disk.btrfs_compression
                ),
                format!(
                    "Encryption : {}",
                    if cfg.disk.encryption_password.is_some() {
                        "LUKS2 enabled"
                    } else {
                        "none"
                    }
                ),
            ],
        },
        GlobalMenuEntry {
            label: "Swap".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![
                format!("Type      : {}", cfg.swap.mode.as_str()),
                format!("Size      : {} MiB", cfg.swap.size_mb),
                format!("Algorithm : {}", cfg.swap.algorithm),
            ],
        },
        GlobalMenuEntry {
            label: "Bootloader".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![
                format!("Bootloader : {}", cfg.bootloader.bootloader.as_str()),
                format!("Removable  : {}", cfg.bootloader.removable),
                "Init param : init=/usr/bin/init (sinit)".into(),
            ],
        },
        GlobalMenuEntry {
            label: "Kernels".into(),
            configured: !cfg.kernels.is_empty(),
            mandatory: true,
            separator: false,
            preview: cfg
                .kernels
                .iter()
                .map(|k| format!("  - {k}"))
                .collect(),
        },
        GlobalMenuEntry {
            label: "Hostname".into(),
            configured: !cfg.hostname.is_empty(),
            mandatory: false,
            separator: false,
            preview: vec![format!("Hostname : {}", cfg.hostname)],
        },
        GlobalMenuEntry {
            label: "Authentication".into(),
            configured: cfg.auth.has_credentials(),
            mandatory: true,
            separator: false,
            preview: {
                let mut v = vec![format!(
                    "Root password : {}",
                    if cfg.auth.root_password.is_empty() { "[not set]" } else { "********" }
                )];
                v.push(format!("Users ({}):", cfg.auth.users.len()));
                for u in &cfg.auth.users {
                    v.push(format!(
                        "  - {} (sudo: {})",
                        u.username,
                        if u.sudo { "yes" } else { "no" }
                    ));
                }
                v
            },
        },
        GlobalMenuEntry {
            label: "Profile".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: {
                let mut v = vec![format!("Profile  : {}", cfg.profile.summary_line())];
                if matches!(cfg.profile.kind, ProfileKind::Desktop | ProfileKind::Xorg) {
                    v.push(format!("Graphics : {}", cfg.profile.gfx_driver.label()));
                    v.push(format!("Seat     : {}", cfg.profile.seat_access.as_str()));
                }
                let p = cfg.profile.packages();
                if !p.is_empty() {
                    v.push(format!("Packages ({}): {}", p.len(), p.join(", ")));
                }
                v
            },
        },
        GlobalMenuEntry {
            label: "Applications".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![
                format!("Audio     : {}", cfg.apps.audio.as_str()),
                format!("Bluetooth : {}", enabled_str(cfg.apps.bluetooth)),
                format!("CUPS      : {}", enabled_str(cfg.apps.cups)),
                format!("Firewall  : {}", if cfg.apps.firewall_ufw { "ufw" } else { "none" }),
                format!("Fonts     : {}", if cfg.apps.fonts.is_empty() { "none".into() } else { cfg.apps.fonts.join(", ") }),
            ],
        },
        GlobalMenuEntry {
            label: "Network configuration".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![format!("Network : {}", cfg.network.as_str())],
        },
        GlobalMenuEntry {
            label: "Additional packages".into(),
            configured: !cfg.additional_packages.is_empty(),
            mandatory: false,
            separator: false,
            preview: if cfg.additional_packages.is_empty() {
                vec!["No extra packages added.".into()]
            } else {
                cfg.additional_packages
                    .iter()
                    .map(|p| format!("  - {p}"))
                    .collect()
            },
        },
        GlobalMenuEntry {
            label: "Timezone".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![format!("Timezone : {}", cfg.timezone)],
        },
        GlobalMenuEntry {
            label: "Automatic time sync (NTP)".into(),
            configured: true,
            mandatory: false,
            separator: false,
            preview: vec![format!("NTP (chronyd) : {}", enabled_str(cfg.ntp))],
        },
        GlobalMenuEntry {
            label: String::new(),
            configured: false,
            mandatory: false,
            separator: true,
            preview: vec![],
        },
        GlobalMenuEntry {
            label: "Save configuration".into(),
            configured: false,
            mandatory: false,
            separator: false,
            preview: vec!["Export JSON configuration to disk.".into()],
        },
        GlobalMenuEntry {
            label: "Install".into(),
            configured: missing.is_empty(),
            mandatory: false,
            separator: false,
            preview: install_prev,
        },
        GlobalMenuEntry {
            label: "Abort".into(),
            configured: false,
            mandatory: false,
            separator: false,
            preview: vec!["Exit installer without modifying disks.".into()],
        },
    ]
}

fn enabled_str(v: bool) -> &'static str {
    if v { "enabled" } else { "disabled" }
}

fn menu_locales(cfg: &mut SunriseConfig) {
    loop {
        let items = vec![
            (format!("Keyboard layout : {}", cfg.locale.kb_layout), vec![]),
            (format!("Locale language : {}", cfg.locale.sys_lang), vec![]),
            ("Back".into(), vec![]),
        ];
        match select_one("Locales", &items, 0) {
            Some(0) => {
                let kbs: Vec<(String, Vec<String>)> = ["us", "ru", "ua", "de", "fr", "uk", "es", "pl", "colemak", "dvorak"]
                    .iter()
                    .map(|k| ((*k).to_string(), vec![]))
                    .collect();
                if let Some(i) = select_one("Keyboard layout (use / to filter)", &kbs, 0) {
                    cfg.locale.kb_layout = kbs[i].0.clone();
                }
            }
            Some(1) => {
                let langs: Vec<(String, Vec<String>)> = [
                    "en_US.UTF-8",
                    "ru_RU.UTF-8",
                    "uk_UA.UTF-8",
                    "de_DE.UTF-8",
                    "fr_FR.UTF-8",
                    "en_GB.UTF-8",
                    "pl_PL.UTF-8",
                    "C.UTF-8",
                ]
                .iter()
                .map(|l| ((*l).to_string(), vec![]))
                .collect();
                if let Some(i) = select_one("Locale language", &langs, 0) {
                    cfg.locale.sys_lang = langs[i].0.clone();
                }
            }
            _ => return,
        }
    }
}

fn menu_mirrors(cfg: &mut SunriseConfig) {
    let options = [
        ("Arch [extra] fallback repository".to_string(), vec!["Enables 7,461+ extra Arch Linux packages alongside Artix.".into()]),
        ("Artix [lib32] (32-bit Steam/Wine libs)".to_string(), vec!["Uncomments [lib32] in /etc/rustman/rustman.conf.".into()]),
        ("Arch [multilib]".to_string(), vec!["Uncomments [multilib] in /etc/rustman/rustman.conf.".into()]),
    ];
    let mut init = Vec::new();
    if cfg.mirrors.enable_arch_extra { init.push(0); }
    if cfg.mirrors.enable_lib32 { init.push(1); }
    if cfg.mirrors.enable_multilib { init.push(2); }
    if let Some(picked) = select_multi("Optional Repositories (Sunrise + Artix always enabled)", &options, &init) {
        cfg.mirrors.enable_arch_extra = picked.contains(&0);
        cfg.mirrors.enable_lib32 = picked.contains(&1);
        cfg.mirrors.enable_multilib = picked.contains(&2);
    }
    if let Some(pd) = input_text(
        "Parallel Downloads",
        "Set rustman ParallelDownloads count (1-16):",
        &cfg.parallel_downloads.to_string(),
        false,
    ) {
        if let Ok(v) = pd.trim().parse::<u32>() {
            cfg.parallel_downloads = v.clamp(1, 16);
        }
    }
}

fn menu_disk(cfg: &mut SunriseConfig) {
    let mode_items = vec![
        (
            "Use a best-effort default partition layout".into(),
            vec![
                "Automatically partitions selected disk with GPT.".into(),
                "Creates EFI (512M) or BIOS boot (1M) + root filesystem.".into(),
            ],
        ),
        (
            "Pre-mounted configuration (/mnt)".into(),
            vec![
                "Use partitions you already partitioned and mounted at /mnt.".into(),
            ],
        ),
    ];
    let Some(mode_idx) = select_one("Disk configuration", &mode_items, usize::from(cfg.disk.mode == DiskLayoutMode::PreMounted)) else {
        return;
    };
    if mode_idx == 1 {
        cfg.disk.mode = DiskLayoutMode::PreMounted;
        return;
    }
    cfg.disk.mode = DiskLayoutMode::BestEffort;

    let disks = list_disks();
    if disks.is_empty() {
        show_message("No Disks Found", &["lsblk returned no block disks.".into()]);
        return;
    }
    let disk_items: Vec<(String, Vec<String>)> = disks
        .iter()
        .map(|d| {
            (
                format!("{}  [{}]  {}", d.path, d.size, d.model),
                vec![
                    format!("Device    : {}", d.path),
                    format!("Size      : {}", d.size),
                    format!("Model     : {}", d.model),
                    format!("Transport : {}", d.transport),
                ],
            )
        })
        .collect();
    let Some(di) = select_one("Select target disk", &disk_items, 0) else {
        return;
    };
    cfg.disk.disk = Some(disks[di].path.clone());

    let fs_items: Vec<(String, Vec<String>)> = FilesystemType::ALL
        .iter()
        .map(|f| (f.as_str().to_string(), vec![format!("Format root with {}", f.as_str())]))
        .collect();
    if let Some(fi) = select_one("Select root filesystem", &fs_items, 0) {
        cfg.disk.filesystem = FilesystemType::ALL[fi];
    }

    if cfg.disk.filesystem == FilesystemType::Btrfs {
        cfg.disk.btrfs_subvolumes = confirm_modal(
            "BTRFS Subvolumes",
            &[
                "Create standard archinstall BTRFS subvolume layout?".into(),
                "  @ (/)  @home (/home)  @log (/var/log)  @pkg (/var/cache/pacman/pkg)  @.snapshots".into(),
            ],
        );
        cfg.disk.btrfs_compression = confirm_modal(
            "BTRFS Compression",
            &["Enable zstd transparent filesystem compression?".into()],
        );
    }

    if confirm_modal(
        "Disk Encryption (LUKS2)",
        &[
            "Encrypt the root partition with LUKS2?".into(),
            "Select 'Back / No' to skip encryption.".into(),
        ],
    ) {
        if let Some(pw) = input_text("LUKS2 Passphrase", "Enter disk encryption passphrase:", "", true) {
            if !pw.is_empty() {
                cfg.disk.encryption_password = Some(pw);
            }
        }
    } else {
        cfg.disk.encryption_password = None;
    }
}

fn menu_swap(cfg: &mut SunriseConfig) {
    let items = vec![
        (SwapMode::Zram.as_str().into(), vec!["Compressed in-RAM swap managed via sinit (/etc/sinit/init.d/zram).".into()]),
        (SwapMode::Swapfile.as_str().into(), vec!["Creates /swapfile on the root partition.".into()]),
        (SwapMode::Disabled.as_str().into(), vec!["No swap configured.".into()]),
    ];
    if let Some(i) = select_one("Swap Configuration", &items, 0) {
        cfg.swap.mode = match i {
            0 => SwapMode::Zram,
            1 => SwapMode::Swapfile,
            _ => SwapMode::Disabled,
        };
        if cfg.swap.mode != SwapMode::Disabled {
            if let Some(sz) = input_text("Swap Size", "Enter swap size in MiB:", &cfg.swap.size_mb.to_string(), false) {
                if let Ok(v) = sz.trim().parse::<u64>() {
                    cfg.swap.size_mb = v.max(64);
                }
            }
        }
    }
}

fn menu_bootloader(cfg: &mut SunriseConfig) {
    let items: Vec<(String, Vec<String>)> = Bootloader::ALL
        .iter()
        .map(|b| {
            let mut note = vec![format!("Bootloader: {}", b.as_str())];
            if b.is_uefi_only() {
                note.push("Requires UEFI firmware.".into());
            }
            if *b == Bootloader::Grub {
                note.push("Recommended default for both BIOS and UEFI on Sunrise Linux.".into());
            }
            (b.as_str().to_string(), note)
        })
        .collect();
    if let Some(i) = select_one("Bootloader", &items, 0) {
        cfg.bootloader.bootloader = Bootloader::ALL[i];
        if has_uefi() && matches!(cfg.bootloader.bootloader, Bootloader::Grub | Bootloader::Limine) {
            cfg.bootloader.removable = confirm_modal(
                "GRUB/UEFI Removable Path",
                &["Also install to removable/fallback EFI path (--removable)? Recommended for VMs and USB drives.".into()],
            );
        }
    }
}

fn menu_kernels(cfg: &mut SunriseConfig) {
    let items: Vec<(String, Vec<String>)> = SunriseConfig::AVAILABLE_KERNELS
        .iter()
        .map(|(k, d)| ((*k).to_string(), vec![(*d).to_string()]))
        .collect();
    let init: Vec<usize> = cfg
        .kernels
        .iter()
        .filter_map(|k| SunriseConfig::AVAILABLE_KERNELS.iter().position(|(ak, _)| ak == k))
        .collect();
    if let Some(picked) = select_multi("Select Kernel(s)", &items, &init) {
        let chosen: Vec<String> = picked
            .into_iter()
            .map(|i| SunriseConfig::AVAILABLE_KERNELS[i].0.to_string())
            .collect();
        if !chosen.is_empty() {
            cfg.kernels = chosen;
        }
    }
}

fn menu_auth(cfg: &mut SunriseConfig) {
    loop {
        let items = vec![
            (
                format!(
                    "Root password : {}",
                    if cfg.auth.root_password.is_empty() { "[not set]" } else { "********" }
                ),
                vec!["Set password for the root superuser.".into()],
            ),
            ("Add a user".into(), vec!["Create an additional regular or sudo (wheel) user.".into()]),
            ("Clear users".into(), vec![format!("Currently {} user(s) configured.", cfg.auth.users.len())]),
            ("Back".into(), vec![]),
        ];
        match select_one("Authentication", &items, 0) {
            Some(0) => {
                if let Some(pw1) = input_text("Root password", "Enter root password:", "", true) {
                    if !pw1.is_empty() {
                        if let Some(pw2) = input_text("Root password", "Confirm root password:", "", true) {
                            if pw1 == pw2 {
                                cfg.auth.root_password = pw1;
                            } else {
                                show_message("Password mismatch", &["Passwords did not match.".into()]);
                            }
                        }
                    }
                }
            }
            Some(1) => {
                if let Some(uname) = input_text("Add User", "Enter username:", "", false) {
                    let uname = uname.trim().to_string();
                    if uname.is_empty() {
                        continue;
                    }
                    if let Some(pw) = input_text("Add User", &format!("Enter password for '{uname}':"), "", true) {
                        let is_sudo = confirm_modal(
                            "Superuser Privileges",
                            &[format!("Should '{uname}' be a superuser (wheel + sudo)?")],
                        );
                        cfg.auth.users.retain(|u| u.username != uname);
                        cfg.auth.users.push(UserAccount {
                            username: uname,
                            password: pw,
                            sudo: is_sudo,
                        });
                    }
                }
            }
            Some(2) => cfg.auth.users.clear(),
            _ => return,
        }
    }
}

fn menu_profile(cfg: &mut SunriseConfig) {
    let items = vec![
        ("Desktop".into(), vec!["Desktop environment or window manager + display manager + GPU drivers.".into()]),
        ("Minimal".into(), vec!["Clean minimal base with sinit + rustman.".into()]),
        ("Server".into(), vec!["Server packages (sshd, docker, nginx, postgresql, mariadb) configured for sinit.".into()]),
        ("Xorg".into(), vec!["Bare Xorg server with GPU drivers.".into()]),
    ];
    let Some(i) = select_one("Select Profile Type", &items, 1) else {
        return;
    };
    cfg.profile.kind = match i {
        0 => ProfileKind::Desktop,
        1 => ProfileKind::Minimal,
        2 => ProfileKind::Server,
        _ => ProfileKind::Xorg,
    };

    match cfg.profile.kind {
        ProfileKind::Minimal => {}
        ProfileKind::Xorg => {
            select_gfx(cfg);
        }
        ProfileKind::Desktop => {
            let de_items: Vec<(String, Vec<String>)> = DesktopEnv::ALL
                .iter()
                .map(|d| {
                    (
                        d.name().to_string(),
                        vec![
                            format!("Display server : {}", if d.is_wayland() { "Wayland" } else { "Xorg" }),
                            format!("Packages       : {}", d.packages().join(", ")),
                        ],
                    )
                })
                .collect();
            let init: Vec<usize> = cfg
                .profile
                .desktops
                .iter()
                .filter_map(|d| DesktopEnv::ALL.iter().position(|ad| ad == d))
                .collect();
            if let Some(picked) = select_multi("Select Desktop Environment(s)", &de_items, &init) {
                cfg.profile.desktops = picked.into_iter().map(|idx| DesktopEnv::ALL[idx]).collect();
                if let Some(first) = cfg.profile.desktops.first() {
                    cfg.profile.greeter = first.default_greeter();
                }
            }
            select_gfx(cfg);
            let seat_items = vec![
                (SeatAccess::Elogind.as_str().into(), vec!["Full logind DBus interface for GNOME/Plasma/Xfce/Wayland.".into()]),
                (SeatAccess::Seatd.as_str().into(), vec!["Lightweight seat daemon (adds user to 'seat' group).".into()]),
            ];
            if let Some(si) = select_one("Seat Access", &seat_items, usize::from(cfg.profile.seat_access == SeatAccess::Seatd)) {
                cfg.profile.seat_access = if si == 1 { SeatAccess::Seatd } else { SeatAccess::Elogind };
            }
            let gr_items: Vec<(String, Vec<String>)> = GreeterType::ALL
                .iter()
                .map(|g| (g.as_str().into(), vec![format!("Packages: {:?}", g.packages())]))
                .collect();
            let gr_def = GreeterType::ALL.iter().position(|g| *g == cfg.profile.greeter).unwrap_or(0);
            if let Some(gi) = select_one("Greeter / Display Manager", &gr_items, gr_def) {
                cfg.profile.greeter = GreeterType::ALL[gi];
            }
        }
        ProfileKind::Server => {
            let srv_items: Vec<(String, Vec<String>)> = ServerType::ALL
                .iter()
                .map(|s| (s.as_str().into(), vec![format!("Packages: {}", s.packages().join(", "))]))
                .collect();
            let init: Vec<usize> = cfg
                .profile
                .servers
                .iter()
                .filter_map(|s| ServerType::ALL.iter().position(|asrv| asrv == s))
                .collect();
            if let Some(picked) = select_multi("Select Server Applications", &srv_items, &init) {
                cfg.profile.servers = picked.into_iter().map(|idx| ServerType::ALL[idx]).collect();
            }
        }
    }
}

fn select_gfx(cfg: &mut SunriseConfig) {
    let items: Vec<(String, Vec<String>)> = GfxDriver::ALL
        .iter()
        .map(|g| (g.label().to_string(), vec![format!("Packages: {}", g.packages().join(", "))]))
        .collect();
    let def = GfxDriver::ALL.iter().position(|g| *g == cfg.profile.gfx_driver).unwrap_or(0);
    if let Some(gi) = select_one("Graphics Driver", &items, def) {
        cfg.profile.gfx_driver = GfxDriver::ALL[gi];
    }
}

fn menu_apps(cfg: &mut SunriseConfig) {
    loop {
        let items = vec![
            (format!("Audio     : {}", cfg.apps.audio.as_str()), vec![]),
            (format!("Bluetooth : {}", enabled_str(cfg.apps.bluetooth)), vec!["Installs bluez + bluez-utils + sinit service.".into()]),
            (format!("Print     : {}", enabled_str(cfg.apps.cups)), vec!["Installs cups + sinit cupsd service.".into()]),
            (format!("Firewall  : {}", if cfg.apps.firewall_ufw { "ufw" } else { "none" }), vec!["Installs ufw + sinit boot hook.".into()]),
            (format!("Fonts ({}) : {}", cfg.apps.fonts.len(), cfg.apps.fonts.join(", ")), vec![]),
            ("Back".into(), vec![]),
        ];
        match select_one("Applications", &items, 0) {
            Some(0) => {
                let a = vec![
                    ("PipeWire (recommended)".into(), vec![]),
                    ("PulseAudio".into(), vec![]),
                    ("None".into(), vec![]),
                ];
                if let Some(ai) = select_one("Audio Server", &a, 0) {
                    cfg.apps.audio = match ai {
                        0 => AudioServer::Pipewire,
                        1 => AudioServer::Pulseaudio,
                        _ => AudioServer::None,
                    };
                }
            }
            Some(1) => cfg.apps.bluetooth = !cfg.apps.bluetooth,
            Some(2) => cfg.apps.cups = !cfg.apps.cups,
            Some(3) => cfg.apps.firewall_ufw = !cfg.apps.firewall_ufw,
            Some(4) => {
                let font_items: Vec<(String, Vec<String>)> = AppConfig::AVAILABLE_FONTS
                    .iter()
                    .map(|(f, d)| ((*f).to_string(), vec![(*d).to_string()]))
                    .collect();
                let init: Vec<usize> = cfg
                    .apps
                    .fonts
                    .iter()
                    .filter_map(|f| AppConfig::AVAILABLE_FONTS.iter().position(|(af, _)| af == f))
                    .collect();
                if let Some(picked) = select_multi("Select Fonts", &font_items, &init) {
                    cfg.apps.fonts = picked
                        .into_iter()
                        .map(|i| AppConfig::AVAILABLE_FONTS[i].0.to_string())
                        .collect();
                }
            }
            _ => return,
        }
    }
}

fn menu_network(cfg: &mut SunriseConfig) {
    let items = vec![
        (NetworkMode::Dhcpcd.as_str().into(), vec!["Lightweight DHCP client managed by sinit.".into()]),
        (NetworkMode::NetworkManager.as_str().into(), vec!["Full Wi-Fi/Ethernet manager + sinit service.".into()]),
        (NetworkMode::CopyIso.as_str().into(), vec!["Copies live ISO network setup + dhcpcd.".into()]),
        (NetworkMode::None.as_str().into(), vec!["Manual network setup later.".into()]),
    ];
    if let Some(i) = select_one("Network configuration", &items, 0) {
        cfg.network = match i {
            0 => NetworkMode::Dhcpcd,
            1 => NetworkMode::NetworkManager,
            2 => NetworkMode::CopyIso,
            _ => NetworkMode::None,
        };
    }
}

fn menu_timezone(cfg: &mut SunriseConfig) {
    let mut zones = collect_timezones();
    if zones.is_empty() {
        zones = vec![
            "UTC", "Europe/Kyiv", "Europe/London", "Europe/Berlin",
            "Europe/Warsaw", "Europe/Moscow", "America/New_York",
            "America/Los_Angeles", "Asia/Tokyo",
        ]
        .into_iter()
        .map(str::to_string)
        .collect();
    }
    let items: Vec<(String, Vec<String>)> = zones.into_iter().map(|z| (z, vec![])).collect();
    let def = items.iter().position(|(z, _)| z == &cfg.timezone).unwrap_or(0);
    if let Some(i) = select_one("Timezone (press / to search)", &items, def) {
        cfg.timezone = items[i].0.clone();
    }
}

fn collect_timezones() -> Vec<String> {
    let base = Path::new("/usr/share/zoneinfo");
    if !base.is_dir() {
        return Vec::new();
    }
    let mut zones = Vec::new();
    walk_zoneinfo(base, base, &mut zones);
    zones.sort();
    zones
}

fn walk_zoneinfo(root: &Path, dir: &Path, out: &mut Vec<String>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for ent in rd.flatten() {
        let p = ent.path();
        let name = ent.file_name().to_string_lossy().into_owned();
        if matches!(name.as_str(), "posix" | "right" | "Etc") && dir == root {
            continue;
        }
        if p.is_dir() {
            walk_zoneinfo(root, &p, out);
        } else if p.is_file() && !name.ends_with(".tab") && !name.ends_with(".list") && name != "leapseconds" {
            if let Ok(rel) = p.strip_prefix(root) {
                out.push(rel.to_string_lossy().into_owned());
            }
        }
    }
}

fn menu_save_config(cfg: &SunriseConfig) {
    let Some(path) = input_text(
        "Save Configuration",
        "Enter path to save JSON config:",
        "/tmp/sunrise_configuration.json",
        false,
    ) else {
        return;
    };
    match fs::write(&path, cfg.to_json(false)) {
        Ok(()) => show_message(
            "Saved",
            &[
                format!("Saved configuration (without passwords) to: {path}"),
                "Run with: sunrise-install --config <file>".into(),
            ],
        ),
        Err(e) => show_message("Save failed", &[format!("Failed to write {path}: {e}")]),
    }
}

pub fn build_summary_lines(cfg: &SunriseConfig) -> Vec<String> {
    let pkgs = cfg.resolved_packages();
    vec![
        format!(
            "Target Disk   : {}",
            if cfg.disk.mode == DiskLayoutMode::PreMounted {
                "Pre-mounted (/mnt)".to_string()
            } else {
                cfg.disk.disk.clone().unwrap_or_else(|| "<unset>".into())
            }
        ),
        format!(
            "Filesystem    : {} (LUKS2: {})",
            cfg.disk.filesystem.as_str(),
            if cfg.disk.encryption_password.is_some() { "yes" } else { "no" }
        ),
        format!("Bootloader    : {} ({})", cfg.bootloader.bootloader.as_str(), if has_uefi() { "UEFI" } else { "BIOS" }),
        format!("Swap          : {} ({} MiB)", cfg.swap.mode.as_str(), cfg.swap.size_mb),
        format!("Kernels       : {}", cfg.kernels.join(", ")),
        format!("Hostname      : {}", cfg.hostname),
        format!("Locale / KB   : {} / {}", cfg.locale.sys_lang, cfg.locale.kb_layout),
        format!("Timezone      : {} (NTP: {})", cfg.timezone, cfg.ntp),
        format!("Profile       : {}", cfg.profile.summary_line()),
        format!("Network       : {}", cfg.network.as_str()),
        format!("Packages ({}) : {}", pkgs.len(), pkgs.join(" ")),
    ]
}
