#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run in the M7 development container with the pinned offline toolchain.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
src="$repo/iot-os"
base=cbe33da7aa468cec23c6ffc36e47074fd5cd469e
mkdir -- "${1:?new, executable work directory outside the checkout}"
cd "$1"
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export PATH="$PWD/osdk/target/debug:$PATH" OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
git -C "$repo" archive "$base" Cargo.toml Cargo.lock rust-toolchain.toml ostd osdk \
    iot-os/{Cargo.toml,Cargo.lock,OSDK.toml,rust-toolchain.toml,budget.ld,src,tests,crates,tools,catalog,applications,critical,flow,developer,examples,experiments,board.py,audit.py,results/p13/developer,results/m0,results/m2,results/m6,results/m7,results/r1} | tar xf -
sed -i '/^    "kernel/d' Cargo.toml
python3 -B - <<'PY'
from pathlib import Path
import hashlib,json
p = Path("iot-os")
reference = json.loads((p/"results/r1/boards/m4/x86_64/fifo/inputs.json").read_text())
for name,h in reference["sources"].items():
    path=p/name
    assert path.resolve().is_relative_to(p.resolve())
    raw=path.read_bytes()
    lf=raw.replace(b"\r\n",b"\n")
    match=next(x for x in (raw,lf,lf.replace(b"\n",b"\r\n")) if hashlib.sha256(x).hexdigest()==h)
    if match!=raw:
        path.write_bytes(match)
PY
cp -r iot-os final
tar -C "$src" --exclude=target --exclude=__pycache__ -cf - tools catalog tests developer/m7 | tar -C final -xf -
cp -r final audit
cp -r audit/results/m7/m1 audit/results/m1
mkdir -p out/r2
ln -s "$PWD/iot-os/results/m7" out/m7
cargo build --locked --offline --manifest-path osdk/Cargo.toml >out/r2/osdk.log 2>&1
find final -type f -not -path '*/results/*' -print0 | sort -z | xargs -0 sha256sum >out/r2/seal
for rev in r1 r2; do
    if [[ $rev == r1 ]]; then tree=iot-os; dest=baseline; else tree=final; dest=boards; fi
    mkdir records
    for arch in x86_64 aarch64 riscv64; do
        bash "$tree/tests/r01_board.sh" "$arch" >"out/r2/$rev-$arch.log" 2>&1
    done
    mv records "out/r2/$dest"
done
find final -type f -not -path '*/results/*' -print0 | sort -z | xargs -0 sha256sum | cmp out/r2/seal -
(
    cd audit
    export M7_ROOT="$PWD"
    {
        bash tests/m1_host.sh
        python3 -B tests/m2_host.py tools/iot-build
        python3 -B developer/m7/layers.py
    } >../out/r2/compat.log 2>&1
    {
        python3 -B tests/r2_host.py
        python3 -B tests/r1_differential.py
        python3 -B tests/r1_index.py
        python3 -B developer/m7/report.py results/m7
        python3 -B tests/m6_report.py results/m7
    } >../out/r2/host.log 2>&1
)
python3 -B final/tests/r2_pairs.py iot-os final out/r2 >out/r2/pairs.log
python3 -B final/tests/r1_rejections.py out r2
python3 -B final/tests/r2_report.py out/r2
for rev in r1 r2 r2 r1 r1 r2; do
    if [[ $rev == r1 ]]; then tree=iot-os; else tree=final; fi
    python3 -B final/tests/r2_cost.py "$tree" >>"out/r2/$rev-cost.jsonl"
done
python3 -B final/tests/r2_cost_report.py out/r2
