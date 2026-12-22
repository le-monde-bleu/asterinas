# SPDX-License-Identifier: MPL-2.0
"""Offline reconstruction with a role oracle independent of the assembly resolver."""
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
if not (here / "fixture.py").is_file():
    sys.path.insert(0, str(here.parents[1] / "tests/fixtures"))
from fixture import *
from assembly import rust, command
from itertools import combinations, product
import re, csv, tempfile

assert __debug__
out = Path(sys.argv[1]).resolve()


def obj(d, k):
    return json.loads((d / (k + ".json")).read_text())


def pkg(v):
    family, name = v.split(".")
    if family == "client":
        family, name = "flow", "client" + name
    return "ext-" + family + "-" + name


def verify(arch, name, model, selection, meter):
    d = out / "m7" / arch / name
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp).resolve()
        review = deploy(path / "authority")
        cfg, expected, v = project(path / "customer", arch, name, model, selection)
        assert obj(d, "review") == json.loads(review.read_text())
        assert cfg.read_text() == (d / "system.toml").read_text()
        assert obj(d, "expected") == expected
        assert (cfg.parent / "app.toml").read_text() == (d / "app.toml").read_text()
        assert obj(d, "vectors") == v
        _, plan, sources = sdk.inspect(cfg, review)
        if meter:
            plan = plan.with_probes("m7-meter")
        if model == "svc":
            plan = plan.with_probes("module-probe")
        from assembler.plan import validate_record
        assert validate_record(obj(d, "plan"), plan)
        assert obj(d, "bindings") == plan[2].demand
        recipe = (d / "recipe.rs").read_text()
        assert recipe == rust(plan)
        if name == "stats-hand":
            assert (d / "manual.rs").read_text() == (client / "manual.rs").read_text()
            assert all(
                l in recipe for l in (client / "manual.rs").read_text().splitlines()[1:]
            )
        if name == "stats-public":
            assert "clientscan" in (d / "cli.txt").read_text()
        assert obj(d, "extensions")["clients"] == {
            k: hashlib.sha256(s.encode()).hexdigest() for k, s in sources.items()
        }
    packages = {"ext-app"}
    sym = (d / "symbols.txt").read_text()
    for role, choice in expected.items():
        key = pkg(choice)
        packages.update([key, key.rsplit("-", 1)[0] + "-api"])
        assert plan[2]["module." + role] == [key]
        assert key.replace("-", "_") + "::Plugin" in recipe
        assert key.replace("-", "_") + "::" in sym, (arch, name, key)
    clients = obj(d, "clients")
    link = obj(d, "closure")
    assert (
        set(clients)
        == packages
        == set(link["clients"])
        == {"ext-" + k for k in sources}
    )
    for c, meta in clients.items():
        allowed = (
            {"iot_api"}
            if c == "ext-app"
            else (
                set()
                if c.endswith("-api")
                else {c.rsplit("-", 1)[0].replace("-", "_") + "_api"}
            )
        )
        assert (
            set(meta["dependencies"]) - {"alloc", "core", "compiler_builtins"}
            == allowed
        )
    size = obj(d, "size")
    assert size["features"] == link["features"] == sorted(["assembled", *plan[1]])
    assert size["elf_sha256"] == link["elf_sha256"]
    assert (size["iot_limit"], size["iot_stacks"], size["iot_heap"]) == (
        8388608,
        4194304,
        1048576,
    )
    assert size["slack"] >= 0 and size["slack"] + size["iot_image"] == 3145728
    log = (d / "run.uart").read_bytes().decode(errors="replace")
    assert "IOT DONE" in log and "panicked" not in log
    if model == "svc":
        assert (
            "M4 order=123" in log
            and "M4 guarded=0 busy=0 before_yield=0 after=1" in log
        )
        assert (
            log.count("EXT SERVICE offset=224 ok=true") == 2
            and "EXT OUTPUT [5, 7]" in log
        )
    elif model == "stats":
        assert "EXT OUTPUT [29, 29, 86, 71]" in log
    else:
        assert "IOT DATAGRAM handled=30 busy=48" in log and len(obj(d, "peers")) == 4
    if expected:
        trace = 2112 if expected["dispatcher"] == "client.scan" else 1221
        calls = {"stats": 4, "udp": 30, "svc": 2}[model]
        assert f"M6 dispatch={calls} failed=0 trace={trace}" in log
        if model != "svc":
            assert "pending=0" in log
    if "scheduler" in expected:
        assert "M4 live=1" in log
    assert ("M7 pages=" in log) == meter
    return size, expected, len(packages), int((d / "build_ns.txt").read_text())


rows = []
coverage = []
diff = []
seal = None
for a in ["x86_64", "aarch64", "riscv64"]:
    base = out / "m7" / a
    new = obj(base, "seal")
    if seal is None:
        seal = new
    assert new == seal and ("experiments/probes/meter.rs" in new or "runtime/image/meter.rs" in new)
    by = {}
    models = {}
    for n, m, c, meter in matrix():
        size, values, count, ns = verify(a, n, m, c, meter)
        rows.append(
            [
                a,
                n,
                m,
                int(meter),
                count,
                *[size[k] for k in ["text", "data", "bss", "iot_image", "slack"]],
                ns,
            ]
        )
        by[n] = (size, values)
        if not meter:
            models.setdefault(m, []).append(values)
    for role in pairs:
        (s, left), (t, right) = [by[role + str(i)] for i in [0, 1]]
        assert left.keys() == right.keys() and [
            r for r in left if left[r] != right[r]
        ] == [role]
        assert s["rustc"] == t["rustc"] and s["features"] == t["features"]
        assert s["elf_sha256"] != t["elf_sha256"]
        diff.append(
            [
                a,
                role,
                left[role],
                right[role],
                *[t[k] - s[k] for k in ["text", "data", "bss", "iot_image"]],
            ]
        )
    for x, y in combinations(pairs, 2):
        for i, j in product(range(2), repeat=2):
            hits = [
                n
                for n, (sz, opts) in by.items()
                if "m7-meter" not in sz["features"]
                and opts.get(x) == pairs[x][i]
                and opts.get(y) == pairs[y][j]
            ]
            excluded = {x, y} == {"pool", "executor"}
            assert bool(hits) != excluded, (a, x, y, i, j)
            coverage.append(
                [a, x, i, y, j, len(hits), hits[0] if hits else "no shared workload"]
            )
    assert by["executor0"][0]["iot_image"] == by["stats-hand"][0]["iot_image"]
    print(
        "PASS", a, len(by), "boots, 9 independent pairs, 140/140 eligible value pairs"
    )
for file, header, data in [
    (
        "matrix",
        "arch case model meter packages text data bss span slack build_ns",
        rows,
    ),
    (
        "substitutions",
        "arch role standard external delta_text delta_data delta_bss delta_span",
        diff,
    ),
    ("coverage", "arch left left_external right right_external hits example", coverage),
]:
    with (out / (file + ".csv")).open("w", newline="") as f:
        csv.writer(f, lineterminator="\n").writerows([header.split(), *data])
print("PASS sealed files", len(seal))
