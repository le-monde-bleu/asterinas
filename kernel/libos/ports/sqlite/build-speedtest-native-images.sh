#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail
if [ "$#" -ne 2 ]; then
    echo "usage: $0 SPEEDTEST_WASM NEW_OUTPUT" >&2
    exit 2
fi

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
export SQLITE_PROBE_WASM
SQLITE_PROBE_WASM=$(realpath -e -- "$1")
mkdir -- "$2"
output=$(realpath -e -- "$2")
cd -- "$port"

for backend in ramfs ext2; do
    bundle="$output/bundle-$backend"
    features="$backend,speedtest"
    cargo tree --locked --target x86_64-unknown-none --features "$features" -e normal --prefix none \
        >"$output/$backend-deps.txt"
    if grep -q '^aster-core ' "$output/$backend-deps.txt"; then
        exit 1
    fi
    cargo osdk build --release --features "$features" --output "$bundle" \
        --kcmd-args=loglevel=warn --kcmd-args=libos.sqlite_cache_pages=65536 \
        --kcmd-args=libos.sqlite_file_mib=512 --kcmd-args=libos.sqlite_fuel=50000000000000 \
        >"$output/$backend-build.log" 2>&1
    tree="$bundle/iso_root"
    config="$tree/boot/grub/grub.cfg"
    cp -- "$config" "$output/$backend-base.grub.cfg"
    for size in 1 1000; do
        sed -E "s/(^[[:space:]]*multiboot2 [^ ]*)/\1 libos.sqlite_scale=$size/" \
            "$output/$backend-base.grub.cfg" >"$config"
        grep -F "libos.sqlite_scale=$size" "$config" >"$output/$backend-$size.grub.cfg"
        grub-mkrescue -o "$output/$backend-$size.iso" "$tree" >"$output/$backend-$size.grub.log" 2>&1
    done
    cp -- "$output/$backend-base.grub.cfg" "$config"
done
sha256sum "$SQLITE_PROBE_WASM" "$output"/*.iso >"$output/sha256.txt"
