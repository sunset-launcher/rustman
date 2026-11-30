//! Local database backend (`/var/lib/pacman/local`) (`lib/libalpm/be_local.c`).

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::db::{compile_search_regexes, find_satisfier_in, pkg_matches_regexes};
use crate::deps::Depend;
use crate::error::Result;
use crate::package::{parse_sections, Package, PkgFrom, PkgReason};

pub const ALPM_LOCAL_DB_VERSION: &str = "9";

#[derive(Clone, Debug, Default)]
pub struct LocalDb {
    pub path: PathBuf,
    pub packages: BTreeMap<String, Package>,
    pub has_scriptlet: HashSet<String>,
    pub has_changelog: HashSet<String>,
    pub has_mtree: HashSet<String>,
}

impl LocalDb {
    pub fn load(local_dir: &Path) -> Result<Self> {
        let mut db = LocalDb {
            path: local_dir.to_path_buf(),
            ..Default::default()
        };
        if !local_dir.exists() {
            return Ok(db);
        }
        for entry in fs::read_dir(local_dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let pkg_dir = entry.path();
            let desc_path = pkg_dir.join("desc");
            if !desc_path.is_file() {
                continue;
            }
            let desc_text = fs::read_to_string(&desc_path)?;
            let mut pkg = Package::from_sections(&parse_sections(&desc_text), PkgFrom::LocalDb);
            if pkg.name.is_empty() {
                continue;
            }
            let depends_path = pkg_dir.join("depends");
            if depends_path.is_file() {
                if let Ok(dep_text) = fs::read_to_string(&depends_path) {
                    pkg.merge_depends_sections(&parse_sections(&dep_text));
                }
            }
            let files_path = pkg_dir.join("files");
            if files_path.is_file() {
                if let Ok(files_text) = fs::read_to_string(&files_path) {
                    pkg.apply_files_sections(&parse_sections(&files_text));
                }
            }
            if pkg_dir.join("install").is_file() {
                pkg.has_scriptlet = true;
                db.has_scriptlet.insert(pkg.name.clone());
            }
            if pkg_dir.join("changelog").is_file() {
                pkg.has_changelog = true;
                db.has_changelog.insert(pkg.name.clone());
            }
            if pkg_dir.join("mtree").is_file() {
                db.has_mtree.insert(pkg.name.clone());
            }
            db.packages.insert(pkg.name.clone(), pkg);
        }
        Ok(db)
    }

    pub fn ensure_version_file(&self) -> io::Result<()> {
        fs::create_dir_all(&self.path)?;
        let ver_file = self.path.join("ALPM_DB_VERSION");
        if !ver_file.exists() {
            fs::write(ver_file, format!("{ALPM_LOCAL_DB_VERSION}\n"))?;
        }
        Ok(())
    }

    pub fn write_pkg(
        &mut self,
        pkg: &Package,
        install_script: Option<&str>,
        changelog: Option<&str>,
        mtree_bytes: Option<&[u8]>,
    ) -> Result<()> {
        self.ensure_version_file()?;
        let pkg_dir = self.path.join(pkg.dir_name());
        fs::create_dir_all(&pkg_dir)?;
        fs::write(pkg_dir.join("desc"), pkg.to_local_desc())?;
        fs::write(pkg_dir.join("files"), pkg.to_local_files())?;

        if let Some(sc) = install_script {
            fs::write(pkg_dir.join("install"), sc)?;
            self.has_scriptlet.insert(pkg.name.clone());
        } else {
            self.has_scriptlet.remove(&pkg.name);
        }
        if let Some(cl) = changelog {
            fs::write(pkg_dir.join("changelog"), cl)?;
            self.has_changelog.insert(pkg.name.clone());
        } else {
            self.has_changelog.remove(&pkg.name);
        }
        if let Some(mt) = mtree_bytes {
            fs::write(pkg_dir.join("mtree"), mt)?;
            self.has_mtree.insert(pkg.name.clone());
        } else {
            self.has_mtree.remove(&pkg.name);
        }
        let mut stored = pkg.clone();
        stored.origin = PkgFrom::LocalDb;
        stored.has_scriptlet = install_script.is_some();
        stored.has_changelog = changelog.is_some();
        self.packages.insert(stored.name.clone(), stored);
        Ok(())
    }

    pub fn update_desc(&mut self, pkg: &Package) -> Result<()> {
        let pkg_dir = self.path.join(pkg.dir_name());
        fs::write(pkg_dir.join("desc"), pkg.to_local_desc())?;
        self.packages.insert(pkg.name.clone(), pkg.clone());
        Ok(())
    }

    pub fn set_reason(&mut self, name: &str, reason: PkgReason) -> Result<bool> {
        let Some(mut pkg) = self.packages.get(name).cloned() else {
            return Ok(false);
        };
        pkg.reason = reason;
        self.update_desc(&pkg)?;
        Ok(true)
    }

    pub fn remove_pkg(&mut self, name: &str) -> Result<()> {
        if let Some(pkg) = self.packages.remove(name) {
            self.has_scriptlet.remove(name);
            self.has_changelog.remove(name);
            self.has_mtree.remove(name);
            let pkg_dir = self.path.join(pkg.dir_name());
            if pkg_dir.exists() {
                fs::remove_dir_all(pkg_dir)?;
            }
        }
        Ok(())
    }

    pub fn scriptlet_path(&self, pkg: &Package) -> Option<PathBuf> {
        let p = self.path.join(pkg.dir_name()).join("install");
        p.is_file().then_some(p)
    }

    pub fn changelog_bytes(&self, pkg: &Package) -> Option<String> {
        let p = self.path.join(pkg.dir_name()).join("changelog");
        fs::read_to_string(p).ok()
    }

    pub fn mtree_bytes(&self, pkg: &Package) -> Option<Vec<u8>> {
        let p = self.path.join(pkg.dir_name()).join("mtree");
        fs::read(p).ok()
    }

    pub fn get(&self, name: &str) -> Option<&Package> {
        self.packages.get(name)
    }

    pub fn find_satisfier(&self, dep: &Depend) -> Option<&Package> {
        if let Some(pkg) = self.packages.get(&dep.name) {
            if dep.matches_version(&pkg.version) {
                return Some(pkg);
            }
        }
        find_satisfier_in(self.packages.values(), dep)
    }

    pub fn find_owners(&self, rel_path: &str) -> Vec<&Package> {
        let clean = rel_path.trim_start_matches('/');
        self.packages
            .values()
            .filter(|pkg| pkg.files.contains(clean))
            .collect()
    }

    pub fn find_group(&self, group: &str) -> Vec<&Package> {
        self.packages
            .values()
            .filter(|pkg| pkg.groups.iter().any(|g| g == group))
            .collect()
    }

    pub fn search(&self, needles: &[String]) -> Result<Vec<&Package>> {
        let regs = compile_search_regexes(needles)?;
        Ok(self
            .packages
            .values()
            .filter(|pkg| pkg_matches_regexes(pkg, &regs))
            .collect())
    }

    pub fn is_required_by(&self, pkg: &Package, include_optdepends: bool) -> Vec<&Package> {
        self.packages
            .values()
            .filter(|other| other.name != pkg.name)
            .filter(|other| {
                let reqs = other.depends.iter().chain(if include_optdepends {
                    other.optdepends.iter()
                } else {
                    [].iter()
                });
                reqs.map(|s| Depend::parse(s))
                    .any(|d| d.satisfied_by_pkg(pkg))
            })
            .collect()
    }

    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        for pkg in self.packages.values() {
            for dep_str in &pkg.depends {
                let dep = Depend::parse(dep_str);
                if self.find_satisfier(&dep).is_none() {
                    errors.push(format!(
                        "missing '{}' dependency for package '{}'",
                        dep, pkg.name
                    ));
                }
            }
            for conf_str in &pkg.conflicts {
                let conf = Depend::parse(conf_str);
                for other in self.packages.values() {
                    if other.name != pkg.name && conf.satisfied_by_pkg(other) {
                        errors.push(format!("'{}' conflicts with '{}'", pkg.name, other.name));
                    }
                }
            }
        }
        errors
    }
}
