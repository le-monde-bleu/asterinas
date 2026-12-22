#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# From a disposable source archive with results/p13/developer and M0 toolchain.
set -euo pipefail
cd "$(dirname "$0")/../../.."
for path in .git records aarch64 riscv64 x86_64; do
    [[ ! -e "$path" ]] || { echo "Use a clean archive, found $path" >&2; exit 1; }
done
unset CARGO_TARGET_DIR
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128 CARGO_BUILD_JOBS=3
cargo build --locked --manifest-path osdk/Cargo.toml --bin cargo-osdk
export PATH="$PWD/osdk/target/debug:$PATH"
mkdir records
bash iot-os/tests/m1_host.sh >records/host.txt 2>&1
python3 -B iot-os/tests/m2_host.py "$PWD/iot-os/tools/iot-build" >>records/host.txt 2>&1
python3 -B iot-os/tests/m3_host.py >records/m3-host.txt 2>&1
python3 -B iot-os/tests/m3_udp.py >records/udp-delay.txt 2>&1
for suite in public product-public; do
    for name in temperature industrial-gateway; do
        bash iot-os/tests/m3_public.sh "$name" "$suite"
    done
done
for a in x86_64 aarch64 riscv64; do
    python3 -B iot-os/tests/m2_board.py "$a" \
        product-window product-offset product-pruned product-renamed \
        product-temperature product-industrial-gateway product-monitor \
        product-actuator product-gateway product-standard-service product-external-service
    python3 -B iot-os/tests/m3_state.py "$a"
    python3 -B iot-os/tests/m2_board.py "$a"
    IOT_M1_RECORDS="$PWD/records/m1" python3 -B iot-os/tests/m1_board.py "$a" "$a" \
        standard selector mapper extensions temperature starter denied \
        S1 S2 S3 S4 S5 S6 S7 S8 industry custom quantum cooperative switch
done
python3 -B iot-os/tests/m3_report.py records
