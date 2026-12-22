# SPDX-License-Identifier: MPL-2.0
"""Check the catalogue against actual Rust declarations, providers and rustc."""
import json, re, subprocess, sys, tempfile
from pathlib import Path

root = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(root / "tools"))
from catalog import catalog, TYPES, CATEGORIES, SAMPLES
from providers import PORTS
import extensions as sdk
from assembly import resolve, flatten, serialize
import tomllib

assert __debug__
data = catalog()
archive = (
    Path(sys.argv[2]).resolve()
    if len(sys.argv) == 3 and sys.argv[1] == "--evidence"
    else root / "results/m1"
)
assert data["counts"] == dict(
    public_traits=23, choice_fields=14, choice_values=39, external_bindings=15
)
assert len(CATEGORIES) == 9
tool = root / "tools/iot-build"
for category, group in data["categories"].items():
    loaded = json.loads(
        subprocess.check_output(
            [sys.executable, "-B", tool, "list", "--category", category]
        )
    )
    assert loaded["categories"] == {category: group}
    for item in group["implementations"]:
        if item["status"] == "missing":
            assert not item["platforms"]
        else:
            assert (root / item["source"]).is_file(), item
        if item["settings"]:
            values = dict(flatten(tomllib.loads((root / item["example"]).read_text())))
            for platform in item["platforms"]:
                cfg = values | item["settings"] | {"system.platform": platform}
                parsed, _, _ = resolve(serialize(cfg))
                assert parsed[item["binding"]] == item["name"], item
        for a, files in item["evidence"].items():
            if "--evidence" in sys.argv:
                for f in files.values():
                    path = (
                        archive / f.removeprefix("results/m1/")
                        if f.startswith("results/m1/")
                        else root / f
                    )
                    assert path.is_file(), path
    print(
        "PASS catalog",
        category,
        len(group["interfaces"]),
        len(group["implementations"]),
    )
recipe = (root / "runtime/image/system.rs").read_text()
for port, traits in TYPES.items():
    decl = re.search(r"type " + port + r": ([^;]+);", recipe)[1]
    assert re.findall(r"iot_api::(\w+)", decl) == traits.split(), port
    assert port in PORTS

if "--evidence" in sys.argv:
    # A catalogue link is useful only when the named source actually supplied
    # that binding. Verify the archived graph, client digest and compile edges.
    import hashlib

    bindings = {spec[0]: "port." + port for port, spec in PORTS.items()}
    bindings.update(
        {
            "execution.entries": "job.1",
            "application.worker": "port.Datagram",
            "memory.placement_provider": "port.Placement",
        }
    )
    for arch in ("x86_64", "aarch64", "riscv64"):
        for key, (src, example) in SAMPLES.items():
            rec = archive / arch / example
            graph = json.loads((rec / "plan.json").read_text())["graph"]
            client = graph[bindings[key]][0]
            assert graph[client] == ["iot-api"]
            meta = json.loads((rec / "extensions.json").read_text())
            assert (
                meta["clients"][client.removeprefix("ext-")]
                == hashlib.sha256((root / src).read_text().encode()).hexdigest()
            ), (key, src)
            deps = json.loads((rec / "clients.json").read_text())[client][
                "dependencies"
            ]
            assert "iot_api" in deps and set(deps) <= {
                "core",
                "alloc",
                "compiler_builtins",
                "iot_api",
            }
            assert b"IOT DONE" in (rec / "run.uart").read_bytes()
        print("PASS linked evidence", arch, len(bindings))


def check_source(work, code, expected=None):
    f = work / "case.rs"
    f.write_text("#![forbid(unsafe_code)]\n" + code)
    result = subprocess.run(
        [
            "rustc",
            "--edition=2024",
            str(f),
            "--out-dir",
            str(work),
            "-L",
            str(work),
            "--extern",
            f"iot_api={work}/libiot_api.rlib",
            "--extern",
            f"iot_components={work}/libiot_components.rlib",
        ],
        cwd=root,
        capture_output=True,
        text=True,
    )
    if expected:
        assert result.returncode and expected in result.stderr, result.stderr
        print(
            "BLOCK",
            expected,
            next(s for s in result.stderr.splitlines() if expected in s),
        )
    else:
        assert result.returncode == 0, result.stderr
        subprocess.run(
            [work / ("case.exe" if sys.platform == "win32" else "case")], check=True
        )


with tempfile.TemporaryDirectory() as t:
    work = Path(t).resolve()
    args = ["rustc", "--edition=2024", "--crate-type=lib", "--out-dir", str(work)]
    for name in ("api", "components"):
        crate = "iot_" + name
        subprocess.run(
            args + ["--crate-name", crate, root / f"crates/{name}/src/lib.rs"],
            cwd=root,
            check=True,
        )
        args += ["--extern", f"{crate}={work}/lib{crate}.rlib"]
    # Compile the framework slice without OSTD, scheduler or kernel symbols.
    check_source(
        work,
        f"""
#[path="{(root/'runtime/core/framework/mod.rs').as_posix()}"] mod framework;
#[path="{(root/'developer/p13/selector.rs').as_posix()}"] mod selector;
#[path="{(root/'developer/p13/handler.rs').as_posix()}"] mod handler;
struct Invalid;
impl iot_api::Select<u8> for Invalid {{
    fn pick(_: &[u8]) -> Option<usize> {{ Some(8) }}
}}
fn main() {{
    use framework::*;
    assert_eq!(select::<iot_components::Highest>(&[3,2,1]),Some(0));
    assert_eq!(select::<selector::Plugin>(&[3,2,1]),Some(1));
    assert_eq!(select::<Invalid>(&[1]),None);
    assert_eq!(map::<iot_components::Standard>(6),6);
    assert_eq!(map::<handler::Plugin>(6),10);
    let mut s=Sensor::new(false);
    s.observe(33);
    assert!(s.sample().is_err());
    let mut s=Sensor::new(true);
    s.observe(33);
    assert_eq!(s.sample().unwrap(),33);
}}
""",
    )
    print("PASS isolated framework, selector, mapper, denied and granted sensor")
    for body, reason in [
        ("struct X; impl iot_api::EventHandler for X {fn map(_:u16)->u32{0}}", "E0053"),
        ("fn event(ctx:&dyn iot_api::EventContext){ctx.yield_now()}", "E0599"),
        ("use ostd::irq;", "E0432"),
        ("use aster_iot::platform;", "E0432"),
    ]:
        check_source(work, body + " fn main(){}", reason)
    app = work / "demo"
    sdk.new(app)
    cfg = app / "system.toml"
    snap = sdk.inspect(cfg)
    assert all("port." + port in snap[1][2] for port in PORTS)
    for rel, extra, reason in [
        ("system.toml", "[authority]\ntrusted=true", "critical-path authority"),
        (
            "components/my_selector/component.toml",
            "approved=true",
            "critical-path authority",
        ),
        (
            "app/Cargo.toml",
            'kernel={package="aster-iot",path="../../"}',
            "unapproved manifest",
        ),
        ("components/my_events/build.rs", "panic!();", "forbidden host"),
    ]:
        p = app / rel
        original = p.read_text() if p.exists() else None
        p.write_text((original or "") + "\n" + extra)
        try:
            sdk.inspect(cfg)
        except ValueError as e:
            assert reason in str(e), e
            print("BLOCK", rel, e)
        else:
            raise AssertionError(rel)
        if original is None:
            p.unlink()
        else:
            p.write_text(original)
print("PASS", data["counts"])
