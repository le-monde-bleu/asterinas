# SPDX-License-Identifier: MPL-2.0
"""Resolve each activated module role once, before lowering legacy bindings."""
import json
import re
from pathlib import Path

import critical
import memory
from assembly import ROOT, need
from library import standard
from . import registry


class Selection:
    def __init__(self, doc, base, review):
        self.doc = doc
        self.base = base.resolve()
        self.path = Path(review).absolute() if review is not None else None
        self.approved = None
        self.edges = {}

    def deployment(self, domain):
        mem = domain == "mem"
        path = self.path
        need(
            path is not None,
            (
                "memory requires deployment --review"
                if mem
                else "modules -> missing deployment --review"
            ),
        )
        if self.approved is None:
            need(
                path.resolve() == path
                and path.is_file()
                and not path.is_relative_to(self.base)
                and not self.base.is_relative_to(path.parent),
                (
                    "external memory review required"
                    if mem
                    else "review must be outside application"
                ),
            )
            self.approved = json.loads(path.read_text())
        arch = self.doc.get("system", {}).get("platform")
        need(
            self.approved.get("version") == 1 and arch in self.approved["targets"],
            "memory target" if mem else "review target or version mismatch",
        )
        return path, self.approved, arch

    def pick(self, role):
        domain = registry.roles[role]["domain"]
        value = self.doc["modules"].pop(role, registry.defaults.get(role))
        edge = "module." + role
        need(edge not in self.edges, "duplicate role " + role)
        client = (
            domain == "flow" and isinstance(value, str) and value.startswith("client.")
        )
        if client:
            name = value[7:]
            need(re.fullmatch("[a-z][a-z0-9]{0,23}", name), f"invalid {role} name")
            name = "client" + name
        else:
            error = "modules." + role + " incompatible"
            if domain == "rt":
                error = (
                    "modules.ready_queue wrong contract"
                    if role == "ready_queue"
                    else f"modules.{role} conflicts with full module"
                )
            need(isinstance(value, str) and value.startswith(domain + "."), error)
            name = value.split(".", 1)[1]
            if domain == "flow":
                need(
                    name in registry.flow_options[role]
                    and registry.implementations.get(value) == role,
                    error,
                )
        self.edges[edge] = [f"ext-{domain}-{name}"]
        return name, client

    def verify(self, graph, model):
        expected = self.edges.copy()
        if model == "thread" and "module.executor" in expected:
            need(
                expected.pop("module.executor") == ["ext-flow-event"],
                "thread requires synchronous service",
            )
        need(
            expected == {k: v for k, v in graph.items() if k.startswith("module.")},
            "index and validated providers disagree",
        )

    def flow(self, read):
        doc = self.doc
        m = doc.get("modules", {})
        if not isinstance(m, dict) or not (
            set(m) & {"dispatcher", "services", "operation"}
            or str(m.get("executor", "")).startswith(("flow.", "client."))
        ):
            return None
        roles = {}
        sources = {"flow-api": (ROOT / "contracts/flow/src/lib.rs").read_text()}
        for role in registry.flow_options:
            key, client = self.pick(role)
            if client:
                name = key[6:]
                source = "#![no_std]\n#![forbid(unsafe_code)]\n" + read(
                    "flow/" + name + ".rs"
                )
                need(key not in roles.values(), "client flow role collision")
            else:
                source = (standard(ROOT, "flow", key) / "src/lib.rs").read_text()
            roles[role] = key
            sources["flow-" + key] = source
        op = m.pop("operation", 42)
        need(type(op) is int and op in (42, 95), "service operation")
        need(op != 95 or roles["services"] == "scaled", "95 requires scaled services")
        return roles, sources, op, doc.get("resources", {}).get("tasks", 8)

    def memory(self):
        doc = self.doc
        modules = doc.get("modules", {})
        if not isinstance(modules, dict):
            return None
        selected = {}
        for k in ("pool", "global_heap"):
            if k in modules and str(modules[k]).startswith("mem."):
                selected[k] = self.pick(k)[0]
        if not selected:
            return None
        need(
            "global_heap" not in selected
            or "heap.global@1" not in doc.get("bindings", {}),
            "heap binding conflict",
        )
        path, approved, arch = self.deployment("mem")
        packages, sources = {}, {}
        for kind, name in [("api", "api"), *selected.items()]:
            need(
                re.fullmatch("[a-z][a-z0-9_]{0,23}", name), "invalid memory identifier"
            )
            info, src = memory.package(path.parent, name)
            need(info.get("kind", "api") == kind, "memory role")
            need(
                approved.get("memory", {}).get(name) == info, "memory approval mismatch"
            )
            packages[name] = info
            sources["mem-" + name] = src
        return dict(selected=selected, packages=packages, target=arch), sources

    def runtime(self):
        doc = self.doc
        m = doc.get("modules")
        if (
            not isinstance(m, dict)
            or not any(
                k in m for k in ("controller", "task_record", "quantum", "deadlines")
            )
            and not any(
                str(m.get(k)).startswith("rt.") for k in ("scheduler", "ready_queue")
            )
        ):
            return None
        review, approved, arch = self.deployment("rt")
        need(
            "scheduler" not in doc and "task" not in doc and "execution" not in doc,
            "modules conflict with legacy fields",
        )
        sources = {}
        evidence = {}

        def load(name):
            need(
                re.fullmatch("[a-z][a-z0-9_]{0,23}", name) is not None,
                "invalid module identifier",
            )
            info, source = critical.package(review.parent, name)
            need(
                approved["packages"].get(name) == info,
                f"review digest or contract mismatch {name}",
            )
            evidence[name] = info
            sources["rt-" + name] = source
            return info

        load("api")
        selected = {}
        for kind in registry.runtime_defaults:
            name, _ = self.pick(kind)
            need(
                load(name).get("kind") == kind,
                f"modules.{kind} -> {name} wrong contract",
            )
            selected[kind] = name
        scheduler = evidence[selected["scheduler"]]
        if scheduler["queue"] == "internal":
            need(
                "ready_queue" not in m,
                "modules.scheduler owns queue -> modules.ready_queue conflict",
            )
        else:
            need(scheduler["queue"] == "external", "invalid queue ownership")
            queue, _ = self.pick("ready_queue")
            need(
                load(queue).get("kind") == "ready_queue",
                "modules.ready_queue wrong contract",
            )
            selected["ready_queue"] = queue
        q = m.pop("quantum", 0)
        deadlines = m.pop("deadlines", [])
        need(type(q) is int and q in (0, 1, 3), "modules.quantum expected 0,1,3")
        need(
            isinstance(deadlines, list)
            and len(deadlines) <= 8
            and all(
                isinstance(x, list)
                and len(x) == 2
                and all(type(y) is int for y in x)
                and 0 <= x[0] <= 255
                and 0 < x[1] <= 2147483647
                for x in deadlines
            )
            and len({x[0] for x in deadlines}) == len(deadlines),
            "modules.deadlines expected unique [rank, ticks]",
        )
        return (
            dict(
                selected=selected,
                packages=evidence,
                quantum=q,
                deadlines=sorted(deadlines),
                target=arch,
            ),
            sources,
        )
