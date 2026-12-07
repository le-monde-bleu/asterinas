#!/bin/bash
# SPDX-License-Identifier: MPL-2.0
set -eu
w=$1
root="$w/stage43"
sdk="$root/sdk/wasi-sdk-27.0-x86_64-linux"
upstream=$root/foreground-source
deps="$root/foreground-source/deps"
out="$root/wasi-deps"
mkdir -p "$out"
opts=(--target=wasm32-wasip1 -O2 -ffunction-sections -fdata-sections)
compile() {
    local unit=$1
    "$sdk/bin/clang" "${opts[@]}" -c "$deps/$unit/$2.c" -o "$out/$2.o"
}
compile fpconv fpconv_dtoa
compile xxhash xxhash
"$sdk/bin/clang" --target=wasm32-wasip1 -O2 -std=gnu11 '-DHDR_MALLOC_INCLUDE="hdr_redis_malloc.h"' \
    -I"$root/foreground-source/src" -c "$deps/hdr_histogram/hdr_histogram.c" -o "$out/hdr_histogram.o"
test -d "$out/lua" || cp -r "$upstream/deps/lua" "$out/lua"
chmod -R u+w "$out/lua"
