# SPDX-License-Identifier: MPL-2.0
"""Generate an isolated OSDK workspace and report the linked reservation."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

from assembly import ROOT, command, emit, need

BASE = ROOT.parent
STAGE = Path("target/osdk/aster-iot-osdk-bin.elf")
BUNDLE = Path("target/osdk/aster-iot/aster-iot-osdk-bin")
BOOT = Path("target/osdk/aster-iot-run-base")


def digest(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def legacy_apps(flags, graph):
    # The standalone SDK paths already provide a verified Logic implementation.
    apps = set(flags).intersection({"monitor", "actuator", "gateway"})
    if "port.Logic" in graph:
        apps.clear()
    if "mixed" in flags:
        apps.update(("monitor", "actuator"))
    elif "udp" in flags and "port.Datagram" not in graph:
        apps.update(("monitor", "actuator", "session"))
    return sorted(apps)


def inputs(apps):
    for app in apps:
        yield ROOT / "applications" / ("session.rs" if app == "session" else f"{app}/app/src/lib.rs")
    for pattern in (
        "Cargo.toml",
        "Cargo.lock",
        "OSDK.toml",
        "budget.ld",
        "src/**/*.rs",
        "runtime/**/*.rs",
        "applications/compat.rs",
        "contracts/app/*.rs",
        "contracts/policy/*.rs",
        "components/*/policies/*.rs",
        "crates/*/Cargo.toml",
        "crates/*/src/**/*.rs",
        "tools/*.py",
        "tools/assembler/*.py",
        "catalog/**/*.toml",
        "tools/iot-build",
        "tools/component.toml",
        "audit.py",
        "board.py",
    ):
        yield from ROOT.glob(pattern)


def inline(value):
    if isinstance(value, dict):
        return "{ " + ", ".join(k + " = " + inline(v) for k, v in value.items()) + " }"
    return json.dumps(value)


def manifest(name, api_path):
    text = f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2024"\npublish = false\n'
    if api_path:
        text += f'\n[dependencies]\niot-api = {{ path = "{api_path}" }}\n'
    return text


WRAPPER = "#![no_std]\n#![forbid(unsafe_code)]\nmod plugin;\npub use plugin::Plugin;\n"


def workspace(project, flags, sources, apps):
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text())
    cargo["dependencies"]["ostd"]["path"] = (BASE / "ostd").as_posix()
    cargo["dependencies"]["iot-apps"]["features"] = ["selected", *apps]
    if "udp" in flags and not apps:
        # An external worker owns the datagram path. Do not link the legacy session.
        cargo["features"]["datagram-worker"] = []
        cargo["features"]["udp"] = ["datagram-worker"]
    cargo["features"]["default"] = ["assembled", *flags]
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text())
    (kernel,) = (p for p in lock["package"] if p["name"] == "aster-iot")
    for role, source in sorted(sources.items()):
        name = "ext-" + role
        rel = "crates/" + name
        folder = project / rel
        (folder / "src").mkdir(parents=True, exist_ok=True)
        if role.startswith(("rt-","mem-","flow-")):
            prefix = role.split("-")[0]
            deps = [] if role == prefix+"-api" else ["ext-"+prefix+"-api"]
            header = manifest(name, None)
            if deps:
                header += '\n[dependencies]\next-rt-api = { path = "../ext-rt-api" }\n'.replace('ext-rt-api',deps[0])
            (folder / "Cargo.toml").write_text(header)
            (folder / "src/lib.rs").write_text(source)
        else:
            deps = ["iot-api"]
            (folder / "Cargo.toml").write_text(manifest(name, "../api"))
            (folder / "src/plugin.rs").write_text(source)
            (folder / "src/lib.rs").write_text(WRAPPER)
        cargo["dependencies"][name] = {"path": rel}
        cargo["workspace"]["members"].append(rel)
        kernel["dependencies"].append(name)
        lock["package"].append(dict(name=name, version="0.1.0", **({"dependencies": deps} if deps else {})))

    def fields(table):
        return "".join(f"{k} = {inline(v)}\n" for k, v in table.items())

    (project / "Cargo.toml").write_text("".join(f"[{k}]\n" + fields(v) for k, v in cargo.items()))
    if sources:
        kernel["dependencies"].sort()
        (project / "Cargo.lock").write_text(
            f'version = {lock["version"]}\n'
            + "".join("\n[[package]]\n" + fields(p) for p in lock["package"])
        )


def generate(project, plan, sources=None):
    from assembler.plan import Plan, build_context
    need(isinstance(plan, Plan), "validated plan required")
    need(plan.document["build_context"] == build_context(), "framework input drift")
    need(dict(plan.sources) == (sources or {}), "provider source drift")
    sources = dict(plan.sources)
    d, flags, graph = plan
    need(
        {"ext-" + role for role in (sources or {})} == {k for k in graph if k.startswith("ext-")},
        "provider graph and sources disagree",
    )
    hashes = {}
    apps = legacy_apps(flags, graph)
    for source in sorted(inputs(apps)):
        rel = source.relative_to(ROOT)
        hashes[str(rel)] = digest(source)
        target = project / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        if rel == Path("Cargo.toml"):
            continue
        if rel == Path("budget.ld"):
            limit = int(d["resources.memory_budget"][:-3]) << 20
            # Treat the linker budget as configuration. Only its assignment varies.
            body = source.read_text().splitlines()
            need(
                sum(row.startswith("iot_limit = ") for row in body) == 1,
                "missing budget assignment",
            )
            target.write_text(
                "".join(
                    (f"iot_limit = {limit};" if row.startswith("iot_limit = ") else row) + "\n"
                    for row in body
                )
            )
        elif rel.parts[0] not in {"tools", "catalog"}:
            shutil.copyfile(source, target)
            need(digest(target) == hashes[str(rel)], f"source drift: {rel}")
    workspace(project, flags, sources or {}, apps)
    shutil.copyfile(BASE / "rust-toolchain.toml", project / "rust-toolchain.toml")
    version = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True)
    need(plan.document["build_context"] == build_context(), "framework input drift")
    profile = emit(plan, project)
    # The OSDK boot manifest embeds features and generated dependency paths.
    # Keep the Cargo target cache but never inherit another plan's boot crate.
    boot = project / BOOT
    identity = {
        "plan": plan.document["id"],
        "platform": d["system.platform"],
        "toolchain": digest(project / "rust-toolchain.toml"),
        "lock": digest(project / "Cargo.lock"),
        "manifest": digest(project / "Cargo.toml"),
    }
    mark = project / "target/iot-boot.json"
    if boot.exists() and (not mark.exists() or json.loads(mark.read_text()) != identity):
        import tempfile
        prior = Path(tempfile.mkdtemp(dir=project / "target", prefix="prior-boot-"))
        boot.rename(prior / "boot")
    mark.write_text(json.dumps(identity, sort_keys=True))
    generated = [project / "Cargo.toml", project / "Cargo.lock", project / "budget.ld",
                 project / "rust-toolchain.toml", *[project / "crates" / ("ext-"+k) / "Cargo.toml" for k in sources]]
    generated.extend(project / k for k in hashes if Path(k).parts[0] in ("contracts", "components", "crates", "src", "runtime", "applications"))
    staged = {p.relative_to(project).as_posix(): digest(p) for p in generated}
    (profile/"staged.json").write_text(json.dumps(staged, sort_keys=True))
    meta = {
        "plan_id": plan.document["id"],
        "revision": version.stdout.strip() if not version.returncode else "source archive",
        "sources": hashes,
        "command": command(plan),
        "stack_pages": 128,
    }
    (project / "inputs.json").write_text(json.dumps(meta, indent=2) + "\n")
    shutil.copyfile(profile / "system.toml", project / "system.toml")
    return profile


def build(project, plan, profile, *, isolated=False):
    from assembler.emit import check_artifacts
    check_artifacts(plan, project, profile)
    for name, expected in json.loads((profile/"staged.json").read_text()).items():
        need(digest(project / name) == expected, f"staged input drift {name}")
    arch = plan[0]["system.platform"]
    os.environ.update(
        IOT_ARCH=arch,
        OSDK_LOCAL_DEV="1",
        OSTD_TASK_STACK_SIZE_IN_PAGES="128",
        CARGO_INCREMENTAL="0",
        CARGO_PROFILE_DEV_DEBUG="0",
        PATH=str(BASE / "osdk/target/debug") + os.pathsep + os.environ["PATH"],
    )
    os.environ.pop("CARGO_TARGET_DIR", None)

    def run(args):
        subprocess.run(args, cwd=project, check=True)

    osdk = ["cargo", "build", "--locked", "--manifest-path", str(BASE / "osdk/Cargo.toml")]
    if isolated:
        # A read-only checkout can provide the matching trusted OSDK binary.
        if not (BASE / "osdk/target/debug/cargo-osdk").is_file():
            tools = project / "target/host-tools"
            run(osdk + ["--target-dir", str(tools)])
            os.environ["PATH"] = str(tools / "debug") + os.pathsep + os.environ["PATH"]
    else:
        run(osdk)
    audit = [sys.executable, "-B", "audit.py", "--framework", str(BASE)]
    for dep in tomllib.loads((project / "Cargo.toml").read_text())["dependencies"]:
        if dep.startswith("ext-"):
            audit.extend(["--client", dep])
    run(audit)
    lock = project / BOOT / "Cargo.lock"
    # A replay may pin Cargo.lock before OSDK has generated the boot crate.
    if not lock.is_file() or not (lock.parent / "Cargo.toml").is_file():
        (project / STAGE).unlink(missing_ok=True)
        run(command(plan))
    shutil.copyfile(project / "Cargo.lock", lock)
    subprocess.run(
        [
            "cargo",
            "metadata",
            "--offline",
            "--format-version",
            "1",
            "--manifest-path",
            str(BOOT / "Cargo.toml"),
        ],
        cwd=project,
        stdout=subprocess.DEVNULL,
        check=True,
    )
    before = digest(lock)
    (project / STAGE).unlink(missing_ok=True)
    run(command(plan))
    need(digest(lock) == before, "boot lock drift")
    run(audit + ["--boot"])
    meta = json.loads(
        subprocess.check_output(
            [
                "cargo",
                "metadata",
                "--locked",
                "--format-version",
                "1",
                "--manifest-path",
                str(BOOT / "Cargo.toml"),
                "--features",
                command(plan)[-1],
            ],
            cwd=project,
        )
    )
    (package,) = [p["id"] for p in meta["packages"] if p["name"] == "aster-iot"]
    (enabled,) = [n["features"] for n in meta["resolve"]["nodes"] if n["id"] == package]
    # A resolved port selects one internal Cargo edge, never a user feature.
    internal = {"datagram-worker"} if "port.Datagram" in plan[2] else set()
    need(set(enabled) - {"default"} == {"assembled", *plan[1], *internal},
         "resolved Cargo feature mismatch")
    (app_id,) = [p["id"] for p in meta["packages"] if p["name"] == "iot-apps"]
    (app_flags,) = [n["features"] for n in meta["resolve"]["nodes"] if n["id"] == app_id]
    need(set(app_flags) == {"selected", *legacy_apps(plan[1], plan[2])},
         "resolved application feature mismatch")
    public = sorted(set(enabled) - internal)
    if hasattr(plan[2], "demand"):
        clients = sorted(
            pkg["name"] for pkg in meta["packages"] if pkg["name"].startswith("ext-")
        )
        need(
            clients == sorted(k for k in plan[2] if k.startswith("ext-")),
            "linked client closure mismatch",
        )
        need(
            ("udp" in enabled) == ("platform.nic@1" in plan[2]),
            "network feature mismatch",
        )
    shutil.copyfile(lock, profile / "boot.lock")
    elf = (
        project / {"x86_64": BUNDLE, "aarch64": STAGE, "riscv64": BUNDLE.with_suffix(".elf")}[arch]
    )
    image = {
        "x86_64": elf.with_suffix(".iso"),
        "aarch64": Path(str(elf) + ".qemu_bin"),
        "riscv64": elf,
    }[arch]
    if hasattr(plan[2], "demand"):
        symbols = subprocess.check_output(["nm", "-C", elf], text=True)
        network = [line for line in symbols.splitlines() if "aster_iot::net::" in line]
        need("udp" in enabled or not network, "unexpected network symbols")
        audit_data = dict(
            features=public, cargo_features=sorted(enabled), app_features=sorted(app_flags),
            clients=clients,
            network_symbols=network,
            selected=plan[2].demand["selected"],
            elf_sha256=digest(elf),
        )
        (project / "closure.json").write_text(json.dumps(audit_data, indent=2) + "\n")
    sizes = subprocess.check_output(["size", elf], text=True).splitlines()[1].split()[:3]
    report = dict(zip(("text", "data", "bss"), map(int, sizes)))
    for row in subprocess.check_output(["nm", elf], text=True).splitlines():
        fields = row.split()
        if len(fields) == 3 and fields[2] in ("iot_image", "iot_stacks", "iot_heap", "iot_limit"):
            report[fields[2]] = int(fields[0], 16)
    report["slack"] = report["iot_limit"] - sum(
        report[k] for k in ("iot_image", "iot_stacks", "iot_heap")
    )
    need(
        report["slack"] >= 0
        and report["iot_limit"] == int(plan[0]["resources.memory_budget"][:-3]) << 20,
        "linked budget mismatch",
    )
    report.update(
        features=public, cargo_features=sorted(enabled), app_features=sorted(app_flags),
        elf_sha256=digest(elf),
        image_sha256=digest(image),
        lock_sha256=before,
        image=str(image.relative_to(project)),
        rustc=subprocess.check_output(["rustc", "-V"], text=True, cwd=project).strip(),
    )
    text = json.dumps(report, indent=2)
    (project / "size.json").write_text(text + "\n")
    print(text, flush=True)
    return image
