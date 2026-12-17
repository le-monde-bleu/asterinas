#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Embed a static service ELF into a native Asterinas LibOS image.
set -euo pipefail

service=memcached
features=()
kernel_args=()
if [[ "${1:-}" =~ ^--(redis|nginx|nginx-quit-check|sqlite-speedtest)$ ]]; then
    service=${1#--}
    features=(--no-default-features --features "$service")
    shift
elif [ "${1:-}" = --dma-check ]; then
    service=dma-check
    features=(--no-default-features --features dma-check)
    shift
elif [ "${1:-}" = --ipc ]; then
    service=local-ipc
    features=(--no-default-features --features ipc)
    shift
elif [ "${1:-}" = --clock ]; then
    service=clock
    features=(--no-default-features --features clock)
    shift
elif [ "${1:-}" = --graph-bfs ]; then
    service=graph-bfs
    features=(--features graph-bfs)
    shift
elif [ "${1:-}" = --graph-bfs-http ]; then
    service=graph-bfs-http
    features=(--features graph-bfs-http)
    shift
elif [ "${1:-}" = --thumbnailer-http ]; then
    service=thumbnailer-http
    features=(--features thumbnailer-http)
    shift
elif [ "${1:-}" = --rollback-check ]; then
    service=rollback-check
    features=(--no-default-features --features rollback-check)
    shift
elif [ "${1:-}" = --multi-read-check ]; then
    service=multi-read-check
    features=(--no-default-features --features multi-read-check)
    shift
elif [ "${1:-}" = --exit-read-check ]; then
    service=exit-read-check
    features=(--no-default-features --features exit-read-check)
    shift
elif [ "${1:-}" = --withdraw-check ]; then
    service=withdraw-check
    features=(--no-default-features --features withdraw-check)
    shift
elif [ "${1:-}" = --ext2-recovery-check ]; then
    service=ext2-recovery-check
    features=(--no-default-features --features ext2-recovery-check)
    shift
elif [ "${1:-}" = --sqlite-ext2 ]; then
    service=sqlite-elf-ext2
    features=(--no-default-features --features sqlite-ext2)
    shift
    while [[ "${1:-}" == --kcmd-args=* ]]; do
        kernel_args+=("$1")
        shift
    done
elif [ "${1:-}" = --smp-check ]; then
    service=smp-check
    features=(--no-default-features --features smp-check)
    shift
elif [ "${1:-}" = --sqlite ]; then
    service=sqlite-elf
    features=(--no-default-features --features sqlite)
    shift
elif [ "${1:-}" = --iperf3 ]; then
    service=iperf3
    features=(--features iperf3)
    shift
elif [ "${1:-}" = --thumbnailer ]; then
    service=thumbnailer
    features=(--features thumbnailer)
    shift
    if [ "$#" -ne 3 ]; then
        echo "Usage: $0 --thumbnailer STATIC_ELF INPUT_JPEG NEW_OUTPUT" >&2
        exit 2
    fi
    input=$(realpath -e -- "$2")
    set -- "$1" "$3"
fi
if [ "$#" -ne 2 ]; then
    echo "Usage: $0 [--nginx|--nginx-quit-check|--redis|--sqlite-speedtest|--iperf3] STATIC_ELF NEW_OUTPUT" >&2
    exit 2
fi

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
repo=$(cd -- "$port/../../../.." && pwd -P)
elf=$(realpath -e -- "$1")
mkdir -- "$2"
out=$(realpath -e -- "$2")
cp -r -- "$port/guest" "$out/guest"
cp -- "$repo/rust-toolchain.toml" "$out/guest/"
cp -- "$elf" "$out/guest/memcached"
if [ "$service" = thumbnailer ]; then
    cp -- "$input" "$out/guest/input.jpg"
fi
if [ "$service" = thumbnailer-http ]; then
    cp -- "$port/../thumbnailer/thumbnail_http.rs" "$out/guest/src/"
elif [ "$service" = graph-bfs-http ]; then
    cp -- "$port/../graph-bfs/graph_http.rs" "$out/guest/src/"
fi
if [[ "$service" == *-http ]]; then
    cp -- "$port/../picoserve/src/transport.rs" "$out/guest/src/"
fi
python3 - "$out/guest" "$repo" "$service" <<'PY'
from pathlib import Path
import json
import sys

guest = Path(sys.argv[1])
manifest = guest / "Cargo.toml"
source = manifest.read_text(encoding="utf-8")
for dependency in ("kernel/libos", "kernel/libs/deadline-queue", "kernel/libs/event-wait", "kernel/libs/fd-table", "kernel/libs/task-abi", "kernel/libs/vm-abi", "kernel/libs/io-abi", "kernel/libs/linux-ops", "kernel/libs/open-file", "ostd"):
    encoded = json.dumps(str(Path(sys.argv[2]) / dependency))
    source = source.replace(f'"@ASTERINAS@/{dependency}"', encoded)
service = sys.argv[3]
if service in ("withdraw-check", "exit-read-check", "multi-read-check"):
    # Preserve VT-d initialization evidence for device.py without repacking the ISO.
    config = guest / "OSDK.toml"
    config.write_text(config.read_text(encoding="utf-8").replace("loglevel=warn", "loglevel=info"),
                      encoding="utf-8")
manifest.write_text(source.replace("aster-libos-memcached", f"aster-libos-{service}"), encoding="utf-8")
lock = guest / "Cargo.lock"
lock.write_text(
    lock.read_text(encoding="utf-8").replace("aster-libos-memcached", f"aster-libos-{service}"),
    encoding="utf-8",
)
PY

cd "$out/guest"
cargo tree --locked --target x86_64-unknown-none -e normal --prefix none "${features[@]}" >"$out/guest-deps.txt"
if grep -q '^aster-core ' "$out/guest-deps.txt"; then
    echo "The $service image cannot depend on aster-core" >&2
    exit 1
fi
cargo osdk build --release --output "$out/image" "${features[@]}" "${kernel_args[@]}" >"$out/build.log" 2>&1
printf '%s\n' "$out/image/aster-libos-$service-osdk-bin.iso"
