#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Check a running Memcached guest and run the Asterinas memaslap cases."""

import argparse
import json
from pathlib import Path
import re
import socket
import subprocess


CASES = {
    "t8_conc32_window10k": (8, 32, "10k"),
    "t8_conc32_window20k": (8, 32, "20k"),
    "t16_conc64_window10k": (16, 64, "10k"),
}
KEY = b"asterinas-libos-smoke"
SUMMARY = re.compile(r"^Run time: ([\d.]+)s Ops: (\d+) TPS: (\d+)\b", re.MULTILINE)
COUNTERS = re.compile(r"^(cmd_get|cmd_set|get_misses):\s+(\d+)\s*$", re.MULTILINE)
CLIENT_ERROR = re.compile(r"\b(?:error|failed|timed out|timeout)\b", re.IGNORECASE)


def smoke(address):
    for body in (b"a\0bcd", b"replacement"):
        with socket.create_connection(address, timeout=4) as conn, conn.makefile("rb") as reply:
            conn.sendall(b"set " + KEY + b" 0 0 %d\r\n" % len(body) + body + b"\r\n")
            if reply.readline() != b"STORED\r\n":
                raise RuntimeError("Memcached refused the smoke test value")

        with socket.create_connection(address, timeout=4) as conn, conn.makefile("rb") as reply:
            conn.sendall(b"get " + KEY + b"\r\nget asterinas-libos-smoke-missing\r\n")
            expected = b"VALUE " + KEY + b" 0 %d\r\n" % len(body) + body + b"\r\nEND\r\nEND\r\n"
            if reply.read(len(expected)) != expected:
                raise RuntimeError("Memcached readback or cache-miss response differed")

    with socket.create_connection(address, timeout=4) as conn, conn.makefile("rb") as reply:
        conn.sendall(b"stats\r\nversion\r\n")
        stats = {}
        for _ in range(1024):
            line = reply.readline(4096)
            if line == b"END\r\n":
                break
            fields = line.strip().split(maxsplit=2)
            if len(fields) != 3 or fields[0] != b"STAT":
                raise RuntimeError("Memcached returned an invalid stats line")
            stats[fields[1]] = fields[2]
        else:
            raise RuntimeError("Memcached stats response did not terminate")
        if stats.get(b"threads") != b"4" or reply.readline() != b"VERSION 1.6.42\r\n":
            raise RuntimeError("Memcached did not report the expected worker count and version")


def run_case(address, client, output, name):
    threads, concurrency, window = CASES[name]
    host, port = address
    command = [
        client, "-s", f"{host}:{port}", "-t", "30s", "-T", str(threads),
        "-c", str(concurrency), "-w", window, "-S", "1s",
    ]
    log_path = output / f"{name}.log"
    report_path = output / f"{name}.json"
    report = {"command": command, "timed_out": False}
    try:
        smoke(address)
        report["smoke_before"] = "passed"
        with log_path.open("wb") as log:
            result = subprocess.run(command, stdout=log, stderr=subprocess.STDOUT, timeout=90)
        report["exit_status"] = result.returncode
        log_text = log_path.read_text(encoding="utf-8", errors="replace")
        report["diagnostic_lines"] = [line for line in log_text.splitlines() if CLIENT_ERROR.search(line)]
        report.update({label: int(value) for label, value in COUNTERS.findall(log_text)})
        match = SUMMARY.search(log_text)
        if match is not None:
            seconds, operations, ops_per_second = match.groups()
            report.update(seconds=float(seconds), operations=int(operations), ops_per_second=int(ops_per_second))
        if (result.returncode != 0 or match is None or report["operations"] == 0
                or report["diagnostic_lines"]):
            raise RuntimeError(f"memaslap failed to complete {name}. See {log_path}")
        smoke(address)
        report["smoke_after"] = "passed"
    except subprocess.TimeoutExpired:
        report["timed_out"] = True
        raise
    finally:
        report_path.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", help="IPv4 address of the running Memcached guest")
    parser.add_argument("output", type=Path, help="new directory for client logs and results")
    parser.add_argument("--port", type=int, default=11211)
    parser.add_argument("--client", default="memaslap")
    parser.add_argument("--case", choices=CASES, action="append", dest="cases")
    parser.add_argument("--quick", action="store_true", help="only check protocol behavior")
    args = parser.parse_args()
    if args.cases and len(set(args.cases)) != len(args.cases):
        parser.error("each benchmark case can only be selected once")
    socket.inet_pton(socket.AF_INET, args.host)
    address = (args.host, args.port)
    args.output.mkdir()
    if args.quick:
        smoke(address)
        print("Cross-connection SET/GET, overwrite, reconnect and cache miss passed")
        return
    for name in args.cases or CASES:
        run_case(address, args.client, args.output, name)


if __name__ == "__main__":
    main()
