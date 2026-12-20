#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run after check.sh, using its audited boot lock and matching OSDK.
set -euo pipefail
cd "$(dirname "$0")"
out=${1:-target/net}
control=${2:-target/pre}
export PATH="$PWD/../osdk/target/debug:$PATH"
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
source ./platform.sh
mkdir -p "$out"
rustc --edition=2024 --test tests/wire.rs -o "$out/wire"
"$out/wire"
rustc --edition=2024 --crate-type=lib --crate-name iot_api crates/api/src/lib.rs --out-dir "$out"
rustc --edition=2024 --crate-type=lib --crate-name iot_apps crates/apps/src/lib.rs --out-dir "$out" --extern iot_api="$out/libiot_api.rlib"
rustc --edition=2024 --test tests/session.rs -L "$out" --extern iot_api="$out/libiot_api.rlib" --extern iot_apps="$out/libiot_apps.rlib" -o "$out/session"
"$out/session"
boot=target/osdk/aster-iot-run-base
build() {
    local stage=target/osdk/aster-iot-osdk-bin.elf
    if [[ -f $stage ]]; then unlink "$stage"; fi
    cargo osdk build "${target_args[@]}" --features "$1"
}
for name in fifo-udp priority-udp; do
    features=udp
    if [[ $name == priority-udp ]]; then features=udp,priority,ring,heap-cache,heap-spread; fi
    build "$features" > "$out/$name.build" 2>&1 || { tail -55 "$out/$name.build"; exit 1; }
    cmp "$control/boot.lock" "$boot/Cargo.lock"
    cp "$bin.$image_ext" "$out/$name.$image_ext"
    size "$bin" | awk -v name="$name" 'NR==2 {print name,$1,$2,$3}'
    python3 tests/udp.py "$out" "$name"
done
if build udp,gateway > "$out/conflict.build" 2>&1; then exit 1; fi
grep -Fq 'UDP gateway owns its board role' "$out/conflict.build"
echo 'REJECT udp,gateway'
python3 audit.py --boot
