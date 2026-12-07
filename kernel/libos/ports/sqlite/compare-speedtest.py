#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0

"""Compare the two Asterinas SQLite execution paths on equivalent fresh volumes."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import sqlite3
import subprocess
import time

FULL_REFERENCE = (474865475, "02f3f48cff3e1ba8a619a746a9fb24f687b0a05a901ff1a3")
BEGIN = re.compile(rb"SQLITE_BENCH_BEGIN (\d+) (\d+) (\d+)")
END = re.compile(rb"SQLITE_BENCH_END (\d+) (\d+)")
CASE = re.compile(rb"^\s*(\d{3}) - (.+?)\.{2,}\s*(\d+\.\d+)s\s*$")
TOTAL = re.compile(rb"^\s*TOTAL\.+\s*(\d+\.\d+)s\s*$")
VERIFY = re.compile(rb"Verification Hash: (\d+) ([0-9a-f]+)")
CONFIG = (
    b"SQLITE_BENCH_CONFIG version=3.48.0 page_size=4096 journal=delete "
    b"temp_store_memory=1 default_full_sync=1 threadsafe=0"
)


def sha256(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def save(path, value):
    temporary = path.with_suffix(".pending")
    temporary.write_text(json.dumps(value, indent=2) + "\n")
    temporary.replace(path)


def blank_ext2(path):
    with path.open("xb") as disk:
        disk.truncate(768 * 1024 * 1024)
    subprocess.run([
        "mke2fs", "-q", "-t", "ext2", "-b", "4096", "-g", "32768", "-N", "3072",
        "-I", "256", "-m", "0", "-O", "none,filetype", str(path),
    ], check=True)


class Capture:
    def __init__(self, scale, progress):
        self.scale = scale
        self.progress = progress
        self.started = self.ended = None
        self.cases = []
        self.config = None
        self.verification = self.total_seconds = None

    def line(self, line):
        if line.startswith(b"SQLITE_BENCH_CONFIG "):
            if self.config is not None or line != CONFIG:
                raise ValueError(f"unexpected SQLite configuration: {line!r}")
            self.config = line.decode("ascii")
        elif match := BEGIN.search(line):
            scale, cache, stamp = map(int, match.groups())
            if self.started or (scale, cache) != (self.scale, 65536):
                raise ValueError("unexpected speedtest start marker or configuration")
            self.started = (time.monotonic_ns(), stamp)
        elif match := END.search(line):
            status, stamp = map(int, match.groups())
            if self.ended or status != 0:
                raise ValueError(f"speedtest ended with status {status}")
            self.ended = (time.monotonic_ns(), stamp)
        elif match := CASE.fullmatch(line):
            self.cases.append({
                "id": int(match[1]), "name": match[2].decode("utf-8"),
                "seconds": float(match[3]),
            })
            save(self.progress, self.cases)
        elif match := TOTAL.fullmatch(line):
            self.total_seconds = float(match[1])
        elif match := VERIFY.search(line):
            self.verification = (int(match[1]), match[2].decode("ascii"))

    def result(self, launch):
        if any(value is None for value in (self.config, self.started, self.ended, self.verification)):
            raise ValueError("missing timing or verification markers")
        if len(self.cases) != 32 or self.total_seconds is None:
            raise ValueError(f"expected 32 cases and TOTAL, got {len(self.cases)} cases")
        if self.scale == 1000 and self.verification != FULL_REFERENCE:
            raise ValueError(f"unexpected full-scale verification {self.verification}")
        start, guest_start = self.started
        end, guest_end = self.ended
        if guest_end <= guest_start or end <= start:
            raise ValueError("invalid timing interval")
        return {
            "boot_to_benchmark_ns": start - launch,
            "benchmark_host_ns": end - start,
            "benchmark_guest_us": guest_end - guest_start,
            "speedtest_total_seconds": self.total_seconds,
            "verification": self.verification,
            "sqlite_config": self.config,
            "cases": self.cases,
        }


def capture(command, directory, scale, timeout):
    parser = Capture(scale, directory / "case-progress.json")
    started = time.monotonic_ns()
    deadline = time.monotonic() + timeout
    pending = b""
    with (directory / "serial.log").open("xb", buffering=0) as log:
        with subprocess.Popen(command, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as child:
            try:
                with selectors.DefaultSelector() as selector:
                    selector.register(child.stdout, selectors.EVENT_READ)
                    while True:
                        remaining = deadline - time.monotonic()
                        if remaining <= 0 or not selector.select(remaining):
                            raise TimeoutError(f"QEMU exceeded {timeout} seconds")
                        chunk = os.read(child.stdout.fileno(), 65536)
                        if not chunk:
                            break
                        log.write(chunk)
                        *lines, pending = (pending + chunk).split(b"\n")
                        for line in lines:
                            parser.line(line.rstrip(b"\r"))
                status = child.wait(timeout=10)
                (directory / "qemu.status").write_text(f"{status}\n")
                if status != 33:
                    raise RuntimeError(f"unexpected QEMU exit {status}")
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait()
    return parser.result(started)


def check_ext2(volume, directory):
    with (directory / "fsck.log").open("xb") as log:
        subprocess.run(["e2fsck", "-fn", str(volume)], stdout=log, stderr=subprocess.STDOUT, check=True)
    listing = subprocess.check_output(
        ["debugfs", "-R", "ls -l /", str(volume)], stderr=subprocess.DEVNULL
    )
    (directory / "files.txt").write_bytes(listing)
    if b"probe.db-journal" in listing or b"probe.db" not in listing:
        raise ValueError("unexpected database artifacts after exit")
    database = directory / "database.sqlite"
    with (directory / "database-dump.log").open("xb") as log:
        subprocess.run(["debugfs", "-R", f"dump /probe.db {database}", str(volume)],
                       stdout=log, stderr=subprocess.STDOUT, check=True)
    connection = sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)
    try:
        result = connection.execute("PRAGMA integrity_check").fetchall()
    finally:
        connection.close()
    if result != [("ok",)]:
        raise ValueError(f"offline SQLite integrity_check failed: {result[:10]}")
    details = {"integrity_check": "ok", "bytes": database.stat().st_size, "sha256": sha256(database)}
    database.unlink()
    volume.unlink()
    return details


def trial(args, directory, mode, backend, blank):
    directory.mkdir()
    images = args.native if mode == "native" else args.linux
    image = images / f"{backend}-{args.scale}.iso"
    command = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "1",
        "-m", "4096", "-bios", str(args.ovmf), "-cdrom", str(image), "-nic", "none",
        "-display", "none", "-serial", "stdio", "-monitor", "none", "-no-reboot",
        "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
    ]
    disk = directory / "output.ext2"
    if backend == "ext2":
        subprocess.run(["cp", "--reflink=auto", "--sparse=always", str(blank), str(disk)], check=True)
        command += [
            "-drive", f"file={disk},format=raw,if=none,cache=none,id=db",
            "-device", "virtio-blk-pci,drive=db,disable-legacy=on",
        ]
    save(directory / "qemu.json", command)
    print(directory.name, flush=True)
    result = capture(command, directory, args.scale, args.timeout)
    result["image_sha256"] = sha256(image)
    if mode == "linux":
        log = (directory / "serial.log").read_bytes()
        if b"SQLITE_LINUX_EXIT 0" not in log:
            raise ValueError("the Linux ABI guest did not report clean unmount and exit")
        mount = re.search(rb"^\S+ /volume (\S+ .*?)\r?$", log, re.MULTILINE)
        expected = b"tmpfs " if backend == "ramfs" else b"ext2 "
        if mount is None or not mount[1].startswith(expected):
            raise ValueError("missing Linux ABI mount record")
        result["linux_mount"] = mount[1].decode("ascii")
    if backend == "ext2":
        result["disk"] = check_ext2(disk, directory)
    save(directory / "result.json", result)
    return result


def matrix(args):
    args.output.mkdir()
    blank = args.output / "blank.ext2"
    backends = ("ramfs", "ext2") if args.backend == "both" else (args.backend,)
    report = {"scale": args.scale, "cache_pages": 65536, "pairs": []}
    if "ext2" in backends:
        blank_ext2(blank)
        report["blank_sha256"] = sha256(blank)
    for repeat in range(1, args.repeats + 1):
        for index, backend in enumerate(backends):
            order = ("native", "linux") if (repeat + index) % 2 else ("linux", "native")
            runs = {}
            for mode in order:
                name = f"{repeat}-{backend}-{mode}"
                save(args.output / "active.json", {"run": name, "completed_pairs": len(report["pairs"])})
                runs[mode] = trial(args, args.output / name, mode, backend, blank)
            a, b = runs["native"], runs["linux"]
            if a["verification"] != b["verification"] or (
                [case["id"] for case in a["cases"]] != [case["id"] for case in b["cases"]]
            ):
                raise ValueError("the paired workloads differ")
            report["pairs"].append({
                "repeat": repeat, "backend": backend, "order": order, "runs": runs,
                "native_linux_ratio": a["benchmark_host_ns"] / b["benchmark_host_ns"],
            })
            save(args.output / "progress.json", report)
    save(args.output / "summary.json", report)
    save(args.output / "active.json", {"status": "complete"})
    if blank.exists():
        blank.unlink()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native", type=Path)
    parser.add_argument("linux", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--ovmf", type=Path, default=Path("/root/ovmf/release/OVMF.fd"))
    parser.add_argument("--scale", type=int, choices=(1, 1000), required=True)
    parser.add_argument("--backend", choices=("both", "ramfs", "ext2"), default="both")
    parser.add_argument("--repeats", type=int, default=1)
    parser.add_argument("--timeout", type=int, default=86400)
    args = parser.parse_args()
    if args.repeats < 1 or args.timeout < 1:
        parser.error("repeats and timeout must be positive")
    args.output = args.output.resolve()
    matrix(args)


if __name__ == "__main__":
    main()
