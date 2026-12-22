#!/usr/bin/env bash
# SPDX-License-Identifier: MPL-2.0
# Only after the main boots. Use the same target path for both arms.
set -euo pipefail
out="$PWD/${1:?output folder relative to the workspace}"
mkdir -p "$out/path"
cp -r frozen path-control
chmod u+w path-control/{src,tools,runtime/image}
python3 -B - <<'PY'
from pathlib import Path
import shutil
root=Path("path-control")
old="runtime/image/meter.rs"
new="experiments/probes/meter.rs"
shutil.copyfile(root/new, root/old)
for f in ["src/lib.rs","tools/project.py"]:
    p=root/f
    s=p.read_text()
    assert s.count(new)==1
    p.chmod(0o644)
    p.write_text(s.replace(new,old))
PY
chmod -R a-w path-control
export IOT_ARM_ICOUNT=1
measure() {
    local a=$1 elf variant pick
    case $a in
        x86_64) elf="$a/target/osdk/aster-iot/aster-iot-osdk-bin";pick=stats-time1;;
        aarch64) elf="$a/target/osdk/aster-iot-osdk-bin.elf";pick=udp-lanes;;
        riscv64) elf="$a/target/osdk/aster-iot/aster-iot-osdk-bin.elf";pick=stats-time0;;
    esac
    for variant in path-control frozen;do
        export M7_ROOT="$PWD/$variant" M7_OUT="$out/path/$variant"
        if [[ $variant == path-control ]];then
            python3 -B kit/board_run.py "$a" {stats,udp}-{time0,time1,slab,workers,lanes}
        fi
        python3 -B kit/board_run.py "$a" "$pick"
        size -A "$elf" >"$M7_OUT/$a/sections.txt"
        strings "$elf" | grep '/meter.rs' >"$M7_OUT/$a/strings.txt"
    done
    echo PATH_OK "$a"
}
pids=()
for a in x86_64 aarch64 riscv64;do
    measure "$a" >"$out/path/$a.log" 2>&1 &
    pids+=($!)
done
for pid in "${pids[@]}";do wait "$pid";done
