# SPDX-License-Identifier: MPL-2.0
"""Run from an independent client directory. The review file belongs to deployment."""
import hashlib, json, shutil, sys
from pathlib import Path
import os

client = Path(__file__).resolve().parent
root = Path(os.environ["M7_ROOT"]).resolve()
sys.path[:0] = [str(root / "tools"), str(root / "tests")]
import extensions as sdk
from m3_fixture import thread_service

# Test oracle: (standard, external) options in role order
pairs = dict(
    scheduler=("rt.fifo", "rt.rotate"),
    ready_queue=("rt.ring", "rt.line"),
    task_record=("rt.fixed", "rt.list"),
    controller=("rt.ordered", "rt.states"),
    pool=("mem.bits", "mem.cells"),
    global_heap=("mem.pages", "mem.bytes"),
    dispatcher=("flow.dense", "client.scan"),
    services=("flow.basic", "client.checked"),
    executor=("flow.event", "client.direct"),
)


def deploy(out):
    out = out.resolve()
    for name in [
        "api",
        "fifo",
        "ring",
        "fixed",
        "ordered",
        "memory/api",
        "memory/pages",
        "memory/bits",
        "memory/slabs",
    ]:
        shutil.copytree(
            root / "critical" / name, out / name, copy_function=shutil.copyfile
        )
    review = json.loads((root / "critical/approval.json").read_text())
    for role, (standard, external) in list(pairs.items())[:6]:
        mem = external.startswith("mem.")
        lib = out / "memory" if mem else out
        name = external.split(".")[1]
        ref = standard.split(".")[1]
        folder = lib / name
        (folder / "src").mkdir(parents=True)
        (folder / "Cargo.toml").write_text(
            (lib / ref / "Cargo.toml")
            .read_text()
            .replace("-" + ref + '"', "-" + name + '"')
        )
        meta = (lib / ref / "component.toml").read_text()
        if role == "pool":
            meta = meta.replace("state_bytes=2", "state_bytes=16")
        (folder / "component.toml").write_text(meta)
        shutil.copyfile(client / (name + ".rs"), folder / "src/lib.rs")
        section = "memory" if mem else "packages"
        review[section][name] = json.loads((client / "review.json").read_text())[name]
    path = out / "approval.json"
    path.write_text(json.dumps(review, indent=2))
    return path


def matrix():
    yield "stats-hand", "stats", {}, False
    yield "stats-public", "stats", {}, False
    # Separate boots even for identical references. Each comparison changes one role.
    for role in pairs:
        for i in [0, 1]:
            yield role + str(i), "stats" if role == "executor" else "svc", {
                role: i
            }, False
    for model in ["svc", "stats"]:
        roles = [r for r in pairs if r != ("executor" if model == "svc" else "pool")]
        if model == "stats":
            for r in roles[:-1]:
                yield "stats-" + r, model, {r: 1}, False
        yield model + "-all", model, dict.fromkeys(roles, 1), False
    for model in ["stats", "udp"]:
        for i in [0, 1]:
            yield model + "-time" + str(i), model, dict.fromkeys(
                [r for r in pairs if r != "pool"], i
            ), True
    for app in ("stats", "udp"):
        yield app + "-lanes", app, {"executor": "flow.workers"}, True
        yield app + "-slab", app, {"global_heap": "mem.slabs"}, True
    yield "stats-min", "stats", {}, False
    yield "stats-workers", "stats", {
        "executor": "flow.workers",
        "global_heap": "mem.slabs",
    }, True
    yield "udp-workers", "udp", {
        "executor": "flow.workers",
        "global_heap": "mem.slabs",
    }, True


def project(path, arch, name, model, choices):
    if model == "svc":
        thread_service(path, False)
        result = [5, 7]
    else:
        app = "temperature" if model == "stats" else "industrial-gateway"
        shutil.copytree(
            root / "applications" / app, path, ignore=shutil.ignore_patterns("target")
        )
        for folder in [path, path / "app", path / "app/src"]:
            folder.chmod(0o755)
        for f in ["system.toml", "app/src/lib.rs", "vectors.json", "product.toml"]:
            (path / f).chmod(0o644)
        if model == "stats":
            shutil.copyfile(client / "stats.rs", path / "app/src/lib.rs")
            result = [29, 29, 86, 71]
            (path / "vectors.json").write_text(json.dumps({"expected": result}))
        else:
            result = None
    text = (
        (path / "product.toml")
        .read_text()
        .replace('"riscv64"', f'"{arch}"')
        .replace('name = "temperature"', 'name = "rolling"')
    )
    modules = {}
    if name != "stats-min":
        for r, options in pairs.items():
            if r == ("executor" if model == "svc" else "pool"):
                continue
            if name == "stats-public" and r not in (
                "dispatcher",
                "services",
                "executor",
            ):
                continue
            choice = choices.get(r, int(name == "stats-public"))
            v = options[choice] if type(choice) == int else choice
            modules[r] = v
            if v.startswith("client."):
                (path / "flow").mkdir(exist_ok=True)
                f = v[7:] + ".rs"
                shutil.copyfile(client / f, path / "flow" / f)
        text += "\n[modules]\n" + "".join(f'{r} = "{v}"\n' for r, v in modules.items())
    cfg = path / "system.toml"
    cfg.write_text(text)
    return cfg, modules, json.loads((path / "vectors.json").read_text())


def snapshot():
    return {
        p.relative_to(root).as_posix(): hashlib.sha256(p.read_bytes()).hexdigest()
        for p in root.rglob("*")
        if p.is_file() and "target" not in p.parts and "__pycache__" not in p.parts
    }
