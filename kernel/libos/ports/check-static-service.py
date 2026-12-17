#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Check a running LibOS service on a loopback-only QEMU forwarded port."""

import argparse
import http.client
import re
import socket
import subprocess
from pathlib import Path


def require(condition, message):
    if not condition:
        raise SystemExit(message)


def benchmark(command):
    result = subprocess.run(command, text=True, capture_output=True, timeout=120)
    print(result.stdout)
    print(result.stderr)
    result.check_returncode()
    return result.stdout


def redis(port, count, clients):
    with socket.create_connection(("127.0.0.1", port), timeout=5) as sock:
        with sock.makefile("rb") as stream:
            sock.sendall(b"SET libos-check value\r\nGET libos-check\r\nDEL libos-check\r\n")
            require(stream.read(20) == b"+OK\r\n$5\r\nvalue\r\n:1\r\n", "Redis round trip failed")
    output = benchmark([
        "redis-benchmark", "-h", "127.0.0.1", "-p", str(port),
        "-n", str(count), "-c", str(clients), "-t", "set,get", "--csv",
    ])
    for name in ("SET", "GET"):
        require(re.search(rf'^"{name}","[1-9]', output, re.M), f"missing {name} result")


def nginx(port, count, clients):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        connection.request("GET", "/index.html")
        response = connection.getresponse()
        require(response.status == 200 and response.read() == b"N" * 32768, "wrong static file")
    finally:
        connection.close()
    output = benchmark([
        "ab", "-n", str(count), "-c", str(clients),
        f"http://127.0.0.1:{port}/index.html",
    ])
    for field, value in (("Complete requests", count), ("Failed requests", 0),
                         ("Document Length", "32768 bytes")):
        require(re.search(rf"^{field}:\s+{value}\s*$", output, re.M), f"unexpected {field}")
    require("Non-2xx responses:" not in output, "unexpected HTTP status")


def sqlite(log):
    output = log.read_text(errors="replace")
    require("SQLITE_BENCH_BEGIN 1 65536 " in output, "wrong benchmark parameters")
    require("Verification Hash: 111130 1e792c9db61996c477b8ab5ce2d690052e8dae74824a430a" in output,
            "SQLite verification hash mismatch")
    require("SQLITE_BENCH_END 0 " in output, "SQLite did not finish")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", choices=["redis", "nginx", "sqlite"])
    parser.add_argument("--port", type=int)
    parser.add_argument("--log", type=Path)
    parser.add_argument("-n", type=int, default=1000)
    parser.add_argument("-c", type=int, default=10)
    args = parser.parse_args()
    if args.app == "sqlite":
        if not args.log:
            parser.error("SQLite needs --log SERIAL_LOG")
        sqlite(args.log)
    else:
        if not args.port or not 1 <= args.c <= args.n:
            parser.error("provide --port and use 1 <= clients <= requests")
        (redis if args.app == "redis" else nginx)(args.port, args.n, args.c)
    print(f"{args.app} verified")
