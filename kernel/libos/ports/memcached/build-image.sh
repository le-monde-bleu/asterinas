#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Embed the static Memcached ELF into a native Asterinas LibOS image.
set -euo pipefail

if [ "$#" -ne 2 ]; then
    echo "Usage: $0 MEMCACHED_ELF NEW_OUTPUT" >&2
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
python3 - "$out/guest/Cargo.toml" "$repo" <<'PY'
from pathlib import Path
import json
import sys

manifest = Path(sys.argv[1])
source = manifest.read_text(encoding="utf-8")
for dependency in ("kernel/libos", "kernel/libs/deadline-queue", "ostd"):
    encoded = json.dumps(str(Path(sys.argv[2]) / dependency))
    source = source.replace(f'"@ASTERINAS@/{dependency}"', encoded)
manifest.write_text(source, encoding="utf-8")
PY

cd "$out/guest"
cargo tree --locked --target x86_64-unknown-none -e normal --prefix none >"$out/guest-deps.txt"
if grep -q '^aster-core ' "$out/guest-deps.txt"; then
    echo "The Memcached image cannot depend on aster-core" >&2
    exit 1
fi
cargo osdk build --release --output "$out/image" >"$out/build.log" 2>&1
printf '%s\n' "$out/image/aster-libos-memcached-osdk-bin.iso"
