//! Parallel HTTP/HTTPS/file:// downloader with `.part` resume, `If-Modified-Since`, `XferCommand`, and `.sig` fetching (`lib/libalpm/dload.c`).

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::be_local::LocalDb;
use crate::be_package::pkg_load;
use crate::db::{db_usage, DbRepo};
use crate::error::{AlpmError, Errno, Result};
use crate::package::Package;
use crate::signing::siglevel;
use crate::util::{md5_file, sha256_file, wordsplit};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DownloadStatus {
    Downloaded,
    Cached,
    NotModified,
}

#[derive(Clone, Debug)]
pub struct DownloadConfig {
    pub parallel_downloads: usize,
    pub disable_dl_timeout: bool,
    pub xfer_command: Option<String>,
    pub user_agent: String,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            parallel_downloads: 1,
            disable_dl_timeout: false,
            xfer_command: None,
            user_agent: format!("rustman/{} (linux) alpm-rs", env!("CARGO_PKG_VERSION")),
        }
    }
}

pub type ProgressCb<'a> = &'a (dyn Fn(&str, u64, Option<u64>) + Send + Sync);

fn build_url(base: &str, filename: &str) -> String {
    format!("{}/{}", base.trim_end_matches('/'), filename)
}

fn http_date(epoch: u64) -> String {
    let t = epoch as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe {
        if libc::gmtime_r(&t, &mut tm).is_null() {
            return String::new();
        }
    }
    let mut buf = [0u8; 64];
    let fmt = c"%a, %d %b %Y %H:%M:%S GMT";
    let len = unsafe {
        libc::strftime(
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            fmt.as_ptr(),
            &tm,
        )
    };
    if len == 0 {
        String::new()
    } else {
        String::from_utf8_lossy(&buf[..len]).into_owned()
    }
}

fn run_xfer_command(tpl: &str, url: &str, dest: &Path) -> Result<()> {
    let part = PathBuf::from(format!("{}.part", dest.display()));
    let cmd_str = tpl
        .replace("%u", url)
        .replace("%o", &part.to_string_lossy());
    let parts = wordsplit(&cmd_str).ok_or_else(|| {
        AlpmError::with_detail(Errno::ExternalDownload, "invalid XferCommand quoting")
    })?;
    if parts.is_empty() {
        return Err(AlpmError::with_detail(
            Errno::ExternalDownload,
            "empty XferCommand",
        ));
    }
    let st = Command::new(&parts[0])
        .args(&parts[1..])
        .status()
        .map_err(|e| AlpmError::with_detail(Errno::ExternalDownload, e.to_string()))?;
    if !st.success() {
        let _ = fs::remove_file(&part);
        return Err(AlpmError::with_detail(
            Errno::ExternalDownload,
            format!("XferCommand exited with status {}", st),
        ));
    }
    if part.exists() {
        fs::rename(&part, dest)?;
    }
    Ok(())
}

pub fn download_one(
    servers: &[String],
    filename: &str,
    dest: &Path,
    expected_size: Option<u64>,
    force: bool,
    dl_cfg: &DownloadConfig,
    progress: Option<ProgressCb<'_>>,
) -> Result<DownloadStatus> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }

    let if_mod_since = if !force && dest.is_file() {
        dest.metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| http_date(d.as_secs()))
            .filter(|s| !s.is_empty())
    } else {
        None
    };

    let part = PathBuf::from(format!("{}.part", dest.display()));
    let mut last_err: Option<AlpmError> = None;

    for server in servers {
        let url = build_url(server, filename);

        if let Some(xfer) = &dl_cfg.xfer_command {
            match run_xfer_command(xfer, &url, dest) {
                Ok(()) => return Ok(DownloadStatus::Downloaded),
                Err(e) => {
                    last_err = Some(e);
                    continue;
                }
            }
        }

        if let Some(local_path) = url.strip_prefix("file://") {
            let src = Path::new(local_path);
            match File::open(src) {
                Ok(mut f) => {
                    let total = f.metadata().ok().map(|m| m.len()).or(expected_size);
                    let mut out = File::create(&part)?;
                    let mut buf = [0u8; 32 * 1024];
                    let mut written = 0u64;
                    loop {
                        let n = f.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        out.write_all(&buf[..n])?;
                        written += n as u64;
                        if let Some(cb) = progress {
                            cb(filename, written, total);
                        }
                    }
                    out.flush()?;
                    fs::rename(&part, dest)?;
                    return Ok(DownloadStatus::Downloaded);
                }
                Err(e) => {
                    last_err = Some(AlpmError::with_detail(Errno::Retrieve, format!("{url}: {e}")));
                    continue;
                }
            }
        }

        let mut builder = ureq::AgentBuilder::new().user_agent(&dl_cfg.user_agent);
        if !dl_cfg.disable_dl_timeout {
            builder = builder
                .timeout_connect(Duration::from_secs(15))
                .timeout_read(Duration::from_secs(120));
        }
        let agent = builder.build();

        let existing_part_len = if part.is_file() {
            part.metadata().map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };

        let mut req = agent.get(&url);
        if existing_part_len > 0 {
            req = req.set("Range", &format!("bytes={existing_part_len}-"));
        } else if let Some(ims) = &if_mod_since {
            req = req.set("If-Modified-Since", ims);
        }

        match req.call() {
            Ok(resp) => {
                if resp.status() == 304 {
                    return Ok(DownloadStatus::NotModified);
                }
                let is_partial = resp.status() == 206 && existing_part_len > 0;
                let content_len = resp
                    .header("Content-Length")
                    .and_then(|s| s.parse::<u64>().ok());
                let total = content_len
                    .map(|cl| if is_partial { cl + existing_part_len } else { cl })
                    .or(expected_size);

                let mut out = if is_partial {
                    OpenOptions::new().append(true).open(&part)?
                } else {
                    File::create(&part)?
                };
                let mut written = if is_partial { existing_part_len } else { 0 };
                let mut reader = resp.into_reader();
                let mut buf = [0u8; 32 * 1024];
                let mut io_err = None;
                loop {
                    match reader.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            out.write_all(&buf[..n])?;
                            written += n as u64;
                            if let Some(cb) = progress {
                                cb(filename, written, total);
                            }
                        }
                        Err(e) => {
                            io_err = Some(e);
                            break;
                        }
                    }
                }
                if let Some(e) = io_err {
                    last_err = Some(AlpmError::with_detail(
                        Errno::Libcurl,
                        format!("{url}: {e}"),
                    ));
                    continue;
                }
                out.flush()?;
                fs::rename(&part, dest)?;
                return Ok(DownloadStatus::Downloaded);
            }
            Err(ureq::Error::Status(304, _)) => {
                return Ok(DownloadStatus::NotModified);
            }
            Err(e) => {
                last_err = Some(AlpmError::with_detail(
                    Errno::Retrieve,
                    format!("{url}: {e}"),
                ));
            }
        }
    }

    Err(last_err.unwrap_or_else(|| {
        AlpmError::with_detail(Errno::ServerNone, format!("no mirror available for {filename}"))
    }))
}

pub fn sync_databases(
    sync_dir: &Path,
    repos: &[DbRepo],
    ext: &str,
    force: bool,
    dl_cfg: &DownloadConfig,
    progress: Option<ProgressCb<'_>>,
) -> Result<Vec<(String, DownloadStatus)>> {
    fs::create_dir_all(sync_dir)?;
    let sync_repos: Vec<&DbRepo> = repos
        .iter()
        .filter(|r| r.usage & db_usage::SYNC != 0)
        .collect();

    for r in &sync_repos {
        if r.servers.is_empty() && r.cache_servers.is_empty() {
            return Err(AlpmError::with_detail(
                Errno::ServerNone,
                format!("no servers configured for repository '{}'", r.name),
            ));
        }
    }

    let workers = dl_cfg.parallel_downloads.max(1).min(sync_repos.len().max(1));
    let next_idx = Mutex::new(0usize);
    let results: Mutex<Vec<(String, DownloadStatus)>> = Mutex::new(Vec::new());
    let first_err: Mutex<Option<AlpmError>> = Mutex::new(None);

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let idx = {
                    let mut g = next_idx.lock().unwrap();
                    if *g >= sync_repos.len() || first_err.lock().unwrap().is_some() {
                        return;
                    }
                    let cur = *g;
                    *g += 1;
                    cur
                };
                let repo = sync_repos[idx];
                let mut urls = repo.cache_servers.clone();
                urls.extend(repo.servers.iter().cloned());
                let filename = format!("{}{}", repo.name, ext);
                let dest = sync_dir.join(&filename);
                match download_one(&urls, &filename, &dest, None, force, dl_cfg, progress) {
                    Ok(st) => {
                        if repo.siglevel & siglevel::DATABASE != 0 {
                            let sig_name = format!("{filename}.sig");
                            let sig_dest = sync_dir.join(&sig_name);
                            let sig_res =
                                download_one(&urls, &sig_name, &sig_dest, None, force, dl_cfg, None);
                            if sig_res.is_err() && repo.siglevel & siglevel::DATABASE_OPTIONAL == 0
                            {
                                let _ = fs::remove_file(&sig_dest);
                                let mut eg = first_err.lock().unwrap();
                                if eg.is_none() {
                                    *eg = Some(AlpmError::with_detail(
                                        Errno::DbInvalidSig,
                                        format!("failed to retrieve signature for {filename}"),
                                    ));
                                }
                                return;
                            }
                        }
                        results.lock().unwrap().push((repo.name.clone(), st));
                    }
                    Err(e) => {
                        let mut eg = first_err.lock().unwrap();
                        if eg.is_none() {
                            *eg = Some(e);
                        }
                    }
                }
            });
        }
    });

    if let Some(e) = first_err.into_inner().unwrap() {
        return Err(e);
    }
    Ok(results.into_inner().unwrap())
}

pub fn verify_package_checksum(path: &Path, pkg: &Package) -> Result<bool> {
    if !pkg.sha256sum.is_empty() {
        let got = sha256_file(path)?;
        return Ok(got.eq_ignore_ascii_case(&pkg.sha256sum));
    }
    if !pkg.md5sum.is_empty() {
        let got = md5_file(path)?;
        return Ok(got.eq_ignore_ascii_case(&pkg.md5sum));
    }
    Ok(true)
}

pub fn find_in_cachedirs(cache_dirs: &[PathBuf], filename: &str) -> Option<PathBuf> {
    cache_dirs
        .iter()
        .map(|d| d.join(filename))
        .find(|p| p.is_file())
}

pub fn ensure_packages_cached(
    cache_dirs: &[PathBuf],
    repos: &[DbRepo],
    pkgs: &[&Package],
    dl_cfg: &DownloadConfig,
    progress: Option<ProgressCb<'_>>,
) -> Result<Vec<(String, PathBuf, DownloadStatus)>> {
    let primary_cache = cache_dirs
        .first()
        .ok_or_else(|| AlpmError::with_detail(Errno::WrongArgs, "no CacheDir configured"))?;
    fs::create_dir_all(primary_cache)?;

    let workers = dl_cfg.parallel_downloads.max(1).min(pkgs.len().max(1));
    let next_idx = Mutex::new(0usize);
    let results: Mutex<Vec<(usize, PathBuf, DownloadStatus)>> = Mutex::new(Vec::new());
    let first_err: Mutex<Option<AlpmError>> = Mutex::new(None);

    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let idx = {
                    let mut g = next_idx.lock().unwrap();
                    if *g >= pkgs.len() || first_err.lock().unwrap().is_some() {
                        return;
                    }
                    let cur = *g;
                    *g += 1;
                    cur
                };
                let pkg = pkgs[idx];
                match ensure_single_package(cache_dirs, primary_cache, repos, pkg, dl_cfg, progress)
                {
                    Ok((path, st)) => results.lock().unwrap().push((idx, path, st)),
                    Err(e) => {
                        let mut eg = first_err.lock().unwrap();
                        if eg.is_none() {
                            *eg = Some(e);
                        }
                    }
                }
            });
        }
    });

    if let Some(e) = first_err.into_inner().unwrap() {
        return Err(e);
    }
    let mut vec = results.into_inner().unwrap();
    vec.sort_by_key(|(i, _, _)| *i);
    Ok(vec
        .into_iter()
        .map(|(i, p, st)| (pkgs[i].name.clone(), p, st))
        .collect())
}

fn ensure_single_package(
    cache_dirs: &[PathBuf],
    primary_cache: &Path,
    repos: &[DbRepo],
    pkg: &Package,
    dl_cfg: &DownloadConfig,
    progress: Option<ProgressCb<'_>>,
) -> Result<(PathBuf, DownloadStatus)> {
    if pkg.filename.is_empty() {
        return Err(AlpmError::with_detail(
            Errno::PkgInvalidName,
            format!("package '{}' has no filename", pkg.name),
        ));
    }

    if let Some(existing) = find_in_cachedirs(cache_dirs, &pkg.filename) {
        if verify_package_checksum(&existing, pkg)? {
            return Ok((existing, DownloadStatus::Cached));
        }
        let _ = fs::remove_file(&existing);
    }

    let repo_name = pkg.origin_db.as_deref().ok_or_else(|| {
        AlpmError::with_detail(Errno::DbNotFound, format!("{}: no source repo", pkg.name))
    })?;
    let repo = repos
        .iter()
        .find(|r| r.name == repo_name)
        .ok_or_else(|| AlpmError::with_detail(Errno::DbNotFound, repo_name))?;

    let mut urls = repo.cache_servers.clone();
    urls.extend(repo.servers.iter().cloned());
    let dest = primary_cache.join(&pkg.filename);
    download_one(
        &urls,
        &pkg.filename,
        &dest,
        (pkg.size > 0).then_some(pkg.size),
        false,
        dl_cfg,
        progress,
    )?;

    if !verify_package_checksum(&dest, pkg)? {
        let _ = fs::remove_file(&dest);
        return Err(AlpmError::with_detail(
            Errno::PkgInvalidChecksum,
            format!("{} failed checksum verification", pkg.filename),
        ));
    }

    Ok((dest, DownloadStatus::Downloaded))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanMethod {
    pub keep_installed: bool,
    pub keep_current: bool,
}

pub fn clean_cache(
    cache_dirs: &[PathBuf],
    local_db: &LocalDb,
    sync_dbs: &[crate::be_sync::SyncDb],
    method: CleanMethod,
    remove_all: bool,
) -> io::Result<(usize, u64)> {
    let mut removed = 0usize;
    let mut freed = 0u64;

    for dir in cache_dirs {
        if !dir.is_dir() {
            continue;
        }
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let keep = if remove_all {
                false
            } else {
                match pkg_load(&path) {
                    Ok(info) => {
                        let inst = method.keep_installed
                            && local_db
                                .get(&info.pkg.name)
                                .is_some_and(|lp| lp.version == info.pkg.version);
                        let cur = method.keep_current
                            && sync_dbs.iter().any(|db| {
                                db.get(&info.pkg.name)
                                    .is_some_and(|sp| sp.version == info.pkg.version)
                            });
                        inst || cur
                    }
                    Err(_) => false,
                }
            };
            if !keep {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                fs::remove_file(&path)?;
                let sig = PathBuf::from(format!("{}.sig", path.display()));
                let _ = fs::remove_file(&sig);
                removed += 1;
                freed += len;
            }
        }
    }
    Ok((removed, freed))
}

#[allow(dead_code)]
fn _epoch_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}
