#!/bin/sh
# SPDX-License-Identifier: MPL-2.0

set -eu
if [ "$#" -ne 3 ]; then
    echo "usage: $0 WASI_SDK SQLITE_AMALGAMATION OUTPUT_WASM" >&2
    exit 2
fi
sdk=$1
amalgamation=$2
output=$3
source_dir=$(CDPATH='' cd -- "$(dirname -- "$0")" && pwd)
imports=$(mktemp)
trap 'rm -f "$imports"' EXIT
printf '%s\n' file_open file_close file_read file_write file_size file_sync file_delete file_set_len > "$imports"
"$sdk/bin/clang" -O2 -mexec-model=reactor -DSQLITE_OS_OTHER=1 -DSQLITE_THREADSAFE=0 \
    -DSQLITE_OMIT_WAL -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_TEMP_STORE=3 \
    -I "$amalgamation" "$source_dir/transaction.c" "$amalgamation/sqlite3.c" \
    -Wl,--allow-undefined-file="$imports" -Wl,--export=probe -Wl,--max-memory=16777216 \
    -o "$output"
