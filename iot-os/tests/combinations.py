# SPDX-License-Identifier: MPL-2.0
"""Compile the real no_std crate sources without adding OSDK Cargo targets."""
from itertools import product
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory


def matrix(flags, tmp):
    # Enumerate the product in the host harness only. Images instantiate their recipes.
    source = tmp / "matrix.rs"
    parts = ["""#![forbid(unsafe_code)]
use iot_components::*;
fn verify<P: Policy<u8>>(flags: [bool; 5]) {
    let [priority, spawn, wake, tick, exit] = flags;
    for a in 0..4 {
        for b in 0..4 {
            for c in 0..4 {
                let ready = [a,b,c];
                let best = if a >= b && a >= c { 0 } else if b >= c { 1 } else { 2 };
                assert_eq!(P::pick(&ready,false),Some(if priority {best} else {0}));
                assert_eq!(P::pick(&ready,true),Some(if exit {best} else {0}));
                assert_eq!(P::request(Event::Spawn,&a,&b),spawn && b>a);
                assert_eq!(P::request(Event::Wake,&a,&b),wake && b>a);
                assert_eq!(P::request(Event::Tick,&a,&c),tick && c>a);
            }
        }
    }
}
fn main(){"""]
    selectors = ("Oldest", "Highest")
    hooks = ("Defer", "Higher")
    for bits in product(range(2), repeat=5):
        choices = (selectors, hooks, hooks, hooks, selectors)
        names = ",".join(pair[i] for pair, i in zip(choices, bits, strict=True))
        expected = ",".join(str(bool(i)).lower() for i in bits)
        parts.append(f"verify::<Schedule<{names}>>([{expected}]);")
    source.write_text("\n".join(parts) + "}")
    run(flags + [source], check=True)
    run([tmp / "matrix"], check=True)
    print("PASS 32 scheduler compositions x 64 rank triples x 5 decisions", flush=True)


def check(tmp):
    flags = ["rustc", "--edition=2024", "-L", str(tmp), "--out-dir", str(tmp)]
    for name in ("api", "components"):
        crate = "iot_" + name
        run(flags + ["--crate-type=lib", "--crate-name", crate, ("applications/compat.rs" if name=="apps" else f"crates/{name}/src/lib.rs")],
            check=True)
        flags.extend(["--extern", f"{crate}={tmp}/lib{crate}.rlib"])
    run(flags + ["--test", "-Adead_code", "tests/combinations.rs"], check=True)
    run([tmp / "combinations"], check=True)
    matrix(flags, tmp)
    cases = {
        "heap_slot_role": ("fn order<P:PartialOrder>(){} order::<KeepOne>();", "PartialOrder"),
        "heap_reclaim_role": ("fn release<R:Reclaim>(){} release::<RecentFirst>();", "Reclaim"),
        "no_rank": ("Schedule::<Highest,Defer,Defer,Defer,Oldest>::pick(&[()],false);", "Rank"),
        "wrong_hook": ("Schedule::<Oldest,Oldest,Defer,Defer,Oldest>::pick(&[0u8],false);", "Request"),
        "wrong_stage": ("Then(Decode::<7>,Decode::<7>).apply([0;8]);", "Stage"),
        "bad_unit": ("Scan::<256,0,false>::propose(&View,Layout::new::<u8>());", "evaluation"),
    }
    for name, (stmt, needle) in cases.items():
        source = tmp / (name + ".rs")
        source.write_text("""use iot_components::*;
use iot_api::*;
use core::alloc::Layout;
struct View;
impl FreeRegions for View { fn fits(&self,_:usize,_:Layout)->bool{true} }
fn main(){""" + stmt + "}")
        p = run(flags + [source], capture_output=True, text=True)
        if not p.returncode or needle not in p.stderr or "error[E" not in p.stderr:
            raise SystemExit(f"Unexpected result for {name}: {p.stderr}")
        print("REJECT", name, p.stderr.split("error[", 1)[1].split("]", 1)[0])


with TemporaryDirectory() as directory:
    check(Path(directory))
