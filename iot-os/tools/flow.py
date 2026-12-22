# SPDX-License-Identifier: MPL-2.0
"""Business components run outside locks with value-only interfaces."""
import hashlib
from assembly import need


def attach(spec, graph, flags, sources):
    roles, packages, op, budget = spec
    info = graph.demand
    model = info["model"]
    need(model in ("event", "thread", "datagram"), "unsupported execution model")
    need(
        op == 42 or model == "thread" and "service.call@1" in info["view"],
        "95 requires thread service",
    )
    if model == "thread":
        need(
            "service.call@1" in info["view"] and roles["executor"] == "event",
            "thread requires synchronous service",
        )
    if model == "event":
        need(
            {"sensor.read@1", "timer.periodic@1"} <= set(info["view"]),
            "event requires sensor and timer",
        )
        need(info["workload"]["period_ticks"] > 0, "nonperiodic input")
    workers = (2 if model == "datagram" else 1) if roles["executor"] == "workers" else 0
    tasks = {"event": 2, "thread": info["workload"]["tasks"], "datagram": 1}[
        model
    ] + workers
    need(tasks <= budget, "executor task budget")
    info["workload"]["tasks"] = tasks
    if model != "thread":
        info["executor"] = "flow." + roles["executor"]
    else:
        roles.pop("executor")
        packages.pop("flow-event")
    info["flow"] = dict(
        network="network.datagram@1" in info["view"],
        roles=roles,
        workers=workers,
        operation=op,
        sha256={k: hashlib.sha256(v.encode()).hexdigest() for k, v in packages.items()},
    )
    for k in packages:
        graph["ext-" + k] = [] if k == "flow-api" else ["ext-flow-api"]
    for k, v in roles.items():
        graph["module." + k] = ["ext-flow-" + v]
    sources.update(packages)
    if model == "event":
        flags.append("flow-event")
    flags.append("flow")
    flags.sort()


def emit(info):
    if info["network"]:
        yield "pub(super) const NETWORK:bool=true;"
    for role, alias in [
        ("dispatcher", "Router"),
        ("services", "Bundle"),
        ("executor", "Runner"),
    ]:
        if role in info["roles"]:
            yield f"pub(super) type {alias} = ext_flow_{info['roles'][role]}::Plugin;"
            yield f"const _: () = assert!(core::mem::size_of::<{alias}>() <= 1024);"
    if info["roles"]["services"].startswith("client"):
        # Same typed interface as basic. Extra privileged operations stay closed.
        yield """const _: () = {
            let routes = <Bundle as ext_flow_api::Services>::TABLE;
            assert!(routes.len() == 3);
            let mut seen = 0u8;
            let mut i = 0;
            while i < 3 {
                seen |= match routes[i].id {7 => 1, 42 => 2, 83 => 4, _ => 0};
                i += 1;
            }
            assert!(seen == 7);
        };"""
    yield f"pub(super) const OPERATION:u8={info['operation']};"
    if "executor" in info["roles"]:
        n = 2 if info["roles"]["executor"] == "workers" else 0
        yield f"const _: () = assert!(<Runner as ext_flow_api::Executor>::WORKERS == {n});"
