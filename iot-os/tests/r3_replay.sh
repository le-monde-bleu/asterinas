#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Run in the M7 development container with the pinned offline toolchain.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
src="$repo/iot-os"
base=52ae48e1215f8b5be3a9d560da0cb7fb0da0a652
mkdir -- "${1:?new, executable work directory outside the checkout}"
cd "$1"
export CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
export PATH="$PWD/osdk/target/debug:$PATH" OSDK_LOCAL_DEV=1 OSTD_TASK_STACK_SIZE_IN_PAGES=128
unset CARGO_TARGET_DIR
git -C "$repo" archive "$base" Cargo.toml Cargo.lock rust-toolchain.toml ostd osdk \
    iot-os/{Cargo.toml,Cargo.lock,OSDK.toml,rust-toolchain.toml,budget.ld,src,tests,crates,tools,catalog,applications,critical,flow,developer,examples,experiments,board.py,audit.py,results/p13/developer,results/m0,results/m2,results/m6,results/m7,results/r1,results/r2} | tar xf -
sed -i '/^    "kernel/d' Cargo.toml
python3 -B - <<'PY'
from pathlib import Path
import hashlib,json
p = Path("iot-os")
reference = json.loads((p/"results/r2/boards/m4/x86_64/fifo/inputs.json").read_text())
for name,h in reference["sources"].items():
    path=p/name
    assert path.resolve().is_relative_to(p.resolve())
    raw=path.read_bytes()
    lf=raw.replace(b"\r\n",b"\n")
    match=next(x for x in (raw,lf,lf.replace(b"\n",b"\r\n")) if hashlib.sha256(x).hexdigest()==h)
    if match!=raw:
        path.write_bytes(match)
PY
mkdir -p final out/r3
ln -s "$PWD/iot-os/results/m7" out/m7
for path in iot-os/*; do
    case "${path##*/}" in
        critical|flow|developer|tests|catalog|tools) continue ;;
    esac
    cp -r "$path" final/
done
tar -C "$src" --exclude=target --exclude=__pycache__ -cf - contracts components crates/api crates/components critical/approval.json tools tests catalog developer | tar -C final -xf -
cp -r final candidate
cp -r candidate/results/m7/m1 candidate/results/m1
chmod -R a-w final iot-os
export PYTHONDONTWRITEBYTECODE=1
cargo build --locked --offline --manifest-path osdk/Cargo.toml >osdk.log 2>&1
seal() { find final -type f -not -path '*/results/*' -not -path '*/target/*' -print0 | sort -z | xargs -0 sha256sum; }
seal >out/r3/seal
(
    cd candidate
    export M7_ROOT="$PWD"
    python3 tests/r3_library.py ../iot-os >../out/r3/library.log
    for d in flow rt memory;do
        cargo test --offline --locked --manifest-path tests/contracts/$d/Cargo.toml --lib
    done >../out/r3/standard.log 2>&1
    python3 developer/m7/host.py >../out/r3/external.log 2>&1
    for m in 4 5 6;do python3 "tests/m${m}_host.py" --compile >"../out/r3/m$m.log" 2>&1;done
    {
        bash tests/m1_host.sh
        python3 tests/m2_host.py tools/iot-build
        python3 developer/m7/layers.py
    } >../out/r3/compat.log 2>&1
    {
        python3 tests/r2_host.py
        python3 tests/r1_differential.py
        python3 tests/r1_index.py
        python3 developer/m7/report.py results/m7
        python3 tests/m6_report.py results/m7
    } >../out/r3/host.log 2>&1
)
python3 final/tests/r2_pairs.py iot-os final out/r3 --r3 >out/r3/pairs.log
python3 final/tests/r1_rejections.py out r3
for tree in iot-os final;do
    export M7_ROOT="$PWD/$tree" M7_OUT="$PWD/records/m7"
    mkdir records
    for a in x86_64 aarch64 riscv64;do
        bash "$tree/tests/r01_board.sh" "$a"
        python3 "$tree/developer/m7/board_run.py" "$a" pool0 pool1 svc-all stats-time0 stats-time1 stats-min
    done
    if [[ $tree == final ]];then dest=boards;else dest=baseline;fi
    mv records "out/r3/$dest"
done
export M7_OUT="$PWD/out/r3/rollback"
for a in x86_64 aarch64 riscv64;do
    python3 final/developer/m7/board_run.py "$a" pool0 stats-time0
done
seal | cmp out/r3/seal -
python3 final/tests/r3_report.py out/r3
for rev in r2 r3 r3 r2 r2 r3;do
    if [[ $rev == r2 ]];then tree=iot-os;else tree=final;fi
    python3 final/tests/r2_cost.py "$tree" >>"out/r3/$rev-cost.jsonl"
done
python3 final/tests/r2_cost_report.py out/r3 --r3

# Separate directory for ELF section diagnosis.
mkdir probe
cd probe
for rev in r2 r3;do
 if [ "$rev" = r2 ];then tree=iot-os;else tree=final;fi
 python3 -B ../$tree/tests/m4_board.py aarch64 legacy-app
 elf=aarch64/target/osdk/aster-iot-osdk-bin.elf
 mkdir ../out/r3/probe-$rev
 cp aarch64/size.json ../out/r3/probe-$rev/
 readelf -SW "$elf" >../out/r3/probe-$rev/sections.txt
 strings "$elf" |grep -E 'crates/(components|api)/src|components/.*policies|contracts/.*\.rs' >../out/r3/probe-$rev/paths.txt || true
 cp records/m4/aarch64/legacy-app/run.uart ../out/r3/probe-$rev/
done;echo PROBE_OK
