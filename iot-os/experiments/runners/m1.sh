#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run from an extracted source archive. Keep the working copy and previous records intact.
set -euo pipefail
cd "$(dirname "$0")/../../.."
for path in .git records aarch64 riscv64 x86_64; do
    [[ ! -e "$path" ]] || { echo 'Use a disposable source archive.' >&2; exit 1; }
done
unset CARGO_TARGET_DIR
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0
export OSDK_LOCAL_DEV=1 CARGO_PROFILE_DEV_DEBUG=0 OSTD_TASK_STACK_SIZE_IN_PAGES=128
cargo build --locked --manifest-path osdk/Cargo.toml --bin cargo-osdk
export PATH="$PWD/osdk/target/debug:$PATH"
mkdir records
bash iot-os/tests/m1_host.sh >records/host.txt 2>&1
for a in x86_64 aarch64 riscv64; do
    mkdir "$a"
    run=(python3 -B iot-os/tests/m1_board.py "$a" "$a")
    "${run[@]}"
    "${run[@]}" S1 S2 S3 S4 S5 S6 S7 S8 industry custom quantum cooperative
    "${run[@]}" switch
done
python3 -B iot-os/tests/m1_report.py records
python3 -B iot-os/tests/m1.py --evidence records >records/evidence.txt
