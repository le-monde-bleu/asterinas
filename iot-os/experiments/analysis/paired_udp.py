# SPDX-License-Identifier: MPL-2.0
"""Compare like-for-like R4 and R5 boots and retain round-level variation."""
import csv
import json
import math
from pathlib import Path
from statistics import median
import sys

assert __debug__
out = Path(sys.argv[1]).resolve()
before = Path(__file__).resolve().parents[2] / "results/r4/records/m7/x86_64"
rows = []
for name in ["time0", "time1", "workers", "lanes", "slab"]:
    case = "udp-" + name
    for status in ("reply", "busy"):
        fields = []
        for stage, parent in [
            ("r4", out / "path/path-control/x86_64"),
            ("r5", out / "records/m7/x86_64"),
        ]:
            size = json.loads((parent / case / "size.json").read_text())
            if stage == "r4":
                assert (
                    size["elf_sha256"]
                    == json.loads((before / case / "size.json").read_text())[
                        "elf_sha256"
                    ]
                )
            values = []
            for i in range(10):
                folder = out / "paired" / str(i) / case / stage
                assert (folder / "image.sha256").read_text() == size["image_sha256"]
                assert b"IOT DONE" in (folder / "run.uart").read_bytes()
                assert len(json.loads((folder / "peers.json").read_text())) == 4
                with (folder / "packets.csv").open() as f:
                    packets = list(csv.DictReader(f))
                assert (
                    len(packets) == 74
                    and sum(int(p["status"]) > 2 for p in packets) == 4
                )
                times = [
                    int(p["rtt_ns"])
                    for p in packets
                    if (p["status"] == "2") == (status == "busy")
                ]
                assert len(times) == (48 if status == "busy" else 26)
                values.append(times)
            fields.append(values)
        merged = [sorted(x for times in series for x in times) for series in fields]
        n = len(merged[0])
        diffs = [median(b) - median(a) for a, b in zip(*fields)]
        rows.append(
            [
                case,
                status,
                n,
                *[
                    x
                    for series in merged
                    for x in (
                        median(series),
                        series[math.ceil(0.95 * n) - 1],
                        series[math.ceil(0.99 * n) - 1],
                    )
                ],
                median(diffs),
                sum(d > 0 for d in diffs),
            ]
        )
with (out / "paired.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [
            [
                "case",
                "status",
                "n_per_image",
                "r4_median_ns",
                "r4_p95_ns",
                "r4_p99_ns",
                "r5_median_ns",
                "r5_p95_ns",
                "r5_p99_ns",
                "median_paired_delta_ns",
                "r5_slower_rounds",
            ],
            *rows,
        ]
    )
print("PASS 50 pairs of x86_64 UDP boots")
