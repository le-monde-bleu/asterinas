# SPDX-License-Identifier: MPL-2.0
"""Check role coverage, heap counters and return to standard implementations."""
import csv
import json
from pathlib import Path
import re
import sys
import subprocess

assert __debug__
out = Path(sys.argv[1]).resolve()
subprocess.run(
    [sys.executable, "-B", Path(__file__).with_name("r2_report.py"), out, "--r3"],
    check=True,
)


def data(p, key):
    return json.loads((p / (key + ".json")).read_text())


def check(p):
    expected = data(p, "expected")
    plan = data(p, "plan")
    clients = set(plan["clients"])
    selected = {
        v.replace("client.", "flow.client").replace(".", "-") for v in expected.values()
    }
    assert selected == {
        k
        for k in clients
        if k.startswith(("rt-", "mem-", "flow-")) and not k.endswith("-api")
    }
    assert all("ext-" + k in plan["graph"] for k in selected)
    actual = {
        k[4:]
        for k in data(p, "clients")
        if k.startswith(("ext-flow-", "ext-rt-", "ext-mem-")) and not k.endswith("-api")
    }
    assert actual == selected, (p, actual, selected)
    log = (p / "run.uart").read_bytes().decode(errors="replace")
    assert "IOT DONE" in log and "panicked" not in log
    assert "EXT OUTPUT " + str(data(p, "vectors")["expected"]) in log
    return expected, log


rows = []
for arch in ("x86_64", "aarch64", "riscv64"):
    for rev in ("baseline", "boards"):
        base = out / rev / "m7" / arch
        coverage = set()
        for name in (
            "pool0",
            "pool1",
            "svc-all",
            "stats-time0",
            "stats-time1",
            "stats-min",
        ):
            p = base / name
            expected, log = check(p)
            if name in ("svc-all", "stats-time1"):
                coverage.update(expected)
            if name.startswith("stats-time"):
                m = re.search(
                    r"M7 pages=(\d+) peak=(\d+) records=(\d+) controller=(\d+) scheduler=(\d+)",
                    log,
                )
                assert m
                rows.append(
                    [
                        arch,
                        rev,
                        name,
                        *map(int, m.groups()),
                        int((p / "build_ns.txt").read_text()),
                    ]
                )
        assert len(coverage) == 9
    for name in ("pool0", "stats-time0"):
        p = out / "rollback" / arch / name
        check(p)
        for key in ("plan", "expected", "bindings", "clients"):
            assert data(p, key) == data(base / name, key), (arch, name, key)
        assert data(p, "size")["elf_sha256"] == data(base / name, "size")["elf_sha256"]
        print("PASS return", arch, name)
with (out / "meters.csv").open("w", newline="") as f:
    w = csv.writer(f, lineterminator="\n")
    w.writerow(
        "platform revision case pages peak records controller scheduler build_ns".split()
    )
    w.writerows(rows)
print("PASS external coverage, meter and return checks")
