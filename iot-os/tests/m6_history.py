# SPDX-License-Identifier: MPL-2.0
"""Archive legacy harness output without boot media and count distinct boots."""
import csv, shutil, sys
from pathlib import Path

assert __debug__
out = Path(sys.argv[1]).resolve()
base = out.parent
collect = "--collect" in sys.argv


def archive(src, dest):
    for f in src.rglob("*"):
        if f.is_file() and f.suffix in {
            ".uart",
            ".tsv",
            ".csv",
            ".txt",
            ".json",
            ".lock",
            ".toml",
            ".log",
            ".pcap",
            ".frames",
            ".rs",
            ".sha256",
        }:
            p = dest / f.relative_to(src)
            p.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(f, p)


rows = []
for arch in ("x86_64", "aarch64", "riscv64"):
    d = out / "history" / arch
    if collect:
        prefix = "k" if (base / ("k" + arch)).exists() else "h"
        for suite in ("pre", "matrix", "net", "composed"):
            archive(base / (prefix + arch) / "target" / suite, d / suite)
        for suite in ("report", "mix", "bridge"):
            archive(base / ("reg" + arch) / suite, d / suite)
        for log, marker in [
            (("para" if prefix == "k" else "base") + arch, "CROSS_OK"),
            ("reg" + arch, "REG_OK"),
        ]:
            data = (base / (log + ".log")).read_text(errors="replace")
            assert marker in data
            (d / (marker + ".txt")).write_text(
                "\n".join(
                    x
                    for x in data.splitlines()
                    if x.startswith(("PASS", "BLOCK", "REJECT", "IOT ", marker))
                )
                + "\n"
            )
    assert "CROSS_OK" in (d / "CROSS_OK.txt").read_text()
    assert "REG_OK" in (d / "REG_OK.txt").read_text()
    assert "REJECT one-byte deficit" in (d / "pre/verification.txt").read_text()
    for suite, n in dict(
        pre=28, net=2, matrix=13, composed=36, report=7, mix=3, bridge=2, manual=1
    ).items():
        logs = sorted((d / suite).rglob("*.uart"))
        assert len(logs) == n, (arch, suite, len(logs))
        for f in logs:
            assert b"IOT DONE" in f.read_bytes(), f
            rows.append([arch, suite, f.relative_to(out).as_posix()])
    for (
        name
    ) in "standard extensions temperature S1 S2 S3 S4 S5 S6 S7 S8 industry custom quantum cooperative switch".split():
        f = (
            out
            / "m1"
            / arch
            / name
            / ("kernel.uart" if name in ("S7", "S8") else "run.uart")
        )
        assert b"IOT DONE" in f.read_bytes()
        rows.append([arch, "shared-m1", f.relative_to(out).as_posix()])
assert len({r[2] for r in rows}) == 324
with (out / "history.csv").open("w", newline="") as f:
    csv.writer(f, lineterminator="\n").writerows([["arch", "suite", "uart"], *rows])
print("PASS P13 324 including 48 shared with M1")
