# SPDX-License-Identifier: MPL-2.0
"""Read-only, single-client NBD fixture for the --exit-read-check image."""
import argparse
import hashlib
from pathlib import Path
import socket
import struct
import subprocess as sp
import sys
import tempfile
import time

MIB = 1024 * 1024
GATE = "JOINT detached pending=1 segment=live"


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def serve(conn, vm, serial, deadline, wrong_followup):
    # Old-style handshake: 24 MiB, HAS_FLAGS | READ_ONLY. No host backing file.
    conn.sendall(struct.pack(">8sQQI124x", b"NBDMAGIC", 0x420281861253,
                             24 * MIB, 3))
    gated = followup = 0
    while True:
        conn.settimeout(max(0.01, deadline - time.monotonic()))
        packet = conn.recv(28, socket.MSG_WAITALL)
        if not packet:
            break
        magic, op, cookie, offset, length = struct.unpack(">IIQQI", packet)
        check(magic == 0x25609513, "bad NBD header")
        if op == 2:
            break
        check(op == 0 and 0 < length <= MIB and offset + length <= 24 * MIB,
              "unexpected request")
        print("READ", offset, length, flush=True)
        value = 0
        if offset == 8 * MIB:
            check(length == 4096 and gated == 0, "unexpected target read")
            gated += 1
            while GATE not in serial.read_text(errors="replace"):
                check(vm.poll() is None and time.monotonic() < deadline,
                      "teardown did not reach pending checkpoint")
                time.sleep(0.01)
            print("REPLY after detached checkpoint", flush=True)
            value = 0xa5
        elif offset == 9 * MIB:
            check(length == 4096 and gated == 1, "bad followup")
            followup += 1
            value = 0xa5 if wrong_followup else 0x5a
            print("FOLLOWUP payload", hex(value), flush=True)
        conn.sendall(struct.pack(">IIQ", 0x67446698, 0, cookie) + bytes([value]) * length)
    check((gated, followup) == (1, 1), "missing or duplicate device reads")


def verify(log, case):
    events = ["DMA remapping enabled", "Interrupt remapping enabled",
              "JOINT published tid=2 segment=live"]
    if case == "trap":
        events.append("user task 2 stopped with UserException")
    events += ["JOINT exit tid=2 pending=1 owner=dropped",
               "SURVIVOR OK tid=0 clock=ok", "SMP released space=true threads=true",
               GATE, "JOINT drained discarded=1 segment=released",
               "JOINT followup bytes=4096 verified"]
    if case == "trap":
        events.append("SMP worker failure observed")
    cursor = -1
    for event in events:
        check(log.count(event) == 1 and log.index(event) > cursor, event)
        cursor = log.index(event)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("iso", type=Path)
    parser.add_argument("case", choices=["trap", "normal"])
    parser.add_argument("out", type=Path)
    parser.add_argument("--wrong-followup", action="store_true",
                        help="negative control: send stale bytes, verification must fail")
    args = parser.parse_args()
    args.out.mkdir()
    serial = args.out / "serial"
    print("sha256", hashlib.sha256(args.iso.read_bytes()).hexdigest())
    with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as server:
        path = tmp + "/read.sock"
        server.bind(path)
        server.listen(1)
        server.settimeout(10)
        cmd = ["qemu-system-x86_64", "-machine", "q35,accel=kvm,kernel-irqchip=split",
               "-cpu", "host", "-m", "4G", "-smp", "4", "-bios", "/root/ovmf/release/OVMF.fd",
               "-device", "intel-iommu,intremap=on,device-iotlb=on",
               "-display", "none", "-nic", "none", "-monitor", "none", "-no-reboot",
               "-serial", "file:" + str(serial), "-cdrom", str(args.iso),
               "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
               "-drive", f"file=nbd+unix:///?socket={path},format=raw,if=none,id=d,readonly=on",
               "-device", "virtio-blk-pci,drive=d,disable-legacy=on,iommu_platform=on,ats=on"]
        print(cmd, flush=True)
        deadline = time.monotonic() + 60
        with sp.Popen(cmd) as vm:
            try:
                with server.accept()[0] as conn:
                    serve(conn, vm, serial, deadline, args.wrong_followup)
                code = vm.wait(timeout=max(0.01, deadline - time.monotonic()))
                print("exit", code, flush=True)
            finally:
                if vm.poll() is None:
                    vm.kill()
    verify(serial.read_text(errors="replace"), args.case)
    sp.run([sys.executable, Path(__file__).with_name("verify-smp.py"),
            args.case, str(code), serial], check=True)
    print("PASS joint", args.case)


if __name__ == "__main__":
    main()
