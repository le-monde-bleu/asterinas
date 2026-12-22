# SPDX-License-Identifier: MPL-2.0
"""A deployment review is supplied out of band, never by the application."""
import hashlib
import json
import re
import tomllib
from pathlib import Path
from assembly import ROOT, need
import library
from project import manifest

API = "rt-api"
from assembler.registry import runtime_defaults as DEFAULT, defaults


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


def package(directory, name, library_root=ROOT):
    folder, local = library.locate(directory, "rt", name, library_root)
    files = {"src/lib.rs", "Cargo.toml"}
    if name != "api":
        files.add("component.toml")
    need(folder.resolve() == folder and folder.is_dir(), f"review missing {name}")
    need(
        all(not f.is_symlink() and f.resolve() == f for f in folder.rglob("*")),
        f"{name} linked package",
    )
    need(
        {f.relative_to(folder).as_posix() for f in folder.rglob("*") if f.is_file()}
        == files,
        f"{name} unexpected build input",
    )
    contents = {f: (folder / f).read_text(encoding="utf8") for f in sorted(files)}
    expected = manifest("ext-rt-" + name, None)
    if name != "api":
        if local:
            library.portable(contents, "rt")
        expected += '\n[dependencies]\next-rt-api = { path = "../api" }\n'
    need(
        tomllib.loads(contents["Cargo.toml"]) == tomllib.loads(expected),
        f"{name} forbidden dependency",
    )
    source = contents["src/lib.rs"]
    need(
        source.startswith(
            "// SPDX-License-Identifier: MPL-2.0\n#![no_std]\n#![forbid(unsafe_code)]\n"
        ),
        f"{name} unsafe wrapper",
    )
    info = {
        "sha256": sha(json.dumps(contents, sort_keys=True)),
        "dependencies": [] if name == "api" else ["ext-rt-api"],
    }
    if name != "api":
        meta = tomllib.loads(contents["component.toml"])
        c = meta.get("component", {})
        need(
            set(meta) == {"component"}
            and set(c)
            == {"kind", "contract", "capacity", "state_bytes", "queue", "context"}
            and c["kind"] in (*DEFAULT, "ready_queue")
            and type(c["contract"]) is int
            and c["contract"] == 1
            and c["context"] == "irq-locked"
            and c["capacity"] == 8
            and type(c["state_bytes"]) is int
            and 0 < c["state_bytes"] <= 4096
            and c["queue"]
            in (("external", "internal") if c["kind"] == "scheduler" else ("none",)),
            f"{name} contract/context mismatch",
        )
        info.update(c)
    return info, source


def select(doc, base, review):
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
    need(review is not None, "modules -> missing deployment --review")
    review = Path(review).absolute()
    need(
        review.resolve() == review
        and review.is_file()
        and not review.is_relative_to(base)
        and not base.is_relative_to(review.parent),
        "review must be outside application",
    )
    approved = json.loads(review.read_text())
    arch = doc.get("system", {}).get("platform")
    need(
        approved.get("version") == 1 and arch in approved["targets"],
        "review target or version mismatch",
    )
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
        info, source = package(review.parent, name)
        need(
            approved["packages"].get(name) == info,
            f"review digest or contract mismatch {name}",
        )
        evidence[name] = info
        sources["rt-" + name] = source
        return info

    load("api")
    selected = {}
    for kind, default in DEFAULT.items():
        value = m.pop(kind, "rt." + default)
        need(
            isinstance(value, str) and value.startswith("rt."),
            f"modules.{kind} conflicts with full module",
        )
        name = value[3:]
        need(load(name).get("kind") == kind, f"modules.{kind} -> {name} wrong contract")
        selected[kind] = name
    scheduler = evidence[selected["scheduler"]]
    if scheduler["queue"] == "internal":
        need(
            "ready_queue" not in m,
            "modules.scheduler owns queue -> modules.ready_queue conflict",
        )
    else:
        queue = m.pop("ready_queue", defaults["ready_queue"])
        need(
            isinstance(queue, str)
            and queue.startswith("rt.")
            and load(queue[3:]).get("kind") == "ready_queue",
            "modules.ready_queue wrong contract",
        )
        selected["ready_queue"] = queue[3:]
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


def attach(result, graph, flags, sources):
    config, packages = result
    need(not sources.keys() & packages.keys(), "reserved module package")
    graph.demand["critical"] = config
    flags.append("modular")
    flags.sort()
    for role in packages:
        graph["ext-" + role] = [] if role == API else ["ext-rt-api"]
    for key, name in config["selected"].items():
        graph["module." + key] = ["ext-rt-" + name]
    sources.update(packages)


def emit(info):
    sel = info["selected"]

    def provider(k):
        return "ext_rt_" + sel[k] + "::Plugin"

    types = {
        "Records": provider("task_record"),
        "Control": provider("controller"),
        "Scheduling": provider("scheduler"),
    }
    if "ready_queue" in sel:
        types["RunQueue"] = provider("ready_queue")
        types["Scheduling"] += "<RunQueue>"
    lines = [f"pub(super) type {key} = {val};" for key, val in types.items()]
    for k, ty in zip(("task_record", "controller", "scheduler", "ready_queue"), types):
        limit = info["packages"][sel[k]]["state_bytes"]
        lines.append(f"const _: () = assert!(core::mem::size_of::<{ty}>() <= {limit});")
    lines.append(f"pub(super) const QUANTUM:u8={info['quantum']};")
    lines.append(
        "pub(super) const DEADLINES:&[(u8,u32)]=&["
        + ",".join(f"({r},{d})" for r, d in info["deadlines"])
        + "];"
    )
    return lines
