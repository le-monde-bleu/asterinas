# SPDX-License-Identifier: MPL-2.0
"""Compare typed clients, provenance checks, static contracts and a real Gate on host."""
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
if not (here / "fixture.py").is_file():
    sys.path.insert(0, str(here.parents[1] / "tests/fixtures"))
from fixture import *
import subprocess, tempfile
import flow

assert __debug__


def compile_rs(name, source, dependencies, fail=None, binary=False):
    file = tmp / (name + ".rs")
    file.write_text(source)
    args = [
        "rustc",
        "--edition=2024",
        file,
        "-L",
        tmp,
        "--crate-type",
        "bin" if binary else "rlib",
    ]
    for dep in dependencies:
        args += ["--extern", dep + "=" + str(tmp / ("lib" + dep + ".rlib"))]
    r = subprocess.run(args, cwd=tmp, text=True, capture_output=True)
    if fail:
        assert r.returncode and fail in r.stderr, r.stderr
        print("BLOCK", name, fail)
    else:
        assert not r.returncode, r.stderr


with tempfile.TemporaryDirectory() as t:
    tmp = Path(t).resolve()
    review = deploy(tmp / "approved")
    cfg, mods, v = project(
        tmp / "app", "riscv64", "svc-all", "svc", dict.fromkeys(pairs, 1)
    )
    snap = sdk.inspect(cfg, review)
    # Valid Rust with unchanged dependencies, but no longer matches the approval.
    data = review.parent / "rotate/src/lib.rs"
    data.write_text(data.read_text() + "\n// revised without renewed approval\n")
    compile_rs("ext_rt_api", (review.parent / "api/src/lib.rs").read_text(), [])
    compile_rs("revised", data.read_text(), ["ext_rt_api"])
    try:
        sdk.inspect(cfg, review)
    except ValueError as e:
        assert "review digest" in str(e)
    else:
        raise AssertionError()
    print("PASS typed revised scheduler; BLOCK review digest")
    compile_rs("ext_flow_api", snap[2]["flow-api"], [])
    deps = ["ext_flow_api", "ext_flow_clientscan", "ext_flow_clientchecked"]
    compile_rs(deps[1], snap[2]["flow-clientscan"], deps[:1])
    binding = "mod link {\n" + "\n".join(flow.emit(snap[1][2].demand["flow"])) + "\n}\n"
    source = snap[2]["flow-clientchecked"]
    for mode, replacement in [
        ("duplicate", "MAP, READ, MAP"),
        ("signature", "Route {id:42,..UDP}, READ, UDP"),
        ("valid", "MAP, READ, UDP"),
    ]:
        text = source.replace("MAP, READ, UDP", replacement)
        assert mode == "valid" or text != source
        compile_rs(deps[2], text, deps[:1])
        print("PASS typed", mode)
        compile_rs(mode, binding, deps, "E0080" if mode == "duplicate" else None)
        if mode == "duplicate":
            continue
        trial = (
            binding
            + '\n#[path="'
            + (root / "runtime/core/gate.rs").as_posix()
            + '"] mod gate;\n'
            + """
use gate::*;
use ext_flow_api::*;
use ext_flow_clientscan::Plugin as D;
use ext_flow_clientchecked::Plugin as S;
fn main(){
 let instance = Gate::<D,S>::new();
 """
            + (
                "assert!(matches!(instance,Err(Error::Signature)));"
                if mode == "signature"
                else """
 let mut g=instance.unwrap();
 assert!(g.invoke(Caller::Application,Context::Thread,false,42,Request::Value(5)).is_err());
 assert!(g.invoke(Caller::Application,Context::Thread,true,42,Request::Value(13)).is_err());
 assert_eq!(g.commits,0);
 assert_eq!(g.invoke(Caller::Application,Context::Thread,true,42,Request::Value(5)),Ok(Request::Value(5)));
 assert_eq!(g.commits,1);
 """
            )
            + "}"
        )
        compile_rs("trial", trial, deps, binary=True)
        subprocess.run([tmp / "trial"], check=True)
        print(
            "BLOCK signature in Gate"
            if mode == "signature"
            else "PASS permission, callback, recovery and single commit"
        )
print("LAYERS_OK")
