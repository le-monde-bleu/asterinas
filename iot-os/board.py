# SPDX-License-Identifier: MPL-2.0
"""Run the P2 QEMU matrix with only the Python standard library."""
import os
import re
import select
import struct
import subprocess
import sys
import time
from contextlib import contextmanager
from pathlib import Path

OUT = Path(sys.argv[1])
QEMU = ("qemu-system-x86_64 -machine q35 -bios /root/ovmf/release/OVMF.fd "
        "-m 512M -smp 1 -display none -monitor none -serial stdio -nic none "
        "-no-reboot -device isa-debug-exit,iobase=0xf4,iosize=0x04").split()
QEMU += (["-accel", "kvm", "-cpu", "host"] if os.access("/dev/kvm", os.W_OK)
         else ["-accel", "tcg", "-cpu", "max"])


ARCH = os.environ.get("IOT_ARCH", "x86_64")
EXT = {"x86_64": ".iso", "aarch64": ".qemu_bin", "riscv64": ".elf"}[ARCH]
PCI = ARCH != "x86_64"
if ARCH == "riscv64":
    QEMU = ("qemu-system-riscv64 -machine virt -cpu rv64 -m 512M -smp 1 -accel tcg "
            "-display none -monitor none -serial stdio -nic none -no-reboot").split()
if ARCH == "aarch64":
    QEMU = ("qemu-system-aarch64 -machine virt,gic-version=3,highmem=off -cpu cortex-a72 "
            "-m 512M -smp 1 -accel tcg -display none -monitor none -serial stdio -nic none -no-reboot").split()
# TCG may spend nearly all guest time catching up on timer interrupts
# under CPU contention. Use instruction time only for functional tests.
if ARCH == "aarch64" and os.environ.get("IOT_ARM_ICOUNT") == "1":
    QEMU.extend(["-icount", "shift=2,sleep=off"])
NIC = ("ne2k_pci,addr=0x1" if PCI else "ne2k_isa,iobase=0x300") + ",netdev=n,mac=52:54:00:12:34:56"
SUCCESS = 0 if PCI else 33


def message(kind, value=0):
    return struct.pack("<HHI", 0x4657, kind, value)


def request(value):
    return b"\x05\x02WF\x39localhost\x42\x27\x66\x49/moisture\xff" + struct.pack("<I", value)


def response(value):
    return b"POST /moisture HTTP/1.1\r\nHost: localhost:10086\r\n\r\n" + struct.pack("<I", value)


class Board:
    def __init__(self, name):
        self.log = bytearray()
        self.pending = bytearray()
        self.proc = subprocess.Popen(QEMU + ["-kernel" if PCI else "-cdrom",
                                             str(OUT / (name + EXT))],
                                     stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                     stderr=subprocess.STDOUT, bufsize=0)

    def read(self, size, deadline):
        while len(self.pending) < size:
            if not select.select([self.proc.stdout], [], [], max(0, deadline-time.monotonic()))[0]:
                raise TimeoutError(self.log[-240:])
            data = os.read(self.proc.stdout.fileno(), 8192)
            if not data:
                raise EOFError(self.log[-240:])
            self.log.extend(data)
            self.pending.extend(data)
        data = bytes(self.pending[:size])
        del self.pending[:size]
        return data

    def marker(self, marker):
        deadline = time.monotonic() + 240
        line = bytearray()
        while True:
            b = self.read(1, deadline)
            line.extend(b)
            if b == b"\n":
                if marker in line:
                    return
                line.clear()

    def batch(self, *frames, fragmented=False, reject=False):
        data = bytes([255 if reject else len(frames)]) + b"".join(frames)
        if fragmented:
            for b in data:
                self.proc.stdin.write(bytes([b]))
                time.sleep(.002)
        else:
            self.proc.stdin.write(data)
        deadline = time.monotonic() + 10
        return [self.read(self.read(1, deadline)[0], deadline)
                for _ in range(1 if reject else len(frames))]


@contextmanager
def device(policy, role, repeat="", variant=""):
    name = policy + "-" + role
    name += variant
    board = Board(name + repeat if repeat == "-slice" else name)
    try:
        if role != "base":
            board.marker(b"IOT READY " + role.split("-")[0].encode())
        yield board
        if role != "base":
            board.proc.stdin.write(b"\0")
        board.marker(b"IOT DONE")
        assert board.proc.wait(timeout=10) == SUCCESS
        expected_order = b"213" if variant in ("-exit", "-combined") else b"123" if policy == "fifo" else b"231"
        assert board.log.count(b"IOT LIFE live=1 finalized=6 rollback=ok") == 1
        assert board.log.count(b"IOT ROUTE create=8 mismatch=reject tick=ok") == 1
        assert b"IOT ORDER " + expected_order in board.log
        if variant in ("-counted", "-combined"):
            assert re.search(rb"IOT DISPATCH root=[1-9]\d* metadata=16", board.log)
        else:
            assert b"IOT DISPATCH" not in board.log
        assert b"IOT INIT policy=" + policy.encode() in board.log
        assert b"IOT MIGRATED " + (b"54" if policy == "fifo" else b"45") in board.log
        if role != "base":
            assert b"IOT UART exclusive" in board.log
        assert b"IOT IRQ " in board.log
        assert b"IOT SAFE pool=256 stale=reject device=reject rollback=ok" in board.log
        if repeat == "-slice":
            assert re.search(rb"IOT SLICE requests=[1-9]", board.log)
        else:
            assert b"IOT SLICE" not in board.log
        if role == "actuator":
            assert b"IOT STACK stable=1015" in board.log
        if role == "monitor":
            assert b"IOT SAMPLE " in board.log
        if role.startswith("gateway"):
            assert b"IOT FRAMES free=256" in board.log
            offset = 224 if variant in ("-combined", "-reverse") else 0
            assert f"IOT PLACEMENT first={offset}".encode() in board.log
            counts = [int(n) for n in re.findall(rb"IOT WORKER \d+ (\d+)", board.log)]
            width = 1 if role.endswith("single") else 3
            assert len(counts) == width and min(counts) > 0
            expected = f"IOT POOL peak={width} busy=1 wakes={sum(counts)}"
            assert expected.encode() in board.log, board.log[-300:]
        print("PASS", name + repeat, flush=True)
    finally:
        if board.proc.poll() is None:
            board.proc.kill()
            board.proc.wait()
        (OUT / (name + repeat + ".uart")).write_bytes(board.log)


def gateway(g, width):
    assert g.batch(reject=True) == [b"busy"]
    assert g.batch(bytes(32)) == [b"bad"]
    assert g.batch(request(0xff0a0d00), fragmented=True) == [response(0xff0a0d00)]
    for start in range(0, 1000, width):
        values = range(start, min(1000, start + width))
        assert g.batch(*map(request, values)) == list(map(response, values)), start


def link(m, a, g):
    dry, wet, ack, empty = map(message, [5, 6, 7, 8])
    assert a.batch(reject=True) == [b"busy"]
    assert a.batch(bytes(8), wet) == [b"bad", b""]
    assert m.batch(message(5, 0xffffffff)) == [b"bad"]
    assert m.batch(message(3, 30), message(3, 29), fragmented=True) == [b"", dry]
    for value, expected in [(50, b""), (51, wet), (30, b""), (29, dry),
                            (25, b""), (65, wet)]:
        if value == 50:
            assert a.batch(dry, dry) == [b"", b""]
        alert, = m.batch(message(3, value))
        assert alert == expected
        if alert:
            assert a.batch(alert) == [ack if alert == wet else b""]
        assert g.batch(request(value)) == [response(value)]
    assert a.batch(wet, message(4, 0), dry, wet) == [b"", b"", empty, b""]
    assert a.batch(message(4, 1), dry, wet, wet, fragmented=True) == [b"", b"", ack, b""]
    for _ in range(250):
        assert a.batch(dry, dry, wet, wet) == [b"", b"", ack, b""]


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("run without -O")
    print(" ".join(QEMU), flush=True)
    for policy in ("fifo", "priority"):
        with device(policy, "base", variant="-ring"):
            pass
    with device("priority", "gateway", variant="-ring") as g:
        gateway(g, 3)
    for policy, variant in [("priority", "-exit"), ("priority", "-passive"), ("fifo", "-counted")]:
        with device(policy, "base", variant=variant):
            pass
    for policy, variant in [("fifo", "-reverse"), ("priority", "-combined")]:
        with device(policy, "gateway", variant=variant) as g:
            gateway(g, 3)
    with device("fifo", "base", "-slice"):
        pass
    for policy in ("fifo", "priority"):
        for boot in range(2):
            with device(policy, "base", str(boot)):
                pass
        with device(policy, "gateway-single") as g:
            gateway(g, 1)
        with device(policy, "gateway") as g:
            with device(policy, "monitor") as m, device(policy, "actuator") as a:
                link(m, a, g)
            gateway(g, 3)
