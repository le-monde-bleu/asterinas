# SPDX-License-Identifier: MPL-2.0
"""Public CLI only. No imports from framework internals."""
from pathlib import Path
import json, subprocess, sys

tool, output, arch = sys.argv[1:]
here = Path(__file__).resolve().parent
p = Path(output).resolve()


def cli(*args):
    subprocess.run([sys.executable, "-B", tool, *args], check=True)


cli("new", p, "--example", "temperature")
(p / "app/src/lib.rs").write_text((here / "stats.rs").read_text())
(p / "vectors.json").write_text(json.dumps({"expected": [29, 29, 86, 71]}))
(p / "flow").mkdir()
for f in ["direct", "checked", "scan"]:
    (p / "flow" / (f + ".rs")).write_text((here / (f + ".rs")).read_text())
text = (
    (p / "product.toml")
    .read_text()
    .replace('"riscv64"', f'"{arch}"')
    .replace('name = "temperature"', 'name = "rolling"')
)
cfg = p / "system.toml"
cfg.write_text(
    text
    + '\n[modules]\ndispatcher = "client.scan"\nservices = "client.checked"\nexecutor = "client.direct"\n'
)
cli("check", cfg)
cli("graph", cfg)
