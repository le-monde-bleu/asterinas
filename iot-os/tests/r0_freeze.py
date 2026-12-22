# SPDX-License-Identifier: MPL-2.0
"""Inventory the committed M7 objects, independent of checkout line endings."""
import csv
import hashlib
import io
import json
import re
import subprocess
import tomllib
from pathlib import Path

BASE = "6f163f3b9b98a2081482fdcbf532d4dfe03a427b"
ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / "results/r0"
OUT.mkdir(parents=True, exist_ok=True)
assert __debug__


def git(*args, data=None):
    return subprocess.check_output(["git", *args], cwd=ROOT, input=data)


def table(name, header, rows):
    with (OUT / name).open("w", newline="", encoding="utf8") as f:
        csv.writer(f, lineterminator="\n").writerows([header.split(), *rows])


def destination(path):
    top = path.split("/")[0]
    if top == "src":
        return next(
            (
                target
                for pattern, target in [
                    ("platform/", "runtime/platform/ostd"),
                    ("(lib|recipe|builtin|system)\\.", "runtime/image"),
                    ("meter\\.", "experiments/probes"),
                    ("(workloads/|thermal\\.)", "applications + runtime/adapters"),
                    ("(policies/|buddy\\.)", "components + tests/compat"),
                    ("(engine|gate|safety|lifecycle)\\.", "runtime/core"),
                ]
                if re.match(pattern, path[4:])
            ),
            "runtime/adapters + core review",
        )
    if path.startswith(("critical/", "flow/")):
        parts = path.split("/")
        name = parts[2] if parts[1] == "memory" else parts[1]
        domain = (
            "memory" if parts[1] == "memory" else "rt" if top == "critical" else "flow"
        )
        if name == "api":
            return "contracts/" + domain
        if name == "model":
            return "tests/contracts"
        for group, names in {
            "task/record": "fixed split",
            "task/controller": "ordered tiered",
            "scheduling/scheduler": "fifo edf",
            "scheduling/ready_queue": "ring bitmap",
            "memory/pool": "binary bits",
            "memory/global_heap": "pages slabs",
            "service/dispatcher": "dense sparse",
            "service/services": "basic scaled",
            "execution/executor": "event workers",
        }.items():
            if name in names.split():
                return f"components/{group}/{name}"
        return "deployment review or workspace metadata"
    for prefix, dest in [
        ("crates/api/", "contracts/app + policy"),
        ("crates/apps/", "applications + compat"),
        ("crates/components/", "components/*/policies"),
        ("tools/sdk/", "sdk/templates"),
        ("tools/iot-build", "tools/iot-build"),
        ("tools/component.toml", "catalog"),
        ("tools/", "tools/assembler"),
        ("developer/", "sdk/examples + experiments"),
        ("tests/", "tests + experiments"),
        ("examples/", "sdk/examples"),
    ]:
        if path.startswith(prefix):
            return dest
    return top if "/" in path else "root"


files = {}
for row in git("ls-tree", "-r", BASE).decode().splitlines():
    meta, path = row.split("\t", 1)
    files[path] = meta.split()[-1]
source = {p: h for p, h in files.items() if not p.startswith("results/")}
table(
    "migration.csv",
    "old blob destination",
    [(p, h, destination(p)) for p, h in source.items()],
)
prefix = "results/m7/"
evidence = {p[len(prefix) :]: h for p, h in files.items() if p.startswith(prefix)}
wanted = {
    p: h
    for p, h in evidence.items()
    if p.endswith(("system.toml", "history.csv", "plan.json"))
}
wanted.update(
    {
        p: h
        for p, h in source.items()
        if p.endswith((".rs", ".py", ".sh")) or p in ("Cargo.toml", "tools/iot-build")
    }
)
stream = io.BytesIO(
    git("cat-file", "--batch", data="".join(h + "\n" for h in wanted.values()).encode())
)
contents = {}
for p, h in wanted.items():
    key, kind, n = stream.readline().split()
    assert key.decode() == h and kind == b"blob"
    contents[p] = stream.read(int(n)).decode()
    assert stream.read(1) == b"\n"
refs = [
    (p, i, line.strip())
    for p in wanted
    if p in source
    for i, line in enumerate(contents[p].splitlines(), 1)
    if re.search(
        r"(?:applications|crates|critical|flow|src|tests|tools|developer|results)/|#\[path\s*=|(?:ROOT|root)\s*/",
        line,
    )
]
table("path-references.csv", "file line reference", refs)
shared = list(csv.DictReader(io.StringIO(contents["history.csv"])))
uart = {
    p
    for p in evidence
    if p.endswith(".uart") and not p.startswith(("rounds/", "firstbase/"))
}
assert len(shared) == 324 and {r["uart"] for r in shared} <= uart
assert sum(r["suite"] == "shared-m1" for r in shared) == 48
rows = []
for path in sorted(uart):
    folder = path.rsplit("/", 1)[0]
    if path.startswith("history/"):
        folder = path.removesuffix(".uart")
    cfg = contents.get(folder + "/system.toml")
    arch = next(
        (v for v in path.split("/") if v in ("x86_64", "aarch64", "riscv64")), None
    )
    if cfg:
        arch = tomllib.loads(cfg)["system"]["platform"]
    outcome = "oom" if "/abort-bits-pages/" in path else "pass"
    payload = [arch, folder, cfg, contents.get(folder + "/plan.json"), outcome]
    key = hashlib.sha256(json.dumps(payload).encode()).hexdigest()
    assert arch
    rows.append([key, arch, folder, outcome, path, evidence[path]])
assert (
    len(rows) == len({r[0] for r in rows}) == 685
    and sum(r[3] == "oom" for r in rows) == 3
)
table("cases.csv", "case_id arch workload expected uart blob", rows)
ledger = git("show", BASE + ":iot-os/OSTD_INVARIANTS.md").decode()
entries = []
for number, line in enumerate(ledger.splitlines(), 1):
    if line.startswith("#"):
        section = line.lstrip("# ")
        if re.match(r"(S[0-9]+|M[0-7])\b", section):
            entries.append((number, section, "", ""))
    for link in re.findall(r"\]\(([^)]+)\)", line):
        if link in source:
            entries.append((number, section, link, destination(link)))
assert len(entries) > 30
table("invariants.csv", "line section source destination", entries)
summary = dict(
    commit=BASE,
    tree=git("rev-parse", BASE + ":iot-os").decode().strip(),
    ledger_entries=len(entries),
    inputs=len(source),
    evidence=len(evidence),
    paths=len(refs),
    cli=re.search(r'action", choices="([^"]+)"', contents["tools/iot-build"])[1].split()
    + ["matrix"],
    features=tomllib.loads(contents["Cargo.toml"])["features"],
    manifests=[p for p in source if p.endswith("Cargo.toml")],
    runners=[p for p in source if p.endswith((".py", ".sh"))],
)
(OUT / "inventory.json").write_text(json.dumps(summary, indent=2) + "\n")
print(
    "M7",
    len(source),
    "files,",
    len(refs),
    "path references, 682 normal + 3 expected OOM",
)
