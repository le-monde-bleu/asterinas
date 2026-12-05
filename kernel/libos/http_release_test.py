# SPDX-License-Identifier: MPL-2.0

"""Check the native picoserve image with the Asterinas concurrent HTTP load."""

import argparse
from concurrent.futures import ThreadPoolExecutor
import http.client
import json
from pathlib import Path
import select
import socket
import subprocess
import tempfile
import time

from ext2_assembly_test import format_volume
from smoke_test import (
    HTTP_MEMORY_BODY, LIBOS, PICOSERVE_ADDRESS, check_picoserve, command_output,
    inspect_elf, record_image, request_http, run_guest, wait_for_ready,
)


APP = "aster-libos-picoserve"
GUEST_ADDRESS = ("10.0.2.15", 8000)


def http_load(requests, concurrency, concurrent_server, target_address, source_ip,
              source_port_start, process, log_path, deadline, path, body):
    if concurrent_server:
        # A partial request and a complete request must be serviced independently.
        wait_for_ready(process, log_path, deadline, b"LibOS picoserve ready")
        with socket.create_connection(target_address, timeout=8) as stalled:
            stalled.sendall(b"GET /index.html HTTP/1.1\r\nHost: localhost\r\n")
            wait_for_ready(process, log_path, deadline,
                           b"LibOS picoserve accepted its first connection")
            request_http("/index.html", 200, HTTP_MEMORY_BODY, deadline,
                         address=target_address)
            if select.select([stalled], [], [], 0)[0]:
                raise RuntimeError("the partial request finished before the independent request")
    check_picoserve(process, log_path, deadline, address=target_address)

    def worker(index):
        elapsed = []
        errors = []
        for request_id in range(index, requests, concurrency):
            if process.poll() is not None or time.monotonic() >= deadline:
                break
            started = time.monotonic()
            try:
                source_address = (source_ip, source_port_start + request_id)
                request_http(path, 200, body, deadline,
                             address=target_address, source_address=source_address)
            except (OSError, RuntimeError, http.client.HTTPException) as error:
                errors.append(str(error))
            else:
                elapsed.append(time.monotonic() - started)
        return elapsed, errors

    started = time.monotonic()
    with ThreadPoolExecutor(max_workers=concurrency) as pool:
        outcomes = list(pool.map(worker, range(concurrency)))
    seconds = time.monotonic() - started
    durations = sorted(sample for times, _ in outcomes for sample in times)
    errors = [error for _, failures in outcomes for error in failures]
    return {
        "requests": requests,
        "concurrency": concurrency,
        "verified_responses": len(durations),
        "failed_requests": len(errors),
        "not_attempted": requests - len(errors) - len(durations),
        "first_errors": errors[:10],
        "duration_s": seconds,
        "verified_responses_per_s": len(durations) / seconds,
        "p95_ms": durations[(95 * len(durations) + 99) // 100 - 1] * 1000 if durations else None,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--requests", type=int, default=10_000)
    parser.add_argument("--concurrency", type=int, default=20)
    parser.add_argument("--polling", choices=("manual", "background", "concurrent"),
                        default="concurrent")
    parser.add_argument("--timeout", type=int, default=2400)
    parser.add_argument("--network", choices=("user", "tap"), default="user")
    parser.add_argument("--file-backend", choices=("ramfs", "ext2"))
    parser.add_argument("--file-size", type=int, choices=(4096, 32768, 65536), default=32768)
    parser.add_argument("--source-port-start", type=int, default=20_000,
                        help="first local port in the distinct range assigned to the requests")
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    if not 1 <= args.concurrency <= args.requests or args.timeout <= 0:
        parser.error("require 1 <= concurrency <= requests and a positive timeout")
    first_port = args.source_port_start
    last_port = first_port + args.requests - 1
    target_address = PICOSERVE_ADDRESS if args.network == "user" else GUEST_ADDRESS
    source_ip = "127.0.0.1" if args.network == "user" else "10.0.2.2"
    if not 1024 <= first_port <= last_port <= 65535:
        parser.error("the source port range must be between 1024 and 65535")
    if args.network == "user" and first_port <= PICOSERVE_ADDRESS[1] <= last_port:
        parser.error("the source port range must exclude the forwarded HTTP port")

    directory = LIBOS / "ports/picoserve"
    path = f"/{args.file_size}bytes.html" if args.file_backend else "/index.html"
    pattern = b"abcdefghijklmnopqrstuvwxyz"
    body = ((pattern * (args.file_size // len(pattern) + 1))[:args.file_size]
            if args.file_backend else HTTP_MEMORY_BODY)
    report = {
        "server": "picoserve 0.19.0",
        "polling": args.polling,
        "client": "Python HTTP/1.1, one connection per request",
        "network": args.network,
        "guest_address": GUEST_ADDRESS,
        "client_target_address": target_address,
        "client_source_ports": [first_port, last_port],
        "request_path": path,
        "workload_reference": "test/initramfs/src/benchmark/nginx/http_req10k_conc20_bw/host.sh",
        "requested": {"requests": args.requests, "concurrency": args.concurrency},
    }
    if args.file_backend:
        report["file_backend"] = args.file_backend
        report["workload_reference"] = (
            f"test/initramfs/src/benchmark/nginx/http_file{args.file_size // 1024}KB_bw/host.sh"
        )

    def measure(process, log_path, deadline):
        report["workload"] = http_load(args.requests, args.concurrency,
                                       args.polling == "concurrent", target_address, source_ip,
                                       first_port, process, log_path, deadline, path, body)
        if args.file_backend:
            for size in (4096, 32768, 65536):
                expected = (pattern * (size // len(pattern) + 1))[:size]
                request_http(f"/{size}bytes.html", 200, expected, deadline,
                             address=target_address)
            request_http("/short.html", 200, b"abcde", deadline, address=target_address)
            request_http("/missing.html", 404, b"file not found", deadline,
                         address=target_address)
            report["file_checks"] = [4096, 32768, 65536, "short", "missing"]

    try:
        ephemeral = Path("/proc/sys/net/ipv4/ip_local_port_range")
        ephemeral_first, ephemeral_last = map(int, ephemeral.read_text().split())
        if first_port <= ephemeral_last and ephemeral_first <= last_port:
            raise ValueError("the source port range must not overlap the ephemeral range used by probes")
        target = Path(json.loads(command_output(
            "cargo", "metadata", "--format-version", "1", "--no-deps", directory=directory,
        ))["target_directory"])
        polling = {
            "manual": "",
            "background": "background-net",
            "concurrent": "concurrent-http",
        }[args.polling]
        selected = [polling, f"file-{args.file_backend}" if args.file_backend else ""]
        selected = ",".join(filter(None, selected))
        features = ["--features", selected] if selected else []
        scheme = ["--scheme", "tap"] if args.network == "tap" else []
        with tempfile.TemporaryDirectory(prefix="asterinas-http-") as scratch:
            qemu_args = "-accel kvm"
            if args.file_backend == "ext2":
                disk = Path(scratch) / "files.ext2"
                format_volume(disk)
                qemu_args += (f" -drive file={disk},format=raw,if=none,id=files"
                              " -device virtio-blk-pci,drive=files,disable-legacy=on")
            guest_log, _ = run_guest(
                ["cargo", "osdk", "run", *features, *scheme, f"--qemu-args={qemu_args}",
                 "--kcmd-args=loglevel=error", "--kcmd-args=libos.component_trace"],
                directory, None, args.timeout, probe=measure,
            )
        required = {"ostd", "picoserve"}
        excluded = {"aster-core"}
        if args.file_backend == "ext2":
            required.update(("aster-block", "aster-ext2"))
            excluded.add("aster-ramfs")
        elif args.file_backend == "ramfs":
            required.add("aster-ramfs")
            excluded.update(("aster-block", "aster-ext2"))
        else:
            excluded.update(("aster-block", "aster-ext2", "aster-ramfs"))
        inspect_elf(target, "picoserve", ("picoserve::",),
                    tuple(name.replace("-", "_") + "::" for name in sorted(excluded)))
        image = record_image(target, APP, guest_log)
        report["image"] = image
        packages = {line.split()[0] for line in image["target_packages"]}
        if not required <= packages or excluded & packages:
            raise RuntimeError(f"unexpected HTTP target dependencies: {sorted(packages)}")
        workload = report["workload"]
        if workload["verified_responses"] != args.requests:
            raise RuntimeError(f"HTTP acceptance failed: {workload}")
    except (RuntimeError, OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        report["error"] = str(error)
        raise
    finally:
        args.report.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
