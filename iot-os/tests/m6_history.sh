#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Supplement the current M1-M6 runs with P13 legacy cases and manual control.
# Pass an absolute path to git archive --format=tar.gz dec847edd:iot-os.
set -euo pipefail
cd "$(dirname "$0")/../.."
archive=$(realpath "$1")
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128 IOT_ARM_ICOUNT=1
export CARGO_BUILD_JOBS=2 PATH="$PWD/osdk/target/debug:$PATH"
unset CARGO_TARGET_DIR
for a in riscv64 aarch64 x86_64; do
    mkdir "h$a" "m$a" "reg$a"
    tar --exclude=target --exclude=./results -C iot-os -cf - . | tar xf - -C "h$a"
    (cd "h$a"; bash cross.sh "$a"; bash acceptance.sh "$a"; echo CROSS_OK) >"base$a.log" 2>&1
    (
        cd iot-os
        for suite in external mix bridge; do
            python3 -B "tests/$suite.py" "$a" "../reg$a"
        done
        echo REG_OK
    ) >"reg$a.log" 2>&1
    (
        cd "m$a"
        tar xzf "$archive"
        sed 's/\r$//' "../iot-os/results/pre13/$a/pre/boot.lock" >base.lock
        bash ../iot-os/developer/p13/manual.sh "$a" base.lock
    )
    dir="$PWD/records/history/$a"
    mkdir -p "$dir/manual"
    for f in m"$a"/report/priority-gateway.*; do
        cp "$f" "$dir/manual/kernel.${f##*.}"
    done
    cp m"$a"/report/*.txt "$dir/manual/"
    python3 -B iot-os/developer/p13/replay.py "$a" "$dir" "$PWD/iot-os" manual
done
python3 -B iot-os/tests/m6_history.py records --collect
for a in riscv64 aarch64; do
    python3 -B iot-os/tests/cross.py "records/history/$a" records/history/x86_64 "$a" >"records/history/$a/cross.txt"
done
