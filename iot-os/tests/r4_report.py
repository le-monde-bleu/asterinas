# SPDX-License-Identifier: MPL-2.0
"""Pair like-for-like R3 and R4 boots. Verify R4 inputs against the frozen tree."""
import csv
import json
from pathlib import Path
from statistics import median
import re
import sys
from paired_signals import data, signals

assert __debug__
root = Path(__file__).resolve().parents[1]
out = Path(sys.argv[1]).resolve()
old = root / "results/r3/boards"
new = out / "records"
archs = ("x86_64", "aarch64", "riscv64")


def table(name, fields, rows):
    with (out / (name + ".csv")).open("w", newline="") as f:
        writer = csv.writer(f, lineterminator="\n")
        writer.writerow(fields.split())
        writer.writerows(rows)


def signature(path):
    m = re.search(
        rb"M7 pages=(\d+) peak=(\d+) records=(\d+) controller=(\d+) scheduler=(\d+)",
        (path / "run.uart").read_bytes(),
    )
    assert m, path
    return list(map(int, m.groups()))


clock = []
pairs = []
meters = []
metrics = "text data bss iot_image iot_stacks iot_heap".split()
for f in sorted(old.glob("*/*/*/size.json")):
    rel = f.parent.relative_to(old)
    a, b = old / rel, new / rel
    size, after = [data(p, "size") for p in (a, b)]
    plan = data(b, "plan")
    assert data(a, "plan") == plan, rel
    for k in ("bindings",):
        assert data(a, k) == data(b, k), rel
    for key in ("app.toml", "system.toml", "recipe.rs"):
        assert (a / key).read_text() == (b / key).read_text(), (rel, key)
    for key in (
        "features",
        "rustc",
        "lock_sha256",
        "iot_stacks",
        "iot_heap",
        "iot_limit",
    ):
        assert size[key] == after[key], (rel, key)
    assert after["slack"] >= 0 and plan["id"] == data(b, "inputs")["plan_id"]
    assert (
        plan["clients"]
        == data(b, "extensions")["clients"]
        == data(a, "extensions")["clients"]
    )
    assert signals(a, rel.name == "abort-bits-pages") == signals(
        b, rel.name == "abort-bits-pages"
    ), rel
    pairs.append(
        [
            rel.as_posix(),
            plan["id"],
            size["iot_image"],
            after["iot_image"],
            after["slack"],
            *[after[k] - size[k] for k in metrics],
            int(size["elf_sha256"] == after["elf_sha256"]),
        ]
    )
    if rel.name in ("stats-time0", "stats-time1"):
        assert signature(a) == signature(b), rel
        if (out / "clock").exists():
            d = out / "clock" / rel.parts[1] / rel.name
            assert data(d, "plan") == plan
            control = data(d, "inputs")["sources"]
            final = data(b, "inputs")["sources"]
            key = "runtime/platform/ostd/mod.rs"
            assert control.keys() == final.keys()
            assert {k for k in control if control[k] != final[k]} == {key}
            for k in (
                "features",
                "cargo_features",
                "app_features",
                "lock_sha256",
                "rustc",
            ):
                assert data(d, "size")[k] == after[k], (rel, k)
            live, peak, *objects = signature(b)
            assert signature(d) == [live + 1, peak + 1, *objects], rel
            clock.append([rel.as_posix(), live + 1, peak + 1, live, peak])
        meters.append(
            [
                rel.as_posix(),
                *signature(a),
                *signature(b),
                *[int((p / "build_ns.txt").read_text()) for p in (a, b)],
            ]
        )
if (out / "clock").exists():
    assert len(clock) == 6
    table("clock", "case pointer_live pointer_peak generic_live generic_peak", clock)
    print("PASS six clock controls, one fewer live and peak page each")
assert len(pairs) == 63 and len(meters) == 6
table(
    "comparison",
    "case plan_id before after slack delta_text delta_data delta_bss delta_span delta_stack delta_heap same_elf",
    pairs,
)
table(
    "meters",
    "case r3_pages r3_peak r3_records r3_controller r3_scheduler r4_pages r4_peak r4_records r4_controller r4_scheduler r3_build_ns r4_build_ns",
    meters,
)
for arch in archs:
    subset = [r for r in pairs if r[0].split("/")[1] == arch]
    assert len(subset) == 21
    print(arch, "21 pairs, min slack", min(r[4] for r in subset))
    for i, label in enumerate(metrics, 5):
        values = [r[i] for r in subset]
        print(label, "delta min/median/max", min(values), median(values), max(values))
print("PASS 63 paired plans, functional traces, budgets and six heap probes")

seal = data(new / "m7" / "x86_64", "seal")
for arch in archs:
    assert data(new / "m7" / arch, "seal") == seal
for suite in ("m4", "m5", "m6", "m7"):
    files = list((new / suite).glob("*/*/inputs.json"))
    assert len(files) == {"m4": 42, "m5": 48, "m6": 57, "m7": 120}[suite]
    for p in files:
        sources = data(p.parent, "inputs")["sources"]
        assert "runtime/image/entry.rs" in sources
        assert all(sources[k] == seal[k] for k in sources), p
        size = data(p.parent, "size")
        graph = data(p.parent, "plan")["graph"]
        worker = "port.Datagram" in graph
        assert set(size["cargo_features"]) == set(size["features"]) | (
            {"datagram-worker"} if worker else set()
        ), p
        assert size["app_features"] == ["selected"], p
        assert {k for k in sources if k.startswith("applications/")} == {
            "applications/compat.rs"
        }, p
print("PASS 267 board input inventories against M7 seal")
if (new / "history.csv").is_file():
    for arch in archs:
        for role in ("monitor", "actuator", "gateway"):
            for cfg, expected in [
                (role, ["selected"]),
                ("legacy-" + role, [role, "selected"]),
            ]:
                d = new / arch / cfg
                assert data(d, "size")["app_features"] == sorted(expected), d
            assert data(new / arch / role, "frames") == data(
                new / arch / ("legacy-" + role), "frames"
            )
    print("PASS compatibility app selection and serial frames")
    uarts = [f for f in new.rglob("*.uart") if "rounds" not in f.relative_to(new).parts]
    failed = [f for f in uarts if b"IOT DONE" not in f.read_bytes()]
    assert len(uarts) == 685 and len(failed) == 3, (len(uarts), failed)
    assert all(
        "abort-bits-pages" in f.parts and b"Heap allocation error" in f.read_bytes()
        for f in failed
    )
    print("PASS 682 normal functional boots, 3 expected aborts")
