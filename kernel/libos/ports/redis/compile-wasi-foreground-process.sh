#!/bin/bash
# SPDX-License-Identifier: MPL-2.0
set -eu
w=$1
root="$w/stage43"
src="$root/foreground-source/src"
sdk="$root/sdk/wasi-sdk-27.0-x86_64-linux"
mkdir -p "$root/wasi-process-objects"
cd "$src"
for unit in rdb aof config eval sentinel redis-check-rdb module; do
    "$sdk/bin/clang" --target=wasm32-wasip1 -O2 -std=gnu11 -D_WASI_EMULATED_SIGNAL \
        -D_WASI_EMULATED_PROCESS_CLOCKS -DASTER_REDIS_FOREGROUND_BIO -DASTER_REDIS_FOREGROUND_WASI \
        -ferror-limit=0 -I"$root/include" -I"$w/stage42/compat" -I../deps/hiredis \
        -I../deps/linenoise -I../deps/lua/src -I../deps/hdr_histogram -I../deps/fpconv \
        -I../deps/xxhash -I../deps/lzf -I../deps/fast_float -I../deps/tre -I../deps/ryu \
        -include "$root/wasi-foreground-process.h" \
        -c "$unit.c" -o "$root/wasi-process-objects/$unit.o" >"$root/wasi-process-objects/$unit.log" 2>&1 || {
        cat "$root/wasi-process-objects/$unit.log" >&2
        exit 1
    }
    printf '%s\t%s\n' "$unit" 0
done
