#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail
if [ "$#" -ne 3 ]; then
    echo "usage: $0 ASTERINAS_LINUX_ABI_ISO STATIC_ELF NEW_OUTPUT" >&2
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
install -D -- "$elf" root/benchmark/bin/graph-bfs
cat >root/init <<'INIT'
#!/bin/sh
for size in 10 10000 100000; do
    printf 'BFS-SIZE %s\n' "$size"
    status=0
    /benchmark/bin/graph-bfs "$size" 42 || status=$?
    printf 'BFS-EXIT %s %s\n' "$size" "$status"
done
exec /bin/busybox poweroff -f
INIT
chmod +x root/init
cat >tree/boot/grub/grub.cfg <<'GRUB'
set timeout=0
menuentry "Asterinas graph BFS Linux ABI" {
    multiboot2 /boot/asterinas-osdk-bin earlycon console=ttyS0 loglevel=warn PATH=/bin
    module2 --nounzip /boot/initramfs.cpio.gz
    boot
}
GRUB
(cd root && find . -print0 | cpio --null --quiet -o -H newc | gzip -1) >tree/boot/initramfs.cpio.gz
grub-mkrescue -o reference.iso tree >grub.log 2>&1
sha256sum "$base" "$elf" reference.iso >sha256.txt
