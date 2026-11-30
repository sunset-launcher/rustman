//! Package information (`-Si`/`-Qi`/`-Sii`/`-Qii`) and changelog (`-Qc`) display (`src/pacman/package.c`).

use std::path::Path;

use alpm_rs::be_local::LocalDb;
use alpm_rs::package::{Package, PkgReason, Validation};
use alpm_rs::util::{format_date_human, md5_file};

use crate::callback::format_kib;
use crate::color::ColorStrings;

fn join_or_none(items: &[String]) -> String {
    if items.is_empty() {
        "None".to_string()
    } else {
        items.join("  ")
    }
}

fn format_validation(v: u32) -> String {
    let mut parts = Vec::new();
    if v & Validation::NONE != 0 {
        parts.push("None");
    }
    if v & Validation::MD5SUM != 0 {
        parts.push("MD5 Sum");
    }
    if v & Validation::SHA256SUM != 0 {
        parts.push("SHA-256 Sum");
    }
    if v & Validation::SIGNATURE != 0 {
        parts.push("Signature");
    }
    if parts.is_empty() {
        "Unknown".to_string()
    } else {
        parts.join("  ")
    }
}

pub fn print_pkg_info(
    pkg: &Package,
    is_sync: bool,
    extended: u8,
    local_root: Option<&Path>,
    local_db: Option<&LocalDb>,
    col: &ColorStrings,
) {
    let row = |label: &str, val: &str| {
        println!("{}{label:<16}:{} {val}", col.title, col.nocolor);
    };

    if is_sync {
        if let Some(repo) = &pkg.origin_db {
            row("Repository", repo);
        }
    }
    row("Name", &pkg.name);
    row("Version", &pkg.version);
    row(
        "Description",
        if pkg.desc.is_empty() { "None" } else { &pkg.desc },
    );
    row(
        "Architecture",
        if pkg.arch.is_empty() { "None" } else { &pkg.arch },
    );
    row("URL", if pkg.url.is_empty() { "None" } else { &pkg.url });
    row("Licenses", &join_or_none(&pkg.licenses));
    row("Groups", &join_or_none(&pkg.groups));
    row("Provides", &join_or_none(&pkg.provides));
    row("Depends On", &join_or_none(&pkg.depends));
    row("Optional Deps", &join_or_none(&pkg.optdepends));
    if extended >= 2 && !pkg.makedepends.is_empty() {
        row("Make Deps", &join_or_none(&pkg.makedepends));
    }
    if extended >= 2 && !pkg.checkdepends.is_empty() {
        row("Check Deps", &join_or_none(&pkg.checkdepends));
    }
    if !is_sync {
        if let Some(ldb) = local_db {
            let reqs: Vec<String> = ldb
                .is_required_by(pkg, false)
                .into_iter()
                .map(|p| p.name.clone())
                .collect();
            row("Required By", &join_or_none(&reqs));
            let opt_reqs: Vec<String> = ldb
                .packages
                .values()
                .filter(|other| {
                    other.name != pkg.name
                        && other
                            .optdepends
                            .iter()
                            .any(|d| alpm_rs::deps::Depend::parse(d).satisfied_by_pkg(pkg))
                })
                .map(|p| p.name.clone())
                .collect();
            row("Optional For", &join_or_none(&opt_reqs));
        }
    }
    row("Conflicts With", &join_or_none(&pkg.conflicts));
    row("Replaces", &join_or_none(&pkg.replaces));
    if is_sync {
        row("Download Size", &format_kib(pkg.size));
    }
    row("Installed Size", &format_kib(pkg.isize));
    row(
        "Packager",
        if pkg.packager.is_empty() {
            "Unknown Packager"
        } else {
            &pkg.packager
        },
    );
    row("Build Date", &format_date_human(pkg.builddate));
    if !is_sync {
        row("Install Date", &format_date_human(pkg.installdate));
        row(
            "Install Reason",
            match pkg.reason {
                PkgReason::Explicit => "Explicitly installed",
                PkgReason::Depend => "Installed as a dependency for another package",
            },
        );
        row(
            "Install Script",
            if pkg.has_scriptlet { "Yes" } else { "No" },
        );
    } else {
        if !pkg.md5sum.is_empty() && extended >= 2 {
            row("MD5 Sum", &pkg.md5sum);
        }
        if !pkg.sha256sum.is_empty() {
            row("SHA-256 Sum", &pkg.sha256sum);
        }
        if !pkg.base64_sig.is_empty() {
            row("Signatures", &pkg.base64_sig);
        }
    }
    row("Validated By", &format_validation(pkg.validation));

    if !is_sync && extended >= 2 {
        if pkg.backup.is_empty() {
            row("Backup Files", "None");
        } else {
            println!("{}Backup Files    :{}", col.title, col.nocolor);
            for b in &pkg.backup {
                let status = if let Some(root) = local_root {
                    let full = root.join(&b.name);
                    if !full.exists() {
                        "MISSING"
                    } else if md5_file(&full).ok().as_deref() == Some(b.hash.as_str()) {
                        "UNMODIFIED"
                    } else {
                        "MODIFIED"
                    }
                } else {
                    b.hash.as_str()
                };
                println!("{status:<16} /{}\n", b.name);
            }
        }
    }
    if extended >= 2 && !pkg.xdata.is_empty() {
        let xs: Vec<String> = pkg
            .xdata
            .iter()
            .map(|x| format!("{}={}", x.name, x.value))
            .collect();
        row("Extended Data", &xs.join("  "));
    }
    println!();
}
