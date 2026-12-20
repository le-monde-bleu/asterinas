# SPDX-License-Identifier: MPL-2.0
"""Exercise the same ports with zero, partial and extended external registries."""
from pathlib import Path
import os, sys, json, tempfile, subprocess, shutil, tomllib

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import extensions as sdk
from assembly import ROOT, serialize, flatten

if not __debug__:
    raise SystemExit("use assertions")
arch = sys.argv[1]
work = Path(sys.argv[2]).resolve()
sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1")
sys.path.insert(0, str(ROOT))
import board

target = work / "kernel"
report = work / "mix"
report.mkdir(exist_ok=True)


def scenario(base, case):
    cfg = base / "system.toml"
    if case == "standard":
        base.mkdir()
        d = {
            "system.name": case,
            "system.version": 2,
            "system.platform": arch,
            "devices.sensor": False,
            "execution.model": "event",
            "memory.heap": "slab",
            "scheduler.policy": "custom",
            "execution.inputs": [13, 17],
        }
        expected = set()
        markers = ["EXT OUTPUT [13, 17]", "finalized=1"]
    else:
        sdk.new(base)
        d = dict(flatten(tomllib.loads(cfg.read_text())))
        d["system.platform"] = arch
        if case == "partial":
            for field in sdk.BINDINGS:
                if field not in ("scheduler.selector", "application.package"):
                    d.pop(field)
            d.update(
                {
                    "scheduler.hooks": "builtin",
                    "execution.ranks": [7, 2, 2, 4],
                    "execution.entries": ["idle", "main", "builtin", "idle"],
                }
            )
            (base / "components/my_service/src/lib.rs").write_text('compile_error!("unused");')
            expected = {"selector", "app"}
            markers = ["EXT OUTPUT [14, 20]", "EXT OUTPUT [4, 6]", "EXT ORDER 2247 finalized=4"]
        else:
            names = {r: "my_" + r for r in sdk.ROLES}
            dirs = sdk.paths(names)
            for name, kind, source in [
                (
                    "peer",
                    "app",
                    """pub struct Plugin;
impl iot_api::ThreadApplication for Plugin {
    fn run(ctx:&mut dyn iot_api::ThreadContext) {ctx.publish(91).unwrap();}
}""",
                ),
                (
                    "gate",
                    "admission",
                    """pub struct Plugin;
impl iot_api::AdmissionPolicy for Plugin {
    fn accept(used:usize,_:usize)->bool {used==0}
}""",
                ),
            ]:
                folder = base / "components" / name
                (folder / "src").mkdir(parents=True)
                dirs[name] = "components/" + name
                d["components." + name + ".path"] = dirs[name]
                (folder / "Cargo.toml").write_text(sdk.manifest("ext-" + name, "../../api"))
                (folder / "component.toml").write_text(
                    f'[component]\nname="{name}"\nkind="{kind}"\nimplementation="Plugin"\n'
                )
                (folder / "src/lib.rs").write_text(source)
            (base / "Cargo.toml").write_text(sdk.workspace(dirs))
            (base / "Cargo.lock").write_text(sdk.lock(dirs))
            (base / "app/src/lib.rs").write_text(
                """use iot_api::ThreadContext;
pub struct Plugin;
impl iot_api::ThreadApplication for Plugin {
    fn run(ctx:&mut dyn ThreadContext) {
        assert!(ctx.spawn(255, |_|panic!()).is_err());
        ctx.spawn(2, |child|child.publish(92).unwrap()).unwrap();
        ctx.yield_now();
        ctx.publish(93).unwrap();
        assert!(ctx.publish(94).is_err());
    }
}"""
            )
            d.update(
                {
                    "execution.ranks": [6, 1, 6, 4],
                    "execution.entries": ["peer", "main", "idle", "builtin"],
                    "execution.model": "thread",
                    "execution.admission": "gate",
                    "scheduler.hooks": "builtin",
                }
            )
            expected = set(dirs)
            markers = [
                "EXT OUTPUT [91]",
                "EXT OUTPUT [92]",
                "EXT OUTPUT [93]",
                "finalized=5",
                "EXT RUN rank=2",
            ]
    cfg.write_text(serialize(d))
    snapshot = sdk.inspect(cfg)
    assert set(snapshot[2]) == expected
    profile = sdk.assemble(target, snapshot)
    for file in [*ROOT.glob("src/**/*.rs"), *ROOT.glob("crates/*/src/**/*.rs"), ROOT / "audit.py"]:
        assert file.read_bytes() == (target / file.relative_to(ROOT)).read_bytes()
    image = sdk.project.build(target, snapshot[1], profile, isolated=True)
    sdk.fingerprints(target)
    assert set(json.loads((target / "clients.json").read_text())) == {"ext-" + n for n in expected}
    result = subprocess.run(
        board.QEMU + ["-kernel" if board.PCI else "-cdrom", image], capture_output=True, timeout=140
    )
    log = result.stdout.decode(errors="replace")
    (report / (case + ".uart")).write_bytes(result.stdout)
    assert (
        result.returncode == board.SUCCESS and "IOT DONE" in log and all(m in log for m in markers)
    ), log[-1000:]
    for file in [
        target / "size.json",
        target / "clients.json",
        profile / "system.toml",
        profile / "plan.json",
        profile / "recipe.rs",
        profile / "boot.lock",
    ]:
        shutil.copyfile(file, report / (case + "-" + file.name))
    print("PASS", arch, case, len(expected), "clients, unchanged kernel sources", flush=True)
    for field, value in [
        ("execution.ranks", [1] * 8),
        ("execution.ranks", [True]),
        ("execution.inputs", [-1]),
        ("execution.entries", ["bogus"] * len(snapshot[0]["execution.ranks"])),
        ("scheduler.selector", "unregistered"),
    ]:
        cfg.write_text(serialize({**d, field: value}))
        try:
            sdk.inspect(cfg)
        except ValueError as e:
            print("BLOCK", case, field, e, flush=True)
        else:
            raise AssertionError(field)


with tempfile.TemporaryDirectory(dir=work) as tmp:
    for case in ("standard", "partial", "dynamic"):
        scenario(Path(tmp) / case, case)
