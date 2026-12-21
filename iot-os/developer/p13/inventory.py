# SPDX-License-Identifier: MPL-2.0
"""Inventory, not binary contribution or proof of reachability. Run from iot-os."""
from pathlib import Path


def count(files):
    files = sorted(files)
    raw = code = unsafe = 0
    for p in files:
        for line in p.read_text(encoding="utf-8").splitlines():
            raw += 1
            if not line.strip() or line.lstrip().startswith(("//", "# ", "#\t")):
                continue
            code += 1
            if "unsafe " in line:
                unsafe += 1
    return len(files), raw, code, unsafe


def show(label, files):
    print(label, *count(files))


print("scope files lines nonblank_non_line_comment_lines contains_unsafe_space")
show("OSTD-src-all-targets", Path("../ostd/src").rglob("*.rs"))
show("OSTD-libs-all-targets", Path("../ostd/libs").rglob("*.rs"))
show(
    "OSDK-all-sources",
    [p for p in Path("../osdk").rglob("*.rs") if "target" not in p.parts],
)
show("IoT-core-including-probes", Path("src").glob("*.rs"))
for name in ("drivers", "policies", "workloads"):
    show("IoT-" + name, (Path("src") / name).rglob("*.rs"))
show("IoT-runtime-source-total", Path("src").rglob("*.rs"))
for name in ("api", "components", "apps"):
    show(name, (Path("crates") / name / "src").rglob("*.rs"))
show(
    "assembly-and-audit",
    [*Path("tools").glob("*.py"), Path("tools/iot-build"), Path("audit.py")],
)
for p in sorted(Path("developer/p13").glob("*.rs")):
    show(p.name, [p])
show(
    "application-pair",
    [
        Path("applications") / s / "app/src/lib.rs"
        for s in ("temperature", "industrial-gateway")
    ],
)
show(
    "six-extensions",
    [
        Path("developer/p13") / (s + ".rs")
        for s in ("hooks", "selector", "placement", "task", "filter", "handler")
    ],
)
