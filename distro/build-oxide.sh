#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
DISTRO_DIR="$ROOT_DIR/distro"
WORK_DIR="${WORK_DIR:-$DISTRO_DIR/work}"
OUT_DIR="${OUT_DIR:-$DISTRO_DIR/out}"
ARCH="${ARCH:-x86_64}"
VERSION="${VERSION:-0.1.0}"

ROOTFS="$WORK_DIR/rootfs"
INITRD_DIR="$WORK_DIR/initramfs"
ISO_DIR="$WORK_DIR/iso"
BUILD_CONF="$WORK_DIR/rustman-build.conf"

RUSTMAN_BIN="${RUSTMAN_BIN:-$ROOT_DIR/target/release/rustman}"

for tool in mksquashfs grub-mkrescue xorriso cpio patchelf; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "Missing build tool: $tool (run inside nix-shell -p xorriso grub2 squashfsTools cpio patchelf e2fsprogs)" >&2
    exit 1
  fi
done

if [[ ! -x "$RUSTMAN_BIN" ]]; then
  echo "==> Building release rustman workspace..."
  (cd "$ROOT_DIR" && cargo build --release --workspace)
fi

echo "==> Refreshing local [oxide] repository packages..."
"$ROOT_DIR/packaging/publish-oxide.sh"

[ -d "$WORK_DIR" ] && chmod -R u+rwX "$WORK_DIR" || true
rm -rf "$WORK_DIR"
mkdir -p "$ROOTFS/etc/rustman/hooks" "$ROOTFS/var/lib/rustman" "$ROOTFS/var/cache/rustman/pkg" "$ROOTFS/var/log"
mkdir -p "$INITRD_DIR" "$ISO_DIR/boot/grub" "$ISO_DIR/boot/oxide" "$OUT_DIR"

# Install target system configs (using GitHub Pages URL for runtime)
cp "$ROOT_DIR/etc/rustman/rustman.conf" "$ROOT_DIR/etc/rustman/mirrorlist" "$ROOT_DIR/etc/rustman/mirrorlist-arch" "$ROOTFS/etc/rustman/"

# Build-time config points [oxide] at local repo/ so changes package cleanly offline/online
cat > "$BUILD_CONF" <<EOF
[options]
RootDir           = $ROOTFS
DBPath            = $ROOTFS/var/lib/rustman
CacheDir          = $ROOTFS/var/cache/rustman/pkg
HookDir           = $ROOTFS/etc/rustman/hooks
GPGDir            = $ROOTFS/etc/rustman/gnupg
LogFile           = $ROOTFS/var/log/rustman.log
Architecture      = $ARCH
InitSystem        = sinit
HoldPkg           = rustman sinit oxide-init glibc
IgnorePkg         = systemd systemd-libs systemd-sysvcompat systemd-ukify systemd-resolvconf
AssumeInstalled   = init systemd systemd-libs libsystemd systemd-sysvcompat init-logind svc-manager init-rc
ParallelDownloads = 5
SigLevel          = PackageOptional DatabaseOptional PackageTrustAll DatabaseTrustAll

[oxide]
SigLevel = Optional TrustAll
Server   = file://$ROOT_DIR/repo/\$repo/os/\$arch

[system]
Include = $ROOT_DIR/etc/rustman/mirrorlist

[world]
Include = $ROOT_DIR/etc/rustman/mirrorlist

[galaxy]
Include = $ROOT_DIR/etc/rustman/mirrorlist

[extra]
Include = $ROOT_DIR/etc/rustman/mirrorlist-arch
EOF

echo "==> Bootstrapping Oxide Linux $VERSION ($ARCH) rootfs via rustman..."
"$RUSTMAN_BIN" --config "$BUILD_CONF" --root "$ROOTFS" --dbpath "$ROOTFS/var/lib/rustman" --cachedir "$ROOTFS/var/cache/rustman/pkg" --logfile "$ROOTFS/var/log/rustman.log" -Sy --noconfirm

PKGS=(
  base
  udev
  kmod
  linux-lts
  mkinitcpio-busybox
  busybox
  sudo
  dhcpcd
  iproute2
  iputils
  inetutils
  nano
  less
  which
  e2fsprogs
  dosfstools
  btrfs-progs
  cryptsetup
  grub
  efibootmgr
  openssh
  rustman
  sinit
  oxide-base
)

"$RUSTMAN_BIN" --config "$BUILD_CONF" --root "$ROOTFS" --dbpath "$ROOTFS/var/lib/rustman" --cachedir "$ROOTFS/var/cache/rustman/pkg" --logfile "$ROOTFS/var/log/rustman.log" -S --noconfirm "${PKGS[@]}"

echo "==> Configuring Oxide rootfs inside user-namespace chroot..."
# Ensure target /etc/rustman preserves GitHub Pages config & mirrorlists
cp "$ROOT_DIR/etc/rustman/rustman.conf" "$ROOT_DIR/etc/rustman/mirrorlist" "$ROOT_DIR/etc/rustman/mirrorlist-arch" "$ROOTFS/etc/rustman/"

KVER="$(basename "$(find "$ROOTFS/usr/lib/modules" -mindepth 1 -maxdepth 1 -type d | head -n1)")"
if [[ -z "$KVER" ]]; then
  echo "ERROR: Could not detect kernel version under $ROOTFS/usr/lib/modules" >&2
  exit 1
fi
echo "==> Detected kernel: $KVER"

unshare -Ur chroot "$ROOTFS" /usr/bin/sh -eu <<CHROOT_EOF
export PATH=/usr/bin:/usr/sbin:/bin:/sbin

# Ensure sinit is PID 1 init and Oxide branding is applied (even when bootstrapped unprivileged)
ln -sf sinit /usr/bin/init
rm -f /etc/artix-release /etc/arch-release /usr/lib/os-release
for f in os-release lsb-release issue hostname hosts motd; do
  if [ -f "/usr/share/oxide-base/\$f" ]; then
    rm -f "/etc/\$f"
    install -m 644 "/usr/share/oxide-base/\$f" "/etc/\$f"
  fi
done
if [ -f /usr/share/oxide-base/os-release ]; then
  install -m 644 /usr/share/oxide-base/os-release /usr/lib/os-release
fi
printf 'Oxide Linux 0.1.0 (Ferric)\n' > /etc/oxide-release
if [ -d /etc/sinit/conf.d ]; then
  printf 'hostname="oxide"\n' > /etc/sinit/conf.d/hostname
fi

# Refresh shared library cache, TLS trust store, and sysusers
ldconfig
command -v update-ca-trust >/dev/null 2>&1 && update-ca-trust || true
command -v esysusers >/dev/null 2>&1 && esysusers || true

# Default live root password: oxide
echo "root:oxide" | chpasswd

# Provide syslogd for sinit default runlevel via busybox
if [ -x /usr/bin/busybox ] && [ ! -e /usr/bin/syslogd ]; then
  ln -sfn busybox /usr/bin/syslogd
fi

# Refresh kernel module dependency maps
depmod -a "$KVER"

# Ensure sensible default DNS fallback and empty fstab for live overlay boot
[ -f /etc/fstab ] || printf "# /etc/fstab\n" > /etc/fstab
printf "nameserver 1.1.1.1\nnameserver 8.8.8.8\n" > /etc/resolv.conf
printf "nameserver 1.1.1.1\nnameserver 8.8.8.8\n" > /etc/resolv.conf.tail
mkdir -p /boot /run /proc /sys /dev /tmp
chmod 1777 /tmp
CHROOT_EOF

# Also fix sync db timestamps/cache cleanup: clear downloaded package tarballs to keep ISO small,
# while preserving rustman sync DBs so 'rustman -Ss' works offline out of the box.
rm -rf "$ROOTFS/var/cache/rustman/pkg/"* "$ROOTFS/tmp/"*

echo "==> Creating rootfs tarball: $OUT_DIR/oxide-$VERSION-$ARCH-rootfs.tar.zst..."
(cd "$ROOTFS" && unshare -Ur tar --zstd -cpf "$OUT_DIR/oxide-$VERSION-$ARCH-rootfs.tar.zst" .)

echo "==> Building live initramfs..."
VMLINUZ="$ROOTFS/usr/lib/modules/$KVER/vmlinuz"
if [[ ! -f "$VMLINUZ" ]]; then
  echo "ERROR: Missing kernel image at $VMLINUZ" >&2
  exit 1
fi
cp "$VMLINUZ" "$ISO_DIR/boot/vmlinuz-lts"

mkdir -p "$INITRD_DIR"/{bin,sbin,etc,proc,sys,dev,run,usr/bin,usr/lib/modules/"$KVER"}
ln -sfn usr/lib "$INITRD_DIR/lib"
cp -L "$ROOTFS/usr/bin/busybox" "$INITRD_DIR/bin/busybox"
chmod 755 "$INITRD_DIR/bin/busybox"
for cmd in sh mkdir sleep cat ls ln rm chmod grep find echo uname; do
  ln -sfn busybox "$INITRD_DIR/bin/$cmd"
done

# Copy kmod (modprobe) and util-linux mount/umount/switch_root + shared libraries
cp -L "$ROOTFS/usr/bin/kmod" "$INITRD_DIR/bin/kmod"
ln -sfn kmod "$INITRD_DIR/bin/modprobe"
ln -sfn /bin/modprobe "$INITRD_DIR/sbin/modprobe"
cp -L "$ROOTFS/usr/bin/mount" "$INITRD_DIR/bin/mount"
cp -L "$ROOTFS/usr/bin/umount" "$INITRD_DIR/bin/umount"
cp -L "$ROOTFS/usr/bin/switch_root" "$INITRD_DIR/bin/switch_root"

copy_needed_libs() {
  local bin="$1"
  mkdir -p "$INITRD_DIR/lib64" "$INITRD_DIR/usr/lib"
  cp -L "$ROOTFS/usr/lib/ld-linux-x86-64.so.2" "$INITRD_DIR/usr/lib/ld-linux-x86-64.so.2"
  ln -sfn /usr/lib/ld-linux-x86-64.so.2 "$INITRD_DIR/lib64/ld-linux-x86-64.so.2"
  local queue=("$bin")
  local seen=" "
  while [[ ${#queue[@]} -gt 0 ]]; do
    local cur="${queue[0]}"
    queue=("${queue[@]:1}")
    local deps
    deps="$(readelf -d "$cur" 2>/dev/null | sed -n 's/.*Shared library: \[\(.*\)\].*/\1/p' || true)"
    for lib in $deps; do
      if [[ "$seen" != *" $lib "* ]]; then
        seen="$seen$lib "
        if [[ -e "$ROOTFS/usr/lib/$lib" ]]; then
          cp -L "$ROOTFS/usr/lib/$lib" "$INITRD_DIR/usr/lib/$lib"
          queue+=("$ROOTFS/usr/lib/$lib")
        fi
      fi
    done
  done
}
copy_needed_libs "$ROOTFS/usr/bin/kmod"
copy_needed_libs "$ROOTFS/usr/bin/busybox"
copy_needed_libs "$ROOTFS/usr/bin/mount"
copy_needed_libs "$ROOTFS/usr/bin/umount"
copy_needed_libs "$ROOTFS/usr/bin/switch_root"

# Copy minimal storage/filesystem/virtio kernel modules + depmod index for live boot
MOD_SRC="$ROOTFS/usr/lib/modules/$KVER"
MOD_DST="$INITRD_DIR/usr/lib/modules/$KVER"
for sub in kernel/fs/squashfs kernel/fs/overlayfs kernel/fs/isofs kernel/fs/fat kernel/fs/ext4 kernel/fs/mbcache.ko* kernel/fs/jbd2 kernel/fs/nls kernel/drivers/block kernel/drivers/cdrom kernel/drivers/scsi kernel/drivers/ata kernel/drivers/nvme kernel/drivers/virtio kernel/drivers/pci kernel/drivers/usb/host kernel/drivers/usb/storage kernel/drivers/usb/common kernel/drivers/usb/core kernel/lib kernel/crypto; do
  if [[ -e "$MOD_SRC/$sub" ]]; then
    mkdir -p "$(dirname "$MOD_DST/$sub")"
    cp -a "$MOD_SRC/$sub" "$(dirname "$MOD_DST/$sub")/"
  fi
done
cp -a "$MOD_SRC"/modules.* "$MOD_DST/"

cp "$DISTRO_DIR/live-init" "$INITRD_DIR/init"
chmod 755 "$INITRD_DIR/init"

(cd "$INITRD_DIR" && find . -print0 | unshare -Ur cpio --null -o -H newc | gzip -9 > "$ISO_DIR/boot/initramfs-lts.img")

echo "==> Compressing SquashFS live image..."
if [[ -e "$ROOTFS/usr/lib/dbus-daemon-launch-helper" ]]; then
  chmod u+r "$ROOTFS/usr/lib/dbus-daemon-launch-helper"
fi
mksquashfs "$ROOTFS" "$ISO_DIR/boot/oxide/oxide.sfs" -comp zstd -noappend -all-root -no-progress

echo "==> Building bootable ISO: $OUT_DIR/oxide-$VERSION-$ARCH.iso..."
cp "$DISTRO_DIR/grub.cfg" "$ISO_DIR/boot/grub/grub.cfg"
grub-mkrescue -o "$OUT_DIR/oxide-$VERSION-$ARCH.iso" "$ISO_DIR"

echo "==> Build complete!"
ls -lh "$OUT_DIR"
