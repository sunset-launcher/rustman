//! Generates and enables native `sinit` (OpenRC-style + runit-style) services
//! for systemd-free desktops, networking, zram, audio, and server workloads.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::Path;

use crate::models::{
    AppConfig, GreeterType, NetworkMode, ProfileConfig, ProfileKind, SeatAccess, ServerType,
    SunriseConfig, SwapMode,
};

fn write_init_script(target: &Path, name: &str, runlevel: &str, body: &str) -> Result<(), String> {
    let init_dir = target.join("etc/sinit/init.d");
    let rl_dir = target.join("etc/sinit/runlevels").join(runlevel);
    fs::create_dir_all(&init_dir).map_err(|e| format!("mkdir init.d: {e}"))?;
    fs::create_dir_all(&rl_dir).map_err(|e| format!("mkdir runlevel {runlevel}: {e}"))?;

    let script_path = init_dir.join(name);
    fs::write(&script_path, body).map_err(|e| format!("write init.d/{name}: {e}"))?;
    fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755))
        .map_err(|e| format!("chmod init.d/{name}: {e}"))?;

    let link_path = rl_dir.join(name);
    let _ = fs::remove_file(&link_path);
    symlink(format!("../../init.d/{name}"), &link_path)
        .map_err(|e| format!("enable {runlevel}/{name}: {e}"))?;
    Ok(())
}

fn disable_init_script(target: &Path, name: &str, runlevel: &str) {
    let link_path = target.join("etc/sinit/runlevels").join(runlevel).join(name);
    let _ = fs::remove_file(link_path);
}

pub fn configure_sinit_services(target: &Path, cfg: &SunriseConfig) -> Result<(), String> {
    // Ensure syslogd -> busybox exists
    let busybox = target.join("usr/bin/busybox");
    let syslogd = target.join("usr/bin/syslogd");
    if busybox.exists() && !syslogd.exists() {
        let _ = symlink("busybox", &syslogd);
    }

    // 1. Zram swap service (replaces systemd zram-generator)
    if cfg.swap.mode == SwapMode::Zram {
        let bytes = cfg.swap.size_mb.max(128) * 1024 * 1024;
        let algo = &cfg.swap.algorithm;
        let script = format!(
            "#!/bin/sh\n\
             # boot: configure zram compressed swap device\n\
             description=\"Zram swap\"\n\
             depend() {{\n\
             \tafter kmod localmount\n\
             }}\n\
             start() {{\n\
             \tmodprobe zram num_devices=1 2>/dev/null || return 0\n\
             \t[ -b /dev/zram0 ] || return 0\n\
             \t[ -e /sys/block/zram0/comp_algorithm ] && printf '%s' '{algo}' > /sys/block/zram0/comp_algorithm 2>/dev/null || true\n\
             \tprintf '%s' '{bytes}' > /sys/block/zram0/disksize || return 1\n\
             \tmkswap -L zram0 /dev/zram0 >/dev/null 2>&1 || return 1\n\
             \tswapon -p 100 /dev/zram0 || return 1\n\
             }}\n\
             stop() {{\n\
             \tswapoff /dev/zram0 2>/dev/null || true\n\
             \treturn 0\n\
             }}\n"
        );
        write_init_script(target, "zram", "boot", &script)?;
    }

    // 2. Networking
    match cfg.network {
        NetworkMode::Dhcpcd | NetworkMode::CopyIso => {
            // dhcpcd is already in sinit default runlevel
        }
        NetworkMode::NetworkManager => {
            disable_init_script(target, "dhcpcd", "default");
            write_dbus_service(target)?;
            write_init_script(
                target,
                "NetworkManager",
                "default",
                "#!/bin/sh\n\
                 description=\"NetworkManager\"\n\
                 command=/usr/bin/NetworkManager\n\
                 command_args=\"--no-daemon\"\n\
                 depend() {\n\
                 \tneed dbus localmount\n\
                 \tprovide net\n\
                 }\n",
            )?;
        }
        NetworkMode::None => {
            disable_init_script(target, "dhcpcd", "default");
        }
    }

    // 3. NTP
    if cfg.ntp {
        write_init_script(
            target,
            "chronyd",
            "default",
            "#!/bin/sh\n\
             description=\"Chrony NTP daemon\"\n\
             command=/usr/bin/chronyd\n\
             command_args=\"-n\"\n\
             depend() {\n\
             \tneed net\n\
             }\n",
        )?;
    }

    // 4. Desktop services (dbus, seatd/elogind, display manager)
    configure_profile_services(target, &cfg.profile)?;

    // 5. Application services (bluetooth, cups, ufw)
    configure_app_services(target, &cfg.apps)?;

    Ok(())
}

fn write_dbus_service(target: &Path) -> Result<(), String> {
    write_init_script(
        target,
        "dbus",
        "default",
        "#!/bin/sh\n\
         description=\"D-Bus system message bus\"\n\
         command=/usr/bin/dbus-daemon\n\
         command_args=\"--system --nofork --nopidfile\"\n\
         depend() {\n\
         \tneed localmount\n\
         }\n\
         start_pre() {\n\
         \tmkdir -p /run/dbus\n\
         \tdbus-uuidgen --ensure 2>/dev/null || true\n\
         }\n",
    )
}

fn configure_profile_services(target: &Path, profile: &ProfileConfig) -> Result<(), String> {
    if profile.kind == ProfileKind::Desktop {
        write_dbus_service(target)?;
        match profile.seat_access {
            SeatAccess::Seatd => {
                write_init_script(
                    target,
                    "seatd",
                    "default",
                    "#!/bin/sh\n\
                     description=\"Seat management daemon\"\n\
                     command=/usr/bin/seatd\n\
                     command_args=\"-g seat\"\n\
                     depend() {\n\
                     \tneed localmount\n\
                     }\n",
                )?;
            }
            SeatAccess::Elogind => {
                write_init_script(
                    target,
                    "elogind",
                    "default",
                    "#!/bin/sh\n\
                     description=\"elogind session manager\"\n\
                     command=/usr/lib/elogind/elogind\n\
                     depend() {\n\
                     \tneed dbus localmount\n\
                     }\n",
                )?;
            }
        }

        if let Some(svc) = profile.greeter.service_name() {
            let cmd = match profile.greeter {
                GreeterType::Lightdm => "/usr/bin/lightdm",
                GreeterType::Sddm => "/usr/bin/sddm",
                GreeterType::Gdm => "/usr/bin/gdm",
                GreeterType::Greetd => "/usr/bin/greetd",
                GreeterType::None => "",
            };
            if !cmd.is_empty() {
                if profile.greeter == GreeterType::Greetd {
                    let greet_dir = target.join("etc/greetd");
                    let _ = fs::create_dir_all(&greet_dir);
                    let launch_cmd = profile
                        .desktops
                        .first()
                        .map(|d| match d {
                            crate::models::DesktopEnv::Sway => "sway",
                            crate::models::DesktopEnv::Hyprland => "Hyprland",
                            _ => "sh",
                        })
                        .unwrap_or("sh");
                    let _ = fs::write(
                        greet_dir.join("config.toml"),
                        format!(
                            "[terminal]\nvt = 1\n\n[default_session]\ncommand = \"tuigreet --cmd {launch_cmd}\"\nuser = \"greeter\"\n"
                        ),
                    );
                }
                write_init_script(
                    target,
                    svc,
                    "default",
                    &format!(
                        "#!/bin/sh\n\
                         description=\"Display manager ({svc})\"\n\
                         command={cmd}\n\
                         depend() {{\n\
                         \tneed dbus localmount\n\
                         }}\n"
                    ),
                )?;
            }
        }
    } else if profile.kind == ProfileKind::Server {
        for srv in &profile.servers {
            match srv {
                ServerType::Sshd => {} // enabled by default in sinit
                ServerType::Docker => {
                    write_init_script(
                        target,
                        "dockerd",
                        "default",
                        "#!/bin/sh\n\
                         description=\"Docker daemon\"\n\
                         command=/usr/bin/dockerd\n\
                         depend() {\n\
                         \tneed net localmount\n\
                         }\n",
                    )?;
                }
                ServerType::Nginx => {
                    write_init_script(
                        target,
                        "nginx",
                        "default",
                        "#!/bin/sh\n\
                         description=\"Nginx web server\"\n\
                         command=/usr/bin/nginx\n\
                         command_args=\"-g 'daemon off;'\"\n\
                         depend() {\n\
                         \tneed net localmount\n\
                         }\n",
                    )?;
                }
                ServerType::Postgresql | ServerType::Mariadb => {
                    // DB services require post-initdb cluster creation before enabling daemon
                }
            }
        }
    }
    Ok(())
}

fn configure_app_services(target: &Path, apps: &AppConfig) -> Result<(), String> {
    if apps.bluetooth {
        write_dbus_service(target)?;
        write_init_script(
            target,
            "bluetoothd",
            "default",
            "#!/bin/sh\n\
             description=\"Bluetooth daemon\"\n\
             command=/usr/lib/bluetooth/bluetoothd\n\
             command_args=\"-n\"\n\
             depend() {\n\
             \tneed dbus localmount\n\
             }\n",
        )?;
    }
    if apps.cups {
        write_dbus_service(target)?;
        write_init_script(
            target,
            "cupsd",
            "default",
            "#!/bin/sh\n\
             description=\"CUPS print server\"\n\
             command=/usr/bin/cupsd\n\
             command_args=\"-f\"\n\
             depend() {\n\
             \tneed dbus localmount\n\
             }\n",
        )?;
    }
    if apps.firewall_ufw {
        write_init_script(
            target,
            "ufw",
            "boot",
            "#!/bin/sh\n\
             description=\"Uncomplicated Firewall\"\n\
             depend() {\n\
             \tafter loopback\n\
             }\n\
             start() {\n\
             \t/usr/lib/ufw/ufw-init start || return 1\n\
             }\n\
             stop() {\n\
             \t/usr/lib/ufw/ufw-init stop || true\n\
             }\n",
        )?;
    }
    Ok(())
}
