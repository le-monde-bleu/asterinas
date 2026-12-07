#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 7 ]; then
    echo "usage: $0 LINUX_ISO NATIVE_ISO STATIC_ELF INPUT_JPEG DJPEG OVMF NEW_OUTPUT_DIR" >&2
    exit 2
fi

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
linux=$(realpath -e -- "$1")
native=$(realpath -e -- "$2")
elf=$(realpath -e -- "$3")
input=$(realpath -e -- "$4")
djpeg=$(realpath -e -- "$5")
ovmf=$(realpath -e -- "$6")
mkdir -- "$7"
cd -- "$7"

sha256sum "$linux" "$native" "$elf" "$input" "$djpeg" "$ovmf" >sha256.txt
qemu-system-x86_64 --version >qemu-version.txt
"$elf" 200 200 <"$input" >reference.jpg

for mode in linux native; do
    image=${!mode}
    command=(
        qemu-system-x86_64 -machine q35,accel=kvm -cpu host -smp 1 -m 1024
        -bios "$ovmf" -cdrom "$image" -display none -monitor none -nic none
        -serial "file:$mode.serial.log" -no-reboot
        -device isa-debug-exit,iobase=0xf4,iosize=0x04
    )
    printf '%q ' "${command[@]}" >"$mode.command"
    printf '\n' >>"$mode.command"
    status=0
    timeout 90 "${command[@]}" >"$mode.qemu.log" 2>&1 || status=$?
    printf '%s\n' "$status" >"$mode.status"
    if [ "$mode" = native ]; then
        test "$status" -eq 33
        if grep -aEq 'unsupported syscall|user task [0-9]+ stopped|panic' "$mode.serial.log"; then
            exit 1
        fi
    else
        test "$status" -eq 0 || test "$status" -eq 33
        tr -d '\r' <"$mode.serial.log" | grep -ax 'THUMBNAIL_EXIT=0'
    fi
done

python3 "$port/verify.py" "$djpeg" "$input" reference.jpg linux.serial.log native.serial.log files \
    | tee verified.json
