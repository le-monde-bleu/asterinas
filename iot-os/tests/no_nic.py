# SPDX-License-Identifier: MPL-2.0
"""Check that the ARM gateway fails closed without the expected PCI device."""
from pathlib import Path
import subprocess
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from board import ARM, QEMU, OUT

if not ARM or not __debug__:
    raise RuntimeError("run with IOT_ARCH=aarch64 and assertions enabled")
cmd = QEMU + ["-kernel", str(OUT/"fifo-udp.qemu_bin")]
result = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                        stderr=subprocess.STDOUT, timeout=30)
log = result.stdout
assert result.returncode == 0 and b"panic" not in log.lower(), log[-400:]
(OUT/"absent.log").write_bytes(log)
assert b"IOT REJECT PCI 00:01.0 expected RTL8029 id=0xffffffff" in log, log[-400:]
assert b"IOT READY udp" not in log and b"IOT DONE" not in log
print("REJECT missing ARM PCI NIC before gateway ready")
