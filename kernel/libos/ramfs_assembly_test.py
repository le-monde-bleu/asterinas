# SPDX-License-Identifier: MPL-2.0

"""Verify volatile and persistent native file backends in an external app."""

import argparse
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import tempfile

from ext2_assembly_test import boot, format_volume
from smoke_test import LIBOS, REPO, inspect_elf, record_image


APP = "aster-libos-ramfs-fixture"


def require_writable_files(work):
    manifest = work / "OSDK.toml"
    with manifest.open("a", encoding="utf-8") as output:
        output.write("""
[[run.boot.required_capabilities]]
capability = "writable-files"
providers = ["aster-ramfs", "aster-ext2"]
""")
    bad = subprocess.run(
        ["cargo", "osdk", "build", "--kcmd-args=earlycon"], cwd=work,
        env=dict(os.environ, CARGO_TARGET_DIR=str(work / "target")),
        stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
    )
    diagnostic = f"Missing capability `writable-files` for `{APP}"
    if bad.returncode == 0 or diagnostic not in bad.stdout:
        raise RuntimeError(f"expected the build to reject missing writable-files\n{bad.stdout}")
    return next(line for line in bad.stdout.splitlines() if diagnostic in line)


def check_profile(work, profile, volume=None, corrupt_volume=None):
    target = work / "target"
    subprocess.run(
        ["cargo", "osdk", "build", "--features", profile, "--kcmd-args=earlycon",
         "--kcmd-args=libos.component_trace"],
        cwd=work, env=dict(os.environ, CARGO_TARGET_DIR=str(target)), check=True,
    )
    image = target / "osdk" / f"{APP}-osdk-bin.iso"
    if profile == "ramfs":
        markers = ["files fixture: volatile boot, EOF and removal passed"] * 2
        selected = {"aster-ramfs"}
        excluded = {"aster-ext2", "aster-block", "aster-core"}
    else:
        markers = ["files fixture: persistent write, EOF and removal passed",
                   "files fixture: persistent reboot, EOF and removal passed"]
        selected = {"aster-ext2", "aster-block"}
        excluded = {"aster-ramfs", "aster-core"}

    first, second = [boot(image, marker, volume, timeout=240) for marker in markers]
    report = record_image(target, APP, first)
    packages = {line.split()[0] for line in report["target_packages"]}
    if not selected <= packages or packages & excluded:
        raise RuntimeError(f"unexpected target dependency graph for {profile}")
    inspect_elf(target, "ramfs-fixture", (f"aster_{profile}::",),
                tuple(package.replace("-", "_") + "::" for package in sorted(excluded)))
    if corrupt_volume:
        marker = "files fixture: inconsistent links rejected"
        boot(image, marker, corrupt_volume, timeout=240)
        markers.append(marker)
    report["guest_checks"] = markers
    report["reboot_component_trace"] = [
        line for line in second.decode(errors="replace").splitlines()
        if line.startswith("LibOS component ")
    ]
    return report


def free_counts(volume):
    with volume.open("rb") as disk:
        disk.seek(1024 + 12)
        return struct.unpack("<II", disk.read(8))


def seed_hard_links(volume, work):
    commands = work / "debugfs.commands"
    payload = work / "hardlink-payload"
    payload.write_bytes(b"hardlinked file")
    entries = [
        "a" + "x" * 63,
        "b" + "x" * 63,
        *(ch + "x" * 254 for ch in "cdefghijklmnop"),
        "p" + "x" * 215,
    ]
    empty = work / "empty"
    empty.touch()
    commands.write_text(
        f"write {payload} /hardlink-original\n"
        "link /hardlink-original /hardlink-alias\n"
        "set_inode_field /hardlink-original links_count 2\n"
        "mkdir /reuse\n"
        + "".join(f"write {empty} /reuse/{name}\n" for name in entries),
        encoding="utf-8",
    )
    subprocess.run(["debugfs", "-w", "-f", str(commands), str(volume)], check=True)
    subprocess.run(["e2fsck", "-fn", str(volume)], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--contracts", action="store_true",
                        help="verify the OSDK capability check before building guest profiles")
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
        missing_capability = require_writable_files(work) if args.contracts else None
        volume = work / "volume.ext2"
        format_volume(volume)
        seed_hard_links(volume, work)
        corrupt = work / "bad-link-count.ext2"
        shutil.copyfile(volume, corrupt)
        subprocess.run(
            ["debugfs", "-w", "-R", "set_inode_field /hardlink-original links_count 1", str(corrupt)],
            check=True,
        )
        before = free_counts(volume)
        reports = {
            "volatile": check_profile(work, "ramfs"),
            "persistent": check_profile(work, "ext2", volume, corrupt),
        }
        subprocess.run(["e2fsck", "-fn", str(volume)], check=True)
        after = free_counts(volume)
        # The persistent EOF fixture adds an inode and a block. Directory reuse
        # removes two seeded empty files and must leave the directory size intact.
        expected = (before[0] - 1, before[1] + 1)
        if after != expected:
            raise RuntimeError(f"unexpected free counts after deletion: {after}, expected {expected}")
        reports["ext2_free_blocks_inodes"] = {"before": before, "after": after}
        if missing_capability is not None:
            reports["missing_writable_files"] = missing_capability
        if args.report:
            args.report.write_text(json.dumps(reports, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
