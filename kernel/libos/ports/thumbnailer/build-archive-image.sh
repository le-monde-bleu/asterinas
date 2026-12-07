#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 3 ]; then
    echo "usage: $0 VIRTIOFS_ISO INPUT_JPEG NEW_OUTPUT_DIR" >&2
    exit 2
fi

base=$(realpath -e -- "$1")
input=$(realpath -e -- "$2")
mkdir -- "$3"
cd -- "$3"
mkdir -p root/in tree/boot/grub
install -- "$input" "root/in/${input##*/}"
(cd root && printf '%s\0' "in/${input##*/}" | cpio --null --quiet --owner=0:0 -o -H newc) \
    >tree/boot/input.cpio
for path in /boot/aster-libos-thumbnailer-http-osdk-bin /boot/grub/grub.cfg; do
    xorriso -osirrox on -indev "$base" -extract "$path" "tree$path" >>extract.log 2>&1
done
sed -i '/^[[:space:]]*multiboot2 .*$/a\    module2 --nounzip /boot/input.cpio' tree/boot/grub/grub.cfg
grep -F 'module2 --nounzip /boot/input.cpio' tree/boot/grub/grub.cfg
grub-mkrescue -o archive.iso tree >grub.log 2>&1
sha256sum "$base" "$input" tree/boot/input.cpio tree/boot/aster-libos-thumbnailer-http-osdk-bin \
    archive.iso >sha256.txt
