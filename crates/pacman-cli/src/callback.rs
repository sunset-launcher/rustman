//! User prompts, `VerbosePkgLists` tables, color messages, and transaction callbacks (`src/pacman/callback.c`).

use std::io::{self, BufRead, Write};

use alpm_rs::deps::Depend;
use alpm_rs::package::Package;
use alpm_rs::sync::{PackageSource, TransactionPlan};
use alpm_rs::trans::TransCallbacks;

use crate::color::ColorStrings;

pub fn format_mib(bytes: u64) -> String {
    format!("{:.2} MiB", (bytes as f64) / (1024.0 * 1024.0))
}

pub fn format_kib(bytes: u64) -> String {
    format!("{:.2} KiB", (bytes as f64) / 1024.0)
}

pub fn confirm_prompt(
    col: &ColorStrings,
    question: &str,
    default_yes: bool,
    noconfirm: bool,
) -> bool {
    if noconfirm {
        return default_yes;
    }
    let hint = if default_yes { "[Y/n]" } else { "[y/N]" };
    print!("{}{}::{} {question} {hint} ", col.colon, col.title, col.nocolor);
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line).is_err() {
        return default_yes;
    }
    let ans = line.trim().to_ascii_lowercase();
    if ans.is_empty() {
        default_yes
    } else {
        matches!(ans.as_str(), "y" | "yes")
    }
}

pub fn prompt_provider(
    col: &ColorStrings,
    dep: &Depend,
    cands: &[&Package],
    noconfirm: bool,
) -> usize {
    if noconfirm {
        return 0;
    }
    println!(
        "{}{}::{} There are {} providers available for {}:",
        col.colon,
        col.title,
        col.nocolor,
        cands.len(),
        dep
    );
    for (idx, pkg) in cands.iter().enumerate() {
        let repo = pkg.origin_db.as_deref().unwrap_or("sync");
        println!(
            "   {}) {}{repo}{}/{} {}{}{}",
            idx + 1,
            col.repo,
            col.nocolor,
            pkg.name,
            col.version,
            pkg.version,
            col.nocolor
        );
    }
    print!("\nEnter a number (default=1): ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    if io::stdin().lock().read_line(&mut line).is_ok() {
        if let Ok(n) = line.trim().parse::<usize>() {
            if n >= 1 && n <= cands.len() {
                return n - 1;
            }
        }
    }
    0
}

pub fn print_plan_summary(plan: &TransactionPlan, verbose_lists: bool, col: &ColorStrings) {
    let total = plan.removals.len() + plan.installs.len();
    let mut dl_bytes = 0u64;
    let mut inst_bytes = 0u64;
    let mut rem_bytes = 0u64;

    for r in &plan.removals {
        rem_bytes += r.isize;
    }
    for i in &plan.installs {
        if matches!(i.source, PackageSource::Sync) {
            dl_bytes += i.pkg.size;
        }
        inst_bytes += i.pkg.isize;
        if let Some(old) = &i.old_pkg {
            rem_bytes += old.isize;
        }
    }

    println!();
    if verbose_lists {
        println!(
            "{}Package ({total})               Old Version     New Version     Net Change      Download Size{}",
            col.title, col.nocolor
        );
        println!();
        for r in &plan.removals {
            let name = match &r.origin_db {
                Some(repo) => format!("{repo}/{}", r.name),
                None => r.name.clone(),
            };
            println!(
                "{:<30} {:<15} {:<15} {:>10}      {:>10}",
                name,
                r.version,
                "",
                format!("-{}", format_mib(r.isize)),
                ""
            );
        }
        for i in &plan.installs {
            let name = match &i.pkg.origin_db {
                Some(repo) => format!("{repo}/{}", i.pkg.name),
                None => i.pkg.name.clone(),
            };
            let old_v = i.old_pkg.as_ref().map_or("", |o| o.version.as_str());
            let old_sz = i.old_pkg.as_ref().map_or(0, |o| o.isize) as i64;
            let net = i.pkg.isize as i64 - old_sz;
            let sign = if net < 0 { "-" } else { "" };
            let dl_str = if matches!(i.source, PackageSource::Sync) && i.pkg.size > 0 {
                format_mib(i.pkg.size)
            } else {
                String::new()
            };
            println!(
                "{:<30} {:<15} {:<15} {:>10}      {:>10}",
                name,
                old_v,
                i.pkg.version,
                format!("{sign}{}", format_mib(net.unsigned_abs())),
                dl_str
            );
        }
    } else {
        let mut parts = Vec::new();
        for r in &plan.removals {
            parts.push(format!("{}-{} [removal]", r.name, r.version));
        }
        for i in &plan.installs {
            parts.push(format!("{}-{}", i.pkg.name, i.pkg.version));
        }
        println!("{}Packages ({total}){} {}", col.title, col.nocolor, parts.join("  "));
    }

    println!();
    if dl_bytes > 0 {
        println!("{}Total Download Size:{}   {}", col.title, col.nocolor, format_mib(dl_bytes));
    }
    println!("{}Total Installed Size:{}  {}", col.title, col.nocolor, format_mib(inst_bytes));
    let net = inst_bytes as i64 - rem_bytes as i64;
    let sign = if net < 0 { "-" } else { "" };
    println!(
        "{}Net Upgrade Size:{}      {sign}{}",
        col.title,
        col.nocolor,
        format_mib(net.unsigned_abs())
    );
    println!();
}

pub fn render_dl_progress(chomp: bool, filename: &str, current: u64, total: Option<u64>) {
    let is_tty = unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 };
    if !is_tty {
        return;
    }
    let Some(tot) = total.filter(|&t| t > 0) else {
        return;
    };
    let pct = ((current.min(tot) * 100) / tot) as usize;
    let width = 20usize;
    let filled = (pct * width) / 100;
    let bar = if chomp {
        let mut s = String::with_capacity(width);
        for i in 0..width {
            if i < filled {
                s.push('-');
            } else if i == filled {
                s.push(if pct % 2 == 0 { 'C' } else { 'c' });
            } else if i % 3 == 0 {
                s.push('o');
            } else {
                s.push(' ');
            }
        }
        s
    } else {
        format!("{}{}", "#".repeat(filled), "-".repeat(width - filled))
    };
    print!("\r {filename:<32} [{bar}] {pct:>3}%");
    if current >= tot {
        println!();
    } else {
        let _ = io::stdout().flush();
    }
}

pub struct CliTransCallbacks<'a> {
    pub quiet: bool,
    pub col: &'a ColorStrings,
}

impl TransCallbacks for CliTransCallbacks<'_> {
    fn on_step(&mut self, idx: usize, total: usize, verb: &str, name: &str, ver: &str) {
        if !self.quiet {
            println!("({idx}/{total}) {verb} {name} ({ver})...");
        }
    }

    fn on_hook(&mut self, msg: &str) {
        println!(
            "{}{}::{} {msg}",
            self.col.colon, self.col.title, self.col.nocolor
        );
    }

    fn on_warning(&mut self, msg: &str) {
        eprintln!("{}warning:{} {msg}", self.col.warn, self.col.nocolor);
    }
}
