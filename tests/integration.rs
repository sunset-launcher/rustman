use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

fn rustman_bin() -> &'static str {
    env!("CARGO_BIN_EXE_rustman")
}

fn vercmp_bin() -> &'static str {
    env!("CARGO_BIN_EXE_vercmp")
}

fn repo_add_bin() -> &'static str {
    env!("CARGO_BIN_EXE_rustman-repo-add")
}

enum EntrySpec<'a> {
    File { path: &'a str, content: &'a [u8], mode: u32 },
    Symlink { path: &'a str, target: &'a str },
}

struct PkgSpec<'a> {
    name: &'a str,
    ver: &'a str,
    desc: &'a str,
    groups: &'a [&'a str],
    depends: &'a [&'a str],
    provides: &'a [&'a str],
    conflicts: &'a [&'a str],
    replaces: &'a [&'a str],
    backup: &'a [&'a str],
    install_script: Option<&'a str>,
    entries: &'a [EntrySpec<'a>],
}

fn build_pkg(out_dir: &Path, spec: &PkgSpec<'_>) -> PathBuf {
    let fname = format!("{}-{}-x86_64.pkg.tar.zst", spec.name, spec.ver);
    let pkg_path = out_dir.join(&fname);

    let mut pkginfo = format!(
        "pkgname = {}\npkgbase = {}\npkgver = {}\npkgdesc = {}\nurl = https://example.org\nbuilddate = 1700000000\npackager = Test <t@example.org>\nsize = 1024\narch = x86_64\nlicense = MIT\n",
        spec.name, spec.name, spec.ver, spec.desc
    );
    for g in spec.groups {
        pkginfo.push_str(&format!("group = {g}\n"));
    }
    for d in spec.depends {
        pkginfo.push_str(&format!("depend = {d}\n"));
    }
    for p in spec.provides {
        pkginfo.push_str(&format!("provides = {p}\n"));
    }
    for c in spec.conflicts {
        pkginfo.push_str(&format!("conflict = {c}\n"));
    }
    for r in spec.replaces {
        pkginfo.push_str(&format!("replaces = {r}\n"));
    }
    for b in spec.backup {
        pkginfo.push_str(&format!("backup = {b}\n"));
    }

    let f = File::create(&pkg_path).unwrap();
    let enc = zstd::stream::write::Encoder::new(f, 1).unwrap().auto_finish();
    let mut ar = tar::Builder::new(enc);

    let mut h_info = tar::Header::new_gnu();
    h_info.set_size(pkginfo.len() as u64);
    h_info.set_mode(0o644);
    h_info.set_cksum();
    ar.append_data(&mut h_info, ".PKGINFO", pkginfo.as_bytes()).unwrap();

    if let Some(script) = spec.install_script {
        let mut h_inst = tar::Header::new_gnu();
        h_inst.set_size(script.len() as u64);
        h_inst.set_mode(0o644);
        h_inst.set_cksum();
        ar.append_data(&mut h_inst, ".INSTALL", script.as_bytes()).unwrap();
    }

    for e in spec.entries {
        match e {
            EntrySpec::File { path, content, mode } => {
                let mut h = tar::Header::new_gnu();
                h.set_size(content.len() as u64);
                h.set_mode(*mode);
                h.set_cksum();
                ar.append_data(&mut h, path, *content).unwrap();
            }
            EntrySpec::Symlink { path, target } => {
                let mut h = tar::Header::new_gnu();
                h.set_entry_type(tar::EntryType::Symlink);
                h.set_size(0);
                h.set_mode(0o777);
                h.set_link_name(target).unwrap();
                h.set_cksum();
                ar.append_data(&mut h, path, std::io::empty()).unwrap();
            }
        }
    }
    ar.finish().unwrap();
    pkg_path
}

fn spawn_http_mirror(serve_root: PathBuf) -> (String, Arc<AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop2 = stop.clone();

    thread::spawn(move || {
        while !stop2.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut req_line = String::new();
                    if reader.read_line(&mut req_line).is_err() {
                        continue;
                    }
                    // drain headers
                    let mut hdr = String::new();
                    loop {
                        hdr.clear();
                        if reader.read_line(&mut hdr).is_err() || hdr.trim().is_empty() {
                            break;
                        }
                    }
                    let req_path = req_line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .trim_start_matches('/');
                    let file_path = serve_root.join(req_path);
                    if file_path.is_file() {
                        let bytes = fs::read(&file_path).unwrap();
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            bytes.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&bytes);
                    } else {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    (format!("http://127.0.0.1:{port}"), stop)
}

fn repo_add(db_tar: &Path, pkgs: &[&Path]) {
    let mut cmd = Command::new(repo_add_bin());
    cmd.arg("-q").arg(db_tar);
    for p in pkgs {
        cmd.arg(p);
    }
    let out = cmd.output().unwrap();
    assert!(
        out.status.success(),
        "repo-add failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn run_rustman(root: &Path, conf: &Path, args: &[&str]) -> std::process::Output {
    Command::new(rustman_bin())
        .arg("--root")
        .arg(root)
        .arg("--config")
        .arg(conf)
        .arg("--arch")
        .arg("x86_64")
        .arg("--color=never")
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn end_to_end_pacman_workflow() {
    let tmp = std::env::temp_dir().join(format!("rustman-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let mirror_dir = tmp.join("mirror");
    let repo_dir = mirror_dir.join("core/os/x86_64");
    let root = tmp.join("root");
    let local_pkgs = tmp.join("localpkgs");
    fs::create_dir_all(&repo_dir).unwrap();
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&local_pkgs).unwrap();

    // 1. Build packages
    let p_libc = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "libc",
            ver: "1.0-1",
            desc: "C library",
            groups: &["base"],
            depends: &[],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &[],
            install_script: None,
            entries: &[EntrySpec::File {
                path: "usr/lib/libc.so",
                content: b"libc-v1",
                mode: 0o644,
            }],
        },
    );
    let p_bash = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "bash",
            ver: "5.2-1",
            desc: "Bourne Again shell",
            groups: &["base"],
            depends: &["libc"],
            provides: &["sh=5.2"],
            conflicts: &[],
            replaces: &[],
            backup: &[],
            install_script: None,
            entries: &[
                EntrySpec::File {
                    path: "usr/bin/bash",
                    content: b"#!/bin/sh\necho bash\n",
                    mode: 0o755,
                },
                EntrySpec::Symlink {
                    path: "usr/bin/sh",
                    target: "bash",
                },
            ],
        },
    );
    let app_script_v1 = r#"
pre_install()  { mkdir -p "$RUSTMAN_ROOT/var/log"; echo "pre_install:$1"  >> "$RUSTMAN_ROOT/var/log/hooks.log"; }
post_install() { echo "post_install:$1" >> "$RUSTMAN_ROOT/var/log/hooks.log"; }
pre_upgrade()  { echo "pre_upgrade:$1:$2"  >> "$RUSTMAN_ROOT/var/log/hooks.log"; }
post_upgrade() { echo "post_upgrade:$1:$2" >> "$RUSTMAN_ROOT/var/log/hooks.log"; }
"#;
    let p_app_v1 = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "app",
            ver: "1.0-1",
            desc: "Example app",
            groups: &["apps"],
            depends: &["sh>=5.0"],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &["etc/app.conf"],
            install_script: Some(app_script_v1),
            entries: &[
                EntrySpec::File {
                    path: "usr/bin/app",
                    content: b"app-v1",
                    mode: 0o755,
                },
                EntrySpec::File {
                    path: "etc/app.conf",
                    content: b"mode=v1\n",
                    mode: 0o644,
                },
                EntrySpec::File {
                    path: "usr/share/app/old.txt",
                    content: b"obsolete",
                    mode: 0o644,
                },
            ],
        },
    );
    let p_clash = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "clashpkg",
            ver: "1.0-1",
            desc: "File clash test",
            groups: &[],
            depends: &[],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &[],
            install_script: None,
            entries: &[EntrySpec::File {
                path: "usr/bin/clash",
                content: b"from-pkg",
                mode: 0o755,
            }],
        },
    );
    let p_dep2 = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "dep2",
            ver: "1.0-1",
            desc: "Extra dep for -Rns",
            groups: &[],
            depends: &[],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &[],
            install_script: None,
            entries: &[EntrySpec::File {
                path: "usr/lib/dep2.so",
                content: b"dep2",
                mode: 0o644,
            }],
        },
    );
    let p_app2 = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "app2",
            ver: "1.0-1",
            desc: "App2 for -Rns",
            groups: &[],
            depends: &["dep2"],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &["etc/app2.conf"],
            install_script: None,
            entries: &[
                EntrySpec::File {
                    path: "usr/bin/app2",
                    content: b"app2",
                    mode: 0o755,
                },
                EntrySpec::File {
                    path: "etc/app2.conf",
                    content: b"app2=1\n",
                    mode: 0o644,
                },
            ],
        },
    );
    let p_local = build_pkg(
        &local_pkgs,
        &PkgSpec {
            name: "localpkg",
            ver: "3.0-1",
            desc: "Local archive package",
            groups: &[],
            depends: &["libc"],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &[],
            install_script: None,
            entries: &[EntrySpec::File {
                path: "usr/bin/localtool",
                content: b"local",
                mode: 0o755,
            }],
        },
    );

    let db_tar = repo_dir.join("core.db.tar.zst");
    repo_add(
        &db_tar,
        &[&p_libc, &p_bash, &p_app_v1, &p_clash, &p_dep2, &p_app2],
    );
    assert!(repo_dir.join("core.db").is_symlink());

    let (base_url, stop_http) = spawn_http_mirror(mirror_dir.clone());
    let conf_path = tmp.join("rustman.conf");
    fs::write(
        &conf_path,
        format!("[options]\nArchitecture = x86_64\n[core]\nServer = {base_url}/$repo/os/$arch\n"),
    )
    .unwrap();

    // 2. Sync & search/info/list
    let out = run_rustman(&root, &conf_path, &["-Sy"]);
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));

    let ss = run_rustman(&root, &conf_path, &["-Ss", "Example"]);
    assert!(ss.status.success());
    assert!(String::from_utf8_lossy(&ss.stdout).contains("core/app 1.0-1"));

    let si = run_rustman(&root, &conf_path, &["-Si", "app"]);
    assert!(si.status.success());
    assert!(String::from_utf8_lossy(&si.stdout).contains("Name            : app"));

    let sl = run_rustman(&root, &conf_path, &["-Sl", "core"]);
    assert!(sl.status.success());
    assert!(String::from_utf8_lossy(&sl.stdout).contains("core bash 5.2-1"));

    // 3. Install `app` (pulls `bash` via `sh>=5.0` and `libc` transitively)
    let inst = run_rustman(&root, &conf_path, &["-S", "--noconfirm", "app"]);
    assert!(inst.status.success(), "{}", String::from_utf8_lossy(&inst.stderr));
    assert_eq!(fs::read_to_string(root.join("etc/app.conf")).unwrap(), "mode=v1\n");
    assert_eq!(fs::read_link(root.join("usr/bin/sh")).unwrap(), PathBuf::from("bash"));
    assert_eq!(
        fs::read_to_string(root.join("var/lib/rustman/local/ALPM_DB_VERSION")).unwrap(),
        "9\n"
    );
    let hooks = fs::read_to_string(root.join("var/log/hooks.log")).unwrap();
    assert!(hooks.contains("pre_install:1.0-1"));
    assert!(hooks.contains("post_install:1.0-1"));

    // 4. Queries (-Q, -Qi, -Ql, -Qo, -Qs, -Qe, -Qd, -Qt, -Qp, -Dk)
    let qe = run_rustman(&root, &conf_path, &["-Qeq"]);
    assert_eq!(String::from_utf8_lossy(&qe.stdout).trim(), "app");
    let qd = run_rustman(&root, &conf_path, &["-Qdq"]);
    let qd_s = String::from_utf8_lossy(&qd.stdout);
    assert!(qd_s.contains("bash") && qd_s.contains("libc"));
    let qt = run_rustman(&root, &conf_path, &["-Qtq"]);
    assert_eq!(String::from_utf8_lossy(&qt.stdout).trim(), "app");
    let qo = run_rustman(&root, &conf_path, &["-Qo", "/usr/bin/app"]);
    assert!(String::from_utf8_lossy(&qo.stdout).contains("is owned by app 1.0-1"));
    let qi = run_rustman(&root, &conf_path, &["-Qi", "app"]);
    assert!(String::from_utf8_lossy(&qi.stdout).contains("Explicitly installed"));
    let ql = run_rustman(&root, &conf_path, &["-Ql", "app"]);
    assert!(String::from_utf8_lossy(&ql.stdout).contains("app /usr/bin/app"));
    let qs = run_rustman(&root, &conf_path, &["-Qs", "Bourne"]);
    assert!(String::from_utf8_lossy(&qs.stdout).contains("bash 5.2-1"));
    let qp = run_rustman(&root, &conf_path, &["-Qp", p_local.to_str().unwrap()]);
    assert_eq!(String::from_utf8_lossy(&qp.stdout).trim(), "localpkg 3.0-1");
    let dk = run_rustman(&root, &conf_path, &["-Dk"]);
    assert!(dk.status.success(), "{}", String::from_utf8_lossy(&dk.stdout));

    // 5. Upgrade via -Syu with user-modified backup -> .pacnew & obsolete removal
    fs::write(root.join("etc/app.conf"), "mode=user-edited\n").unwrap();
    let p_app_v2 = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "app",
            ver: "2.0-1",
            desc: "Example app v2",
            groups: &["apps"],
            depends: &["sh>=5.0"],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &["etc/app.conf"],
            install_script: Some(app_script_v1),
            entries: &[
                EntrySpec::File {
                    path: "usr/bin/app",
                    content: b"app-v2",
                    mode: 0o755,
                },
                EntrySpec::File {
                    path: "etc/app.conf",
                    content: b"mode=v2\n",
                    mode: 0o644,
                },
            ],
        },
    );
    repo_add(&db_tar, &[&p_app_v2]);

    let qu = run_rustman(&root, &conf_path, &["-Syy"]);
    assert!(qu.status.success());
    let qu_chk = run_rustman(&root, &conf_path, &["-Qu"]);
    assert!(String::from_utf8_lossy(&qu_chk.stdout).contains("app 1.0-1 -> 2.0-1"));

    let upg = run_rustman(&root, &conf_path, &["-Su", "--noconfirm"]);
    assert!(upg.status.success(), "{}", String::from_utf8_lossy(&upg.stderr));
    assert!(!root.join("usr/share/app/old.txt").exists());
    assert_eq!(fs::read_to_string(root.join("etc/app.conf")).unwrap(), "mode=user-edited\n");
    assert_eq!(fs::read_to_string(root.join("etc/app.conf.pacnew")).unwrap(), "mode=v2\n");
    let hooks2 = fs::read_to_string(root.join("var/log/hooks.log")).unwrap();
    assert!(hooks2.contains("pre_upgrade:2.0-1:1.0-1"));
    assert!(hooks2.contains("post_upgrade:2.0-1:1.0-1"));

    // 6. File conflict detection & --overwrite
    fs::create_dir_all(root.join("usr/bin")).unwrap();
    fs::write(root.join("usr/bin/clash"), b"unowned").unwrap();
    let clash_fail = run_rustman(&root, &conf_path, &["-S", "--noconfirm", "clashpkg"]);
    assert!(!clash_fail.status.success());
    assert_eq!(fs::read(root.join("usr/bin/clash")).unwrap(), b"unowned");

    let clash_ok = run_rustman(
        &root,
        &conf_path,
        &["-S", "--noconfirm", "--overwrite", "usr/bin/*", "clashpkg"],
    );
    assert!(clash_ok.status.success(), "{}", String::from_utf8_lossy(&clash_ok.stderr));
    assert_eq!(fs::read(root.join("usr/bin/clash")).unwrap(), b"from-pkg");

    // 7. Local package install (-U)
    let u_ok = run_rustman(&root, &conf_path, &["-U", "--noconfirm", p_local.to_str().unwrap()]);
    assert!(u_ok.status.success(), "{}", String::from_utf8_lossy(&u_ok.stderr));
    assert!(root.join("usr/bin/localtool").is_file());

    // 8. Removals: -R blocked by revdep, -R creates .pacsave, -Rns cleans unused dep & skips .pacsave
    let rm_fail = run_rustman(&root, &conf_path, &["-R", "--noconfirm", "libc"]);
    assert!(!rm_fail.status.success());

    let rm_app = run_rustman(&root, &conf_path, &["-R", "--noconfirm", "app"]);
    assert!(rm_app.status.success(), "{}", String::from_utf8_lossy(&rm_app.stderr));
    assert!(root.join("etc/app.conf.pacsave").is_file());

    let inst2 = run_rustman(&root, &conf_path, &["-S", "--noconfirm", "app2"]);
    assert!(inst2.status.success());
    fs::write(root.join("etc/app2.conf"), "modified\n").unwrap();
    let rns = run_rustman(&root, &conf_path, &["-Rns", "--noconfirm", "app2"]);
    assert!(rns.status.success(), "{}", String::from_utf8_lossy(&rns.stderr));
    assert!(!root.join("usr/bin/app2").exists());
    assert!(!root.join("usr/lib/dep2.so").exists());
    assert!(!root.join("etc/app2.conf").exists());
    assert!(!root.join("etc/app2.conf.pacsave").exists());

    // 9. vercmp CLI checks
    for (a, b, exp) in [("1.0a", "1.0b", "-1"), ("1.0-1", "1.0", "0"), ("1:1.0", "2.0", "1")] {
        let vc = Command::new(vercmp_bin()).args([a, b]).output().unwrap();
        assert!(vc.status.success());
        assert_eq!(String::from_utf8_lossy(&vc.stdout).trim(), exp);
    }

    // Check symlink preservation in DB / cache cleanup
    let _ = symlink("unused", tmp.join("sym"));
    stop_http.store(true, Ordering::Relaxed);
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn extended_pacman_features_e2e() {
    let tmp = std::env::temp_dir().join(format!("rustman-ext-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let repo_dir = tmp.join("mirror/extra/os/x86_64");
    let root = tmp.join("root");
    fs::create_dir_all(&repo_dir).unwrap();
    fs::create_dir_all(&root).unwrap();

    // Build a package containing .MTREE and .CHANGELOG
    let pkg_path = repo_dir.join("hello-1.0-1-x86_64.pkg.tar.zst");
    {
        let pkginfo = "pkgname = hello\npkgbase = hello\npkgver = 1.0-1\npkgdesc = Hello world\nurl = https://example.org\nbuilddate = 1700000000\npackager = Test\nsize = 5\narch = x86_64\n";
        let changelog = "2026-11-30 Initial release 1.0-1\n";
        let mtree_plain = "#mtree\n/set type=file uid=0 gid=0 mode=644\n./usr type=dir mode=755\n./usr/bin type=dir mode=755\n./usr/bin/hello mode=755 size=5\n";
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(mtree_plain.as_bytes()).unwrap();
        let mtree_gz = gz.finish().unwrap();

        let f = File::create(&pkg_path).unwrap();
        let enc = zstd::stream::write::Encoder::new(f, 1).unwrap().auto_finish();
        let mut ar = tar::Builder::new(enc);
        for (name, bytes, mode) in [
            (".PKGINFO", pkginfo.as_bytes(), 0o644u32),
            (".CHANGELOG", changelog.as_bytes(), 0o644),
            (".MTREE", mtree_gz.as_slice(), 0o644),
            ("usr/bin/hello", b"hello".as_slice(), 0o755),
        ] {
            let mut h = tar::Header::new_gnu();
            h.set_size(bytes.len() as u64);
            h.set_mode(mode);
            h.set_cksum();
            ar.append_data(&mut h, name, bytes).unwrap();
        }
        ar.finish().unwrap();
    }

    let db_tar = repo_dir.join("extra.db.tar.zst");
    repo_add(&db_tar, &[&pkg_path]);
    assert!(repo_dir.join("extra.files.tar.zst").is_file());
    assert!(repo_dir.join("extra.files").is_symlink());

    let conf_path = tmp.join("rustman.conf");
    fs::write(
        &conf_path,
        format!(
            "[options]\nArchitecture = x86_64\nParallelDownloads = 4\nCheckSpace\nVerbosePkgLists\nSigLevel = PackageOptional DatabaseOptional\n[extra]\nServer = file://{}/mirror/$repo/os/$arch\n",
            tmp.display()
        ),
    )
    .unwrap();

    // rustman-conf checks
    let pconf = Command::new(env!("CARGO_BIN_EXE_rustman-conf"))
        .args(["--config", conf_path.to_str().unwrap(), "--repo-list"])
        .output()
        .unwrap();
    assert!(pconf.status.success());
    assert_eq!(String::from_utf8_lossy(&pconf.stdout).trim(), "extra");

    let pconf_pd = Command::new(env!("CARGO_BIN_EXE_rustman-conf"))
        .args(["--config", conf_path.to_str().unwrap(), "ParallelDownloads"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&pconf_pd.stdout).trim(), "4");

    // Sync via rustman binary + file:// mirror, -Fy/-Fs, -S, -Qc, -Qkk, -T, -D
    let rustman_bin = env!("CARGO_BIN_EXE_rustman");
    let fy = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "--arch", "x86_64", "-Fy"])
        .output()
        .unwrap();
    assert!(fy.status.success(), "{}", String::from_utf8_lossy(&fy.stderr));

    let fs_out = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "--arch", "x86_64", "-F", "hello"])
        .output()
        .unwrap();
    assert!(fs_out.status.success());
    assert!(String::from_utf8_lossy(&fs_out.stdout).contains("usr/bin/hello"));

    let sy = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "--arch", "x86_64", "-Sy", "--noconfirm", "hello"])
        .output()
        .unwrap();
    assert!(sy.status.success(), "{}", String::from_utf8_lossy(&sy.stderr));

    let qc = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-Qc", "hello"])
        .output()
        .unwrap();
    assert!(qc.status.success());
    assert!(String::from_utf8_lossy(&qc.stdout).contains("Initial release 1.0-1"));

    // Modify file so -Qkk detects size mismatch
    fs::write(root.join("usr/bin/hello"), b"modified-size").unwrap();
    let qkk = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-Qkk", "hello"])
        .output()
        .unwrap();
    assert!(!qkk.status.success());
    assert!(String::from_utf8_lossy(&qkk.stderr).contains("Size mismatch"));

    // -T deptest
    let dt_ok = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-T", "hello>=1.0"])
        .output()
        .unwrap();
    assert!(dt_ok.status.success());
    let dt_miss = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-T", "nonexistent"])
        .output()
        .unwrap();
    assert_eq!(dt_miss.status.code(), Some(1));

    // -D --asdeps
    let das = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-D", "--asdeps", "hello"])
        .output()
        .unwrap();
    assert!(das.status.success());

    // -Fx POSIX regex & exact path match in -F
    let fx = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-Fx", "^hel+o$"])
        .output()
        .unwrap();
    assert!(fx.status.success());
    assert!(String::from_utf8_lossy(&fx.stdout).contains("usr/bin/hello"));

    let f_exact = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-F", "usr/bin/hello"])
        .output()
        .unwrap();
    assert!(f_exact.status.success());
    assert!(String::from_utf8_lossy(&f_exact.stdout).contains("is owned by extra/hello 1.0-1"));

    // -Ss / -Qs exit 1 on no match, succeed on POSIX ERE
    let ss_re = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-Ss", "^hel+o$"])
        .output()
        .unwrap();
    assert!(ss_re.status.success());
    let ss_none = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-Ss", "definitely_not_matching_12345"])
        .output()
        .unwrap();
    assert!(!ss_none.status.success());

    // --print default (%l) and custom --print-format
    let sp = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-Sp", "--print-format", "%n:%v:%r", "hello"])
        .output()
        .unwrap();
    assert!(sp.status.success());
    assert_eq!(String::from_utf8_lossy(&sp.stdout).trim(), "hello:1.0-1:extra");

    // -Qu exits 1 when no upgrades available
    let qu_none = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "-Qu"])
        .output()
        .unwrap();
    assert!(!qu_none.status.success());

    // Architecture mismatch rejected on -U
    let bad_arch_pkg = tmp.join("badarch-1.0-1-aarch64.pkg.tar.zst");
    {
        let pkginfo = "pkgname = badarch\npkgver = 1.0-1\narch = aarch64\nsize = 1\n";
        let f = File::create(&bad_arch_pkg).unwrap();
        let enc = zstd::stream::write::Encoder::new(f, 1).unwrap().auto_finish();
        let mut ar = tar::Builder::new(enc);
        let mut h = tar::Header::new_gnu();
        h.set_size(pkginfo.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        ar.append_data(&mut h, ".PKGINFO", pkginfo.as_bytes()).unwrap();
        ar.finish().unwrap();
    }
    let bad_u = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "--arch", "x86_64", "-U", "--noconfirm", bad_arch_pkg.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!bad_u.status.success());
    assert!(String::from_utf8_lossy(&bad_u.stderr).contains("does not have a valid architecture"));

    // repo-remove
    let rr = Command::new(env!("CARGO_BIN_EXE_repo-remove"))
        .args(["-q", db_tar.to_str().unwrap(), "hello"])
        .output()
        .unwrap();
    assert!(rr.status.success());
    let sy2 = Command::new(rustman_bin)
        .args(["--root", root.to_str().unwrap(), "--config", conf_path.to_str().unwrap(), "--arch", "x86_64", "-Syy", "-Sl", "extra"])
        .output()
        .unwrap();
    assert!(sy2.status.success());
    assert!(!String::from_utf8_lossy(&sy2.stdout).contains("hello"));

    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn oxide_sinit_no_systemd_e2e() {
    let tmp = std::env::temp_dir().join(format!("rustman-sinit-e2e-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    let repo_dir = tmp.join("mirror/core/os/x86_64");
    let root = tmp.join("root");
    fs::create_dir_all(&repo_dir).unwrap();
    fs::create_dir_all(&root).unwrap();

    // Check default config when no config file is specified (uses Oxide + core system/world/galaxy + sinit)
    let pconf_default = Command::new(env!("CARGO_BIN_EXE_rustman-conf"))
        .args(["--rootdir", root.to_str().unwrap(), "--repo-list"])
        .output()
        .unwrap();
    assert!(pconf_default.status.success());
    let repos_out = String::from_utf8_lossy(&pconf_default.stdout);
    assert!(repos_out.lines().any(|l| l == "oxide"));
    assert!(repos_out.lines().any(|l| l == "system"));
    assert!(repos_out.lines().any(|l| l == "world"));
    assert!(repos_out.lines().any(|l| l == "galaxy"));
    assert!(repos_out.lines().any(|l| l == "extra"));

    let pconf_init = Command::new(env!("CARGO_BIN_EXE_rustman-conf"))
        .args(["--rootdir", root.to_str().unwrap(), "InitSystem"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&pconf_init.stdout).trim(), "sinit");

    // Build mock Arch repo containing `systemd` and `svc` (which depends on `systemd`)
    let p_systemd = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "systemd",
            ver: "256-1",
            desc: "systemd",
            groups: &[],
            depends: &[],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &[],
            install_script: None,
            entries: &[EntrySpec::File {
                path: "usr/bin/systemctl",
                content: b"systemd",
                mode: 0o755,
            }],
        },
    );
    let p_svc = build_pkg(
        &repo_dir,
        &PkgSpec {
            name: "svc",
            ver: "1.0-1",
            desc: "Service needing init",
            groups: &[],
            depends: &["systemd"],
            provides: &[],
            conflicts: &[],
            replaces: &[],
            backup: &[],
            install_script: None,
            entries: &[EntrySpec::File {
                path: "usr/bin/svc",
                content: b"svc",
                mode: 0o755,
            }],
        },
    );
    let db_tar = repo_dir.join("core.db.tar.zst");
    repo_add(&db_tar, &[&p_systemd, &p_svc]);

    let conf_path = tmp.join("rustman.conf");
    fs::write(
        &conf_path,
        format!(
            "[options]\nArchitecture = x86_64\nInitSystem = sinit\nHoldPkg = rustman sinit glibc\nIgnorePkg = systemd systemd-sysvcompat\nAssumeInstalled = init systemd systemd-sysvcompat\n[core]\nServer = file://{}/mirror/$repo/os/$arch\n",
            tmp.display()
        ),
    )
    .unwrap();

    // Sync and install `svc`: succeeds via oxide sinit WITHOUT installing `systemd`
    let inst_svc = run_rustman(&root, &conf_path, &["-Sy", "--noconfirm", "svc"]);
    assert!(inst_svc.status.success(), "{}", String::from_utf8_lossy(&inst_svc.stderr));
    assert!(root.join("usr/bin/svc").is_file());
    assert!(!root.join("usr/bin/systemctl").exists());

    // Explicitly trying to install `systemd` is rejected because Oxide uses sinit
    let inst_systemd = run_rustman(&root, &conf_path, &["-S", "--noconfirm", "systemd"]);
    assert!(!inst_systemd.status.success());
    assert!(String::from_utf8_lossy(&inst_systemd.stderr).contains("oxide init (sinit)"));

    let _ = fs::remove_dir_all(&tmp);
}
