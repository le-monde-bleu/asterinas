# SPDX-License-Identifier: MPL-2.0

"""Verify Redis connections and optionally time verified requests on a test instance."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, contextmanager
import json
from math import ceil
from pathlib import Path
import socket
import sys
from threading import Barrier
import time
import uuid


@contextmanager
def connection(address, timeout):
    with socket.create_connection(address, timeout=timeout) as stream:
        stream.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        with stream.makefile("rb") as reader:
            yield stream, reader


def send_command(wire, arguments):
    stream, reader = wire
    request = [f"*{len(arguments)}\r\n".encode()]
    for value in arguments:
        request.extend((f"${len(value)}\r\n".encode(), value, b"\r\n"))
    stream.sendall(b"".join(request))
    return reader


def command(wire, arguments, expected):
    reader = send_command(wire, arguments)
    for line in expected:
        reply = reader.readline(len(line) + 1)
        if reply != line:
            raise RuntimeError(f"{arguments[0]!r}: expected {line!r}, received {reply!r}")


def verify_connections(address, timeout, key):
    value = b"asterinas-libos"
    expected = (f"${len(value)}\r\n".encode(), value + b"\r\n")
    with connection(address, timeout) as writer, connection(address, timeout) as reader:
        command(writer, (b"PING",), (b"+PONG\r\n",))
        command(writer, (b"SET", key, value), (b"+OK\r\n",))
        command(writer, (b"GET", key), expected)
        command(reader, (b"GET", key), expected)
    with connection(address, timeout) as reconnected:
        command(reconnected, (b"GET", key), expected)


def request_latencies(wire, count, arguments, expected, start_together):
    samples = []
    start_together.wait()
    for _ in range(count):
        start = time.perf_counter_ns()
        command(wire, arguments, expected)
        samples.append(time.perf_counter_ns() - start)
    return time.perf_counter_ns(), samples


def measure(executor, wires, requests, arguments, expected, timeout):
    each, remainder = divmod(requests, len(wires))
    start_ns = 0

    def record_start():
        nonlocal start_ns
        start_ns = time.perf_counter_ns()

    start_together = Barrier(len(wires) + 1, action=record_start, timeout=timeout)
    runs = [
        executor.submit(
            request_latencies, wire, each + (index < remainder), arguments[index],
            expected[index], start_together,
        )
        for index, wire in enumerate(wires)
    ]
    start_together.wait()
    results = [run.result() for run in runs]
    elapsed = (max(end_ns for end_ns, _ in results) - start_ns) / 1_000_000_000
    samples = [sample for _, batch in results for sample in batch]
    samples.sort()
    return {
        "verified_responses": len(samples),
        "wall_seconds": elapsed,
        "requests_per_second": len(samples) / elapsed,
        "p95_ms": samples[ceil(0.95 * len(samples)) - 1] / 1_000_000,
        "p99_ms": samples[ceil(0.99 * len(samples)) - 1] / 1_000_000,
    }


def benchmark(address, timeout, requests, keys):
    clients = len(keys)
    values = [f"{index:03x}".encode() for index in range(clients)]
    expected_values = [
        (f"${len(value)}\r\n".encode(), value + b"\r\n") for value in values
    ]
    with ExitStack() as stack:
        wires = [stack.enter_context(connection(address, timeout)) for _ in keys]
        executor = stack.enter_context(ThreadPoolExecutor(max_workers=clients))
        return {
            "PING": measure(
                executor, wires, requests, [(b"PING",)] * clients, [(b"+PONG\r\n",)] * clients,
                timeout,
            ),
            "SET": measure(
                executor, wires, requests, [(b"SET", key, value) for key, value in zip(keys, values)],
                [(b"+OK\r\n",)] * clients, timeout,
            ),
            "GET": measure(
                executor, wires, requests, [(b"GET", key) for key in keys], expected_values,
                timeout,
            ),
        }


def delete_test_keys(address, timeout, keys):
    with connection(address, timeout) as wire:
        reader = send_command(wire, (b"DEL", *keys))
        reply = reader.readline(64)
        if not reply.startswith(b":") or not reply.endswith(b"\r\n"):
            raise RuntimeError(f"DEL: unexpected reply {reply!r}")
        count = reply[1:-2]
        if not count.isdigit() or int(count) > len(keys):
            raise RuntimeError(f"DEL: unexpected reply {reply!r}")



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=6379)
    parser.add_argument("--timeout", type=float, default=5.0, help="Socket timeout in seconds")
    parser.add_argument("--requests", type=int, default=0, help="Requests per command, or 0 for smoke only")
    parser.add_argument("--clients", type=int, default=20)
    parser.add_argument("--report", type=Path)
    args = parser.parse_args()
    if not 1 <= args.port <= 65535 or not 0 < args.timeout < float("inf"):
        parser.error("provide a valid port and a positive finite socket timeout")
    if args.clients < 1 or (args.requests != 0 and args.requests < args.clients):
        parser.error("clients must be positive and requests must be zero or at least clients")

    address = (args.host, args.port)
    prefix = f"asterinas-libos:{uuid.uuid4().hex}:".encode()
    smoke_key = prefix + b"smoke"
    keys = [prefix + str(index).encode() for index in range(args.clients)] if args.requests else []
    try:
        verify_connections(address, args.timeout, smoke_key)
        result = {"host": args.host, "port": args.port, "connection_check": "passed"}
        if args.requests:
            result["requests_per_command"] = args.requests
            result["clients"] = args.clients
            result["commands"] = benchmark(address, args.timeout, args.requests, keys)
    finally:
        unwinding = sys.exc_info()[0] is not None
        try:
            delete_test_keys(address, args.timeout, (smoke_key, *keys))
        except (OSError, RuntimeError) as error:
            if not unwinding:
                raise
            print(f"Could not clean up test keys: {error}", file=sys.stderr)
    output = json.dumps(result, indent=2) + "\n"
    if args.report:
        args.report.write_text(output, encoding="utf-8")
    print(output, end="")


if __name__ == "__main__":
    main()
