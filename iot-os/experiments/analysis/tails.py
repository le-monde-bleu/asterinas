# SPDX-License-Identifier: MPL-2.0
"""Keep the two x86 runs separate. Compute nearest-rank RTT quantiles per status."""
import csv
import json
import math
from pathlib import Path
from statistics import median
import sys

assert __debug__
out = Path(sys.argv[1]).resolve()
before, after = ("r5", "r6") if "--r6" in sys.argv else ("r4", "r5")
old = Path(__file__).resolve().parents[2] / f"results/{before}/records"
rows = []
for series, base in [(before, old), (after, out / "records"), ("repeat", out / "repeat")]:
    for arch in ["x86_64"] if series == "repeat" else ["x86_64", "aarch64", "riscv64"]:
        for variant in ("time0", "time1", "workers", "lanes", "slab"):
            name = "udp-" + variant
            values = {"busy": [], "reply": []}
            for i in range(10):
                for kind in ["stats", "udp"]:
                    case = kind + "-" + variant
                    d = base / "rounds" / arch / str(i) / case
                    image = (
                        (old if series == before else out / "records")
                        / "m7"
                        / arch
                        / case
                        / "size.json"
                    )
                    assert (d / "image.sha256").read_text() == json.loads(
                        image.read_text()
                    )["image_sha256"]
                    log = (d / "run.uart").read_bytes()
                    assert b"IOT DONE" in log and b"M7 pages=" in log
                    if kind == "stats":
                        assert b"EXT OUTPUT [29, 29, 86, 71]" in log
                    else:
                        assert b"IOT DATAGRAM handled=30 busy=48" in log
                        assert len(json.loads((d / "peers.json").read_text())) == 4
                        with (d / "packets.csv").open() as f:
                            packets = list(csv.DictReader(f))
                        assert len(packets) == 74
                        for r in packets:
                            values["busy" if r["status"] == "2" else "reply"].append(
                                int(r["rtt_ns"])
                            )
            for status, times in values.items():
                times.sort()
                n = len(times)
                assert n == (480 if status == "busy" else 260)
                rows.append(
                    [
                        series,
                        arch,
                        name,
                        status,
                        n,
                        median(times),
                        times[math.ceil(0.95 * n) - 1],
                        times[math.ceil(0.99 * n) - 1],
                    ]
                )
with (out / "tails.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [
            ["series", "arch", "case", "status", "n", "median_ns", "p95_ns", "p99_ns"],
            *rows,
        ]
    )
print("PASS matched media, RTT quantiles and 100 extra x86_64 boots")
