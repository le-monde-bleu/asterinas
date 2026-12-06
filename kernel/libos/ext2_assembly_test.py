# SPDX-License-Identifier: MPL-2.0

"""Build an external native ext2 app and check its disk using Linux and e2fsck."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import struct
import subprocess
import tempfile

from smoke_test import LIBOS, REPO, inspect_elf, record_image


APP = "aster-libos-ext2-fixture"


def build_app(work, target, enabled, *, multi_group=False):
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    features = "ext2,multi-group-fixture" if multi_group else "ext2"
    subprocess.run(
        ["cargo", "osdk", "build", "--kcmd-args=earlycon", "--kcmd-args=libos.component_trace",
         *(["--features", features] if enabled else [])],
        cwd=work, env=env, check=True,
    )
    directory = target / "osdk"
    return directory / f"{APP}-osdk-bin.iso"


def inspect_profile(target, enabled, guest_log):
    report = record_image(target, APP, guest_log)
    packages = {line.split()[0] for line in report["target_packages"]}
    if "aster-core" in packages or ("aster-ext2" in packages) != enabled:
        raise RuntimeError("unexpected native dependency graph")
    if ("aster-block" in packages) != enabled:
        raise RuntimeError("block selection differs from the external application profile")
    provider = "aster_ext2::"
    inspect_elf(target, "ext2-fixture", (provider,) if enabled else (),
                ("aster_core::",) if enabled else ("aster_core::", provider, "aster_block::"))
    return report


def boot(image, marker, disk=None, *, readonly=False, timeout=120):
    cmd = ["qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host",
           "-smp", "1", "-m", "512M", "-bios", "/root/ovmf/release/OVMF.fd",
           "-display", "none", "-monitor", "none", "-serial", "stdio", "-nic", "none",
           "-no-reboot", "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
           "-cdrom", str(image), "-boot", "d"]
    if disk:
        cmd.extend(["-drive", f"file={disk},format=raw,if=none,id=vol,readonly={'on' if readonly else 'off'}",
                    "-device", "virtio-blk-pci,drive=vol,disable-legacy=on"])
    try:
        proc = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
    except subprocess.TimeoutExpired as error:
        output = (error.stdout or b"").decode(errors="replace")
        raise RuntimeError(f"guest timeout, expected {marker!r}\n{output[-4500:]}") from error
    if proc.returncode != 33 or marker.encode() not in proc.stdout:
        raise RuntimeError(f"guest exit {proc.returncode}, expected {marker!r}\n" +
                           proc.stdout.decode(errors="replace")[-4500:])
    print(marker, flush=True)
    return proc.stdout


def format_volume(path, *, multi_group=False):
    with path.open("xb") as image:
        image.truncate(16 * 1024 * 1024 + (64 * 4096 if multi_group else 0))
    # With 256 blocks per group, the fixture's dense 1 MiB write must cross a
    # group boundary even before accounting for the payload and sparse file.
    groups = ["-g", "256", "-N", "272"] if multi_group else []
    subprocess.run(["mke2fs", "-q", "-t", "ext2", "-b", "4096", "-I", "256", *groups,
                    "-O", "none,filetype", str(path)], check=True)


def inspect_later_group_inode(volume):
    with volume.open("rb") as image:
        image.seek(1024)
        superblock = image.read(1024)
    block_count = struct.unpack_from("<I", superblock, 4)[0]
    blocks_per_group = struct.unpack_from("<I", superblock, 32)[0]
    inodes_per_group = struct.unpack_from("<I", superblock, 40)[0]
    output = subprocess.check_output(
        ["debugfs", "-R", "stat /lost+found/extra-7", str(volume)], text=True,
    )
    match = re.search(r"^Inode:\s+(\d+)", output, re.MULTILINE)
    if block_count % blocks_per_group == 0:
        raise RuntimeError("mke2fs did not retain the partial final block group")
    if not match or int(match[1]) <= inodes_per_group:
        raise RuntimeError("fixture did not allocate an inode beyond the first group")
    return {
        "blocks_per_group": blocks_per_group,
        "last_group_blocks": block_count % blocks_per_group,
        "inodes_per_group": inodes_per_group,
        "later_group_inode": int(match[1]),
    }


def linux_image(work):
    init = work / "init"
    subprocess.run(["cc", "-static", "-O2", "-o", str(init),
                    str(LIBOS / "tests" / "ext2_storage_init.c")], check=True)
    archive = work / "init.cpio"
    with archive.open("wb") as output:
        subprocess.run(["cpio", "-o", "-H", "newc", "--owner=0:0"], cwd=work,
                       input=b"init\n", stdout=output, check=True)
    target = Path(os.environ.get("CARGO_TARGET_DIR", REPO / "target")).resolve()
    subprocess.run(["cargo", "osdk", "build", "--initramfs", str(archive),
                    "--kcmd-args=earlycon", "--kcmd-args=console=ttyS0"],
                   cwd=REPO / "kernel", env=dict(os.environ, CARGO_TARGET_DIR=str(target)), check=True)
    return target


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path)
    parser.add_argument("--multi-group", action="store_true")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="asterinas-native-ext2-") as scratch:
        work = Path(scratch).resolve()
        if work.is_relative_to(REPO):
            raise RuntimeError("test workspace must be outside the repository")
        (work / "src").mkdir()
        shutil.copy(LIBOS / "tests/fixtures/ext2_native.rs", work / "src/lib.rs")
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
ext2 = ["aster-libos/ext2"]
multi-group-fixture = []
""", encoding="utf-8")
        target = work / "target"
        boots = []

        def check_boot(image, marker, disk=None, **options):
            output = boot(image, marker, disk, **options)
            boots.append(marker)
            return output

        image = build_app(work, target, False)
        omitted = inspect_profile(target, False, check_boot(image, "ext2 fixture: omitted"))
        image = build_app(work, target, True, multi_group=args.multi_group)
        volume = work / "volume.ext2"
        format_volume(volume, multi_group=args.multi_group)
        before = hashlib.sha256(volume.read_bytes()).hexdigest()
        check_boot(image, "ext2 fixture: device rejected write", volume, readonly=True)
        after = hashlib.sha256(volume.read_bytes()).hexdigest()
        if after != before:
            raise RuntimeError("read-only boot modified its disk")
        fault = work / "fault.ext2"
        shutil.copyfile(volume, fault)
        policy = work / "blkdebug.conf"
        # Fail the primary group descriptor write after the unclean superblock
        # has been flushed. This is a private test disk.
        policy.write_text('[inject-error]\nevent = "write_aio"\nsector = "8"\nerrno = "5"\nonce = "on"\n')
        check_boot(image, "ext2 fixture: interrupted update fenced", f"blkdebug:{policy}:{fault}")
        with fault.open("rb") as disk:
            disk.seek(1024 + 58)
            if int.from_bytes(disk.read(2), "little") != 0:
                raise RuntimeError("interrupted commit lost its unclean marker")
        enabled = inspect_profile(target, True, check_boot(
            image, "ext2 fixture: created and synced", volume, timeout=300,
        ))
        group_checks = inspect_later_group_inode(volume) if args.multi_group else None
        with volume.open("rb") as disk:
            disk.seek(1024 + 48)
            if int.from_bytes(disk.read(4), "little") != 1_700_000_000:
                raise RuntimeError("superblock write time was not persisted")
        check_boot(image, "ext2 fixture: reboot readback", volume, timeout=300)
        fsck = subprocess.run(["e2fsck", "-fn", str(volume)], text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, check=True)
        print(fsck.stdout, end="", flush=True)
        linux_target = linux_image(work)
        check_boot(linux_target / "osdk" / "asterinas-osdk-bin.iso",
                   "ext2: reboot readback passed", volume, timeout=300)
        linux = record_image(linux_target, "asterinas")
        packages = {line.split()[0] for line in linux["target_packages"]}
        if "aster-core" not in packages or "aster-ext2" in packages:
            raise RuntimeError("the default Linux image must use its own ext2 implementation")
        if args.report:
            args.report.write_text(json.dumps({"omitted": omitted, "enabled": enabled,
                "guest_checks": boots, "read_only_disk_unchanged": True,
                "multi_group": args.multi_group,
                "multi_group_checks": group_checks,
                "sha256_before_read_only_boot": before, "sha256_after_read_only_boot": after,
                "interrupted_superblock_state": 0, "superblock_write_time": 1_700_000_000,
                "e2fsck_after_native": fsck.returncode, "e2fsck_output": fsck.stdout.splitlines(),
                "linux_target_packages": linux["target_packages"]}, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
