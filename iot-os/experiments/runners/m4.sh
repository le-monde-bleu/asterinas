#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run in a clean Linux source archive with the M3 dependencies.
set -euo pipefail
cd "$(dirname "$0")/../../.."
for f in .git records aarch64 x86_64 riscv64; do
    [[ ! -e "$f" ]] || { echo "Use a clean archive, found $f" >&2; exit 1; }
done
unset CARGO_TARGET_DIR
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export CARGO_BUILD_JOBS=3 OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
cargo build --locked --manifest-path osdk/Cargo.toml --bin cargo-osdk
export PATH="$PWD/osdk/target/debug:$PATH"
mkdir records
cargo test --manifest-path iot-os/tests/contracts/rt/Cargo.toml --offline --locked \
    -p m4-model --lib -- --nocapture >records/model.log 2>&1
python3 -B iot-os/tests/m4_host.py >>records/model.log 2>&1
bash iot-os/tests/m1_host.sh >records/host.txt 2>&1
python3 -B iot-os/tests/m2_host.py "$PWD/iot-os/tools/iot-build" >>records/host.txt 2>&1
python3 -B iot-os/tests/m3_host.py >records/m3-host.txt 2>&1
python3 -B iot-os/tests/m3_udp.py >records/udp-delay.txt 2>&1
for suite in public product-public; do
    for name in temperature industrial-gateway; do
        bash iot-os/tests/m3_public.sh "$name" "$suite"
    done
done
for arch in x86_64 aarch64 riscv64; do
    bash iot-os/tests/m4_arch.sh "$arch"
done
python3 -B iot-os/tests/m4_report.py records
