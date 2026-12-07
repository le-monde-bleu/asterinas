#!/bin/bash
# SPDX-License-Identifier: MPL-2.0
set -eu
cd "$(dirname "$0")"
root=$(realpath ..)
sdk="$root/sdk/wasi-sdk-27.0-x86_64-linux"
objects=()
while read -r unit; do
    case "$unit" in
        anet) object="$root/full-anet.o" ;;
        rdb|aof|config|eval|sentinel|redis-check-rdb|module|debug|memtest)
            object="$root/wasi-process-objects/$unit.o" ;;
        *) object="$root/full-wasi-profile-inventory/$unit.o" ;;
    esac
    if ! test -s "$object"; then
        echo "Missing Redis object: $object" >&2
        if test -f "${object%.o}.log"; then
            cat "${object%.o}.log" >&2
        fi
        exit 1
    fi
    objects+=("$object")
done <"$root/full-wasi-profile-inventory/objects"
test "${#objects[@]}" = 116
"$sdk/bin/wasm-ld" -r -o "$root/redis-server-combined.o" "${objects[@]}"
