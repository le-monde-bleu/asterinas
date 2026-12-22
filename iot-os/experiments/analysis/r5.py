# SPDX-License-Identifier: MPL-2.0
"""Pair the complete successive product matrix and verify probe selection."""
import csv
import json
from pathlib import Path
from statistics import median
import re
import sys

root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tests"))
from paired_signals import data, signals

assert __debug__
out = Path(sys.argv[1]).resolve()
prev, stage = ("r5", "r6") if "--r6" in sys.argv else ("r4", "r5")
old = root / f"results/{prev}/records"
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


probe_rows = []
pairs = []
meters = []
metrics = "text data bss iot_image iot_stacks iot_heap".split()
for f in sorted(old.glob("m[4567]/*/*/size.json")):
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
        "app_features",
        "cargo_features",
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
    enabled = "m7-meter" in after["features"]
    assert (
        "experiments/probes/meter.rs" in data(b, "inputs")["sources"]
    ) == enabled, rel
    if rel.parts[0] == "m7":
        proof = data(b, "meter")
        assert proof["enabled"] == bool(proof["symbols"]) == enabled, rel
        assert all("aster_iot::meter::" in line for line in proof["symbols"])
        assert (b"M7 pages=" in (b / "run.uart").read_bytes()) == enabled, rel
        probe_rows.append(
            [
                rel.as_posix(),
                int(enabled),
                len(proof["symbols"]),
                *[int((p / "build_ns.txt").read_text()) for p in (a, b)],
            ]
        )
    if enabled:
        assert signature(a) == signature(b), rel
        meters.append(
            [
                rel.as_posix(),
                *signature(a),
                *signature(b),
                *[int((p / "build_ns.txt").read_text()) for p in (a, b)],
            ]
        )
assert len(pairs) == 267 and len(meters) == 30
assert len(probe_rows) == 120 and sum(r[1] for r in probe_rows) == 30
table("probes", f"case enabled symbols {prev}_build_ns {stage}_build_ns", probe_rows)
print("PASS 90 unmetered and 30 metered M7 ELFs")
table(
    "comparison",
    "case plan_id before after slack delta_text delta_data delta_bss delta_span delta_stack delta_heap same_elf",
    pairs,
)
table(
    "meters",
    f"case {prev}_pages {prev}_peak {prev}_records {prev}_controller {prev}_scheduler {stage}_pages {stage}_peak {stage}_records {stage}_controller {stage}_scheduler {prev}_build_ns {stage}_build_ns",
    meters,
)
for arch in archs:
    subset = [r for r in pairs if r[0].split("/")[1] == arch]
    assert len(subset) == 89
    print("identical ELFs", sum(row[-1] for row in subset))
    print(arch, "89 pairs, min slack", min(r[4] for r in subset))
    for i, label in enumerate(metrics, 5):
        values = [r[i] for r in subset]
        print(label, "delta min/median/max", min(values), median(values), max(values))
print("PASS 267 paired plans, functional traces, budgets and 30 heap probes")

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
assert (new / "history.csv").is_file()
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

legacy = []
for arch in archs:
    for f in sorted((old / arch).glob("*/size.json")):
        case = f.parent.name
        a, b = f.parent, new / arch / case
        before, after = [data(d, "size") for d in (a, b)]
        for k in (
            "features",
            "app_features",
            "cargo_features",
            "lock_sha256",
            "rustc",
            "iot_limit",
            "iot_heap",
            "iot_stacks",
        ):
            assert before[k] == after[k], (arch, case, k)
        for k in ("recipe.rs", "bindings.json", "plan.json"):
            if (a / k).exists() or (b / k).exists():
                assert (a / k).read_text() == (b / k).read_text(), (arch, case, k)
        assert after["slack"] >= 0
        legacy.append(
            [
                arch,
                case,
                before["iot_image"],
                after["iot_image"],
                after["slack"],
                *[after[k] - before[k] for k in metrics],
                *([int(before["elf_sha256"] == after["elf_sha256"])] if stage == "r6" else []),
            ]
        )
assert len(legacy) == 69
table(
    "compatibility",
    "arch case before after slack delta_text delta_data delta_bss delta_span delta_stack delta_heap" + (" same_elf" if stage == "r6" else ""),
    legacy,
)
print("PASS 69 compatibility pairs")
if stage == "r6":
    print("identical compatibility ELFs", sum(row[-1] for row in legacy))


def cases(folder):
    return {
        p.relative_to(folder)
        for p in folder.rglob("*.uart")
        if "rounds" not in p.relative_to(folder).parts
    }


with (root / "results/r0/cases.csv").open() as f:
    original = {Path(row["uart"]): row for row in csv.DictReader(f)}
boots = cases(new)
assert boots == set(original) and len(boots) == 685
assert len({row["case_id"] for row in original.values()}) == 685
assert boots == cases(old), (boots - cases(old), cases(old) - boots)
rows = []
for path in sorted(boots):
    arch = next((a for a in archs if a in path.parts), "riscv64")
    expected = "abort" if "abort-bits-pages" in path.parts else "done"
    case = original[path]
    assert case["arch"] == arch and case["expected"] == ("oom" if expected == "abort" else "pass"), path
    history = "manual" in path.parts or (
        path.parts[0] == "epoch" and path.parts[2] in ("p13", "m3")
    )
    for folder in [old, new]:
        log = (folder / path).read_bytes()
        assert (b"IOT DONE" in log) == (expected == "done"), path
    rows.append(
        [case["case_id"], arch, case["workload"], path.as_posix(), expected, "historical" if history else "candidate"]
    )
assert sum(r[-1] == "historical" for r in rows) == 9
table("boots", "case_id arch workload uart expected source", rows)
print(f"PASS 685 matching R0 case IDs and {prev.upper()} paths, 9 historical controls")
