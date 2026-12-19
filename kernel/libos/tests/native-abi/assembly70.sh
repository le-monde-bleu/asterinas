#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Check all public static ELF modes from one freshly prepared guest.
set -euo pipefail
if (( $# != 2 )); then
    echo "usage: bash assembly70.sh BUILD/guest NEW_OUTPUT" >&2
    exit 2
fi
port=$(cd "$(dirname "$0")/../../ports/memcached" && pwd)
source "$port/profiles.sh"
mkdir "$2"
out=$(realpath "$2")
cp -r "$1" "$out/guest"
cd "$out/guest"
cmp src/lib.rs "$port/guest/src/lib.rs"
cp "$port/../thumbnailer/thumbnail_http.rs" "$port/../graph-bfs/graph_http.rs" \
   "$port/../picoserve/src/transport.rs" src/
touch input.jpg
export CARGO_INCREMENTAL=0
for mode in "${guest_profiles[@]}" redis-rdb redis-aof redis-aof-default object-private; do
    guest_profile "$mode"
    tree="$out/$mode.tree"
    cargo tree --locked --target x86_64-unknown-none -e normal --prefix none "${features[@]}" >"$tree"
    cargo tree --locked --target x86_64-unknown-none -e normal -f '{p} {f}' "${features[@]}" >"$out/$mode.features"
    if grep -q '^aster-core ' "$tree"; then exit 1; fi
    for dep in fd-table task-abi vm-abi event-wait deadline-queue linux-ops io-abi; do
        grep -q "^aster-$dep " "$tree" || { echo "$mode missing $dep"; exit 1; }
    done
    case "$mode" in
        memcached|iperf3|*-http|nginx|nginx-quit-check|redis|redis-rdb|redis-aof|redis-aof-default) net=1 ;;
        *) net=0 ;;
    esac
    case "$mode" in
        object-event) file=0 ;;
        object-*|sqlite*|smp-check|multi-read-check|exit-read-check|rollback-check|withdraw-check|ext2-recovery-check|nginx*|redis-rdb|redis-aof|redis-aof-default) file=1 ;;
        *) file=0 ;;
    esac
    [[ $(grep -m1 -c '^aster-bigtcp ' "$tree" || :) == "$net" ]]
    [[ $(grep -m1 -c '^aster-open-file ' "$tree" || :) == "$file" ]]
    # thumbnailer-http consumes the Ext2 layout via aster-libos directly.
    # It must not acquire ordinary guest file descriptors.
    vfs=$file
    if [[ $mode == thumbnailer-http ]]; then
        vfs=1
        grep -q '^aster-ext2 ' "$tree"
        grep -q 'aster-vfs .*block-layout' "$out/$mode.features"
    fi
    [[ $(grep -m1 -c '^aster-vfs ' "$tree" || :) == "$vfs" ]]
    case "$mode" in
        sqlite*|smp-check|rollback-check|multi-read-check|exit-read-check|withdraw-check|ext2-recovery-check|redis-rdb|redis-aof|redis-aof-default) locks=1 ;;
        *) locks=0 ;;
    esac
    [[ $(grep -m1 -c 'aster-vfs .*record-lock' "$out/$mode.features" || :) == "$locks" ]]
    if [[ $mode == nginx* || $mode == redis || $mode == thumbnailer-http ]]; then
        ! grep -q 'aster-vfs .*page-cache' "$out/$mode.features" || exit 1
    fi
    if [[ $mode == object-private || $mode == object-map ]]; then
        grep -q 'file-map' "$out/$mode.features"
        if [[ $mode == object-private ]]; then
            ! grep -q 'aster-vfs .*page-cache' "$out/$mode.features" || exit 1
        else
            grep -q 'aster-vfs .*page-cache' "$out/$mode.features"
        fi
    fi
    root_features=$(head -1 "$out/$mode.features")
    if [[ $mode == redis-rdb || $mode == redis-aof || $mode == redis-aof-default ]]; then
        grep -q '^aster-ext2 ' "$tree"
        [[ $root_features == *disk-file* && $root_features == *redis-runtime* ]]
    elif [[ $mode == redis || $mode == nginx* ]]; then
        [[ $root_features != *file-map* && $root_features != *disk-file* ]]
        ! grep -q '^aster-ext2 ' "$tree" || exit 1
    fi
    if [[ $mode == nginx* ]]; then
        ! grep -Eq '(^|[ ,])sqlite([, ]|$)|sqlite-common|disk-file' "$out/$mode.features" || exit 1
    fi
    cargo osdk check -- --locked "${features[@]}" >"$out/$mode.check" 2>&1 || {
        tail -12 "$out/$mode.check"; exit 1
    }
    echo "PASS $mode network=$net file=$file"
done
for pair in ipc,network file-service clock,sqlite sqlite,sqlite-ext2 nginx,redis \
    graph-bfs,redis graph-bfs,sqlite nginx,smp-check sqlite-speedtest,rollback-check \
    multi-read-check,exit-read-check withdraw-check,ext2-recovery-check \
    shared-page-cache,disk-file ram-file,disk-file object-file,sqlite-ext2 file-service,file-map \
    redis,redis-rdb redis,redis-aof redis-rdb,redis-aof redis-rdb,redis-aof-default redis,redis-aof-default redis-runtime redis-aof,sqlite-ext2; do
    log="$out/reject-$pair.log"
    if cargo osdk check -- --locked --no-default-features --features "$pair" >"$log" 2>&1; then
        echo "unexpected success $pair"; exit 1
    fi
    grep -Eq '^error: (local IPC requires|file-service requires|clock must|select a single SQLite|select one native|incompatible guest)' "$log" || { tail "$log"; exit 1; }
    echo "REJECT $pair"
done
