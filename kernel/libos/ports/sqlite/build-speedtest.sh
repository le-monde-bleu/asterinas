#!/bin/sh
# SPDX-License-Identifier: MPL-2.0

set -eu
if [ "$#" -ne 4 ]; then
    echo "usage: $0 WASI_SDK SQLITE_AMALGAMATION SPEEDTEST1_C OUTPUT_WASM" >&2
    exit 2
fi
sdk=$1
amalgamation=$2
speedtest=$3
output=$4
source_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -f "$work/imports" "$work/speedtest1.o"; rmdir "$work"' EXIT
printf '%s\n' file_open file_close file_read file_write file_size file_sync file_delete \
    file_set_len elapsed_microseconds > "$work/imports"
"$sdk/bin/clang" -O2 -Dmain=speedtest_main -I "$amalgamation" -c "$speedtest" -o "$work/speedtest1.o"
"$sdk/bin/clang" -O2 -mexec-model=reactor -DSQLITE_OS_OTHER=1 -DSQLITE_THREADSAFE=0 \
    -DSQLITE_OMIT_WAL -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_TEMP_STORE=3 -DLIBOS_SPEEDTEST \
    -I "$amalgamation" "$source_dir/speedtest.c" "$source_dir/transaction.c" \
    "$work/speedtest1.o" "$amalgamation/sqlite3.c" \
    -Wl,--allow-undefined-file="$work/imports" -Wl,--export=run_speedtest \
    -Wl,--max-memory=134217728 -o "$output"
