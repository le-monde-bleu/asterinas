# SPDX-License-Identifier: MPL-2.0

"""Compare UDP polling in single-vCPU QEMU guests."""

import argparse
import json
import math
import os
import socket
import time
from functools import partial
from pathlib import Path

from smoke_test import (
    LIBOS, UDP_ADDRESS, cargo_features, cpu_ticks, qemu_cpu_thread,
    run_guest, wait_for_ready,
)


def measure_batch(client, sequence, count, burst, gap, deadline):
    sent = {}
    received = {}
    next_packet = 0
    while next_packet < count:
        end = min(next_packet + burst, count)
        for index in range(next_packet, end):
            remaining_time = deadline - time.monotonic()
            if remaining_time <= 0:
                raise TimeoutError("UDP workload exceeded the guest deadline")
            client.settimeout(min(remaining_time, 1))
            identifier = sequence + index
            payload = identifier.to_bytes(8, "big") + bytes(56)
            sent[identifier] = time.monotonic_ns()
            client.send(payload)
        limit = min(deadline, time.monotonic() + 0.25)
        remaining = end - next_packet
        while remaining and time.monotonic() < limit:
            client.settimeout(max(limit - time.monotonic(), 0.000001))
            try:
                reply = client.recv(2048)
            except TimeoutError:
                break
            if len(reply) != 64 or reply[8:] != bytes(56):
                raise RuntimeError("corrupt UDP echo")
            identifier = int.from_bytes(reply[:8], "big")
            if identifier in sent and identifier not in received:
                received[identifier] = time.monotonic_ns()
                if sequence + next_packet <= identifier < sequence + end:
                    remaining -= 1
        next_packet = end
        if gap:
            time.sleep(gap)

    samples = sorted((now - sent[key]) / 1e6 for key, now in received.items())
    return {
        "sent": count,
        "received": len(samples),
        "p95_ms": samples[math.ceil(len(samples) * 0.95) - 1] if samples else None,
        "status": "measured" if samples else "no-replies",
    }


def metrics(client, guest_deadline):
    token = time.monotonic_ns().to_bytes(8, "big")
    for _ in range(4):
        remaining = guest_deadline - time.monotonic()
        if remaining <= 0:
            break
        client.settimeout(min(remaining, 0.25))
        client.send(b"libos-network-poll-stats" + token)
        deadline = min(guest_deadline, time.monotonic() + 0.25)
        while time.monotonic() < deadline:
            client.settimeout(max(deadline - time.monotonic(), 0.000001))
            try:
                reply = client.recv(2048)
            except TimeoutError:
                break
            if len(reply) == 40 and reply.startswith(token):
                return [int.from_bytes(reply[i:i + 8], "big") for i in range(8, 40, 8)]
    raise TimeoutError("UDP polling metrics unavailable")

def probe(process, log, deadline, *, collect_metrics, burst_size):
    wait_for_ready(process, log, deadline, b"LibOS UDP echo ready")
    cpu = qemu_cpu_thread(process)
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as client:
        client.connect(UDP_ADDRESS)
        warmup = measure_batch(client, 0, 8, 1, 0.01, deadline)
        if not warmup["received"]:
            raise RuntimeError("UDP warm-up failed")
        results = {}
        for name, sequence, count, burst, gap in (
            ("sparse", 1000, 48, 1, 0.015),
            ("burst", 2000, 8 * burst_size, burst_size, 0.015),
        ):
            counts = metrics(client, deadline) if collect_metrics else None
            before = cpu_ticks(cpu)
            started = time.monotonic_ns()
            result = measure_batch(client, sequence, count, burst, gap, deadline)
            result["elapsed_ns"] = time.monotonic_ns() - started
            result["vcpu_ticks"] = cpu_ticks(cpu) - before
            if counts is not None:
                fields = ("device_notifications", "callback_polls", "background_polls", "budget_hits")
                result.update(
                    {key: after - before for key, before, after in zip(fields, counts, metrics(client, deadline))}
                )
            results[name] = result
        recovery = measure_batch(client, 100000, 8, 1, 0.01, deadline)
        if not recovery["received"]:
            raise RuntimeError("UDP echo did not recover after the burst")
        results["recovery"] = recovery
        return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--baseline", action="store_true")
    parser.add_argument("--repeats", type=int, default=3)
    parser.add_argument("--burst-size", type=int, default=16)
    args = parser.parse_args()
    if args.repeats <= 0 or args.burst_size <= 0:
        parser.error("--repeats and --burst-size must be positive")
    modes = (("manual", None), ("background", "background-net")) if args.baseline else (
        ("background", "background-net"), ("direct", "direct-net-poll"),
    )
    trials = []
    for repeat in range(args.repeats):
        for policy, feature in modes if repeat % 2 == 0 else reversed(modes):
            _, result = run_guest(
                ["cargo", "osdk", "run", "--kcmd-args=loglevel=error",
                 "--qemu-args=-name guest=udp-poll,debug-threads=on",
                 *cargo_features(feature, None if args.baseline else "net-poll-metrics")],
                LIBOS / "apps" / "udp-echo", None, 300,
                probe=partial(probe, collect_metrics=not args.baseline, burst_size=args.burst_size),
            )
            trials.append({"policy": policy, "repeat": repeat, "workloads": result})
            print(policy, repeat + 1, result, flush=True)
    args.report.write_text(
        json.dumps({
            "host_clock_ticks_per_second": os.sysconf("SC_CLK_TCK"),
            "burst_size": args.burst_size,
            "trials": trials,
        }, indent=2)
        + "\n", encoding="utf-8",
    )


if __name__ == "__main__":
    main()
