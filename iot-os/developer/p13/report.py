# SPDX-License-Identifier: MPL-2.0
"""Recompute P13 evidence from archived configuration, guest and build records."""
import csv
import hashlib
import json
import math
from pathlib import Path
import re
import sys
import tomllib

if not __debug__:
    raise SystemExit("run with assertions")
base = Path(sys.argv[1])
profiles = [
    "manual",
    "S6",
    "custom",
    "S1",
    "S2",
    "S3",
    "S4",
    "S5",
    "S7",
    "S8",
    "temperature",
    "industry",
    "standard",
    "extensions",
    "cooperative",
    "quantum",
    "switch",
]


def read(path):
    return path.read_bytes().decode(errors="replace").replace("\r\n", "\n")


def perc(values, q):
    return sorted(values)[math.ceil(len(values) * q) - 1]


def serial(d):
    f = d / "run.uart"
    raw = read(f if f.exists() else d / "kernel.uart")
    assert raw.count("IOT DONE") == 1, d
    return raw


def save(name, rows):
    with (base / name).open("w", newline="") as f:
        csv.writer(f, lineterminator="\n").writerows(rows)


def load(path):
    return json.loads(read(path))


cost = [
    [
        "arch",
        "case",
        "text",
        "data",
        "bss",
        "image",
        "slack",
        "heap_start",
        "heap_peak",
        "heap_end",
        "stack_reserved",
        "clients",
        "config_lines",
        "generation_ns",
        "cold_ns",
        "cached_ns",
    ]
]
perf = [["arch", "case", "clock", "metric", "count", "p50", "p95", "max", "unit"]]


def metric(arch, name, mode, label, nums, unit):
    perf.append(
        [arch, name, mode, label, len(nums), perc(nums, 0.5), perc(nums, 0.95), max(nums), unit]
    )


def verify_wire(d, rows):
    from collections import Counter
    import struct

    sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tests"))
    from capture import checked, packets

    req, rep = Counter(), Counter()
    for r in rows:
        device, seq, value, status, lane, wait = [
            int(r[k]) for k in ("device", "sequence", "reading", "status", "lane", "wait_ticks")
        ]
        head = struct.pack("!2sBBI", b"GW", device, 1, seq)
        req[head + struct.pack("!I", value)] += 1
        rep[head + struct.pack("!BBHI", status, lane, wait, value if status < 2 else 0)] += 1
    probe = 0
    arp = set()
    guest, host = bytes([10, 0, 2, 15]), bytes([10, 0, 2, 2])
    for frame in packets(d / "network.pcap"):
        if frame[12:14] == b"\x08\x06":
            arp.add(frame[21])
            continue
        assert frame[12:14] == b"\x08\x00"
        ip = frame[14:34]
        assert checked(ip) and ip[9] == 17
        udp = frame[34 : 14 + int.from_bytes(ip[2:4], "big")]
        assert len(udp) == int.from_bytes(udp[4:6], "big")
        ok = checked(ip[12:] + bytes([0, 17]) + udp[4:6] + udp)
        if ip[12:] == guest + host:
            assert ok and udp[:2] == b"\x27\x66"
            rep[udp[8:]] -= 1
        else:
            assert ip[12:] == host + guest and udp[2:4] == b"\x27\x66"
            assert ok or udp[6:8] == bytes(2)
            if udp[8:] == b"arp":
                probe += 1
                assert probe == 1 and "x86_64" in d.parts
                continue
            req[udp[8:]] -= 1
    assert {1, 2} <= arp and not any(req.values()) and not any(rep.values())


def execution(arch, case, d, mode):
    log = serial(d)
    if case in ("manual", "S6", "custom"):
        assert "IOT FRAMES free=256" in log
        assert "IOT PLACEMENT first=" + ("64" if case == "custom" else "0") in log
        vals = list(map(int, read(d / "roundtrip-ns.txt").split()))
        assert len(vals) == 32
        metric(arch, case, mode, "serial_rtt", vals, "ns")
    if case == "temperature":
        assert "EXT OUTPUT [29, 1030, 3200, 2028]" in log
        counter = int(re.search(r"IOT EVENT count=4 period=3 counter=(\d+)", log)[1])
        metric(arch, case, mode, "4_events", [counter], "counter")
    if case == "switch":
        ticks = int(re.search(r"EXT OUTPUT \[4096, (\d+)\]", log)[1])
        metric(arch, case, mode, "4096_yields", [ticks], "tick")
    if case == "industry":
        rows = list(csv.DictReader((d / "packets.csv").open()))
        assert len(rows) == 74
        verify_wire(d, rows)
        codes = [int(r["status"]) for r in rows]
        assert codes[:8] == [0, 1, 1, 3, 4, 5, 5, 0] and codes[-2:] == [1, 0]
        assert {int(r["sequence"]) for r in rows[8:-2]} == set(range(10, 74))
        ok = [r for r in rows if r["status"] in ("0", "1")]
        assert {r["lane"] for r in ok} == {"0", "1"}
        assert all(int(r["status"]) == int(int(r["reading"]) >= 80) for r in ok)
        assert all(r["lane"] == "255" for r in rows if r["status"] == "2")
        assert 0 < codes.count(2) < 64
        assert f"handled={74-codes.count(2)} busy={codes.count(2)}" in log
        for code in range(6):
            sample = [int(r["rtt_ns"]) for r in rows if int(r["status"]) == code]
            metric(arch, case, mode, "udp_status_" + str(code), sample, "ns")
        metric(arch, case, mode, "queue", [int(r["wait_ticks"]) for r in ok], "tick")
        print(arch, mode, "UDP", *[codes.count(i) for i in range(6)], "timeouts 0")
    return log


for arch in ("x86_64", "aarch64", "riscv64"):
    folder = base / "developer" / arch
    assert load(folder / "before.json") == load(folder / "after.json")
    for case in profiles:
        d = folder / case
        log = execution(arch, case, d, "icount" if arch == "aarch64" else "functional")
        if case in ("manual", "S6", "custom", "temperature", "industry", "switch"):
            execution(arch, case, d / "wall", "wall")
        for marker in {
            "standard": ["EXT ORDER 321", "EXT OUTPUT [6, 13]", "EXT LABEL 2", "offset=16"],
            "extensions": ["EXT ORDER 231", "EXT OUTPUT [10, 999]", "EXT LABEL 202", "offset=64"],
            "cooperative": ["EXT OUTPUT [0]", "quantum=0"],
            "quantum": ["EXT OUTPUT [1]", "quantum=1"],
        }.get(case, []):
            assert marker in log, (case, marker)
        if case in ("cooperative", "quantum"):
            flag = int(case == "quantum")
            for i in range(1, 4):
                trial = read(d / f"attempt{i}.uart")
                assert trial.count("IOT DONE") == 1 and "EXT OUTPUT [42]" in trial
                assert f"EXT ORDER 211 finalized=3 tag=1 quantum={flag}" in trial
                marker = f"EXT OUTPUT [{flag}]"
                assert (trial.index("EXT OUTPUT [42]") < trial.index(marker)) == bool(flag)
        if case == "manual":
            data = read(d / "size.txt")
            size = list(map(int, data.splitlines()[0].split()))
            span = int(re.search(r"([0-9a-fA-F]+) A iot_image", data)[1], 16)
            generation = lines = clients = 0
        else:
            report = load(d / "size.json")
            size = [report[k] for k in ("text", "data", "bss")]
            span = report["iot_image"]
            assert report["slack"] == 3145728 - span and report["iot_stacks"] == 4194304
            spec = load(d / "plan.json")
            audit = load(d / "clients.json")
            clients = len(audit)
            assert set(audit) == {node for node in spec["graph"] if node.startswith("ext-")}
            lock = read(d / "boot.lock")
            assert hashlib.sha256(lock.encode()).hexdigest() == report["lock_sha256"]
            exts = [p for p in tomllib.loads(lock)["package"] if p["name"].startswith("ext-")]
            assert all(p["dependencies"] == ["iot-api"] for p in exts)
            assert set(audit) == {p["name"] for p in exts}
            symbols = read(d / "symbols.txt")
            assert ("aster_iot::net::datagram::" in symbols) == (case == "industry"), (arch, case)
            if case in ("S6", "custom"):
                assert ("ext_memory" in symbols) == (case == "custom")
            if case in ("S1", "S2", "S3", "S4", "S5", "S6", "S7", "S8"):
                assert clients == 0
            lines = sum(bool(line.strip()) for line in read(d / "system.toml").splitlines())
            generation = int(read(d / "generation-ns.txt"))
        assert span <= 3145728
        match = re.search(r"IOT HEAP .*?start=(\d+) peak=(\d+) end=(\d+)", log)
        heap = list(map(int, match.groups())) if match else ["NA"] * 3
        times = (
            dict(line.split() for line in read(d / "build-ns.txt").splitlines())
            if (d / "build-ns.txt").exists()
            else {}
        )
        if case in ("manual", "S6", "custom"):
            assert set(times) == {"cold", "cached"} and match
            print(arch, case, *size, span, 3145728 - span, heap, times)
        cost.append(
            [
                arch,
                case,
                *size,
                span,
                3145728 - span,
                *heap,
                4194304,
                clients,
                lines,
                generation,
                times.get("cold", "NA"),
                times.get("cached", "NA"),
            ]
        )
    assert read(folder / "base.lock") == read(folder / "S6/boot.lock")
    assert read(folder / "memory.lock") == read(folder / "custom/boot.lock")
    print("PASS", arch, len(profiles), "systems")
assert read(base / "gates.txt").count("BLOCK ") == 10
save("systems.csv", cost)
save("performance.csv", perf)
