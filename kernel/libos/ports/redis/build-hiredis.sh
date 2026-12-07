#!/bin/bash
# SPDX-License-Identifier: MPL-2.0
set -eu
cd "$(dirname "$0")"
root=$(realpath ..)
sdk="$root/sdk/wasi-sdk-27.0-x86_64-linux"
mkdir -p hiredis
for unit in alloc async hiredis net read sds sockcompat; do
    "$sdk/bin/clang" --target=wasm32-wasip1 -O2 -std=gnu11 -ffunction-sections -fdata-sections \
        -I"$root/../stage42/compat" -include "$root/wasi-inet-port.h" \
        -c "$root/foreground-source/deps/hiredis/$unit.c" -o "hiredis/$unit.o"
done
"$sdk/bin/llvm-ar" rcs hiredis/libhiredis.a hiredis/*.o
