#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
set -euo pipefail
cd "$(dirname "$0")/../../.."
bash iot-os/tests/m4_replay.sh
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
export PATH="$PWD/osdk/target/debug:$PATH"
unset CARGO_TARGET_DIR
cargo test --manifest-path iot-os/tests/contracts/memory/Cargo.toml --locked --offline \
    -p m5-model --lib >records/memory.txt 2>&1
python3 -B iot-os/tests/m5_host.py --compile >records/memory-host.txt 2>&1
for arch in x86_64 aarch64 riscv64; do
    python3 -B iot-os/tests/m5_board.py "$arch"
done
python3 -B iot-os/tests/m5_report.py records
