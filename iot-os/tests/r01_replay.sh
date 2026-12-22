#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run in the M7 Linux toolchain container with a fresh, executable work directory.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
src="$repo/iot-os"
base=6f163f3b9b98a2081482fdcbf532d4dfe03a427b
mkdir -- "${1:?supply a NEW directory outside the checkout}"
cd "$1"
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export PATH="$PWD/osdk/target/debug:$PATH" OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
git -C "$repo" archive "$base" Cargo.toml Cargo.lock rust-toolchain.toml ostd osdk \
    iot-os/{Cargo.toml,Cargo.lock,OSDK.toml,rust-toolchain.toml,budget.ld,src,tests,crates,tools,applications,critical,flow,developer,examples,experiments,board.py,audit.py,results/p13/developer} \
    | tar xf -
sed -i '/^    "kernel/d' Cargo.toml
mkdir -p archive
git -C "$repo" archive "$base:iot-os" results/{m0,m2,m6,m7} | tar -C archive -xf -
python3 -B "$src/tests/r0_restore.py" iot-os archive/results/m7 >normalize.log
cp -r iot-os candidate
cp -r "$src/catalog" candidate/
cp "$src"/tools/{inventory.py,shadow.py,iot-build} candidate/tools/
cp "$src"/tests/{r0*.py,r1*.py,r01_board.sh} candidate/tests/
cp -r candidate audit
cp -r archive/results/. audit/results/
chmod -R a-w iot-os candidate
find iot-os candidate -type f -print0 | sort -z | xargs -0 sha256sum >seal
cargo build --manifest-path osdk/Cargo.toml --locked --offline >osdk.log 2>&1
mkdir -p records baseline/m4
for arch in x86_64 aarch64 riscv64; do
    (
        python3 -B iot-os/tests/m4_board.py "$arch" legacy-app fifo bitmap edf fifo-udp
        mv "records/m4/$arch" baseline/m4/
        bash candidate/tests/r01_board.sh "$arch"
    ) >"$arch.log" 2>&1
done
sha256sum --quiet -c seal
find iot-os candidate -type f -print0 | sort -z | xargs -0 sha256sum | cmp seal -
mkdir -p audit/results/{r0,r1}
cp -r baseline audit/results/r0/boards
cp -r records audit/results/r1/boards
cd audit
export M7_ROOT="$PWD"
cp -r results/m7/m1 results/m1
{
    bash tests/m1_host.sh
    python3 -B tests/m2_host.py tools/iot-build
    python3 -B developer/m7/layers.py
} >results/r1/compat.log 2>&1
python3 -B tests/r1_differential.py >results/r1/host.log 2>&1
python3 -B tests/r1_rejections.py
python3 -B tests/r1_index.py results/r1/boards
python3 -B tests/r01_report.py
