#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run from the offline OSDK development container, on an executable volume.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../../.." && pwd)
src="$repo/iot-os"
mkdir -- "${1:?pass a new directory outside the repository}"
cd "$1"
export PYTHONDONTWRITEBYTECODE=1 CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
export PATH="$PWD/osdk/target/debug:$PATH"
unset CARGO_TARGET_DIR
mkdir -p tmp iot-os r4 out/r5
export TMPDIR=$PWD/tmp
base=8f5d9a3ea2d8ae0a6514c112c5e5c2c8fe276db8
git -C "$repo" -c core.autocrlf=false archive "$base" Cargo.toml Cargo.lock rust-toolchain.toml ostd osdk | tar xf -
sed -i '/^    "kernel/d' Cargo.toml
tar -C "$src" --exclude=__pycache__ --exclude=target --exclude=./results -cf - . | tar -C iot-os -xf -
tar -C "$src" -cf - results/{m0,m2,m6,m7,r0/cases.csv,r1,r4,p13/developer} results/pre13/{x86_64,aarch64,riscv64}/pre/boot.lock | tar -C iot-os -xf -
cp -r iot-os/results/m7/m1 iot-os/results/m1
for pair in dec847edd:manual 2d5a6a19b:p13 fbb4554ff:m3 "$base:r4";do
    rev=${pair%:*}
    name=${pair#*:}
    git -C "$repo" -c core.autocrlf=false archive --format=tar.gz "$rev:iot-os" -- . ':(exclude)results' >"$name.tar.gz"
done
tar -C r4 -xzf r4.tar.gz
python3 iot-os/tests/r4_layers.py >out/r5/layers.log
python3 iot-os/tests/r2_pairs.py r4 iot-os out/r5 --r5 >out/r5/pairs.log
python3 -B iot-os/tests/runtime/udp_timeout.py >out/r5/timeout-test.log
python3 -B iot-os/tests/assembly/r5_layout.py >out/r5/layout.log
bash iot-os/tests/m7_replay.sh "$PWD/manual.tar.gz" "$PWD/p13.tar.gz" "$PWD/m3.tar.gz" | tee out/r5/performance.log
python3 iot-os/tests/r2_host.py >out/r5/host.log
python3 iot-os/tests/r1_differential.py >>out/r5/host.log
python3 iot-os/tests/r1_index.py >>out/r5/host.log
ln -s "$PWD/iot-os/results/m7" out/m7
cp records/host.txt out/r5/compat.log
cat records/layers.txt >>out/r5/compat.log
python3 iot-os/tests/r1_rejections.py out r5 | tee out/r5/suites.log
mv records out/r5/
bash iot-os/experiments/runners/repeat.sh out/r5/records out/r5
bash iot-os/experiments/runners/path.sh out/r5
python3 -B iot-os/experiments/analysis/path_control.py out/r5
python3 -B iot-os/experiments/runners/arm_udp.py out/r5 >out/r5/arm-udp.log
python3 -B iot-os/experiments/runners/paired_udp.py out/r5 >out/r5/paired.log
python3 -B iot-os/experiments/analysis/paired_udp.py out/r5
python3 iot-os/experiments/analysis/r5.py out/r5 | tee out/r5/validation.log
bash iot-os/tests/r4_standalone.sh r5 >out/r5/standalone.log 2>&1
for rev in r4 r5 r5 r4 r4 r5;do
    if [[ $rev == r4 ]];then tree=r4;else tree=iot-os;fi
    python3 -B iot-os/tests/r2_cost.py "$tree" >>"out/r5/$rev-cost.jsonl"
done
python3 -B iot-os/tests/r2_cost_report.py out/r5 --r5
