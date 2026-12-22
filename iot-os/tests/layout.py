# SPDX-License-Identifier: MPL-2.0
"""Measure concrete host layouts using the kernel's recipe and the pinned rustc."""
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory

root = Path.cwd()
with TemporaryDirectory() as tmp:
    flags = ["rustc", "--edition=2024", "-L", tmp, "--out-dir", tmp]
    for name in ("api", "components", "apps"):
        crate = "iot_" + name
        run(flags + ["--crate-type=lib", "--crate-name", crate, ("applications/compat.rs" if name=="apps" else f"crates/{name}/src/lib.rs")],
            check=True)
        flags.extend(["--extern", f"{crate}={tmp}/lib{crate}.rlib"])
    source = Path(tmp) / "layout.rs"
    source.write_text("""#![forbid(unsafe_code)]
#![allow(dead_code)]
#[path="ROOT/runtime/core/assembly.rs"] mod assembly;
#[path="ROOT/runtime/core/contract.rs"] mod contract;
#[path="ROOT/runtime/image/recipe.rs"] mod recipe;
use recipe::{Metadata, OnDispatch, ReadyStore};
fn main(){
    let data = recipe::task(4, 7);
    assert_eq!(data.slot, 7);
    assert_eq!(data.attributes.0, 4);
    data.extension.dispatched();
    #[cfg(feature="counted")]
    assert_eq!(data.extension.load(std::sync::atomic::Ordering::Relaxed),1);
    println!("{} {} {} {} {} {} {} {}", cfg!(feature="counted"),
        size_of::<contract::Ranked>(), size_of::<Metadata>(), align_of::<Metadata>(),
        size_of::<recipe::Fifo>(),size_of::<recipe::Priority>(),size_of::<recipe::Placement>(),size_of::<ReadyStore<8>>());
}
""".replace("ROOT", root.as_posix()))
    print("counted rank metadata alignment fifo priority placement store8", flush=True)
    for features in ([], ["--cfg", 'feature="counted"'], ["--cfg", 'feature="ring"']):
        run(flags + [source, "--cfg", 'feature="gateway"', *features], check=True)
        run([Path(tmp) / "layout"], check=True)
