#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

"""Exercise the thumbnailer with a host input export and a guest ext2 volume."""

import argparse
from contextlib import ExitStack, contextmanager, nullcontext
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import sys
import time
from urllib.parse import urlencode

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from virtiofs_http_test import digest, process, wait_for


def ext2_disk(path, *, full):
    with path.open("xb") as disk:
        disk.truncate(32 * 1024 * 1024)
    subprocess.run(
        ["mkfs.ext2", "-q", "-F", "-b", "4096", "-I", "256", "-m", "0",
         "-O", "none,filetype", str(path)], check=True
    )
    debugfs(path, "mkdir /out", write=True)
    if full:
        remaining = free_blocks(path)
        # Leave room for the indirect block maps of the first filler file.
        filler = path.with_suffix(".filler")
        index = 0
        write_filler(path, filler, index, remaining - 32)
        remaining = free_blocks(path)
        while remaining > 1:
            index += 1
            write_filler(path, filler, index, min(12, remaining - 1))
            updated = free_blocks(path)
            if updated >= remaining:
                raise RuntimeError("could not allocate test filler")
            remaining = updated
        filler.unlink()
        if remaining != 1:
            raise RuntimeError(f"test volume has {remaining} free blocks, expected one")
        return remaining
    return None


def free_blocks(path):
    header = subprocess.check_output(["dumpe2fs", "-h", str(path)], stderr=subprocess.DEVNULL)
    return int(re.search(rb"^Free blocks:\s+(\d+)$", header, re.MULTILINE)[1])


def write_filler(disk, source, index, blocks):
    with source.open("wb") as filler:
        for _ in range(blocks):
            filler.write(b"\xa5" * 4096)
    debugfs(disk, f"write {source} /fill-{index}", write=True)


def debugfs(path, command, *, write=False):
    flags = ["-w"] if write else []
    return subprocess.check_output(
        ["debugfs", *flags, "-R", command, str(path)], stderr=subprocess.DEVNULL
    )


def call(port, method, path, expected, payload=None):
    client = http.client.HTTPConnection("127.0.0.1", port, timeout=40)
    start = time.monotonic_ns()
    try:
        encoded = None if payload is None else json.dumps(payload).encode()
        headers = {} if payload is None else {"Content-Type": "application/json"}
        client.request(method, path, body=encoded, headers=headers)
        response = client.getresponse()
        data = response.read()
        if response.status != expected:
            raise RuntimeError(f"{method} {path}: HTTP {response.status}, {data[:256]!r}")
        return data, response.getheader("Content-Type"), time.monotonic_ns() - start
    finally:
        client.close()


def invoke(port, name, status):
    event = {
        "bucket": {"bucket": "thumbnailer", "input": "in", "output": "out"},
        "object": {"key": name, "width": 200, "height": 200},
    }
    return call(port, "POST", "/invoke", status, event)


@contextmanager
def readonly_export(source, mountpoint):
    mountpoint.mkdir()
    subprocess.run(["mount", "--bind", str(source), str(mountpoint)], check=True)
    try:
        subprocess.run(["mount", "-o", "remount,bind,ro", str(mountpoint)], check=True)
        yield mountpoint
    finally:
        subprocess.run(["umount", str(mountpoint)], check=True)


@contextmanager
def boot(args, work, export, disk, image):
    channel = work / "fs.sock"
    daemon = [args.daemon, "--shared-dir", str(export), "--socket-path", str(channel),
              "--cache", "never"]
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
    command = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm,memory-backend=mem",
        "-object", "memory-backend-memfd,id=mem,size=1G,share=on",
        "-m", "1G", "-smp", "1", "-cpu", "host", "-bios", args.ovmf,
        "-display", "none", "-serial", "stdio", "-monitor", "none", "-no-reboot",
        "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
        "-boot", "d", "-cdrom", str(image),
        "-netdev", f"user,id=n,hostfwd=tcp:127.0.0.1:{port}-:8000",
        "-device", "virtio-net-pci,netdev=n,disable-legacy=on",
        "-drive", f"file={disk},format=raw,if=none,id=output,cache=none",
        "-device", "virtio-blk-pci,drive=output,disable-legacy=on",
    ]
    if export is not None:
        command += [
            "-chardev", f"socket,id=fs,path={channel}",
            "-device", "vhost-user-fs-pci,chardev=fs,tag=aster-virtiofs",
        ]
    else:
        daemon = []
    (work / "commands.json").write_text(json.dumps({"qemu": command, "virtiofsd": daemon}, indent=2))
    daemon_log = work / "virtiofsd.log"
    serial = work / "serial.log"
    with ExitStack() as stack:
        if daemon:
            server = stack.enter_context(process(daemon, daemon_log))
            wait_for(server, channel.is_socket, daemon_log)
        start = time.monotonic_ns()
        guest = stack.enter_context(process(command, serial))
        wait_for(guest, lambda: b"LibOS thumbnailer ready" in serial.read_bytes(), serial)
        yield port, start


def check(args, work, *, full):
    work.mkdir()
    share = work / "share"
    (share / "in").mkdir(parents=True)
    image = args.input.read_bytes()
    (share / "in" / args.input.name).write_bytes(image)
    (share / "in" / "truncated.jpg").write_bytes(image[:4096])
    disk = work / "output.ext2"
    free = ext2_disk(disk, full=full)
    cases = {}
    with (
        readonly_export(share, work / "export") as export,
        boot(args, work, export, disk, args.image) as (port, _),
    ):
        if full:
            error, _, elapsed = invoke(port, args.input.name, 500)
            assert b"object storage failed" in error and b'"result"' not in error
            cases["write_failure"] = {"body": error.decode(), "elapsed_ns": elapsed, "free_blocks": free}
        else:
            keys = set()
            for name in ("first", "second"):
                response, mime, elapsed = invoke(port, args.input.name, 200)
                assert mime == "application/json"
                reply = json.loads(response)
                key = reply["result"]["key"]
                assert reply["result"]["bucket"] == "thumbnailer"
                assert key.startswith("out/") and key not in keys
                keys.add(key)
                jpeg, mime, get_ns = call(port, "GET", "/result?" + urlencode({"key": key}), 200)
                assert mime == "image/jpeg" and jpeg == args.reference.read_bytes()
                (work / f"{name}.jpg").write_bytes(jpeg)
                cases[name] = {
                    "reply": reply, "invoke_ns": elapsed, "get_ns": get_ns,
                    "jpeg_sha256": hashlib.sha256(jpeg).hexdigest(),
                }
                if name == "first":
                    missing, _, _ = invoke(port, "missing.jpg", 404)
                    invalid, _, _ = invoke(port, "truncated.jpg", 400)
                    assert b"object not found" in missing and b"invalid JPEG" in invalid
                    cases["errors"] = {"missing": missing.decode(), "invalid": invalid.decode()}
    listing = debugfs(disk, "ls -l /out")
    (work / "ext2-listing.txt").write_bytes(listing)
    assert b".part" not in listing
    assert listing.count(b"thumbnail-") == (0 if full else 2)
    if full:
        assert b"thumbnailer output write failed: Ext2(NoSpace)" in (work / "serial.log").read_bytes()
    assert digest(share / "in" / args.input.name) == digest(args.input)
    return cases


def benchmark_instance(args, output, blank, mode, count):
    output.mkdir()
    disk = output / "output.ext2"
    subprocess.run(["cp", "--sparse=always", "--", str(blank), str(disk)], check=True)
    attachment = nullcontext(None)
    if mode == "virtiofs":
        share = output / "share"
        (share / "in").mkdir(parents=True)
        (share / "in" / args.input.name).write_bytes(args.input.read_bytes())
        attachment = readonly_export(share, output / "export")
    image = args.archive_image if mode == "archive" else args.image
    reference = args.reference.read_bytes()
    samples = []
    keys = set()
    with attachment as export, boot(args, output, export, disk, image) as (port, boot_start):
        for _ in range(count):
            started = time.monotonic_ns()
            data, _, request_ns = invoke(port, args.input.name, 200)
            reply = json.loads(data)
            key = reply["result"]["key"]
            assert key not in keys and key.startswith("out/")
            keys.add(key)
            jpeg, mime, retrieve_ns = call(port, "GET", "/result?" + urlencode({"key": key}), 200)
            finished = time.monotonic_ns()
            assert mime == "image/jpeg" and jpeg == reference
            samples.append({
                "key": key,
                "call_ns": finished - started,
                "invoke_ns": request_ns,
                "retrieve_ns": retrieve_ns,
                "measurement_us": reply["measurement"],
            })
            if len(samples) == 1:
                first = finished - boot_start
                (output / "first.jpg").write_bytes(jpeg)
    listing = debugfs(disk, "ls -l /out")
    assert listing.count(b"thumbnail-") == count and b".part" not in listing
    (output / "ext2-listing.txt").write_bytes(listing)
    disk.unlink()
    result = {"mode": mode, "calls": count, "first_from_boot_ns": first, "samples": samples}
    (output / "timing.json").write_text(json.dumps(result, indent=2) + "\n")
    return result


def benchmark(args, output):
    blank = output / "blank.ext2"
    ext2_disk(blank, full=False)
    summary = {
        "input_bytes": args.input.stat().st_size,
        "input_sha256": digest(args.input),
        "reference_sha256": digest(args.reference),
        "images": {mode: {"bytes": image.stat().st_size, "sha256": digest(image)}
                   for mode, image in (("virtiofs", args.image), ("archive", args.archive_image))},
        "blank_sha256": digest(blank),
        "runs": [],
    }
    for iteration in range(args.repeats):
        modes = ("virtiofs", "archive") if iteration % 2 == 0 else ("archive", "virtiofs")
        for count in (1, 16):
            for mode in modes:
                case = output / f"{iteration + 1}-{count}-{mode}"
                summary["runs"].append(benchmark_instance(args, case, blank, mode, count))
                print(case.name, flush=True)
    blank.unlink()
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path)
    parser.add_argument("input", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--daemon", default="/usr/libexec/virtiofsd")
    parser.add_argument("--ovmf", default=os.environ.get("OVMF_PATH", "/root/ovmf/release/OVMF.fd"))
    parser.add_argument("--archive-image", type=Path)
    parser.add_argument("--repeats", type=int, default=3)
    args = parser.parse_args()
    for name in ("image", "input", "reference"):
        setattr(args, name, getattr(args, name).resolve(strict=True))
    args.output.mkdir()
    output = args.output.resolve()
    if args.archive_image is not None:
        args.archive_image = args.archive_image.resolve(strict=True)
        if args.repeats < 1:
            parser.error("--repeats must be positive")
        summary = benchmark(args, output)
    else:
        summary = {
            "image_sha256": digest(args.image),
            "input_sha256": digest(args.input),
            "reference_sha256": digest(args.reference),
            "normal": check(args, output / "normal", full=False),
            "full": check(args, output / "full", full=True),
        }
    (output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))


if __name__ == "__main__":
    main()
