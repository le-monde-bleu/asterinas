# SPDX-License-Identifier: MPL-2.0
"""Resolve typed ports to standard or validated client providers."""
from assembly import need

# Associated type, setting, descriptor kind, optional bundle, standard default.
PORTS = {
    "Selector": ("scheduler.selector", "selector", None, "Highest"),
    "Task": ("task.extension", "task", None, "Standard"),
    "Routine": ("services.routine", "service", None, "Standard"),
    "Hooks": ("scheduler.hooks", "hooks", "scheduler.selector", "Standard"),
    "Injector": ("services.injector", "injector", "services.routine", "Standard"),
    "Admission": ("execution.admission", "admission", "execution.events", "Standard"),
    "Map": ("execution.handler", "handler", "execution.events", "Standard"),
    "Pool": ("memory.placement", "placement", "memory.strategy", "Scan<256,16,false>"),
    "Classes": ("memory.classes_provider", "classes", "memory.strategy", None),
    "Order": ("memory.order_provider", "order", "memory.strategy", None),
    "Retention": ("memory.reclaim_provider", "reclaim", "memory.strategy", None),
}
BUNDLES = {"memory.strategy": "memory", "execution.events": "events"}
SETTINGS = (
    {field for field, *_ in PORTS.values()} | BUNDLES.keys() | {"application.package"}
)
KINDS = (
    {kind for _, kind, *_ in PORTS.values()}
    | set(BUNDLES.values())
    | {"app", "datagram", "monitor", "actuator", "gateway"}
)


def connect(d, registry, graph):
    used = set()

    def provider(name, kinds):
        need(isinstance(name, str), "provider must be a name")
        if name == "builtin":
            return "builtin"
        need(name in registry, f"unknown provider {name}")
        kind, package = registry[name]
        need(
            kind in kinds, f"duplicate or incompatible binding {name}: expected {kinds}"
        )
        used.add(package)
        graph["ext-" + package] = ["iot-api"]
        return "ext-" + package

    if d["system.version"] == 1:
        if "application.logic" in d:
            graph["port.Logic"] = [
                provider(d["application.logic"], {d["application.package"]})
            ]
        if "application.worker" in d:
            graph["port.Datagram"] = [provider(d["application.worker"], {"datagram"})]
        if "memory.placement_provider" in d:
            graph["port.Placement"] = [
                provider(d["memory.placement_provider"], {"memory", "placement"}),
                d["memory.placement"],
            ]
        return used

    for key, kind in BUNDLES.items():
        name = d.get(key, "builtin")
        need(
            isinstance(name, str)
            and (name == "builtin" or (name in registry and registry[name][0] == kind)),
            f"duplicate or incompatible binding {key}",
        )
    for port, (field, kind, parent, _) in PORTS.items():
        name = d.get(field, d.get(parent, "builtin"))
        if field == "scheduler.hooks" and name == "custom":
            name = d.get(parent, "builtin")
            need(name != "builtin", "missing custom selector")
        kinds = {kind}
        if parent:
            kinds.add(
                BUNDLES.get(
                    parent,
                    {
                        "scheduler.selector": "selector",
                        "services.routine": "service",
                    }.get(parent),
                )
            )
        graph["port." + port] = [provider(name, kinds)]
    ranks = d["execution.ranks"]
    entries = d["execution.entries"]
    inputs = d["execution.inputs"]
    need(
        isinstance(ranks, list)
        and 1 <= len(ranks) <= 7
        and all(type(v) is int and 0 <= v <= 255 for v in ranks),
        "expected 1..7 u8 ranks",
    )
    need(isinstance(entries, list) and len(entries) == len(ranks), "one entry per rank")
    need(
        isinstance(inputs, list)
        and len(inputs) <= 64
        and all(type(v) is int and 0 <= v < 2**32 for v in inputs),
        "expected up to 64 u32 inputs",
    )
    for i, name in enumerate(entries):
        if name == "main":
            name = d.get("application.package", "builtin")
        graph[f"job.{i}"] = ["idle" if name == "idle" else provider(name, {"app"})]
    need("application.package" not in d or "main" in entries, "unused main binding")
    return used


def path(dep, default):
    if dep == "builtin":
        return default
    return dep.replace("-", "_") + "::Plugin"


def bind(d, types, graph):

    types["Extra"] = "crate::runtime::Field"
    for port, (*_, standard) in PORTS.items():
        if "port." + port not in graph:
            # Full memory modules own these decisions, so no legacy port is emitted.
            if port in ("Classes","Order","Retention") and "module.global_heap" in graph:
                continue
            if port == "Pool" and "module.pool" in graph:
                continue
            raise ValueError(f"missing port {port}")
        default = "iot_components::" + standard if standard else types[port]
        types[port] = path(graph["port." + port][0], default)
    jobs = []
    for i, rank in enumerate(d["execution.ranks"]):
        dep = graph[f"job.{i}"][0]
        app = path(dep, "iot_apps::Echo")
        if dep == "idle":
            job = "Idle"
        elif d["execution.model"] == "thread":
            job = f"Thread(<{app} as iot_api::ThreadApplication>::run)"
        else:
            job = f'Events(crate::runtime::events::<{app},{d["execution.period_ticks"]}>,&{d["execution.inputs"]})'
        jobs.append(f"({rank},crate::runtime::Job::{job})")
    return "crate::runtime::run(&[" + ",".join(jobs) + "])"
