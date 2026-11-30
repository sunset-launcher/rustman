//! Package metadata, `%SECTION%` parsing/serialization, validation, backup, and xdata (`lib/libalpm/package.c`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use crate::filelist::FileList;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PkgReason {
    #[default]
    Explicit = 0,
    Depend = 1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PkgFrom {
    #[default]
    File = 1,
    LocalDb = 2,
    SyncDb = 3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Validation(pub u32);

impl Validation {
    pub const UNKNOWN: u32 = 0;
    pub const NONE: u32 = 1 << 0;
    pub const MD5SUM: u32 = 1 << 1;
    pub const SHA256SUM: u32 = 1 << 2;
    pub const SIGNATURE: u32 = 1 << 3;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Backup {
    pub name: String,
    pub hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkgXData {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, Default)]
pub struct Package {
    pub name: String,
    pub base: String,
    pub version: String,
    pub desc: String,
    pub url: String,
    pub arch: String,
    pub builddate: i64,
    pub installdate: i64,
    pub packager: String,
    pub filename: String,
    pub md5sum: String,
    pub sha256sum: String,
    pub base64_sig: String,
    pub size: u64,
    pub isize: u64,
    pub download_size: u64,
    pub reason: PkgReason,
    pub validation: u32,
    pub origin: PkgFrom,
    pub origin_db: Option<String>,
    pub origin_file: Option<PathBuf>,
    pub has_scriptlet: bool,
    pub has_changelog: bool,
    pub groups: Vec<String>,
    pub licenses: Vec<String>,
    pub replaces: Vec<String>,
    pub conflicts: Vec<String>,
    pub provides: Vec<String>,
    pub depends: Vec<String>,
    pub optdepends: Vec<String>,
    pub makedepends: Vec<String>,
    pub checkdepends: Vec<String>,
    pub backup: Vec<Backup>,
    pub files: FileList,
    pub xdata: Vec<PkgXData>,
}

/// Parse libalpm `%SECTION%\nline1\nline2\n\n` text into ordered section values.
pub fn parse_sections(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut current: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.starts_with('%') && line.ends_with('%') && line.len() >= 3 {
            let key = line[1..line.len() - 1].to_string();
            map.entry(key.clone()).or_default();
            current = Some(key);
        } else if line.is_empty() {
            current = None;
        } else if let Some(k) = &current {
            map.entry(k.clone()).or_default().push(line.to_string());
        }
    }
    map
}

fn first(map: &BTreeMap<String, Vec<String>>, key: &str) -> String {
    map.get(key)
        .and_then(|v| v.first())
        .cloned()
        .unwrap_or_default()
}

fn list(map: &BTreeMap<String, Vec<String>>, key: &str) -> Vec<String> {
    map.get(key).cloned().unwrap_or_default()
}

fn push_opt(out: &mut String, key: &str, val: &str) {
    if !val.is_empty() {
        let _ = writeln!(out, "%{key}%\n{val}\n");
    }
}

fn push_list(out: &mut String, key: &str, vals: &[String]) {
    if !vals.is_empty() {
        let _ = writeln!(out, "%{key}%");
        for v in vals {
            let _ = writeln!(out, "{v}");
        }
        out.push('\n');
    }
}

impl Package {
    pub fn from_sections(map: &BTreeMap<String, Vec<String>>, origin: PkgFrom) -> Self {
        let name = first(map, "NAME");
        let base = {
            let b = first(map, "BASE");
            if b.is_empty() {
                name.clone()
            } else {
                b
            }
        };
        let reason = match first(map, "REASON").as_str() {
            "1" => PkgReason::Depend,
            _ => PkgReason::Explicit,
        };
        let isize = first(map, "ISIZE")
            .parse()
            .ok()
            .or_else(|| first(map, "SIZE").parse().ok())
            .unwrap_or(0);

        let mut validation = 0u32;
        for v in list(map, "VALIDATION") {
            match v.as_str() {
                "none" => validation |= Validation::NONE,
                "md5" => validation |= Validation::MD5SUM,
                "sha256" => validation |= Validation::SHA256SUM,
                "pgp" => validation |= Validation::SIGNATURE,
                _ => {}
            }
        }
        let sha256sum = first(map, "SHA256SUM");
        let md5sum = first(map, "MD5SUM");
        let base64_sig = first(map, "PGPSIG");
        if validation == 0 && origin == PkgFrom::SyncDb {
            if !sha256sum.is_empty() {
                validation |= Validation::SHA256SUM;
            }
            if !base64_sig.is_empty() {
                validation |= Validation::SIGNATURE;
            }
            if validation == 0 {
                validation |= Validation::NONE;
            }
        }

        let xdata = list(map, "XDATA")
            .into_iter()
            .chain(list(map, "DATA"))
            .filter_map(|l| {
                let (k, v) = l.split_once('=')?;
                Some(PkgXData {
                    name: k.to_string(),
                    value: v.to_string(),
                })
            })
            .collect();

        let mut pkg = Package {
            name,
            base,
            version: first(map, "VERSION"),
            desc: first(map, "DESC"),
            url: first(map, "URL"),
            arch: first(map, "ARCH"),
            builddate: first(map, "BUILDDATE").parse().unwrap_or(0),
            installdate: first(map, "INSTALLDATE").parse().unwrap_or(0),
            packager: first(map, "PACKAGER"),
            filename: first(map, "FILENAME"),
            md5sum,
            sha256sum,
            base64_sig,
            size: first(map, "CSIZE").parse().unwrap_or(0),
            isize,
            download_size: 0,
            reason,
            validation,
            origin,
            origin_db: None,
            origin_file: None,
            has_scriptlet: false,
            has_changelog: false,
            groups: list(map, "GROUPS"),
            licenses: list(map, "LICENSE"),
            replaces: list(map, "REPLACES"),
            conflicts: list(map, "CONFLICTS"),
            provides: list(map, "PROVIDES"),
            depends: list(map, "DEPENDS"),
            optdepends: list(map, "OPTDEPENDS"),
            makedepends: list(map, "MAKEDEPENDS"),
            checkdepends: list(map, "CHECKDEPENDS"),
            backup: Vec::new(),
            files: FileList::default(),
            xdata,
        };
        if map.contains_key("FILES") || map.contains_key("BACKUP") {
            pkg.apply_files_sections(map);
        }
        pkg
    }

    pub fn merge_depends_sections(&mut self, map: &BTreeMap<String, Vec<String>>) {
        for (target, key) in [
            (&mut self.replaces, "REPLACES"),
            (&mut self.conflicts, "CONFLICTS"),
            (&mut self.provides, "PROVIDES"),
            (&mut self.depends, "DEPENDS"),
            (&mut self.optdepends, "OPTDEPENDS"),
            (&mut self.makedepends, "MAKEDEPENDS"),
            (&mut self.checkdepends, "CHECKDEPENDS"),
        ] {
            if target.is_empty() {
                *target = list(map, key);
            }
        }
    }

    pub fn apply_files_sections(&mut self, map: &BTreeMap<String, Vec<String>>) {
        self.files = FileList::from_names(list(map, "FILES"));
        self.backup = list(map, "BACKUP")
            .into_iter()
            .filter_map(|line| {
                let (name, hash) = line.rsplit_once('\t')?;
                Some(Backup {
                    name: name.to_string(),
                    hash: hash.to_string(),
                })
            })
            .collect();
    }

    pub fn dir_name(&self) -> String {
        format!("{}-{}", self.name, self.version)
    }

    pub fn to_local_desc(&self) -> String {
        let mut out = String::new();
        push_opt(&mut out, "NAME", &self.name);
        push_opt(&mut out, "VERSION", &self.version);
        push_opt(&mut out, "BASE", &self.base);
        push_opt(&mut out, "DESC", &self.desc);
        push_opt(&mut out, "URL", &self.url);
        push_opt(&mut out, "ARCH", &self.arch);
        if self.builddate != 0 {
            push_opt(&mut out, "BUILDDATE", &self.builddate.to_string());
        }
        if self.installdate != 0 {
            push_opt(&mut out, "INSTALLDATE", &self.installdate.to_string());
        }
        push_opt(&mut out, "PACKAGER", &self.packager);
        if self.isize != 0 {
            push_opt(&mut out, "SIZE", &self.isize.to_string());
        }
        if self.reason == PkgReason::Depend {
            push_opt(&mut out, "REASON", "1");
        }
        push_list(&mut out, "GROUPS", &self.groups);
        push_list(&mut out, "LICENSE", &self.licenses);
        if self.validation != 0 {
            let mut vals = Vec::new();
            if self.validation & Validation::NONE != 0 {
                vals.push("none".to_string());
            }
            if self.validation & Validation::MD5SUM != 0 {
                vals.push("md5".to_string());
            }
            if self.validation & Validation::SHA256SUM != 0 {
                vals.push("sha256".to_string());
            }
            if self.validation & Validation::SIGNATURE != 0 {
                vals.push("pgp".to_string());
            }
            push_list(&mut out, "VALIDATION", &vals);
        }
        push_list(&mut out, "REPLACES", &self.replaces);
        push_list(&mut out, "DEPENDS", &self.depends);
        push_list(&mut out, "OPTDEPENDS", &self.optdepends);
        push_list(&mut out, "CONFLICTS", &self.conflicts);
        push_list(&mut out, "PROVIDES", &self.provides);
        if !self.xdata.is_empty() {
            let lines: Vec<String> = self
                .xdata
                .iter()
                .map(|x| format!("{}={}", x.name, x.value))
                .collect();
            push_list(&mut out, "XDATA", &lines);
        }
        out
    }

    pub fn to_sync_desc(&self) -> String {
        let mut out = String::new();
        push_opt(&mut out, "FILENAME", &self.filename);
        push_opt(&mut out, "NAME", &self.name);
        push_opt(&mut out, "BASE", &self.base);
        push_opt(&mut out, "VERSION", &self.version);
        push_opt(&mut out, "DESC", &self.desc);
        push_list(&mut out, "GROUPS", &self.groups);
        push_opt(&mut out, "CSIZE", &self.size.to_string());
        push_opt(&mut out, "ISIZE", &self.isize.to_string());
        push_opt(&mut out, "MD5SUM", &self.md5sum);
        push_opt(&mut out, "SHA256SUM", &self.sha256sum);
        push_opt(&mut out, "PGPSIG", &self.base64_sig);
        push_opt(&mut out, "URL", &self.url);
        push_list(&mut out, "LICENSE", &self.licenses);
        push_opt(&mut out, "ARCH", &self.arch);
        if self.builddate != 0 {
            push_opt(&mut out, "BUILDDATE", &self.builddate.to_string());
        }
        push_opt(&mut out, "PACKAGER", &self.packager);
        push_list(&mut out, "REPLACES", &self.replaces);
        push_list(&mut out, "CONFLICTS", &self.conflicts);
        push_list(&mut out, "PROVIDES", &self.provides);
        push_list(&mut out, "DEPENDS", &self.depends);
        push_list(&mut out, "OPTDEPENDS", &self.optdepends);
        push_list(&mut out, "MAKEDEPENDS", &self.makedepends);
        push_list(&mut out, "CHECKDEPENDS", &self.checkdepends);
        if !self.xdata.is_empty() {
            let lines: Vec<String> = self
                .xdata
                .iter()
                .map(|x| format!("{}={}", x.name, x.value))
                .collect();
            push_list(&mut out, "DATA", &lines);
        }
        out
    }

    pub fn to_local_files(&self) -> String {
        let mut out = String::new();
        if !self.files.files.is_empty() {
            out.push_str("%FILES%\n");
            for f in &self.files.files {
                let _ = writeln!(out, "{}", f.name);
            }
            out.push('\n');
        }
        if !self.backup.is_empty() {
            out.push_str("%BACKUP%\n");
            for b in &self.backup {
                let _ = writeln!(out, "{}\t{}", b.name, b.hash);
            }
            out.push('\n');
        }
        out
    }

    pub fn to_sync_files(&self) -> String {
        let mut out = String::new();
        out.push_str("%FILES%\n");
        for f in &self.files.files {
            let _ = writeln!(out, "{}", f.name);
        }
        out.push('\n');
        out
    }

    pub fn need_backup(&self, rel_path: &str) -> Option<&Backup> {
        let clean = rel_path.trim_start_matches('/');
        self.backup.iter().find(|b| b.name == clean)
    }
}
