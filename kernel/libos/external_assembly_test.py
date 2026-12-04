# SPDX-License-Identifier: MPL-2.0

"""Build and boot an out-of-tree application using public LibOS services."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from smoke_test import LIBOS, REPO, command_output, inspect_elf, record_image, run_guest


APP = "aster-libos-assembly-fixture"
MARKER = b"External LibOS assembly verified"
TREE = "aster_readonly_files::tree::ArchiveTree"
EXCLUDED_SYMBOLS = ("aster_core::", "aster_block::", "aster_bigtcp::")
EXCLUDED_PACKAGES = {"aster-core", "aster-block", "aster-bigtcp", "aster-virtio"}


def prepare_application(app):
    if app.is_relative_to(REPO):
        raise RuntimeError("the application must be outside the kernel repository")
    (app / "src").mkdir()
    (app / "Cargo.toml").write_text(
        f"""[package]
name = "{APP}"
version = "0.1.0"
edition = "2024"

[workspace]
resolver = "3"

[dependencies]
aster-libos = {{ path = {json.dumps(str(LIBOS))}, features = ["console"] }}
ostd = {{ path = {json.dumps(str(REPO / "ostd"))} }}

[features]
archive-tree = ["aster-libos/files-tree"]
""",
        encoding="utf-8",
    )
    for name in ("rust-toolchain.toml", "Components.toml"):
        shutil.copyfile(REPO / name, app / name)
    shutil.copyfile(LIBOS / "apps" / "hello" / "OSDK.toml", app / "OSDK.toml")
    shutil.copyfile(LIBOS / "tests" / "external_assembly.rs", app / "src" / "lib.rs")


def make_archive(directory):
    (directory / "assets").mkdir()
    (directory / "assets" / "message.txt").write_bytes(b"test:assembled from public APIs")
    archive = directory / "files.cpio"
    with archive.open("wb") as output:
        subprocess.run(
            ["cpio", "-o", "-H", "newc", "--reproducible", "--owner=0:0"],
            cwd=directory, input=b"assets/message.txt\n", stdout=output, check=True,
        )
    return archive


def verify_profile(app, target, options, timeout, env, *, tree):
    guest, _ = run_guest(
        ["cargo", "osdk", "run", "--kcmd-args=libos.component_trace", *options],
        app, MARKER, timeout, env=env,
    )
    report = record_image(target, APP, guest)
    packages = {package.split()[0] for package in report["target_packages"]}
    required = {"aster-libos", "aster-readonly-files", "aster-uart", "ostd"}
    if not required <= packages or EXCLUDED_PACKAGES & packages:
        raise RuntimeError(f"unexpected packages in native profile: {sorted(packages)}")
    if ("cpio-decoder" in packages) != tree:
        raise RuntimeError("archive dependency disagrees with the selected profile")
    report["elf_bytes"] = inspect_elf(
        target, "assembly-fixture",
        (TREE,) if tree else (),
        EXCLUDED_SYMBOLS + (() if tree else (TREE,)),
    )
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timeout", type=int, default=1200)
    parser.add_argument("--report", type=Path, help="save dependency, ELF and initialization evidence")
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")

    with tempfile.TemporaryDirectory(prefix="asterinas-external-assembly-") as scratch:
        app = Path(scratch).resolve()
        prepare_application(app)
        target = app / "target"
        env = dict(os.environ, CARGO_TARGET_DIR=str(target))
        metadata = json.loads(command_output(
            "cargo", "metadata", "--format-version", "1", "--no-deps", directory=app, env=env,
        ))
        if Path(metadata["target_directory"]) != target:
            raise RuntimeError("Cargo selected a target directory outside the test profile")
        archive = make_archive(app)
        embedded = verify_profile(app, target, [], args.timeout, env, tree=False)
        tree = verify_profile(
            app, target, ["--features", "archive-tree", "--initramfs", str(archive)],
            args.timeout, env, tree=True,
        )
        run_guest(
            ["cargo", "osdk", "run", "--features", "archive-tree"],
            app, b"External LibOS assembly missing archive", args.timeout, expected_status=1, env=env,
        )
        if args.report is not None:
            args.report.write_text(
                json.dumps({"embedded": embedded, "archive_tree": tree, "missing_archive_exit": 1},
                           indent=2) + "\n",
                encoding="utf-8",
            )
        print("Out-of-tree embedded and archive images passed, including missing archive handling")


if __name__ == "__main__":
    main()
