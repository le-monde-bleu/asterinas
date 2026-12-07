#!/bin/bash
# SPDX-License-Identifier: MPL-2.0
set -eu
w=$1
src="$w/stage43/foreground-source/src"
out="$w/stage43/full-wasi-profile-inventory"
sdk="$w/stage43/sdk/wasi-sdk-27.0-x86_64-linux"
mkdir -p "$out"
cd "$src"
grep '^REDIS_SERVER_OBJ=' Makefile | cut -d= -f2 | tr ' ' '\n' | sed -n 's/\.o$//p' >"$out/objects"
export w sdk out
xargs -P 4 -n 1 bash -c '
    unit=$0
    status=0
    "$sdk/bin/clang" --target=wasm32-wasip1 -std=gnu11 -D_WASI_EMULATED_SIGNAL \
        -DASTER_REDIS_FOREGROUND_BIO -DASTER_REDIS_FOREGROUND_WASI -DUSE_OPENSSL=0 -DBUILD_TLS_MODULE=0 -D_WASI_EMULATED_PROCESS_CLOCKS -O0 -ferror-limit=8 \
        -I"$w/stage43/include" -I"$w/stage42/compat" -I../deps/hiredis -I../deps/linenoise \
        -I../deps/lua/src -I../deps/hdr_histogram -I../deps/fpconv -I../deps/xxhash \
        -I../deps/lzf -I../deps/fast_float -I../deps/tre -I../deps/ryu -c "$unit.c" \
        -o "$out/$unit.o" >"$out/$unit.log" 2>&1 || status=$?
    printf "%s\n" "$status" >"$out/$unit.status"
' <"$out/objects"
while read -r unit; do
    printf '%s\t' "$unit"
    cat "$out/$unit.status"
done <"$out/objects" >"$out/status.tsv"
