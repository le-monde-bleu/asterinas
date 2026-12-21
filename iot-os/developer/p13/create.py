# SPDX-License-Identifier: MPL-2.0
"""Make a new developer project using only the public CLI and the API snapshot."""
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tomllib

HERE = Path(__file__).resolve().parent
PROFILES = {
    "S1": ("monitor", "fifo", "event", "default"),
    "S2": ("monitor", "priority", "thread", "slab"),
    "S3": ("actuator", "fifo", "event", "pages"),
    "S4": ("actuator", "multilevel", "thread", "slab"),
    "S5": ("gateway", "priority", "thread", "slab"),
    "S6": ("gateway", "multilevel", "thread", "slab"),
    "S7": ("udp", "fifo", "thread", "slab"),
    "S8": ("mixed", "priority", "thread", "slab"),
}


def write_config(path, tables):
    text = ""
    for key, table in tables.items():
        if not table:
            continue
        text += f"[{key}]\n"
        for field, value in table.items():
            text += f"{field} = {json.dumps(value)}\n"
    path.write_text(text)


def create(tool, path, arch, case):
    path = path.resolve()
    cfg = path / "system.toml"
    if case in ("temperature", "industry"):
        sample = "temperature" if case == "temperature" else "industrial-gateway"
        subprocess.run(
            [sys.executable, "-B", tool, "new", path, "--example", sample], check=True
        )
        cfg.write_text(
            cfg.read_text().replace('platform = "riscv64"', f'platform = "{arch}"')
        )
        subprocess.run(
            [sys.executable, "-B", tool, "check", cfg],
            check=True,
            stdout=subprocess.DEVNULL,
        )
        return cfg
    basic = case in PROFILES
    if basic:
        path.mkdir()
    else:
        subprocess.run([sys.executable, "-B", tool, "new", path], check=True)
    catalog = {}
    if not basic:
        for name, item in tomllib.loads(cfg.read_text())["components"].items():
            catalog["components." + name] = item
        for role, source, kind in [
            ("selector", "selector", "selector"),
            ("events", "handler", "handler"),
            ("service", "filter", "service"),
            ("memory", "placement", "placement"),
            ("task", "task", "task"),
        ]:
            folder = path / "components" / ("my_" + role)
            shutil.copyfile(HERE / (source + ".rs"), folder / "src/lib.rs")
            write_config(
                folder / "component.toml",
                {
                    "component": dict(
                        name="my_" + role, kind=kind, implementation="Plugin"
                    )
                },
            )
        app = case if case == "switch" else "probe"
        if case in ("quantum", "cooperative"):
            app = "slice"
        shutil.copyfile(HERE / (app + ".rs"), path / "app/src/lib.rs")
        if case == "quantum":
            folder = path / "components/timeslice"
            (folder / "src").mkdir(parents=True)
            shutil.copyfile(HERE / "hooks.rs", folder / "src/lib.rs")
            write_config(
                folder / "component.toml",
                {
                    "component": dict(
                        name="timeslice", kind="hooks", implementation="Plugin"
                    )
                },
            )
            (folder / "Cargo.toml").write_text(
                (path / "components/my_task/Cargo.toml")
                .read_text()
                .replace("ext-task", "ext-timeslice")
            )
            ws = tomllib.loads((path / "Cargo.toml").read_text())
            ws["workspace"]["members"].append("components/timeslice")
            write_config(path / "Cargo.toml", ws)
            with (path / "Cargo.lock").open("a") as f:
                f.write(
                    '\n[[package]]\nname="ext-timeslice"\nversion="0.1.0"\ndependencies=["iot-api"]\n'
                )
            catalog["components.timeslice"] = dict(path="components/timeslice")
    if basic or case == "custom":
        app, policy, model, heap = PROFILES[case if basic else "S6"]
        d = dict(
            system=dict(version=1, name=case, platform=arch),
            application=dict(package=app),
            scheduler=dict(policy=policy),
            execution=dict(model=model),
            memory=dict(heap=heap),
            devices=dict(uart="uart0"),
        )
        if app in ("udp", "mixed"):
            d["devices"]["network"] = "ne2000"
        if case == "S5":
            d["memory"]["placement"] = "buddy"
        if case in ("S6", "custom"):
            d["memory"].update(placement="best-fit", check=True)
        if case == "custom":
            d["memory"]["placement_provider"] = "my_memory"
        if case == "S8":
            d["execution"]["workers"] = 2
            d["network"] = dict(queue="reserved", admission="segmented")
    else:
        d = dict(
            system=dict(version=2, name=case, platform=arch),
            application=dict(package="my_app"),
            scheduler=dict(policy="custom"),
            execution=dict(model="event"),
            memory=dict(heap="slab", check=True),
            devices=dict(sensor=True),
        )
        if case in ("quantum", "cooperative", "switch"):
            d["execution"].update(
                model="thread", ranks=[2, 1], entries=["main", "main"]
            )
            if case in ("quantum", "cooperative"):
                # Use the same FIFO tie-breaker in both images. Highest could
                # immediately reselect the interrupted thread after a tick.
                shutil.copyfile(
                    HERE / "fifo.rs", path / "components/my_selector/src/lib.rs"
                )
                d["scheduler"].update(selector="my_selector", hooks="builtin")
            if case == "quantum":
                d["scheduler"]["hooks"] = "timeslice"
        else:
            d["execution"].update(
                inputs=[6, 13], entries=["idle", "main", "idle"], ranks=[3, 2, 1]
            )
            if case == "extensions":
                d["scheduler"].update(selector="my_selector", hooks="builtin")
                d["memory"]["placement"] = "my_memory"
                d["task"] = dict(extension="my_task")
                d["services"] = dict(routine="my_service", injector="builtin")
                d["execution"]["handler"] = "my_events"
            elif case != "standard":
                raise ValueError(case)
    write_config(cfg, {**d, **catalog})
    subprocess.run(
        [sys.executable, "-B", tool, "check", cfg],
        check=True,
        stdout=subprocess.DEVNULL,
    )
    return cfg


if __name__ == "__main__":
    create(Path(sys.argv[1]).resolve(), Path(sys.argv[2]), sys.argv[3], sys.argv[4])
