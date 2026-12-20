# SPDX-License-Identifier: MPL-2.0
"""Verify archived external workloads and compare each with its local control."""
import csv
import hashlib
import json
from pathlib import Path
import re
import sys
import tomllib

if not __debug__:
    raise SystemExit("assertions required")
root = Path(sys.argv[1])
cases = {
    "control": [],
    "event": ["EXT LABEL 257", "EXT OUTPUT [20, 34]", "EXT MODEL event", "offset=240 ok=true"],
    "thread": ["EXT OUTPUT [10, 14]", "EXT MODEL thread"],
    "alternate": [
        "EXT LABEL 513",
        "EXT ORDER 321 finalized=3",
        "EXT OUTPUT [28, 52]",
        "quantum=1",
        "offset=16 ok=true",
    ],
    "invalid": [
        "EXT REJECT selector",
        "EXT REJECT init rank=2",
        "EXT REJECT sensor",
        "EXT OUTPUT [0, 1, 2, 3]",
        "EXT ORDER 31 finalized=2",
    ],
    "hooks": ["quantum=0", "EXT OUTPUT [20, 34]"],
    "cleanup": ["EXT OUTPUT [20, 34]", "offset=240 ok=false", "offset=240 ok=true"],
}
assert "PASS 23 pre-Cargo" in (root / "host.txt").read_text()
cli = (root / "cli.txt").read_text()
assert "IOT DONE" in cli and "EXT OUTPUT [20, 34]" in cli
columns = ["text", "data", "bss", "iot_image", "peak_pages"]
with (root / "resources.csv").open("w", newline="") as out:
    writer = csv.writer(out, lineterminator="\n")
    writer.writerow(["arch", "case", *columns, "slack", *["delta_" + col for col in columns]])
    for arch in ("x86_64", "aarch64", "riscv64"):
        folder = root / arch
        neg = (folder / "negative.txt").read_text().splitlines()
        assert len(neg) == 8 and all(line.startswith("BLOCK") for line in neg)
        for case, markers in cases.items():
            report = json.loads((folder / (case + "-size.json")).read_text())
            log = (folder / (case + ".uart")).read_bytes().decode(errors="replace")
            assert log.count("IOT DONE") == 1 and "IOT ROUTE create=8 mismatch=reject" in log
            assert all(m in log for m in markers), (arch, case)
            lock = folder / (case + ".lock")
            assert (
                hashlib.sha256(lock.read_bytes().replace(b"\r\n", b"\n")).hexdigest()
                == report["lock_sha256"]
            )
            deps = tomllib.loads(lock.read_text())["package"]
            clients = [pkg for pkg in deps if pkg["name"].startswith("ext-")]
            assert report["iot_limit"] == 8388608 and report["iot_stacks"] == 4194304
            assert (
                report["iot_heap"] == 1048576
                and report["slack"] == 3145728 - report["iot_image"] >= 0
            )
            report["peak_pages"] = int(re.search(r"IOT HEAP [^\n]+?peak=(\d+)", log)[1])
            vals = [report[col] for col in columns]
            if case == "control":
                control = vals
                assert not clients and "EXT LABEL" not in log
            else:
                assert len(clients) == 6 and all(p["dependencies"] == ["iot-api"] for p in clients)
                if case not in ("alternate", "invalid"):
                    assert "EXT ORDER 123 finalized=3" in log
                audit = json.loads((folder / (case + "-clients.json")).read_text())
                assert set(audit) == {p["name"] for p in clients}
                assert all(
                    set(record["dependencies"]) == {"core", "compiler_builtins", "alloc", "iot_api"}
                    for record in audit.values()
                )
                spec = json.loads((folder / (case + "-extensions.json")).read_text())
                assert spec["configuration"]["system.platform"] == arch
                assert len(spec["clients"]) == 6
            delta = [v - c for v, c in zip(vals, control)]
            writer.writerow([arch, case, *vals, report["slack"], *delta])
            if case in ("event", "thread", "alternate"):
                print(arch, case, "delta", *delta, "slack", report["slack"])
        print(arch, "PASS 7 boots, 8 compile rejections")
