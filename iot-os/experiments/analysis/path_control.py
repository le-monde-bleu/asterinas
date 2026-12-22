# SPDX-License-Identifier: MPL-2.0
"""Measure the cost of the meter source location with a single R5 generator."""
import csv
import json
from pathlib import Path
import sys

assert __debug__
out = Path(sys.argv[1]).resolve()
r4 = Path(__file__).resolve().parents[2] / "results/r4/records/m7"
r5 = out / "records/m7"
rows = []
for arch in ["x86_64", "aarch64", "riscv64"]:
    control = out / "path/path-control" / arch
    new = out / "path/frozen" / arch
    for directory, expected in [(control,"runtime/image"), (new,"experiments/probes")]:
        assert expected + "/meter.rs" in (directory / "strings.txt").read_text()
    for f in sorted(control.glob("*/size.json")):
        case = f.parent.name
        stages = [r4 / arch / case, f.parent, r5 / arch / case]
        if (new / case).is_dir():
            stages.append(new / case)
        data = [json.loads((s / "size.json").read_text()) for s in stages]
        for s, item in zip(stages, data):
            assert (s / "plan.json").read_text() == (stages[0] / "plan.json").read_text()
            assert b"IOT DONE" in (s / "run.uart").read_bytes()
            for key in ("rustc","lock_sha256","features","cargo_features","app_features"):
                assert item[key] == data[0][key]
        for key in ("text","data","bss","iot_image"):
            assert data[1][key] == data[0][key], (arch, case, key)
            assert data[-1][key] == data[2][key], (arch, case, key)
        rows.append([arch,case,*[d["text"] for d in data[:3]],*[d["iot_image"] for d in data[:3]]])
assert len(rows) == 30
with (out/"paths.csv").open("w", newline="") as f:
    csv.writer(f,lineterminator="\n").writerows([["arch","case","r4_text","control_text","r5_text","r4_span","control_span","r5_span"],*rows])
print("PASS 30 path controls and three same-path rebuilds")
