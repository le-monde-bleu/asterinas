# SPDX-License-Identifier: MPL-2.0
"""Generate an isolated OSDK workspace and report the linked reservation."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

from assembly import ROOT, command, emit, need, serialize

BASE = ROOT.parent
STAGE = Path("target/osdk/aster-iot-osdk-bin.elf")
BUNDLE = Path("target/osdk/aster-iot/aster-iot-osdk-bin")
BOOT = Path("target/osdk/aster-iot-run-base")


def digest(file):
    return hashlib.sha256(file.read_bytes()).hexdigest()


def inputs():
    for pattern in (
        "Cargo.toml",
        "Cargo.lock",
        "OSDK.toml",
        "budget.ld",
        "src/**/*.rs",
        "crates/*/Cargo.toml",
        "crates/*/src/**/*.rs",
        "tests/*.rs",
        "tools/*.py",
        "tools/iot-build",
        "tools/component.toml",
        "audit.py",
        "board.py",
    ):
        yield from ROOT.glob(pattern)


def generate(project, plan):
    d, flags, _ = plan
    hashes = {}
    for source in sorted(inputs()):
        rel = source.relative_to(ROOT)
        hashes[str(rel)] = digest(source)
        target = project / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        if rel == Path("Cargo.toml"):
            text = source.read_text().replace('"../ostd"', json.dumps((BASE / "ostd").as_posix()))
            defaults = json.dumps(["assembled", *flags])
            target.write_text(text.replace("[features]", f"[features]\ndefault = {defaults}"))
        elif rel == Path("budget.ld"):
            limit = int(d["resources.memory_budget"][:-3]) << 20
            target.write_text(source.read_text().replace("8388608", str(limit)))
        elif rel == Path("audit.py"):
            target.write_text(source.read_text().replace("ROOT.parent /", f"Path({str(BASE)!r}) /"))
        elif rel.parts[0] != "tools":
            shutil.copyfile(source, target)
    shutil.copyfile(BASE / "rust-toolchain.toml", project / "rust-toolchain.toml")
    version = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True)
    profile = emit(plan, project)
    meta = {
        "revision": version.stdout.strip() if not version.returncode else "source archive",
        "sources": hashes,
        "command": command(plan),
        "stack_pages": 128,
    }
    (project / "inputs.json").write_text(json.dumps(meta, indent=2) + "\n")
    shutil.copyfile(profile / "system.toml", project / "system.toml")
    return profile


def build(project, plan, profile, *, isolated=False):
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
    run([sys.executable, "-B", "audit.py"])
    lock = project / BOOT / "Cargo.lock"
    if not lock.exists():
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
    run([sys.executable, "-B", "audit.py", "--boot"])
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
    need(set(enabled) - {"default"} == {"assembled", *plan[1]}, "resolved Cargo feature mismatch")
    shutil.copyfile(lock, profile / "boot.lock")
    elf = (
        project / {"x86_64": BUNDLE, "aarch64": STAGE, "riscv64": BUNDLE.with_suffix(".elf")}[arch]
    )
    image = {
        "x86_64": elf.with_suffix(".iso"),
        "aarch64": Path(str(elf) + ".qemu_bin"),
        "riscv64": elf,
    }[arch]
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
        features=sorted(enabled),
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


def execute(path, plan, action):
    d = plan[0]
    key = hashlib.sha256(serialize(d).encode()).hexdigest()[:16]
    project = path.parent / "target/iot-build" / d["system.platform"] / key
    project.mkdir(parents=True, exist_ok=True)
    print(project, flush=True)
    with (project / ".lock").open("a") as guard:
        if os.name == "posix":
            import fcntl

            fcntl.flock(guard, fcntl.LOCK_EX)
        (project / "size.json").unlink(missing_ok=True)
        profile = generate(project, plan)
        if action == "generate":
            return
        image = build(project, plan, profile)
        if action == "run":
            sys.path.insert(0, str(ROOT))
            import board

            qemu = list(board.QEMU)
            if "udp" in plan[1]:
                i = qemu.index("-nic")
                qemu[i : i + 2] = ["-netdev", "user,id=n", "-device", board.NIC]
            status = subprocess.call(qemu + ["-kernel" if board.PCI else "-cdrom", image])
            need(status == board.SUCCESS, f"QEMU exited {status}")
