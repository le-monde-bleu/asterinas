# SPDX-License-Identifier: MPL-2.0
"""Compare the SDK, package sources and approval wire format with an independent R2."""
import hashlib
import json
from pathlib import Path
import shutil
import sys
from tempfile import TemporaryDirectory

assert __debug__
root = Path(__file__).resolve().parents[1]
base = Path(sys.argv[1]).resolve()
sys.path.insert(0, str(root / "tools"))
import library, critical, memory
from inventory import inventory
from catalog import signatures


def same(a, b):
    assert a.read_text() == b.read_text(), (a, b)


api = library.api_source()
assert api == (base / "crates/api/src/lib.rs").read_text()
assert len(signatures()) == 23
print("PASS SDK", hashlib.sha256(api.encode()).hexdigest(), "23 public traits")
index = inventory()
assert len(index["implementations"]) == 18
with TemporaryDirectory() as td:
    tmp = Path(td).resolve()
    out = tmp / "approved"
    library.export_review(root, out)
    same(out / "approval.json", base / "critical/approval.json")
    assert len(list(out.glob("**/Cargo.toml"))) == 14
    for file in out.rglob("*"):
        if file.is_file():
            same(file, base / "critical" / file.relative_to(out))
    print("PASS 14 approved packages, exact portable manifests and sources")
    for domain, old in [
        ("flow", "flow"),
        ("rt", "critical"),
        ("mem", "critical/memory"),
    ]:
        for name in [
            "api",
            *[
                k.split(".")[1]
                for k in index["implementations"]
                if k.startswith(domain + ".")
            ],
        ]:
            p = library.standard(root, domain, name)
            ref = base / old / name
            same(p / "src/lib.rs", ref / "src/lib.rs")
            manifest = (p / "Cargo.toml").read_text()
            if name != "api":
                dep = '"../../../../contracts/' + library.DOMAINS[domain] + '"'
                assert manifest.count(dep) == 1
                manifest = manifest.replace(dep, '"../api"')
            assert manifest == (ref / "Cargo.toml").read_text()
            print("PASS", domain, name, p.relative_to(root).as_posix())
    for top in ["contracts", "components", "critical"]:
        shutil.copytree(root / top, tmp / top, ignore=shutil.ignore_patterns("target"))
    for d, n, reader in [
        ("rt", "fifo", critical.package),
        ("mem", "pages", memory.package),
    ]:
        p = library.standard(tmp, d, n) / "Cargo.toml"
        old = p.read_text()
        for bad in [
            old.replace("../../../../contracts/", "../api/"),
            old + 'extra={ path="../extra" }\n',
        ]:
            p.write_text(bad)
            try:
                reader(tmp / "critical", n, tmp)
            except ValueError as e:
                assert any(
                    x in str(e)
                    for x in ("relocation", "dependencies", "forbidden dependency")
                )
                print("BLOCK", d, n, e)
            else:
                raise AssertionError(n)
        p.write_text(old)
print("PASS R3 library")
