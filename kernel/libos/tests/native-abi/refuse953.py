# SPDX-License-Identifier: MPL-2.0
"""Generate a private, one-shot block submission diagnostic for the H95 disk."""
from pathlib import Path
import sys

src, dst = map(Path, sys.argv[1:])
s = src.read_text()
write = "        let bio = Bio::new(BioType::Write, Sid::from(bid), bio_segments, complete_fn);"
flush = "        let bio = Bio::new(BioType::Flush,"
assert s.count(write) == s.count(flush) == 1
s = s.replace(write, """        if bid == Bid::new(201) {
            ACTIVE.store(true, Ordering::Release);
            reject("data")?;
        } else if bid == Bid::new(4) {
            reject("inode")?;
        }
""" + write)
s = s.replace(flush, '        reject("flush")?;\n' + flush)
s += """
static ACTIVE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
fn reject(kind: &str) -> Result<(), BioEnqueueError> {
    use core::sync::atomic::AtomicBool;
    static ONCE: AtomicBool = AtomicBool::new(true);
    if ACTIVE.load(Ordering::Acquire)
        && ostd::boot::boot_info().kernel_cmdline.split_ascii_whitespace()
            .any(|arg| arg.strip_prefix("h953.reject=") == Some(kind)) {
        if ONCE.swap(false, Ordering::AcqRel) {
            ostd::warn!("H953 refused {}", kind);
            return Err(BioEnqueueError::Refused);
        }
        ostd::warn!("H953 submit {}", kind);
    }
    Ok(())
}
"""
with dst.open("x") as f:
    f.write(s)
