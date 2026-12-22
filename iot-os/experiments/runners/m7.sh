#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run in a clean root with M6 prerequisites. Arguments are three git archives
# made from dec847edd:iot-os, 2d5a6a19b:iot-os and fbb4554ff:iot-os.
set -euo pipefail
cd "$(dirname "$0")/../../.."
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export PATH="$PWD/osdk/target/debug:$PATH" OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
bash iot-os/tests/m6_replay.sh
bash iot-os/tests/m6_history.sh "$1"
mkdir p13 m3
tar -C p13 -xzf "$2"
tar -C m3 -xzf "$3"
chmod -R a-w p13 m3
python3 -B iot-os/sdk/export.py kit
export M7_ROOT="$PWD/frozen"
runner=()
if [[ $EUID == 0 ]]; then runner=(setpriv --bounding-set=-dac_override,-dac_read_search); fi
"${runner[@]}" test ! -w frozen/src/lib.rs
python3 -B kit/host.py >records/model7.log 2>&1
python3 -B kit/layers.py >records/layers.txt 2>&1
seal_inputs() {
    find frozen kit -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum
}
if [[ -n ${IOT_FREEZE_LOG:-} ]]; then
    seal_inputs >"$IOT_FREEZE_LOG/before.sha256"
fi
for a in riscv64 aarch64 x86_64; do
    "${runner[@]}" python3 -B kit/board_run.py "$a"
    for rev in p13 m3 frozen; do
        "${runner[@]}" python3 -B kit/epoch.py "$a" "$rev"
    done
done
python3 -B kit/report.py records
python3 -B kit/perf.py records >records/perf.log 2>&1
python3 -B kit/summarize.py records
python3 -B kit/compare.py records
if [[ -n ${IOT_FREEZE_LOG:-} ]]; then
    seal_inputs >"$IOT_FREEZE_LOG/after.sha256"
    cmp "$IOT_FREEZE_LOG/"{before,after}.sha256
fi
