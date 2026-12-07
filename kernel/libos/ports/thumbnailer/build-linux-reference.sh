#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 4 ]; then
    echo "usage: $0 ASTERINAS_LINUX_ABI_ISO STATIC_ELF INPUT_JPEG NEW_OUTPUT_DIR" >&2
    exit 2
fi

base=$(realpath -e -- "$1")
elf=$(realpath -e -- "$2")
input=$(realpath -e -- "$3")
mkdir -- "$4"
cd -- "$4"
mkdir -p root tree/boot/grub
for path in /boot/asterinas-osdk-bin /boot/initramfs.cpio.gz; do
    xorriso -osirrox on -indev "$base" -extract "$path" "tree$path" >>extract.log 2>&1
done
(cd root && gzip -dc ../tree/boot/initramfs.cpio.gz | cpio -idm --quiet)
install -D -- "$elf" root/benchmark/bin/thumbnail
install -D -- "$input" root/benchmark/data/input.jpg
cat >root/init <<'INIT'
#!/bin/sh
status=0
/benchmark/bin/thumbnail 200 200 --hex < /benchmark/data/input.jpg || status=$?
echo "THUMBNAIL_EXIT=$status"
exec /bin/busybox poweroff -f
INIT
chmod +x root/init
cat >tree/boot/grub/grub.cfg <<'GRUB'
set timeout=0
menuentry "Asterinas thumbnailer Linux ABI" {
    multiboot2 /boot/asterinas-osdk-bin earlycon console=ttyS0 loglevel=warn PATH=/bin
    module2 --nounzip /boot/initramfs.cpio.gz
    boot
}
GRUB
(cd root && find . -print0 | cpio --null --quiet -o -H newc | gzip -1) >tree/boot/initramfs.cpio.gz
grub-mkrescue -o reference.iso tree >grub.log 2>&1
sha256sum "$base" "$elf" "$input" reference.iso >sha256.txt
