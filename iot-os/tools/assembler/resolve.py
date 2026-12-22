# SPDX-License-Identifier: MPL-2.0
"""One resolver for legacy applications, explicit v2 and manifest-based builds."""
import hashlib
import json
import re
import tomllib
from assembly import need, resolve, serialize, flatten
from project import manifest
from providers import KINDS, SETTINGS, connect
from .plan import freeze, sha

BASE_KEYS = {
    "system.name",
    "system.platform",
    "memory.heap",
    "scheduler.ready_queue",
    "memory.check",
    "memory.classes",
    "memory.order",
    "memory.reclaim",
    "resources.memory_budget",
}


def backend(values):
    base = {k: v for k, v in values.items() if k in BASE_KEYS}
    base.update({"application.package": "base", "scheduler.policy": "priority"})
    return resolve(serialize(base))


def inspect(path, review=None):
    from extensions import read as original, api, lock, workspace
    from .registry import selection_index
    from shadow import project as predict

    files = {}

    def read(base, rel):
        if rel not in files:
            files[rel] = original(base, rel)
        return files[rel]

    base = path.parent
    raw = read(base, path.name)
    import copy

    original_doc = tomllib.loads(raw)
    doc = copy.deepcopy(original_doc)
    requested = (
        dict(doc.get("modules", {})) if isinstance(doc.get("modules"), dict) else {}
    )
    origin = (
        "explicit-v2"
        if isinstance(doc.get("system"), dict) and doc["system"].get("version") == 2
        else "legacy-v1"
    )
    demand = None
    modules = memory_plan = execution = None
    if isinstance(doc.get("application"), dict) and "manifest" in doc["application"]:
        origin = "manifest-v2"
        from demand import lower
        import critical, memory, flow

        execution = flow.select(doc, lambda file: read(base, file))
        memory_plan = memory.select(doc, base, review)
        modules = critical.select(doc, base, review)

        doc, demand = lower(doc, lambda file: read(base, file))
        demand["system_sha256"] = hashlib.sha256(raw.encode()).hexdigest()
    d = dict(flatten(doc))
    for key in d:
        need(
            not {"trusted", "critical", "approved", "reviewed"}.intersection(
                key.split(".")
            ),
            "critical-path authority cannot be declared by a client",
        )
    need(
        all(re.fullmatch(r"[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)+", key) for key in d),
        "invalid configuration key",
    )
    config = {k: v for k, v in d.items() if k.startswith("components.")}
    for k in config:
        d.pop(k)
    managed = d.get("system.version", 1) == 2
    if managed:
        for key, val in {
            "system.version": 2,
            "scheduler.policy": "custom",
            "memory.heap": "slab",
        }.items():
            need(
                type(d.get(key)) is type(val) and d[key] == val, f"{key} requires {val}"
            )
        need(
            d.get("execution.model") in ("thread", "event"),
            "execution.model requires thread or event",
        )
        need(type(d.get("devices.sensor")) is bool, "devices.sensor requires boolean")
        allowed = (
            SETTINGS
            | BASE_KEYS
            | {
                "system.version",
                "scheduler.policy",
                "execution.model",
                "execution.ranks",
                "execution.entries",
                "execution.inputs",
                "execution.period_ticks",
                "devices.sensor",
            }
        )
        need(not (d.keys() - allowed), f"unapproved settings {d.keys()-allowed}")
        normalized, flags, graph = backend(d)
        for k in BASE_KEYS:
            if k in normalized:
                d.setdefault(k, normalized[k])
        d.setdefault("execution.ranks", [1])
        d.setdefault("execution.entries", ["main"])
        d.setdefault("execution.inputs", [4, 6])
        period = d.setdefault("execution.period_ticks", 0)
        need(type(period) is int and 0 <= period <= 1000, "invalid event period")
        need(
            not period or (d["devices.sensor"] and d["execution.model"] == "event"),
            "period requires event sensor",
        )
        flags = sorted([*flags, "runtime"])
    else:
        logic = d.pop("application.logic", None)
        worker = d.pop("application.worker", None)
        override = d.pop("memory.placement_provider", "builtin")
        d, flags, graph = resolve(serialize(d))
        if logic is not None:
            need(
                d["application.package"] in ("monitor", "actuator", "gateway")
                and logic != "builtin",
                "logic requires an external board application",
            )
            d["application.logic"] = logic
        if worker is not None:
            need(
                d["application.package"] == "udp" and worker != "builtin",
                "worker requires UDP",
            )
            d["application.worker"] = worker
        if override != "builtin":
            need(
                "gateway" in flags and "buddy" not in flags,
                "placement provider requires Gateway frame pool",
            )
            d["memory.placement_provider"] = override
    d.update(config)
    dirs = {}
    for key in config:
        m = re.fullmatch(r"components\.([a-z][a-z0-9_]{0,39})\.path", key)
        need(
            m and m[1] not in ("idle", "main", "builtin", "custom"),
            f"unapproved settings {key}",
        )
        rel = d[key]
        need(
            isinstance(rel, str)
            and re.fullmatch(r"(?:\./)?(?:app|components/[a-z][a-z0-9_-]*)", rel),
            f"{key} expected components/...",
        )
        dirs[m[1]] = rel.removeprefix("./")
    registry = {}
    sources = {}

    def exact(rel, text, order=None):
        actual = tomllib.loads(read(base, rel))
        expected = tomllib.loads(text)
        if order:
            try:
                order(actual).sort(key=lambda item: json.dumps(item, sort_keys=True))
                order(expected).sort(key=lambda item: json.dumps(item, sort_keys=True))
            except (AttributeError, KeyError, TypeError):
                raise ValueError(f"unapproved manifest or lock: {rel}")
        need(actual == expected, f"unapproved manifest or lock: {rel}")

    if dirs:
        exact("Cargo.toml", workspace(dirs), lambda t: t["workspace"]["members"])
        exact("api/Cargo.toml", manifest("iot-api", None))
        need(read(base, "api/src/lib.rs") == api(), "unexpected API snapshot")
    for name, folder in sorted(dirs.items()):
        rel = folder + "/Cargo.toml"
        pkg = tomllib.loads(read(base, rel)).get("package", {})
        package = pkg.get("name") if isinstance(pkg, dict) else None
        need(
            isinstance(package, str)
            and re.fullmatch("ext-[a-z][a-z0-9-]{0,43}", package),
            "unapproved manifest",
        )
        exact(rel, manifest(package, "../api" if folder == "app" else "../../api"))
        role = package[4:]
        need(
            not role.startswith(("rt-", "mem-", "flow-")), "reserved critical namespace"
        )
        need(role not in sources, "duplicate package")
        desc = tomllib.loads(read(base, folder + "/component.toml"))
        component = desc.get("component")
        if isinstance(component, dict):
            need(
                not {"trusted", "critical", "approved", "reviewed"}.intersection(
                    component
                ),
                "critical-path authority cannot be declared by a client",
            )
        kind = component.get("kind") if isinstance(component, dict) else None
        need(
            isinstance(kind, str)
            and kind in KINDS
            and desc
            == {"component": {"name": name, "kind": kind, "implementation": "Plugin"}},
            f"component contract mismatch: {name}",
        )
        registry[name] = (kind, role)
        sources[role] = read(base, folder + "/src/lib.rs")
    if dirs:
        exact("Cargo.lock", lock(sources), lambda t: t["package"])
    for folder in ("", "api", *dirs.values()):
        for file in ("build.rs", ".cargo", "rust-toolchain", "rust-toolchain.toml"):
            need(
                not (base / folder / file).exists(),
                f"forbidden host input {folder}/{file}",
            )
    if demand and "services.routine" in d:
        client = d["services.routine"]
        need(
            client in registry and registry[client][0] == "service",
            f"app.requires -> bindings.service.call@1 -> components.{client} expected service",
        )
    selected = connect(d, registry, graph)
    if demand is not None:
        from demand import BindingGraph

        graph = BindingGraph(graph)
        graph.demand = demand
        graph["application.manifest"] = [
            "ext-" + registry[demand.pop("package")][1],
            *demand["view"],
        ]
        for port, provider in demand["selected"].items():
            graph[port] = [provider, *demand["edges"][port]]
        demand["unused_packages"] = sorted(set(sources) - selected)
        demand["client_sha256"] = {
            k: hashlib.sha256(sources[k].encode()).hexdigest() for k in sorted(selected)
        }
    sources = {k: sources[k] for k in sorted(selected)}
    if modules:
        critical.attach(modules, graph, flags, sources)
    if memory_plan:
        memory.attach(memory_plan, graph, flags, sources)
        for key, name in memory_plan[0]["selected"].items():
            d["memory." + ("heap" if key == "global_heap" else "placement")] = (
                "mem." + name
            )
    if execution:
        flow.attach(execution, graph, flags, sources)
    if demand is not None:
        reviewed = {
            prefix + name: meta
            for field, prefix in (("critical", "rt."), ("memory", "mem."))
            for name, meta in demand.get(field, {}).get("packages", {}).items()
        }
        expected = predict(selection_index, original_doc, demand["model"], reviewed)
        need(
            expected == {k: v for k, v in graph.items() if k.startswith("module.")},
            "index and validated providers disagree",
        )
    plan = freeze(
        (d, flags, graph),
        sources,
        origin,
        requested,
        {k: sha(v) for k, v in files.items()},
    )
    return plan[0], plan, dict(plan.sources)
