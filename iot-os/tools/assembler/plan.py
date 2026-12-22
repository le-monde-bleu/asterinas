# SPDX-License-Identifier: MPL-2.0
"""A plan is an immutable in-process value. JSON is an output, never approval."""
import hashlib
import json
import re
from dataclasses import dataclass

from assembly import need, command, rust, ROOT
from demand import BindingGraph
from .registry import defaults, roles


def sha(text):
    return hashlib.sha256(text.encode("utf8")).hexdigest()


def build_context():
    # Bind the template lock and pinned toolchain, not their host-specific paths.
    return {
        k: sha((ROOT / k).read_text(encoding="utf8"))
        for k in (
            "Cargo.toml",
            "Cargo.lock",
            "budget.ld",
            "OSDK.toml",
            "../rust-toolchain.toml",
        )
    }


def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), allow_nan=False)


def legacy_view(doc):
    return {k: doc[k] for k in ("features", "graph", "command")}


def validate_record(doc, plan):
    if "schema" not in doc:
        return doc == legacy_view(plan.document)
    return doc == plan.document


def describe(graph, info, requested):
    result = {}
    for node, deps in graph.items():
        if not node.startswith("module."):
            continue
        role = node[7:]
        spec = roles[role]
        domain = spec["domain"]
        prefix = "ext-" + domain + "-"
        need(len(deps) == 1 and deps[0].startswith(prefix), "role mismatch " + role)
        name = deps[0][len(prefix) :]
        expected = requested.get(role, defaults.get(role))
        implementation = domain + "." + name
        if domain == "flow" and str(expected).startswith("client."):
            need(name == "client" + expected[7:], "client mismatch")
            implementation = expected
        need(expected == implementation, "selected implementation mismatch " + node)
        item = dict(
            implementation=implementation,
            contract=spec["trait"],
            version=1,
            context=spec["context"],
            package=deps[0],
            reason="explicit" if role in requested else "default",
            origin=(
                "modules." + role
                if role in requested
                else "profiles/default.toml#" + role
            ),
        )
        if domain != "flow":
            section = "critical" if domain == "rt" else "memory"
            pkg = info[section]["packages"][name]
            need(
                pkg["kind"] == role and pkg["context"] == spec["context"],
                "review role drift",
            )
            item["review"] = dict(
                target=info[section]["target"],
                digest=pkg["sha256"],
                api=info[section]["packages"]["api"]["sha256"],
            )
        result[role] = item
    return result


@dataclass(frozen=True)
class Plan:
    payload: str
    recipe: str
    sources: tuple

    @property
    def document(self):
        return json.loads(self.payload)

    def __len__(self):
        return 3

    def __getitem__(self, key):
        # Legacy reports can unpack the plan. Each view is detached.
        d = self.document
        graph = d["graph"]
        if d["bindings"] is not None:
            graph = BindingGraph(graph)
            graph.demand = d["bindings"]
        return (d["configuration"], d["features"], graph)[key]

    def with_probes(self, *extra):
        data = self.document
        need(data["build_context"] == build_context(), "framework input drift")
        features = set(data["features"])
        allowed = {
            "module-probe": "modular",
            "m7-meter": "modular",
            "mem-probe": "mem-heap",
            "mem-abort": "mem-heap",
        }
        need(
            all(flag in allowed and allowed[flag] in features for flag in extra),
            "invalid probe",
        )
        features.update(extra)
        need(
            "m7-meter" not in features or {"flow", "mem-heap"} <= features,
            "meter dependencies",
        )
        need(not {"mem-probe", "mem-abort"} <= features, "conflicting probes")
        return freeze(
            (self[0], sorted(features), self[2]),
            dict(self.sources),
            data["origin"],
            data["requested"],
            data["inputs"],
            sorted(set(data["probes"]) | set(extra)),
        )


def freeze(parts, sources, origin, requested=None, inputs=None, probes=()):
    config, features, graph = parts
    requested = requested or {}
    info = getattr(graph, "demand", None)
    need(
        set("ext-" + k for k in sources) == {k for k in graph if k.startswith("ext-")},
        "provider graph and sources disagree",
    )
    need(len(set(features)) == len(features), "duplicate feature")
    modules = describe(graph, info, requested)
    recipe = rust(parts)
    types = dict(
        re.findall(
            r"^\s*(?:pub\(super\) )?type (\w+(?:<[^>]+>)?) = (.+);$", recipe, re.M
        )
    )
    alternatives = {}
    if info:
        from demand import CATALOG

        for key, selected in info["selected"].items():
            alternatives[key] = [
                dict(name=p.name, excluded_by=info["reasons"][key])
                for p in CATALOG
                if p.provides == key and p.name != selected
            ]
    doc = dict(
        schema=1,
        build_context=build_context(),
        alternatives=alternatives,
        origin=origin,
        platform=config["system.platform"],
        configuration=config,
        features=features,
        graph=graph,
        command=command(parts),
        bindings=info,
        modules=modules,
        requested=requested,
        probes=list(probes),
        budget=(info or {}).get(
            "budget",
            {"memory": config["resources.memory_budget"], "stack_pages_per_task": 128},
        ),
        permissions=(info or {}).get("permissions", []),
        inputs=inputs or {},
        clients={k: sha(v) for k, v in sources.items()},
        recipe_sha256=sha(recipe),
        types=types,
    )
    doc["id"] = sha(canonical(doc))
    return Plan(
        json.dumps(doc, sort_keys=True, indent=2) + "\n",
        recipe,
        tuple(sorted(sources.items())),
    )
