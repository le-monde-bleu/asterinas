# SPDX-License-Identifier: MPL-2.0
"""Recheck archived M7, R0 and R1 bindings, code size and guest-side effects."""
import csv
import json
import re
import sys
from collections import Counter
from pathlib import Path

assert __debug__
root = (
    Path(sys.argv[1])
    if len(sys.argv) > 1
    else Path(__file__).resolve().parents[1] / "results"
)
historical = root / "m7"
baseline = root / "r0/boards"
candidate = root / "r1/boards"
metrics = ("text", "data", "bss", "iot_image")
rows = []


def read(path, filename):
    return json.loads((path / filename).read_text())


def verify(base, rel):
    case = base / rel
    old = historical / rel
    m = read(case, "size.json")
    previous = read(old, "size.json")
    for field in (
        "features",
        "lock_sha256",
        "rustc",
        "iot_stacks",
        "iot_heap",
        "iot_limit",
    ):
        assert m[field] == previous[field], (rel, field)
    assert m["slack"] >= 0
    for filename in ("plan.json", "bindings.json", "system.toml", "recipe.rs"):
        assert (case / filename).read_text() == (old / filename).read_text(), (
            case,
            filename,
        )
    inputs = read(case, "inputs.json")["sources"]
    reference = read(old, "inputs.json")["sources"]
    for key in reference:
        if not key.startswith("tools/"):
            assert inputs[key] == reference[key], (rel, key)
    log = (case / "run.uart").read_bytes().decode(errors="replace")
    prior = (old / "run.uart").read_bytes().decode(errors="replace")
    if rel.name == "abort-bits-pages":
        assert "IOT DONE" not in log
        assert "M5 INJECT next allocation" in log and "Heap allocation error" in log
        assert (case / "exit.txt").read_text() == (old / "exit.txt").read_text()
    else:
        assert (
            "IOT DONE" in log
            and "panicked" not in log
            and "Heap allocation error" not in log
        )
    pattern = r"EXT OUTPUT \[[^\]]*\]|M4 order=\d+|M6 dispatch=\d+ failed=\d+ trace=\d+|IOT FRAMES free=\d+|IOT DATAGRAM handled=\d+ busy=\d+|M5 INJECT next allocation"
    signals = re.findall(pattern, log)
    assert signals and signals == re.findall(pattern, prior), (rel, signals)
    if "udp" in rel.name:
        with (case / "packets.csv").open() as f:
            packets = list(csv.DictReader(f))
        assert len(packets) == 74
        with (old / "packets.csv").open() as f:
            reference_packets = list(csv.DictReader(f))

        def outcomes(batch):
            return Counter(
                (p["device"], p["sequence"], p["reading"], p["status"], p["lane"])
                for p in batch
            )

        assert outcomes(packets) == outcomes(reference_packets), rel
        if rel.name == "udp-workers":
            assert len(read(case, "peers.json")) == 4
    return m


counts = Counter()
for path in sorted(candidate.glob("*/*/*/size.json")):
    rel = path.parent.relative_to(candidate)
    suite, arch, name = rel.parts
    counts[arch] += 1
    m = verify(candidate, rel)
    prev = read(historical / rel, "size.json")
    pair = ""
    if suite == "m4":
        b = verify(baseline, rel)
        assert m["elf_sha256"] == b["elf_sha256"], rel
        assert all(m[key] == b[key] for key in metrics)
        pair = b["elf_sha256"]
    rows.append(
        [
            rel.as_posix(),
            m["iot_image"],
            m["slack"],
            *[m[k] - prev[k] for k in metrics],
            m["elf_sha256"],
            pair,
            int(m["elf_sha256"] == prev["elf_sha256"]),
        ]
    )
assert counts == {"x86_64": 15, "aarch64": 15, "riscv64": 15}
assert sum(bool(row[-2]) for row in rows) == 15
with (root / "r1/comparison.csv").open("w", newline="") as out:
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(
        "case span slack delta_text delta_data delta_bss delta_span r1_elf r0_elf same_m7_elf".split()
    )
    writer.writerows(rows)
print("PASS R0 15 matching pairs, R1 42 normal + 3 expected OOM")
print("M7 same ELF", sum(row[-1] for row in rows), "of 45")
print("M7 delta span", Counter(row[6] for row in rows))
