# SPDX-License-Identifier: MPL-2.0
"""Compare independent assembly revisions with equal configuration and guest input."""
import csv
import hashlib
import json
import re
from collections import Counter
from pathlib import Path
import sys

assert __debug__
out = Path(sys.argv[1]).resolve()
r3 = "--r3" in sys.argv
count = 21 if r3 else 15
base, candidate = out / "baseline", out / "boards"
cases = {p.parent.relative_to(base) for p in base.glob("*/*/*/size.json")}
assert cases == {
    p.parent.relative_to(candidate) for p in candidate.glob("*/*/*/size.json")
}
assert Counter(p.parts[1] for p in cases) == dict.fromkeys(
    ("x86_64", "aarch64", "riscv64"), count
)


def data(folder, key):
    return json.loads((folder / (key + ".json")).read_text())


def signals(d, abort):
    log = (d / "run.uart").read_bytes().decode(errors="replace")
    if abort:
        assert (
            "IOT DONE" not in log
            and "M5 INJECT next allocation" in log
            and "Heap allocation error" in log
        )
        return [(d / "exit.txt").read_text()]
    assert (
        "IOT DONE" in log
        and "panicked" not in log
        and "Heap allocation error" not in log
    )
    pattern = r"EXT OUTPUT \[[^\]]*\]|M4 order=\d+|M6 dispatch=\d+ failed=\d+ trace=\d+|IOT FRAMES free=\d+|IOT DATAGRAM handled=\d+ busy=\d+"
    fields = re.findall(pattern, log)
    assert fields
    if "udp" in d.name:
        with (d / "packets.csv").open() as f:
            packets = list(csv.DictReader(f))
        assert len(packets) == 74
        fields.append(
            Counter(
                tuple(p[k] for k in ("device", "sequence", "reading", "status", "lane"))
                for p in packets
            )
        )
        if d.name == "udp-workers":
            peers = data(d, "peers")
            assert len(peers) == 4
            # flow_udp.rs encodes saturated wait ticks at offsets 10..12.
            # The two client ports are ephemeral but must remain distinct.
            assert peers[0][0] == peers[2][0] != peers[1][0] == peers[3][0]
            normalized = []
            for _, request, reply in peers:
                req, res = bytes.fromhex(request), bytes.fromhex(reply)
                assert len(req) == 12 and len(res) == 16
                assert req[:8] == res[:8] and req[8:] == res[12:]
                normalized.append((req, res[:10], res[12:]))
            fields.append(normalized)
    return fields


def sha(text):
    return hashlib.sha256(text.encode()).hexdigest()


rows = []
for rel in sorted(cases):
    old, new = base / rel, candidate / rel
    prev, cur = data(old, "size"), data(new, "size")
    plan = data(new, "plan")
    ident = plan.pop("id")
    assert plan["schema"] == 1 and ident == sha(
        json.dumps(plan, sort_keys=True, separators=(",", ":"))
    )
    if r3:
        assert dict(plan, id=ident) == data(old, "plan"), rel
    else:
        assert {k: plan[k] for k in ("features", "graph", "command")} == data(
            old, "plan"
        ), rel
    assert plan["bindings"] == data(new, "bindings") == data(old, "bindings"), rel
    assert (
        plan["clients"]
        == data(new, "extensions")["clients"]
        == data(old, "extensions")["clients"]
    )
    assert data(new, "inputs")["plan_id"] == ident
    assert plan["recipe_sha256"] == sha((new / "recipe.rs").read_text())
    for key in (
        "features",
        "rustc",
        "lock_sha256",
        "iot_stacks",
        "iot_heap",
        "iot_limit",
    ):
        assert prev[key] == cur[key], (rel, key)
    for file in ("app.toml", "system.toml", "recipe.rs"):
        assert (old / file).read_text() == (new / file).read_text(), (rel, file)
    for key, h in data(old, "inputs")["sources"].items():
        if r3 and key in {
            "crates/api/src/lib.rs",
            "crates/components/src/lib.rs",
            "crates/components/src/selector.rs",
            "crates/components/src/events.rs",
            "catalog/roles/modules.toml",
        }:
            continue
        if not key.startswith(("tools/", "tests/")):
            assert data(new, "inputs")["sources"][key] == h, (rel, key)
    assert cur["slack"] >= 0
    assert signals(old, rel.name == "abort-bits-pages") == signals(
        new, rel.name == "abort-bits-pages"
    ), rel
    metrics = ("text", "data", "bss", "iot_image", "iot_stacks", "iot_heap")
    rows.append(
        [
            rel.as_posix(),
            ident,
            prev["iot_image"],
            cur["iot_image"],
            cur["slack"],
            *(cur[k] - prev[k] for k in metrics),
            int(cur["elf_sha256"] == prev["elf_sha256"]),
            *((d / "plan.json").stat().st_size for d in (old, new)),
        ]
    )
assert len({r[1] for r in rows}) == count * 3
with (out / "comparison.csv").open("w", newline="") as f:
    writer = csv.writer(f, lineterminator="\n")
    writer.writerow(
        "case plan_id before after slack delta_text delta_data delta_bss delta_span delta_stack delta_heap same_elf old_plan_bytes new_plan_bytes".split()
    )
    writer.writerows(rows)
for arch in ("x86_64", "aarch64", "riscv64"):
    sample = [r for r in rows if r[0].split("/")[1] == arch]
    print(
        arch,
        "pairs",
        len(sample),
        "matching ELF",
        sum(r[-3] for r in sample),
        "min slack",
        min(r[4] for r in sample),
    )
print("PASS", count * 3 - 3, "normal + 3 expected OOM per revision")


# Host inputs are independent of the boot pairs.
def decisions(log):
    return {
        line.split()[1]: json.loads(line.split(" ", 2)[2])
        for line in log.read_text().splitlines()
        if line.startswith("DIFF ")
    }


historical = decisions(Path(__file__).resolve().parents[1] / "results/r1/host.log")
assert sum(map(len, historical.values())) == 117
assert historical == decisions(out / "host.log")
before, after = ("r2", "r3") if r3 else ("r1", "r2")
old = data(out, before + "-generated")
assert len(old) == 214 and old == data(out, after + "-generated")
print("PASS 117 archived SDK outcomes and 214 isolated generator pairs")
