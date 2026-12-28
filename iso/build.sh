#!/bin/bash
# Builds grc-dashboard-<version>-amd64.iso and its parts list: iso/build.sh <output folder>
# Run as root on Ubuntu 24.04 after the commands in README, "Build". Names: docs/RELEASE-NAMING.md in vzeturn/kuma-dash.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); W=/var/tmp/grc-iso; R=/var/tmp/grc-iso/root; I=/var/tmp/grc-iso/image; F=$HERE/files
DIST=$(realpath "$1"); CI=$HERE/../ci/target/debug/appliance-ci
NAME=grc-dashboard; VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' "$HERE/../Cargo.toml" | head -n 1); ISO=$DIST/$NAME-$VERSION-amd64.iso
MIRROR=http://archive.ubuntu.com/ubuntu
cleanup() { for m in dev proc sys; do mountpoint -q "${R:?}/$m" && umount -R "${R:?}/$m"; done; true; }
trap cleanup EXIT
if [ ! -e $W/.base ]; then
  [ ! -e "$R" ] || { echo "Incomplete earlier build at $R; remove $W by hand and run again."; exit 1; }
  mkdir -p $W
  debootstrap --variant=minbase noble $R $MIRROR
  printf 'deb %s noble main universe\ndeb %s noble-updates main universe\ndeb http://security.ubuntu.com/ubuntu noble-security main universe\n' $MIRROR $MIRROR > $R/etc/apt/sources.list
  mount --bind /dev $R/dev; mount --make-private $R/dev; mount -t proc proc $R/proc; mount -t sysfs sys $R/sys
  printf '#!/bin/sh\nexit 101\n' > $R/usr/sbin/policy-rc.d; chmod +x $R/usr/sbin/policy-rc.d
  export DEBIAN_FRONTEND=noninteractive
  chroot $R apt-get update
  chroot $R apt-get -y dist-upgrade
  chroot $R apt-get install -y --no-install-recommends linux-image-virtual initramfs-tools casper systemd-sysv udev dbus kmod \
    grub2-common grub-pc-bin grub-efi-amd64-bin grub-common parted dosfstools e2fsprogs squashfs-tools openssl netplan.io systemd-timesyncd \
    iproute2 iputils-ping systemd-resolved nftables sudo tzdata less nano ca-certificates
  # display, storage and network drivers for the common hypervisors
  chroot $R sh -c 'apt-get install -y --no-install-recommends linux-modules-extra-$(ls /lib/modules | tail -1)'
  cleanup
  rm -f "${R:?}/usr/sbin/policy-rc.d"
  touch $W/.base
fi
install -m755 $HERE/../target/release/grc $R/usr/local/bin/grc
install -m755 $F/grc-install $F/grc-cert $F/grc-reset-admin $R/usr/local/sbin/
install -m644 $F/grc.service $F/grc-cert.service $F/grc-backup.service $F/grc-backup.timer $F/grc-installer.service $R/etc/systemd/system/
install -m755 $F/nftables.conf $R/etc/nftables.conf
chroot $R id grc >/dev/null 2>&1 || chroot $R useradd --system --home-dir /var/lib/grc --shell /usr/sbin/nologin grc
chroot $R systemctl enable grc-cert.service grc.service grc-backup.timer grc-installer.service nftables.service systemd-networkd.service systemd-resolved.service systemd-timesyncd.service
ln -sf /usr/share/zoneinfo/Asia/Ho_Chi_Minh $R/etc/localtime; echo Asia/Ho_Chi_Minh > $R/etc/timezone
echo "$NAME" > $R/etc/hostname
mkdir -p "$R/usr/share/doc/$NAME" "$R/etc/default"
"$CI" notices "$DIST/cargo.json" > "$R/usr/share/doc/$NAME/THIRD-PARTY-NOTICES.txt"
"$CI" list "$R" "$NAME" "$VERSION" "$DIST/cargo.json" > "$DIST/$NAME-$VERSION-amd64.cdx.json"
echo "GRUB_DISTRIBUTOR=\"$NAME $VERSION\"" > "$R/etc/default/grub"
# Without these the installer finds no disk or network on that hypervisor.
for driver in vmxnet3 vmw_pvscsi mptspi e1000 e1000e hv_netvsc hv_storvsc virtio_net virtio_blk virtio_scsi ahci nvme; do
  chroot $R modinfo -k "$(ls $R/lib/modules)" "$driver" > /dev/null || { echo "Driver $driver is missing in the image" >&2; exit 1; }
done
printf '%s   -   https://\\4/\nConsole user: grcadmin   (reset web password: sudo grc-reset-admin)\n\n' "$NAME $VERSION" > $R/etc/issue
chroot $R apt-get clean
# nothing from the build host may end up in the image
ln -sfn ../run/systemd/resolve/stub-resolv.conf "${R:?}/etc/resolv.conf"
# Nothing that must be unique per machine may be in the image: with the same id two machines get the same address from DHCP.
rm -f "${R:?}/var/lib/dbus/machine-id" "$R/var/lib/systemd/random-seed"
: > "$R/etc/machine-id"
find "$R/var/log" -type f -exec truncate -s 0 {} +

# A fresh image directory on every run
I=$(mktemp -d /var/tmp/grc-iso/image.XXXXXX); chmod 755 "$I"
mkdir -p "$I/casper" "$I/boot/grub"
cp $R/boot/vmlinuz-* "$I/casper/vmlinuz"
cp $R/boot/initrd.img-* "$I/casper/initrd"
mksquashfs $R "$I/casper/filesystem.squashfs" -comp xz -noappend -quiet -no-progress -wildcards -e 'boot/initrd.img-*' 'var/lib/apt/lists/*' 'var/cache/apt/*.bin' 'tmp/*' 'etc/.resolv.conf.systemd-resolved.bak' 'run/*'
# An installed machine is updated from here: sudo mount /dev/sr0 /mnt && sudo /mnt/update/grc update
mkdir "$I/update"
cp $R/usr/local/bin/grc $F/grc-cert $F/grc-reset-admin $F/grc.service $F/grc-cert.service $F/grc-backup.service $F/grc-backup.timer "$I/update/"
chmod 755 "$I"/update/{grc,grc-cert,grc-reset-admin}
(cd "$I/update" && sha256sum -- * > /var/tmp/grc-iso/sums && mv /var/tmp/grc-iso/sums SHA256SUMS)
sed "s/@PRODUCT@/$NAME $VERSION/" > "$I/boot/grub/grub.cfg" <<'G'
set default=0
set timeout=5
menuentry "Install @PRODUCT@ (ERASES THE CHOSEN DISK)" {
  linux /casper/vmlinuz boot=casper quiet noprompt fsck.mode=skip ---
  initrd /casper/initrd
}
menuentry "Install @PRODUCT@ - serial console (ttyS0)" {
  linux /casper/vmlinuz boot=casper quiet noprompt fsck.mode=skip console=tty0 console=ttyS0,115200 ---
  initrd /casper/initrd
}
G
grub-mkrescue -o "$ISO" "$I" -- -volid "$NAME-$VERSION"
ls -lh "$ISO"
