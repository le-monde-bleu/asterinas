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

from library import api_source
from assembly import ROOT, need, serialize
import project
from project import manifest


SDK = ROOT / "sdk/templates"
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
    return api_source()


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


def inspect(path, review=None):
    from assembler.resolve import inspect as resolve_request
    return resolve_request(path, review)


def backend(values):
    from assembler.resolve import backend as control
    from assembler.plan import freeze
    return freeze(control(values), {}, "control")


def instrument(snapshot, *probes):
    _, plan, _ = snapshot
    updated = plan.with_probes(*probes)
    return updated[0], updated, dict(updated.sources)


def assemble(target, snapshot):
    values, plan, sources = snapshot
    need(values == plan[0] and sources == dict(plan.sources), 'snapshot drift')
    profile = project.generate(target, plan, sources)
    report = {
        "configuration": values,
        "clients": {
            r: hashlib.sha256(s.encode()).hexdigest() for r, s in sources.items()
        },
        "sdk": {p.name: project.digest(p) for p in SDK.glob("*.rs")},
        "safe_root": hashlib.sha256((ROOT / project.PLUGIN).read_text().encode()).hexdigest(),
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


def export_path(path):
    """Keep the full plan ID even below a long Windows application directory."""
    if os.name != "nt":
        return path
    absolute = str(path.absolute())
    if absolute.startswith("\\\\?\\"):
        return path
    if absolute.startswith("\\\\"):
        return Path("\\\\?\\UNC\\" + absolute[2:])
    return Path("\\\\?\\" + absolute)


def execute(path, snapshot, action):
    values, plan, sources = snapshot
    if action == "plan":
        print(plan.payload, end="")
        return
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
        root = export_path(root)
        profile = assemble(root, snapshot)
        if action != "generate":
            image = project.build(root, plan, profile, isolated=True)
            fingerprints(root)
        key = plan.document["id"]
        out = path.parent / "target/iot-build" / values["system.platform"] / key
        need(out.resolve() == out, "unexpected output symlink")
        out = export_path(out)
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
