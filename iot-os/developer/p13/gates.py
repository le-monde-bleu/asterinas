# SPDX-License-Identifier: MPL-2.0
from pathlib import Path
import tempfile, subprocess, sys, tomllib
from create import create, write_config, PROFILES

tool = Path(sys.argv[1]).resolve()


def cli(action, path):
    return subprocess.run(
        [sys.executable, "-B", tool, action, path], text=True, capture_output=True
    )


def negative(base, case, section, key, value, reason):
    path = create(tool, base / case, "riscv64", case)
    obj = tomllib.loads(path.read_text())
    cfg = {k: v for k, v in obj.items() if k != "components"}
    for name, spec in obj.get("components", {}).items():
        cfg["components." + name] = spec
    cfg[section][key] = value
    write_config(path, cfg)
    result = cli("check", path)
    assert result.returncode and reason in result.stderr, (key, result.stderr)
    print("BLOCK", case, key, result.stderr.strip())


with tempfile.TemporaryDirectory() as tmp:
    base = Path(tmp)
    negative(base, "temperature", "devices", "sensor", False, "period requires event sensor")
    negative(base, "industry", "devices", "network", "none", "devices.network")
    negative(base, "extensions", "execution", "handler", "my_task", "incompatible binding")
    negative(base, "S1", "application", "worker", "other", "worker requires UDP")
    negative(base, "S5", "memory", "placement_provider", "my_memory", "requires Gateway")
    negative(base, "S3", "memory", "classes", "small", "requires slab")
    negative(base, "S6", "scheduler", "capacity", 9, "scheduler.capacity")
    negative(base, "cooperative", "execution", "period_ticks", 1, "period requires event sensor")
    negative(base, "standard", "execution", "inputs", [-1], "u32")
    negative(base, "quantum", "scheduler", "hooks", "unknown", "unknown provider")
for case in [
    *PROFILES,
    "temperature",
    "industry",
    "extensions",
    "custom",
    "switch",
    "cooperative",
    "quantum",
    "standard",
]:
    with tempfile.TemporaryDirectory() as tmp:
        cfg = create(tool, Path(tmp) / case, "x86_64", case)
        result = cli("generate", cfg)
        assert result.returncode == 0, result.stderr
        export = Path(result.stdout.strip())
        print(
            "GENERATED",
            case,
            (export / "target/iot-profile.rs").read_text().split("fn start()")[1].splitlines()[0],
        )
