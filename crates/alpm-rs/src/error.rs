//! Error codes and types matching `libalpm`'s `alpm_errno_t`.

use std::fmt;
use std::io;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Errno {
    Ok,
    Memory,
    System,
    BadPerms,
    NotAFile,
    NotADir,
    WrongArgs,
    DiskSpace,
    HandleNull,
    HandleNotNull,
    HandleLock,
    DbOpen,
    DbCreate,
    DbNull,
    DbNotNull,
    DbNotFound,
    DbInvalid,
    DbInvalidSig,
    DbVersion,
    DbWrite,
    DbRemove,
    ServerBadUrl,
    ServerNone,
    TransNull,
    TransNotNull,
    TransDupTarget,
    TransDupFilename,
    TransNotInitialized,
    TransNotPrepared,
    TransAbort,
    TransType,
    TransNotLocked,
    TransHookFailed,
    PkgNotFound,
    PkgIgnored,
    PkgInvalid,
    PkgInvalidChecksum,
    PkgInvalidSig,
    PkgMissingSig,
    PkgOpen,
    PkgCantRemove,
    PkgInvalidName,
    PkgInvalidArch,
    SigMissing,
    SigInvalid,
    UnsatisfiedDeps,
    ConflictingDeps,
    FileConflicts,
    Retrieve,
    Libarchive,
    Libcurl,
    ExternalDownload,
    Gpgme,
    MissingCapabilitySignatures,
}

impl Errno {
    pub fn as_str(self) -> &'static str {
        match self {
            Errno::Ok => "no error",
            Errno::Memory => "out of memory",
            Errno::System => "unexpected system error",
            Errno::BadPerms => "permission denied",
            Errno::NotAFile => "could not find or read file",
            Errno::NotADir => "could not find or read directory",
            Errno::WrongArgs => "wrong or NULL argument passed",
            Errno::DiskSpace => "not enough free disk space",
            Errno::HandleNull => "library not initialized",
            Errno::HandleNotNull => "library already initialized",
            Errno::HandleLock => "unable to lock database",
            Errno::DbOpen => "could not open database",
            Errno::DbCreate => "could not create database",
            Errno::DbNull => "database not initialized",
            Errno::DbNotNull => "database already registered",
            Errno::DbNotFound => "could not find database",
            Errno::DbInvalid => "invalid or corrupted database",
            Errno::DbInvalidSig => "invalid or corrupted database (PGP signature)",
            Errno::DbVersion => "database version mismatch",
            Errno::DbWrite => "could not write to database",
            Errno::DbRemove => "could not remove database entry",
            Errno::ServerBadUrl => "invalid url for server",
            Errno::ServerNone => "no servers configured for repository",
            Errno::TransNull => "transaction not initialized",
            Errno::TransNotNull => "transaction already initialized",
            Errno::TransDupTarget => "duplicate target",
            Errno::TransDupFilename => "duplicate filename",
            Errno::TransNotInitialized => "transaction not initialized",
            Errno::TransNotPrepared => "transaction not prepared",
            Errno::TransAbort => "transaction aborted",
            Errno::TransType => "operation not compatible with the transaction type",
            Errno::TransNotLocked => "database is not locked",
            Errno::TransHookFailed => "pre-transaction hook failed",
            Errno::PkgNotFound => "could not find or read package",
            Errno::PkgIgnored => "package ignored",
            Errno::PkgInvalid => "invalid or corrupted package",
            Errno::PkgInvalidChecksum => "invalid or corrupted package (checksum)",
            Errno::PkgInvalidSig => "invalid or corrupted package (PGP signature)",
            Errno::PkgMissingSig => "package missing required signature",
            Errno::PkgOpen => "cannot open package file",
            Errno::PkgCantRemove => "cannot remove all files for package",
            Errno::PkgInvalidName => "package filename is not valid",
            Errno::PkgInvalidArch => "package architecture is not valid",
            Errno::SigMissing => "missing PGP signature",
            Errno::SigInvalid => "invalid PGP signature",
            Errno::UnsatisfiedDeps => "could not satisfy dependencies",
            Errno::ConflictingDeps => "conflicting dependencies",
            Errno::FileConflicts => "conflicting files",
            Errno::Retrieve => "failed to retrieve some files",
            Errno::Libarchive => "error reading archive",
            Errno::Libcurl => "error during download",
            Errno::ExternalDownload => "external download command failed",
            Errno::Gpgme => "PGP verification error",
            Errno::MissingCapabilitySignatures => "signature checking is not available",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AlpmError {
    pub errno: Errno,
    pub detail: Option<String>,
}

impl AlpmError {
    pub fn new(errno: Errno) -> Self {
        Self {
            errno,
            detail: None,
        }
    }

    pub fn with_detail(errno: Errno, detail: impl Into<String>) -> Self {
        Self {
            errno,
            detail: Some(detail.into()),
        }
    }
}

impl fmt::Display for AlpmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.detail {
            Some(d) => write!(f, "{}: {d}", self.errno.as_str()),
            None => f.write_str(self.errno.as_str()),
        }
    }
}

impl std::error::Error for AlpmError {}

impl From<io::Error> for AlpmError {
    fn from(err: io::Error) -> Self {
        let errno = match err.kind() {
            io::ErrorKind::PermissionDenied => Errno::BadPerms,
            io::ErrorKind::NotFound => Errno::NotAFile,
            _ => Errno::System,
        };
        AlpmError::with_detail(errno, err.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AlpmError>;
