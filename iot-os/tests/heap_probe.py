# SPDX-License-Identifier: MPL-2.0
"""Check the linked heap and replay the permanent recipes built by check.sh."""
import gzip
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
if len(sys.argv) == 1:
    # Preserve the standalone entry point without patching src/lib.rs.
    sys.exit(subprocess.call(["bash", "check.sh", "target/regression"], cwd=ROOT))
if not __debug__:
    raise RuntimeError("run without -O")
sys.dont_write_bytecode = True
sys.path.insert(0, str(ROOT))
from board import OUT, device, gateway

profiles = {
    "pages": (0, False, False),
    "slab": (2048, False, False),
    "cache": (2048, False, True),
    "spread": (2048, True, False),
    "small": (256, False, False),
}
custom = {"fifo-base-" + k for k in profiles} | {"fifo-base-plain", "priority-gateway-heap"}
for image in (OUT / "sizes.txt").read_text().splitlines()[1:]:
    name = image.split()[0]
    with gzip.open(OUT / (name + ".symbols.gz"), "rt") as f:
        symbols = f.read().splitlines()
    tags = []
    for symbol in ("__GLOBAL_HEAP_ALLOCATOR_REF", "__global_heap_slot_info_from_layout"):
        rows = [row for row in symbols if row.endswith(" " + symbol)]
        assert len(rows) == 1, (name, symbol)
        tags.append(rows[0].split()[1])
    assert tags in ([["R", "T"], ["D", "T"]] if name in custom else [["V", "W"]]), (name, tags)
    print("LINK", name, *tags, flush=True)


def replay(key):
    with device("fifo", "base", variant="-" + key) as board:
        pass
    match = re.search(rb"IOT HEAP [ -~]+", board.log)
    if key == "plain":
        assert match is None
        return
    line = match.group().decode()
    print(key, line, flush=True)
    fields = dict(pair.split("=") for pair in line.split()[2:])
    actual = (int(fields["max"]), fields["spread"] == "true", fields["cache"] == "true")
    assert actual == profiles[key]
    assert int(fields["alloc"]) == int(fields["free"]) >= 150
    assert int(fields["boot"]) > 0
    assert int(fields["peak"]) >= int(fields["end"]) >= int(fields["start"])
    assert sum(map(int, fields["rounds"].split(","))) == int(fields["acquired"])
    return {k: int(fields[k]) for k in ("slab", "peak", "acquired")}


results = {k: replay(k) for k in profiles}
assert results["pages"]["slab"] == 0 < results["small"]["slab"] < results["slab"]["slab"]
assert results["cache"]["acquired"] < results["slab"]["acquired"]
assert results["slab"]["peak"] < results["pages"]["peak"]
replay("plain")
with device("priority", "gateway", variant="-heap") as board:
    gateway(board, 3)
assert b"IOT HEAP " not in board.log
print("PASS global heap composition")
