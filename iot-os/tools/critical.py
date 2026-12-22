# SPDX-License-Identifier: MPL-2.0
"""A deployment review is supplied out of band, never by the application."""
import hashlib
import json
import tomllib
from assembly import ROOT, need
import library
from project import manifest

API = "rt-api"
from assembler.registry import runtime_defaults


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
            and c["kind"] in (*runtime_defaults, "ready_queue")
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
