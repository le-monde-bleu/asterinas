#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run one architecture sequentially in a private directory with an offline
# Cargo cache. Do not share its OSDK directory with another build.
set -euo pipefail
suite=$(cd "$(dirname "$0")" && pwd)
cd "$suite/../.."
a=$1
case "$a" in x86_64|aarch64|riscv64) ;; *) exit 2;; esac
export OSDK_LOCAL_DEV=1 CARGO_NET_OFFLINE=true OSTD_TASK_STACK_SIZE_IN_PAGES=128
export CARGO_BUILD_JOBS=3 CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export PATH="$PWD/osdk/target/debug:$PATH"
unset CARGO_TARGET_DIR
if [[ ${2:-all} == all ]]; then
    python3 -B "$suite/m4_board.py" "$a"
fi
python3 -B "$suite/m2_board.py" "$a" \
    product-window product-offset product-pruned product-renamed \
    product-temperature product-industrial-gateway product-monitor \
    product-actuator product-gateway product-standard-service product-external-service
python3 -B "$suite/m3_state.py" "$a"
python3 -B "$suite/m2_board.py" "$a"
IOT_M1_RECORDS="$PWD/records/m1" python3 -B "$suite/m1_board.py" "$a" "$a" \
    standard selector mapper extensions temperature starter denied \
    S1 S2 S3 S4 S5 S6 S7 S8 industry custom quantum cooperative switch
echo SUCCESS
