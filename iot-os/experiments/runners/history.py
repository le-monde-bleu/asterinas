# SPDX-License-Identifier: MPL-2.0
"""Run a recorded revision's replay script with its own source layout."""
import argparse
from pathlib import Path
import subprocess
import tempfile

repo = Path(__file__).resolve().parents[3]
versions = {
    "r5": "a679b95b5ab586bde65f73c9eff4535e671fe1ae",
    "r01": "cbe33da7aa468cec23c6ffc36e47074fd5cd469e",
    "r2": "52ae48e1215f8b5be3a9d560da0cb7fb0da0a652",
    "r3": "c87f6aa2e8093fa91d20ebe366ea3fb50bce5123",
    "r4": "8f5d9a3ea2d8ae0a6514c112c5e5c2c8fe276db8",
}

parser = argparse.ArgumentParser()
parser.add_argument("stage", choices=versions)
parser.add_argument("output", type=Path, nargs="?")
parser.add_argument(
    "--check",
    action="store_true",
    help="verify the original runner without starting builds",
)
args = parser.parse_args()
rev = versions[args.stage]
name = f"iot-os/tests/{args.stage}_replay.sh"
raw = subprocess.check_output(["git", "-C", repo, "show", f"{rev}:{name}"])
if args.check:
    print(args.stage, rev, name, len(raw))
    raise SystemExit
if not args.output or args.output.exists():
    parser.error("pass a new output directory")
out = args.output.resolve()
out.parent.mkdir(parents=True, exist_ok=True)
with tempfile.TemporaryDirectory(dir=out.parent) as tmp:
    source = Path(tmp) / "snapshot"
    subprocess.run(
        ["git", "clone", "-q", "--shared", "--no-checkout", repo, source], check=True
    )
    git = ["git", "-C", source, "-c", "core.autocrlf=false"]
    patterns = ["/iot-os/", "!/iot-os/results/"]
    if args.stage in ("r4", "r5"):
        patterns = ["/iot-os/*", "!/iot-os/results/*"] + [
            "/iot-os/results/" + s + "/"
            for s in ("m0", "m2", "m6", "m7", "r1", "r3", "p13", "pre13")
        ]
    if args.stage == "r5":
        patterns += ["/iot-os/results/r0/cases.csv", "/iot-os/results/r4/"]
    subprocess.run([*git, "sparse-checkout", "set", "--no-cone", *patterns], check=True)
    subprocess.run([*git, "checkout", "-q", "--detach", rev], check=True)
    if (source / name).read_bytes() != raw:
        raise RuntimeError("unexpected historical runner")
    subprocess.run(["bash", source / name, out], check=True)
