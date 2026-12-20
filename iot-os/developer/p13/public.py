# SPDX-License-Identifier: MPL-2.0
"""Standalone RV64 smoke tests. Public CLI and QEMU only."""
import json
import os
from pathlib import Path
import socket
import struct
import subprocess
import sys
import tempfile
import time
import select
from create import create

tool = Path(sys.argv[1]).resolve()
out = Path(sys.argv[2]).resolve()
out.mkdir(exist_ok=True)
if not __debug__:
    raise SystemExit("run with assertions")


def exercise(image):
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
        sock.bind(("127.0.0.1", 0))
        port = sock.getsockname()[1]
    args = [
        "qemu-system-riscv64",
        "-machine",
        "virt",
        "-cpu",
        "rv64",
        "-m",
        "512M",
        "-smp",
        "1",
        "-accel",
        "tcg",
        "-display",
        "none",
        "-monitor",
        "none",
        "-serial",
        "stdio",
        "-no-reboot",
        "-netdev",
        f"user,id=n,hostfwd=udp:127.0.0.1:{port}-10.0.2.15:10086",
        "-device",
        "ne2k_pci,addr=0x1,netdev=n,mac=52:54:00:12:34:56",
        "-kernel",
        str(image),
    ]
    (out / "command.json").write_text(json.dumps(args) + "\n")
    proc = subprocess.Popen(
        args, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, bufsize=0
    )
    log = bytearray()
    try:
        deadline = time.monotonic() + 100
        while b"IOT READY datagram" not in log:
            assert select.select([proc.stdout], [], [], max(0, deadline - time.monotonic()))[0]
            chunk = os.read(proc.stdout.fileno(), 4096)
            assert chunk
            log.extend(chunk)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.settimeout(10)
            sock.connect(("127.0.0.1", port))
            for lane, value in enumerate([74, 80]):
                msg = struct.pack("!2sBBII", b"GW", lane, 1, 1, value)
                sock.send(msg)
                reply = sock.recv(128)
                assert len(reply) == 16 and reply[:8] == msg[:8]
                status, actual, wait, reading = struct.unpack("!BBHI", reply[8:])
                assert (status, actual, reading) == (lane, lane, value)
                print("REPLY", lane, value, wait, flush=True)
        log.extend(proc.communicate(bytes([0]), timeout=12)[0])
        assert proc.returncode == 0 and b"IOT DONE" in log
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        (out / "industry.uart").write_bytes(log)


for case in sys.argv[3:] or ["temperature", "industry"]:
    with tempfile.TemporaryDirectory(dir=out) as tmp:
        cfg = create(tool, Path(tmp) / case, "riscv64", case)
        raw = cfg.read_bytes()
        action = "run" if case == "temperature" else "build"
        started = time.monotonic()
        result = subprocess.run(
            [sys.executable, "-B", tool, action, cfg],
            capture_output=True,
            env={
                **os.environ,
                "RUSTFLAGS": "--cap-lints=allow",
                "RUSTC_WRAPPER": "/does-not-exist",
            },
        )
        (out / (case + ".log")).write_bytes(result.stdout)
        if result.returncode:
            print(result.stderr[-2000:])
            raise SystemExit(result.returncode)
        assert raw == cfg.read_bytes()
        (export,) = cfg.parent.glob("target/iot-build/riscv64/*/export-*")
        if case == "temperature":
            assert (
                b"EXT OUTPUT [29, 1030, 3200, 2028]" in result.stdout
                and b"IOT DONE" in result.stdout
            )
        else:
            exercise(export / json.loads((export / "size.json").read_text())["image"])
        print("PASS public", case, round(time.monotonic() - started, 3), flush=True)
