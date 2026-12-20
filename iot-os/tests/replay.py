# SPDX-License-Identifier: MPL-2.0
"""Replay each composed image against the same external behavior."""
from pathlib import Path
import re
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from board import Board, OUT, SUCCESS, message, request, response

if not __debug__:
    raise RuntimeError("assertions required")
name = sys.argv[2]
features = set(sys.argv[3].split(","))
role, = features & {"monitor", "actuator", "gateway"}
b = Board(name)
try:
    b.marker(b"IOT READY " + role.encode())
    assert b.batch(reject=True) == [b"busy"]
    if role == "gateway":
        assert b.batch(bytes(32)) == [b"bad"]
        for n in range(0, 48, 3):
            group = range(n, n+3)
            assert b.batch(*map(request, group), fragmented=n == 0) == list(map(response, group))
    else:
        assert b.batch(message(65535)) == [b"bad"]
        if role == "monitor":
            assert b.batch(message(3, 29), message(3, 31), message(3, 51)) == [message(5), b"", message(6)]
        else:
            for i in range(16):
                assert b.batch(message(5), message(5), message(6), message(6)) == [b"", b"", message(7), b""]
    b.proc.stdin.write(b"\0")
    b.marker(b"IOT DONE")
    assert b.proc.wait(timeout=10) == SUCCESS
    log = bytes(b.log)
    assert b"IOT LIFE live=1 finalized=6 rollback=ok" in log
    assert b"IOT ROUTE create=8 mismatch=reject tick=ok" in log
    if role == "gateway":
        offset = 224 if "reverse" in features else 0
        assert f"IOT PLACEMENT first={offset}".encode() in log and b"IOT FRAMES free=256" in log
    else:
        assert b"IOT REGISTRY replace=ok restore=ok" in log
        assert (b"IOT EXEC worker" if "thread-events" in features else b"IOT EXEC inline") in log
        if role == "actuator":
            assert b"IOT STACK stable=65" in log
    if features & {"levels", "parity"}:
        assert (b"IOT LEVELS tie=321" if "parity" in features else b"IOT LEVELS tie=312") in log
    if features & {"slice", "quantum3"}:
        assert re.search(rb"IOT SLICE requests=[1-9]", log)
        assert (b"IOT QUANTUM ticks=3" in log) == ("quantum3" in features)
    heap = dict(re.findall(rb"(\w+)=(\d+)", re.search(rb"IOT HEAP [ -~]+", log)[0]))
    assert heap[b"alloc"] == heap[b"free"] and heap[b"start"] == heap[b"end"]
    assert int(heap[b"max"]) == (0 if "heap-pages" in features else 2048)
    print("PASS", name, "peak", int(heap[b"peak"]), flush=True)
finally:
    if b.proc.poll() is None:
        b.proc.kill()
        b.proc.wait()
        print(bytes(b.log[-480:]), flush=True)
    (OUT / (name+".uart")).write_bytes(b.log)
