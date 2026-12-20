# SPDX-License-Identifier: MPL-2.0
"""Closed-loop waves over the same P3 NIC. Keep the raw samples, including refusals."""
import csv
from pathlib import Path
import re
import socket
import struct
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from board import Board, QEMU, OUT

clock = time.monotonic_ns


def request(seq, kind):
    data = bytes((seq % 101, 22, 33, 44)) if kind == 3 else struct.pack("!I", seq % 2)
    return struct.pack("!2sBBI", b"IO", 2, kind, seq) + data


def exercise(s, writer):
    # Flush address resolution before measuring. A stale repeat must not mutate state.
    s.send(b"resolve")
    time.sleep(0.15)
    warm = request(1, 4)
    for status in (0, 1):
        s.send(warm)
        data = s.recv(256)
        assert data[:8] == warm[:8] and data[8] == status, data
    seq = 2
    refusals = successes = 0
    for phase, waves, reports in (("idle", 50, 0), ("mixed", 50, 6),
                                   ("burst", 12, 10), ("recover", 2, 0)):
        for wave in range(waves):
            pending = {}
            batch = []
            for kind in [3]*reports + [4, 4]:
                msg = request(seq, kind)
                pending[seq] = msg, clock()
                s.send(msg)
                seq += 1
            while pending:
                try:
                    data = s.recv(256)
                except TimeoutError:
                    for ident, (msg, start) in pending.items():
                        writer.writerow([phase, wave, ident, msg[3], "timeout", start, clock(), -1])
                    raise
                end = clock()
                assert len(data) == 16
                ident = int.from_bytes(data[4:8], "big")
                msg, start = pending.pop(ident)
                assert data[:8] == msg[:8] and data[8] in (0, 2)
                wait, value = struct.unpack("!HI", data[10:])
                if data[8] == 0:
                    successes += 1
                    assert value == sum(msg[8:])
                else:
                    refusals += 1
                    assert phase == "burst" and value == 0
                batch.append((phase, wave, ident, msg[3], data[8], start, end, wait))
            writer.writerows(batch)
    assert refusals > 0
    return successes, refusals


def run(name):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as tmp:
        tmp.bind(("127.0.0.1", 0))
        port = tmp.getsockname()[1]
    cmd = QEMU.copy()
    idx = cmd.index("-nic")
    cmd[idx:idx+2] = ["-netdev", f"user,id=n,hostfwd=udp:127.0.0.1:{port}-10.0.2.15:10086",
                      "-device", "ne2k_isa,netdev=n,iobase=0x300,mac=52:54:00:12:34:56"]
    QEMU[:] = cmd
    b = Board(name)
    try:
        b.marker(b"IOT READY mixed")
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            s.connect(("127.0.0.1", port))
            s.settimeout(3)
            with (OUT / (name+".csv")).open("w", newline="") as f:
                writer = csv.writer(f, lineterminator="\n")
                writer.writerow("phase wave id kind status sent_ns recv_ns wait_ticks".split())
                ok, busy = exercise(s, writer)
        b.proc.stdin.write(b"\x00")
        b.marker(b"IOT DONE")
        assert b.proc.wait(timeout=10) == 33
        text = b.log.decode(errors="replace")
        assert f"IOT BATCH peak=8 busy={busy} stale=1" in text
        jobs = list(map(int, re.findall(r"IOT JOBS (\d+)", text)))
        assert sum(jobs) == ok+1 and min(jobs) > 0, jobs
        for line in text.splitlines():
            if line.startswith(("IOT MIX", "IOT BATCH", "IOT JOBS", "IOT LAG")):
                print(line)
        print("PASS", name, "ok", ok, "busy", busy, flush=True)
    finally:
        if b.proc.poll() is None:
            b.proc.kill()
            b.proc.wait()
            b.log.extend(b.proc.stdout.read())
            print(bytes(b.log[-460:]), flush=True)
        (OUT / (name+".uart")).write_bytes(b.log)


if __name__ == "__main__":
    run(sys.argv[2])
