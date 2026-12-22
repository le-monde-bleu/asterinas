#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run from a disposable archive, with the toolchain and offline cache from M0.
set -euo pipefail
cd "$(dirname "$0")/../../.."
for path in .git records aarch64 riscv64 x86_64; do
    [[ ! -e "$path" ]] || { echo 'Use a clean source archive.' >&2; exit 1; }
done
unset CARGO_TARGET_DIR
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0
export OSDK_LOCAL_DEV=1 CARGO_PROFILE_DEV_DEBUG=0 OSTD_TASK_STACK_SIZE_IN_PAGES=128
cargo build --locked --manifest-path osdk/Cargo.toml --bin cargo-osdk
export PATH="$PWD/osdk/target/debug:$PATH"
tool="$PWD/iot-os/tools/iot-build"
mkdir -p records/public
python3 -B iot-os/tests/m2_host.py "$tool" >records/host.txt 2>&1
bash iot-os/tests/m1_host.sh >>records/host.txt 2>&1
# These two builds use only the public CLI. Do not use repo-private Python imports.
client=$(mktemp -d)
cp iot-os/tests/m2_public.py "$client/"
for name in temperature industrial-gateway; do
    app="$client/$name"
    python3 -B "$tool" new "$app" --example "$name"
    (cd "$app" && cargo check --locked --offline --workspace)
    python3 -B "$tool" check "$app/system.toml"
    python3 -B "$tool" graph "$app/system.toml"
    python3 -B "$tool" build "$app/system.toml" >"records/public/$name.txt"
    exportdir=$(tail -1 "records/public/$name.txt")
    rec="records/public/$name"
    mkdir "$rec"
    cp "$exportdir"/{size.json,clients.json,extensions.json} "$rec/"
    cp "$exportdir"/target/profiles/*/{plan.json,recipe.rs} "$rec/"
    cp "$app/system.toml" "$rec/"
    python3 -B "$client/m2_public.py" "$app" "$exportdir" "$rec"
done
# Only the maintainer matrix uses the internal staging helper for incremental builds.
for arch in x86_64 aarch64 riscv64; do
    python3 -B iot-os/tests/m2_board.py "$arch"
done
python3 -B iot-os/tests/m2_report.py records
echo "External workspaces: $client"
