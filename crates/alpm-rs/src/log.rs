//! Transaction and event logging (`lib/libalpm/log.c`).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::util::format_iso8601_local;

pub fn log_action(log_file: &Path, usesyslog: bool, caller: &str, msg: &str) {
    if let Some(parent) = log_file.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let ts = format_iso8601_local(secs);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(log_file) {
        let _ = writeln!(f, "[{ts}] [{caller}] {msg}");
    }
    if usesyslog {
        if let Ok(cmsg) = std::ffi::CString::new(format!("[{caller}] {msg}")) {
            unsafe {
                libc::syslog(libc::LOG_INFO, c"%s".as_ptr(), cmsg.as_ptr());
            }
        }
    }
}
