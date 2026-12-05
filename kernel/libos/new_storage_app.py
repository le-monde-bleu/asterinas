# SPDX-License-Identifier: MPL-2.0

"""Create the standalone LibOS storage example using this Asterinas checkout."""

import argparse
import json
from pathlib import Path
import shutil
import tempfile


LIBOS = Path(__file__).resolve().parent
REPO = LIBOS.parents[1]


def create_application(destination):
    destination = destination.resolve()
    if destination.is_relative_to(REPO) or destination.exists():
        raise ValueError("specify a new application directory outside the Asterinas checkout")
    with tempfile.TemporaryDirectory(dir=destination.parent, prefix=".libos-app-") as temporary:
        app = Path(temporary) / "app"
        (app / "src").mkdir(parents=True)
        shutil.copyfile(LIBOS / "templates/storage/lib.rs", app / "src/lib.rs")
        for name in ("Components.toml", "rust-toolchain.toml"):
            shutil.copyfile(REPO / name, app / name)
        osdk = (LIBOS / "apps/storage/OSDK.toml").read_text(encoding="utf-8")
        (app / "OSDK.toml").write_text(osdk + """
[[run.boot.required_capabilities]]
capability = "writable-files"
providers = ["aster-ramfs", "aster-ext2"]
""", encoding="utf-8")
        manifest = f"""[package]
name = "aster-libos-storage-app"
version = "0.1.0"
edition = "2024"

[workspace]
resolver = "3"

[dependencies]
aster-libos = {{ path = {json.dumps(LIBOS.as_posix(), ensure_ascii=False)}, features = ["console"] }}
ostd = {{ path = {json.dumps((REPO / 'ostd').as_posix(), ensure_ascii=False)} }}

[features]
ramfs = ["aster-libos/ramfs"]
ext2 = ["aster-libos/ext2"]

[lints.rust]
unexpected_cfgs = {{ level = "warn", check-cfg = ["cfg(ktest)"] }}
"""
        (app / "Cargo.toml").write_text(manifest, encoding="utf-8")
        (app / ".gitignore").write_text("/target/\n", encoding="utf-8")
        app.rename(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    try:
        create_application(args.destination)
    except (OSError, ValueError) as error:
        parser.exit(2, f"{error}\n")


if __name__ == "__main__":
    main()
