# SPDX-License-Identifier: MPL-2.0
"""Additional test-only observations on top of audit.py's G overlay."""
from pathlib import Path
import sys
root=Path(sys.argv[1])
if not (root/".native-abi-test-copy").exists() or (root/".git").exists():
    raise SystemExit("expected a disposable marked test copy")
g=root/"kernel/libos/ports/memcached/guest/src"
p=g/"descriptor/sqlite_file.rs"
s=p.read_text()
assert s.count("aster_linux_ops::pread64(")==1
s=s.replace("aster_linux_ops::pread64(", """let weak = core::cell::RefCell::new(None);
    let result = aster_linux_ops::pread64(""").replace(
    "Kind::Sqlite(handle) => Ok(handle.clone()),",
    """Kind::Sqlite(handle) => {
        if offset == 10001 && count == 1 {weak.replace(Some(Arc::downgrade(handle)));}
        Ok(handle.clone())
    },""")
pos=s.index("\n}",s.index("AUDIT trigger"))
s=s[:pos]+""";
    if let Some(old) = weak.into_inner() {
        ostd::early_println!("AUDIT old_released={}",old.upgrade().is_none());
    }
    result"""+s[pos:]
p.write_text(s)
p=g/"lib.rs"
s=p.read_text().replace("fn run() -> AppExitCode {\\n    let space = Arc::new(VmSpace::new());".replace("\\n","\n"),"""fn run() -> AppExitCode {
    let space = Arc::new(VmSpace::new());
    let weak = Arc::downgrade(&space);
    let result = run_image(space);
    ostd::early_println!("AUDIT space_released={}",weak.upgrade().is_none());
    result
}
fn run_image(space: Arc<VmSpace>) -> AppExitCode {""")
assert "fn run_image" in s
p.write_text(s)
