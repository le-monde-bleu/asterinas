#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 4 ]; then
    echo "usage: $0 NATIVE_ISO SEBS_INPUT_PY OVMF NEW_OUTPUT" >&2
    exit 2
fi

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
base=$(realpath -e -- "$1")
sebs=$(realpath -e -- "$2")
ovmf=$(realpath -e -- "$3")
mkdir -- "$4"
cd -- "$4"
mkdir -p tree/boot/grub
xorriso -osirrox on -indev "$base" -extract /boot/aster-libos-graph-bfs-osdk-bin \
    tree/boot/aster-libos-graph-bfs-osdk-bin >extract.log 2>&1
xorriso -osirrox on -indev "$base" -extract /boot/grub/grub.cfg base-grub.cfg >>extract.log 2>&1
sha256sum "$base" "$sebs" "$ovmf" tree/boot/aster-libos-graph-bfs-osdk-bin >sha256.txt
qemu-system-x86_64 --version >qemu-version.txt

for size in 10 10000 100000; do
    mkdir "$size"
    sed -E "s/(^[[:space:]]*multiboot2 .*)$/\1 libos.graph_bfs_size=$size/" base-grub.cfg \
        >tree/boot/grub/grub.cfg
    grep -F "libos.graph_bfs_size=$size" tree/boot/grub/grub.cfg >"$size/kernel-arguments.txt"
    (
        cd "$size"
        grub-mkrescue -o native.iso ../tree >grub.log 2>&1
        sha256sum native.iso >sha256.txt
        qemu=(
            qemu-system-x86_64 -machine q35,accel=kvm -cpu host -smp 1 -m 1024
            -bios "$ovmf" -cdrom native.iso -display none -monitor none -nic none
            -serial file:serial.log -no-reboot -device isa-debug-exit,iobase=0xf4,iosize=0x04
        )
        printf '%q ' "${qemu[@]}" >qemu.command
        status=0
        timeout 180 "${qemu[@]}" >qemu.log 2>&1 || status=$?
        printf '%s\n' "$status" >qemu.status
        if [ "$status" -ne 33 ]; then
            tail -n 12 serial.log | cut -c1-180
            exit 1
        fi
        python3 -B "$port/verify.py" "$sebs" serial.log results "$size" | tee verified.json
        rm -- native.iso
    )
done
