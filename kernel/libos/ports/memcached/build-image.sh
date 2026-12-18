#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Embed a static service ELF into a native Asterinas LibOS image.
set -euo pipefail

port=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
source "$port/profiles.sh"
kernel_args=()
if [[ ${1:-} == --* ]]; then
    guest_profile "${1#--}"
    shift
else
    guest_profile memcached
fi
if [[ $service == sqlite-elf-ext2 ]]; then
    while [[ "${1:-}" == --kcmd-args=* ]]; do
        kernel_args+=("$1")
        shift
    done
elif [[ $service == thumbnailer ]]; then
    if [ "$#" -ne 3 ]; then
        echo "Usage: $0 --thumbnailer STATIC_ELF INPUT_JPEG NEW_OUTPUT" >&2
        exit 2
    fi
    input=$(realpath -e -- "$2")
    set -- "$1" "$3"
fi
if [ "$#" -ne 2 ]; then
    echo "Profiles: ${guest_profiles[*]}" >&2
    echo "Usage: $0 [--PROFILE] STATIC_ELF NEW_OUTPUT" >&2
    exit 2
fi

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
for dependency in ("kernel/libos", "kernel/libs/deadline-queue", "kernel/libs/event-wait", "kernel/libs/fd-table", "kernel/libs/file", "kernel/libs/vfs", "kernel/libs/task-abi", "kernel/libs/vm-abi", "kernel/libs/io-abi", "kernel/libs/linux-ops", "kernel/libs/open-file", "ostd"):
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
build_guest() {
    cargo osdk build --release --output "$out/image" "${features[@]}" "${kernel_args[@]}"
}
if ! build_guest >"$out/build.log" 2>&1; then
    # OSDK generates a new workspace. Cargo may reject an exact, yanked
    # dependency there even though the guest's locked graph was verified.
    base="$out/image/aster-libos-$service-run-base"
    if [[ ! -f "$base/Cargo.toml" || -e "$base/Cargo.lock" ]] ||
       ! grep -q 'version .* is yanked' "$out/build.log"; then
        tail -20 "$out/build.log" >&2
        exit 1
    fi
    cp "$out/build.log" "$out/initial-resolution.log"
    cp Cargo.lock "$base/Cargo.lock"
    build_guest >"$out/build.log" 2>&1 || { tail -20 "$out/build.log" >&2; exit 1; }
fi
printf '%s\n' "$out/image/aster-libos-$service-osdk-bin.iso"
