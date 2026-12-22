# SPDX-License-Identifier: MPL-2.0
"""Check declared (including optional and target-specific) and resolved edges."""
import json
import os
import subprocess
import sys
from pathlib import Path

ARCH = os.environ.get("IOT_ARCH", "x86_64")
TARGET = {"x86_64": "x86_64-unknown-none", "aarch64": "aarch64-unknown-none-softfloat",
          "riscv64": "riscv64imac-unknown-none-elf"}[ARCH]

ROOT = Path(__file__).resolve().parent
OSTD = ROOT.parent / "ostd"
BOOT = ROOT / "target/osdk/aster-iot-run-base"
CLIENT = {"iot-" + n: ROOT / "crates" / n for n in ("api", "apps", "components")}
KERNEL = "aster-iot"


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def permitted(name):
    if name in ("iot-api","ext-rt-api","ext-mem-api","ext-flow-api"):
        return []
    if name.startswith("ext-flow-"):
        return ["ext-flow-api"]
    if name.startswith("ext-mem-"):
        return ["ext-mem-api"]
    return ["ext-rt-api"] if name.startswith("ext-rt-") else ["iot-api"]


def check_client(package, name):
    allowed = permitted(name)
    folder = CLIENT[name]
    require(Path(package["manifest_path"]).resolve() == folder / "Cargo.toml",
            f"{name}: unexpected source")
    deps = package["dependencies"]
    require([d["name"] for d in deps] == allowed, f"{name}: forbidden dependency")
    for dep in deps:
        require(dep["kind"] is None and not dep["optional"] and not dep["rename"]
                and Path(dep.get("path", "")).resolve() == CLIENT[allowed[0]],
                f"{name}: expected a direct local API dependency")
    require(not package.get("links"), f"{name}: native links forbidden")
    require(not (folder / "build.rs").exists(), f"{name}: build script forbidden")
    targets = package["targets"]
    require(len(targets) == 1 and targets[0]["kind"] == ["lib"]
            and Path(targets[0]["src_path"]).resolve() == (ROOT / "applications/compat.rs" if name == "iot-apps" else folder / "src/lib.rs"),
            f"{name}: only a library is allowed")


def audit(project, expected):
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1",
         "--filter-platform", TARGET], cwd=project))
    require(Path(meta["workspace_root"]) == project, "unexpected workspace root")
    packages = {p["id"]: p for p in meta["packages"]}
    root = meta["resolve"]["root"]
    members = [packages[k]["name"] for k in meta["workspace_members"]]
    normal = project == ROOT
    require(sorted(members) == sorted([KERNEL, *CLIENT] if normal else ["aster-iot-osdk-bin"]),
            f"unexpected members: {members}")
    require(meta["workspace_default_members"] == [root], "expected one default target")
    deps = packages[root]["dependencies"]
    require(sorted(d["name"] for d in deps) == sorted(expected),
            f"unexpected direct dependencies in {project.name}")
    nodes = {n["id"]: n["dependencies"] for n in meta["resolve"]["nodes"]}
    visited, clients, local = set(), set(), []
    todo = [root]
    while todo:
        key = todo.pop()
        if key in visited:
            continue
        visited.add(key)
        p = packages[key]
        name = p["name"]
        path = Path(p["manifest_path"]).resolve().parent
        if name in CLIENT:
            check_client(p, name)
            allowed = permitted(name)
            require([packages[k]["name"] for k in nodes[key]] == allowed,
                    f"{name}: unexpected resolved edge")
            clients.add(name)
        if name == KERNEL:
            require(path == ROOT, "wrong kernel source")
            require(sorted(d["name"] for d in p["dependencies"]) == sorted([*CLIENT, "ostd"]),
                    "unexpected framework dependency")
            require(all(d["kind"] is None and not d["optional"] and not d["rename"]
                        and not d["target"] for d in p["dependencies"]),
                    "conditional or renamed framework dependency")
            require(len(p["targets"]) == 1 and p["targets"][0]["kind"] == ["lib"],
                    "unexpected kernel build target")
        if name == "ostd":
            require(path == OSTD.resolve(), "OSDK and IoT must use the same local OSTD")
        if p["source"] is None:
            allowed = path == ROOT or name in CLIENT or path.is_relative_to(OSTD.resolve())
            if not normal:
                allowed |= path == BOOT or path.is_relative_to(OSTD.parent / "osdk/deps")
            require(allowed, f"unexpected local dependency {path}")
            local.append(name)
        todo.extend(nodes[key])
    require(clients == CLIENT.keys(), "client missing from graph")
    require(local.count("ostd") == 1, "expected one local OSTD")
    print(f"{project.name} direct: {', '.join(sorted(expected))}")
    print(f"{project.name} local closure: {', '.join(sorted(local))}")
    return visited


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser()
    parser.add_argument("--framework", type=Path, default=ROOT.parent)
    parser.add_argument("--client", action="append", default=[])
    parser.add_argument("--boot", action="store_true")
    args = parser.parse_args()
    OSTD = args.framework.resolve() / "ostd"
    for name in args.client:
        require(name.startswith("ext-") and Path(name).name == name, "bad client")
        CLIENT[name] = ROOT / "crates" / name
    kernel = audit(ROOT, ["ostd", *CLIENT])
    if "--boot" in sys.argv:
        linked = audit(BOOT, [KERNEL, "ostd", "osdk-frame-allocator", "osdk-heap-allocator"])
        require(kernel <= linked, f"package versions differ in OSDK: {kernel - linked}")
        print(f"Matched {len(kernel)} resolved {ARCH} package IDs in the boot graph.")
