//! Parser for Arch Linux `.MTREE` v2 metadata files (gzip-compressed or plain).

use std::collections::BTreeMap;
use std::io::{self, Read};

use flate2::read::GzDecoder;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MtreeType {
    File,
    Dir,
    Link,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MtreeEntry {
    pub path: String,
    pub kind: MtreeType,
    pub mode: Option<u32>,
    pub uid: Option<u32>,
    pub gid: Option<u32>,
    pub size: Option<u64>,
    pub time: Option<i64>,
    pub link: Option<String>,
    pub md5: Option<String>,
    pub sha256: Option<String>,
}

fn unescape_mtree(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if i + 3 < bytes.len()
                && bytes[i + 1].is_ascii_digit()
                && bytes[i + 2].is_ascii_digit()
                && bytes[i + 3].is_ascii_digit()
            {
                let oct = std::str::from_utf8(&bytes[i + 1..i + 4]).unwrap_or("0");
                if let Ok(v) = u8::from_str_radix(oct, 8) {
                    out.push(v);
                    i += 4;
                    continue;
                }
            }
            out.push(bytes[i + 1]);
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn decode_mtree_bytes(raw: &[u8]) -> io::Result<String> {
    if raw.len() >= 2 && raw[0] == 0x1f && raw[1] == 0x8b {
        let mut gz = GzDecoder::new(raw);
        let mut text = String::new();
        gz.read_to_string(&mut text)?;
        Ok(text)
    } else {
        Ok(String::from_utf8_lossy(raw).into_owned())
    }
}

pub fn parse_mtree(raw: &[u8]) -> io::Result<Vec<MtreeEntry>> {
    let text = decode_mtree_bytes(raw)?;
    let mut defaults: BTreeMap<String, String> = BTreeMap::new();
    let mut entries = Vec::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut tokens = line.split_whitespace();
        let Some(first) = tokens.next() else {
            continue;
        };
        if first == "/set" {
            for tok in tokens {
                if let Some((k, v)) = tok.split_once('=') {
                    defaults.insert(k.to_string(), v.to_string());
                }
            }
            continue;
        }
        if first == "/unset" {
            for tok in tokens {
                defaults.remove(tok);
            }
            continue;
        }

        let path = unescape_mtree(first);
        let path = path.strip_prefix("./").unwrap_or(&path).to_string();
        if path == "." {
            continue;
        }

        let mut attrs = defaults.clone();
        for tok in tokens {
            if let Some((k, v)) = tok.split_once('=') {
                attrs.insert(k.to_string(), v.to_string());
            }
        }

        let kind = match attrs.get("type").map(String::as_str) {
            Some("dir") => MtreeType::Dir,
            Some("link") => MtreeType::Link,
            Some("file") | None => MtreeType::File,
            Some(_) => MtreeType::Other,
        };
        let mode = attrs.get("mode").and_then(|v| u32::from_str_radix(v, 8).ok());
        let uid = attrs.get("uid").and_then(|v| v.parse().ok());
        let gid = attrs.get("gid").and_then(|v| v.parse().ok());
        let size = attrs.get("size").and_then(|v| v.parse().ok());
        let time = attrs
            .get("time")
            .and_then(|v| v.split('.').next())
            .and_then(|s| s.parse().ok());
        let link = attrs.get("link").map(|v| unescape_mtree(v));
        let md5 = attrs.get("md5digest").cloned();
        let sha256 = attrs.get("sha256digest").cloned();

        entries.push(MtreeEntry {
            path,
            kind,
            mode,
            uid,
            gid,
            size,
            time,
            link,
            md5,
            sha256,
        });
    }

    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    #[test]
    fn parse_gzipped_mtree() {
        let src = "\
#mtree
/set type=file uid=0 gid=0 mode=644
./usr type=dir mode=755
./usr/bin/my\\040app mode=755 size=12 sha256digest=abcd
./usr/bin/sh type=link link=bash mode=777
";
        let mut gz = GzEncoder::new(Vec::new(), Compression::fast());
        gz.write_all(src.as_bytes()).unwrap();
        let compressed = gz.finish().unwrap();

        let entries = parse_mtree(&compressed).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, "usr");
        assert_eq!(entries[0].kind, MtreeType::Dir);
        assert_eq!(entries[0].mode, Some(0o755));
        assert_eq!(entries[1].path, "usr/bin/my app");
        assert_eq!(entries[1].sha256.as_deref(), Some("abcd"));
        assert_eq!(entries[2].kind, MtreeType::Link);
        assert_eq!(entries[2].link.as_deref(), Some("bash"));
    }
}
