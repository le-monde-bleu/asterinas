# SPDX-License-Identifier: MPL-2.0
"""Compare like-for-like M6 recipes with their M7 rebuilds."""
import csv
import json
import statistics
import sys
from pathlib import Path

assert __debug__
old, new = map(Path, sys.argv[1:])
rows = []
for arch in ("x86_64", "aarch64", "riscv64"):
    cases = sorted(p.parent.name for p in (old / arch).glob("*/size.json"))
    assert len(cases) == 23
    changes = []
    for case in cases:
        left, right = old / arch / case, new / arch / case
        a, b = (json.loads((d / "size.json").read_text()) for d in (left, right))
        for key in ("rustc", "features", "lock_sha256", "iot_heap", "iot_stacks", "iot_limit"):
            assert a[key] == b[key], (arch, case, key)
        for name in ("recipe.rs", "bindings.json"):
            if name == "recipe.rs" or (left / name).exists() or (right / name).exists():
                assert (left / name).read_text() == (right / name).read_text(), (case, name)
        delta = b["iot_image"] - a["iot_image"]
        changes.append(delta)
        rows.append([arch, case, a["iot_image"], b["iot_image"], delta,
                     *[b[k] - a[k] for k in ("text", "data", "bss")]])
    print(arch, min(changes), statistics.median(changes), max(changes))
with (new / "baseline.csv").open("w", newline="") as f:
    writer = csv.writer(f, lineterminator="\n")
    writer.writerow("arch case m6_B m7_B delta_B text_delta data_delta bss_delta".split())
    writer.writerows(rows)
