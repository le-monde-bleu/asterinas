# SPDX-License-Identifier: MPL-2.0
"""Replay archived assembly checks and compute same-case deltas from P12."""
import csv
import hashlib
import json
from pathlib import Path
import sys
import tomllib

if not __debug__:
    raise SystemExit("assertions required")

old, new = map(Path, sys.argv[1:3])
fields = ["text", "data", "bss", "iot_image", "peak_pages"]


def rows(base):
    with (base / "extensions/resources.csv").open() as f:
        return {(r["arch"], r["case"]): [int(r[k]) for k in fields] for r in csv.DictReader(f)}


before, after = rows(old), rows(new)
assert before.keys() == after.keys() and len(before) == 21
with (new / "external-delta.csv").open("w", newline="") as f:
    out = csv.writer(f, lineterminator="\n")
    out.writerow(["arch", "case", *fields])
    for (arch, case), vals in after.items():
        delta = [v - u for v, u in zip(vals, before[arch, case])]
        out.writerow([arch, case, *delta])
        if case in ("control", "event", "thread"):
            print(arch, case, *delta)

checks = {
    "standard": (0, ["EXT OUTPUT [13, 17]", "finalized=1"]),
    "partial": (2, ["EXT OUTPUT [14, 20]", "EXT OUTPUT [4, 6]", "EXT ORDER 2247 finalized=4"]),
    "dynamic": (
        8,
        ["EXT OUTPUT [91]", "EXT OUTPUT [92]", "EXT OUTPUT [93]", "finalized=5", "EXT RUN rank=2"],
    ),
    "reverse": (1, ["IOT PLACEMENT first=224", "IOT FRAMES free=256"]),
    "fallback": (1, ["IOT PLACEMENT first=0", "IOT FRAMES free=256"]),
}
for arch in ("x86_64", "aarch64", "riscv64"):
    folder = new / "composition" / arch
    log = (folder / "run.txt").read_text()
    assert log.count("BLOCK ") == 15
    for case, (count, markers) in checks.items():
        assert "PASS " + arch + " " + case + " " in log
        prefix = {"reverse": "priority-gateway-reverse", "fallback": "priority-gateway"}.get(
            case, case
        )
        uart = (folder / (prefix + ".uart")).read_bytes()
        assert uart.count(b"IOT DONE") == 1 and all(m.encode() in uart for m in markers)

        def data(name):
            return json.loads((folder / (case + "-" + name + ".json")).read_text())

        size = data("size")
        assert size["slack"] >= 0
        clients = data("clients")
        assert len(clients) == count
        graph = data("plan")["graph"]
        assert set(clients) == {node for node in graph if node.startswith("ext-")}
        lock = (folder / (case + "-boot.lock")).read_bytes().replace(b"\r\n", b"\n")
        assert hashlib.sha256(lock).hexdigest() == size["lock_sha256"]
        packages = [
            p for p in tomllib.loads(lock.decode())["package"] if p["name"].startswith("ext-")
        ]
        assert {p["name"] for p in packages} == set(clients)
        assert all(p["dependencies"] == ["iot-api"] for p in packages)
        print(arch, case, count, "clients, span", size["iot_image"], "slack", size["slack"])
