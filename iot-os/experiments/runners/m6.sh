#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Clean Linux source archive with the M5 offline toolchain and util-linux.
set -euo pipefail
cd "$(dirname "$0")/../../.."
bash iot-os/tests/m5_replay.sh
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
export PATH="$PWD/osdk/target/debug:$PATH" IOT_FLOW_RECORDS="$PWD/records"
unset CARGO_TARGET_DIR
cargo test --manifest-path iot-os/tests/contracts/flow/Cargo.toml --locked --offline \
    -p m6-model --lib >records/flow-model.txt 2>&1
python3 -B iot-os/tests/m6_host.py --compile >records/flow-host.txt 2>&1
mkdir frozen
tar --exclude=target --exclude=__pycache__ --exclude=./results/pre13 \
    -C iot-os -cf - . | tar xf - -C frozen
chmod -R a-w frozen
runner=()
if [[ $EUID == 0 ]]; then
    runner=(setpriv --bounding-set=-dac_override,-dac_read_search)
fi
"${runner[@]}" test ! -w frozen/src/lib.rs
for arch in x86_64 aarch64 riscv64; do
    "${runner[@]}" python3 -B frozen/tests/m6_board.py "$arch"
done
python3 -B iot-os/tests/m6_report.py records
python3 -B iot-os/tests/m1.py --evidence records/m1
