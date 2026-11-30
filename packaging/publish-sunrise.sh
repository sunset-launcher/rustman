#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SINIT_SRC="${SINIT_SRC:-/home/svarka/sinit-sunrise-init-system}"
ARCH="${ARCH:-$(uname -m)}"
REPO_DIR="$ROOT_DIR/repo/sunrise/os/$ARCH"
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

PKGVER="$(awk -F'"' '/^version =/{print $2; exit}' "$SINIT_SRC/Cargo.toml")"
PKGREL="1"
PKG_FILE="$REPO_DIR/sinit-${PKGVER}-${PKGREL}-${ARCH}.pkg.tar.zst"

mkdir -p "$REPO_DIR"

# 1. Stage binaries and /etc/sinit files from sinit-sunrise-init-system
if [[ ! -x "$SINIT_SRC/target/release/sinit" ]]; then
  (cd "$SINIT_SRC" && SINIT_CONFDIR=/etc/sinit SINIT_RUNDIR=/run/sinit SINIT_LIBDIR=/usr/lib/sinit cargo build --release)
fi

install -d \
  "$STAGE_DIR/usr/bin" \
  "$STAGE_DIR/usr/lib/sinit" \
  "$STAGE_DIR/etc/sinit"

for b in sinit sunsvd sinit-halt sunsv sunrc sunlogd sunchpst; do
  install -m 755 "$SINIT_SRC/target/release/$b" "$STAGE_DIR/usr/bin/$b"
done

ln -sfn sinit "$STAGE_DIR/usr/bin/init"
ln -sfn sinit-halt "$STAGE_DIR/usr/bin/reboot"
ln -sfn sinit-halt "$STAGE_DIR/usr/bin/poweroff"
ln -sfn sinit-halt "$STAGE_DIR/usr/bin/halt"

install -m 755 "$SINIT_SRC/sh/runscript.sh" "$STAGE_DIR/usr/lib/sinit/runscript.sh"
cp -a "$SINIT_SRC/etc/sinit/." "$STAGE_DIR/etc/sinit/"

# 2. Build Arch-compatible .pkg.tar.zst and update sunrise repo DB
MKPKG_BIN="${MKPKG_BIN:-$ROOT_DIR/target/debug/rustman-mkpkg}"
REPO_ADD_BIN="${REPO_ADD_BIN:-$ROOT_DIR/target/debug/repo-add}"

if [[ ! -x "$MKPKG_BIN" || ! -x "$REPO_ADD_BIN" ]]; then
  (cd "$ROOT_DIR" && cargo build --bin rustman-mkpkg --bin repo-add)
fi

"$MKPKG_BIN" \
  --dir "$STAGE_DIR" \
  --out "$PKG_FILE" \
  --name sinit \
  --base sinit \
  --version "${PKGVER}-${PKGREL}" \
  --desc "sunrise init: runit-style PID 1 + supervisor and OpenRC-style dependency manager" \
  --url "https://sunrise.local/sinit" \
  --arch "$ARCH" \
  --license MIT \
  --group base \
  --provides init \
  --provides sunrise-init \
  --provides systemd \
  --provides systemd-sysvcompat \
  --conflict systemd \
  --conflict systemd-sysvcompat \
  --replaces systemd \
  --replaces systemd-sysvcompat \
  --backup etc/sinit/rc.conf \
  --backup etc/sinit/conf.d/hostname \
  --install "$ROOT_DIR/packaging/sinit/sinit.install"

"$REPO_ADD_BIN" --copy-db "$REPO_DIR/sunrise.db.tar.zst" "$PKG_FILE"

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
  <li><a href="sunrise/os/$ARCH/$(basename "$PKG_FILE")">sunrise/os/$ARCH/$(basename "$PKG_FILE")</a></li>
</ul>
</body>
</html>
EOF

echo "==> Repository ready at $REPO_DIR"
