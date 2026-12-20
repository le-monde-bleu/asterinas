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

SDK = ROOT / "tools/sdk"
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
    return (ROOT / "crates/api/src/lib.rs").read_text() + "\n" + (SDK / "api.rs").read_text()


def manifest(role, api_path):
    text = f'[package]\nname = "{role}"\nversion = "0.1.0"\nedition = "2024"\npublish = false\n'
    if api_path:
        text += f'\n[dependencies]\niot-api = {{ path = "{api_path}" }}\n'
    return text


def paths(names):
    return {role: ("app" if role == "app" else "components/" + names[role]) for role in ROLES}


def workspace(dirs):
    return '[workspace]\nresolver = "2"\nmembers = ' + json.dumps(["api", *dirs.values()]) + "\n"


def lock():
    return (
        "version = 4\n"
        + "".join(
            f'\n[[package]]\nname = "ext-{role}"\nversion = "0.1.0"\ndependencies = ["iot-api"]\n'
            for role in ROLES
        )
        + '\n[[package]]\nname = "iot-api"\nversion = "0.1.0"\n'
    )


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
    need(file.resolve() == file and file.is_file(), f"expected ordinary local file {rel}")
    return file.read_text(encoding="utf-8")


def inspect(path):
    base = path.parent
    values = dict(flatten(tomllib.loads(read(base, path.name))))
    names = {role: values.get(field) for field, role in BINDINGS.items()}
    need(
        all(type(v) is str and re.fullmatch("[a-z][a-z0-9_]{0,39}", v) for v in names.values())
        and len(set(names.values())) == len(names),
        "missing or duplicate component binding",
    )
    dirs = paths(names)
    fixed = {"system.version": 2, "scheduler.policy": "custom", "memory.heap": "slab"}
    for key, val in fixed.items():
        need(type(values.get(key)) is type(val) and values[key] == val, f"{key} requires {val}")
    need(
        values.get("execution.model") in ("thread", "event"),
        "execution.model requires thread or event",
    )
    need(type(values.get("devices.sensor")) is bool, "devices.sensor requires boolean")
    need(
        values.get("scheduler.hooks", "custom") in ("custom", "builtin"),
        "scheduler.hooks requires custom or builtin",
    )
    allowed = (
        set(fixed)
        | set(BINDINGS)
        | {
            "scheduler.hooks",
            "execution.model",
            "system.name",
            "system.platform",
            "devices.sensor",
            "scheduler.ready_queue",
            "memory.check",
            "memory.classes",
            "memory.order",
            "memory.reclaim",
            "resources.memory_budget",
        }
    )
    for role, name in names.items():
        key = f"components.{name}.path"
        allowed.add(key)
        rel = values.get(key)
        need(
            type(rel) is str
            and rel.removeprefix("./") in (dirs[role], dirs[role].replace("_", "-")),
            f"{key} expected {dirs[role]}",
        )
        dirs[role] = rel.removeprefix("./")
    need(not (values.keys() - allowed), f"unapproved settings {sorted(values.keys()-allowed)}")
    backend = {
        k: v
        for k, v in values.items()
        if k
        in (
            "system.name",
            "system.platform",
            "memory.heap",
            "scheduler.ready_queue",
            "memory.check",
            "memory.classes",
            "memory.order",
            "memory.reclaim",
            "resources.memory_budget",
        )
    }
    backend.update({"application.package": "base", "scheduler.policy": "priority"})
    plan = resolve(serialize(backend))

    # Allowlist the complete input graph, including sections Cargo might
    # otherwise ignore for the current target. Snapshot bytes once.
    def exact(rel, text):
        need(
            tomllib.loads(read(base, rel)) == tomllib.loads(text),
            f"unapproved manifest or lock: {rel}",
        )

    exact("Cargo.toml", workspace(dirs))
    exact("Cargo.lock", lock())
    exact("api/Cargo.toml", manifest("iot-api", None))
    need(read(base, "api/src/lib.rs") == api(), "unexpected API snapshot")
    sources = {}
    for role, folder in dirs.items():
        exact(
            folder + "/Cargo.toml",
            manifest("ext-" + role, "../api" if role == "app" else "../../api"),
        )
        desc = tomllib.loads(read(base, folder + "/component.toml"))
        need(
            desc == {"component": {"name": names[role], "kind": role, "implementation": "Plugin"}},
            f"component contract mismatch: {role}",
        )
        sources[role] = read(base, folder + "/src/lib.rs")
    for folder in ("", "api", *dirs.values()):
        for file in ("build.rs", ".cargo", "rust-toolchain", "rust-toolchain.toml"):
            need(not (base / folder / file).exists(), f"forbidden host input {folder}/{file}")
    return values, plan, sources


def substitute(file, old, new):
    text = file.read_text()
    need(text.count(old) == 1, f"kernel integration point changed: {file.name} {old}")
    file.write_text(text.replace(old, new))


def assemble(target, snapshot):
    values, plan, sources = snapshot
    profile = project.generate(target, plan)
    shutil.copyfile(profile / "system.toml", profile / "backend.toml")
    (profile / "system.toml").write_text(serialize(values))
    graph = json.loads((profile / "plan.json").read_text())
    graph["clients"] = {
        role: {"name": values[field], "dependencies": ["iot-api"]}
        for field, role in BINDINGS.items()
    }
    (profile / "plan.json").write_text(json.dumps(graph, indent=2) + "\n")
    (target / "system.toml").write_text(serialize(values))
    (target / "crates/api/src/lib.rs").write_text(api())
    client_names = ["ext-" + key for key in ROLES]
    additions = []
    for key, source in sources.items():
        name = "ext-" + key
        folder = target / "crates" / name
        (folder / "src").mkdir(parents=True, exist_ok=True)
        (folder / "Cargo.toml").write_text(manifest(name, "../api"))
        (folder / "src/plugin.rs").write_text(source)
        (folder / "src/lib.rs").write_text(
            "#![no_std]\n#![forbid(unsafe_code)]\nmod plugin;\npub use plugin::Plugin;\n"
        )
        additions.append(f'{name} = {{ path = "crates/{name}" }}')
    substitute(target / "Cargo.toml", "[dependencies]", "[dependencies]\n" + "\n".join(additions))
    substitute(
        target / "Cargo.toml",
        'members = ["crates/api",',
        "members = [" + "".join(f'"crates/{name}", ' for name in client_names) + '"crates/api",',
    )
    substitute(
        target / "audit.py",
        'KERNEL = "aster-iot"',
        f'CLIENT.update({{n: ROOT / "crates" / n for n in {client_names!r}}})\nKERNEL = "aster-iot"',
    )
    # Extend the trusted kernel lock by exactly six path packages.
    substitute(
        target / "Cargo.lock",
        'name = "aster-iot"\nversion = "0.1.0"\ndependencies = [',
        'name = "aster-iot"\nversion = "0.1.0"\ndependencies = ['
        + "".join(f'\n "{name}",' for name in client_names),
    )
    with (target / "Cargo.lock").open("a") as f:
        f.write(lock().split("version = 4\n")[1].split('[[package]]\nname = "iot-api"')[0])

    src = target / "src"
    shutil.copyfile(SDK / "runtime.rs", src / "external.rs")
    substitute(
        src / "lib.rs",
        "mod services;",
        "mod services;\nmod external;"
        + (
            '\n#[path="registry.rs"] mod extension_registry;'
            if values["execution.model"] == "event"
            else ""
        ),
    )
    substitute(
        src / "lib.rs",
        'ostd::early_println!("IOT DONE");',
        'external::run();\n    ostd::early_println!("IOT DONE");',
    )
    substitute(src / "assembly.rs", '#[cfg(any(feature = "gateway", test))]', "")
    substitute(src / "recipe.rs", "Defer, Highest, Oldest", "Defer, Oldest")
    substitute(
        src / "services.rs",
        "Controller(Chain(&SLOTS, Validate)).prepare(&self.0, self.1)?",
        "Controller(Chain(Chain(&SLOTS, Validate), crate::external::Initialize)).prepare(&self.0, self.1)?",
    )
    substitute(
        src / "services.rs",
        "let (rank, slot) = entry.guard();",
        "let (tag, (rank, slot)) = entry.guard();",
    )
    substitute(
        src / "services.rs",
        "let data = recipe::task(rank.0, slot.1);",
        "let mut data = recipe::task(rank.0, slot.1); data.extension=tag.field();",
    )
    with (src / "scheduler.rs").open("a") as f:
        f.write(
            """
pub(crate) fn external_value() -> <ext_task::Plugin as iot_api::TaskAttribute>::Value {
    let queue = POLICY.0.disable_irq().lock();
    metadata(queue.current().unwrap()).extension.value().expect("external task")
}
"""
        )
    file = target / "target/iot-profile.rs"
    builtin = next(s for s in file.read_text().splitlines() if "type Priority =" in s)
    substitute(file, builtin, "    type Priority = crate::external::Dispatch;")
    substitute(file, "type Extra = ();", "type Extra = crate::external::Field;")
    for key in ("Classes", "Order", "Retention"):
        line = next(s for s in file.read_text().splitlines() if "type " + key + " =" in s)
        substitute(file, line, f"    type {key} = ext_memory::Plugin;")
    shutil.copyfile(file, profile / "recipe.rs")
    sensor = str(values["devices.sensor"]).lower()
    model = values["execution.model"]
    binding = "use iot_components::{Schedule,Highest,Defer};\n" + builtin.replace(
        "Priority", "Builtin"
    )
    binding += f"\nconst SENSOR: bool = {sensor};\n"
    if values.get("scheduler.hooks") == "builtin":
        # Retain P11's wake/tick behavior independently of selection.
        binding += "struct Hooks; impl SchedulerEventHandler for Hooks { const PREEMPT_HIGHER:bool=true; const QUANTUM:u8=0; }\n"
        binding += "const BUILTIN_HOOKS:bool=true;\n"
    else:
        binding += "type Hooks=Selector; const BUILTIN_HOOKS:bool=false;\n"
    binding += (SDK / (model + ".rs")).read_text()
    (src / "bindings.rs").write_text(binding)
    report = {
        "configuration": values,
        "clients": {r: hashlib.sha256(s.encode()).hexdigest() for r, s in sources.items()},
        "sdk": {p.name: project.digest(p) for p in SDK.glob("*.rs")},
        "safe_root": project.digest(target / "crates/ext-app/src/lib.rs"),
        "profile": project.digest(file),
        "lock": project.digest(target / "Cargo.lock"),
    }
    (target / "extensions.json").write_text(json.dumps(report, indent=2) + "\n")
    return profile


def fingerprints(root):
    """Verify the effective client crate edges and flags of the pinned Cargo."""
    reports = {}
    for role in ROLES:
        name = "ext-" + role
        matches = list(
            (root / "target").glob(f"*/debug/build/{name}/*/fingerprint/lib-ext_{role}.json")
        )
        need(bool(matches), f"missing Cargo fingerprint for {name}")
        for file in matches:
            data = json.loads(file.read_text())
            deps = sorted(row[1] for row in data["deps"])
            flags = data["rustflags"]
            need(
                "iot_api" in deps
                and set(deps) <= {"core", "alloc", "compiler_builtins", "iot_api"},
                f"unexpected external dependency in {name}: {deps}",
            )
            need(not json.loads(data["features"]), f"unexpected client features in {name}")
            need(
                not any(
                    x.startswith(("-A", "--allow", "--cap-lints", "--extern", "-Z")) for x in flags
                ),
                f"unexpected client flags for {name}",
            )
            reports[name] = {"dependencies": deps, "flags": flags, "compiler": data["rustc"]}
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
        print(serialize(values))
        return
    if action == "graph":
        for role, name in [(r, values[f]) for f, r in BINDINGS.items()]:
            print("kernel ->", role, name, "-> iot-api")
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

            code = subprocess.call(board.QEMU + ["-kernel" if board.PCI else "-cdrom", image])
            need(code == board.SUCCESS, f"QEMU exited {code}")
