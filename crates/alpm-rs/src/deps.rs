//! Dependency parsing, satisfaction matching, and dependency checks (`lib/libalpm/deps.c`).

use std::cmp::Ordering;
use std::fmt;

use crate::package::Package;
use crate::version::vercmp;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DepMod {
    Any,
    Eq,
    Ge,
    Le,
    Gt,
    Lt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Depend {
    pub name: String,
    pub mod_op: DepMod,
    pub version: Option<String>,
    pub desc: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DepMissing {
    pub target: String,
    pub depend: Depend,
    pub causing_pkg: Option<String>,
}

impl Depend {
    pub fn parse(s: &str) -> Self {
        let (spec, desc) = match s.split_once(": ") {
            Some((left, right)) => (left.trim(), Some(right.trim().to_string())),
            None => (s.trim(), None),
        };
        let ops = [
            (">=", DepMod::Ge),
            ("<=", DepMod::Le),
            ("=", DepMod::Eq),
            (">", DepMod::Gt),
            ("<", DepMod::Lt),
        ];
        let mut best: Option<(usize, &str, DepMod)> = None;
        for &(tok, op) in &ops {
            if let Some(pos) = spec.find(tok) {
                if best.map_or(true, |(bpos, btok, _)| {
                    pos < bpos || (pos == bpos && tok.len() > btok.len())
                }) {
                    best = Some((pos, tok, op));
                }
            }
        }
        if let Some((pos, tok, op)) = best {
            let name = spec[..pos].trim().to_string();
            let ver = spec[pos + tok.len()..].trim().to_string();
            Depend {
                name,
                mod_op: op,
                version: (!ver.is_empty()).then_some(ver),
                desc,
            }
        } else {
            Depend {
                name: spec.to_string(),
                mod_op: DepMod::Any,
                version: None,
                desc,
            }
        }
    }

    pub fn bare(&self) -> Self {
        Depend {
            name: self.name.clone(),
            mod_op: DepMod::Any,
            version: None,
            desc: None,
        }
    }

    pub fn matches_version(&self, ver: &str) -> bool {
        let Some(req) = &self.version else {
            return true;
        };
        let c = vercmp(ver, req);
        match self.mod_op {
            DepMod::Any => true,
            DepMod::Eq => c == Ordering::Equal,
            DepMod::Ge => c != Ordering::Less,
            DepMod::Le => c != Ordering::Greater,
            DepMod::Gt => c == Ordering::Greater,
            DepMod::Lt => c == Ordering::Less,
        }
    }

    pub fn satisfied_by(&self, pkg_name: &str, pkg_ver: &str, provides: &[String]) -> bool {
        if pkg_name == self.name && self.matches_version(pkg_ver) {
            return true;
        }
        for p in provides {
            match p.split_once('=') {
                Some((pname, pver)) => {
                    if pname == self.name && self.matches_version(pver) {
                        return true;
                    }
                }
                None => {
                    if p == &self.name && self.mod_op == DepMod::Any {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn satisfied_by_pkg(&self, pkg: &Package) -> bool {
        self.satisfied_by(&pkg.name, &pkg.version, &pkg.provides)
    }

    pub fn satisfied_by_pkg_literal(&self, pkg: &Package) -> bool {
        pkg.name == self.name && self.matches_version(&pkg.version)
    }
}

impl fmt::Display for Depend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.name)?;
        if let Some(v) = &self.version {
            let op = match self.mod_op {
                DepMod::Any => "",
                DepMod::Eq => "=",
                DepMod::Ge => ">=",
                DepMod::Le => "<=",
                DepMod::Gt => ">",
                DepMod::Lt => "<",
            };
            write!(f, "{op}{v}")?;
        }
        if let Some(d) = &self.desc {
            write!(f, ": {d}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dep_parse_and_provides() {
        let d = Depend::parse("glibc>=2.38-1");
        assert_eq!(d.name, "glibc");
        assert_eq!(d.mod_op, DepMod::Ge);
        assert_eq!(d.version.as_deref(), Some("2.38-1"));
        assert!(d.satisfied_by("glibc", "2.39-1", &[]));
        assert!(!d.satisfied_by("glibc", "2.37-1", &[]));

        let sh = Depend::parse("sh>=5.0");
        assert!(sh.satisfied_by("bash", "5.2-1", &["sh=5.2".into()]));
        assert!(!sh.satisfied_by("dash", "0.5", &["sh".into()]));
    }
}
