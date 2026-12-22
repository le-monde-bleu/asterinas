# SPDX-License-Identifier: MPL-2.0
"""Instantiate the existing independent M4-M6 oracles on external providers in scratch."""
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
if not (here / "fixture.py").is_file():
    sys.path.insert(0, str(here.parents[1] / "tests/fixtures"))
from fixture import *
import subprocess, tempfile

assert __debug__


def adapt(file, changes):
    s = file.read_text()
    for old, new in changes:
        assert s.count(old) == 1, old
        s = s.replace(old, new)
    file.write_text(s)


def models(p):
    for folder in ["src", "runtime", "contracts", "components", "tests/contracts", "developer/m6"]:
        shutil.copytree(
            root / folder,
            p / folder,
            ignore=shutil.ignore_patterns("target", "__pycache__"),
        )
    for f in p.rglob("*"):
        f.chmod(0o755 if f.is_dir() else 0o644)

    def module(name):
        return f'#[path="{(client/(name+".rs")).as_posix()}"] mod {name};\n'

    adapt(
        p / "tests/contracts/rt/src/lib.rs",
        [
            (
                "mod engine;",
                "mod engine;\n"
                + "".join(map(module, ["rotate", "line", "list", "states"])),
            ),
            ("let mut random = 91u64;", "let mut random = seed;"),
            (
                "fn run<R: TaskRecord, C: Controller, S: Scheduler>(policy: u8) {",
                """fn run<R: TaskRecord, C: Controller, S: Scheduler>(policy: u8) {
     for seed in 1..=10u64 { series::<R,C,S>(policy,seed); }
 }
 fn series<R: TaskRecord, C: Controller, S: Scheduler>(policy:u8, seed:u64){""",
            ),
            ("0..5000", "0..10000"),
            (
                "fn differential() {",
                """fn differential() {
 use crate::{line,list,rotate,states};
 queues::<line::Plugin>();
 run::<list::Plugin,states::Plugin,rotate::Plugin<line::Plugin>>(0);
 run::<Fixed,Ordered,rotate::Plugin<Ring>>(0);
 run::<Fixed,Ordered,Fifo<line::Plugin>>(0);""",
            ),
        ],
    )
    adapt(
        p / "tests/contracts/memory/src/lib.rs",
        [
            ("mod arena;", "mod arena;\n" + module("cells") + module("bytes")),
            (
                "fn exercise<A: Pool>(binary: bool) {",
                """fn exercise<A: Pool>(binary: bool) {
 for s in 1..=10 { trial::<A>(binary,s) }
 }
 fn trial<A: Pool>(binary: bool,start:u32){""",
            ),
            ("let mut seed = 9123u32;", "let mut seed=start;"),
            ("fn bitmap() {", "fn bitmap() {exercise::<crate::cells::Plugin>(false);"),
            (
                "fn heap_reference() {",
                """fn heap_reference(){
 for s in 1..=10u32{
    slab_trial(s);
    let mut h=crate::bytes::Plugin::EMPTY;
    let mut x=s;
    let mut live:Vec<usize>=Vec::new();
    for _ in 0..10000 {
        x=x.wrapping_mul(1664525).wrapping_add(1013904223);
        if x>>31==0 && !live.is_empty(){
            let n=live.swap_remove(x as usize%live.len());
            assert_eq!(h.release(None,n,0),Return::Large);
        }else{
            let size=(1+x as usize%9)*4096;
            assert_eq!(h.plan(size-1),None);
            assert_eq!(h.plan(size),Some(Target::Large));
            h.acquired(Target::Large,size,false);
            live.push(size);
        }
        let limit=usize::MAX&!4095;
        assert_eq!(h.plan(limit),live.is_empty().then_some(Target::Large));
    }
    for n in live {assert_eq!(h.release(None,n,0),Return::Large);}
 }
 }
 fn slab_trial(start:u32){""",
            ),
            ("let mut seed = 97u32;", "let mut seed=start;"),
        ],
    )
    adapt(
        p / "tests/contracts/flow/src/lib.rs",
        [
            (
                "mod gate;",
                "mod gate;\n" + module("direct") + module("scan") + module("checked"),
            ),
            (
                "fn matrix() {",
                """fn matrix() {
 routes::<crate::scan::Plugin,crate::checked::Plugin>(false,2112);
 routes::<crate::scan::Plugin,Scaled>(true,2112);
 queues::<crate::direct::Plugin>();""",
            ),
        ],
    )
    for d, package in [
        ("tests/contracts/rt", "m4-model"),
        ("tests/contracts/memory", "m5-model"),
        ("tests/contracts/flow", "m6-model"),
    ]:
        print("MODEL", package, "seeds=1..10 steps>=10000", flush=True)
        subprocess.run(
            [
                "cargo",
                "test",
                "--offline",
                "--locked",
                "--manifest-path",
                p / d / "Cargo.toml",
                "-p",
                package,
                "--lib",
            ],
            check=True,
        )


def negative(p):
    review = deploy(p / "review")
    path, _, _ = project(
        p / "app", "riscv64", "svc-all", "svc", dict.fromkeys(pairs, 1)
    )
    old = path.read_text()

    def reject(reason):
        try:
            sdk.inspect(path, review)
        except ValueError as e:
            assert reason in str(e), e
            print("BLOCK", reason)
        else:
            raise AssertionError(reason)

    for a, b, r in [
        ("client.checked", "client.scan", "role collision"),
        ("client.scan", "client.1", "invalid dispatcher"),
        ("client.checked", "client.1", "invalid services"),
        ("rt.rotate", "rt.line", "wrong contract"),
        ("mem.cells", "mem.bytes", "memory role"),
    ]:
        assert a in old
        path.write_text(old.replace(a, b))
        reject(r)
        path.write_text(old)
    for sub, reason in [
        ("rotate", "review digest"),
        ("memory/bytes", "memory approval"),
    ]:
        file = review.parent / sub / "src/lib.rs"
        s = file.read_text()
        file.write_text(s + "\n// drift\n")
        reject(reason)
        file.write_text(s)
    print("PASS approval and role negatives")


with tempfile.TemporaryDirectory() as t:
    p = Path(t).resolve()
    negative(p)
    models(p / "scratch")
    print("M7 MODEL OK")
