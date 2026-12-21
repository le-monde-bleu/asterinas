# SPDX-License-Identifier: MPL-2.0
"""Resolve v2 needs before lowering into the existing typed recipe backends."""
from dataclasses import dataclass
import hashlib
import re
import tomllib
from assembly import need, CAT


@dataclass(frozen=True)
class Provider:
    name: str
    provides: str
    requires: tuple = ()
    owns: tuple = ()
    default: bool = False


# Only trusted adapters may introduce physical claims. A client cannot add a
# candidate by writing an interface or a trust label in its manifest.
CATALOG = (
    Provider("ostd-clock", "platform.clock@1"),
    Provider("ostd-frames", "platform.pages@1"),
    Provider(
        "ostd-tasks", "platform.tasks@1", ("platform.pages@1", "platform.clock@1")
    ),
    Provider("slab", "heap.global@1", ("platform.pages@1",)),
    Provider("tick-timer", "timer.periodic@1", ("platform.clock@1",)),
    Provider("simulated-sensor", "sensor.read@1", ("timer.periodic@1",), default=True),
    Provider("offset-sensor", "sensor.read@1", ("timer.periodic@1",)),
    Provider("bounded-output", "output.publish@1"),
    Provider("standard", "service.call@1"),
    Provider("task-record", "task.label@1", ("platform.tasks@1",)),
    Provider("controller", "task.spawn@1", ("platform.tasks@1",)),
    Provider("board-port", "serial.frames@1", (), ("uart0",)),
    Provider("serial-console", "console.write@1", (), ("uart0",)),
    Provider("ne2000", "platform.nic@1", (), ("nic0",)),
    Provider("udp-worker", "network.datagram@1", ("platform.nic@1", "serial.frames@1")),
)
MODELS = {
    "event": ("app", "custom", "event-loop"),
    "thread": ("app", "custom", "thread"),
    "datagram": ("datagram", "fifo", "udp-workers"),
    "monitor": ("monitor", "priority", "event-loop"),
    "actuator": ("actuator", "priority", "event-loop"),
    "gateway": ("gateway", "priority", "frame-workers"),
}
VIEWS = {
    "SERVICE": "service.call@1",
    "PUBLISH": "output.publish@1",
    "CLOCK": "timer.periodic@1",
    "LABEL": "task.label@1",
    "SPAWN": "task.spawn@1",
    "SENSOR": "sensor.read@1",
}


def solve(roots, bindings, catalog=CATALOG):
    chosen, order, owners, reasons, edges = {}, [], {}, {}, {}

    def visit(port, chain):
        trail = " -> ".join([*chain, port])
        need(port not in chain, trail + " initialization cycle")
        if port in chosen:
            return
        options = [p for p in catalog if p.provides == port]
        if port in bindings:
            options = [p for p in options if p.name == bindings[port]]
            reason = "explicit"
        else:
            defaults = [p for p in options if p.default]
            options = defaults or options
            reason = "default" if defaults else "unique"
        need(
            options,
            f"{trail} -> bindings.{port}: no provider for {bindings.get(port,port)}",
        )
        need(
            len(options) == 1,
            f"{trail} -> bindings.{port}: ambiguous {[p.name for p in options]}",
        )
        p = options[0]
        for dep in p.requires:
            visit(dep, [*chain, port, p.name])
        for resource in p.owns:
            need(
                resource not in owners,
                f"{trail} -> {p.name}: {resource} already owned by {owners.get(resource)}",
            )
            owners[resource] = p.name
        chosen[port] = p.name
        edges[port] = list(p.requires)
        reasons[port] = reason
        order.append(port)

    for root in sorted(roots):
        visit(root, ["application.manifest", "app.requires"])
    need(
        not bindings.keys() - chosen.keys(),
        f"application.manifest -> unused bindings {sorted(bindings.keys()-chosen.keys())}",
    )
    return dict(
        selected=chosen,
        order=order,
        owners=owners,
        reasons=reasons,
        edges=edges,
        pruned=sorted(p.name for p in catalog if p.name not in chosen.values()),
    )


def fields(obj, section, required, optional=()):
    need(isinstance(obj, dict), f"{section} expected table")
    missing = set(required) - obj.keys()
    extra = obj.keys() - set(required) - set(optional)
    need(
        not missing and not extra,
        f"{section} missing {sorted(missing)} unknown/conflicting {sorted(extra)}",
    )


def names(values, key):
    need(
        isinstance(values, list)
        and all(isinstance(v, str) for v in values)
        and len(set(values)) == len(values),
        f"{key} requires unique strings",
    )
    return set(values)


def lower(doc, read):
    fields(
        doc,
        "system.toml",
        ["system", "application", "permissions", "components"],
        ["bindings", "parameters", "modules", "resources"],
    )
    fields(doc["application"], "application", ["manifest"])
    need(
        doc["application"]["manifest"] == "app.toml",
        "application.manifest requires app.toml",
    )
    raw = read("app.toml")
    data = tomllib.loads(raw)
    fields(data, "app.toml", ["app"])
    a = data["app"]
    fields(a, "app", ["package", "model", "entry", "requires", "state_bytes"])
    package = a["package"]
    need(
        isinstance(package, str) and re.fullmatch("[a-z][a-z0-9_]{0,39}", package),
        "app.package invalid",
    )
    need(a["entry"] == "Plugin", "app.entry expected Plugin")
    need(
        type(a["state_bytes"]) is int and 0 <= a["state_bytes"] <= 4096,
        "app.state_bytes expected 0..4096",
    )
    model = a["model"]
    need(isinstance(model, str) and model in MODELS, "app.model unsupported")
    kind, policy, executor = MODELS[model]
    need(
        isinstance(doc["components"], dict) and package in doc["components"],
        "app.package -> components missing",
    )
    fields(doc["components"][package], f"components.{package}", ["path"])
    need(
        doc["components"][package]["path"] == "app",
        "app.package -> components path expected app",
    )
    desc = tomllib.loads(read("app/component.toml")).get("component")
    need(
        isinstance(desc, dict)
        and desc.get("kind") == kind
        and desc.get("name") == package,
        f"app.model {model} -> components.{package} expected {kind}",
    )
    system = doc["system"]
    fields(system, "system", ["version", "name", "platform"])
    need(
        isinstance(system["name"], str)
        and re.fullmatch("[a-zA-Z0-9_-]{1,64}", system["name"]),
        "system.name invalid",
    )
    need(
        type(system["version"]) is int and system["version"] == 2,
        "system.version expected 2",
    )
    need(
        isinstance(system["platform"], str) and system["platform"] in CAT["boards"],
        "system.platform unsupported",
    )
    modules = doc.get("modules", {})
    fields(
        modules, "modules", [], ["scheduler", "global_heap", "executor", "ready_queue"]
    )
    for k, v in {
        "scheduler": policy,
        "executor": executor,
        "global_heap": "slab",
    }.items():
        need(modules.get(k, v) == v, f"app.model {model} -> modules.{k} expected {v}")
    resources = doc.get("resources", {})
    fields(resources, "resources", [], ["memory_budget", "tasks", "outputs"])
    args = doc.get("parameters", {})
    fields(
        args, "parameters", [], ["period_ticks", "inputs"] if model == "event" else []
    )
    req = names(a["requires"], "app.requires")
    fields(doc["permissions"], "permissions", ["allow"])
    grants = names(doc["permissions"]["allow"], "permissions.allow")
    public = set(VIEWS.values()) | {
        "network.datagram@1",
        "serial.frames@1",
        "console.write@1",
    }
    need(
        grants <= {v.split("@")[0] for v in public},
        "permissions.allow unknown capability",
    )
    bindings = doc.get("bindings", {})
    need(
        isinstance(bindings, dict)
        and all(isinstance(v, str) for v in bindings.values()),
        "bindings expected provider names",
    )
    # A named ordinary service may fill only the existing service port.
    # connect() validates its kind and derives the Injector from the same bundle.
    catalog = CATALOG
    service = bindings.get("service.call@1", "standard")
    if service != "standard":
        need(
            service.startswith("client.") and service[7:] in doc["components"],
            f"app.requires -> bindings.service.call@1 -> components: unknown {service}",
        )
        catalog += (Provider(service, "service.call@1"),)
    plan = solve(req | {"platform.tasks@1", "heap.global@1"}, bindings, catalog)
    for port in sorted(req):
        chain = f"application.manifest -> app.requires -> {port}"
        need(port in public, chain + " private platform interface")
        need(port.split("@")[0] in grants, chain + " -> permissions.allow denied")
    if kind == "app":
        allowed = set(VIEWS.values()) - (
            {"task.spawn@1"} if model == "event" else set()
        )
        need(
            req <= allowed,
            f"app.model {model} -> app.requires incompatible {sorted(req-allowed)}",
        )
    else:
        required = "network.datagram@1" if kind == "datagram" else "serial.frames@1"
        need(
            req == {required}, f"app.model {model} -> app.requires expected {required}"
        )
    tasks = {"gateway": 4, "datagram": 3, "monitor": 1, "actuator": 1}.get(
        model, 8 if "task.spawn@1" in req else 2
    )
    outputs = 4 if "output.publish@1" in req else 0
    for k, count, maximum in [("tasks", tasks, 8), ("outputs", outputs, 4)]:
        value = resources.get(k, maximum)
        need(
            type(value) is int and count <= value <= maximum,
            f"app.model {model} -> resources.{k} expected {count}..{maximum}",
        )
    cfg = {
        "system": dict(system),
        "scheduler": {"policy": policy},
        "memory": {"heap": "slab"},
        "components": doc["components"],
        "resources": {"memory_budget": resources.get("memory_budget", "8MiB")},
    }
    if "ready_queue" in modules:
        need(
            modules["ready_queue"] in ("packed", "ring"),
            "modules.ready_queue expected packed or ring",
        )
        cfg["scheduler"]["ready_queue"] = modules["ready_queue"]
    need(
        cfg["resources"]["memory_budget"] in ("6MiB", "7MiB", "8MiB"),
        "resources.memory_budget expected 6/7/8MiB",
    )
    if kind == "app":
        sensor = "sensor.read@1" in req
        cfg.update(
            application={"package": package},
            execution={"model": model},
            devices={"sensor": sensor},
        )
        if service != "standard":
            cfg["services"] = {"routine": service[7:]}
        if model == "event":
            period = args.get("period_ticks", 0)
            need(
                type(period) is int
                and 0 <= period <= 1000
                and (not period or "timer.periodic@1" in req)
                and (not sensor or period > 0),
                "app.requires -> sensor.read@1 -> timer.periodic@1 -> parameters.period_ticks",
            )
            cfg["execution"].update(
                inputs=args.get("inputs", [4, 6]), period_ticks=period
            )
    else:
        cfg["system"]["version"] = 1
        cfg["devices"] = {"uart": "uart0"}
        cfg["application"] = {"package": kind, "logic": package}
        if kind == "datagram":
            cfg["application"] = {"package": "udp", "worker": package}
            cfg["devices"]["network"] = "ne2000"
    if model == "event" and "inputs" not in args:
        args = dict(args, inputs=[4, 6])
    plan.update(
        package=package,
        model=model,
        executor=executor,
        policy=policy,
        platform=system["platform"],
        permissions=sorted(grants),
        view=sorted(req),
        state_bytes=a["state_bytes"],
        workload=dict(
            tasks=tasks,
            outputs=outputs,
            period_ticks=args.get("period_ticks", 0),
            inputs=len(args["inputs"]) if isinstance(args.get("inputs"), list) else 0,
        ),
        budget=dict(
            memory=cfg["resources"]["memory_budget"],
            stack_pages_per_task=128,
            task_slots=8,
        ),
        trust="ordinary client; fixed platform adapters",
        app_sha256=hashlib.sha256(raw.encode()).hexdigest(),
    )
    return cfg, plan


class BindingGraph(dict):
    """Keep plan metadata out of provider edges and legacy TOML."""

    demand: dict
