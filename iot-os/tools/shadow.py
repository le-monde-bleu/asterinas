# SPDX-License-Identifier: MPL-2.0
"""R1 audit projection. Never authorizes a build or executes client code."""
from assembly import need
import re


def project(index, doc, model, reviewed):
    """Project module edges from input, independent of archived selected/graph fields.

    reviewed contains only external package metadata. Archived decisions are evidence,
    not deployable approvals. A live build must still verify the actual source.
    """
    m = doc.get("modules", {})
    roles = index["roles"]
    defaults = index["defaults"]
    standard = index["implementations"]
    result = {}
    clients = set()

    def choose(role):
        value = m.get(role, defaults.get(role))
        spec = roles[role]
        domain = spec["domain"]
        need(isinstance(value, str), "missing " + role)
        ns, _, name = value.partition(".")
        if ns == "client" and domain == "flow":
            need(re.fullmatch("[a-z][a-z0-9]{0,23}", name), f"invalid {role} name")
            need(name not in clients, "client flow role collision")
            clients.add(name)
            name = "client" + name
            meta = {}
        else:
            need(ns == domain, "modules." + role + " incompatible")
            if value in standard:
                entry = standard[value]
                need(entry["role"] == role, "modules." + role + " wrong contract")
                meta = entry["metadata"]
            else:
                need(domain != "flow" and value in reviewed, "missing " + value)
                meta = reviewed[value]
                need(meta["kind"] == role and meta["context"] == spec["context"],
                     f"wrong contract {value}")
        result["module." + role] = [f"ext-{domain}-{name}"]
        return meta

    if set(m) & {"dispatcher", "services", "operation"} or str(m.get("executor", "")).startswith(("flow.", "client.")):
        choose("dispatcher")
        choose("services")
        choose("executor")
        op = m.get("operation", 42)
        need(type(op) is int and op in (42, 95), "service operation")
        if op == 95:
            need(m.get("services", defaults["services"]) == "flow.scaled", "95 requires scaled services")
            need(model == "thread", "95 requires thread service")
        if model == "thread":
            need(result.pop("module.executor") == ["ext-flow-event"], "thread requires synchronous service")
    for role in ("pool", "global_heap"):
        if str(m.get(role, "")).startswith("mem."):
            need(role != "global_heap" or "heap.global@1" not in doc.get("bindings", {}), "heap binding conflict")
            choose(role)
    if set(m) & {"task_record", "controller", "quantum", "deadlines"} or any(
        str(m.get(k, "")).startswith("rt.") for k in ("scheduler", "ready_queue")
    ):
        scheduler = choose("scheduler")
        choose("task_record")
        choose("controller")
        if scheduler["queue"] == "internal":
            need("ready_queue" not in m, "modules.scheduler owns queue -> modules.ready_queue conflict")
        else:
            need(scheduler["queue"] == "external", "invalid queue ownership")
            choose("ready_queue")
    return result
