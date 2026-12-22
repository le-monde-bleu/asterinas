# SPDX-License-Identifier: MPL-2.0
"""Resolve the closed P11 catalog. No user text is interpolated into Rust."""
import hashlib
import json
from pathlib import Path
import re
import tomllib

ROOT = Path(__file__).resolve().parents[1]
CAT = tomllib.loads((ROOT / "tools/component.toml").read_text())
FEATURES = tomllib.loads((ROOT / "Cargo.toml").read_text())["features"]
CHOICES = CAT["choices"]


def need(ok, message):
    if not ok:
        raise ValueError(message)


def closure(names):
    result = set()
    todo = list(names)
    while todo:
        name = todo.pop()
        need(name in FEATURES and name != "assembled", f"unknown feature {name}")
        if name not in result:
            result.add(name)
            todo.extend(FEATURES[name])
    return result


def flatten(obj, prefix=""):
    for k, v in obj.items():
        need("." not in k, f"invalid key {k}")
        if isinstance(v, dict):
            need(v, f"empty table {prefix}{k}")
            yield from flatten(v, prefix + k + ".")
        else:
            yield prefix + k, v


def serialize(values):
    tables = {}
    for key, val in sorted(values.items()):
        section, field = key.rsplit(".", 1)
        tables.setdefault(section, []).append(f"{field} = {json.dumps(val)}")
    return "".join(f"[{key}]\n" + "\n".join(rows) + "\n\n" for key, rows in tables.items())


def dependencies(nodes, catalog):
    graph, owners = {}, {}

    def visit(name, path):
        chain = " -> ".join(path + [name])
        need(name not in path, f"cycle {chain}")
        need(name in nodes, f"missing {chain}")
        if name in graph:
            return
        meta = catalog.get(name, {})
        for other in meta.get("conflicts", []):
            need(other not in nodes, f"conflict {chain} / {other}")
        for resource in meta.get("resources", []):
            need(resource not in owners, f"{resource} claimed by {owners.get(resource)} and {name}")
            owners[resource] = name
        edges = sorted(set(meta.get("requires", [])) | set(FEATURES.get(name, [])))
        for dep in edges:
            visit(dep, path + [name])
        graph[name] = edges

    for node in sorted(nodes):
        visit(node, [])
    return graph


def resolve(raw):
    given = dict(flatten(tomllib.loads(raw)))
    app = given.get("application.package")
    need(
        isinstance(app, str) and app in CHOICES["application.package"],
        "application.package required or unknown",
    )
    arch = given.get("system.platform")
    need(
        arch in CAT["platforms"] and arch in CAT["boards"],
        f"system.platform must be one of {CAT['platforms']}",
    )
    name = given.get("system.name")
    need(isinstance(name, str) and re.fullmatch("[a-zA-Z0-9_-]{1,64}", name), "invalid system.name")
    events = app in ("monitor", "actuator")
    mixed = app == "mixed"
    network = mixed or app == "udp"
    gateway = app == "gateway"
    policy = given.get("scheduler.policy", "fifo")
    ranked = policy in ("priority", "multilevel")
    sliced = policy == "round-robin"
    d = {k: next(iter(v)) for k, v in CHOICES.items()}
    d.update(
        {
            "system.name": name,
            "system.platform": arch,
            "system.version": 1,
            "task.max_tasks": 8,
            "task.attributes": ["priority"],
            "scheduler.capacity": 8,
            "scheduler.quantum": 3 if sliced else 0,
            "scheduler.events.spawn": "defer",
            "scheduler.events.yield": "highest-priority" if ranked else "oldest",
            "execution.model": "event" if events else "thread",
            "execution.workers": 3 if gateway else 1,
            "memory.heap": "slab" if mixed else "default",
            "memory.check": mixed,
            "services.timer": True,
            "services.event": events,
            "devices.uart": "none",
            "devices.network": "none",
            "resources.memory_budget": "8MiB",
        }
    )
    if not ranked:
        d.update({"scheduler.events.wake": "defer", "scheduler.events.exit": "oldest"})
    for k, v in given.items():
        need(k in d, f"unknown field {k}")
        need(type(v) is type(d[k]), f"{k} expected {type(d[k]).__name__}")
        d[k] = v
    for key, allowed in {
        "system.version": [1],
        "task.max_tasks": CAT["parameters"]["task.max_tasks"],
        "scheduler.capacity": CAT["parameters"]["scheduler.capacity"],
        "scheduler.quantum": CAT["parameters"]["scheduler.quantum"] if sliced else [0],
        "scheduler.events.spawn": ["defer"],
        "scheduler.events.yield": ["highest-priority" if ranked else "oldest"],
        "execution.model": ["event", "thread"] if events else ["thread"],
        "execution.workers": [1, 3] if gateway else [1, 2] if mixed else [1],
        "services.event": [events],
        "devices.uart": ["none" if app == "base" else "uart0"],
        "devices.network": ["ne2000" if network else "none"],
    }.items():
        need(d[key] in allowed, f"{app} -> {key} expected {allowed}")
    attrs = d["task.attributes"]
    need(
        attrs in (["priority"], ["dispatch-count", "priority"], ["priority", "dispatch-count"]),
        "task.attributes requires priority and optionally dispatch-count",
    )
    d["task.attributes"] = sorted(attrs)
    budget = d["resources.memory_budget"]
    need(
        budget in CAT["parameters"]["resources.memory_budget"],
        "resources.memory_budget expected 6/7/8MiB",
    )
    features = set()
    for k, options in CHOICES.items():
        val = d[k]
        need(val in options, f"{k} expected {list(options)}")
        if k in ("scheduler.events.wake", "scheduler.events.exit") and not ranked:
            need(val == ("defer" if k.endswith("wake") else "oldest"), f"{policy} owns {k}")
            continue
        if options[val]:
            features.add(options[val])
    for flag, enabled in {
        "counted": "dispatch-count" in attrs,
        "quantum3": d["scheduler.quantum"] == 3,
        "single": gateway and d["execution.workers"] == 1,
        "dual": mixed and d["execution.workers"] == 2,
        "thread-events": events and d["execution.model"] == "thread",
        "heap-check": d["memory.check"],
    }.items():
        if enabled:
            features.add(flag)
    final = closure(features)
    need(("gateway" in final) == gateway, "memory.placement requires gateway")
    need(("mixed" in final) == mixed, "network settings require mixed")
    need(
        ("levels" in final) == (policy == "multilevel"),
        "scheduler.partition/wait requires multilevel",
    )
    need(
        ("heap-slab" in final) == (d["memory.heap"] in ("slab", "dense")),
        "memory.heap requires slab",
    )
    need(not mixed or d["memory.check"], "mixed requires memory.check")
    need(
        not d["memory.check"] or d["memory.heap"] != "default", "memory.check requires custom heap"
    )
    nodes = final | {
        "kernel",
        "heap",
        "task",
        "ready-queue",
        "priority-attribute",
        app,
        d["execution.model"],
    }
    if d["services.timer"]:
        nodes.add("timer")
    if events:
        nodes.add("event")
    if app != "base":
        nodes.add("uart")
    if network:
        nodes.add("network")
    if not ranked:
        nodes.add("fifo")
    nodes.add(d["scheduler.ready_queue"])
    if gateway:
        nodes.add(d["memory.placement"])
    if mixed:
        nodes.update((d["network.queue"], d["network.admission"]))
    if "heap-slab" in final:
        for key in ("memory.classes", "memory.order", "memory.reclaim"):
            if not CHOICES[key][d[key]]:
                nodes.add(d[key])
    elif "heap-pages" not in final:
        nodes.add("default")
    need(
        nodes <= CAT["component"].keys(),
        f"missing component metadata {nodes-CAT['component'].keys()}",
    )
    return d, sorted(final), dependencies(nodes, CAT["component"])


def migrate(flags, arch):
    """Translate old test vectors. Round-trip through the public TOML parser."""
    f = closure(filter(None, flags.split(",")))
    d = {"system.name": "regression", "system.platform": arch, "application.package": "base"}
    for key, opts in CHOICES.items():
        for value, feature in opts.items():
            if feature in f:
                d[key] = value
    if d["application.package"] != "base":
        d["devices.uart"] = "uart0"
    if "udp" in f:
        d["devices.network"] = "ne2000"
    if "slice" in f:
        d["scheduler.quantum"] = 3 if "quantum3" in f else 1
    if "counted" in f:
        d["task.attributes"] = ["priority", "dispatch-count"]
    if "single" in f or "dual" in f:
        d["execution.workers"] = 2 if "dual" in f else 1
    if "thread-events" in f:
        d["execution.model"] = "thread"
    d["memory.check"] = "heap-check" in f
    plan = resolve(serialize(d))
    need(set(plan[1]) == f, f"migration mismatch {flags} -> {plan[1]}")
    return plan


def rust(plan):
    d, f, _ = plan
    types = {
        "Extra": "core::sync::atomic::AtomicUsize" if "counted" in f else "()",
        "Store<const N: usize>": "crate::assembly::queues::"
        + ("Ring<N>" if "ring" in f else "Packed<N>"),
        "Fifo": "Schedule<Oldest, Defer, Defer, Defer, Oldest>",
    }
    wake = "Defer" if "passive" in f else "iot_components::Higher"
    exit_pick = "Oldest" if "exit-fifo" in f else "Highest"
    types["Priority"] = f"Schedule<Highest, Defer, {wake}, {wake}, {exit_pick}>"
    if "slice" in f:
        types["Sliced"] = "Schedule<Oldest, Defer, Defer, iot_components::Always, Oldest>"
    if "gateway" in f and "buddy" not in f and "mem-pool" not in f:
        fit = "Fit" if {"best-fit", "worst-fit"}.intersection(f) else "Scan"
        reverse = "true" if {"worst-fit", "reverse"}.intersection(f) else "false"
        types["Placement"] = f"iot_components::{fit}<256, 16, {reverse}>"
    if "monitor" in f or "actuator" in f:
        role, mask = ("Monitor", 8) if "monitor" in f else ("Actuator", 112)
        types["Service"] = (
            f"iot_components::Then<iot_components::Route<{mask}>, "
            f"iot_components::Handler<iot_apps::{role}>>"
        )
    if "heap-slab" in f or "heap-pages" in f:
        limit = 0 if "heap-pages" in f else 256 if "heap-small" in f else 2048
        types["Classes"] = f"iot_components::SlabThrough<{limit}>"
        types["Order"] = "iot_components::" + ("Rotate" if "heap-spread" in f else "RecentFirst")
        types["Retention"] = "iot_components::" + (
            "KeepOne" if "heap-cache" in f else "ReleaseEmpty"
        )
    start = "crate::workloads::launch()"
    if "runtime" in f:
        from providers import bind

        start = bind(d, types, plan[2])
    code = []
    if "flow" in f:
        import flow
        code.extend(flow.emit(plan[2].demand["flow"]))
    if "mem-heap" in f or "mem-pool" in f:
        import memory
        code.extend(memory.emit(plan[2].demand["memory"]))
    if "modular" in f:
        from critical import emit as modules
        code.extend(modules(plan[2].demand["critical"]))
    if "port.Logic" in plan[2]:
        from providers import path

        logic = path(plan[2]["port.Logic"][0], None)
        if "gateway" in f:
            code.append(f"pub(super) type GatewayCodec = {logic};")
        else:
            types["Service"] = (
                f"iot_components::Then<iot_components::Route<{mask}>, "
                f"iot_components::Handler<{logic}>>"
            )
    elif "gateway" in f:
        code.append("pub(super) type GatewayCodec = iot_apps::Gateway;")
    if "port.Datagram" in plan[2]:
        from providers import path

        worker = path(plan[2]["port.Datagram"][0], None)
        start = f"crate::net::datagram::run::<{worker}>()"
    if "port.Placement" in plan[2]:
        from providers import path

        client = path(plan[2]["port.Placement"][0], None)
        types["Placement"] = f"Checked<{client}, {types['Placement']}>"
        code.append('include!(concat!(env!("CARGO_MANIFEST_DIR"), "/src/policies/checked.rs"));')
    code += [
        "pub(super) struct Image;",
        "impl SystemRecipe for Image {",
        '    #[cfg(target_os="none")]',
        "    fn start() { " + start + " }",
    ]
    if hasattr(plan[2], "demand"):
        from demand import VIEWS

        info = plan[2].demand
        code.append("    const PRODUCT: bool = true;")
        for key, port in VIEWS.items():
            if key != "SENSOR":
                code.append(
                    f"    const {key}: bool = {str(port in info['view']).lower()};"
                )
    if "runtime" in f:
        source = getattr(plan[2], "demand", {}).get("selected", {}).get("sensor.read@1")
        types["Source"] = "crate::framework::" + (
            "Offset" if source == "offset-sensor" else "Simulated"
        )
    code.extend(f"    type {key} = {value};" for key, value in types.items())
    if "runtime" in f:
        code.append("    const SENSOR: bool = " + str(d["devices.sensor"]).lower() + ";")
    code.append("}")
    if hasattr(plan[2], "demand"):
        from providers import path

        entry = path(plan[2]["application.manifest"][0], None)
        code.append(
            f"const _: () = assert!(core::mem::size_of::<{entry}>() <= {info['state_bytes']});"
        )
    code.append(f'const _: () = assert!(cfg!(target_arch = "{d["system.platform"]}"));')
    for flag in sorted(FEATURES):
        # Archived pre-M4 plans do not carry critical types. They cannot
        # compile the modular adapter and retain their original assertions.
        if flag in ("flow","flow-event","m7-meter") and flag not in f:
            continue
        if flag.startswith("mem-") and not {"mem-pool","mem-heap"}.intersection(f):
            continue
        if flag in ("modular", "module-probe") and "modular" not in f:
            continue
        neg = "" if flag in f or flag == "assembled" else "!"
        code.append(
            f'const _: () = assert!({neg}cfg!(feature = "{flag}"), "profile mismatch: {flag}");'
        )
    return "\n".join(code) + "\n"


def command(plan):
    d, features, _ = plan
    arch = d["system.platform"]
    target = (
        []
        if arch == "x86_64"
        else ["--scheme", CAT["boards"][arch]["scheme"], "--target-arch", arch]
    )
    return ["cargo", "osdk", "build", *target, "--features", ",".join(["assembled", *features])]


def emit(plan, project):
    d, features, graph = plan
    canonical = serialize(d)
    info = getattr(graph, "demand", None)
    extra = json.dumps(info, sort_keys=True, indent=2) + "\n" if info else ""
    key = hashlib.sha256((canonical + extra).encode()).hexdigest()[:16]
    folder = project / "target/profiles" / key
    folder.mkdir(parents=True, exist_ok=True)
    if info:
        (folder / "bindings.json").write_text(extra)
        (project / "bindings.json").write_text(extra)
    (folder / "system.toml").write_text(canonical)
    (folder / "plan.json").write_text(
        json.dumps(
            dict(features=features, graph=graph, command=command(plan)), indent=2
        )
        + "\n"
    )
    source = rust(plan)
    (folder / "recipe.rs").write_text(source)
    (project / "target/iot-profile.rs").write_text(source)
    return folder
