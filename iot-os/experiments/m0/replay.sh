#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run only inside a fresh git archive. No installed cargo-osdk fallback.
set -euo pipefail
cd "$(dirname "$0")/../../.."
for name in .git records x86_64 aarch64 riscv64; do
    if [[ -e "$name" ]]; then
        echo "Use a clean source archive, found $name" >&2
        exit 1
    fi
done
unset CARGO_TARGET_DIR IOT_ARM_ICOUNT
export OSDK_LOCAL_DEV=1 CARGO_NET_OFFLINE=true OSTD_TASK_STACK_SIZE_IN_PAGES=128
export CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=3
cargo build --locked --manifest-path osdk/Cargo.toml --bin cargo-osdk
m=iot-os/experiments/m0
for a in aarch64 riscv64 x86_64; do
    python3 -B "$m/build.py" "$a"
    python3 -B "$m/run.py" "$a"
    python3 -B "$m/run.py" "$a" sweep
    python3 -B "$m/run.py" "$a" time
    if [[ "$a" == x86_64 ]]; then
        python3 -B "$m/build.py" "$a" sched bank
        python3 -B "$m/run.py" "$a" sched bank
    fi
    python3 -B "$m/build.py" "$a" F0 F1 F2 F3 default
    python3 -B "$m/run.py" "$a" F0 F1 F2 F3 default
done
for a in aarch64 riscv64 x86_64; do
    python3 -B "$m/run.py" "$a" serial
done
python3 -B "$m/report.py" records
