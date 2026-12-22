# SPDX-License-Identifier: MPL-2.0
"""Use only exported project files and iot-build on the developer side."""
import hashlib, json, shutil, subprocess, sys, tempfile
from pathlib import Path
import sys
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))

assert __debug__
tool = Path(sys.argv[1]).resolve()


def cli(*args, error=None):
    run = subprocess.run(
        [sys.executable, "-B", tool, *args], capture_output=True, text=True
    )
    if error:
        assert run.returncode and error in run.stderr, run.stderr
        print("BLOCK", error)
    else:
        assert run.returncode == 0, run.stderr
    return run.stdout.strip()


with tempfile.TemporaryDirectory() as tmp:
    base = Path(tmp)
    for (
        name
    ) in "temperature industrial-gateway monitor actuator gateway event thread udp custom".split():
        app = base / name
        args = (
            []
            if name == "custom"
            else [
                "--template" if name in ("event", "thread", "udp") else "--example",
                name,
            ]
        )
        cli("new", app, *args)
        if name == "custom":
            shutil.copyfile(
                Path(__file__).resolve().parents[1] / "fixtures/m2_mapper.rs",
                app / "components/my_events/src/lib.rs",
            )
        cfg = app / "system.toml"
        subprocess.run(
            ["cargo", "check", "--workspace", "--offline", "--locked"],
            cwd=app,
            check=True,
        )
        cli("check", cfg)
        graph = cli("graph", cfg)
        exported = Path(cli("generate", cfg))
        meta = json.loads((exported / "extensions.json").read_text())
        assert (
            meta["clients"]["app"]
            == hashlib.sha256((app / "app/src/lib.rs").read_text().encode()).hexdigest()
        )
        if name == "custom":
            assert "port.Map -> ext-events" in graph
        if name in ("monitor", "actuator", "gateway"):
            assert "port.Logic -> ext-app" in graph
            desc = app / "app/component.toml"
            original = desc.read_text()
            desc.write_text(original.replace('kind = "' + name + '"', 'kind = "app"'))
            cli("check", cfg, error="incompatible binding")
            desc.write_text(original)
            raw = cfg.read_text()
            cfg.write_text(raw.replace('logic = "my_app"', 'logic = "builtin"'))
            cli("check", cfg, error="logic requires")
            cfg.write_text(raw)
        print("PASS workspace + CLI", name)
    cli("new", base / "bad", "--template", "kernel", error="invalid choice")
    cli("check", cfg, "--template", "udp", error="require new")
    print("PASS M2 HOST")
