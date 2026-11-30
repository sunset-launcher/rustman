//! Low-level utilities: glob/fnmatch with negation, hashing, base64, shell wordsplit, paths, dates.

use std::ffi::CString;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

use md5::{Digest as _, Md5};
use sha2::Sha256;

/// Wrapper around POSIX Extended Regular Expressions (`libc::regcomp`/`regexec`).
pub struct PosixRegex {
    inner: libc::regex_t,
}

impl PosixRegex {
    pub fn compile(pattern: &str) -> Result<Self, String> {
        let cpat = CString::new(pattern)
            .map_err(|_| format!("invalid regular expression '{pattern}'"))?;
        let mut inner: libc::regex_t = unsafe { std::mem::zeroed() };
        let flags = libc::REG_EXTENDED | libc::REG_ICASE | libc::REG_NOSUB | libc::REG_NEWLINE;
        let rc = unsafe { libc::regcomp(&mut inner, cpat.as_ptr(), flags) };
        if rc != 0 {
            return Err(format!("invalid regular expression '{pattern}'"));
        }
        Ok(Self { inner })
    }

    pub fn is_match(&self, text: &str) -> bool {
        let Ok(ctext) = CString::new(text) else {
            return false;
        };
        unsafe { libc::regexec(&self.inner, ctext.as_ptr(), 0, std::ptr::null_mut(), 0) == 0 }
    }
}

impl Drop for PosixRegex {
    fn drop(&mut self) {
        unsafe {
            libc::regfree(&mut self.inner);
        }
    }
}

/// Glob matcher supporting `*`, `?`, and `[...]` character classes.
pub fn glob_match(pat: &str, text: &str) -> bool {
    let (p, t) = (pat.as_bytes(), text.as_bytes());
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star, mut star_t) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == b'?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == b'[' {
            if let Some((matched, next_pi)) = match_char_class(&p[pi..], t[ti]) {
                if matched {
                    pi += next_pi;
                    ti += 1;
                    continue;
                }
            }
            if let Some(s) = star {
                pi = s + 1;
                star_t += 1;
                ti = star_t;
            } else {
                return false;
            }
        } else if pi < p.len() && p[pi] == b'*' {
            star = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(s) = star {
            pi = s + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == b'*' {
        pi += 1;
    }
    pi == p.len()
}

fn match_char_class(pat: &[u8], ch: u8) -> Option<(bool, usize)> {
    let mut i = 1usize;
    if i >= pat.len() {
        return None;
    }
    let negate = pat[i] == b'!' || pat[i] == b'^';
    if negate {
        i += 1;
    }
    let mut matched = false;
    while i < pat.len() {
        if pat[i] == b']' && i > 1 + usize::from(negate) {
            return Some((matched ^ negate, i + 1));
        }
        if i + 2 < pat.len() && pat[i + 1] == b'-' && pat[i + 2] != b']' {
            if ch >= pat[i] && ch <= pat[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if pat[i] == ch {
                matched = true;
            }
            i += 1;
        }
    }
    None
}

/// `_alpm_fnmatch_patterns`: later `!pattern` rules invert earlier matches (exact pacman hook/NoExtract semantics).
pub fn fnmatch_patterns(patterns: &[String], text: &str) -> bool {
    let clean = text.trim_start_matches('/');
    let mut matched = false;
    for raw in patterns {
        let (neg, pat) = match raw.strip_prefix('!') {
            Some(p) => (true, p.trim_start_matches('/')),
            None => (false, raw.trim_start_matches('/')),
        };
        if neg {
            if matched && glob_match(pat, clean) {
                matched = false;
            }
        } else if !matched && glob_match(pat, clean) {
            matched = true;
        }
    }
    matched
}

pub fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0xf) as usize] as char);
    }
    out
}

pub fn md5_bytes(data: &[u8]) -> String {
    let mut h = Md5::new();
    h.update(data);
    hex_lower(&h.finalize())
}

pub fn sha256_bytes(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    hex_lower(&h.finalize())
}

pub fn md5_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Md5::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex_lower(&h.finalize()))
}

pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut f = File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex_lower(&h.finalize()))
}

pub fn base64_encode(input: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TBL[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TBL[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TBL[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TBL[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if clean.len() % 4 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        match c {
            b'A'..=b'Z' => Some((c - b'A') as u32),
            b'a'..=b'z' => Some((c - b'a' + 26) as u32),
            b'0'..=b'9' => Some((c - b'0' + 52) as u32),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.chunks(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        let pad_c = chunk[2] == b'=';
        let pad_d = chunk[3] == b'=';
        if pad_c && !pad_d {
            return None;
        }
        let c = if pad_c { 0 } else { val(chunk[2])? };
        let d = if pad_d { 0 } else { val(chunk[3])? };
        let triple = (a << 18) | (b << 12) | (c << 6) | d;
        out.push(((triple >> 16) & 0xff) as u8);
        if !pad_c {
            out.push(((triple >> 8) & 0xff) as u8);
        }
        if !pad_d {
            out.push((triple & 0xff) as u8);
        }
    }
    Some(out)
}

/// Shell-like quote-aware word splitter matching `libalpm`'s `wordsplit`.
pub fn wordsplit(input: &str) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = input.chars();

    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some('\'') => cur.push(c),
            Some('"') if c == '\\' => {
                let next = chars.next()?;
                cur.push(next);
            }
            Some(_) => cur.push(c),
            None => match c {
                '\'' | '"' => {
                    quote = Some(c);
                    in_word = true;
                }
                '\\' => {
                    let next = chars.next()?;
                    cur.push(next);
                    in_word = true;
                }
                c if c.is_ascii_whitespace() => {
                    if in_word {
                        out.push(std::mem::take(&mut cur));
                        in_word = false;
                    }
                }
                _ => {
                    cur.push(c);
                    in_word = true;
                }
            },
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_word {
        out.push(cur);
    }
    Some(out)
}

pub fn normalize_archive_path(p: &Path) -> String {
    let s = p.to_string_lossy();
    let s = s.strip_prefix("./").unwrap_or(&s);
    let s = s.strip_prefix('/').unwrap_or(s);
    if s == "." {
        String::new()
    } else {
        s.to_string()
    }
}

pub fn safe_root_join(root: &Path, rel: &str) -> io::Result<PathBuf> {
    let clean = rel.trim_start_matches('/');
    let p = Path::new(clean);
    for c in p.components() {
        match c {
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("unsafe relative path: {rel}"),
                ));
            }
            Component::Normal(_) | Component::CurDir => {}
        }
    }
    Ok(root.join(clean))
}

pub fn format_iso8601_local(epoch_secs: i64) -> String {
    let t = epoch_secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        if libc::localtime_r(&t, &mut tm).is_null() {
            return epoch_secs.to_string();
        }
    }
    let mut buf = [0u8; 64];
    let fmt = c"%Y-%m-%dT%H:%M:%S%z";
    let len = unsafe {
        libc::strftime(
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            fmt.as_ptr(),
            &tm,
        )
    };
    if len == 0 {
        epoch_secs.to_string()
    } else {
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
}

pub fn format_date_human(epoch_secs: i64) -> String {
    if epoch_secs <= 0 {
        return "None".to_string();
    }
    let t = epoch_secs as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        if libc::localtime_r(&t, &mut tm).is_null() {
            return epoch_secs.to_string();
        }
    }
    let mut buf = [0u8; 64];
    let fmt = c"%a %d %b %Y %I:%M:%S %p %Z";
    let len = unsafe {
        libc::strftime(
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            fmt.as_ptr(),
            &tm,
        )
    };
    if len == 0 {
        epoch_secs.to_string()
    } else {
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnmatch_and_base64_and_wordsplit() {
        let pats = vec!["usr/share/*".into(), "!usr/share/keep/*".into()];
        assert!(fnmatch_patterns(&pats, "usr/share/doc/a"));
        assert!(!fnmatch_patterns(&pats, "usr/share/keep/a"));

        let depmod = vec!["usr/lib/modules/*/".into(), "!usr/lib/modules/*/?*".into()];
        assert!(fnmatch_patterns(&depmod, "usr/lib/modules/6.18.65-1-lts/"));
        assert!(!fnmatch_patterns(
            &depmod,
            "usr/lib/modules/6.18.65-1-lts/modules.order"
        ));
        assert!(!fnmatch_patterns(
            &depmod,
            "usr/lib/modules/6.18.65-1-lts/kernel/"
        ));

        let b = base64_encode(b"alpm-rs");
        assert_eq!(base64_decode(&b).as_deref(), Some(&b"alpm-rs"[..]));

        assert_eq!(
            wordsplit("curl -L -o \"%o\" \"%u\"").unwrap(),
            vec!["curl", "-L", "-o", "%o", "%u"]
        );
        assert!(wordsplit("unclosed 'quote").is_none());
    }
}
