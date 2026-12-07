#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Build the Memcached ELF using an x86_64 musl compiler and static libevent.
set -euo pipefail

if [ "$#" -ne 5 ]; then
    echo "Usage: $0 MEMCACHED_TARBALL MUSL_CC LIBEVENT_INCLUDE LIBEVENT_LIB NEW_OUTPUT" >&2
    exit 2
fi

archive=$(realpath -e -- "$1")
compiler=$(realpath -e -- "$2")
event_include=$(realpath -e -- "$3")
event_lib=$(realpath -e -- "$4")
printf '%s  %s\n' 50f08b879d4f9d36dea9d905e9eaade15c708e38db7e9a73fc21dc8b45395de7 "$archive" \
    | sha256sum --check --status
test -x "$compiler"
test -f "$event_include/event2/event.h"
test -f "$event_lib/libevent.a"
target=$("$compiler" -dumpmachine)
case "$target" in
    x86_64-*-linux-musl) ;;
    *) echo "Expected an x86_64 Linux musl compiler, got $target" >&2; exit 2 ;;
esac

mkdir -- "$5"
output=$(realpath -e -- "$5")
tar -xzf "$archive" -C "$output"
cd "$output/memcached-1.6.42"

CC="$compiler" CPPFLAGS="-I$event_include" LDFLAGS="-L$event_lib -static -no-pie" \
    ./configure --build=x86_64-pc-linux-gnu --host="$target" --disable-docs \
    >"$output/configure.log" 2>&1
make -j2 memcached >"$output/build.log" 2>&1
readelf -hW -lW memcached >"$output/elf.txt"
if grep -Eq '^[[:space:]]+(INTERP|DYNAMIC)[[:space:]]' "$output/elf.txt"; then
    echo "Memcached was linked with a dynamic loader" >&2
    exit 1
fi
cp memcached "$output/memcached.elf"
"$output/memcached.elf" -V
sha256sum "$output/memcached.elf"
