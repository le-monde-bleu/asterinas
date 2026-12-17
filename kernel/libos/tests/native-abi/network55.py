# SPDX-License-Identifier: MPL-2.0
"""Run on comp-research with a local QEMU user network and an isolated output path."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import hashlib
from pathlib import Path
import re
import socket
import subprocess
import time

p = argparse.ArgumentParser()
p.add_argument("image", type=Path)
p.add_argument("mode", choices=["tcp", "mem"])
p.add_argument("dest", type=Path)
p.add_argument("--cpus", type=int, default=1)
a = p.parse_args()
a.dest.mkdir()
serial = a.dest / "serial"
with socket.socket() as s:
    s.bind(("127.0.0.1", 0))
    port = s.getsockname()[1]
cmd = ["qemu-system-x86_64", "-machine", "q35,accel=kvm,kernel-irqchip=split",
       "-cpu", "host", "-smp", str(a.cpus), "-m", "4G", "-bios", "/root/ovmf/release/OVMF.fd",
       "-display", "none", "-monitor", "none", "-no-reboot", "-serial", "file:" + str(serial),
       "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04", "-cdrom", str(a.image),
       "-device", "intel-iommu,intremap=on,device-iotlb=on",
       "-netdev", f"user,id=n0,restrict=on,hostfwd=tcp:127.0.0.1:{port}-10.0.2.15:11211",
       "-device", "virtio-net-pci,netdev=n0,disable-legacy=on,iommu_platform=on,ats=on"]
print(cmd, hashlib.sha256(a.image.read_bytes()).hexdigest(), flush=True)


def connect():
    c = socket.create_connection(("127.0.0.1", port), 4)
    c.settimeout(15)
    return c


def exact(c, count):
    data = bytearray()
    while len(data) < count:
        part = c.recv(count - len(data))
        if not part:
            raise EOFError((len(data), count, data[:32]))
        data.extend(part)
    return bytes(data)


def exchange(c, key, value):
    c.sendall(b"set " + key + b" 0 0 %d\r\n" % len(value) + value + b"\r\nget " + key + b"\r\n")
    want = b"STORED\r\nVALUE " + key + b" 0 %d\r\n" % len(value) + value + b"\r\nEND\r\n"
    assert exact(c, len(want)) == want


def client(index):
    with connect() as c:
        for seq in range(32):
            exchange(c, b"k%d" % index, b"%02d.%02d" % (index, seq) + bytes([65 + index]) * 128)
    return 32


def mem(c):
    with c:
        assert exact(c, 8) == b"VERSION "
        with c.makefile("rb") as r:
            print("version", r.readline(), flush=True)
            c.sendall(b"stats settings\r\n")
            settings = []
            for _ in range(200):
                line = r.readline()
                if line == b"END\r\n":
                    break
                assert line.startswith(b"STAT "), line
                settings.append(line)
            n = int(re.search(rb"STAT num_threads (\d+)", b"".join(settings))[1])
            print("worker threads", n, flush=True)
            assert n >= 2
        exchange(c, b"first", b"one")
        print("single OK", flush=True)
    with connect() as broken:
        broken.sendall(b"set incomplete 0 0 99\r\na")
    with connect() as check:
        check.sendall(b"get incomplete\r\n")
        assert exact(check, 5) == b"END\r\n"
    print("disconnect OK", flush=True)
    with connect() as slow:
        value = b"S" * 16384
        exchange(slow, b"large", value)
        slow.sendall(b"get large\r\n" * 64)
        time.sleep(.25)
        with connect() as fast:
            exchange(fast, b"fast", b"fast")
        frame = b"VALUE large 0 16384\r\n" + value + b"\r\nEND\r\n"
        for _ in range(64):
            assert exact(slow, len(frame)) == frame
    print("slow reader + progress OK", flush=True)
    with ThreadPoolExecutor(max_workers=8) as pool:
        counts = list(pool.map(client, range(8)))
    assert counts == [32] * 8
    print("ordered pairs", sum(counts), flush=True)


with subprocess.Popen(cmd) as vm:
    try:
        for _ in range(150):
            assert vm.poll() is None
            time.sleep(.1)
            if a.mode == "tcp" and (not serial.exists() or b"TCP listen OK" not in serial.read_bytes()):
                continue
            c = None
            try:
                c = connect()
                c.settimeout(10 if a.mode == "tcp" else 2)
                c.sendall(b"PING" if a.mode == "tcp" else b"version\r\n")
                if c.recv(1, socket.MSG_PEEK):
                    break
            except OSError:
                pass
            if c is not None:
                c.close()
        else:
            raise TimeoutError("ready")
        c.settimeout(20)
        if a.mode == "mem":
            mem(c)
            assert vm.poll() is None
        else:
            with c:
                assert exact(c, 8) == b"PINGPING"
                time.sleep(.6)
                for _ in range(128):
                    assert exact(c, 65536) == b"Q" * 65536
                time.sleep(.2)
                c.sendall(b"!")
            assert vm.wait(timeout=15) == 33
    finally:
        if vm.poll() is None:
            vm.terminate()
            try:
                vm.wait(timeout=4)
            except subprocess.TimeoutExpired:
                vm.kill()
log = serial.read_text(errors="replace")
assert "panic" not in log.lower() and "unsupported syscall" not in log
assert "DMA remapping enabled" in log and "Interrupt remapping enabled" in log
if a.mode == "tcp":
    assert "TCP close OK" in log and "TCP vectors bounds prefix EAGAIN OK" in log
    assert re.search(r"TCP sent=8388608 waits=[1-9]", log)
print("PASS", a.mode)
