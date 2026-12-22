#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run from the offline OSDK development container, on an executable volume.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
src="$repo/iot-os"
mkdir -- "${1:?pass a new directory outside the repository}"
cd "$1"
export PYTHONDONTWRITEBYTECODE=1 CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
export PATH="$PWD/osdk/target/debug:$PATH"
unset CARGO_TARGET_DIR
mkdir -p tmp iot-os r3 out/r4
export TMPDIR=$PWD/tmp
base=c87f6aa2e8093fa91d20ebe366ea3fb50bce5123
git -C "$repo" -c core.autocrlf=false archive "$base" Cargo.toml Cargo.lock rust-toolchain.toml ostd osdk | tar xf -
sed -i '/^    "kernel/d' Cargo.toml
tar -C "$src" --exclude=__pycache__ --exclude=target --exclude=./results -cf - . | tar -C iot-os -xf -
tar -C "$src" -cf - results/{m0,m2,m6,m7,r1,r3,p13/developer} results/pre13/{x86_64,aarch64,riscv64}/pre/boot.lock | tar -C iot-os -xf -
cp -r iot-os/results/m7/m1 iot-os/results/m1
for pair in dec847edd:manual 2d5a6a19b:p13 fbb4554ff:m3 "$base:r3";do
    rev=${pair%:*}
    name=${pair#*:}
    git -C "$repo" -c core.autocrlf=false archive --format=tar.gz "$rev:iot-os" -- . ':(exclude)results' >"$name.tar.gz"
done
tar -C r3 -xzf r3.tar.gz
python3 iot-os/tests/r4_layers.py >out/r4/layers.log
python3 iot-os/tests/r2_pairs.py r3 iot-os out/r4 --r4 >out/r4/pairs.log
bash iot-os/tests/m7_replay.sh "$PWD/manual.tar.gz" "$PWD/p13.tar.gz" "$PWD/m3.tar.gz"
python3 iot-os/tests/r2_host.py >out/r4/host.log
python3 iot-os/tests/r1_differential.py >>out/r4/host.log
python3 iot-os/tests/r1_index.py >>out/r4/host.log
ln -s "$PWD/iot-os/results/m7" out/m7
cp records/host.txt out/r4/compat.log
cat records/layers.txt >>out/r4/compat.log
python3 iot-os/tests/r1_rejections.py out r4
cp -r frozen pointer
chmod u+w pointer/runtime/platform/ostd pointer/runtime/platform/ostd/mod.rs
sed -i "s/start_clock(tick: impl Fn() + Sync + Send + 'static)/start_clock(tick: fn())/" pointer/runtime/platform/ostd/mod.rs
chmod -R a-w pointer
mkdir out/r4/clock
cp pointer/runtime/platform/ostd/mod.rs out/r4/clock/pointer.rs
for a in x86_64 aarch64 riscv64;do
    M7_ROOT="$PWD/pointer" M7_OUT="$PWD/control" python3 -B kit/board_run.py "$a" stats-time0 stats-time1
    for n in stats-time0 stats-time1;do
        mkdir -p "out/r4/clock/$a/$n"
        cp "control/$a/$n/"{run.uart,inputs.json,size.json,plan.json} "out/r4/clock/$a/$n/"
    done
done
mv records out/r4/
python3 iot-os/tests/r4_report.py out/r4 | tee out/r4/validation.log
bash iot-os/tests/r4_standalone.sh >out/r4/standalone.log 2>&1
for rev in r3 r4 r4 r3 r3 r4;do
    if [[ $rev == r3 ]];then tree=r3;else tree=iot-os;fi
    python3 -B iot-os/tests/r2_cost.py "$tree" >>"out/r4/$rev-cost.jsonl"
done
python3 -B iot-os/tests/r2_cost_report.py out/r4 --r4
