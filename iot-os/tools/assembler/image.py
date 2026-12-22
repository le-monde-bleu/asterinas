# SPDX-License-Identifier: MPL-2.0
"""Render the OSDK workspace from the kernel manifest and selected packages."""
import json
import tomllib

from assembly import ROOT, need

BASE = ROOT.parent

def inline(value):
    if isinstance(value, dict):
        return "{ " + ", ".join(k + " = " + inline(v) for k, v in value.items()) + " }"
    return json.dumps(value)


def manifest(name, api_path):
    text = f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2024"\npublish = false\n'
    if api_path:
        text += f'\n[dependencies]\niot-api = {{ path = "{api_path}" }}\n'
    return text


PLUGIN = "runtime/image/osdk/plugin.rs.in"


def workspace(project, flags, sources, apps):
    wrapper = (ROOT / PLUGIN).read_text()
    need(wrapper.startswith("#![no_std]\n#![forbid(unsafe_code)]\n"), "unsafe image template")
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
            (folder / "src/lib.rs").write_text(wrapper)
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
