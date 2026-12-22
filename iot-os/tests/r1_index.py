# SPDX-License-Identifier: MPL-2.0
"""Offline comparison of every archived M7 plan with the R1 role inventory."""
import csv
import json
import sys
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory
import shutil

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / "tools"))
from inventory import inventory, lookup

sys.path.insert(0, str(root / "tests/compat"))
from shadow import project
from demand import Provider, solve
from assembly import CHOICES, resolve, flatten, serialize
from assembler import registry

assert __debug__
index = inventory()
out = root / "results/r1"
out.mkdir(parents=True, exist_ok=True)
assert len(index["roles"]) == 9 and len(index["implementations"]) == 18
for key, choices in CHOICES.items():
    assert lookup(index, key) == dict(default=next(iter(choices)), choices=choices)
assert len(CHOICES) == 14 and sum(map(len, CHOICES.values())) == 39
for role, name in dict(registry.runtime_defaults, ready_queue="ring").items():
    assert lookup(index, role)["default"] == "rt." + name
for role, options in registry.flow_options.items():
    info = lookup(index, role)
    assert info["default"] == "flow." + options[0]
    assert set(info["implementations"]) == {"flow." + v for v in options}
for group in index["legacy"]["categories"].values():
    for trait, item in group["interfaces"].items():
        assert lookup(index, trait) == item
assert lookup(index, "rt.bitmap")["role"] == "ready_queue"
(out / "index.json").write_text(json.dumps(index, sort_keys=True, indent=2) + "\n")
external = json.loads((root / "sdk/examples/m7/review.json").read_text())
reviewed = {
    index["roles"][v["kind"]]["domain"] + "." + k: v for k, v in external.items()
}


def capabilities(doc, d, edges):
    if "manifest" not in doc["application"]:
        return 0
    app = tomllib.loads((d / "app.toml").read_text())["app"]
    expected = json.loads((d / "bindings.json").read_text())
    req = set(app["requires"])
    assert expected["view"] == sorted(req)
    assert expected["permissions"] == sorted(doc["permissions"]["allow"])
    providers = [
        Provider(**p) for group in index["capabilities"].values() for p in group
    ]
    bindings = doc.get("bindings", {})
    service = bindings.get("service.call@1", "standard")
    if service.startswith("client."):
        providers.append(Provider(service, "service.call@1"))
    plan = solve(req | {"platform.tasks@1", "heap.global@1"}, bindings, providers)
    if "module.global_heap" in edges:
        plan["selected"]["heap.global@1"] = edges["module.global_heap"][0]
        plan["reasons"]["heap.global@1"] = "modules.global_heap"
        plan["pruned"] = sorted({*plan["pruned"], "slab"})
    for key, value in plan.items():
        assert value == expected[key], (d, key, value, expected[key])
    return len(plan["selected"])


def ports(doc, d, graph):
    # Project the typed slots in explicit v2 input (no manifest lowering).
    if "manifest" in doc["application"] or doc["system"]["version"] != 2:
        return 0
    values = dict(flatten(doc))
    bindings = {}
    for name, spec in index["ports"].items():
        parent = values.get(spec["parent"], "builtin")
        target = values.get(spec["field"], parent)
        if name == "Hooks" and target == "custom":
            target = parent
        if target == "builtin":
            package = "builtin"
        else:
            path = values[f"components.{target}.path"]
            # Explicit M7 templates name the directory my_X and package ext-X.
            name_in_fixture = path.rsplit("/", 1)[-1].removeprefix("my_")
            assert (
                name_in_fixture
                in json.loads((d / "extensions.json").read_text())["clients"]
            )
            package = "ext-" + name_in_fixture
        bindings["port." + name] = [package]
    for key, value in bindings.items():
        assert value == graph.get(key), (d, key, value, graph.get(key))
    return len(bindings)


def audit(base, file, expected=None):
    rows = []
    for cfg in sorted(base.rglob("system.toml")):
        d = cfg.parent
        raw = cfg.read_text()
        doc = tomllib.loads(raw)
        plan = json.loads((d / "plan.json").read_text())
        old = {k: v for k, v in plan["graph"].items() if k.startswith("module.")}
        model = (
            tomllib.loads((d / "app.toml").read_text())["app"]["model"]
            if (d / "app.toml").exists()
            else None
        )
        new = project(index, doc, model, reviewed)
        assert new == old, (cfg, old, new)
        if doc["system"]["version"] == 1:
            values = {
                k: v
                for k, v in flatten(doc)
                if not k.startswith("components.")
                and k
                not in (
                    "application.logic",
                    "application.worker",
                    "memory.placement_provider",
                )
            }
            _, features, graph = resolve(serialize(values))
            assert sorted(features) == sorted(plan["features"]), cfg
            assert all(plan["graph"].get(k) == v for k, v in graph.items()), cfg
        rows.append(
            [
                d.relative_to(base).as_posix(),
                doc["system"]["version"],
                len(new),
                capabilities(doc, d, new),
                ports(doc, d, plan["graph"]),
                json.dumps(new, sort_keys=True),
            ]
        )
    if expected:
        assert len(rows) == expected
    with (out / file).open("w", newline="") as f:
        csv.writer(f, lineterminator="\n").writerows(
            [["config", "version", "roles", "capabilities", "ports", "edges"], *rows]
        )
    print(
        "PASS", file, len(rows), "plans,", sum(row[2] for row in rows), "module edges"
    )


audit(root / "results/m7", "archive.csv", 412)
if len(sys.argv) > 1:
    audit(Path(sys.argv[1]), "boards.csv", 45)


def reject(action, reason):
    try:
        action()
    except ValueError as exc:
        assert reason in str(exc), exc
        print("BLOCK", exc)
    else:
        raise AssertionError(reason)


with TemporaryDirectory() as td:
    tree = Path(td).resolve()
    for top in ["catalog", "contracts", "components", "critical"]:
        shutil.copytree(root / top, tree / top, ignore=shutil.ignore_patterns("target"))
    (tree / "tools").mkdir()
    shutil.copyfile(root / "tools/component.toml", tree / "tools/component.toml")
    for name, original, change, why in [
        ("profiles/default", "rt.fifo", "rt.ring", "default mismatch"),
        ("roles/flow", '"basic"', '"dense"', "duplicate"),
        ("roles/flow", '"event"', '"../event"', "invalid implementation"),
        ("roles/flow", '"event", ', "", "flow coverage"),
        ("roles/modules", "review = true", "review = false", "review scope"),
        (
            "roles/modules",
            'trait = "Scheduler"',
            'trait = "Undefined"',
            "contract drift",
        ),
        (
            "roles/modules",
            'context = "boot-irq"',
            'context = "irq-locked"',
            "context mismatch",
        ),
    ]:
        p = tree / "catalog" / (name + ".toml")
        before = p.read_text()
        assert original in before
        p.write_text(before.replace(original, change, 1))
        reject(lambda: inventory(tree), why)
        p.write_text(before)

for choices, why in [
    ({"scheduler": "rt.edf", "ready_queue": "rt.bitmap"}, "queue conflict"),
    ({"scheduler": "rt.bitmap"}, "wrong contract"),
    ({"services": "flow.event"}, "wrong contract"),
    ({"services": "client.same", "dispatcher": "client.same"}, "collision"),
    ({"global_heap": "mem.bits"}, "wrong contract"),
    ({"global_heap": "mem.unknown"}, "missing"),
    ({"operation": 95}, "scaled"),
]:
    reject(lambda: project(index, {"modules": choices}, "event", reviewed), why)
print("PASS inventory, defaults, policy and contract checks")
