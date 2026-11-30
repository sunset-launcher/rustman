//! Full `pacman.conf` / `rustman.conf` parser (`src/pacman/conf.c` & `ini.c`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use alpm_rs::db::{db_usage, DbRepo};
use alpm_rs::dload::CleanMethod;
use alpm_rs::signing::{merge_siglevel, siglevel};
use alpm_rs::util::glob_match;

const DEFAULT_CONFIG_PATHS: &[&str] = &["/etc/rustman/rustman.conf", "/etc/pacman.conf"];
const DEFAULT_SUNRISE_MIRROR: &str = "https://sunset-launcher.github.io/rustman/$repo/os/$arch";
const DEFAULT_MIRRORS: &[&str] = &[
    "https://mirror1.artixlinux.org/repos/$repo/os/$arch",
    "https://mirrors.dotsrc.org/artix-linux/repos/$repo/os/$arch",
    "https://artix.unixpeople.org/repos/$repo/os/$arch",
    "https://mirror.clarkson.edu/artix-linux/repos/$repo/os/$arch",
];
const DEFAULT_ARCH_MIRRORS: &[&str] = &[
    "https://geo.mirror.pkgbuild.com/$repo/os/$arch",
    "https://mirrors.kernel.org/archlinux/$repo/os/$arch",
    "https://mirror.rackspace.com/archlinux/$repo/os/$arch",
    "https://fastly.mirror.pkgbuild.com/$repo/os/$arch",
];

#[derive(Clone, Debug, Default)]
pub struct ConfigOverrides {
    pub root_dir: Option<PathBuf>,
    pub sysroot: Option<PathBuf>,
    pub db_path: Option<PathBuf>,
    pub cache_dirs: Vec<PathBuf>,
    pub hook_dirs: Vec<PathBuf>,
    pub gpg_dir: Option<PathBuf>,
    pub log_file: Option<PathBuf>,
    pub arch: Option<String>,
    pub color: Option<bool>,
    pub ignore_pkgs: Vec<String>,
    pub ignore_groups: Vec<String>,
    pub disable_dl_timeout: bool,
}

#[derive(Clone, Debug)]
pub struct RepoSection {
    pub name: String,
    pub raw_servers: Vec<String>,
    pub raw_cache_servers: Vec<String>,
    pub servers: Vec<String>,
    pub cache_servers: Vec<String>,
    pub siglevel: u32,
    pub siglevel_mask: u32,
    pub usage: u32,
}

#[derive(Clone, Debug)]
pub struct PacmanConfig {
    pub root_dir: PathBuf,
    pub sysroot: Option<PathBuf>,
    pub db_path: PathBuf,
    pub cache_dirs: Vec<PathBuf>,
    pub hook_dirs: Vec<PathBuf>,
    pub gpg_dir: PathBuf,
    pub log_file: PathBuf,
    pub architectures: Vec<String>,
    pub init_system: Option<String>,
    pub assume_installed: Vec<String>,
    pub hold_pkg: Vec<String>,
    pub ignore_pkg: Vec<String>,
    pub ignore_group: Vec<String>,
    pub no_upgrade: Vec<String>,
    pub no_extract: Vec<String>,
    pub xfer_command: Option<String>,
    pub usesyslog: bool,
    pub color: bool,
    pub checkspace: bool,
    pub verbose_pkg_lists: bool,
    pub disable_dl_timeout: bool,
    pub chomp: bool,
    pub noprogressbar: bool,
    pub parallel_downloads: usize,
    pub clean_method: CleanMethod,
    pub siglevel: u32,
    pub siglevel_mask: u32,
    pub local_file_siglevel: u32,
    pub local_file_siglevel_mask: u32,
    pub remote_file_siglevel: u32,
    pub remote_file_siglevel_mask: u32,
    pub repos: Vec<RepoSection>,
}

impl Default for PacmanConfig {
    fn default() -> Self {
        Self {
            root_dir: PathBuf::from("/"),
            sysroot: None,
            db_path: PathBuf::from("/var/lib/pacman"),
            cache_dirs: vec![PathBuf::from("/var/cache/pacman/pkg")],
            hook_dirs: vec![PathBuf::from("/etc/pacman.d/hooks")],
            gpg_dir: PathBuf::from("/etc/pacman.d/gnupg"),
            log_file: PathBuf::from("/var/log/rustman.log"),
            architectures: vec![std::env::consts::ARCH.to_string()],
            init_system: Some("sinit".into()),
            assume_installed: vec![
                "init".into(),
                "systemd".into(),
                "systemd-libs".into(),
                "libsystemd".into(),
                "systemd-sysvcompat".into(),
                "init-logind".into(),
                "svc-manager".into(),
                "init-rc".into(),
            ],
            hold_pkg: vec![
                "rustman".into(),
                "sinit".into(),
                "sunrise-init".into(),
                "glibc".into(),
            ],
            ignore_pkg: vec![
                "systemd".into(),
                "systemd-libs".into(),
                "systemd-sysvcompat".into(),
                "systemd-ukify".into(),
                "systemd-resolvconf".into(),
            ],
            ignore_group: Vec::new(),
            no_upgrade: Vec::new(),
            no_extract: Vec::new(),
            xfer_command: None,
            usesyslog: false,
            color: false,
            checkspace: true,
            verbose_pkg_lists: false,
            disable_dl_timeout: false,
            chomp: false,
            noprogressbar: false,
            parallel_downloads: 5,
            clean_method: CleanMethod {
                keep_installed: true,
                keep_current: false,
            },
            siglevel: siglevel::DEFAULT_OPTIONS,
            siglevel_mask: 0,
            local_file_siglevel: siglevel::USE_DEFAULT,
            local_file_siglevel_mask: 0,
            remote_file_siglevel: siglevel::USE_DEFAULT,
            remote_file_siglevel_mask: 0,
            repos: Vec::new(),
        }
    }
}

pub fn expand_server(tpl: &str, repo: &str, arch: &str) -> String {
    tpl.replace("$repo", repo).replace("$arch", arch)
}

fn join_root(root: &Path, path: &Path) -> PathBuf {
    if root == Path::new("/") {
        path.to_path_buf()
    } else {
        let rel = path.strip_prefix("/").unwrap_or(path);
        root.join(rel)
    }
}

fn expand_include_paths(pattern: &str, root: &Path, conf_dir: Option<&Path>) -> Vec<PathBuf> {
    let resolved = if Path::new(pattern).is_absolute() {
        let under_root = join_root(root, Path::new(pattern));
        if under_root.exists()
            || (root != Path::new("/")
                && Path::new(pattern)
                    .parent()
                    .is_some_and(|p| join_root(root, p).exists()))
        {
            under_root
        } else if Path::new(pattern).exists() {
            PathBuf::from(pattern)
        } else if let (Some(cdir), Some(fname)) = (conf_dir, Path::new(pattern).file_name()) {
            let sibling = cdir.join(fname);
            if sibling.exists() {
                sibling
            } else {
                PathBuf::from(pattern)
            }
        } else {
            PathBuf::from(pattern)
        }
    } else {
        PathBuf::from(pattern)
    };
    let s = resolved.to_string_lossy();
    if !s.contains('*') && !s.contains('?') {
        return vec![resolved];
    }
    let Some(parent) = resolved.parent() else {
        return Vec::new();
    };
    let Some(pat) = resolved.file_name().and_then(|n| n.to_str()) else {
        return Vec::new();
    };
    let mut matches: Vec<PathBuf> = fs::read_dir(parent)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            glob_match(pat, &name).then(|| e.path())
        })
        .collect();
    matches.sort();
    matches
}

fn parse_siglevel(values: &[&str], storage: &mut u32, storage_mask: &mut u32) -> io::Result<()> {
    let mut level = *storage;
    let mut mask = *storage_mask;

    for &original in values {
        let (pkg, db, val) = if let Some(rest) = original.strip_prefix("Package") {
            (true, false, rest)
        } else if let Some(rest) = original.strip_prefix("Database") {
            (false, true, rest)
        } else {
            (true, true, original)
        };
        match val {
            "Never" => {
                if pkg {
                    level &= !siglevel::PACKAGE;
                    mask |= siglevel::PACKAGE;
                }
                if db {
                    level &= !siglevel::DATABASE;
                    mask |= siglevel::DATABASE;
                }
            }
            "Optional" => {
                if pkg {
                    level |= siglevel::PACKAGE | siglevel::PACKAGE_OPTIONAL;
                    mask |= siglevel::PACKAGE | siglevel::PACKAGE_OPTIONAL;
                }
                if db {
                    level |= siglevel::DATABASE | siglevel::DATABASE_OPTIONAL;
                    mask |= siglevel::DATABASE | siglevel::DATABASE_OPTIONAL;
                }
            }
            "Required" => {
                if pkg {
                    level = (level | siglevel::PACKAGE) & !siglevel::PACKAGE_OPTIONAL;
                    mask |= siglevel::PACKAGE | siglevel::PACKAGE_OPTIONAL;
                }
                if db {
                    level = (level | siglevel::DATABASE) & !siglevel::DATABASE_OPTIONAL;
                    mask |= siglevel::DATABASE | siglevel::DATABASE_OPTIONAL;
                }
            }
            "TrustedOnly" => {
                if pkg {
                    level &= !(siglevel::PACKAGE_MARGINAL_OK | siglevel::PACKAGE_UNKNOWN_OK);
                    mask |= siglevel::PACKAGE_MARGINAL_OK | siglevel::PACKAGE_UNKNOWN_OK;
                }
                if db {
                    level &= !(siglevel::DATABASE_MARGINAL_OK | siglevel::DATABASE_UNKNOWN_OK);
                    mask |= siglevel::DATABASE_MARGINAL_OK | siglevel::DATABASE_UNKNOWN_OK;
                }
            }
            "TrustAll" => {
                if pkg {
                    level |= siglevel::PACKAGE_MARGINAL_OK | siglevel::PACKAGE_UNKNOWN_OK;
                    mask |= siglevel::PACKAGE_MARGINAL_OK | siglevel::PACKAGE_UNKNOWN_OK;
                }
                if db {
                    level |= siglevel::DATABASE_MARGINAL_OK | siglevel::DATABASE_UNKNOWN_OK;
                    mask |= siglevel::DATABASE_MARGINAL_OK | siglevel::DATABASE_UNKNOWN_OK;
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid SigLevel value: {original}"),
                ));
            }
        }
        level &= !siglevel::USE_DEFAULT;
    }

    *storage = level;
    *storage_mask = mask;
    Ok(())
}

fn parse_usage(values: &[&str]) -> io::Result<u32> {
    let mut usage = 0u32;
    for &v in values {
        match v {
            "Sync" => usage |= db_usage::SYNC,
            "Search" => usage |= db_usage::SEARCH,
            "Install" => usage |= db_usage::INSTALL,
            "Upgrade" => usage |= db_usage::UPGRADE,
            "All" => usage |= db_usage::ALL,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("invalid Usage value: {v}"),
                ));
            }
        }
    }
    Ok(usage)
}

impl PacmanConfig {
    pub fn load(explicit_conf: Option<&Path>, ov: &ConfigOverrides) -> io::Result<Self> {
        let root_guess = ov
            .sysroot
            .clone()
            .or_else(|| ov.root_dir.clone())
            .unwrap_or_else(|| PathBuf::from("/"));

        let mut cfg = PacmanConfig {
            architectures: Vec::new(),
            cache_dirs: Vec::new(),
            hook_dirs: Vec::new(),
            init_system: None,
            assume_installed: Vec::new(),
            hold_pkg: Vec::new(),
            ignore_pkg: Vec::new(),
            checkspace: false,
            parallel_downloads: 1,
            ..Default::default()
        };
        let mut explicit_root: Option<PathBuf> = None;
        let mut raw_db = PathBuf::from("/var/lib/pacman");
        let mut raw_gpg = PathBuf::from("/etc/pacman.d/gnupg");
        let mut raw_log = PathBuf::from("/var/log/rustman.log");
        let mut clean_methods: Vec<String> = Vec::new();
        let mut explicit_color = false;

        let conf_path = if let Some(p) = explicit_conf {
            Some(p.to_path_buf())
        } else {
            DEFAULT_CONFIG_PATHS
                .iter()
                .map(|p| join_root(&root_guess, Path::new(p)))
                .find(|p| p.is_file())
                .or_else(|| {
                    DEFAULT_CONFIG_PATHS
                        .iter()
                        .map(PathBuf::from)
                        .find(|p| p.is_file())
                })
        };

        if let Some(path) = conf_path {
            let conf_dir = path.parent().map(Path::to_path_buf);
            let text = fs::read_to_string(&path)?;
            parse_conf_str(
                &text,
                &root_guess,
                conf_dir.as_deref(),
                &mut cfg,
                &mut explicit_root,
                &mut raw_db,
                &mut raw_gpg,
                &mut raw_log,
                &mut clean_methods,
                &mut explicit_color,
                0,
            )?;
        } else {
            // Built-in defaults when no config file exists: Sunrise + Artix Linux repos + sinit
            let def = PacmanConfig::default();
            cfg.init_system = def.init_system;
            cfg.assume_installed = def.assume_installed;
            cfg.hold_pkg = def.hold_pkg;
            cfg.ignore_pkg = def.ignore_pkg;
            cfg.checkspace = def.checkspace;
            cfg.parallel_downloads = def.parallel_downloads;
            cfg.repos.push(RepoSection {
                name: "sunrise".to_string(),
                raw_servers: vec![DEFAULT_SUNRISE_MIRROR.to_string()],
                raw_cache_servers: Vec::new(),
                servers: Vec::new(),
                cache_servers: Vec::new(),
                siglevel: siglevel::USE_DEFAULT,
                siglevel_mask: 0,
                usage: db_usage::ALL,
            });
            for r in ["system", "world", "galaxy"] {
                cfg.repos.push(RepoSection {
                    name: r.to_string(),
                    raw_servers: DEFAULT_MIRRORS.iter().map(|s| (*s).to_string()).collect(),
                    raw_cache_servers: Vec::new(),
                    servers: Vec::new(),
                    cache_servers: Vec::new(),
                    siglevel: siglevel::USE_DEFAULT,
                    siglevel_mask: 0,
                    usage: db_usage::ALL,
                });
            }
            cfg.repos.push(RepoSection {
                name: "extra".to_string(),
                raw_servers: DEFAULT_ARCH_MIRRORS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect(),
                raw_cache_servers: Vec::new(),
                servers: Vec::new(),
                cache_servers: Vec::new(),
                siglevel: siglevel::USE_DEFAULT,
                siglevel_mask: 0,
                usage: db_usage::ALL,
            });
        }

        if let Some(a) = &ov.arch {
            cfg.architectures = vec![a.clone()];
        }
        if cfg.architectures.is_empty()
            || cfg.architectures.iter().any(|a| a == "auto")
        {
            let mut arches: Vec<String> = cfg
                .architectures
                .into_iter()
                .filter(|a| a != "auto")
                .collect();
            let host = std::env::consts::ARCH.to_string();
            if !arches.contains(&host) {
                arches.insert(0, host);
            }
            cfg.architectures = arches;
        }

        if let Some(c) = ov.color {
            cfg.color = c;
        } else if explicit_color {
            cfg.color = unsafe { libc::isatty(libc::STDOUT_FILENO) == 1 };
        }
        if ov.disable_dl_timeout {
            cfg.disable_dl_timeout = true;
        }
        cfg.ignore_pkg.extend(ov.ignore_pkgs.iter().cloned());
        cfg.ignore_group.extend(ov.ignore_groups.iter().cloned());

        if !clean_methods.is_empty() {
            cfg.clean_method = CleanMethod::default();
            for m in &clean_methods {
                match m.as_str() {
                    "KeepInstalled" => cfg.clean_method.keep_installed = true,
                    "KeepCurrent" => cfg.clean_method.keep_current = true,
                    other => {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("invalid CleanMethod: {other}"),
                        ));
                    }
                }
            }
        }

        cfg.sysroot = ov.sysroot.clone();
        cfg.root_dir = ov
            .root_dir
            .clone()
            .or(ov.sysroot.clone())
            .or(explicit_root)
            .unwrap_or_else(|| PathBuf::from("/"));

        cfg.db_path = ov
            .db_path
            .clone()
            .unwrap_or_else(|| join_root(&cfg.root_dir, &raw_db));
        cfg.gpg_dir = ov
            .gpg_dir
            .clone()
            .unwrap_or_else(|| join_root(&cfg.root_dir, &raw_gpg));
        cfg.log_file = ov
            .log_file
            .clone()
            .unwrap_or_else(|| join_root(&cfg.root_dir, &raw_log));

        if !ov.cache_dirs.is_empty() {
            cfg.cache_dirs = ov.cache_dirs.clone();
        } else if cfg.cache_dirs.is_empty() {
            cfg.cache_dirs = vec![join_root(&cfg.root_dir, Path::new("/var/cache/pacman/pkg"))];
        } else {
            cfg.cache_dirs = cfg
                .cache_dirs
                .iter()
                .map(|p| join_root(&cfg.root_dir, p))
                .collect();
        }

        if !ov.hook_dirs.is_empty() {
            cfg.hook_dirs = ov.hook_dirs.clone();
        } else if cfg.hook_dirs.is_empty() {
            cfg.hook_dirs = vec![join_root(&cfg.root_dir, Path::new("/etc/pacman.d/hooks"))];
        } else {
            cfg.hook_dirs = cfg
                .hook_dirs
                .iter()
                .map(|p| join_root(&cfg.root_dir, p))
                .collect();
        }

        if cfg.local_file_siglevel & siglevel::USE_DEFAULT != 0 {
            cfg.local_file_siglevel = cfg.siglevel;
        } else {
            cfg.local_file_siglevel = merge_siglevel(
                cfg.siglevel,
                cfg.local_file_siglevel,
                cfg.local_file_siglevel_mask,
            );
        }
        if cfg.remote_file_siglevel & siglevel::USE_DEFAULT != 0 {
            cfg.remote_file_siglevel = cfg.siglevel;
        } else {
            cfg.remote_file_siglevel = merge_siglevel(
                cfg.siglevel,
                cfg.remote_file_siglevel,
                cfg.remote_file_siglevel_mask,
            );
        }

        let arch = cfg
            .architectures
            .first()
            .cloned()
            .unwrap_or_else(|| std::env::consts::ARCH.to_string());
        let global_sig = cfg.siglevel;
        for repo in &mut cfg.repos {
            if repo.siglevel & siglevel::USE_DEFAULT != 0 {
                repo.siglevel = global_sig;
            } else {
                repo.siglevel = merge_siglevel(global_sig, repo.siglevel, repo.siglevel_mask);
            }
            repo.servers = repo
                .raw_servers
                .iter()
                .map(|s| expand_server(s, &repo.name, &arch))
                .collect();
            repo.cache_servers = repo
                .raw_cache_servers
                .iter()
                .map(|s| expand_server(s, &repo.name, &arch))
                .collect();
        }

        Ok(cfg)
    }

    pub fn sync_dir(&self) -> PathBuf {
        self.db_path.join("sync")
    }

    pub fn local_dir(&self) -> PathBuf {
        self.db_path.join("local")
    }

    pub fn db_repos(&self) -> Vec<DbRepo> {
        self.repos
            .iter()
            .map(|r| DbRepo {
                name: r.name.clone(),
                servers: r.servers.clone(),
                cache_servers: r.cache_servers.clone(),
                siglevel: r.siglevel,
                usage: r.usage,
            })
            .collect()
    }
}

#[allow(clippy::too_many_arguments)]
fn parse_conf_str(
    text: &str,
    root: &Path,
    conf_dir: Option<&Path>,
    cfg: &mut PacmanConfig,
    explicit_root: &mut Option<PathBuf>,
    db_path: &mut PathBuf,
    gpg_dir: &mut PathBuf,
    log_file: &mut PathBuf,
    clean_methods: &mut Vec<String>,
    explicit_color: &mut bool,
    depth: usize,
) -> io::Result<()> {
    if depth > 8 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "config Include recursion too deep",
        ));
    }
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() >= 3 {
            section = line[1..line.len() - 1].trim().to_string();
            if section != "options" && !cfg.repos.iter().any(|r| r.name == section) {
                cfg.repos.push(RepoSection {
                    name: section.clone(),
                    raw_servers: Vec::new(),
                    raw_cache_servers: Vec::new(),
                    servers: Vec::new(),
                    cache_servers: Vec::new(),
                    siglevel: siglevel::USE_DEFAULT,
                    siglevel_mask: 0,
                    usage: db_usage::ALL,
                });
            }
            continue;
        }
        let (key, val) = match line.split_once('=') {
            Some((k, v)) => (k.trim(), v.trim()),
            None => (line, ""),
        };

        if section == "options" || section.is_empty() {
            match key {
                "RootDir" if !val.is_empty() => *explicit_root = Some(PathBuf::from(val)),
                "DBPath" if !val.is_empty() => *db_path = PathBuf::from(val),
                "GPGDir" if !val.is_empty() => *gpg_dir = PathBuf::from(val),
                "LogFile" if !val.is_empty() => *log_file = PathBuf::from(val),
                "CacheDir" => {
                    cfg.cache_dirs
                        .extend(val.split_whitespace().map(PathBuf::from));
                }
                "HookDir" => {
                    cfg.hook_dirs
                        .extend(val.split_whitespace().map(PathBuf::from));
                }
                "Architecture" => {
                    cfg.architectures
                        .extend(val.split_whitespace().map(String::from));
                }
                "InitSystem" if !val.is_empty() => {
                    cfg.init_system = if val == "none" {
                        None
                    } else {
                        Some(val.to_string())
                    };
                }
                "AssumeInstalled" => {
                    cfg.assume_installed
                        .extend(val.split_whitespace().map(String::from));
                }
                "HoldPkg" => cfg.hold_pkg = val.split_whitespace().map(String::from).collect(),
                "IgnorePkg" => cfg
                    .ignore_pkg
                    .extend(val.split_whitespace().map(String::from)),
                "IgnoreGroup" => cfg
                    .ignore_group
                    .extend(val.split_whitespace().map(String::from)),
                "NoUpgrade" => cfg
                    .no_upgrade
                    .extend(val.split_whitespace().map(String::from)),
                "NoExtract" => cfg
                    .no_extract
                    .extend(val.split_whitespace().map(String::from)),
                "XferCommand" if !val.is_empty() => cfg.xfer_command = Some(val.to_string()),
                "UseSyslog" => cfg.usesyslog = true,
                "Color" => *explicit_color = true,
                "CheckSpace" => cfg.checkspace = true,
                "VerbosePkgLists" => cfg.verbose_pkg_lists = true,
                "DisableDownloadTimeout" => cfg.disable_dl_timeout = true,
                "ILoveCandy" => cfg.chomp = true,
                "NoProgressBar" => cfg.noprogressbar = true,
                "ParallelDownloads" => {
                    let n: usize = val.parse().map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            format!("invalid ParallelDownloads: {val}"),
                        )
                    })?;
                    if n == 0 {
                        return Err(io::Error::new(
                            io::ErrorKind::InvalidData,
                            "ParallelDownloads must be >= 1",
                        ));
                    }
                    cfg.parallel_downloads = n;
                }
                "CleanMethod" => {
                    clean_methods.extend(val.split_whitespace().map(String::from));
                }
                "SigLevel" => {
                    let vals: Vec<&str> = val.split_whitespace().collect();
                    parse_siglevel(&vals, &mut cfg.siglevel, &mut cfg.siglevel_mask)?;
                }
                "LocalFileSigLevel" => {
                    let vals: Vec<&str> = val.split_whitespace().collect();
                    parse_siglevel(
                        &vals,
                        &mut cfg.local_file_siglevel,
                        &mut cfg.local_file_siglevel_mask,
                    )?;
                }
                "RemoteFileSigLevel" => {
                    let vals: Vec<&str> = val.split_whitespace().collect();
                    parse_siglevel(
                        &vals,
                        &mut cfg.remote_file_siglevel,
                        &mut cfg.remote_file_siglevel_mask,
                    )?;
                }
                "Include" if !val.is_empty() => {
                    for inc in expand_include_paths(val, root, conf_dir) {
                        if let Ok(sub) = fs::read_to_string(&inc) {
                            parse_conf_str(
                                &sub,
                                root,
                                inc.parent(),
                                cfg,
                                explicit_root,
                                db_path,
                                gpg_dir,
                                log_file,
                                clean_methods,
                                explicit_color,
                                depth + 1,
                            )?;
                        }
                    }
                }
                _ => {}
            }
        } else if let Some(repo) = cfg.repos.iter_mut().find(|r| r.name == section) {
            match key {
                "Server" if !val.is_empty() => repo.raw_servers.push(val.to_string()),
                "CacheServer" if !val.is_empty() => repo.raw_cache_servers.push(val.to_string()),
                "SigLevel" => {
                    let vals: Vec<&str> = val.split_whitespace().collect();
                    parse_siglevel(&vals, &mut repo.siglevel, &mut repo.siglevel_mask)?;
                }
                "Usage" => {
                    let vals: Vec<&str> = val.split_whitespace().collect();
                    repo.usage = parse_usage(&vals)?;
                }
                "Include" if !val.is_empty() => {
                    for inc in expand_include_paths(val, root, conf_dir) {
                        if let Ok(sub) = fs::read_to_string(&inc) {
                            parse_include_repo(&sub, repo)?;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

fn parse_include_repo(text: &str, repo: &mut RepoSection) -> io::Result<()> {
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim();
            if val.is_empty() {
                continue;
            }
            match key {
                "Server" => repo.raw_servers.push(val.to_string()),
                "CacheServer" => repo.raw_cache_servers.push(val.to_string()),
                _ => {}
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_arch_repos_and_sunrise_sinit() {
        let dir = std::env::temp_dir().join(format!("rustman-sinit-cfg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let ov = ConfigOverrides {
            root_dir: Some(dir.clone()),
            ..Default::default()
        };
        let cfg = PacmanConfig::load(None, &ov).unwrap();
        assert_eq!(cfg.init_system.as_deref(), Some("sinit"));
        assert!(cfg.hold_pkg.contains(&"sinit".to_string()));
        assert!(cfg.ignore_pkg.contains(&"systemd".to_string()));
        assert!(cfg.assume_installed.contains(&"systemd".to_string()));
        assert!(cfg.assume_installed.contains(&"init-logind".to_string()));
        assert_eq!(cfg.repos.len(), 5);
        assert_eq!(cfg.repos[0].name, "sunrise");
        assert_eq!(cfg.repos[1].name, "system");
        assert_eq!(cfg.repos[2].name, "world");
        assert_eq!(cfg.repos[3].name, "galaxy");
        assert_eq!(cfg.repos[4].name, "extra");
        assert!(cfg.repos[1].servers[0].contains("system/os/"));
        assert!(cfg.repos[4].servers[0].contains("extra/os/"));

        let _ = fs::remove_dir_all(&dir);
    }
}
