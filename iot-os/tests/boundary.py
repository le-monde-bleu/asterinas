# SPDX-License-Identifier: MPL-2.0
"""Compile boundary probes in disposable copies, never in the boot workspace."""
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT))
sys.dont_write_bytecode = True
from audit import CLIENT, check_client


def compile_probe(folder, expected=None):
    p = subprocess.run(["cargo", "check", "--workspace", "--offline"], cwd=folder,
                       capture_output=True, text=True)
    if expected is None:
        p.check_returncode()
    elif not p.returncode or expected not in p.stderr:
        raise SystemExit(f"Expected {expected}: {p.stderr}")


with tempfile.TemporaryDirectory() as tmp:
    work = Path(tmp)
    for folder in ("contracts","components"):
        shutil.copytree(ROOT/folder,work/folder)
    shutil.copytree(ROOT / "crates", work / "crates")
    (work/"applications").mkdir()
    for file in ("compat.rs", "session.rs"):
        shutil.copyfile(ROOT/"applications"/file,work/"applications"/file)
    for name in ("monitor", "actuator", "gateway"):
        dest=work/"applications"/name/"app/src"
        dest.mkdir(parents=True)
        shutil.copyfile(ROOT/"applications"/name/"app/src/lib.rs",dest/"lib.rs")
    (work / "Cargo.toml").write_text("""[workspace]
resolver = "2"
members = ["crates/*"]
[workspace.package]
edition = "2024"
[workspace.lints.rust]
unsafe_code = "forbid"
""")
    compile_probe(work)
    print("PASS isolated workspace")
    for name, path in CLIENT.items():
        lib = work / ("applications/compat.rs" if name=="iot-apps" else path.relative_to(ROOT) / "src/lib.rs")
        original = lib.read_text()
        for code, error in [
            ("use ostd::arch::serial::SERIAL_PORT;", "E0433"),
            ("use aster_iot::assembly::Pool;", "E0433"),
            ("pub unsafe fn bypass() {}", "declaration of an `unsafe` function"),
        ]:
            lib.write_text(original + "\n" + code + "\n")
            compile_probe(work, error)
            print("BLOCK", name, code, error)
            lib.write_text(original)

meta = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--offline", "--format-version", "1"], cwd=ROOT))
for package in meta["packages"]:
    name = package["name"]
    if name not in CLIENT:
        continue
    check_client(package, name)
    for label, mutation in [
        ("optional alias", {"dependencies": package["dependencies"] + [
            dict(name="ostd", optional=True, rename="helper")]}),
        ("build script", {"targets": package["targets"] + [{"kind": ["custom-build"]}]}),
        ("build dependency", {"dependencies": package["dependencies"] + [
            dict(name="ostd", kind="build")]}),
    ]:
        try:
            check_client(package | mutation, name)
        except SystemExit as err:
            print("BLOCK metadata", name, label, err)
        else:
            raise SystemExit(f"Accepted {name} {label}")
