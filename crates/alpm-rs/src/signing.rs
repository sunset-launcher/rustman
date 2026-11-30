//! PGP signature verification and `SigLevel` policy (`lib/libalpm/signing.c`).

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::error::{AlpmError, Errno, Result};
use crate::util::base64_decode;

pub mod siglevel {
    pub const PACKAGE: u32 = 1 << 0;
    pub const PACKAGE_OPTIONAL: u32 = 1 << 1;
    pub const PACKAGE_MARGINAL_OK: u32 = 1 << 2;
    pub const PACKAGE_UNKNOWN_OK: u32 = 1 << 3;

    pub const DATABASE: u32 = 1 << 10;
    pub const DATABASE_OPTIONAL: u32 = 1 << 11;
    pub const DATABASE_MARGINAL_OK: u32 = 1 << 12;
    pub const DATABASE_UNKNOWN_OK: u32 = 1 << 13;

    pub const USE_DEFAULT: u32 = 1 << 31;

    pub const DEFAULT_OPTIONS: u32 =
        PACKAGE | PACKAGE_OPTIONAL | DATABASE | DATABASE_OPTIONAL;
}

pub fn merge_siglevel(base: u32, over: u32, mask: u32) -> u32 {
    if mask != 0 {
        (over & mask) | (base & !mask)
    } else {
        over
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SigValidity {
    Full,
    Marginal,
    Never,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SigStatus {
    Valid,
    KeyExpired,
    SigExpired,
    KeyUnknown,
    KeyDisabled,
    Invalid,
}

#[derive(Clone, Debug)]
pub struct SigResult {
    pub status: SigStatus,
    pub validity: SigValidity,
    pub key_fpr: String,
    pub uid: String,
}

pub fn decode_signature(base64_data: &str) -> Option<Vec<u8>> {
    base64_decode(base64_data)
}

pub fn gpg_available() -> bool {
    Command::new("gpg")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// Verify detached OpenPGP signature `sig_bytes` over `data_path` using `gpg --homedir <gpgdir>`.
pub fn verify_detached_sig(
    gpgdir: &Path,
    data_path: &Path,
    sig_bytes: &[u8],
) -> Result<SigResult> {
    if !gpg_available() {
        return Err(AlpmError::with_detail(
            Errno::MissingCapabilitySignatures,
            "gpg binary not found in PATH",
        ));
    }

    let tmp_sig = std::env::temp_dir().join(format!("alpm-rs-sig-{}.sig", std::process::id()));
    fs::write(&tmp_sig, sig_bytes)?;

    let out = Command::new("gpg")
        .arg("--homedir")
        .arg(gpgdir)
        .arg("--batch")
        .arg("--no-tty")
        .arg("--status-fd")
        .arg("1")
        .arg("--verify")
        .arg(&tmp_sig)
        .arg(data_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output();

    let _ = fs::remove_file(&tmp_sig);
    let out = out.map_err(|e| AlpmError::with_detail(Errno::Gpgme, e.to_string()))?;
    let stdout = String::from_utf8_lossy(&out.stdout);

    let mut status = SigStatus::Invalid;
    let mut validity = SigValidity::Unknown;
    let mut key_fpr = String::new();
    let mut uid = String::new();

    for line in stdout.lines() {
        let Some(rest) = line.strip_prefix("[GNUPG:] ") else {
            continue;
        };
        let parts: Vec<&str> = rest.split_whitespace().collect();
        match parts.first().copied() {
            Some("GOODSIG") => {
                status = SigStatus::Valid;
                if let Some(k) = parts.get(1) {
                    key_fpr = (*k).to_string();
                }
                if parts.len() > 2 {
                    uid = parts[2..].join(" ");
                }
            }
            Some("EXPKEYSIG") => {
                status = SigStatus::KeyExpired;
                if let Some(k) = parts.get(1) {
                    key_fpr = (*k).to_string();
                }
            }
            Some("EXPSIG") => {
                status = SigStatus::SigExpired;
            }
            Some("NO_PUBKEY") => {
                status = SigStatus::KeyUnknown;
                if let Some(k) = parts.get(1) {
                    key_fpr = (*k).to_string();
                }
            }
            Some("BADSIG") => {
                status = SigStatus::Invalid;
            }
            Some("VALIDSIG") => {
                if let Some(fpr) = parts.get(1) {
                    key_fpr = (*fpr).to_string();
                }
            }
            Some("TRUST_ULTIMATE") | Some("TRUST_FULLY") => {
                validity = SigValidity::Full;
            }
            Some("TRUST_MARGINAL") => {
                validity = SigValidity::Marginal;
            }
            Some("TRUST_NEVER") => {
                validity = SigValidity::Never;
            }
            _ => {}
        }
    }

    Ok(SigResult {
        status,
        validity,
        key_fpr,
        uid,
    })
}

/// Evaluate signature policy (`SigLevel`) for a package or database file.
pub fn check_siglevel_policy(
    gpgdir: &Path,
    data_path: &Path,
    sig_bytes: Option<&[u8]>,
    level: u32,
    is_db: bool,
) -> Result<()> {
    let check_flag = if is_db {
        siglevel::DATABASE
    } else {
        siglevel::PACKAGE
    };
    if level & check_flag == 0 {
        return Ok(());
    }
    let optional_flag = if is_db {
        siglevel::DATABASE_OPTIONAL
    } else {
        siglevel::PACKAGE_OPTIONAL
    };
    let marginal_flag = if is_db {
        siglevel::DATABASE_MARGINAL_OK
    } else {
        siglevel::PACKAGE_MARGINAL_OK
    };
    let unknown_flag = if is_db {
        siglevel::DATABASE_UNKNOWN_OK
    } else {
        siglevel::PACKAGE_UNKNOWN_OK
    };

    let Some(sig) = sig_bytes else {
        if level & optional_flag != 0 {
            return Ok(());
        }
        let err = if is_db {
            Errno::DbInvalidSig
        } else {
            Errno::PkgMissingSig
        };
        return Err(AlpmError::with_detail(
            err,
            format!("{}: missing PGP signature", data_path.display()),
        ));
    };

    if !gpg_available() {
        if level & optional_flag != 0 && level & unknown_flag != 0 {
            return Ok(());
        }
        return Err(AlpmError::with_detail(
            Errno::MissingCapabilitySignatures,
            "signature verification requested but `gpg` is unavailable",
        ));
    }

    let res = verify_detached_sig(gpgdir, data_path, sig)?;
    let valid_sig = match res.status {
        SigStatus::Valid => true,
        SigStatus::KeyUnknown if (level & unknown_flag != 0) => true,
        _ => false,
    };
    let valid_trust = match res.validity {
        SigValidity::Full => true,
        SigValidity::Marginal => level & marginal_flag != 0,
        SigValidity::Unknown => level & unknown_flag != 0,
        SigValidity::Never => false,
    };

    if valid_sig && valid_trust {
        Ok(())
    } else {
        let err = if is_db {
            Errno::DbInvalidSig
        } else {
            Errno::PkgInvalidSig
        };
        Err(AlpmError::with_detail(
            err,
            format!(
                "{}: signature from '{}' is invalid ({:?}, {:?})",
                data_path.display(),
                res.key_fpr,
                res.status,
                res.validity
            ),
        ))
    }
}

pub fn read_detached_sig_file(data_path: &Path) -> Option<Vec<u8>> {
    let mut sig_path = data_path.as_os_str().to_os_string();
    sig_path.push(".sig");
    fs::read(Path::new(&sig_path)).ok()
}

pub fn write_sig_helper(path: &Path, sig: &[u8]) -> std::io::Result<()> {
    let mut f = fs::File::create(path)?;
    f.write_all(sig)
}
