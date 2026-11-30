//! Sync database backend (`<repo>.db` and `<repo>.files`) (`lib/libalpm/be_sync.c`).

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;

use tar::Archive;

use crate::be_package::open_tar_reader;
use crate::db::{compile_search_regexes, db_usage, pkg_matches_regexes, DbRepo};
use crate::deps::Depend;
use crate::error::{AlpmError, Errno, Result};
use crate::package::{parse_sections, Package, PkgFrom};
use crate::signing::{check_siglevel_policy, read_detached_sig_file};
use crate::util::PosixRegex;

#[derive(Clone, Debug, Default)]
pub struct SyncDb {
    pub name: String,
    pub usage: u32,
    pub siglevel: u32,
    pub servers: Vec<String>,
    pub cache_servers: Vec<String>,
    pub packages: BTreeMap<String, Package>,
}

impl SyncDb {
    pub fn load_archive(
        repo: &DbRepo,
        archive_path: &Path,
        gpgdir: Option<&Path>,
    ) -> Result<Self> {
        if let Some(gd) = gpgdir {
            let sig = read_detached_sig_file(archive_path);
            check_siglevel_policy(gd, archive_path, sig.as_deref(), repo.siglevel, true)?;
        }

        let reader = open_tar_reader(archive_path).map_err(|e| {
            AlpmError::with_detail(Errno::DbOpen, format!("{}: {e}", archive_path.display()))
        })?;
        let mut ar = Archive::new(reader);

        let mut sections_by_dir: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();

        for entry in ar
            .entries()
            .map_err(|e| AlpmError::with_detail(Errno::DbInvalid, e.to_string()))?
        {
            let mut entry =
                entry.map_err(|e| AlpmError::with_detail(Errno::DbInvalid, e.to_string()))?;
            if entry.header().entry_type().is_dir() {
                continue;
            }
            let p = entry
                .path()
                .map_err(|e| AlpmError::with_detail(Errno::DbInvalid, e.to_string()))?
                .to_path_buf();
            let s = p.to_string_lossy();
            let clean = s.strip_prefix("./").unwrap_or(&s);
            let Some((dir_part, file_part)) = clean.rsplit_once('/') else {
                continue;
            };
            if !matches!(file_part, "desc" | "depends" | "files") {
                continue;
            }
            let mut text = String::new();
            entry.read_to_string(&mut text)?;
            let parsed = parse_sections(&text);
            let entry_map = sections_by_dir.entry(dir_part.to_string()).or_default();
            for (k, v) in parsed {
                entry_map.insert(k, v);
            }
        }

        let mut packages = BTreeMap::new();
        for (_dir, sec_map) in sections_by_dir {
            let mut pkg = Package::from_sections(&sec_map, PkgFrom::SyncDb);
            if pkg.name.is_empty() {
                continue;
            }
            pkg.origin_db = Some(repo.name.clone());
            packages.insert(pkg.name.clone(), pkg);
        }

        Ok(SyncDb {
            name: repo.name.clone(),
            usage: repo.usage,
            siglevel: repo.siglevel,
            servers: repo.servers.clone(),
            cache_servers: repo.cache_servers.clone(),
            packages,
        })
    }

    pub fn load_all(
        sync_dir: &Path,
        repos: &[DbRepo],
        ext: &str,
        gpgdir: Option<&Path>,
    ) -> Result<Vec<Self>> {
        let mut dbs = Vec::new();
        for repo in repos {
            let path = sync_dir.join(format!("{}{}", repo.name, ext));
            if path.is_file() {
                dbs.push(Self::load_archive(repo, &path, gpgdir)?);
            }
        }
        Ok(dbs)
    }

    pub fn get(&self, name: &str) -> Option<&Package> {
        self.packages.get(name)
    }

    pub fn find_group(&self, group: &str) -> Vec<&Package> {
        self.packages
            .values()
            .filter(|pkg| pkg.groups.iter().any(|g| g == group))
            .collect()
    }

    pub fn search(&self, needles: &[String]) -> Result<Vec<&Package>> {
        if self.usage & db_usage::SEARCH == 0 {
            return Ok(Vec::new());
        }
        let regs = compile_search_regexes(needles)?;
        Ok(self
            .packages
            .values()
            .filter(|pkg| pkg_matches_regexes(pkg, &regs))
            .collect())
    }
}

pub fn find_sync_pkg<'a>(dbs: &'a [SyncDb], spec: &str) -> Option<&'a Package> {
    if let Some((repo, name)) = spec.split_once('/') {
        dbs.iter()
            .find(|db| db.name == repo)
            .and_then(|db| db.get(name))
    } else {
        dbs.iter().find_map(|db| db.get(spec))
    }
}

pub fn find_sync_satisfiers<'a>(dbs: &'a [SyncDb], dep: &Depend, usage_mask: u32) -> Vec<&'a Package> {
    let mut literals = Vec::new();
    let mut providers = Vec::new();
    for db in dbs {
        if db.usage & usage_mask == 0 {
            continue;
        }
        if let Some(pkg) = db.get(&dep.name) {
            if dep.matches_version(&pkg.version) {
                literals.push(pkg);
            }
        }
        for pkg in db.packages.values() {
            if pkg.name != dep.name && dep.satisfied_by_pkg(pkg) {
                providers.push(pkg);
            }
        }
    }
    if !literals.is_empty() {
        literals
    } else {
        providers
    }
}

pub fn search_sync_files<'a>(
    dbs: &'a [SyncDb],
    query: &str,
    use_regex: bool,
) -> Result<Vec<(&'a Package, Vec<&'a str>)>> {
    let exact_file = query.contains('/');
    let clean_query = if exact_file {
        query.trim_start_matches('/')
    } else {
        query
    };
    let regex = if use_regex {
        Some(PosixRegex::compile(clean_query).map_err(|e| AlpmError::with_detail(Errno::WrongArgs, e))?)
    } else {
        None
    };

    let mut out = Vec::new();
    for db in dbs {
        for pkg in db.packages.values() {
            let matched: Vec<&str> = pkg
                .files
                .names()
                .filter(|f| {
                    if exact_file {
                        if let Some(re) = &regex {
                            re.is_match(f)
                        } else {
                            f.trim_end_matches('/') == clean_query.trim_end_matches('/')
                        }
                    } else {
                        let base = f.rsplit('/').next().unwrap_or("");
                        if base.is_empty() {
                            return false;
                        }
                        if let Some(re) = &regex {
                            re.is_match(base)
                        } else {
                            base == clean_query
                        }
                    }
                })
                .collect();
            if !matched.is_empty() {
                out.push((pkg, matched));
            }
        }
    }
    Ok(out)
}
