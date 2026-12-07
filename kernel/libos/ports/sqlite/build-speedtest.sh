#!/bin/sh
# SPDX-License-Identifier: MPL-2.0

set -eu
if [ "$#" -ne 4 ] && [ "$#" -ne 5 ]; then
    echo "usage: $0 WASI_SDK SQLITE_AMALGAMATION SPEEDTEST1_C OUTPUT_WASM [MAX_MEMORY_MIB]" >&2
    exit 2
fi
sdk=$1
amalgamation=$2
speedtest=$3
output=$4
memory_mib=${5-128}
case $memory_mib in
    ''|0*|*[!0-9]*|?????*)
        echo 'MAX_MEMORY_MIB must be an integer from 128 through 1024' >&2
        exit 2
        ;;
esac
if [ "$memory_mib" -lt 128 ] || [ "$memory_mib" -gt 1024 ]; then
    echo 'MAX_MEMORY_MIB must be an integer from 128 through 1024' >&2
    exit 2
fi
memory_bytes=$((memory_mib * 1024 * 1024))
source_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -f "$work/imports" "$work/speedtest1.o"; rmdir "$work"' EXIT
printf '%s\n' file_open file_close file_read file_write file_size file_sync file_delete \
    file_set_len elapsed_microseconds > "$work/imports"
"$sdk/bin/clang" -O2 -Dmain=speedtest_main -I "$amalgamation" -c "$speedtest" -o "$work/speedtest1.o"
"$sdk/bin/clang" -O2 -mexec-model=reactor -DSQLITE_OS_OTHER=1 -DSQLITE_THREADSAFE=0 \
    -DSQLITE_DEFAULT_PAGE_SIZE=4096 -DSQLITE_DEFAULT_SYNCHRONOUS=2 \
    -DSQLITE_OMIT_WAL -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_TEMP_STORE=3 -DLIBOS_SPEEDTEST \
    -I "$amalgamation" "$source_dir/speedtest.c" "$source_dir/transaction.c" \
    "$work/speedtest1.o" "$amalgamation/sqlite3.c" \
    -Wl,--allow-undefined-file="$work/imports" -Wl,--export=run_speedtest -Wl,--export=run_speedtest_with_cache \
    -Wl,--max-memory="$memory_bytes" -o "$output"
