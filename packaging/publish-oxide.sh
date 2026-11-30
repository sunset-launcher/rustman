#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SINIT_SRC="${SINIT_SRC:-/home/svarka/sinit-sunrise-init-system}"
ARCH="${ARCH:-$(uname -m)}"
REPO_DIR="$ROOT_DIR/repo/oxide/os/$ARCH"
STAGE_SINIT="$(mktemp -d)"
STAGE_RUSTMAN="$(mktemp -d)"
STAGE_BASE="$(mktemp -d)"
trap 'rm -rf "$STAGE_SINIT" "$STAGE_RUSTMAN" "$STAGE_BASE"' EXIT

fix_elf_portable() {
  local bin="$1"
  if command -v patchelf >/dev/null 2>&1; then
    local interp
    interp="$(patchelf --print-interpreter "$bin" 2>/dev/null || true)"
    if [[ "$interp" == /nix/store/* ]]; then
      patchelf --set-interpreter /lib64/ld-linux-x86-64.so.2 --remove-rpath "$bin"
    fi
  fi
}

mkdir -p "$REPO_DIR"
rm -f "$REPO_DIR"/*.pkg.tar.zst "$REPO_DIR"/oxide.db* "$REPO_DIR"/oxide.files* "$REPO_DIR"/sunrise.db* "$REPO_DIR"/sunrise.files*

# 1. Stage sinit from sinit-sunrise-init-system
SINIT_VER="$(awk -F'"' '/^version =/{print $2; exit}' "$SINIT_SRC/Cargo.toml")"
SINIT_REL="8"
SINIT_PKG="$REPO_DIR/sinit-${SINIT_VER}-${SINIT_REL}-${ARCH}.pkg.tar.zst"

if [[ ! -x "$SINIT_SRC/target/release/sinit" ]]; then
  (cd "$SINIT_SRC" && SINIT_CONFDIR=/etc/sinit SINIT_RUNDIR=/run/sinit SINIT_LIBDIR=/usr/lib/sinit cargo build --release)
fi

install -d \
  "$STAGE_SINIT/usr/bin" \
  "$STAGE_SINIT/usr/lib/sinit" \
  "$STAGE_SINIT/etc/sinit" \
  "$STAGE_SINIT/usr/share/libalpm/hooks"

for b in sinit sunsvd sinit-halt sunsv sunrc sunlogd sunchpst; do
  install -m 755 "$SINIT_SRC/target/release/$b" "$STAGE_SINIT/usr/bin/$b"
  fix_elf_portable "$STAGE_SINIT/usr/bin/$b"
done

ln -sfn sinit-halt "$STAGE_SINIT/usr/bin/reboot"
ln -sfn sinit-halt "$STAGE_SINIT/usr/bin/poweroff"
ln -sfn sinit-halt "$STAGE_SINIT/usr/bin/halt"

cat > "$STAGE_SINIT/usr/share/libalpm/hooks/60-oxide-init.hook" <<'HOOK'
[Trigger]
Operation = Install
Operation = Upgrade
Type = Package
Target = sinit
Target = base

[Action]
Description = Activating Oxide init (sinit)...
When = PostTransaction
Exec = /bin/sh -c 'ln -sf sinit /usr/bin/init'
HOOK

install -m 755 "$SINIT_SRC/sh/runscript.sh" "$STAGE_SINIT/usr/lib/sinit/runscript.sh"
cp -a "$SINIT_SRC/etc/sinit/." "$STAGE_SINIT/etc/sinit/"

# Ensure /dev/fd and stdio symlinks exist in stage 1 (needed for process substitution & alpm hooks)
cat > "$STAGE_SINIT/etc/sinit/1" <<'EOF'
#!/bin/sh
# Stage 1: one-time system initialisation (run by sinit, PID 1).
# Exit 100 to skip stage 2 and go straight to shutdown.
PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PATH
: "${SINIT_CONFDIR:=/etc/sinit}"
: "${SINIT_RUNDIR:=/run/sinit}"

mountpoint -q /proc || mount -t proc     -o nosuid,noexec,nodev       proc     /proc
mountpoint -q /sys  || mount -t sysfs    -o nosuid,noexec,nodev       sysfs    /sys
mountpoint -q /run  || mount -t tmpfs    -o mode=0755,nosuid,nodev    tmpfs    /run
mountpoint -q /dev  || mount -t devtmpfs -o mode=0755,nosuid          devtmpfs /dev
mkdir -p /dev/pts /dev/shm "$SINIT_RUNDIR"
mountpoint -q /dev/pts || mount -t devpts -o mode=0620,gid=5,nosuid,noexec devpts /dev/pts
mountpoint -q /dev/shm || mount -t tmpfs  -o mode=1777,nosuid,nodev        tmpfs  /dev/shm
[ -e /dev/fd ]     || ln -sfn /proc/self/fd   /dev/fd
[ -e /dev/stdin ]  || ln -sfn /proc/self/fd/0 /dev/stdin
[ -e /dev/stdout ] || ln -sfn /proc/self/fd/1 /dev/stdout
[ -e /dev/stderr ] || ln -sfn /proc/self/fd/2 /dev/stderr
if [ -d /sys/fs/cgroup ]; then
	mountpoint -q /sys/fs/cgroup || mount -t cgroup2 -o nosuid,noexec,nodev cgroup2 /sys/fs/cgroup 2>/dev/null || true
fi

exec sunrc switch sysinit
EOF
chmod 755 "$STAGE_SINIT/etc/sinit/1"

# Handle overlayfs/tmpfs live root gracefully in localmount
cat > "$STAGE_SINIT/etc/sinit/init.d/localmount" <<'EOF'
#!/bin/sh
# boot: remount / read-write (unless live overlayfs/tmpfs), mount fstab, enable swap

description="Mount local filesystems"

depend() {
	after fsck
}

start() {
	_root_fstype=$(awk '$2 == "/" { fstype = $3 } END { print fstype }' /proc/mounts 2>/dev/null)
	case "$_root_fstype" in
		overlay|tmpfs|squashfs) ;;
		*) mount -o remount,rw / || return 1 ;;
	esac
	mount -a -t nonfs,nonfs4,nocifs,nosmbfs || return 1
	command -v swapon >/dev/null 2>&1 && swapon -a 2>/dev/null || true
	return 0
}
EOF
chmod 755 "$STAGE_SINIT/etc/sinit/init.d/localmount"

# Skip already-mounted filesystems during boot fsck (root is checked by initramfs)
cat > "$STAGE_SINIT/etc/sinit/init.d/fsck" <<'EOF'
#!/bin/sh
# boot: check local filesystems not yet mounted

description="Check local filesystems"

depend() {
	after udevd
	before localmount
}

start() {
	command -v fsck >/dev/null 2>&1 || return 0
	fsck -A -T -a -M
	_rc=$?
	[ "$_rc" -le 1 ]
}
EOF
chmod 755 "$STAGE_SINIT/etc/sinit/init.d/fsck"

# 2. Stage rustman release binaries + config
RUSTMAN_VER="$(awk -F'"' '/^version =/{print $2; exit}' "$ROOT_DIR/Cargo.toml")"
RUSTMAN_REL="7"
RUSTMAN_PKG="$REPO_DIR/rustman-${RUSTMAN_VER}-${RUSTMAN_REL}-${ARCH}.pkg.tar.zst"

if [[ ! -x "$ROOT_DIR/target/release/rustman" ]]; then
  (cd "$ROOT_DIR" && cargo build --release --workspace)
fi

install -d "$STAGE_RUSTMAN/usr/bin" "$STAGE_RUSTMAN/etc/rustman"
for b in rustman pacman pacman-conf vercmp repo-add repo-remove rustman-repo-add rustman-mkpkg; do
  install -m 755 "$ROOT_DIR/target/release/$b" "$STAGE_RUSTMAN/usr/bin/$b"
  fix_elf_portable "$STAGE_RUSTMAN/usr/bin/$b"
done
install -m 644 "$ROOT_DIR/etc/rustman/rustman.conf" "$ROOT_DIR/etc/rustman/mirrorlist" "$ROOT_DIR/etc/rustman/mirrorlist-arch" "$STAGE_RUSTMAN/etc/rustman/"

# 3. Stage oxide-base branding, logos, & installer
BASE_VER="0.1.0"
BASE_REL="5"
BASE_PKG="$REPO_DIR/oxide-base-${BASE_VER}-${BASE_REL}-${ARCH}.pkg.tar.zst"

cp -a "$ROOT_DIR/distro/oxide-base/." "$STAGE_BASE/"
install -d "$STAGE_BASE/usr/bin" "$STAGE_BASE/etc/sinit/service"
install -m 755 "$ROOT_DIR/target/release/oxide-install" "$STAGE_BASE/usr/bin/oxide-install"
fix_elf_portable "$STAGE_BASE/usr/bin/oxide-install"
chmod 755 "$STAGE_BASE/usr/bin/oxide-info" "$STAGE_BASE/etc/sinit/sv/getty-ttyS0/run"
ln -sfn ../sv/getty-ttyS0 "$STAGE_BASE/etc/sinit/service/getty-ttyS0"

# 4. Build .pkg.tar.zst packages and update oxide repo DB (--copy-db for GitHub Pages)
MKPKG_BIN="${MKPKG_BIN:-$ROOT_DIR/target/debug/rustman-mkpkg}"
REPO_ADD_BIN="${REPO_ADD_BIN:-$ROOT_DIR/target/debug/repo-add}"

if [[ ! -x "$MKPKG_BIN" || ! -x "$REPO_ADD_BIN" ]]; then
  (cd "$ROOT_DIR" && cargo build --bin rustman-mkpkg --bin repo-add)
fi

"$MKPKG_BIN" \
  --dir "$STAGE_SINIT" \
  --out "$SINIT_PKG" \
  --name sinit \
  --base sinit \
  --version "${SINIT_VER}-${SINIT_REL}" \
  --desc "oxide init: runit-style PID 1 + supervisor and OpenRC-style dependency manager" \
  --url "https://oxide.local/sinit" \
  --arch "$ARCH" \
  --license MIT \
  --group base \
  --provides init \
  --provides oxide-init \
  --provides svc-manager \
  --provides init-rc \
  --provides systemd \
  --provides systemd-sysvcompat \
  --conflict systemd \
  --conflict systemd-sysvcompat \
  --replaces systemd \
  --replaces systemd-sysvcompat \
  --backup etc/sinit/rc.conf \
  --backup etc/sinit/conf.d/hostname \
  --install "$ROOT_DIR/packaging/sinit/sinit.install"

"$MKPKG_BIN" \
  --dir "$STAGE_RUSTMAN" \
  --out "$RUSTMAN_PKG" \
  --name rustman \
  --base rustman \
  --version "${RUSTMAN_VER}-${RUSTMAN_REL}" \
  --desc "Arch Linux (pacman/libalpm) compatible package manager written in Rust for Oxide Linux" \
  --url "https://github.com/sunset-launcher/rustman" \
  --arch "$ARCH" \
  --license MIT \
  --group base \
  --provides pacman \
  --conflict pacman \
  --replaces pacman \
  --backup etc/rustman/rustman.conf \
  --backup etc/rustman/mirrorlist \
  --backup etc/rustman/mirrorlist-arch

"$MKPKG_BIN" \
  --dir "$STAGE_BASE" \
  --out "$BASE_PKG" \
  --name oxide-base \
  --base oxide-base \
  --version "${BASE_VER}-${BASE_REL}" \
  --desc "Oxide Linux base branding, ASCII/SVG/PNG/ICO logos, fastfetch profile, and Rust installer" \
  --url "https://sunset-launcher.github.io/rustman/" \
  --arch "$ARCH" \
  --license MIT \
  --group base \
  --depend base \
  --depend rustman \
  --depend sinit \
  --install "$ROOT_DIR/packaging/oxide-base/oxide-base.install"

"$REPO_ADD_BIN" --copy-db "$REPO_DIR/oxide.db.tar.zst" "$SINIT_PKG" "$RUSTMAN_PKG" "$BASE_PKG"

touch "$ROOT_DIR/repo/.nojekyll"
rm -f "$ROOT_DIR/repo/sunrise-logo.svg" "$ROOT_DIR/repo/sunrise-logo.png"
cp -f "$ROOT_DIR/distro/oxide-base/usr/share/pixmaps/oxide-logo.svg" "$ROOT_DIR/repo/oxide-logo.svg"
cp -f "$ROOT_DIR/distro/oxide-base/usr/share/oxide-base/oxide-logo.png" "$ROOT_DIR/repo/oxide-logo.png"
cp -f "$ROOT_DIR/distro/oxide-base/usr/share/oxide-base/oxide-logo.ico" "$ROOT_DIR/repo/favicon.ico"
cat > "$ROOT_DIR/repo/index.html" <<EOF
<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <title>Oxide Linux Repository</title>
  <link rel="icon" href="favicon.ico">
</head>
<body>
<img src="oxide-logo.svg" alt="Oxide Linux Logo" width="96" height="96">
<h1>Oxide Linux Package Repository</h1>
<p>Add to <code>/etc/rustman/rustman.conf</code>:</p>
<pre>[oxide]
SigLevel = Optional TrustAll
Server = https://sunset-launcher.github.io/rustman/\$repo/os/\$arch</pre>
<ul>
  <li><a href="oxide/os/$ARCH/oxide.db">oxide/os/$ARCH/oxide.db</a></li>
  <li><a href="oxide/os/$ARCH/oxide.files">oxide/os/$ARCH/oxide.files</a></li>
  <li><a href="oxide/os/$ARCH/$(basename "$SINIT_PKG")">oxide/os/$ARCH/$(basename "$SINIT_PKG")</a></li>
  <li><a href="oxide/os/$ARCH/$(basename "$RUSTMAN_PKG")">oxide/os/$ARCH/$(basename "$RUSTMAN_PKG")</a></li>
  <li><a href="oxide/os/$ARCH/$(basename "$BASE_PKG")">oxide/os/$ARCH/$(basename "$BASE_PKG")</a></li>
</ul>
</body>
</html>
EOF

echo "==> Repository ready at $REPO_DIR"
