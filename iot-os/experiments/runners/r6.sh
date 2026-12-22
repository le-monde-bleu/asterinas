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
mkdir -p tmp iot-os r5 out/r6
export TMPDIR=$PWD/tmp
base=a679b95b5ab586bde65f73c9eff4535e671fe1ae
git -C "$repo" -c core.autocrlf=false archive "$base" Cargo.toml Cargo.lock rust-toolchain.toml ostd osdk | tar xf -
sed -i '/^    "kernel/d' Cargo.toml
tar -C "$src" --exclude=__pycache__ --exclude=target --exclude=./results -cf - . | tar -C iot-os -xf -
tar -C "$src" -cf - results/{m0,m2,m6,m7,r0/cases.csv,r1,r5,p13/developer} results/pre13/{x86_64,aarch64,riscv64}/pre/boot.lock | tar -C iot-os -xf -
cp -r iot-os/results/m7/m1 iot-os/results/m1
for pair in dec847edd:manual 2d5a6a19b:p13 fbb4554ff:m3 "$base:r5";do
    rev=${pair%:*}
    name=${pair#*:}
    git -C "$repo" -c core.autocrlf=false archive --format=tar.gz "$rev:iot-os" -- . ':(exclude)results' >"$name.tar.gz"
done
tar -C r5 -xzf r5.tar.gz
python3 iot-os/tests/r4_layers.py >out/r6/layers.log
python3 iot-os/tests/r2_pairs.py r5 iot-os out/r6 --r6 >out/r6/pairs.log
python3 -B iot-os/tests/runtime/udp_timeout.py >out/r6/timeout-test.log
python3 -B iot-os/tests/assembly/r5_layout.py >out/r6/layout.log
python3 -B iot-os/tests/assembly/r6_selection.py -v >out/r6/selection.log 2>&1
mkdir r2
git -C "$repo" -c core.autocrlf=false archive 52ae48e1215f8b5be3a9d560da0cb7fb0da0a652:iot-os -- . ':(exclude)results' | tar -C r2 -xf -
python3 -B iot-os/tests/r3_library.py r2 >out/r6/library.log
export IOT_FREEZE_LOG="$PWD/out/r6"
bash iot-os/tests/m7_replay.sh "$PWD/manual.tar.gz" "$PWD/p13.tar.gz" "$PWD/m3.tar.gz" | tee out/r6/performance.log
python3 iot-os/tests/r2_host.py >out/r6/host.log
python3 iot-os/tests/r1_differential.py >>out/r6/host.log
python3 iot-os/tests/r1_index.py >>out/r6/host.log
ln -s "$PWD/iot-os/results/m7" out/m7
cp records/host.txt out/r6/compat.log
cat records/layers.txt >>out/r6/compat.log
python3 iot-os/tests/r1_rejections.py out r6 | tee out/r6/suites.log
mv records out/r6/
bash iot-os/experiments/runners/repeat.sh out/r6/records out/r6 --r6
python3 iot-os/experiments/analysis/r6.py out/r6 | tee out/r6/validation.log
bash iot-os/tests/r4_standalone.sh r6 >out/r6/standalone.log 2>&1
python3 -B iot-os/experiments/runners/cache.py r5 iot-os out/r6 >out/r6/cache.log 2>&1
for rev in r5 r6 r6 r5 r5 r6;do
    if [[ $rev == r5 ]];then tree=r5;else tree=iot-os;fi
    python3 -B iot-os/tests/r2_cost.py "$tree" >>"out/r6/$rev-cost.jsonl"
done
python3 -B iot-os/tests/r2_cost_report.py out/r6 --r6
python3 -B iot-os/experiments/analysis/lifetime.py iot-os >out/r6/lifetime.txt
python3 -B iot-os/experiments/analysis/freeze.py out/r6 | tee out/r6/freeze.log
