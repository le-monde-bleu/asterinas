# SPDX-License-Identifier: MPL-2.0
import csv, json, math, re, statistics, sys
from pathlib import Path

assert __debug__
out = Path(sys.argv[1]).resolve()
arches = ["x86_64", "aarch64", "riscv64"]
network = []
samples = []
summary = []


def read(d, op):
    log = (d / "run.uart").read_bytes().decode(errors="replace")
    assert "IOT DONE" in log and "panicked" not in log
    assert "-icount" not in json.loads((d / "qemu.json").read_text())
    assert "M4 live=1" in log and "pending=0" in log
    if op == "udp":
        assert "IOT DATAGRAM handled=30 busy=48" in log
        assert "M6 dispatch=30 failed=0" in log
    else:
        assert "EXT OUTPUT [29, 29, 86, 71]" in log
        assert "M6 dispatch=4 failed=0" in log
    return log


def add(arch, name, metric, unit, x):
    assert x
    x = sorted(x)
    # Only report p99 when there are at least 100 observations.
    summary.append(
        [
            arch,
            name,
            metric,
            unit,
            len(x),
            statistics.median(x),
            x[math.ceil(0.95 * len(x)) - 1],
            x[math.ceil(0.99 * len(x)) - 1] if len(x) >= 100 else "",
        ]
    )


for a in arches:
    for app in ["stats", "udp"]:
        for impl in ["time0", "time1", "workers", "lanes", "slab"]:
            name = app + "-" + impl
            stats = {}
            for i in range(10):
                d = out / "rounds" / a / str(i) / name
                assert (d / "image.sha256").read_text() == json.loads(
                    (out / "m7" / a / name / "size.json").read_text()
                )["image_sha256"]
                log = read(d, app)
                calls = {
                    k: (int(n), int(v))
                    for k, n, v in re.findall(
                        r"M7 op=(\w+) calls=(\d+) ticks=(\d+)", log
                    )
                }
                assert set(calls) == {
                    "enqueue",
                    "pick",
                    "alloc",
                    "free",
                    "route",
                    "event",
                }
                for k, (n, t) in calls.items():
                    if n == 0:
                        assert (
                            app == "udp"
                            and t == 0
                            and (
                                k == "event"
                                or (
                                    k in ("pick", "enqueue", "alloc", "free")
                                    and impl in ("time0", "time1", "slab")
                                )
                            )
                        )
                        samples.append([a, name, i, k, 0, 0, ""])
                        continue
                    assert t > 0
                    samples.append([a, name, i, k, n, t, t / n])
                    stats.setdefault(k, []).append(t / n)
                for k, v in re.findall(
                    r"(pages|peak|records|controller|scheduler)=(\d+)",
                    next(x for x in log.splitlines() if x.startswith("M7 pages=")),
                ):
                    stats.setdefault(k, []).append(int(v))
                if app == "udp":
                    with (d / "packets.csv").open() as f:
                        rows = list(csv.DictReader(f))
                    assert (
                        len(rows) == 74 and sum(r["status"] == "2" for r in rows) == 48
                    )
                    assert len(json.loads((d / "peers.json").read_text())) == 4
                    # Header, per-request status and latency were checked at reception.
                    # The four peer probes are a separate no-timeout functional control.
                    peers = json.loads((d / "peers.json").read_text())
                    ports = set()
                    for j, (port, query, reply) in enumerate(peers):
                        ports.add(port)
                        assert bytes.fromhex(reply)[:8] == bytes.fromhex(query)[:8]
                        assert bytes.fromhex(reply)[8] == j % 2
                        assert bytes.fromhex(reply)[12:] == bytes.fromhex(query)[8:]
                    assert len(ports) == 2
                    busy = sum(int(r["status"]) == 2 for r in rows)
                    reject = sum(int(r["status"]) > 2 for r in rows)
                    assert reject == 4 and len(rows) == 74
                    network.append(
                        [
                            a,
                            name,
                            i,
                            len(rows) + len(peers),
                            busy,
                            reject,
                            0,
                            busy / 78,
                            reject / 78,
                        ]
                    )
                    for row in rows:
                        key = "busy_rtt" if row["status"] == "2" else "reply_rtt"
                        stats.setdefault(key, []).append(int(row["rtt_ns"]))
            for k, x in stats.items():
                unit = (
                    "ns"
                    if k.endswith("rtt")
                    else (
                        "pages"
                        if k in ["pages", "peak"]
                        else (
                            "bytes"
                            if k in ["controller", "scheduler", "records"]
                            else "ticks/call"
                        )
                    )
                )
                add(a, name, k, unit, x)
for file, header, data in [
    ("samples", "arch case round op calls ticks mean", samples),
    ("performance", "arch case metric unit n median p95 p99", summary),
]:
    with (out / (file + ".csv")).open("w", newline="") as f:
        csv.writer(f, lineterminator="\n").writerows([header.split(), *data])
print("PASS 300 serial boots; 11700 UDP requests including peers")

with (out / "network.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows(
        [
            "arch case round received busy protocol_reject timeout busy_rate protocol_rate".split(),
            *network,
        ]
    )
