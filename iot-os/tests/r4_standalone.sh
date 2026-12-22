#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run from the replay outer workspace. Build without maintenance or experiment trees.
set -euo pipefail
src=$(cd "$(dirname "$0")/.." && pwd)
suite=${1:-r4}
mkdir stripped "out/$suite/standalone"
tar -C "$src" --exclude=target --exclude=__pycache__ -cf - \
    Cargo.toml Cargo.lock OSDK.toml rust-toolchain.toml audit.py board.py budget.ld \
    applications catalog components contracts crates critical examples sdk runtime src tools |
    tar -C stripped -xf -
out="$PWD/out/$suite/standalone"
cd stripped
for name in monitor actuator gateway window industrial-gateway temperature; do
    python3 -B tools/iot-build generate "applications/$name/system.toml" >"$out/$name.txt"
    dir=$(tail -1 "$out/$name.txt")
    test -f "$dir/inputs.json"
    test ! -d "$dir/tests"
    test ! -d "$dir/experiments"
    echo "PASS standalone generation $name"
done
python3 -B tools/iot-build build applications/temperature/system.toml >"$out/build.log"
dir=$(tail -1 "$out/build.log")
cp "$dir"/{size.json,inputs.json,extensions.json} "$out/"
python3 -B "$src/tests/m2_public.py" applications/temperature "$dir" "$out"
echo STANDALONE_OK
