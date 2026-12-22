# SPDX-License-Identifier: MPL-2.0
"""Offline R6 acceptance. Compare build products separately from run variance."""
import csv
from pathlib import Path
from statistics import median
import sys

assert __debug__
out = Path(sys.argv[1]).resolve()
old = Path(__file__).resolve().parents[2] / "results/r5/records"
new = out / "records"
arches = ("x86_64", "aarch64", "riscv64")


def rows(base, name):
    with (base / (name + ".csv")).open(encoding="utf8") as f:
        return list(csv.DictReader(f))


assert (out / "before.sha256").read_bytes() == (out / "after.sha256").read_bytes()
assert (out / "r5-generated.json").read_bytes() == (
    out / "r6-generated.json"
).read_bytes()
for table, n in (("comparison", 267), ("compatibility", 69)):
    data = rows(out, table)
    assert len(data) == n
    for r in data:
        assert r["same_elf"] == "1" and r["before"] == r["after"], r
        assert all(int(v) == 0 for k, v in r.items() if k.startswith("delta_")), r
cache = rows(out, "build-cache")
assert len(cache) == 6 and {(r["arch"], r["mode"]) for r in cache} == {
    (a, m) for a in arches for m in ("cold", "reuse")
}
for table in ("coverage", "substitutions", "effort"):
    assert rows(old, table) == rows(new, table), table
print(
    "PASS unchanged framework digest, generation, 336 ELFs, coverage and substitutions"
)
for arch in arches:
    coverage = [r for r in rows(new, "coverage") if r["arch"] == arch]
    assert len(coverage) == 144 and sum(int(r["hits"]) > 0 for r in coverage) == 140
    assert len([r for r in rows(new, "substitutions") if r["arch"] == arch]) == 9
    paired = [r for r in rows(out, "comparison") if r["case"].split("/")[1] == arch]
    legacy = [r for r in rows(out, "compatibility") if r["arch"] == arch]
    probes = [r for r in rows(out, "probes") if r["case"].split("/")[1] == arch]
    assert (len(paired), len(legacy), len(probes)) == (89, 23, 40)
    print(
        arch,
        "min slack",
        min(int(r["slack"]) for r in paired + legacy),
        "build median seconds",
        *[
            round(median(int(r[v + "_build_ns"]) for r in probes) / 1e9, 3)
            for v in ("r5", "r6")
        ]
    )
network = rows(new, "network")
assert len(network) == 150
assert [
    sum(int(r[k]) for r in network)
    for k in ("received", "busy", "protocol_reject", "timeout")
] == [11700, 7200, 600, 0]
assert len(rows(out, "tails")) == 70


def performance(base):
    data = rows(base, "performance")
    result = {(r["arch"], r["case"], r["metric"]): r for r in data}
    assert len(result) == len(data) == 321
    return result


a, b = performance(old), performance(new)
assert a.keys() == b.keys()
with (out / "timing.csv").open("w", newline="") as f:
    w = csv.writer(f, lineterminator="\n")
    w.writerow(
        "arch case metric unit n r5_median r5_p95 r5_p99 r6_median r6_p95 r6_p99".split()
    )
    for key in sorted(a):
        x, y = a[key], b[key]
        assert (x["unit"], x["n"]) == (y["unit"], y["n"])
        if x["unit"] in ("bytes", "pages"):
            assert x == y, key
        w.writerow(
            [
                *key,
                x["unit"],
                x["n"],
                *[r[q] for r in (x, y) for q in ("median", "p95", "p99")],
            ]
        )
print("PASS 11700 requests, 0 timeout, 321 metric pairs")
