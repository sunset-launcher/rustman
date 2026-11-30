//! Database usage flags, status, and shared query helpers (`lib/libalpm/db.c` & `group.c`).

use crate::deps::Depend;
use crate::error::{AlpmError, Errno, Result};
use crate::package::Package;
use crate::util::PosixRegex;

pub mod db_usage {
    pub const SYNC: u32 = 1 << 0;
    pub const SEARCH: u32 = 1 << 1;
    pub const INSTALL: u32 = 1 << 2;
    pub const UPGRADE: u32 = 1 << 3;
    pub const ALL: u32 = SYNC | SEARCH | INSTALL | UPGRADE;
}

#[derive(Clone, Debug)]
pub struct DbRepo {
    pub name: String,
    pub servers: Vec<String>,
    pub cache_servers: Vec<String>,
    pub siglevel: u32,
    pub usage: u32,
}

pub fn compile_search_regexes(needles: &[String]) -> Result<Vec<PosixRegex>> {
    needles
        .iter()
        .map(|n| {
            PosixRegex::compile(n).map_err(|e| AlpmError::with_detail(Errno::WrongArgs, e))
        })
        .collect()
}

pub fn pkg_matches_regexes(pkg: &Package, regs: &[PosixRegex]) -> bool {
    if regs.is_empty() {
        return true;
    }
    regs.iter().all(|re| {
        re.is_match(&pkg.name)
            || re.is_match(&pkg.desc)
            || pkg.groups.iter().any(|g| re.is_match(g))
            || pkg.provides.iter().any(|p| re.is_match(p))
    })
}

pub fn pkg_matches_needles(pkg: &Package, needles: &[String]) -> bool {
    let Ok(regs) = compile_search_regexes(needles) else {
        return false;
    };
    pkg_matches_regexes(pkg, &regs)
}

pub fn find_satisfier_in<'a>(
    pkgs: impl IntoIterator<Item = &'a Package> + Clone,
    dep: &Depend,
) -> Option<&'a Package> {
    if let Some(lit) = pkgs
        .clone()
        .into_iter()
        .find(|p| dep.satisfied_by_pkg_literal(p))
    {
        return Some(lit);
    }
    pkgs.into_iter().find(|p| dep.satisfied_by_pkg(p))
}
