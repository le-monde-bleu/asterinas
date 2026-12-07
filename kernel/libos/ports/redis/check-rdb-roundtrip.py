# SPDX-License-Identifier: MPL-2.0

"""Verify Redis SAVE and recovery after an independent QEMU cold boot."""

import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from redis_workload_test import command, connection


@contextmanager
def boot(image, disk, serial):
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    args = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host",
        "-bios", os.environ.get("OVMF_PATH", "/root/ovmf/release/OVMF.fd"),
        "-m", "1G", "-smp", "1", "-display", "none", "-monitor", "none",
        "-serial", "stdio", "-no-reboot", "-boot", "d", "-cdrom", str(image),
        "-drive", f"file={disk},format=raw,if=none,id=rdb,cache=directsync",
        "-device", "virtio-blk-pci,drive=rdb,disable-legacy=on",
        "-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{port}-:6379",
        "-device", "virtio-net-pci,netdev=n,disable-legacy=on",
    ]
    with serial.open("xb") as log, subprocess.Popen(
        args, stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT
    ) as guest:
        try:
            deadline = time.monotonic() + 45
            while b"Ready to accept connections" not in serial.read_bytes():
                if guest.poll() is not None or time.monotonic() >= deadline:
                    raise RuntimeError(f"Redis did not become ready. See {serial}")
                time.sleep(0.1)
            with connection(("127.0.0.1", port), 10) as wire:
                yield wire, {"pid": guest.pid, "qemu": args}
        finally:
            if guest.poll() is None:
                guest.terminate()
                try:
                    guest.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    guest.kill()
                    guest.wait()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("build", type=Path)
    parser.add_argument("output", type=Path, help="New directory for the disk and logs")
    args = parser.parse_args()
    image = (args.build / "server-bundle/aster-libos-redis-osdk-bin.iso").resolve(strict=True)
    args.output.mkdir()
    output = args.output.resolve()
    disk = output / "roundtrip.ext2"
    with disk.open("xb") as volume:
        volume.truncate(16 * 1024 * 1024)
    subprocess.run(
        ["mke2fs", "-q", "-F", "-t", "ext2", "-b", "4096", "-m", "0",
         "-O", "none,filetype", str(disk)],
        check=True,
    )

    saved = b"rdb:committed"
    unsaved = b"rdb:unsaved"
    with boot(image, disk, output / "save.log") as (wire, first):
        command(wire, (b"DBSIZE",), (b":0\r\n",))
        command(wire, (b"SET", saved, b"older"), (b"+OK\r\n",))
        command(wire, (b"SAVE",), (b"+OK\r\n",))
        command(wire, (b"SET", saved, b"persisted"), (b"+OK\r\n",))
        command(wire, (b"SAVE",), (b"+OK\r\n",))
        command(wire, (b"SET", unsaved, b"in-memory"), (b"+OK\r\n",))
        command(wire, (b"GET", unsaved), (b"$9\r\n", b"in-memory\r\n"))

    with boot(image, disk, output / "reload.log") as (wire, second):
        command(wire, (b"DBSIZE",), (b":1\r\n",))
        command(wire, (b"GET", saved), (b"$9\r\n", b"persisted\r\n"))
        command(wire, (b"GET", unsaved), (b"$-1\r\n",))

    with (output / "fsck.log").open("xb") as log:
        subprocess.run(["e2fsck", "-fn", str(disk)], check=True, stdout=log, stderr=subprocess.STDOUT)
    with image.open("rb") as binary:
        image_sha256 = hashlib.file_digest(binary, "sha256").hexdigest()
    report = {
        "save_boot": first,
        "readback_boot": second,
        "image_sha256": image_sha256,
        "saved_key_recovered": True,
        "unsaved_key_absent": True,
        "fsck_exit": 0,
    }
    (output / "summary.json").write_text(json.dumps(report, indent=2) + "\n")
    print("Redis RDB round trip passed")


if __name__ == "__main__":
    main()
