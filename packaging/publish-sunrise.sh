#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SINIT_SRC="${SINIT_SRC:-/home/svarka/sinit-sunrise-init-system}"
ARCH="${ARCH:-$(uname -m)}"
REPO_DIR="$ROOT_DIR/repo/sunrise/os/$ARCH"
STAGE_SINIT="$(mktemp -d)"
STAGE_RUSTMAN="$(mktemp -d)"
trap 'rm -rf "$STAGE_SINIT" "$STAGE_RUSTMAN"' EXIT

mkdir -p "$REPO_DIR"
rm -f "$REPO_DIR"/*.pkg.tar.zst "$REPO_DIR"/sunrise.db* "$REPO_DIR"/sunrise.files*

# 1. Stage sinit from sinit-sunrise-init-system
SINIT_VER="$(awk -F'"' '/^version =/{print $2; exit}' "$SINIT_SRC/Cargo.toml")"
SINIT_REL="2"
SINIT_PKG="$REPO_DIR/sinit-${SINIT_VER}-${SINIT_REL}-${ARCH}.pkg.tar.zst"

if [[ ! -x "$SINIT_SRC/target/release/sinit" ]]; then
  (cd "$SINIT_SRC" && SINIT_CONFDIR=/etc/sinit SINIT_RUNDIR=/run/sinit SINIT_LIBDIR=/usr/lib/sinit cargo build --release)
fi

install -d \
  "$STAGE_SINIT/usr/bin" \
  "$STAGE_SINIT/usr/lib/sinit" \
  "$STAGE_SINIT/etc/sinit"

for b in sinit sunsvd sinit-halt sunsv sunrc sunlogd sunchpst; do
  install -m 755 "$SINIT_SRC/target/release/$b" "$STAGE_SINIT/usr/bin/$b"
done

ln -sfn sinit "$STAGE_SINIT/usr/bin/init"
ln -sfn sinit-halt "$STAGE_SINIT/usr/bin/reboot"
ln -sfn sinit-halt "$STAGE_SINIT/usr/bin/poweroff"
ln -sfn sinit-halt "$STAGE_SINIT/usr/bin/halt"

install -m 755 "$SINIT_SRC/sh/runscript.sh" "$STAGE_SINIT/usr/lib/sinit/runscript.sh"
cp -a "$SINIT_SRC/etc/sinit/." "$STAGE_SINIT/etc/sinit/"

# 2. Stage rustman release binaries + config
RUSTMAN_VER="$(awk -F'"' '/^version =/{print $2; exit}' "$ROOT_DIR/Cargo.toml")"
RUSTMAN_REL="3"
RUSTMAN_PKG="$REPO_DIR/rustman-${RUSTMAN_VER}-${RUSTMAN_REL}-${ARCH}.pkg.tar.zst"

if [[ ! -x "$ROOT_DIR/target/release/rustman" ]]; then
  (cd "$ROOT_DIR" && cargo build --release --workspace)
fi

install -d "$STAGE_RUSTMAN/usr/bin" "$STAGE_RUSTMAN/etc/rustman"
for b in rustman pacman pacman-conf vercmp repo-add repo-remove rustman-repo-add rustman-mkpkg; do
  install -m 755 "$ROOT_DIR/target/release/$b" "$STAGE_RUSTMAN/usr/bin/$b"
done
install -m 644 "$ROOT_DIR/etc/rustman/rustman.conf" "$ROOT_DIR/etc/rustman/mirrorlist" "$ROOT_DIR/etc/rustman/mirrorlist-arch" "$STAGE_RUSTMAN/etc/rustman/"

# 3. Build .pkg.tar.zst packages and update sunrise repo DB (--copy-db for GitHub Pages)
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
  --desc "sunrise init: runit-style PID 1 + supervisor and OpenRC-style dependency manager" \
  --url "https://sunrise.local/sinit" \
  --arch "$ARCH" \
  --license MIT \
  --group base \
  --provides init \
  --provides sunrise-init \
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
  --desc "Arch Linux (pacman/libalpm) compatible package manager written in Rust for Sunrise" \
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

"$REPO_ADD_BIN" --copy-db "$REPO_DIR/sunrise.db.tar.zst" "$SINIT_PKG" "$RUSTMAN_PKG"

touch "$ROOT_DIR/repo/.nojekyll"
cat > "$ROOT_DIR/repo/index.html" <<EOF
<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><title>Sunrise Linux Repository</title></head>
<body>
<h1>Sunrise Linux Package Repository</h1>
<p>Add to <code>/etc/rustman/rustman.conf</code>:</p>
<pre>[sunrise]
SigLevel = Optional TrustAll
Server = https://sunset-launcher.github.io/rustman/\$repo/os/\$arch</pre>
<ul>
  <li><a href="sunrise/os/$ARCH/sunrise.db">sunrise/os/$ARCH/sunrise.db</a></li>
  <li><a href="sunrise/os/$ARCH/sunrise.files">sunrise/os/$ARCH/sunrise.files</a></li>
  <li><a href="sunrise/os/$ARCH/$(basename "$SINIT_PKG")">sunrise/os/$ARCH/$(basename "$SINIT_PKG")</a></li>
  <li><a href="sunrise/os/$ARCH/$(basename "$RUSTMAN_PKG")">sunrise/os/$ARCH/$(basename "$RUSTMAN_PKG")</a></li>
</ul>
</body>
</html>
EOF

echo "==> Repository ready at $REPO_DIR"
