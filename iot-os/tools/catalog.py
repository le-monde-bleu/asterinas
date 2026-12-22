# SPDX-License-Identifier: MPL-2.0
"""M1 public inventory. Never use this presentation layer to grant authority."""
import re
from library import api_source
from assembly import CAT, ROOT, CHOICES, need
from providers import PORTS

# category, call site, state / ownership and lifetime, bound, failure
# Exact inputs, outputs and associated types come from the compiled API source.
CONTRACTS = {
    "Device": (
        "devices",
        "event",
        "exclusive handler borrow per message",
        "one Message",
        "u16 status",
    ),
    "FreeRegions": (
        "memory",
        "task",
        "shared snapshot until proposal",
        "256 bytes / 16-byte units",
        "false",
    ),
    "Rank": (
        "scheduler",
        "selection",
        "shared value for comparison",
        "u8",
        "infallible",
    ),
    "Select": (
        "scheduler",
        "task snapshot or reviewed locked builtin",
        "borrowed candidate slice until return",
        "8 slots",
        "None or invalid index -> core fallback",
    ),
    "Request": (
        "scheduler",
        "reviewed runqueue lock",
        "borrow two ranks for one event",
        "one comparison",
        "false defers",
    ),
    "Placement": (
        "memory",
        "task",
        "borrow free view for one proposal, core commits",
        "16 positions in managed pool",
        "None or rejected offset",
    ),
    "Stage": (
        "services",
        "task",
        "consume input, exclusive stage borrow per call",
        "one typed payload",
        "stage-specific Output",
    ),
    "SlabLimit": (
        "memory",
        "const",
        "image constant",
        "0, 256 or 2048 depending on profile",
        "compile-time mismatch",
    ),
    "PartialOrder": (
        "memory",
        "const",
        "image constant",
        "one bool",
        "compile-time mismatch",
    ),
    "Reclaim": (
        "memory",
        "const",
        "image constant",
        "one spare per class at most",
        "compile-time mismatch",
    ),
    "EventContext": (
        "execution",
        "managed event or thread",
        "borrow core context for callback, no device handle",
        "4 published values per job",
        "Denied",
    ),
    "ThreadContext": (
        "execution",
        "managed thread",
        "borrow core context, core owns spawned task",
        "8 task slots including root",
        "Denied",
    ),
    "EventApplication": (
        "execution",
        "event",
        "one Default instance per job, exclusive callback borrow",
        "64 configured inputs",
        "no return channel, panic stops image",
    ),
    "ThreadApplication": (
        "execution",
        "thread",
        "borrow context until return",
        "7 initial managed jobs",
        "no return channel, panic stops image",
    ),
    "TaskAttribute": (
        "task",
        "task",
        "Copy value held from init to finish",
        "64 bytes",
        "compile-time rejection",
    ),
    "TaskInitializer": (
        "task",
        "creation",
        "rank by value, returns task-owned value",
        "once per creation",
        "Denied",
    ),
    "TaskFinalizer": (
        "task",
        "finalization",
        "consume copy on guard drop",
        "once per successful guard",
        "no return channel",
    ),
    "SchedulerEventHandler": (
        "scheduler",
        "const",
        "image constants, tick state held by core",
        "0, 1 or 3 ticks",
        "compile-time mismatch",
    ),
    "ServiceRoutine": (
        "services",
        "task",
        "one copied request and reply",
        "u32",
        "Denied",
    ),
    "ServiceInjector": (
        "services",
        "task",
        "enter/leave around synchronous call",
        "one u16 route id",
        "no return channel",
    ),
    "EventHandler": (
        "execution",
        "event",
        "one value per invocation",
        "u32",
        "no return channel",
    ),
    "AdmissionPolicy": (
        "messaging",
        "publish",
        "read counts, core owns storage",
        "4 output slots",
        "false or core rejects",
    ),
    "DatagramWorker": (
        "network",
        "UDP worker",
        "copy request and response, core owns socket",
        "12 input bytes",
        "status 2 and lane 255 reserved",
    ),
}
# Each external binding resolves to one or more required contracts.
TYPES = dict(
    Selector="Select",
    Task="TaskInitializer TaskFinalizer",
    Routine="ServiceRoutine",
    Hooks="SchedulerEventHandler",
    Injector="ServiceInjector",
    Admission="AdmissionPolicy",
    Map="EventHandler",
    Pool="Placement",
    Classes="SlabLimit",
    Order="PartialOrder",
    Retention="Reclaim",
)
EXTRA = {
    "application.worker": "DatagramWorker",
    "memory.placement_provider": "Placement",
    "execution.entries": "EventApplication ThreadApplication",
}
# Sample paths are relative to iot-os. P13 choices and feature names are different namespaces.
OPTIONS = {
    "application.package": ("execution", "runtime/adapters/workloads/mod.rs", "one board role"),
    "scheduler.policy": ("scheduler", "runtime/adapters/scheduler.rs", "one policy"),
    "scheduler.ready_queue": ("scheduler", "runtime/core/policies/ready.rs", "one store"),
    "scheduler.events.wake": (
        "scheduler",
        "runtime/adapters/scheduler.rs",
        "override requires priority",
    ),
    "scheduler.events.exit": (
        "scheduler",
        "runtime/adapters/scheduler.rs",
        "oldest excludes levels",
    ),
    "scheduler.partition": (
        "scheduler",
        "runtime/core/policies/levels.rs",
        "override requires multilevel",
    ),
    "scheduler.wait": (
        "scheduler",
        "runtime/core/policies/levels.rs",
        "override requires multilevel",
    ),
    "memory.heap": ("memory", "runtime/platform/ostd/heap.rs", "one global heap"),
    "memory.placement": (
        "memory",
        "components/memory/policies/scan.rs",
        "override requires gateway",
    ),
    "memory.reclaim": ("memory", "runtime/platform/ostd/heap.rs", "override requires slab"),
    "memory.order": ("memory", "runtime/platform/ostd/heap.rs", "override requires slab"),
    "memory.classes": ("memory", "runtime/platform/ostd/heap.rs", "override requires slab"),
    "network.queue": (
        "network",
        "runtime/adapters/net/mixed.rs",
        "override requires mixed",
    ),
    "network.admission": (
        "network",
        "runtime/adapters/net/admission.rs",
        "override requires mixed",
    ),
}
# Source and sample are distinct: a public binding need not have its own
# performance test. Only link executed cases as evidence.
SAMPLES = {
    "scheduler.selector": ("developer/p13/selector.rs", "selector"),
    "task.extension": ("developer/p13/task.rs", "extensions"),
    "services.routine": ("developer/p13/filter.rs", "extensions"),
    "scheduler.hooks": ("developer/p13/hooks.rs", "quantum"),
    "services.injector": ("sdk/templates/service.rs", "starter"),
    "execution.admission": ("sdk/templates/events.rs", "starter"),
    "execution.handler": ("developer/p13/handler.rs", "mapper"),
    "memory.placement": ("developer/p13/placement.rs", "extensions"),
    "memory.classes_provider": ("sdk/templates/memory.rs", "starter"),
    "memory.order_provider": ("sdk/templates/memory.rs", "starter"),
    "memory.reclaim_provider": ("sdk/templates/memory.rs", "starter"),
    "application.worker": (
        "applications/industrial-gateway/app/src/lib.rs",
        "industry",
    ),
    "memory.placement_provider": ("developer/p13/placement.rs", "custom"),
    "execution.entries": ("sdk/templates/app.rs", "starter"),
}
SOURCE = {
    ("scheduler.policy", "round-robin"): "runtime/core/policies/quantum.rs",
    ("scheduler.policy", "multilevel"): "runtime/core/policies/levels.rs",
    ("memory.heap", "default"): "../osdk/deps/heap-allocator/src/lib.rs",
    ("memory.placement", "buddy"): "runtime/core/buddy.rs",
    ("application.package", "gateway"): "runtime/adapters/frames.rs",
    ("application.package", "monitor"): "runtime/adapters/events.rs",
    ("application.package", "actuator"): "runtime/adapters/events.rs",
    ("application.package", "udp"): "runtime/adapters/net/mod.rs",
    ("application.package", "mixed"): "runtime/adapters/net/mixed.rs",
}
# Extra implementation records not expressible as a P11 choice.
FIXED = [
    (
        "scheduler",
        "Highest",
        "builtin",
        "Select",
        "components/scheduling/policies/selector.rs",
        "standard",
    ),
    (
        "scheduler",
        "near-two",
        "external",
        "Select",
        "developer/p13/selector.rs",
        "selector",
    ),
    (
        "execution",
        "identity",
        "builtin",
        "EventHandler",
        "components/execution/policies/events.rs",
        "standard",
    ),
    (
        "execution",
        "add-four",
        "external",
        "EventHandler",
        "developer/p13/handler.rs",
        "mapper",
    ),
    (
        "devices",
        "sample",
        "builtin",
        "EventContext",
        "runtime/core/framework/mod.rs",
        "temperature",
    ),
    ("devices", "UART", "implemented", "uart0", "runtime/platform/ostd/serial.rs", None),
    ("task", "record", "implemented", "TaskAttribute", "runtime/image/recipe.rs", None),
    ("services", "dispatcher", "implemented", "Route", "runtime/core/dispatch.rs", None),
    (
        "timer",
        "arm_probe",
        "implemented",
        "single CPU",
        "runtime/platform/ostd/mod.rs",
        "standard",
    ),
    (
        "messaging",
        "bounded publish",
        "implemented",
        "AdmissionPolicy",
        "runtime/adapters/runtime.rs",
        "standard",
    ),
    ("network", "NE2000", "implemented", "network", "runtime/adapters/net/mod.rs", None),
    (
        "scheduler",
        "full scheduler",
        "review-only",
        "Scheduler",
        "experiments/m0/sched.rs",
        "sched",
    ),
    (
        "memory",
        "full heap",
        "review-only",
        "GlobalHeapAllocator",
        "experiments/m0/bank.rs",
        "bank",
    ),
    ("timer", "external timer driver", "missing", "IRQ", None, None),
    ("messaging", "external channel backend", "missing", "channel", None, None),
    ("devices", "external physical sensor", "missing", "device", None, None),
]
CATEGORIES = sorted({x[0] for x in FIXED} | {x[0] for x in CONTRACTS.values()})


def signatures():
    src = api_source()
    traits = {
        name: " ".join(re.sub(r"///[^\n]*", "", body).split())
        for body, name in re.findall(r"(pub trait (\w+)[^{]*\{[^{}]*\})", src)
    }
    need(
        set(traits) == set(CONTRACTS) and len(traits) == src.count("pub trait "),
        "API inventory drift",
    )
    return traits


def catalog(category="all"):
    need(category == "all" or category in CATEGORIES, "unknown category: " + category)
    need(
        set(OPTIONS) == set(CHOICES) and set(TYPES) == set(PORTS),
        "binding inventory drift",
    )
    result = {c: dict(interfaces={}, implementations=[]) for c in CATEGORIES}
    sig = signatures()
    origin = {}
    for folder in ("app", "policy"):
        for path in sorted((ROOT / "contracts" / folder).glob("*.rs")):
            for name in re.findall(r"^pub trait (\w+)", path.read_text(), re.M):
                need(name not in origin, "duplicate contract")
                origin[name] = path.relative_to(ROOT).as_posix()
    need(origin.keys() == sig.keys(), "contract source drift")
    for name, (c, context, state, bound, error) in CONTRACTS.items():
        result[c]["interfaces"][name] = dict(
            signature=sig[name],
            context=context,
            state=state,
            bound=bound,
            failure=error,
            review=name in ("Request", "EventContext", "ThreadContext", "FreeRegions"),
            source=origin[name],
            locked_review=name in ("Request", "Rank", "Select"),
        )

    def add(
        c,
        name,
        status,
        requires,
        source,
        *,
        conflicts=(),
        case=None,
        key=None,
        example=None,
        settings=None,
    ):
        evidence = {}
        platforms = CAT["platforms"] if status != "missing" else []
        if status == "review-only":
            platforms = ["x86_64"]
            conflicts = ["ordinary client"]
        for a in platforms:
            if case:
                stage = "m0" if status == "review-only" else "m2" if key == "application.logic" else "m1"
                path = f"results/{stage}/{a}/{case}"
                evidence[a] = dict(
                    config=(
                        f"experiments/m0/{case}_main.rs"
                        if status == "review-only"
                        else path + "/system.toml"
                    ),
                    uart=path
                    + "/"
                    + ("first.uart" if status == "review-only" else "run.uart"),
                )
        result[c]["implementations"].append(
            dict(
                name=name,
                status=status,
                requires=requires,
                source=source,
                binding=key,
                authority=(
                    "none"
                    if status == "missing"
                    else (
                        "reviewed"
                        if status == "review-only"
                        else "ordinary" if status == "external" else "framework"
                    )
                ),
                example=example or (source if case else None),
                settings=settings or {},
                conflicts=list(conflicts),
                platforms=platforms,
                evidence=evidence,
            )
        )

    for c, name, status, req, path, case in FIXED:
        add(c, name, status, [req], path, case=case)
    for field, options in CHOICES.items():
        c, path, conflict = OPTIONS[field]
        for value, flag in options.items():
            spec = CAT["component"].get(flag or value, {})
            role = "base"
            patch = {field: value}
            if field == "application.package":
                role = value
            elif field == "memory.placement":
                role = "gateway"
            elif field.startswith("network."):
                role = "mixed"
            elif field in ("scheduler.partition", "scheduler.wait"):
                patch["scheduler.policy"] = "multilevel"
            elif field.startswith("scheduler.events."):
                patch["scheduler.policy"] = "priority"
            elif field in ("memory.order", "memory.classes", "memory.reclaim"):
                patch["memory.heap"] = "slab"
            add(
                c,
                value,
                "builtin",
                spec.get("requires", []),
                SOURCE.get((field, value), path),
                key=field,
                conflicts=[conflict, *spec.get("conflicts", [])],
                example=f"examples/{role}.toml",
                settings=patch,
            )
    ports = {spec[0]: TYPES[name] for name, spec in PORTS.items()} | EXTRA
    need(ports.keys() == SAMPLES.keys(), "sample drift")
    for field, roles in ports.items():
        names = roles.split()
        add(
            CONTRACTS[names[0]][0],
            field,
            "external",
            names,
            SAMPLES[field][0],
            case=SAMPLES[field][1],
            key=field,
            conflicts=["requires matching descriptor and recipe version"],
        )
    # These are framework-only operations, not public traits or provider slots.
    for group, name, signature, state, context, bound, failure, source in [
        (
            "timer",
            "arm_probe",
            "() -> usize",
            "caller owns alarm until tick, guard dropped on return",
            "single CPU boot task",
            "one local callback and one alarm",
            "no retry, registration once",
            "runtime/platform/ostd/mod.rs",
        ),
        (
            "devices",
            "Sensor",
            "observe(u32), sample() -> Result<u32,Denied>",
            "one optional sample per job, grant fixed at construction",
            "managed callback",
            "one u32",
            "Denied if disabled",
            "runtime/core/framework/mod.rs",
        ),
        (
            "scheduler",
            "full scheduler",
            "enqueue / update / pick / dequeue",
            "adapter owns handles, module owns order",
            "IRQ-disabled critical section",
            "8 handles",
            "closed probe only, overflow panics",
            "experiments/m0/sched_main.rs",
        ),
        (
            "memory",
            "full heap",
            "Layout -> HeapSlot / AllocError, HeapSlot -> Result",
            "adapter owns slot types, module holds pages",
            "pre-main and IRQ-disabled allocator",
            "128 small pages",
            "AllocError, OOM may abort",
            "experiments/m0/bank_main.rs",
        ),
    ]:
        result[group].setdefault("internal", {})[name] = dict(
            signature=signature,
            state=state,
            context=context,
            bound=bound,
            failure=failure,
            source=source,
            review=True,
        )
    for role in ("monitor", "actuator", "gateway"):
        add(
            "execution",
            role + " logic",
            "external",
            ["Stage"] if role == "gateway" else ["Device"],
            f"applications/{role}/app/src/lib.rs",
            key="application.logic",
            case=role,
            example=f"applications/{role}/system.toml",
            conflicts=["requires matching v1 board role"],
        )
    return dict(
        counts=dict(
            public_traits=len(sig),
            choice_fields=len(CHOICES),
            choice_values=sum(map(len, CHOICES.values())),
            external_bindings=len(ports) + 1,
        ),
        categories=result if category == "all" else {category: result[category]},
    )
