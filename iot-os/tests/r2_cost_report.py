# SPDX-License-Identifier: MPL-2.0
"""Summarize repeated measurements, with host and kernel costs kept separate."""
import csv
import json
from pathlib import Path
from statistics import median
import sys

assert __debug__
root = Path(sys.argv[1])
runs = {}
if "--r6" in sys.argv:
    before, after = "r5", "r6"
elif "--r5" in sys.argv:
    before, after = "r4", "r5"
elif "--r4" in sys.argv:
    before, after = "r3", "r4"
else:
    before, after = ("r2", "r3") if "--r3" in sys.argv else ("r1", "r2")
for phase in (before, after):
    runs[phase] = {}
    for line in (root / (phase + "-cost.jsonl")).read_text().splitlines():
        row = json.loads(line)
        name = row["config"]
        assert (
            len(row["samples_ns"]) == 21
            and median(row["samples_ns"]) == row["median_ns"]
        )
        runs[phase].setdefault(name, []).append(row)
assert runs[before].keys() == runs[after].keys()
with (root / "host-cost.csv").open("w", newline="") as f:
    writer = csv.writer(f, lineterminator="\n")
    writer.writerow(
        f"case {before}_ms {after}_ms delta_ms {before}_peak {after}_peak {before}_json {after}_json".split()
    )
    for case in runs[before]:
        pair = [runs[p][case] for p in (before, after)]
        assert all(len(group) == 3 for group in pair)
        times = [
            median(x for row in group for x in row["samples_ns"]) / 1e6
            for group in pair
        ]
        peaks = [median(row["peak_python_bytes"] for row in group) for group in pair]
        sizes = []
        for group in pair:
            (size,) = {row["plan_bytes"] for row in group}
            sizes.append(size)
        writer.writerow(
            [
                case,
                *(round(v, 3) for v in (*times, times[1] - times[0])),
                *peaks,
                *sizes,
            ]
        )
print((root / "host-cost.csv").read_text())
