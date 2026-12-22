# SPDX-License-Identifier: MPL-2.0
"""Standalone checks against the same authority and type rules as the images."""
import gzip
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

ARCH = os.environ.get("IOT_ARCH", "x86_64")
TARGET = {"x86_64": "x86_64-unknown-none", "aarch64": "aarch64-unknown-none-softfloat",
          "riscv64": "riscv64imac-unknown-none-elf"}[ARCH]

ROOT = Path(__file__).resolve().parents[1]


def run(*args, **kwargs):
    return subprocess.run(args, check=True, text=True, **kwargs)


def host_tests(tmp):
    exe = tmp / "authority"
    run("rustc", "--edition=2024", "--test", "tests/host.rs", "-o", exe)
    run(exe, "--test-threads=1")
    run("rustc", "--edition=2024", "--test", "tests/services.rs", "-o", exe)
    run(exe, "--test-threads=1")
    cases = {
        "double_entry": ("let s=Slots::<1>::new(); let e=Controller(&s).prepare(&(),||{}).unwrap(); e.run(); e.run();", "E0382"),
        "event_blocking_route": ("impl Route<Event,Wait> for Map { const ID:u16=1; }", "E0277"),
        "missing_service": ("let _=Dispatcher(Map,()).dispatch(Thread,1,Wait);", "E0277"),
        "wrong_attributes": ("struct Check; impl Init<Ranked> for Check { type Guard=(); fn init(&self,_:&Ranked)->Result<(),lifecycle::Error>{Ok(())} } let _=Controller(Check).prepare(&(),||{});", "E0308"),
        "priority_without_rank": ("bind(Priority, ());", "E0308"),
        "round_robin_without_timer": ("bind(RoundRobin, ());", "E0308"),
        "blocking_event": ("blocking(Event);", "E0277"),
        "duplicated_driver": ("let u=Lease::<1>::claim().unwrap(); drop(u); drop(u);", "E0382"),
        "cloned_grant": ("let u=Lease::<1>::claim().unwrap(); u.clone();", "E0599"),
        "forged_ticket": ("let _id=Ticket(1);", "E0423"),
        "double_release": ("""let mut p=Pool::new().unwrap();
            let b=p.commit(core::alloc::Layout::new::<u8>(),p.view().propose(0)).unwrap();
            p.release(b).unwrap(); p.release(b).unwrap();""", "E0382"),
    }
    for name, (body, code) in cases.items():
        path = tmp / (name + ".rs")
        path.write_text(f'''#![forbid(unsafe_code)]
#[path="{ROOT}/runtime/core/assembly.rs"] mod assembly;
#[path="{ROOT}/runtime/core/contract.rs"] mod contract;
#[path="{ROOT}/runtime/core/lifecycle.rs"] mod lifecycle;
#[path="{ROOT}/runtime/core/dispatch.rs"] mod dispatch;
use lifecycle::{{Controller,Init,Slots}};
use dispatch::*;
struct Wait;
struct Map;
impl<C:MayBlock> Routine<C> for Wait {{
    type Output=();
    fn serve(self,_:C){{}}
}}
use assembly::*;
use contract::*;
fn main() {{ {body} }}''')
        result = subprocess.run(["rustc", "--edition=2024", "--cfg", "test", "--emit=metadata",
                                 "--out-dir", tmp, path], capture_output=True, text=True)
        if result.returncode == 0 or f"error[{code}]" not in result.stderr:
            raise RuntimeError(f"{name}: {result.stderr}")
        print("REJECT", name, code)


def inventory(out):
    # Include build helpers and proc macros conservatively. Exclude only the
    # safe IoT client edge from the boot wrapper's dependency closure.
    graph = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1",
                           "--filter-platform", TARGET,
                           "--manifest-path", "target/osdk/aster-iot-run-base/Cargo.toml",
                           capture_output=True).stdout)
    packages = {p["id"]: p for p in graph["packages"]}
    nodes = {n["id"]: n for n in graph["resolve"]["nodes"]}
    todo = [graph["resolve"]["root"]]
    seen = set()
    lines = []
    while todo:
        key = todo.pop()
        if key in seen:
            continue
        seen.add(key)
        p = packages[key]
        children = [k for k in nodes[key]["dependencies"] if packages[k]["name"] != "aster-iot"]
        todo.extend(children)
        origin = p["source"] or str(Path(p["manifest_path"]).parent.relative_to(ROOT.parent))
        edges = sorted(packages[k]["name"] + "@" + packages[k]["version"] for k in children)
        features = ",".join(sorted(nodes[key]["features"]))
        lines.append("\t".join([p["name"], p["version"], origin, features or "-", ",".join(edges) or "-"]))
    header = "package\tversion\tsource\tfeatures\tdependencies\n"
    (out / "trusted.tsv").write_text(header + "\n".join(sorted(lines)) + "\n")
    print("REVIEW incl. build dependencies", len(lines))


def budget(out, tmp):
    # Exercise the actual linker assertion with a one-byte deficit, using
    # the address span recorded in each linked kernel (includes padding).
    source = Path("budget.ld").read_text()
    rules = tmp / "budget.ld"
    rows = ["configuration image stacks heap limit slack"]
    for line in (out / "sizes.txt").read_text().splitlines()[1:]:
        name = line.split()[0]
        values = {}
        with gzip.open(out / (name + ".symbols.gz"), "rt") as symbols:
            for row in symbols:
                parts = row.split()
                if len(parts) == 3 and parts[2] in ("iot_image", "iot_stacks", "iot_heap",
                                                    "iot_limit", "__kernel_start", "__kernel_end"):
                    values[parts[2]] = int(parts[0], 16)
        image, stacks, heap, limit = (values["iot_" + n] for n in ("image", "stacks", "heap", "limit"))
        if image != values["__kernel_end"] - values["__kernel_start"] or image + stacks + heap > limit:
            raise RuntimeError("inconsistent linked budget")
        too_small = image + stacks + heap - 1
        rules.write_text(source.replace(f"iot_limit = {limit};", f"iot_limit = {too_small};"))
        args = ["ld", "-r", "-b", "binary", "/dev/null", "-o", str(tmp / "check.o"),
                "--defsym=__kernel_start=0", f"--defsym=__kernel_end={image}", "-T", rules]
        fail = subprocess.run(args, capture_output=True, text=True)
        if not fail.returncode or "IoT budget exceeded" not in fail.stderr:
            raise RuntimeError("budget negative control failed")
        rows.append(f"{name} {image} {stacks} {heap} {limit} {limit-image-stacks-heap}")
    (out / "budget.txt").write_text("\n".join(rows) + "\n")
    print("PASS ld budget; REJECT one-byte deficit for", len(rows)-1, "images")


if __name__ == "__main__":
    out = Path(sys.argv[1])
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        host_tests(tmp)
        inventory(out)
        budget(out, tmp)
        for name in ("fifo-base", "priority-base", "fifo-base-slice"):
            symbols = gzip.open(out / (name + ".symbols.gz"), "rt").read()
            for item in ("enable_slice", "SLICING", "REQUESTS"):
                if ("aster_iot::scheduler::" + item in symbols) != name.endswith("-slice"):
                    raise RuntimeError(f"optional timer symbol mismatch: {name} {item}")
        print("PASS optional slice code and counters")
