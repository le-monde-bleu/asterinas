# SPDX-License-Identifier: MPL-2.0
"""Deployment rejection and linear-grant compile tests."""
import json, shutil, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
root = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(root / "tools"))
import extensions as sdk
from m3_fixture import thread_service
from assembly import rust


def block(why, path):
    try:
        sdk.inspect(cfg, path)
    except ValueError as e:
        assert why in str(e), (why, e)
        print("BLOCK", e)
    else:
        raise AssertionError(why)


with tempfile.TemporaryDirectory() as tmp:
    t = Path(tmp).resolve()
    src = t / "deploy"
    from library import export_review

    export_review(root, src)
    app = t / "app"
    shutil.copytree(
        root / "applications/gateway", app, ignore=shutil.ignore_patterns("target")
    )
    cfg = app / "binary.toml"
    original = cfg.read_text()
    review = src / "approval.json"
    block("--review", None)
    shutil.copyfile(review, app / "local.json")
    block("external", app / "local.json")
    for value, why in [
        ("mem.unknown", "missing"),
        ("mem.bits", "role"),
        ("mem.../x", "identifier"),
    ]:
        cfg.write_text(original.replace("mem.slabs", value))
        block(why, review)
    cfg.write_text(original + '\n[bindings]\n"heap.global@1"="slab"\n')
    block("conflict", review)
    cfg.write_text(original)
    folder = src / "memory/slabs"
    file = folder / "component.toml"
    body = file.read_text()
    for v in ["[32,16]", "[64,64]", "[8]", "[24]", "[4096]", "[true]"]:
        file.write_text(body.split("classes=")[0] + "classes=" + v + "\n")
        block("slab classes", review)
    file.write_text(body.replace("boot-irq", "pool-locked"))
    block("contract", review)
    file.write_text(body)
    bad = folder / "build.rs"
    bad.write_text("fn main(){}")
    block("unexpected", review)
    bad.unlink()
    bad = folder / "src/lib.rs"
    lib = bad.read_text()
    bad.write_text(lib + "// revision\n")
    block("approval mismatch", review)
    bad.write_text(lib)
    for name in ("bits", "binary"):
        _, plan, _ = sdk.inspect(app / (name + ".toml"), review)
        assert "SLOT_CLASSES" in rust(plan) and "heap-slab" not in plan[1]
    cfg = t / "service/system.toml"
    thread_service(cfg.parent, False)
    cfg.write_text(
        (cfg.parent / "product.toml").read_text()
        + '\n[modules]\npool="mem.bits"\nglobal_heap="mem.pages"\n'
    )
    _, plan, _ = sdk.inspect(cfg, review)
    assert "type PoolBackend" in rust(plan) and "type Classes =" not in rust(plan)
    app = t / "window"
    shutil.copytree(
        root / "applications/window", app, ignore=shutil.ignore_patterns("target")
    )
    cfg = app / "system.toml"
    cfg.write_text(
        (app / "product.toml").read_text() + '\n[modules]\npool="mem.bits"\n'
    )
    block("unused pool", review)
    # Reuse the actual core storage grant; no illegal memory access is executed.
    if "--compile" in sys.argv:
        fixture = t / "linear.rs"
        fixture.write_text(
            f'#[path="{(root/"runtime/core/assembly.rs").as_posix()}"] mod assembly;\n'
            "fn bad(p:&mut assembly::Pool,b:assembly::Block){let _=p.release(b);let _=p.release(b);}"
        )
        run = subprocess.run(
            ["rustc", "--edition=2024", "--crate-type=lib", fixture, "--out-dir", t],
            capture_output=True,
            text=True,
        )
        assert (
            run.returncode
            and "error[E0382]" in run.stderr
            and "moved value" in run.stderr
        ), run.stderr
        print(run.stderr.split("error: aborting")[0].strip())
print("PASS M5 HOST")
