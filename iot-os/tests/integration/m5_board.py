# SPDX-License-Identifier: MPL-2.0
"""Build the same workload with independent memory providers and validate real I/O."""
import json, os, shutil, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
from m2_public import run

root = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(root / "tools"), str(root)]
import extensions as sdk
from m3_fixture import thread_service

assert __debug__
arch = sys.argv[1]
sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1", CARGO_BUILD_JOBS="3")
import board

p = Path(arch).resolve()
p.mkdir(exist_ok=True)
base = Path(os.environ.get("IOT_MEMORY_RECORDS",p.parent/"records")) / "m5" / arch
review = root / "critical/approval.json"


def gateway(image, rec, vectors):
    board.OUT = rec
    medium = rec / ("kernel" + board.EXT)
    shutil.copyfile(image, medium)
    b = board.Board("kernel")
    try:
        (rec / "qemu.json").write_text(json.dumps(board.QEMU))
        b.marker(b"IOT READY gateway")
        frames = []
        for values in [[], *[[v] for v in vectors["values"]], vectors["values"][:3]]:
            inputs = [board.request(v) for v in values] or [bytes(32)]
            outputs = [board.response(v) for v in values] or [b"bad"]
            assert b.batch(*inputs) == outputs
            frames.append([[x.hex() for x in a] for a in [inputs, outputs]])
        b.proc.stdin.write(bytes([0]))
        b.marker(b"IOT DONE")
        assert b.proc.wait(timeout=30) == board.SUCCESS
        (rec / "frames.json").write_text(json.dumps(frames, indent=2))
    finally:
        if b.proc.poll() is None:
            b.proc.kill()
            b.proc.wait()
        (rec / "run.uart").write_bytes(b.log)
        medium.unlink()


def abort(image, rec):
    cmd = board.QEMU + ["-kernel" if board.PCI else "-cdrom", str(image)]
    (rec / "qemu.json").write_text(json.dumps(cmd))
    proc = subprocess.Popen(
        cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT
    )
    try:
        log = proc.communicate(timeout=90)[0]
    except subprocess.TimeoutExpired:
        proc.kill()
        log = proc.communicate()[0]
    (rec / "run.uart").write_bytes(log)
    (rec / "exit.txt").write_text(str(proc.returncode))
    assert (
        b"M5 INJECT" in log
        and b"IOT DONE" not in log
        and b"allocation unexpectedly" not in log
    )
    assert proc.returncode != -9, "host timeout is not evidence of OSTD abort"
    assert b"Heap allocation error" in log.split(b"M5 INJECT")[-1], log[-600:]



def test(name):
    role, pool, heap = name.split("-")
    rec = base / name
    rec.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp) / role
        if role == "service":
            thread_service(app, False)
        else:
            shutil.copytree(
                root / "applications/gateway",
                app,
                ignore=shutil.ignore_patterns("target"),
            )
        text = (app / "product.toml").read_text().replace('"riscv64"', f'"{arch}"')
        if pool != "old" or heap != "old":
            text += "\n[modules]\n"
        if pool != "old":
            text += f'pool = "mem.{pool}"\n'
        if heap != "old":
            text += f'global_heap = "mem.{heap}"\n'
        if role == "joint":
            text += 'scheduler = "rt.edf"\ncontroller = "rt.tiered"\ntask_record = "rt.split"\n'
        cfg = app / "system.toml"
        cfg.write_text(text)
        snap = sdk.inspect(cfg, review)
        if role in ("probe", "abort"):
            snap = sdk.instrument(snap, "mem-" + role)
        profile = sdk.assemble(p, snap)
        vectors = json.loads((app / "vectors.json").read_text())
        for f in ("app.toml", "system.toml"):
            shutil.copyfile(app / f, rec / f)
    lock = p / sdk.project.BOOT / "Cargo.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    lock.write_text(
        (root / "results/p13/developer" / arch / "temperature/boot.lock").read_text()
    )
    image = sdk.project.build(p, snap[1], profile, isolated=True)
    sdk.fingerprints(p)
    for f in (
        "bindings.json",
        "inputs.json",
        "closure.json",
        "size.json",
        "clients.json",
        "extensions.json",
    ):
        shutil.copyfile(p / f, rec / f)
    for f in ("recipe.rs", "plan.json"):
        shutil.copyfile(profile / f, rec / f)
    elf = (
        p
        / {
            "x86_64": sdk.project.BUNDLE,
            "aarch64": sdk.project.STAGE,
            "riscv64": sdk.project.BUNDLE.with_suffix(".elf"),
        }[arch]
    )
    symbols = subprocess.check_output(["nm", "-C", elf], text=True)
    (rec / "symbols.txt").write_text(
        "\n".join(
            s
            for s in symbols.splitlines()
            if any(
                k in s
                for k in (
                    "ext_mem_",
                    "__GLOBAL_HEAP_ALLOCATOR_REF",
                    "__global_heap_slot_info_from_layout",
                    "aster_iot::memory::",
                    "aster_iot::heap::GLOBAL",
                )
            )
        )
        + "\n"
    )
    if role == "abort":
        abort(image, rec)
    elif role == "service":
        run(image, role, arch, rec, vectors)
    else:
        gateway(image, rec, vectors)
    print("M5 PASS", arch, name, flush=True)


for name in (
    sys.argv[2:]
    or (
        "probe-binary-slabs probe-binary-pages gateway-old-old gateway-bits-old gateway-old-slabs "
        "gateway-bits-pages gateway-bits-slabs gateway-binary-pages gateway-binary-slabs "
        "service-old-old service-bits-pages service-bits-slabs service-binary-pages service-binary-slabs "
        "joint-binary-slabs abort-bits-pages"
    ).split()
):
    test(name)
