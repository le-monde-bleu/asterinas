# SPDX-License-Identifier: MPL-2.0
"""Read-only NBD fixture for --exit-read-check and --multi-read-check."""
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


def ack(i):
    action = "delivered" if i >= 2 else "discarded"
    return f"MULTI ack id={i} {action} released"


def wait_marker(vm, serial, deadline, marker):
    while True:
        log = serial.read_text(errors="replace")
        check("MULTI bad" not in log and "MULTI rejected" not in log, "guest rejected data")
        if marker in log:
            return
        check(vm.poll() is None and time.monotonic() < deadline, "missing " + marker)
        time.sleep(0.005)


def serve(conn, vm, serial, deadline, wrong_followup, order, serial_ack):
    pending = {}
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
        if order and 8 * MIB <= offset < 12 * MIB:
            i = offset // MIB - 8
            check(offset % MIB == 0 and length == 4096 and i not in pending
                  and cookie not in pending.values(), "invalid target read")
            pending[i] = cookie
            if len(pending) == 4:
                wait_marker(vm, serial, deadline, "MULTI gate tid=2 cleared")
                print("INFLIGHT", list(pending), flush=True)
                for request in map(int, order):
                    byte = 0x40 + request
                    if wrong_followup and request == 3:
                        byte = 0x42
                    print("REPLY", request, hex(byte), flush=True)
                    conn.sendall(struct.pack(">IIQ", 0x67446698, 0, pending[request])
                                 + bytes([byte]) * 4096)
                    if serial_ack:
                        wait_marker(vm, serial, deadline, ack(request))
                for request in map(int, order):
                    wait_marker(vm, serial, deadline, ack(request))
            continue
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
    if order:
        check(len(pending) == 4, "missing concurrent reads")
    else:
        check((gated, followup) == (1, 1), "missing or duplicate device reads")


def verify_multi(log, case, order, code, serial_ack):
    trap = case == "trap"
    check(code == (65 if trap else 33), f"exit {code}")
    for bad in ("panic", "incomplete teardown", "unsupported syscall", "MULTI bad", "MULTI rejected"):
        check(bad not in log, bad)
    events = ["DMA remapping enabled", "Interrupt remapping enabled",
              "MULTI withdrawn tid=2 pending=2 segments=live", "MULTI gate tid=2 cleared"]
    for i in range(4):
        check(log.count(ack(i)) == 1, ack(i))
        check(log.index("MULTI gate tid=2 cleared") < log.index(ack(i))
              < log.index("MULTI survivor"), ack(i))
    for phase in ("irq", "complete"):
        markers = [f"ORDER {phase} byte={(8+i)*MIB}" for i in range(4)]
        for marker in markers:
            check(log.count(marker) == 1, marker)
        actual = sorted(range(4), key=lambda i: log.index(markers[i]))
        print(phase.upper(), actual, flush=True)
        if serial_ack:
            check(actual == list(map(int, order)), phase + " order")
    print("OBSERVED", sorted(range(4), key=lambda i: log.index(ack(i))), flush=True)
    events.extend(["MULTI survivor clock=ok masks=3,3 tids=clear",
                   "SMP released space=true threads=true"])
    check(log.count("MULTI ack") == 4, "extra completion")
    for marker in ("user task 2 stopped with UserException", "SMP worker failure observed"):
        check(log.count(marker) == int(trap), marker)
    if trap:
        events.insert(2, "user task 2 stopped with UserException")
        events.append("SMP worker failure observed")
    cursor = -1
    for event in events:
        check(log.count(event) == 1 and log.index(event) > cursor, event)
        cursor = log.index(event)
    for tid in (1, 2, 3):
        enter = f"SMP enter tid={tid} cpu={tid-1}"
        leave = f"SMP leave tid={tid} cpu={tid-1}"
        check(log.count(enter) == log.count(leave) == 1, enter)
        check(log.index(enter) < log.index(leave) < log.index("SMP released"), leave)
        if tid != 1:
            marker = f"MULTI published tid={tid} pending=2"
            check(log.count(marker) == 1 and log.index(enter) < log.index(marker)
                  < log.index(events[2]), marker)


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
    parser.add_argument("--order", help="multi-read response order, permutation of 0123")
    parser.add_argument("--serial-ack", action="store_true")
    parser.add_argument("--qemu", default="qemu-system-x86_64",
                        help="explicit emulator path for paired host comparisons")
    parser.add_argument("--timeout", type=float, default=60)
    parser.add_argument("--iothread", action="store_true")
    args = parser.parse_args()
    if args.order is not None and sorted(args.order) != list("0123"):
        parser.error("expected a permutation of 0123")
    args.out.mkdir()
    serial = args.out / "serial"
    print("sha256", hashlib.sha256(args.iso.read_bytes()).hexdigest())
    with tempfile.TemporaryDirectory() as tmp, socket.socket(socket.AF_UNIX) as server:
        path = tmp + "/read.sock"
        server.bind(path)
        server.listen(1)
        server.settimeout(10)
        cmd = [args.qemu, "-machine", "q35,accel=kvm,kernel-irqchip=split",
               "-cpu", "host", "-m", "4G", "-smp", "4", "-bios", "/root/ovmf/release/OVMF.fd",
               "-device", "intel-iommu,intremap=on,device-iotlb=on",
               "-display", "none", "-nic", "none", "-monitor", "none", "-no-reboot",
               "-serial", "file:" + str(serial), "-cdrom", str(args.iso),
               "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
               "-drive", f"file=nbd+unix:///?socket={path},format=raw,if=none,id=d,readonly=on",
               "-device", "virtio-blk-pci,drive=d,disable-legacy=on,iommu_platform=on,ats=on"]
        print(cmd, flush=True)
        if args.iothread:
            cmd += ["-object", "iothread,id=acceptio"]
            cmd[-3] += ",iothread=acceptio"
        events = args.out / "trace.events"
        events.write_text("nbd*\nvirtio_blk*\n")
        cmd += ["-trace", "events=" + str(events) + ",file=" + str(args.out / "qemu.trace")]
        deadline = time.monotonic() + args.timeout
        with sp.Popen(cmd) as vm:
            (args.out / "qemu.pid").write_text(str(vm.pid))
            try:
                with server.accept()[0] as conn:
                    serve(conn, vm, serial, deadline, args.wrong_followup, args.order, args.serial_ack)
                code = vm.wait(timeout=max(0.01, deadline - time.monotonic()))
                print("exit", code, flush=True)
            finally:
                if vm.poll() is None:
                    vm.kill()
    if args.order:
        verify_multi(serial.read_text(errors="replace"), args.case, args.order, code, args.serial_ack)
        print("PASS multi", args.case, args.order)
        return
    verify(serial.read_text(errors="replace"), args.case)
    sp.run([sys.executable, Path(__file__).with_name("verify-smp.py"),
            args.case, str(code), serial], check=True)
    print("PASS joint", args.case)


if __name__ == "__main__":
    main()
