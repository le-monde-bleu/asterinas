# SPDX-License-Identifier: MPL-2.0
"""Reviewed byte pools and OSTD slot backends. No Cargo hooks from providers."""
import hashlib, json, tomllib
from assembly import ROOT, need
import library
from project import manifest


def package(root, name, library_root=ROOT):
    folder, local = library.locate(root, "mem", name, library_root)
    files = {"src/lib.rs", "Cargo.toml"}
    if name != "api":
        files.add("component.toml")
    need(folder.resolve() == folder and folder.is_dir(), f"memory missing {name}")
    for f in folder.rglob("*"):
        need(f.resolve() == f and not f.is_symlink(), "linked memory package")
    need(
        {p.relative_to(folder).as_posix() for p in folder.rglob("*") if p.is_file()}
        == files,
        "unexpected memory input",
    )
    data = {k: (folder / k).read_text(encoding="utf8") for k in sorted(files)}
    expected = manifest("ext-mem-" + name, None)
    if name != "api":
        if local:
            library.portable(data, "mem")
        expected += '\n[dependencies]\next-mem-api = { path = "../api" }\n'
    need(
        tomllib.loads(data["Cargo.toml"]) == tomllib.loads(expected),
        "memory dependencies",
    )
    source = data["src/lib.rs"]
    need(
        source.startswith(
            "// SPDX-License-Identifier: MPL-2.0\n#![no_std]\n#![forbid(unsafe_code)]\n"
        ),
        "memory wrapper",
    )
    info = {}
    if name != "api":
        doc = tomllib.loads(data["component.toml"])
        info = doc["component"]
        need(
            set(doc) == {"component"}
            and set(info) == {"kind", "context", "version", "state_bytes", "classes"},
            "memory descriptor",
        )
        pool = info["kind"] == "pool"
        need(
            (pool or info["kind"] == "global_heap")
            and type(info["version"]) is int
            and info["version"] == 1
            and type(info["state_bytes"]) is int
            and 0 < info["state_bytes"] <= 4096
            and info["context"] == ("pool-locked" if pool else "boot-irq"),
            "memory contract",
        )
        sizes = info["classes"]
        need(
            isinstance(sizes, list)
            and (not pool or not sizes)
            and all(
                type(n) is int and 16 <= n <= 2048 and n & (n - 1) == 0 for n in sizes
            )
            and sorted(set(sizes)) == sizes,
            "invalid slab classes",
        )
    info["sha256"] = hashlib.sha256(
        json.dumps(data, sort_keys=True).encode()
    ).hexdigest()
    return info, source


def attach(result, graph, flags, sources):
    config, packages = result
    selected = config["selected"]
    if "pool" in selected:
        need(
            "gateway" in flags or "service.call@1" in graph.demand["view"],
            "unused pool",
        )
        need(
            "port.Placement" not in graph and "buddy" not in flags, "placement conflict"
        )
        graph.pop("first", None)
        graph.pop("port.Pool", None)
        graph["pool"] = ["module.pool"]
        flags.append("mem-pool")
    if "global_heap" in selected:
        for old in (
            "heap-slab",
            "standard",
            "recent",
            "release-empty",
            "port.Classes",
            "port.Order",
            "port.Retention",
        ):
            graph.pop(old, None)
        graph["heap"] = ["module.global_heap"]
        provider = "ext-mem-" + selected["global_heap"]
        graph["heap.global@1"] = [provider, "platform.pages@1"]
        graph.demand["selected"]["heap.global@1"] = provider
        graph.demand["reasons"]["heap.global@1"] = "modules.global_heap"
        graph.demand["pruned"] = sorted({*graph.demand["pruned"], "slab"})
        flags.remove("heap-slab")
        flags.append("mem-heap")
    flags.sort()
    graph.demand["memory"] = config
    for role in packages:
        graph["ext-" + role] = [] if role == "mem-api" else ["ext-mem-api"]
    for kind, name in selected.items():
        graph["module." + kind] = ["ext-mem-" + name]
    sources.update(packages)


def emit(config):
    # Preserve the ABI declaration order after sorted JSON round-trips.
    for kind in ("pool", "global_heap"):
        if kind not in config["selected"]:
            continue
        name = config["selected"][kind]
        alias = "PoolBackend" if kind == "pool" else "HeapBackend"
        info = config["packages"][name]
        yield f"pub(super) type {alias} = ext_mem_{name}::Plugin;"
        yield f"const _: () = assert!(core::mem::size_of::<{alias}>() <= {info['state_bytes']});"
        if kind == "global_heap":
            yield f"pub(super) const SLOT_CLASSES:&[usize]=&{info['classes']};"
