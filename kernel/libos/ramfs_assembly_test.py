# SPDX-License-Identifier: MPL-2.0

"""Verify volatile and persistent native file backends in an external app."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from ext2_assembly_test import boot, format_volume
from smoke_test import LIBOS, REPO, inspect_elf, record_image


APP = "aster-libos-ramfs-fixture"


def check_profile(work, profile, volume=None):
    target = work / "target"
    subprocess.run(
        ["cargo", "osdk", "build", "--features", profile, "--kcmd-args=earlycon",
         "--kcmd-args=libos.component_trace"],
        cwd=work, env=dict(os.environ, CARGO_TARGET_DIR=str(target)), check=True,
    )
    image = target / "osdk" / f"{APP}-osdk-bin.iso"
    if profile == "ramfs":
        markers = ["files fixture: volatile boot and EOF passed"] * 2
        selected = {"aster-ramfs"}
        excluded = {"aster-ext2", "aster-block", "aster-core"}
    else:
        markers = ["files fixture: persistent write and EOF passed",
                   "files fixture: persistent reboot and EOF passed"]
        selected = {"aster-ext2", "aster-block"}
        excluded = {"aster-ramfs", "aster-core"}

    first, second = [boot(image, marker, volume) for marker in markers]
    report = record_image(target, APP, first)
    packages = {line.split()[0] for line in report["target_packages"]}
    if not selected <= packages or packages & excluded:
        raise RuntimeError(f"unexpected target dependency graph for {profile}")
    inspect_elf(target, "ramfs-fixture", (f"aster_{profile}::",),
                tuple(package.replace("-", "_") + "::" for package in sorted(excluded)))
    report["guest_checks"] = markers
    report["reboot_component_trace"] = [
        line for line in second.decode(errors="replace").splitlines()
        if line.startswith("LibOS component ")
    ]
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="asterinas-native-ramfs-") as scratch:
        work = Path(scratch).resolve()
        if work.is_relative_to(REPO):
            raise RuntimeError("test workspace must be outside the repository")
        (work / "src").mkdir()
        shutil.copy(LIBOS / "tests/fixtures/ramfs_native.rs", work / "src/lib.rs")
        shutil.copy(LIBOS / "apps/storage/OSDK.toml", work)
        for name in ("rust-toolchain.toml", "Components.toml"):
            shutil.copy(REPO / name, work)
        (work / "Cargo.toml").write_text(f"""[package]
name = "{APP}"
version = "0.1.0"
edition = "2024"
[workspace]
resolver = "3"
[dependencies]
aster-libos = {{ path = {json.dumps(str(LIBOS))}, features = ["console"] }}
ostd = {{ path = {json.dumps(str(REPO / "ostd"))} }}
[features]
ramfs = ["aster-libos/ramfs"]
ext2 = ["aster-libos/ext2"]
""", encoding="utf-8")
        volume = work / "volume.ext2"
        format_volume(volume)
        reports = {
            "volatile": check_profile(work, "ramfs"),
            "persistent": check_profile(work, "ext2", volume),
        }
        subprocess.run(["e2fsck", "-fn", str(volume)], check=True)
        if args.report:
            args.report.write_text(json.dumps(reports, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
