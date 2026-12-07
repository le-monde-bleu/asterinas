#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail
if [ "$#" -ne 3 ]; then
    echo "usage: $0 ASTERINAS_LINUX_ABI_ISO STATIC_SPEEDTEST_ELF NEW_OUTPUT" >&2
    exit 2
fi

base=$(realpath -e -- "$1")
elf=$(realpath -e -- "$2")
mkdir -- "$3"
cd -- "$3"
mkdir -p root tree/boot/grub
for path in /boot/asterinas-osdk-bin /boot/initramfs.cpio.gz; do
    xorriso -osirrox on -indev "$base" -extract "$path" "tree$path" >>extract.log 2>&1
done
(cd root && gzip -dc ../tree/boot/initramfs.cpio.gz | cpio -idm --quiet)
install -D -- "$elf" root/benchmark/bin/sqlite-speedtest1
cat >root/init <<'INIT'
#!/bin/sh
set -eu
trap '/bin/busybox poweroff -f' EXIT
mount -t proc proc /proc
mount -t devtmpfs devtmpfs /dev
size= backend=
for arg in $(cat /proc/cmdline); do
    case "$arg" in
        libos.sqlite_scale=*) size=${arg#*=} ;;
        libos.sqlite_backend=*) backend=${arg#*=} ;;
    esac
done
mkdir -p /volume
case "$backend" in
    ramfs) mount -t tmpfs tmpfs /volume ;;
    ext2) mount -t ext2 /dev/vda /volume ;;
    *) exit 2 ;;
esac
grep ' /volume ' /proc/mounts
test ! -e /volume/probe.db
status=0
/benchmark/bin/sqlite-speedtest1 "$size" 65536 /volume/probe.db || status=$?
umount /volume
printf 'SQLITE_LINUX_EXIT %s\n' "$status"
INIT
chmod +x root/init
(cd root && find . -print0 | cpio --null --quiet -o -H newc | gzip -1) >tree/boot/initramfs.cpio.gz
for backend in ramfs ext2; do
    for size in 1 1000; do
        cat >tree/boot/grub/grub.cfg <<GRUB
set timeout=0
menuentry "Asterinas SQLite Linux ABI" {
    multiboot2 /boot/asterinas-osdk-bin earlycon console=ttyS0 loglevel=warn PATH=/bin libos.sqlite_scale=$size libos.sqlite_backend=$backend
    module2 --nounzip /boot/initramfs.cpio.gz
    boot
}
GRUB
        grub-mkrescue -o "$backend-$size.iso" tree >"$backend-$size.grub.log" 2>&1
    done
done
sha256sum "$base" "$elf" ./*.iso >sha256.txt
