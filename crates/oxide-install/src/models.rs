//! Configuration models and JSON serialization (ported from `archinstall/lib/models/`).

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::hardware::{has_uefi, GfxDriver};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FilesystemType {
    Ext4,
    Btrfs,
    Xfs,
    F2fs,
}

impl FilesystemType {
    pub const ALL: &'static [FilesystemType] = &[
        FilesystemType::Ext4,
        FilesystemType::Btrfs,
        FilesystemType::Xfs,
        FilesystemType::F2fs,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Ext4 => "ext4",
            Self::Btrfs => "btrfs",
            Self::Xfs => "xfs",
            Self::F2fs => "f2fs",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|f| f.as_str() == s)
    }

    pub fn mkfs_packages(&self) -> &'static [&'static str] {
        match self {
            Self::Ext4 => &["e2fsprogs"],
            Self::Btrfs => &["btrfs-progs"],
            Self::Xfs => &["xfsprogs"],
            Self::F2fs => &["f2fs-tools"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskLayoutMode {
    BestEffort,
    PreMounted,
}

#[derive(Clone, Debug)]
pub struct DiskConfig {
    pub mode: DiskLayoutMode,
    pub disk: Option<String>,
    pub mountpoint: PathBuf,
    pub filesystem: FilesystemType,
    pub btrfs_subvolumes: bool,
    pub btrfs_compression: bool,
    pub encryption_password: Option<String>,
}

impl Default for DiskConfig {
    fn default() -> Self {
        Self {
            mode: DiskLayoutMode::BestEffort,
            disk: None,
            mountpoint: PathBuf::from("/mnt"),
            filesystem: FilesystemType::Ext4,
            btrfs_subvolumes: true,
            btrfs_compression: true,
            encryption_password: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwapMode {
    Zram,
    Swapfile,
    Disabled,
}

impl SwapMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Zram => "zram (RAM compressed swap)",
            Self::Swapfile => "swapfile (/swapfile)",
            Self::Disabled => "disabled",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Zram => "zram",
            Self::Swapfile => "swapfile",
            Self::Disabled => "disabled",
        }
    }
}

#[derive(Clone, Debug)]
pub struct SwapConfig {
    pub mode: SwapMode,
    pub size_mb: u64,
    pub algorithm: String,
}

impl Default for SwapConfig {
    fn default() -> Self {
        Self {
            mode: SwapMode::Zram,
            size_mb: 1024,
            algorithm: "zstd".to_string(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bootloader {
    Grub,
    Limine,
    Efistub,
    None,
}

impl Bootloader {
    pub const ALL: &'static [Bootloader] = &[
        Bootloader::Grub,
        Bootloader::Limine,
        Bootloader::Efistub,
        Bootloader::None,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Grub => "Grub",
            Self::Limine => "Limine",
            Self::Efistub => "Efistub",
            Self::None => "No bootloader",
        }
    }

    pub fn is_uefi_only(&self) -> bool {
        matches!(self, Self::Efistub)
    }

    pub fn parse(s: &str) -> Option<Self> {
        let lower = s.to_ascii_lowercase();
        match lower.as_str() {
            "grub" => Some(Self::Grub),
            "limine" => Some(Self::Limine),
            "efistub" => Some(Self::Efistub),
            "none" | "no bootloader" | "skip" => Some(Self::None),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct BootloaderConfig {
    pub bootloader: Bootloader,
    pub removable: bool,
}

impl BootloaderConfig {
    pub fn default_for(skip_boot: bool) -> Self {
        Self {
            bootloader: if skip_boot {
                Bootloader::None
            } else {
                Bootloader::Grub
            },
            removable: has_uefi(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct LocaleConfig {
    pub kb_layout: String,
    pub sys_lang: String,
    pub sys_enc: String,
}

impl Default for LocaleConfig {
    fn default() -> Self {
        Self {
            kb_layout: "us".to_string(),
            sys_lang: "en_US.UTF-8".to_string(),
            sys_enc: "UTF-8".to_string(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MirrorConfig {
    pub enable_oxide: bool,
    pub enable_artix: bool,
    pub enable_arch_extra: bool,
    pub enable_lib32: bool,
    pub enable_multilib: bool,
}

impl Default for MirrorConfig {
    fn default() -> Self {
        Self {
            enable_oxide: true,
            enable_artix: true,
            enable_arch_extra: true,
            enable_lib32: false,
            enable_multilib: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct UserAccount {
    pub username: String,
    pub password: String,
    pub sudo: bool,
}

#[derive(Clone, Debug, Default)]
pub struct AuthConfig {
    pub root_password: String,
    pub users: Vec<UserAccount>,
}

impl AuthConfig {
    pub fn has_credentials(&self) -> bool {
        !self.root_password.is_empty() || self.users.iter().any(|u| u.sudo && !u.password.is_empty())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopEnv {
    Sway,
    Hyprland,
    Xfce4,
    Plasma,
    Gnome,
    I3,
    Awesome,
    Bspwm,
    Lxqt,
    Cinnamon,
    Mate,
    Budgie,
}

impl DesktopEnv {
    pub const ALL: &'static [DesktopEnv] = &[
        DesktopEnv::Sway,
        DesktopEnv::Hyprland,
        DesktopEnv::Xfce4,
        DesktopEnv::Plasma,
        DesktopEnv::Gnome,
        DesktopEnv::I3,
        DesktopEnv::Awesome,
        DesktopEnv::Bspwm,
        DesktopEnv::Lxqt,
        DesktopEnv::Cinnamon,
        DesktopEnv::Mate,
        DesktopEnv::Budgie,
    ];

    pub fn name(&self) -> &'static str {
        match self {
            Self::Sway => "Sway",
            Self::Hyprland => "Hyprland",
            Self::Xfce4 => "Xfce4",
            Self::Plasma => "KDE Plasma",
            Self::Gnome => "GNOME",
            Self::I3 => "i3-wm",
            Self::Awesome => "Awesome",
            Self::Bspwm => "bspwm",
            Self::Lxqt => "LXQt",
            Self::Cinnamon => "Cinnamon",
            Self::Mate => "MATE",
            Self::Budgie => "Budgie",
        }
    }

    pub fn is_wayland(&self) -> bool {
        matches!(self, Self::Sway | Self::Hyprland | Self::Plasma | Self::Gnome)
    }

    pub fn packages(&self) -> &'static [&'static str] {
        match self {
            Self::Sway => &[
                "sway", "swaybg", "swaylock", "swayidle", "waybar", "wmenu", "brightnessctl",
                "grim", "slurp", "pavucontrol", "foot", "xorg-xwayland",
            ],
            Self::Hyprland => &[
                "hyprland", "dunst", "kitty", "dolphin", "wofi",
                "xdg-desktop-portal-hyprland", "qt5-wayland", "qt6-wayland", "grim", "slurp",
            ],
            Self::Xfce4 => &["xfce4", "xfce4-goodies", "pavucontrol", "gvfs", "xarchiver"],
            Self::Plasma => &["plasma-meta", "konsole", "dolphin"],
            Self::Gnome => &["gnome"],
            Self::I3 => &["i3-wm", "i3lock", "i3status", "dmenu", "xss-lock", "xterm", "lightdm-gtk-greeter"],
            Self::Awesome => &["awesome", "xterm", "feh", "slock"],
            Self::Bspwm => &["bspwm", "sxhkd", "dmenu", "xterm"],
            Self::Lxqt => &["lxqt", "breeze-icons", "xdg-utils"],
            Self::Cinnamon => &["cinnamon", "gnome-terminal", "system-config-printer"],
            Self::Mate => &["mate", "mate-extra"],
            Self::Budgie => &["budgie", "mate-terminal", "nemo"],
        }
    }

    pub fn default_greeter(&self) -> GreeterType {
        match self {
            Self::Plasma | Self::Hyprland | Self::Lxqt => GreeterType::Sddm,
            Self::Gnome => GreeterType::Gdm,
            Self::Sway => GreeterType::Greetd,
            _ => GreeterType::Lightdm,
        }
    }

    pub fn from_name(s: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|d| d.name().eq_ignore_ascii_case(s))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GreeterType {
    Lightdm,
    Sddm,
    Gdm,
    Greetd,
    None,
}

impl GreeterType {
    pub const ALL: &'static [GreeterType] = &[
        GreeterType::Lightdm,
        GreeterType::Sddm,
        GreeterType::Gdm,
        GreeterType::Greetd,
        GreeterType::None,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Lightdm => "lightdm",
            Self::Sddm => "sddm",
            Self::Gdm => "gdm",
            Self::Greetd => "greetd",
            Self::None => "none (start from TTY)",
        }
    }

    pub fn packages(&self) -> &'static [&'static str] {
        match self {
            Self::Lightdm => &["lightdm", "lightdm-gtk-greeter"],
            Self::Sddm => &["sddm"],
            Self::Gdm => &["gdm"],
            Self::Greetd => &["greetd", "greetd-tuigreet"],
            Self::None => &[],
        }
    }

    pub fn service_name(&self) -> Option<&'static str> {
        match self {
            Self::Lightdm => Some("lightdm"),
            Self::Sddm => Some("sddm"),
            Self::Gdm => Some("gdm"),
            Self::Greetd => Some("greetd"),
            Self::None => None,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|g| g.as_str().starts_with(&s.to_ascii_lowercase()))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeatAccess {
    Elogind,
    Seatd,
}

impl SeatAccess {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Elogind => "elogind (session logind, recommended)",
            Self::Seatd => "seatd (minimal seat daemon)",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Elogind => "elogind",
            Self::Seatd => "seatd",
        }
    }

    pub fn packages(&self) -> &'static [&'static str] {
        match self {
            Self::Elogind => &["elogind", "polkit", "dbus"],
            Self::Seatd => &["seatd", "polkit", "dbus"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerType {
    Sshd,
    Docker,
    Nginx,
    Postgresql,
    Mariadb,
}

impl ServerType {
    pub const ALL: &'static [ServerType] = &[
        ServerType::Sshd,
        ServerType::Docker,
        ServerType::Nginx,
        ServerType::Postgresql,
        ServerType::Mariadb,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Sshd => "sshd",
            Self::Docker => "docker",
            Self::Nginx => "nginx",
            Self::Postgresql => "postgresql",
            Self::Mariadb => "mariadb",
        }
    }

    pub fn packages(&self) -> &'static [&'static str] {
        match self {
            Self::Sshd => &["openssh"],
            Self::Docker => &["docker"],
            Self::Nginx => &["nginx"],
            Self::Postgresql => &["postgresql"],
            Self::Mariadb => &["mariadb"],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileKind {
    Minimal,
    Desktop,
    Xorg,
    Server,
}

impl ProfileKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Minimal => "Minimal",
            Self::Desktop => "Desktop",
            Self::Xorg => "Xorg",
            Self::Server => "Server",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ProfileConfig {
    pub kind: ProfileKind,
    pub desktops: Vec<DesktopEnv>,
    pub servers: Vec<ServerType>,
    pub gfx_driver: GfxDriver,
    pub greeter: GreeterType,
    pub seat_access: SeatAccess,
}

impl Default for ProfileConfig {
    fn default() -> Self {
        Self {
            kind: ProfileKind::Minimal,
            desktops: Vec::new(),
            servers: Vec::new(),
            gfx_driver: crate::hardware::detect_default_gfx(),
            greeter: GreeterType::None,
            seat_access: SeatAccess::Elogind,
        }
    }
}

impl ProfileConfig {
    pub fn packages(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        match self.kind {
            ProfileKind::Minimal => {}
            ProfileKind::Xorg => {
                out.push("xorg-server");
                out.push("xorg-xinit");
                out.push("xterm");
                out.extend(self.gfx_driver.packages());
            }
            ProfileKind::Desktop => {
                out.extend(["nano", "vim", "openssh", "htop", "wget", "smartmontools", "xdg-utils"]);
                if self.desktops.iter().any(|d| !d.is_wayland()) {
                    out.push("xorg-server");
                }
                for d in &self.desktops {
                    out.extend(d.packages());
                }
                out.extend(self.gfx_driver.packages());
                out.extend(self.seat_access.packages());
                out.extend(self.greeter.packages());
            }
            ProfileKind::Server => {
                for s in &self.servers {
                    out.extend(s.packages());
                }
            }
        }
        out
    }

    pub fn summary_line(&self) -> String {
        match self.kind {
            ProfileKind::Minimal => "Minimal (base + sinit + rustman)".to_string(),
            ProfileKind::Xorg => format!("Xorg ({})", self.gfx_driver.label()),
            ProfileKind::Desktop => {
                let des: Vec<&str> = self.desktops.iter().map(DesktopEnv::name).collect();
                let list = if des.is_empty() {
                    "none".to_string()
                } else {
                    des.join(", ")
                };
                format!("Desktop [{list}] | Greeter: {}", self.greeter.as_str())
            }
            ProfileKind::Server => {
                let sv: Vec<&str> = self.servers.iter().map(ServerType::as_str).collect();
                if sv.is_empty() {
                    "Server (none)".to_string()
                } else {
                    format!("Server [{}]", sv.join(", "))
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioServer {
    None,
    Pipewire,
    Pulseaudio,
}

impl AudioServer {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::None => "No audio server",
            Self::Pipewire => "pipewire",
            Self::Pulseaudio => "pulseaudio",
        }
    }

    pub fn packages(&self) -> &'static [&'static str] {
        match self {
            Self::None => &[],
            Self::Pipewire => &["pipewire", "pipewire-alsa", "pipewire-pulse", "wireplumber"],
            Self::Pulseaudio => &["pulseaudio", "pulseaudio-alsa"],
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub audio: AudioServer,
    pub bluetooth: bool,
    pub cups: bool,
    pub firewall_ufw: bool,
    pub fonts: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            audio: AudioServer::None,
            bluetooth: false,
            cups: false,
            firewall_ufw: false,
            fonts: Vec::new(),
        }
    }
}

impl AppConfig {
    pub const AVAILABLE_FONTS: &'static [(&'static str, &'static str)] = &[
        ("noto-fonts", "Unicode font coverage for most languages"),
        ("noto-fonts-emoji", "Color emoji for browsers and apps"),
        ("noto-fonts-cjk", "Chinese, Japanese, Korean characters"),
        ("ttf-liberation", "Arial/Times/Courier replacement"),
        ("ttf-dejavu", "Wide Unicode coverage fallback"),
    ];

    pub fn packages(&self) -> Vec<String> {
        let mut out: Vec<String> = self.audio.packages().iter().map(|s| (*s).to_string()).collect();
        if self.bluetooth {
            out.extend(["bluez".to_string(), "bluez-utils".to_string()]);
        }
        if self.cups {
            out.push("cups".to_string());
        }
        if self.firewall_ufw {
            out.push("ufw".to_string());
        }
        out.extend(self.fonts.iter().cloned());
        out
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkMode {
    Dhcpcd,
    NetworkManager,
    CopyIso,
    None,
}

impl NetworkMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Dhcpcd => "dhcpcd (sinit default DHCP client)",
            Self::NetworkManager => "NetworkManager (recommended for desktops)",
            Self::CopyIso => "Copy ISO network configuration",
            Self::None => "No network configuration",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::Dhcpcd => "dhcpcd",
            Self::NetworkManager => "NetworkManager",
            Self::CopyIso => "copy_iso",
            Self::None => "none",
        }
    }
}

#[derive(Clone, Debug)]
pub struct OxideConfig {
    pub locale: LocaleConfig,
    pub mirrors: MirrorConfig,
    pub disk: DiskConfig,
    pub swap: SwapConfig,
    pub bootloader: BootloaderConfig,
    pub kernels: Vec<String>,
    pub hostname: String,
    pub auth: AuthConfig,
    pub profile: ProfileConfig,
    pub apps: AppConfig,
    pub network: NetworkMode,
    pub parallel_downloads: u32,
    pub additional_packages: Vec<String>,
    pub timezone: String,
    pub ntp: bool,
    pub rustman_conf: PathBuf,
    pub offline: bool,
}

impl OxideConfig {
    pub const AVAILABLE_KERNELS: &'static [(&'static str, &'static str)] = &[
        ("linux-lts", "Long-term support Linux kernel (recommended)"),
        ("linux", "Latest mainline Linux kernel"),
        ("linux-zen", "Desktop/gaming tuned Linux kernel"),
        ("linux-hardened", "Security-hardened Linux kernel"),
    ];

    pub fn new(skip_boot: bool) -> Self {
        Self {
            locale: LocaleConfig::default(),
            mirrors: MirrorConfig::default(),
            disk: DiskConfig::default(),
            swap: SwapConfig::default(),
            bootloader: BootloaderConfig::default_for(skip_boot),
            kernels: vec!["linux-lts".to_string()],
            hostname: "oxide".to_string(),
            auth: AuthConfig::default(),
            profile: ProfileConfig::default(),
            apps: AppConfig::default(),
            network: NetworkMode::Dhcpcd,
            parallel_downloads: 5,
            additional_packages: Vec::new(),
            timezone: "UTC".to_string(),
            ntp: true,
            rustman_conf: PathBuf::from("/etc/rustman/rustman.conf"),
            offline: false,
        }
    }

    pub fn missing_requirements(&self) -> Vec<String> {
        let mut missing = Vec::new();
        if self.disk.mode == DiskLayoutMode::BestEffort && self.disk.disk.is_none() {
            missing.push("Disk configuration (select target disk or pre-mounted)".to_string());
        }
        if self.kernels.is_empty() {
            missing.push("Kernels (at least one kernel is required)".to_string());
        }
        if !self.auth.has_credentials() {
            missing.push("Authentication (root password or sudo user required)".to_string());
        }
        if self.bootloader.bootloader.is_uefi_only() && !has_uefi() {
            missing.push("Selected bootloader requires UEFI firmware".to_string());
        }
        missing
    }

    /// Collects all packages to install (base + kernel + ucode + fs + bootloader + profile + apps + extras).
    pub fn resolved_packages(&self) -> Vec<String> {
        let mut pkgs: Vec<String> = vec![
            "base".into(),
            "udev".into(),
            "kmod".into(),
            "mkinitcpio".into(),
            "busybox".into(),
            "inetutils".into(),
            "iproute2".into(),
            "iputils".into(),
            "sudo".into(),
            "nano".into(),
            "less".into(),
            "which".into(),
            "openssh".into(),
            "fastfetch".into(),
            "rustman".into(),
            "sinit".into(),
            "oxide-base".into(),
        ];

        for k in &self.kernels {
            pkgs.push(k.clone());
        }
        if let Some(ucode) = crate::hardware::CpuVendor::detect().microcode_pkg() {
            pkgs.push(ucode.into());
        }
        for p in self.disk.filesystem.mkfs_packages() {
            pkgs.push((*p).into());
        }
        if self.disk.encryption_password.is_some() {
            pkgs.push("cryptsetup".into());
        }
        if has_uefi() {
            pkgs.push("dosfstools".into());
            pkgs.push("efibootmgr".into());
        }
        match self.bootloader.bootloader {
            Bootloader::Grub => pkgs.push("grub".into()),
            Bootloader::Limine => pkgs.push("limine".into()),
            Bootloader::Efistub | Bootloader::None => {}
        }
        match self.network {
            NetworkMode::Dhcpcd => pkgs.push("dhcpcd".into()),
            NetworkMode::NetworkManager => pkgs.push("networkmanager".into()),
            NetworkMode::CopyIso => pkgs.push("dhcpcd".into()),
            NetworkMode::None => {}
        }
        if self.ntp {
            pkgs.push("chrony".into());
        }
        for p in self.profile.packages() {
            pkgs.push(p.into());
        }
        pkgs.extend(self.apps.packages());
        pkgs.extend(self.additional_packages.iter().cloned());

        let mut dedup = Vec::new();
        for p in pkgs {
            if !p.is_empty() && !dedup.contains(&p) {
                dedup.push(p);
            }
        }
        dedup
    }

    pub fn to_json(&self, include_secrets: bool) -> String {
        let esc = |s: &str| {
            s.replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
        };
        let str_arr = |items: &[String]| -> String {
            let inner: Vec<String> = items.iter().map(|s| format!("\"{}\"", esc(s))).collect();
            format!("[{}]", inner.join(", "))
        };
        let kernels = str_arr(&self.kernels);
        let extras = str_arr(&self.additional_packages);
        let fonts = str_arr(&self.apps.fonts);
        let desktops: Vec<String> = self.profile.desktops.iter().map(|d| d.name().to_string()).collect();
        let desktops_json = str_arr(&desktops);
        let servers: Vec<String> = self.profile.servers.iter().map(|s| s.as_str().to_string()).collect();
        let servers_json = str_arr(&servers);
        let users_json: Vec<String> = self
            .auth
            .users
            .iter()
            .map(|u| {
                let pw = if include_secrets { esc(&u.password) } else { String::new() };
                format!(
                    "{{\"username\": \"{}\", \"password\": \"{}\", \"sudo\": {}}}",
                    esc(&u.username),
                    pw,
                    u.sudo
                )
            })
            .collect();
        let disk_str = self
            .disk
            .disk
            .as_deref()
            .map(|d| format!("\"{}\"", esc(d)))
            .unwrap_or_else(|| "null".to_string());
        let root_pw = if include_secrets {
            esc(&self.auth.root_password)
        } else {
            String::new()
        };

        format!(
            "{{\n\
             \x20 \"distro\": \"Oxide Linux\",\n\
             \x20 \"version\": \"0.1.0\",\n\
             \x20 \"hostname\": \"{hostname}\",\n\
             \x20 \"timezone\": \"{tz}\",\n\
             \x20 \"ntp\": {ntp},\n\
             \x20 \"kernels\": {kernels},\n\
             \x20 \"parallel_downloads\": {pd},\n\
             \x20 \"network\": \"{net}\",\n\
             \x20 \"locale\": {{\"kb_layout\": \"{kb}\", \"sys_lang\": \"{lang}\", \"sys_enc\": \"{enc}\"}},\n\
             \x20 \"mirrors\": {{\"oxide\": {mo}, \"artix\": {ma}, \"arch_extra\": {me}, \"lib32\": {ml}, \"multilib\": {mm}}},\n\
             \x20 \"disk\": {{\"mode\": \"{dmode}\", \"device\": {disk_str}, \"filesystem\": \"{fs}\", \"btrfs_subvolumes\": {subv}, \"btrfs_compression\": {comp}}},\n\
             \x20 \"swap\": {{\"mode\": \"{smode}\", \"size_mb\": {ssize}}},\n\
             \x20 \"bootloader\": {{\"type\": \"{bl}\", \"removable\": {rem}}},\n\
             \x20 \"profile\": {{\"kind\": \"{pk}\", \"desktops\": {desktops_json}, \"servers\": {servers_json}, \"gfx_driver\": \"{gfx}\", \"greeter\": \"{gr}\", \"seat_access\": \"{seat}\"}},\n\
             \x20 \"applications\": {{\"audio\": \"{aud}\", \"bluetooth\": {bt}, \"cups\": {cups}, \"firewall_ufw\": {ufw}, \"fonts\": {fonts}}},\n\
             \x20 \"auth\": {{\"root_password\": \"{root_pw}\", \"users\": [{users}]}},\n\
             \x20 \"additional_packages\": {extras}\n\
             }}\n",
            hostname = esc(&self.hostname),
            tz = esc(&self.timezone),
            ntp = self.ntp,
            pd = self.parallel_downloads,
            net = self.network.id(),
            kb = esc(&self.locale.kb_layout),
            lang = esc(&self.locale.sys_lang),
            enc = esc(&self.locale.sys_enc),
            mo = self.mirrors.enable_oxide,
            ma = self.mirrors.enable_artix,
            me = self.mirrors.enable_arch_extra,
            ml = self.mirrors.enable_lib32,
            mm = self.mirrors.enable_multilib,
            dmode = if self.disk.mode == DiskLayoutMode::PreMounted { "pre_mounted" } else { "best_effort" },
            fs = self.disk.filesystem.as_str(),
            subv = self.disk.btrfs_subvolumes,
            comp = self.disk.btrfs_compression,
            smode = self.swap.mode.id(),
            ssize = self.swap.size_mb,
            bl = self.bootloader.bootloader.as_str(),
            rem = self.bootloader.removable,
            pk = self.profile.kind.as_str(),
            gfx = self.profile.gfx_driver.id(),
            gr = self.profile.greeter.as_str(),
            seat = self.profile.seat_access.id(),
            aud = self.apps.audio.as_str(),
            bt = self.apps.bluetooth,
            cups = self.apps.cups,
            ufw = self.apps.firewall_ufw,
            users = users_json.join(", "),
        )
    }

    /// Loads settings from a JSON configuration file produced by `to_json`.
    pub fn apply_json(&mut self, json: &str) -> Result<(), String> {
        let flat = parse_flat_json(json)?;
        if let Some(v) = flat.get("hostname") {
            self.hostname = v.clone();
        }
        if let Some(v) = flat.get("timezone") {
            self.timezone = v.clone();
        }
        if let Some(v) = flat.get("ntp") {
            self.ntp = v == "true";
        }
        if let Some(v) = flat.get("parallel_downloads").and_then(|s| s.parse().ok()) {
            self.parallel_downloads = v;
        }
        if let Some(v) = flat.get("network") {
            self.network = match v.as_str() {
                "NetworkManager" => NetworkMode::NetworkManager,
                "copy_iso" => NetworkMode::CopyIso,
                "none" => NetworkMode::None,
                _ => NetworkMode::Dhcpcd,
            };
        }
        if let Some(v) = flat.get("locale.kb_layout") {
            self.locale.kb_layout = v.clone();
        }
        if let Some(v) = flat.get("locale.sys_lang") {
            self.locale.sys_lang = v.clone();
        }
        if let Some(v) = flat.get("mirrors.arch_extra") {
            self.mirrors.enable_arch_extra = v == "true";
        }
        if let Some(v) = flat.get("mirrors.lib32") {
            self.mirrors.enable_lib32 = v == "true";
        }
        if let Some(v) = flat.get("mirrors.multilib") {
            self.mirrors.enable_multilib = v == "true";
        }
        if let Some(v) = flat.get("disk.mode") {
            self.disk.mode = if v == "pre_mounted" {
                DiskLayoutMode::PreMounted
            } else {
                DiskLayoutMode::BestEffort
            };
        }
        if let Some(v) = flat.get("disk.device") {
            if v != "null" && !v.is_empty() {
                self.disk.disk = Some(v.clone());
            }
        }
        if let Some(v) = flat.get("disk.filesystem").and_then(|s| FilesystemType::parse(s)) {
            self.disk.filesystem = v;
        }
        if let Some(v) = flat.get("disk.btrfs_subvolumes") {
            self.disk.btrfs_subvolumes = v == "true";
        }
        if let Some(v) = flat.get("disk.btrfs_compression") {
            self.disk.btrfs_compression = v == "true";
        }
        if let Some(v) = flat.get("swap.mode") {
            self.swap.mode = match v.as_str() {
                "swapfile" => SwapMode::Swapfile,
                "disabled" => SwapMode::Disabled,
                _ => SwapMode::Zram,
            };
        }
        if let Some(v) = flat.get("swap.size_mb").and_then(|s| s.parse().ok()) {
            self.swap.size_mb = v;
        }
        if let Some(v) = flat.get("bootloader.type").and_then(|s| Bootloader::parse(s)) {
            self.bootloader.bootloader = v;
        }
        if let Some(v) = flat.get("bootloader.removable") {
            self.bootloader.removable = v == "true";
        }
        if let Some(v) = flat.get("profile.kind") {
            self.profile.kind = match v.as_str() {
                "Desktop" => ProfileKind::Desktop,
                "Xorg" => ProfileKind::Xorg,
                "Server" => ProfileKind::Server,
                _ => ProfileKind::Minimal,
            };
        }
        if let Some(v) = flat.get("profile.gfx_driver").and_then(|s| GfxDriver::from_id(s)) {
            self.profile.gfx_driver = v;
        }
        if let Some(v) = flat.get("profile.greeter").and_then(|s| GreeterType::parse(s)) {
            self.profile.greeter = v;
        }
        if let Some(v) = flat.get("profile.seat_access") {
            self.profile.seat_access = if v == "seatd" {
                SeatAccess::Seatd
            } else {
                SeatAccess::Elogind
            };
        }
        if let Some(v) = flat.get("applications.audio") {
            self.apps.audio = match v.as_str() {
                "pipewire" => AudioServer::Pipewire,
                "pulseaudio" => AudioServer::Pulseaudio,
                _ => AudioServer::None,
            };
        }
        if let Some(v) = flat.get("applications.bluetooth") {
            self.apps.bluetooth = v == "true";
        }
        if let Some(v) = flat.get("applications.cups") {
            self.apps.cups = v == "true";
        }
        if let Some(v) = flat.get("applications.firewall_ufw") {
            self.apps.firewall_ufw = v == "true";
        }
        if let Some(v) = flat.get("auth.root_password") {
            if !v.is_empty() {
                self.auth.root_password = v.clone();
            }
        }
        if let Some(v) = flat.get("kernels") {
            let ks: Vec<String> = split_json_array(v);
            if !ks.is_empty() {
                self.kernels = ks;
            }
        }
        if let Some(v) = flat.get("additional_packages") {
            self.additional_packages = split_json_array(v);
        }
        if let Some(v) = flat.get("profile.desktops") {
            self.profile.desktops = split_json_array(v)
                .into_iter()
                .filter_map(|n| DesktopEnv::from_name(&n))
                .collect();
        }
        Ok(())
    }
}

fn split_json_array(raw: &str) -> Vec<String> {
    raw.split('\x1f')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Minimal dependency-free JSON parser flattening `a.b` keys and `\x1f`-joined string arrays.
fn parse_flat_json(input: &str) -> Result<BTreeMap<String, String>, String> {
    let bytes = input.as_bytes();
    let mut idx = 0usize;
    let mut map = BTreeMap::new();
    skip_ws(bytes, &mut idx);
    expect_byte(bytes, &mut idx, b'{')?;
    parse_obj(bytes, &mut idx, "", &mut map)?;
    Ok(map)
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && b[*i].is_ascii_whitespace() {
        *i += 1;
    }
}

fn expect_byte(b: &[u8], i: &mut usize, ch: u8) -> Result<(), String> {
    skip_ws(b, i);
    if *i >= b.len() || b[*i] != ch {
        return Err(format!("expected '{}' at offset {}", ch as char, *i));
    }
    *i += 1;
    Ok(())
}

fn parse_str(b: &[u8], i: &mut usize) -> Result<String, String> {
    expect_byte(b, i, b'"')?;
    let mut out = String::new();
    while *i < b.len() {
        let c = b[*i];
        *i += 1;
        if c == b'"' {
            return Ok(out);
        }
        if c == b'\\' {
            if *i >= b.len() {
                return Err("unterminated escape".into());
            }
            let esc = b[*i];
            *i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                other => out.push(other as char),
            }
        } else {
            out.push(c as char);
        }
    }
    Err("unterminated string".into())
}

fn parse_obj(
    b: &[u8],
    i: &mut usize,
    prefix: &str,
    out: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    skip_ws(b, i);
    if *i < b.len() && b[*i] == b'}' {
        *i += 1;
        return Ok(());
    }
    loop {
        let key = parse_str(b, i)?;
        expect_byte(b, i, b':')?;
        skip_ws(b, i);
        let full_key = if prefix.is_empty() {
            key
        } else {
            format!("{prefix}.{key}")
        };
        if *i >= b.len() {
            return Err("unexpected EOF in JSON".into());
        }
        match b[*i] {
            b'{' => {
                *i += 1;
                parse_obj(b, i, &full_key, out)?;
            }
            b'[' => {
                let items = parse_array_raw(b, i)?;
                out.insert(full_key, items.join("\x1f"));
            }
            b'"' => {
                let s = parse_str(b, i)?;
                out.insert(full_key, s);
            }
            _ => {
                let start = *i;
                while *i < b.len() && !matches!(b[*i], b',' | b'}' | b']') {
                    *i += 1;
                }
                let lit = String::from_utf8_lossy(&b[start..*i]).trim().to_string();
                out.insert(full_key, lit);
            }
        }
        skip_ws(b, i);
        if *i < b.len() && b[*i] == b',' {
            *i += 1;
        } else {
            break;
        }
    }
    expect_byte(b, i, b'}')
}

fn parse_array_raw(b: &[u8], i: &mut usize) -> Result<Vec<String>, String> {
    expect_byte(b, i, b'[')?;
    let mut items = Vec::new();
    skip_ws(b, i);
    if *i < b.len() && b[*i] == b']' {
        *i += 1;
        return Ok(items);
    }
    loop {
        skip_ws(b, i);
        if *i >= b.len() {
            return Err("unexpected EOF in array".into());
        }
        match b[*i] {
            b'"' => items.push(parse_str(b, i)?),
            b'{' => {
                *i += 1;
                let mut sub = BTreeMap::new();
                parse_obj(b, i, "", &mut sub)?;
                items.push(format!("{sub:?}"));
            }
            _ => {
                let start = *i;
                while *i < b.len() && !matches!(b[*i], b',' | b']') {
                    *i += 1;
                }
                items.push(String::from_utf8_lossy(&b[start..*i]).trim().to_string());
            }
        }
        skip_ws(b, i);
        if *i < b.len() && b[*i] == b',' {
            *i += 1;
        } else {
            break;
        }
    }
    expect_byte(b, i, b']')?;
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_roundtrip_preserves_settings() {
        let mut cfg = OxideConfig::new(false);
        cfg.hostname = "oxide-test".into();
        cfg.timezone = "Europe/Kyiv".into();
        cfg.disk.disk = Some("/dev/vda".into());
        cfg.disk.filesystem = FilesystemType::Btrfs;
        cfg.profile.kind = ProfileKind::Desktop;
        cfg.profile.desktops = vec![DesktopEnv::Sway, DesktopEnv::Hyprland];
        cfg.apps.audio = AudioServer::Pipewire;
        cfg.apps.bluetooth = true;

        let json = cfg.to_json(false);
        let mut loaded = OxideConfig::new(false);
        loaded.apply_json(&json).unwrap();
        assert_eq!(loaded.hostname, "oxide-test");
        assert_eq!(loaded.timezone, "Europe/Kyiv");
        assert_eq!(loaded.disk.disk.as_deref(), Some("/dev/vda"));
        assert_eq!(loaded.disk.filesystem, FilesystemType::Btrfs);
        assert_eq!(loaded.profile.kind, ProfileKind::Desktop);
        assert_eq!(loaded.profile.desktops, vec![DesktopEnv::Sway, DesktopEnv::Hyprland]);
        assert_eq!(loaded.apps.audio, AudioServer::Pipewire);
        assert!(loaded.apps.bluetooth);
    }
}
