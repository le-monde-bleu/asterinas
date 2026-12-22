# SPDX-License-Identifier: MPL-2.0
"""Maintainer matrix. Copies use the CLI, warm OSDK builds stay in private test directories."""
import sys, os, json, shutil, subprocess, tempfile, hashlib
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
from m2_public import run

arch = sys.argv[1]
root = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(root / "tools"), str(root)]
import extensions as sdk

sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1", CARGO_BUILD_JOBS="3")
import board

p = Path(arch).resolve()
p.mkdir(exist_ok=True)
out = p.parent / "records" / arch
tool = root / "tools/iot-build"


def serial(role, rec, medium, vectors):
    board.OUT = rec
    b = board.Board("kernel")
    trace = []
    try:
        b.marker(b"IOT READY " + role.encode())

        def test(request, expected):
            got = b.batch(request)
            assert got == [expected], (request, expected, got)
            trace.append([request.hex(), expected.hex()])

        if role == "gateway":
            test(bytes(32), b"bad")
            for v in vectors["values"]:
                test(board.request(v), board.response(v))
        else:
            for kind, v, y in vectors["cases"]:
                test(
                    board.message(kind, v),
                    b"bad" if y == "bad" else board.message(y) if y else b"",
                )
        b.proc.stdin.write(bytes([0]))
        b.marker(b"IOT DONE")
        assert b.proc.wait(timeout=30) == board.SUCCESS
        (rec / "qemu.json").write_text(json.dumps(board.QEMU) + "\n")
        (rec / "frames.json").write_text(json.dumps(trace, indent=2) + "\n")
    finally:
        if b.proc.poll() is None:
            b.proc.kill()
            b.proc.wait()
        (rec / "run.uart").write_bytes(b.log)
    print("PASS", arch, rec.name, flush=True)


def test(name):
    product = name.startswith("product-")
    case = name.removeprefix("product-")
    role = case.removeprefix("legacy-")
    if case in ("offset", "pruned", "renamed"):
        role = "window"
    legacy = case.startswith("legacy-")
    rec = out / name
    rec.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory() as tmp:
        app = Path(tmp) / role
        flags = (
            ["--template", role]
            if role in ("thread", "event", "udp")
            else ["--example", role]
        )
        if role == "custom":
            flags = []
        if role in ("standard-service", "external-service"):
            from m3_fixture import thread_service

            thread_service(app, role == "external-service")
        elif role == "window":
            shutil.copytree(
                root / "applications/window",
                app,
                ignore=shutil.ignore_patterns("target"),
            )
        else:
            subprocess.run([sys.executable, "-B", tool, "new", app, *flags], check=True)
        cfg = app / ("product.toml" if product and role != "window" else "system.toml")
        text = cfg.read_text().replace('platform = "riscv64"', f'platform = "{arch}"')
        if role == "custom":
            shutil.copyfile(
                root / "tests/fixtures/m2_mapper.rs", app / "components/my_events/src/lib.rs"
            )
        if legacy:
            text = text.replace('logic = "my_app"', "").split("[components.my_app]")[0]
        if case == "offset":
            text += '\n[bindings]\n"sensor.read@1" = "offset-sensor"\n'
        if case == "renamed":
            text = text.replace('name = "window"', 'name = "arbitrary_name"')
        if case == "pruned":
            from m3_fixture import unused

            text += unused(app)
        cfg.write_text(text)
        snap = sdk.inspect(cfg)
        profile = sdk.assemble(p, snap)
        shutil.copyfile(cfg, rec / "system.toml")
        vectors = (
            json.loads((app / "vectors.json").read_text())
            if (app / "vectors.json").exists()
            else {
                "expected": {"event": [4, 6], "thread": [5, 7], "custom": [26, 46]}.get(
                    role
                )
            }
        )
        if case == "offset":
            vectors["expected"] = vectors["offset"]
        if product:
            shutil.copyfile(app / "app.toml", rec / "app.toml")
    lock = p / sdk.project.BOOT / "Cargo.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    lock.write_text(
        (root / "results/p13/developer" / arch / "temperature/boot.lock").read_text()
    )
    image = sdk.project.build(p, snap[1], profile, isolated=True)
    sdk.fingerprints(p)
    for f in ("size.json", "clients.json", "extensions.json"):
        shutil.copyfile(p / f, rec / f)
    for f in ("plan.json", "recipe.rs"):
        shutil.copyfile(profile / f, rec / f)
    if product:
        for f in ("bindings.json", "inputs.json", "closure.json"):
            shutil.copyfile(p / f, rec / f)
    if role in ("monitor", "actuator", "gateway"):
        assert ("port.Logic" in snap[1][2]) != legacy
        medium = rec / ("kernel" + board.EXT)
        shutil.copyfile(image, medium)
        try:
            serial(role, rec, medium, vectors)
        finally:
            medium.unlink()
    else:
        run(image, role, arch, rec, vectors)
    uart = (rec / "run.uart").read_bytes()
    assert (b"IOT PRODUCT" in uart) == product and (
        b"IOT SAFE" in uart
    ) != product, name
    if product:
        assert b"IOT ORDER" not in uart and b"IOT IRQ" not in uart


for case in (
    sys.argv[2:]
    or "monitor legacy-monitor actuator legacy-actuator gateway legacy-gateway temperature industrial-gateway event thread udp custom".split()
):
    test(case)
