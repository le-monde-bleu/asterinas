# SPDX-License-Identifier: MPL-2.0

"""Copy a native UDP or picoserve app into a standalone Cargo workspace."""

import argparse
import json
from pathlib import Path
import shutil
import tempfile


LIBOS = Path(__file__).resolve().parent
REPO = LIBOS.parents[1]


def export(application, destination):
    destination = destination.resolve()
    if destination.is_relative_to(REPO) or destination.exists():
        raise ValueError("specify a new workspace directory outside the Asterinas checkout")

    source = LIBOS / ("apps/udp-echo" if application == "udp" else "ports/picoserve")
    manifest = (source / "Cargo.toml").read_text(encoding="utf-8")
    libos = json.dumps(LIBOS.as_posix(), ensure_ascii=False)
    ostd = json.dumps((REPO / "ostd").as_posix(), ensure_ascii=False)
    if application == "udp":
        manifest = manifest.replace("edition.workspace = true", 'edition = "2024"')
        manifest = manifest.replace(
            "[dependencies]", '[workspace]\nresolver = "2"\n\n[dependencies]',
        )
        manifest = manifest.replace(
            'aster-libos = { workspace = true, features = ["console", "net"] }',
            f'aster-libos = {{ path = {libos}, features = ["console", "net"] }}',
        ).replace("ostd.workspace = true", f"ostd = {{ path = {ostd} }}")
        manifest = manifest.replace("[lints]\nworkspace = true", "")
    else:
        manifest = manifest.replace('path = "../.."', f"path = {libos}")
        manifest = manifest.replace('path = "../../../../ostd"', f"path = {ostd}")
    manifest += '\n[lints.rust]\nunexpected_cfgs = { level = "warn", check-cfg = ["cfg(ktest)"] }\n'

    with tempfile.TemporaryDirectory(dir=destination.parent) as temporary:
        app = Path(temporary) / "app"
        app.mkdir()
        shutil.copytree(source / "src", app / "src")
        shutil.copyfile(source / "OSDK.toml", app / "OSDK.toml")
        for name in ("Components.toml", "rust-toolchain.toml"):
            shutil.copyfile(REPO / name, app / name)
        lock = source / "Cargo.lock" if application == "http" else REPO / "Cargo.lock"
        shutil.copyfile(lock, app / "Cargo.lock")
        (app / "Cargo.toml").write_text(manifest, encoding="utf-8")
        app.rename(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("application", choices=("http", "udp"))
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    try:
        export(args.application, args.destination)
    except (OSError, ValueError) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    main()
