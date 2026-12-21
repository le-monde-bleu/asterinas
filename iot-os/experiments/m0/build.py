# SPDX-License-Identifier: MPL-2.0
"""Run in a disposable P13 archive, one process per architecture."""
import hashlib, json, os, shutil, subprocess, sys, tempfile, tomllib
from pathlib import Path

here = Path(__file__).resolve().parent
root = here.parents[1]
base = root.parent
sys.path[:0] = [str(root / "tools"), str(root / "developer/p13")]
import create, extensions as sdk
from assembly import command
from project import BOOT, BUNDLE, STAGE, digest, manifest

arch = sys.argv[1]
p = base / arch
p.mkdir(exist_ok=True)
old = root / "results/p13/developer" / arch / "temperature"
out = base / "records" / arch
out.mkdir(parents=True, exist_ok=True)
os.environ.update(
    IOT_ARCH=arch,
    OSDK_LOCAL_DEV="1",
    OSTD_TASK_STACK_SIZE_IN_PAGES="128",
    CARGO_INCREMENTAL="0",
    CARGO_PROFILE_DEV_DEBUG="0",
    CARGO_BUILD_JOBS="3",
    CARGO_NET_OFFLINE="true",
    PATH=str(base / "osdk/target/debug") + ":" + os.environ["PATH"],
)
os.environ.pop("CARGO_TARGET_DIR", None)
assert (base / "osdk/target/debug/cargo-osdk").exists()
sys.path.append(str(root))
import board


def read(*args):
    return subprocess.check_output(args, cwd=p, text=True).strip()


def symbols(elf):
    # Only count disjoint named text ranges. Leave aliases, padding and data unassigned.
    costs = dict(ostd=0, osdk=0, app=0, kernel=0)
    end = 0
    for row in read("nm", "-nSC", elf).splitlines():
        f = row.split(None, 3)
        if len(f) != 4 or f[2] not in ("t", "T"):
            continue
        start, n = int(f[0], 16), int(f[1], 16)
        if start < end:
            continue
        end = start + n
        for prefix, key in [
            ("ostd::", "ostd"),
            ("aster_iot_osdk_bin::", "osdk"),
            ("osdk_", "osdk"),
            ("ext_app::", "app"),
            ("aster_iot::", "kernel"),
        ]:
            if f[3].startswith(prefix):
                costs[key] += n
                break
    return costs


def build(case):
    extra = case in ("sched", "bank")
    check = case.endswith("+")
    rec = out / case
    rec.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=base) as tmp:
        cfg = create.create(
            root / "tools/iot-build", Path(tmp) / "temperature", arch, "temperature"
        )
        assert cfg.read_text() == (old / "system.toml").read_text()
        if not check:
            cfg.write_text(cfg.read_text().replace("check = true", "check = false"))
        if case.startswith(("B2", "F2")):
            shutil.copyfile(here / "empty.rs", cfg.parent / "app/src/lib.rs")
        snap = sdk.inspect(cfg)
        profile = sdk.assemble(p, snap)
        for f in ("recipe.rs", "plan.json", "system.toml"):
            shutil.copyfile(profile / f, rec / f)
        shutil.copyfile(p / "extensions.json", rec / "extensions.json")
    lib = p / "src/lib.rs"
    if extra:
        assert arch == "x86_64"
        crate = p / "crates" / case
        (crate / "src").mkdir(parents=True, exist_ok=True)
        (crate / "Cargo.toml").write_text(manifest(case, None))
        shutil.copyfile(here / (case + ".rs"), crate / "src/lib.rs")
        cargo = p / "Cargo.toml"
        cargo.write_text(
            cargo.read_text() + f'\n[dependencies.{case}]\npath = "crates/{case}"\n'
        )
        shutil.copyfile(here / (case + "_main.rs"), lib)
    elif case == "default":
        shutil.copyfile(here / "default.rs", lib)
    else:
        src = lib.read_text()
        lib.write_text(
            src[: src.index("#[ostd::main]")]
            + f"const LEVEL: usize = {case[1]};\n"
            + (here / "entry.rs").read_text()
            + "\n"
            + src[src.index("static WAIT:") :]
        )
        heap = p / "src/platform/ostd/heap.rs"
        heap.write_text(
            heap.read_text()
            .replace("probe::verify", "probe::report")
            .replace("probe::freed()", "probe::freed(size)")
        )
        shutil.copyfile(here / "metrics.rs", p / "tests/heap_probe.rs")
    if case.startswith("F"):
        dep = base / "osdk/deps/frame-allocator"
        with (p / "Cargo.toml").open("a") as f:
            f.write(f'\n[dependencies.osdk-frame-allocator]\npath = "{dep}"\n')
        src = lib.read_text().replace("fn main() {", "fn main() { begin();")
        src = src.replace("fn run() {", "fn run() { sample();")
        src = src.replace("fn on_tick() {", "fn on_tick() { sample();")
        src = src.replace("fn done() {", "fn done() { end();")
        lib.write_text(src + "\n" + (here / "frames.rs").read_text())
    lock = p / BOOT / "Cargo.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    seed = (old / "boot.lock").read_text()
    lock.write_text(seed)
    if (lock.parent / "src/main.rs").exists():
        (lock.parent / "src/main.rs").touch()
    (p / STAGE).unlink(missing_ok=True)
    cmd = command(snap[1])
    subprocess.run(cmd, cwd=p, check=True)
    actual = tomllib.loads(lock.read_text())
    if extra:
        actual["package"].remove(dict(name=case, version="0.1.0"))
        next(x for x in actual["package"] if x["name"] == "aster-iot")[
            "dependencies"
        ].remove(case)
    if case.startswith("F"):
        next(x for x in actual["package"] if x["name"] == "aster-iot")[
            "dependencies"
        ].remove("osdk-frame-allocator")
    assert actual == tomllib.loads(seed), "boot lock drift"
    elf = (
        p
        / {"x86_64": BUNDLE, "aarch64": STAGE, "riscv64": BUNDLE.with_suffix(".elf")}[
            arch
        ]
    )
    image = elf if arch == "riscv64" else Path(str(elf) + board.EXT)
    target = p / (case + board.EXT)
    shutil.copyfile(image, target)
    data = dict(
        zip(
            ("text", "data", "bss"),
            map(int, read("size", elf).splitlines()[1].split()[:3]),
        )
    )
    for row in read("nm", elf).splitlines():
        f = row.split()
        if len(f) == 3 and f[2].startswith("iot_"):
            data[f[2]] = int(f[0], 16)
    data["slack"] = (
        data["iot_limit"] - data["iot_image"] - data["iot_stacks"] - data["iot_heap"]
    )
    assert data["iot_limit"] == 8388608 and data["slack"] >= 0
    data.update(
        named_text=symbols(elf),
        command=cmd,
        rustc=read("rustc", "-V"),
        qemu=board.QEMU,
        version=read(board.QEMU[0], "--version").splitlines()[0],
        lock=digest(lock),
        entry=digest(lib),
        elf=digest(elf),
        image=digest(image),
        media=image.stat().st_size,
        elf_bytes=elf.stat().st_size,
        stack_pages=128,
    )
    (rec / "build.json").write_text(json.dumps(data, indent=2) + "\n")
    print("BUILT", arch, case, data["iot_image"], flush=True)


for name in sys.argv[2:] or [f"B{i}{flag}" for flag in ("", "+") for i in range(4)]:
    build(name)
