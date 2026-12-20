# SPDX-License-Identifier: MPL-2.0
"""Use a client placement algorithm on the original device-backed Gateway."""
from pathlib import Path
import os, sys, shutil, tempfile, json, tomllib

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "tools"))
import extensions as sdk
from assembly import ROOT, flatten, serialize

if not __debug__:
    raise SystemExit("assertions required")
arch = sys.argv[1]
work = Path(sys.argv[2]).resolve()
sdk.environment()
os.environ.update(IOT_ARCH=arch, IOT_ARM_ICOUNT="1")
sys.path.insert(0, str(ROOT))
import board

target = work / "kernel"
report = work / "bridge"
report.mkdir(exist_ok=True)
board.OUT = report

with tempfile.TemporaryDirectory(dir=work) as tmp:
    base = Path(tmp) / "bridge"
    sdk.new(base)
    cfg = base / "system.toml"
    declared = dict(flatten(tomllib.loads(cfg.read_text())))
    values = dict(flatten(tomllib.loads((ROOT / "examples/gateway.toml").read_text())))
    values.update({k: v for k, v in declared.items() if k.startswith("components.")})
    values.update(
        {
            "system.platform": arch,
            "memory.placement_provider": "my_memory",
            "memory.placement": "first",
        }
    )
    for case, variant in (("reverse", "-reverse"), ("fallback", "")):
        cfg.write_text(serialize(values))
        if not variant:
            (base / "components/my_memory/src/lib.rs").write_text(
                """pub struct Plugin;
impl iot_api::Placement for Plugin {
    fn propose(_: &impl iot_api::FreeRegions,_:core::alloc::Layout)->Option<usize>{
        Some(usize::MAX)
    }
}"""
            )
        snapshot = sdk.inspect(cfg)
        assert set(snapshot[2]) == {"memory"}
        profile = sdk.assemble(target, snapshot)
        image = sdk.project.build(target, snapshot[1], profile, isolated=True)
        sdk.fingerprints(target)
        assert list(json.loads((target / "clients.json").read_text())) == ["ext-memory"]
        for file in [
            target / "size.json",
            target / "clients.json",
            profile / "system.toml",
            profile / "plan.json",
            profile / "recipe.rs",
            profile / "boot.lock",
            target / "extensions.json",
        ]:
            shutil.copyfile(file, report / (case + "-" + file.name))
        path = report / ("priority-gateway" + variant + board.EXT)
        shutil.copyfile(image, path)
        try:
            with board.device("priority", "gateway", variant=variant) as g:
                board.gateway(g, 3)
        finally:
            path.unlink()
        print("PASS", arch, case, "1000 frames", flush=True)
