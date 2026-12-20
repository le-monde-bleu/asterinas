# SPDX-License-Identifier: MPL-2.0
"""Check that the PCI gateway fails closed without the expected PCI device."""
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from board import PCI, EXT, QEMU, OUT

if not PCI or not __debug__:
    raise RuntimeError("run with a PCI target and assertions enabled")


def rejected(name, expected, devices):
    cmd = QEMU + devices + ["-kernel", str(OUT / ("fifo-udp" + EXT))]
    result = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT, timeout=30)
    log = result.stdout
    (OUT / (name + ".log")).write_bytes(log)
    assert result.returncode == 0 and b"panic" not in log.lower(), log[-400:]
    marker = b"IOT REJECT PCI 00:01.0 expected RTL8029 id=" + expected
    assert marker in log, log[-400:]
    assert b"IOT READY udp" not in log and b"IOT DONE" not in log
    print("REJECT", name, "before gateway ready")


rejected("absent", b"0xffffffff", [])
rejected("wrong-device", b"0x100e8086", ["-device", "e1000,addr=0x1"])
