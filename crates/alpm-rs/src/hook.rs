//! Full ALPM `.hook` engine (`lib/libalpm/hook.c`): Package & Path triggers, masking, NeedsTargets, AbortOnFail.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::error::{AlpmError, Errno, Result};
use crate::sync::TransactionPlan;
use crate::util::{fnmatch_patterns, wordsplit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HookWhen {
    PreTransaction,
    PostTransaction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TriggerType {
    Package,
    Path,
}

#[derive(Clone, Debug)]
struct Trigger {
    op_install: bool,
    op_upgrade: bool,
    op_remove: bool,
    kind: TriggerType,
    targets: Vec<String>,
}

#[derive(Clone, Debug)]
struct Hook {
    name: String,
    triggers: Vec<Trigger>,
    depends: Vec<String>,
    cmd: Vec<String>,
    when: HookWhen,
    abort_on_fail: bool,
    needs_targets: bool,
    desc: Option<String>,
}

fn parse_hook(name: String, text: &str) -> Option<Hook> {
    let mut section = String::new();
    let mut triggers: Vec<Trigger> = Vec::new();
    let mut depends = Vec::new();
    let mut cmd = Vec::new();
    let mut when: Option<HookWhen> = None;
    let mut abort_on_fail = false;
    let mut needs_targets = false;
    let mut desc = None;

    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            if section == "Trigger" {
                triggers.push(Trigger {
                    op_install: false,
                    op_upgrade: false,
                    op_remove: false,
                    kind: TriggerType::Package,
                    targets: Vec::new(),
                });
            }
            continue;
        }
        let (k, v) = match line.split_once('=') {
            Some((a, b)) => (a.trim(), b.trim()),
            None => (line, ""),
        };
        if section == "Trigger" {
            let Some(t) = triggers.last_mut() else {
                continue;
            };
            match k {
                "Operation" => match v {
                    "Install" => t.op_install = true,
                    "Upgrade" => t.op_upgrade = true,
                    "Remove" => t.op_remove = true,
                    _ => {}
                },
                "Type" => match v {
                    "Package" => t.kind = TriggerType::Package,
                    "Path" => t.kind = TriggerType::Path,
                    _ => {}
                },
                "Target" if !v.is_empty() => t.targets.push(v.to_string()),
                _ => {}
            }
        } else if section == "Action" {
            match k {
                "When" => match v {
                    "PreTransaction" => when = Some(HookWhen::PreTransaction),
                    "PostTransaction" => when = Some(HookWhen::PostTransaction),
                    _ => {}
                },
                "Description" if !v.is_empty() => desc = Some(v.to_string()),
                "Depends" if !v.is_empty() => depends.push(v.to_string()),
                "AbortOnFail" => abort_on_fail = true,
                "NeedsTargets" => needs_targets = true,
                "Exec" if !v.is_empty() => {
                    if let Some(parts) = wordsplit(v) {
                        cmd = parts;
                    }
                }
                _ => {}
            }
        }
    }

    // Triggerless hooks act as masking overrides (return None so lower-priority hook is hidden).
    if triggers.is_empty() {
        return None;
    }
    let when = when?;
    if cmd.is_empty() {
        return None;
    }
    Some(Hook {
        name,
        triggers,
        depends,
        cmd,
        when,
        abort_on_fail,
        needs_targets,
        desc,
    })
}

fn load_hooks(root_dir: &Path, hook_dirs: &[PathBuf]) -> Vec<Hook> {
    let mut dirs: Vec<PathBuf> = vec![root_dir.join("usr/share/libalpm/hooks")];
    if hook_dirs.is_empty() {
        dirs.push(root_dir.join("etc/pacman.d/hooks"));
    } else {
        dirs.extend(hook_dirs.iter().cloned());
    }

    // Later directories override earlier ones by filename (matching pacman's HookDir priority)
    let mut by_name: BTreeMap<String, Option<Hook>> = BTreeMap::new();
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("hook"))
            .collect();
        files.sort();
        for p in files {
            let fname = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if let Ok(text) = fs::read_to_string(&p) {
                by_name.insert(fname.clone(), parse_hook(fname, &text));
            }
        }
    }
    by_name.into_values().flatten().collect()
}

fn match_hook(hook: &Hook, plan: &TransactionPlan, no_extract: &[String]) -> BTreeSet<String> {
    let mut matched = BTreeSet::new();

    for t in &hook.triggers {
        match t.kind {
            TriggerType::Package => {
                for inst in &plan.installs {
                    let op_ok = if inst.old_pkg.is_some() {
                        t.op_upgrade
                    } else {
                        t.op_install
                    };
                    if op_ok && fnmatch_patterns(&t.targets, &inst.pkg.name) {
                        matched.insert(inst.pkg.name.clone());
                    }
                }
                if t.op_remove {
                    for rem in &plan.removals {
                        if fnmatch_patterns(&t.targets, &rem.name) {
                            matched.insert(rem.name.clone());
                        }
                    }
                }
            }
            TriggerType::Path => {
                let mut install_paths: BTreeSet<String> = BTreeSet::new();
                let mut remove_paths: BTreeSet<String> = BTreeSet::new();

                for inst in &plan.installs {
                    for f in inst.pkg.files.names() {
                        if !fnmatch_patterns(no_extract, f) && fnmatch_patterns(&t.targets, f) {
                            install_paths.insert(f.to_string());
                        }
                    }
                    if let Some(old) = &inst.old_pkg {
                        for f in old.files.names() {
                            if fnmatch_patterns(&t.targets, f) {
                                remove_paths.insert(f.to_string());
                            }
                        }
                    }
                }
                for rem in &plan.removals {
                    for f in rem.files.names() {
                        if fnmatch_patterns(&t.targets, f) {
                            remove_paths.insert(f.to_string());
                        }
                    }
                }

                for p in &install_paths {
                    let is_upgrade = remove_paths.contains(p);
                    if (is_upgrade && t.op_upgrade) || (!is_upgrade && t.op_install) {
                        matched.insert(p.clone());
                    }
                }
                if t.op_remove {
                    for p in &remove_paths {
                        if !install_paths.contains(p) {
                            matched.insert(p.clone());
                        }
                    }
                }
            }
        }
    }

    matched
}

pub fn run_hooks(
    root_dir: &Path,
    hook_dirs: &[PathBuf],
    no_extract: &[String],
    when: HookWhen,
    plan: &TransactionPlan,
    on_hook: &mut dyn FnMut(&str),
) -> Result<()> {
    let is_default_root = root_dir == Path::new("/");
    let can_chroot = !is_default_root && unsafe { libc::geteuid() == 0 };
    if !is_default_root && !can_chroot {
        return Ok(());
    }

    let hooks = load_hooks(root_dir, hook_dirs);
    for hook in hooks {
        if hook.when != when {
            continue;
        }
        let targets = match_hook(&hook, plan, no_extract);
        if targets.is_empty() {
            continue;
        }
        let _ = &hook.depends;
        if let Some(desc) = &hook.desc {
            on_hook(desc);
        } else {
            on_hook(&format!("Running {}...", hook.name));
        }

        let mut cmd = Command::new(&hook.cmd[0]);
        cmd.args(&hook.cmd[1..]);
        if hook.needs_targets {
            cmd.stdin(Stdio::piped());
        } else {
            cmd.stdin(Stdio::null());
        }
        if can_chroot {
            if let Ok(rc) = std::ffi::CString::new(root_dir.to_string_lossy().as_bytes()) {
                unsafe {
                    cmd.pre_exec(move || {
                        if libc::chroot(rc.as_ptr()) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        if libc::chdir(c"/".as_ptr()) != 0 {
                            return Err(std::io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
            }
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                if when == HookWhen::PreTransaction && hook.abort_on_fail {
                    return Err(AlpmError::with_detail(
                        Errno::TransHookFailed,
                        format!("hook {} failed to run: {e}", hook.name),
                    ));
                }
                continue;
            }
        };

        if hook.needs_targets {
            if let Some(mut stdin) = child.stdin.take() {
                for t in &targets {
                    let _ = writeln!(stdin, "{t}");
                }
            }
        }

        let st = child.wait();
        let failed = match st {
            Ok(s) => !s.success(),
            Err(_) => true,
        };
        if failed && when == HookWhen::PreTransaction && hook.abort_on_fail {
            return Err(AlpmError::with_detail(
                Errno::TransHookFailed,
                format!("hook {} failed, aborting transaction", hook.name),
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::filelist::FileList;
    use crate::package::{Package, PkgReason};
    use crate::sync::{PackageSource, PlannedInstall};

    #[test]
    fn path_hook_matching_with_negation_and_masking() {
        let hook_txt = "\
[Trigger]
Operation = Install
Operation = Upgrade
Type = Path
Target = usr/share/icons/*
Target = !usr/share/icons/skip/*

[Action]
Description = Updating icon cache...
When = PostTransaction
Exec = /bin/true
NeedsTargets
";
        let hook = parse_hook("icons.hook".into(), hook_txt).unwrap();
        let mut pkg = Package {
            name: "myicons".into(),
            version: "1.0-1".into(),
            ..Default::default()
        };
        pkg.files = FileList::from_names(vec![
            "usr/share/icons/hicolor/index.theme".into(),
            "usr/share/icons/skip/ignored.png".into(),
        ]);
        let plan = TransactionPlan {
            installs: vec![PlannedInstall {
                pkg,
                source: PackageSource::Sync,
                install_script: None,
                changelog: None,
                mtree_bytes: None,
                old_pkg: None,
                reason: PkgReason::Explicit,
            }],
            removals: Vec::new(),
            warnings: Vec::new(),
        };

        let matched = match_hook(&hook, &plan, &[]);
        assert_eq!(matched.len(), 1);
        assert!(matched.contains("usr/share/icons/hicolor/index.theme"));

        // Triggerless masking hook returns None
        let mask_txt = "[Action]\nWhen = PostTransaction\nExec = /bin/true\n";
        assert!(parse_hook("icons.hook".into(), mask_txt).is_none());
    }
}
