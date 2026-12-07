#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Verify an NGINX LibOS image with boot-time HTTP checks and ApacheBench."""

import argparse
import hashlib
import http.client
import json
from pathlib import Path
import re
import socket
import subprocess
import time


def find_port():
    with socket.socket() as available:
        available.bind(("127.0.0.1", 0))
        return available.getsockname()[1]


def request(port, path, timeout=2):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=timeout)
    try:
        connection.request("GET", path, headers={"Connection": "close"})
        response = connection.getresponse()
        return response.status, response.getheader("Server"), response.read(65537)
    finally:
        connection.close()


def wait_ready(guest, port):
    deadline = time.monotonic() + 60
    while guest.poll() is None and time.monotonic() < deadline:
        try:
            return request(port, "/index.html")
        except (OSError, http.client.HTTPException):
            time.sleep(0.1)
    raise RuntimeError(f"NGINX failed to respond, QEMU status {guest.poll()}")


def run_benchmark(port, concurrency, output):
    target = f"http://127.0.0.1:{port}/index.html"
    command = ["ab", "-n", "10000", "-c", str(concurrency), target]
    with (output / f"apachebench-{concurrency}.txt").open("w", encoding="utf-8") as log:
        subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, check=True, timeout=900)
    log = (output / f"apachebench-{concurrency}.txt").read_text(encoding="utf-8")

    def field(label, optional=False):
        match = re.search(rf"^{re.escape(label)}:\s+([0-9.]+)", log, re.MULTILINE)
        if match is None and not optional:
            raise RuntimeError(f"ab omitted {label}")
        return match[1] if match else "0"

    report = {
        "concurrency": int(field("Concurrency Level")),
        "responses": int(field("Complete requests")),
        "failures": int(field("Failed requests")),
        "non_2xx": int(field("Non-2xx responses", optional=True)),
        "body_length": int(field("Document Length")),
        "requests_per_second": float(field("Requests per second")),
    }
    percentile = re.search(r"^\s*95%\s+(\d+)", log, re.MULTILINE)
    if percentile is None:
        raise RuntimeError("ab omitted the 95th percentile latency")
    report["latency_p95_ms"] = int(percentile[1])
    if (report["concurrency"], report["responses"], report["failures"], report["non_2xx"],
        report["body_length"]) != (concurrency, 10000, 0, 0, 32768):
        raise RuntimeError(f"NGINX benchmark check failed: {report}")
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("iso", type=Path)
    parser.add_argument("ovmf", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--quick", action="store_true")
    args = parser.parse_args()
    args.output.mkdir()
    port = find_port()
    command = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "1",
        "-m", "512M", "-bios", str(args.ovmf.resolve(strict=True)), "-cdrom",
        str(args.iso.resolve(strict=True)), "-display", "none", "-monitor", "none",
        "-serial", "file:serial.log",
        "-netdev", f"user,id=net0,hostfwd=tcp:127.0.0.1:{port}-:8080",
        "-device", "virtio-net-pci,netdev=net0,disable-legacy=on",
    ]
    (args.output / "qemu-command.json").write_text(json.dumps(command, indent=2) + "\n")
    fixture = bytes(range(256)) * 128
    with (args.output / "qemu.log").open("w", encoding="utf-8") as log:
        guest = subprocess.Popen(command, cwd=args.output, stdout=log, stderr=subprocess.STDOUT)
        try:
            first = wait_ready(guest, port)
            missing = request(port, "/missing.html")
            not_directory = request(port, "/index.html/child")
            again = request(port, "/index.html")
            statuses = [response[0] for response in (first, missing, not_directory, again)]
            if first != (200, "nginx/1.30.4", fixture) or again != first or statuses != [200, 404, 404, 200]:
                raise RuntimeError(f"unexpected NGINX statuses or body: {statuses}")
            report = {
                "server": first[1],
                "statuses": statuses,
                "body_length": len(first[2]),
                "body_sha256": hashlib.sha256(first[2]).hexdigest(),
            }
            if not args.quick:
                report["benchmark"] = [run_benchmark(port, count, args.output) for count in (1, 20)]
            result = json.dumps(report, indent=2) + "\n"
            (args.output / "summary.json").write_text(result, encoding="utf-8")
            print(result, end="")
        finally:
            if guest.poll() is None:
                guest.terminate()
                try:
                    guest.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    guest.kill()
                    guest.wait()


if __name__ == "__main__":
    main()
