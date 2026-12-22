# SPDX-License-Identifier: MPL-2.0
"""Run the original host suites with an isolated differential check per SDK inspect.

Only this process substitutes candidate lookup tables. The original snapshot is
always the one returned to test callers, even when generating build projects.
"""
import json
import os
import runpy
import sys
import tomllib
from pathlib import Path
from unittest.mock import patch

assert __debug__
root = Path(__file__).resolve().parents[1]
os.environ["M7_ROOT"] = str(root)
sys.path[:0] = [str(root / p) for p in ("tools", "tests", "developer/m7")]
import assembly
from assembler import registry
import extensions as sdk
from inventory import inventory, lookup

sys.path.insert(0, str(root / "tests/compat"))
from shadow import project

index = inventory()
defaults = index["defaults"]
rt = {
    role: v[3:]
    for role, v in defaults.items()
    if v.startswith("rt.") and role != "ready_queue"
}
options = {}
for role, meta in index["roles"].items():
    if meta["domain"] == "flow":
        names = [key[5:] for key in lookup(index, role)["implementations"]]
        default = defaults[role][5:]
        options[role] = (default, *sorted(set(names) - {default}))
policies = {k: info["choices"] for k, info in index["policies"].items()}
assert (
    rt == registry.runtime_defaults
    and options == registry.flow_options
    and policies == assembly.CHOICES
)
inspect_m7 = sdk.inspect
checked = []


def attempt(*args):
    try:
        return inspect_m7(*args), None
    except ValueError as exc:
        return None, exc


def compare(path, review=None):
    old, error = attempt(path, review)
    with patch.object(registry, "defaults", defaults), patch.object(
        registry, "flow_options", options
    ), patch.object(assembly, "CHOICES", policies):
        new, other = attempt(path, review)
    assert type(error) is type(other) and str(error) == str(other), (path, error, other)
    if error:
        checked.append(["reject", str(error)])
        raise error
    assert old == new
    graph = old[1][2]
    demand = getattr(graph, "demand", {})
    assert demand == getattr(new[1][2], "demand", {})
    doc = tomllib.loads(path.read_text())
    reviewed = {
        prefix + name: info
        for field, prefix in (("critical", "rt."), ("memory", "mem."))
        for name, info in demand.get(field, {}).get("packages", {}).items()
    }
    edges = project(index, doc, demand.get("model"), reviewed)
    assert edges == {k: v for k, v in graph.items() if k.startswith("module.")}, path
    checked.append(["accept", edges])
    return old


suites = {f"m{i}": root / f"tests/m{i}_host.py" for i in range(3, 7)}
suites["m7"] = root / "developer/m7/host.py"
for suite, path in suites.items():
    checked.clear()
    sys.argv = [str(path), "--compile"]
    with patch.object(sdk, "inspect", compare):
        runpy.run_path(str(path), run_name="__main__")
    assert checked and any(row[0] == "reject" for row in checked)
    print("DIFF", suite, json.dumps(checked, sort_keys=True), flush=True)
print("PASS R1 differential")
