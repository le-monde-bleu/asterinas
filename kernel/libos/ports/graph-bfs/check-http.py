#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

"""Validate graph BFS responses over isolated TAP and measure paired launches."""

import argparse
import hashlib
import http.client
import json
from pathlib import Path
import runpy
import subprocess
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
from virtiofs_http_test import digest, process, wait_for

SIZES = (10, 10_000, 100_000)


def request(size, validate):
    event = {"size": size, "seed": 42}
    client = http.client.HTTPConnection("10.0.2.15", 8000, timeout=75)
    start = time.monotonic_ns()
    try:
        client.request("POST", "/invoke", json.dumps(event), {"Content-Type": "application/json"})
        response = client.getresponse()
        headers_at = time.monotonic_ns()
        body = response.read()
        end = time.monotonic_ns()
        if response.status != 200 or response.getheader("Content-Type") != "application/json":
            raise ValueError(f"unexpected HTTP {response.status} for {size}: {body[:160]!r}")
        if len(body) != int(response.getheader("Content-Length")):
            raise ValueError("truncated graph response")
        result = json.loads(body)
        problem = validate(None, event, result, "cpp")
        if problem:
            raise ValueError(problem)
        canonical = json.dumps(result["result"], separators=(",", ":")).encode()
        return {
            "size": size,
            "request_ns": end - start,
            "to_headers_ns": headers_at - start,
            "body_delivery_ns": end - headers_at,
            "bytes": len(body),
            "result_md5": hashlib.md5(canonical).hexdigest(),
            "measurement_us": result["measurement"],
            "serialization_us": int(response.getheader("X-SeBS-Serialization-Us")),
        }, body, end
    finally:
        client.close()


def boot(args):
    directory = args.output
    directory.mkdir()
    for command in (
        ("link", "set", "lo", "up"),
        ("tuntap", "add", "dev", "astbfs0", "mode", "tap"),
        ("addr", "add", "10.0.2.2/24", "dev", "astbfs0"),
        ("link", "set", "astbfs0", "up"),
    ):
        subprocess.run(("ip", *command), check=True)
    image = args.grub
    boot_args = ["-cdrom", str(image)]
    if args.mode == "direct":
        image = args.direct
        boot_args = ["-kernel", str(image), "-append", "earlycon loglevel=warn"]
    command = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host",
        "-bios", str(args.ovmf), "-smp", "1", "-m", "1024",
        "-display", "none", "-serial", "stdio", "-monitor", "none", "-no-reboot",
        "-netdev", "tap,id=eth0,ifname=astbfs0,script=no,downscript=no",
        "-device", "virtio-net-pci,netdev=eth0,disable-legacy=on",
        *boot_args,
    ]
    save(directory / "qemu.json", command)
    serial = directory / "serial.log"
    validate = runpy.run_path(str(args.sebs_input))["validate_output"]
    samples = []
    started = time.monotonic_ns()
    with process(command, serial) as guest:
        wait_for(guest, lambda: b"LibOS graph BFS ready" in serial.read_bytes(), serial)
        ready = time.monotonic_ns()
        for index, size in enumerate(args.sizes):
            sample, body, end = request(size, validate)
            if args.mode == "verify":
                (directory / f"{index}-{size}.json").write_bytes(body)
            sample["launch_to_result_ns"] = end - started
            samples.append(sample)
    save(directory / "timing.json", {
        "image_sha256": digest(image), "launch_to_ready_ns": ready - started,
        "first_result_ns": samples[0]["launch_to_result_ns"], "samples": samples,
    })


def save(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")


def trial(args, directory, mode, sizes):
    command = [
        "unshare", "--net", sys.executable, "-B", __file__,
        str(args.grub), str(args.sebs_input), str(directory), "--ovmf", str(args.ovmf),
        "--mode", mode, "--sizes", *(str(size) for size in sizes),
    ]
    if args.direct:
        command += ["--direct", str(args.direct)]
    subprocess.run(command, check=True)
    return json.loads((directory / "timing.json").read_text())


def measure(args):
    args.output.mkdir()
    if args.direct is None:
        result = trial(args, args.output / "single-instance", "verify", (*SIZES, SIZES[0]))
        save(args.output / "summary.json", result)
        print(json.dumps(result, indent=2))
        return

    variants = {
        mode: {"sha256": digest(image), "bytes": image.stat().st_size}
        for mode, image in (("grub", args.grub), ("direct", args.direct))
    }
    runs = []
    for repeat in range(1, args.repeats + 1):
        for index, size in enumerate(SIZES):
            for count in (1, 16):
                modes = ("grub", "direct") if (repeat + index + (count == 16)) % 2 else ("direct", "grub")
                for mode in modes:
                    label = f"{repeat}-{size}-{count}-{mode}"
                    result = trial(args, args.output / label, mode, [size] * count)
                    assert result["image_sha256"] == variants[mode]["sha256"]
                    runs.append({"repeat": repeat, "size": size, "count": count, "mode": mode, **result})
                    save(args.output / "progress.json", runs)
                    print(label, flush=True)
    save(args.output / "summary.json", {"images": variants, "runs": runs})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("grub", type=Path)
    parser.add_argument("sebs_input", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--ovmf", type=Path, default=Path("/root/ovmf/release/OVMF.fd"))
    parser.add_argument("--direct", type=Path)
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--mode", choices=("verify", "grub", "direct"))
    parser.add_argument("--sizes", type=int, nargs="+")
    args = parser.parse_args()
    for attr in ("grub", "sebs_input", "ovmf", "direct"):
        if value := getattr(args, attr):
            setattr(args, attr, value.resolve(strict=True))
    if args.mode:
        boot(args)
    else:
        if args.repeats < 1:
            parser.error("--repeats must be positive")
        measure(args)


if __name__ == "__main__":
    main()
