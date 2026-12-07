#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail
if [ "$#" -ne 4 ]; then
    echo "usage: $0 MUSL_CC SQLITE_AMALGAMATION SPEEDTEST1_C NEW_OUTPUT" >&2
    exit 2
fi

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
cc=$(command -v -- "$1")
amalgamation=$(realpath -e -- "$2")
speedtest=$(realpath -e -- "$3")
case "$("$cc" -dumpmachine)" in
    x86_64-*-linux-musl) ;;
    *) echo "required x86-64 musl toolchain" >&2; exit 2 ;;
esac

mkdir -- "$4"
cd -- "$4"
sha256sum "$speedtest" "$amalgamation/sqlite3.c" "$amalgamation/sqlite3.h" >sources.sha256
"$cc" -O2 -Dmain=speedtest_main -I"$amalgamation" -c "$speedtest" -o speedtest1.o
"$cc" -O2 -static -no-pie -DSQLITE_THREADSAFE=0 -DSQLITE_OMIT_WAL \
    -DSQLITE_OMIT_LOAD_EXTENSION -DSQLITE_TEMP_STORE=3 \
    -DSQLITE_DEFAULT_PAGE_SIZE=4096 -DSQLITE_DEFAULT_SYNCHRONOUS=2 \
    -I"$amalgamation" "$amalgamation/sqlite3.c" "$port/speedtest.c" \
    "$port/speedtest-linux.c" speedtest1.o -lm -o sqlite-speedtest1.elf
readelf -lW sqlite-speedtest1.elf >elf.txt
if grep -Eq '^[[:space:]]+(INTERP|DYNAMIC)[[:space:]]' elf.txt; then
    echo "expected a static ELF" >&2
    exit 1
fi
sha256sum sqlite-speedtest1.elf >sha256.txt
