#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0

set -euo pipefail

if [ "$#" -ne 3 ]; then
    echo "usage: $0 IPERF_3_20_TARBALL MUSL_CC NEW_OUTPUT_DIR" >&2
    exit 2
fi

archive=$(realpath -e -- "$1")
compiler=$(realpath -e -- "$2")
source_hash=3acc572d1ecca4e0b20359c7bf0132ddc80d982efeee20c86f6726a9a6094388
printf '%s  %s\n' "$source_hash" "$archive" | sha256sum --check

target=$("$compiler" -dumpmachine)
case "$target" in
    x86_64-*-linux-musl) ;;
    *) echo "expected an x86-64 Linux musl compiler, got $target" >&2; exit 2 ;;
esac

mkdir -- "$3"
output=$(realpath -e -- "$3")
tar -xf "$archive" -C "$output"
cd "$output/iperf-3.20"

# The three repository cases use TCP and UDP without authentication.
CC="$compiler" LDFLAGS="-static -no-pie" \
    ./configure --build=x86_64-pc-linux-gnu --host="$target" \
    --enable-static-bin --disable-shared --without-sctp --without-openssl \
    >"$output/configure.log" 2>&1
make -j2 >"$output/build.log" 2>&1

readelf -hW -lW src/iperf3 >"$output/elf.txt"
if grep -Eq '^[[:space:]]+(INTERP|DYNAMIC)[[:space:]]' "$output/elf.txt"; then
    echo "iperf3 was linked with a dynamic loader" >&2
    exit 1
fi

cp src/iperf3 "$output/iperf3.elf"
"$output/iperf3.elf" --version | tee "$output/version.txt"
(cd "$output" && sha256sum iperf3.elf) >"$output/sha256.txt"
