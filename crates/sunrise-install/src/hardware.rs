//! Hardware probing and system command helpers (ported from `archinstall/lib/hardware.py`).

use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CpuVendor {
    Amd,
    Intel,
    Unknown,
}

impl CpuVendor {
    pub fn detect() -> Self {
        let Ok(cpuinfo) = fs::read_to_string("/proc/cpuinfo") else {
            return Self::Unknown;
        };
        if cpuinfo.contains("AuthenticAMD") {
            Self::Amd
        } else if cpuinfo.contains("GenuineIntel") {
            Self::Intel
        } else {
            Self::Unknown
        }
    }

    pub fn microcode_pkg(&self) -> Option<&'static str> {
        match self {
            Self::Amd => Some("amd-ucode"),
            Self::Intel => Some("intel-ucode"),
            Self::Unknown => None,
        }
    }

    pub fn microcode_img(&self) -> Option<&'static str> {
        match self {
            Self::Amd => Some("amd-ucode.img"),
            Self::Intel => Some("intel-ucode.img"),
            Self::Unknown => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GfxDriver {
    AllOpenSource,
    AmdOpenSource,
    IntelOpenSource,
    NvidiaOpenKernel,
    NvidiaNouveau,
    VmOpenSource,
}

impl GfxDriver {
    pub const ALL: &'static [GfxDriver] = &[
        GfxDriver::AllOpenSource,
        GfxDriver::AmdOpenSource,
        GfxDriver::IntelOpenSource,
        GfxDriver::NvidiaOpenKernel,
        GfxDriver::NvidiaNouveau,
        GfxDriver::VmOpenSource,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::AllOpenSource => "All open-source (AMD + Intel + Nouveau + Mesa)",
            Self::AmdOpenSource => "AMD / ATI (open-source)",
            Self::IntelOpenSource => "Intel (open-source)",
            Self::NvidiaOpenKernel => "Nvidia (nvidia-open-dkms)",
            Self::NvidiaNouveau => "Nvidia (open-source nouveau)",
            Self::VmOpenSource => "VM / QEMU / VirtualBox (mesa open-source)",
        }
    }

    pub fn id(&self) -> &'static str {
        match self {
            Self::AllOpenSource => "all_open_source",
            Self::AmdOpenSource => "amd",
            Self::IntelOpenSource => "intel",
            Self::NvidiaOpenKernel => "nvidia_open",
            Self::NvidiaNouveau => "nouveau",
            Self::VmOpenSource => "vm",
        }
    }

    pub fn from_id(s: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|d| d.id() == s || d.label() == s)
    }

    pub fn packages(&self) -> Vec<&'static str> {
        match self {
            Self::AllOpenSource => vec![
                "mesa",
                "xf86-video-amdgpu",
                "xf86-video-ati",
                "xf86-video-nouveau",
                "libva-intel-driver",
                "intel-media-driver",
                "vulkan-radeon",
                "vulkan-intel",
                "vulkan-nouveau",
            ],
            Self::AmdOpenSource => vec![
                "mesa",
                "xf86-video-amdgpu",
                "xf86-video-ati",
                "vulkan-radeon",
            ],
            Self::IntelOpenSource => vec![
                "mesa",
                "libva-intel-driver",
                "intel-media-driver",
                "vulkan-intel",
            ],
            Self::NvidiaOpenKernel => vec!["dkms", "nvidia-open-dkms", "libva-nvidia-driver"],
            Self::NvidiaNouveau => vec!["mesa", "xf86-video-nouveau", "vulkan-nouveau"],
            Self::VmOpenSource => vec!["mesa"],
        }
    }
}

#[derive(Clone, Debug)]
pub struct DiskInfo {
    pub path: String,
    pub size: String,
    pub model: String,
    pub transport: String,
}

pub fn has_uefi() -> bool {
    Path::new("/sys/firmware/efi").is_dir()
}

pub fn mem_total_mib() -> u64 {
    let Ok(meminfo) = fs::read_to_string("/proc/meminfo") else {
        return 0;
    };
    for line in meminfo.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            if let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) {
                return kb / 1024;
            }
        }
    }
    0
}

pub fn detect_default_gfx() -> GfxDriver {
    let mut vendors = BTreeSet::new();
    if let Ok(entries) = fs::read_dir("/sys/class/drm") {
        for ent in entries.flatten() {
            let vendor_path = ent.path().join("device/vendor");
            if let Ok(v) = fs::read_to_string(vendor_path) {
                vendors.insert(v.trim().to_ascii_lowercase());
            }
        }
    }
    if vendors.contains("0x1002") && vendors.len() == 1 {
        GfxDriver::AmdOpenSource
    } else if vendors.contains("0x8086") && vendors.len() == 1 {
        GfxDriver::IntelOpenSource
    } else if vendors.contains("0x1234") || vendors.contains("0x1af4") || vendors.contains("0x80ee") {
        GfxDriver::VmOpenSource
    } else {
        GfxDriver::AllOpenSource
    }
}

pub fn list_disks() -> Vec<DiskInfo> {
    let Ok(out) = Command::new("lsblk")
        .args(["-dnPp", "-o", "NAME,SIZE,MODEL,TRAN,TYPE"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| {
            let ty = extract_kv(line, "TYPE")?;
            if ty != "disk" {
                return None;
            }
            let raw_name = extract_kv(line, "NAME")?;
            let path = if raw_name.starts_with('/') {
                raw_name
            } else {
                format!("/dev/{raw_name}")
            };
            let size = extract_kv(line, "SIZE").unwrap_or_default();
            if path.starts_with("/dev/zram")
                || path.starts_with("/dev/fd")
                || path.starts_with("/dev/sr")
                || path.starts_with("/dev/loop")
                || size == "0B"
            {
                return None;
            }
            Some(DiskInfo {
                path,
                size,
                model: extract_kv(line, "MODEL").unwrap_or_default(),
                transport: extract_kv(line, "TRAN").unwrap_or_default(),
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

pub fn is_root_uid() -> Result<bool, String> {
    let out = Command::new("id")
        .arg("-u")
        .output()
        .map_err(|e| format!("failed to execute id: {e}"))?;
    Ok(String::from_utf8_lossy(&out.stdout).trim() == "0")
}

pub fn partition_path(disk: &str, num: u8) -> String {
    let needs_p = disk.chars().last().is_some_and(|c| c.is_ascii_digit());
    if needs_p {
        format!("{disk}p{num}")
    } else {
        format!("{disk}{num}")
    }
}

pub fn blkid_uuid(dev: &str) -> Result<String, String> {
    let out = Command::new("blkid")
        .args(["-s", "UUID", "-o", "value", dev])
        .output()
        .map_err(|e| format!("blkid {dev} failed: {e}"))?;
    if !out.status.success() {
        return Err(format!("blkid {dev} exited with {}", out.status));
    }
    let uuid = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if uuid.is_empty() {
        return Err(format!("empty UUID for {dev}"));
    }
    Ok(uuid)
}

pub fn run_checked(cmd: &mut Command, desc: &str) -> Result<(), String> {
    let status = cmd
        .status()
        .map_err(|e| format!("{desc}: failed to spawn: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{desc}: exited with status {status}"))
    }
}

pub fn run_with_stdin(prog: &str, args: &[&str], input: &str, desc: &str) -> Result<(), String> {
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

pub fn shell_quote(s: &str) -> String {
    let escaped = s.replace('\'', "'\\''");
    format!("'{escaped}'")
}
