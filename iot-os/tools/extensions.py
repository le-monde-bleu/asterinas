# SPDX-License-Identifier: MPL-2.0
"""P12 single-source clients. Never invoke Cargo on a developer manifest."""
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib

from assembly import ROOT, need, resolve, serialize, flatten
import project
from project import manifest
from providers import KINDS, SETTINGS, connect

SDK = ROOT / "tools/sdk"
# Only the "new" command uses the starter set. It does not limit the registry.
ROLES = ("app", "selector", "memory", "task", "service", "events")
BINDINGS = {
    "application.package": "app",
    "scheduler.selector": "selector",
    "memory.strategy": "memory",
    "task.extension": "task",
    "services.routine": "service",
    "execution.events": "events",
}


def api():
    return (ROOT / "crates/api/src/lib.rs").read_text()


def paths(names):
    return {
        role: ("app" if role == "app" else "components/" + names[role])
        for role in ROLES
    }


def workspace(dirs):
    return (
        '[workspace]\nresolver = "2"\nmembers = '
        + json.dumps(["api", *dirs.values()])
        + "\n"
    )


def lock(roles=ROLES):
    return (
        "version = 4\n"
        + "".join(
            f'\n[[package]]\nname = "ext-{role}"\nversion = "0.1.0"\ndependencies = ["iot-api"]\n'
            for role in roles
        )
        + '\n[[package]]\nname = "iot-api"\nversion = "0.1.0"\n'
    )


def example(path, name):
    # Copy only the distributed sample, never its caches or local overrides.
    need(
        name in ("temperature", "industrial-gateway", "monitor", "actuator", "gateway"),
        "unknown example",
    )
    source = ROOT / "applications" / name
    path.mkdir(parents=True, exist_ok=False)
    for rel in (
        "Cargo.toml",
        "Cargo.lock",
        "api/Cargo.toml",
        "api/src/lib.rs",
        "app/Cargo.toml",
        "app/component.toml",
        "app/src/lib.rs",
        "system.toml",
        "README.md",
        "vectors.json",
        "app.toml",
        "product.toml",
    ):
        dest = path / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / rel, dest)
    inspect(path / "system.toml")
    print(path / "system.toml")


def template(path, model):
    need(re.fullmatch("[a-zA-Z0-9_-]{1,64}", path.name), "invalid project name")
    path.mkdir(parents=True, exist_ok=False)
    udp = model == "udp"
    kind = "datagram" if udp else "app"
    config = {
        "system.name": path.name,
        "system.platform": "riscv64",
        "components.my_app.path": "app",
    }
    if udp:
        config.update(
            {
                "system.version": 1,
                "application.package": "udp",
                "application.worker": "my_app",
                "devices.uart": "uart0",
                "devices.network": "ne2000",
                "memory.heap": "slab",
            }
        )
    else:
        config.update(
            {
                "system.version": 2,
                "application.package": "my_app",
                "execution.model": model,
                "execution.inputs": [4, 6],
                "scheduler.policy": "custom",
                "memory.heap": "slab",
                "devices.sensor": False,
            }
        )
    files = {
        "Cargo.toml": workspace({"app": "app"}),
        "Cargo.lock": lock(["app"]),
        "api/Cargo.toml": manifest("iot-api", None),
        "api/src/lib.rs": api(),
        "app/Cargo.toml": manifest("ext-app", "../api"),
        "app/component.toml": f'[component]\nname = "my_app"\nkind = "{kind}"\nimplementation = "Plugin"\n',
        "app/src/lib.rs": (SDK / (model + ".rs")).read_text(),
        "system.toml": serialize(config),
    }
    for rel, text in files.items():
        dest = path / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text)
    inspect(path / "system.toml")
    print(path / "system.toml")


def new(path):
    need(re.fullmatch("[a-zA-Z0-9_-]{1,64}", path.name), "invalid project name")
    path.mkdir(parents=True, exist_ok=False)
    names = {role: "my_" + role for role in ROLES}
    dirs = paths(names)
    values = {
        "system.version": 2,
        "system.platform": "riscv64",
        "system.name": path.name,
        "execution.model": "event",
        "execution.ranks": [3, 1, 2],
        "execution.entries": ["idle", "main", "idle"],
        "execution.inputs": [4, 6],
        "scheduler.policy": "custom",
        "scheduler.ready_queue": "ring",
        "memory.heap": "slab",
        "memory.classes": "small",
        "memory.order": "rotate",
        "memory.check": True,
        "devices.sensor": True,
    }
    (path / "api/src").mkdir(parents=True)
    (path / "api/src/lib.rs").write_text(api())
    (path / "api/Cargo.toml").write_text(manifest("iot-api", None))
    for key, role in BINDINGS.items():
        name = names[role]
        values[key] = name
        values["components." + name + ".path"] = dirs[role]
        folder = path / dirs[role]
        (folder / "src").mkdir(parents=True)
        (folder / "Cargo.toml").write_text(
            manifest("ext-" + role, "../api" if role == "app" else "../../api")
        )
        (folder / "component.toml").write_text(
            f'[component]\nname = "{name}"\nkind = "{role}"\nimplementation = "Plugin"\n'
        )
        (folder / "src/lib.rs").write_text((SDK / (role + ".rs")).read_text())
    (path / "Cargo.toml").write_text(workspace(dirs))
    (path / "Cargo.lock").write_text(lock())
    (path / "system.toml").write_text(serialize(values))
    print(path / "system.toml")


def read(base, rel):
    file = base / rel
    need(
        file.resolve() == file and file.is_file(), f"expected ordinary local file {rel}"
    )
    return file.read_text(encoding="utf-8")


BASE_KEYS = {
    "system.name",
    "system.platform",
    "memory.heap",
    "scheduler.ready_queue",
    "memory.check",
    "memory.classes",
    "memory.order",
    "memory.reclaim",
    "resources.memory_budget",
}


def backend(values):
    base = {k: v for k, v in values.items() if k in BASE_KEYS}
    base.update({"application.package": "base", "scheduler.policy": "priority"})
    return resolve(serialize(base))


def inspect(path,review=None):
    base = path.parent
    raw = read(base, path.name)
    doc = tomllib.loads(raw)
    demand = None
    modules = memory_plan = execution = None
    if isinstance(doc.get("application"), dict) and "manifest" in doc["application"]:
        from demand import lower
        import critical, memory, flow
        execution = flow.select(doc,lambda file: read(base,file))
        memory_plan = memory.select(doc,base,review)
        modules = critical.select(doc, base, review)

        doc, demand = lower(doc, lambda file: read(base, file))
        demand["system_sha256"] = hashlib.sha256(raw.encode()).hexdigest()
    d = dict(flatten(doc))
    for key in d:
        need(
            not {"trusted", "critical", "approved", "reviewed"}.intersection(
                key.split(".")
            ),
            "critical-path authority cannot be declared by a client",
        )
    need(
        all(re.fullmatch(r"[a-z][a-z0-9_]*(?:\.[a-z][a-z0-9_]*)+", key) for key in d),
        "invalid configuration key",
    )
    config = {k: v for k, v in d.items() if k.startswith("components.")}
    for k in config:
        d.pop(k)
    managed = d.get("system.version", 1) == 2
    if managed:
        for key, val in {
            "system.version": 2,
            "scheduler.policy": "custom",
            "memory.heap": "slab",
        }.items():
            need(
                type(d.get(key)) is type(val) and d[key] == val, f"{key} requires {val}"
            )
        need(
            d.get("execution.model") in ("thread", "event"),
            "execution.model requires thread or event",
        )
        need(type(d.get("devices.sensor")) is bool, "devices.sensor requires boolean")
        allowed = (
            SETTINGS
            | BASE_KEYS
            | {
                "system.version",
                "scheduler.policy",
                "execution.model",
                "execution.ranks",
                "execution.entries",
                "execution.inputs",
                "execution.period_ticks",
                "devices.sensor",
            }
        )
        need(not (d.keys() - allowed), f"unapproved settings {d.keys()-allowed}")
        normalized, flags, graph = backend(d)
        for k in BASE_KEYS:
            if k in normalized:
                d.setdefault(k, normalized[k])
        d.setdefault("execution.ranks", [1])
        d.setdefault("execution.entries", ["main"])
        d.setdefault("execution.inputs", [4, 6])
        period = d.setdefault("execution.period_ticks", 0)
        need(type(period) is int and 0 <= period <= 1000, "invalid event period")
        need(
            not period or (d["devices.sensor"] and d["execution.model"] == "event"),
            "period requires event sensor",
        )
        flags = sorted([*flags, "runtime"])
    else:
        logic = d.pop("application.logic", None)
        worker = d.pop("application.worker", None)
        override = d.pop("memory.placement_provider", "builtin")
        d, flags, graph = resolve(serialize(d))
        if logic is not None:
            need(
                d["application.package"] in ("monitor", "actuator", "gateway")
                and logic != "builtin",
                "logic requires an external board application",
            )
            d["application.logic"] = logic
        if worker is not None:
            need(
                d["application.package"] == "udp" and worker != "builtin",
                "worker requires UDP",
            )
            d["application.worker"] = worker
        if override != "builtin":
            need(
                "gateway" in flags and "buddy" not in flags,
                "placement provider requires Gateway frame pool",
            )
            d["memory.placement_provider"] = override
    d.update(config)
    dirs = {}
    for key in config:
        m = re.fullmatch(r"components\.([a-z][a-z0-9_]{0,39})\.path", key)
        need(
            m and m[1] not in ("idle", "main", "builtin", "custom"),
            f"unapproved settings {key}",
        )
        rel = d[key]
        need(
            isinstance(rel, str)
            and re.fullmatch(r"(?:\./)?(?:app|components/[a-z][a-z0-9_-]*)", rel),
            f"{key} expected components/...",
        )
        dirs[m[1]] = rel.removeprefix("./")
    registry = {}
    sources = {}

    def exact(rel, text, order=None):
        actual = tomllib.loads(read(base, rel))
        expected = tomllib.loads(text)
        if order:
            try:
                order(actual).sort(key=lambda item: json.dumps(item, sort_keys=True))
                order(expected).sort(key=lambda item: json.dumps(item, sort_keys=True))
            except (AttributeError, KeyError, TypeError):
                raise ValueError(f"unapproved manifest or lock: {rel}")
        need(actual == expected, f"unapproved manifest or lock: {rel}")

    if dirs:
        exact("Cargo.toml", workspace(dirs), lambda t: t["workspace"]["members"])
        exact("api/Cargo.toml", manifest("iot-api", None))
        need(read(base, "api/src/lib.rs") == api(), "unexpected API snapshot")
    for name, folder in sorted(dirs.items()):
        rel = folder + "/Cargo.toml"
        pkg = tomllib.loads(read(base, rel)).get("package", {})
        package = pkg.get("name") if isinstance(pkg, dict) else None
        need(
            isinstance(package, str)
            and re.fullmatch("ext-[a-z][a-z0-9-]{0,43}", package),
            "unapproved manifest",
        )
        exact(rel, manifest(package, "../api" if folder == "app" else "../../api"))
        role = package[4:]
        need(not role.startswith(("rt-","mem-","flow-")), "reserved critical namespace")
        need(role not in sources, "duplicate package")
        desc = tomllib.loads(read(base, folder + "/component.toml"))
        component = desc.get("component")
        if isinstance(component, dict):
            need(
                not {"trusted", "critical", "approved", "reviewed"}.intersection(
                    component
                ),
                "critical-path authority cannot be declared by a client",
            )
        kind = component.get("kind") if isinstance(component, dict) else None
        need(
            isinstance(kind, str)
            and kind in KINDS
            and desc
            == {"component": {"name": name, "kind": kind, "implementation": "Plugin"}},
            f"component contract mismatch: {name}",
        )
        registry[name] = (kind, role)
        sources[role] = read(base, folder + "/src/lib.rs")
    if dirs:
        exact("Cargo.lock", lock(sources), lambda t: t["package"])
    for folder in ("", "api", *dirs.values()):
        for file in ("build.rs", ".cargo", "rust-toolchain", "rust-toolchain.toml"):
            need(
                not (base / folder / file).exists(),
                f"forbidden host input {folder}/{file}",
            )
    if demand and "services.routine" in d:
        client = d["services.routine"]
        need(
            client in registry and registry[client][0] == "service",
            f"app.requires -> bindings.service.call@1 -> components.{client} expected service",
        )
    selected = connect(d, registry, graph)
    if demand is not None:
        from demand import BindingGraph

        graph = BindingGraph(graph)
        graph.demand = demand
        graph["application.manifest"] = [
            "ext-" + registry[demand.pop("package")][1],
            *demand["view"],
        ]
        for port, provider in demand["selected"].items():
            graph[port] = [provider, *demand["edges"][port]]
        demand["unused_packages"] = sorted(set(sources) - selected)
        demand["client_sha256"] = {
            k: hashlib.sha256(sources[k].encode()).hexdigest() for k in sorted(selected)
        }
    sources={k:sources[k] for k in sorted(selected)}
    if modules:
        critical.attach(modules,graph,flags,sources)
    if memory_plan:
        memory.attach(memory_plan,graph,flags,sources)
        for key,name in memory_plan[0]["selected"].items():
            d["memory."+("heap" if key=="global_heap" else "placement")] = "mem."+name
    if execution:
        flow.attach(execution,graph,flags,sources)
    return d, (d, flags, graph), sources


def assemble(target, snapshot):
    values, plan, sources = snapshot
    profile = project.generate(target, plan, sources)
    report = {
        "configuration": values,
        "clients": {
            r: hashlib.sha256(s.encode()).hexdigest() for r, s in sources.items()
        },
        "sdk": {p.name: project.digest(p) for p in SDK.glob("*.rs")},
        "safe_root": hashlib.sha256(project.WRAPPER.encode()).hexdigest(),
        "profile": project.digest(profile / "recipe.rs"),
        "lock": project.digest(target / "Cargo.lock"),
    }
    if hasattr(plan[2], "demand"):
        report["bindings_sha256"] = project.digest(target / "bindings.json")
    (target / "extensions.json").write_text(json.dumps(report, indent=2) + "\n")
    return profile


def fingerprints(root):
    """Verify the effective client crate edges and flags of the pinned Cargo."""
    reports = {}
    for role in json.loads((root / "extensions.json").read_text())["clients"]:
        name = "ext-" + role
        matches = list(
            (root / "target").glob(
                f"*/debug/build/{name}/*/fingerprint/lib-ext_{role.replace('-', '_')}.json"
            )
        )
        need(bool(matches), f"missing Cargo fingerprint for {name}")
        for file in matches:
            data = json.loads(file.read_text())
            deps = sorted(row[1] for row in data["deps"])
            flags = data["rustflags"]
            direct = (
                set()
                if role in ("mem-api","rt-api","flow-api")
                else {"ext_flow_api"} if role.startswith("flow-")
                else {"ext_mem_api"} if role.startswith("mem-")
                else {"ext_rt_api"} if role.startswith("rt-") else {"iot_api"}
            )
            need(
                set(deps) - {"core", "alloc", "compiler_builtins"} == direct,
                f"unexpected external dependency in {name}: {deps}",
            )
            need(
                not json.loads(data["features"]),
                f"unexpected client features in {name}",
            )
            need(
                not any(
                    x.startswith(("-A", "--allow", "--cap-lints", "--extern", "-Z"))
                    for x in flags
                ),
                f"unexpected client flags for {name}",
            )
            reports[name] = {
                "dependencies": deps,
                "flags": flags,
                "compiler": data["rustc"],
            }
    (root / "clients.json").write_text(json.dumps(reports, indent=2) + "\n")


def environment():
    # External projects never supply Cargo configuration, tools or flags.
    for key in tuple(os.environ):
        if key.startswith(("RUST", "CARGO_", "OSDK_", "OSTD_")) and key not in (
            "CARGO_HOME",
            "RUSTUP_HOME",
            "CARGO_NET_OFFLINE",
        ):
            del os.environ[key]


def execute(path, snapshot, action):
    values, plan, sources = snapshot
    if action == "check":
        if hasattr(plan[2], "demand"):
            print(json.dumps(plan[2].demand, sort_keys=True))
        print(serialize(values), "features", *plan[1])
        return
    if action == "graph":
        for node, deps in plan[2].items():
            print(node, "->", *deps)
        return
    # Treat even developer target/ as untrusted input. Only export artifacts
    # after generation/build. Never reuse manifests, executables or caches there.
    environment()
    with tempfile.TemporaryDirectory(prefix="iot-sdk-") as tmp:
        root = Path(tmp).resolve()
        for parent in root.parents:
            need(
                not (parent / ".cargo/config").exists()
                and not (parent / ".cargo/config.toml").exists(),
                "untrusted Cargo config above staging directory",
            )
        profile = assemble(root, snapshot)
        if action != "generate":
            image = project.build(root, plan, profile, isolated=True)
            fingerprints(root)
        key = project.digest(root / "extensions.json")[:16]
        out = path.parent / "target/iot-build" / values["system.platform"] / key
        need(out.resolve() == out, "unexpected output symlink")
        out.mkdir(parents=True, exist_ok=True)
        dest = Path(tempfile.mkdtemp(prefix="export-", dir=out))

        def ignore(folder, files):
            return {"target"} if Path(folder) == root else set()

        shutil.copytree(root, dest, dirs_exist_ok=True, ignore=ignore)
        shutil.copytree(profile, dest / profile.relative_to(root))
        shutil.copyfile(root / "target/iot-profile.rs", dest / "target/iot-profile.rs")
        if action != "generate":
            dst = dest / image.relative_to(root)
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(image, dst)
        print(dest, flush=True)
        if action == "run":
            sys.path.insert(0, str(ROOT))
            import board

            qemu = list(board.QEMU)
            if "udp" in plan[1]:
                i = qemu.index("-nic")
                qemu[i : i + 2] = ["-netdev", "user,id=n", "-device", board.NIC]
            code = subprocess.call(qemu + ["-kernel" if board.PCI else "-cdrom", image])
            need(code == board.SUCCESS, f"QEMU exited {code}")
