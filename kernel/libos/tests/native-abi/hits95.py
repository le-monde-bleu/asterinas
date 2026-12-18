# SPDX-License-Identifier: MPL-2.0
"""Generate private overlays for one diagnostic build. No edits to source."""
import sys
from pathlib import Path

root, d = map(Path, sys.argv[1:])
d.mkdir()
v = (root / 'kernel/libs/vfs/src/lib.rs').read_text()
sites = ('existing', 'insert', 'read_window', 'relation', 'valid', 'allocate', 'acquire', 'sync')
for i, name in enumerate(sites):
    key = "pub fn " + name
    assert v.count(key) == 1
    start = v.index("{",v.index(key))+1
    v = v[:start] + f'\ncrate::PROBES[{i}].fetch_add(1, core::sync::atomic::Ordering::Relaxed);\n' + v[start:]
v += """
use core::sync::atomic::AtomicUsize;
pub static PROBES: [AtomicUsize; 8] = [const {AtomicUsize::new(0)}; 8];
"""
(d/'vfs.rs').write_text(v)
for side, path, key in [('K','kernel/core/src/syscall/getpid.rs','let pid ='),
                        ('G','kernel/libos/ports/memcached/guest/src/lib.rs','(39, _) => regs.rax = 1,')]:
    s = (root/path).read_text()
    assert s.count(key)==1
    fmt = ' '.join(n+'={}' for n in sites)
    args = ','.join(f'aster_vfs::PROBES[{i}].load(core::sync::atomic::Ordering::Relaxed)' for i in range(len(sites)))
    emit = f'ostd::early_println!("HITS95 {side} {fmt}", {args});'
    (d/(side+'.rs')).write_text(s.replace(key,emit+key if side=='K' else '(39, _) => { '+emit+' regs.rax = 1; },'))
