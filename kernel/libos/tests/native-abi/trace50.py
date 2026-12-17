# SPDX-License-Identifier: MPL-2.0
"""Instrument an isolated copy of the tree, never a production checkout."""
from pathlib import Path
import sys

root = Path(sys.argv[1]).resolve()
assert (root / ".trace50-copy").is_file() and not (root / ".git").exists()
guest = root / "kernel/libos/ports/memcached/guest/src"

def edit(p, old, new, count=1):
    src = p.read_text()
    assert src.count(old) == count, (p, old)
    p.write_text(src.replace(old, new))

# Reuse the existing diagnostic scheduler for actual two-CPU placement.
edit(guest/"lib.rs", '#[cfg(feature = "smp-check")]', '#[cfg(feature = "sqlite-ext2")]', 5)
key='            if matches!(regs.rax, 17 | 18) {'
edit(guest/"lib.rs", key, '''            if matches!(regs.rax, 1|3|17|18|74|75|77|306) && regs.rdi>=3 {
                ostd::early_println!("W50 tid={} cpu={} syscall={} fd={}",thread_id,u32::from(ostd::cpu::CpuId::current_racy()),regs.rax,regs.rdi);
            }
            #[cfg(feature = "sqlite-common")]
''' + key)
f=guest/"descriptor/sqlite_file.rs"
edit(f,'        let mut operation = |offset: usize| {','''        ostd::early_println!("W50 cursor={} positioned={:?} write={}",position.get(),explicit,write);
        let mut operation = |offset: usize| {''')
e=guest/"descriptor/sqlite_ext2.rs"
edit(e,'        Ok(File { file, batch })','''        ostd::early_println!("W50 open ino={} holders={}",file.inode(),batch.as_ref().map_or(0,Arc::strong_count));
        Ok(File { file, batch })''')
edit(e,'        self.offset = start;', '''        ostd::early_println!("W50 stage {}..{}",start,stop);
        self.offset = start;''')
edit(e,'        self.bytes.clear();','''        ostd::early_println!("W50 drain ino={} {}..{}",file.inode(),self.offset,self.end());
        self.bytes.clear();''')
edit(e,'        self.file.set_len(size, TIME).map_err(errno)','''        self.file.set_len(size, TIME).map_err(errno)?;
        ostd::early_println!("W50 resized ino={} size={}",self.file.inode(),size);
        Ok(())''')
d=root/"kernel/core/comps/virtio/src/device/block/device.rs"
edit(d,'            match RespStatus::try_from(resp.status) {','''            ostd::early_println!("W50 used {:?} status={}",complete_request.bio_request.type_(),resp.status);
            match RespStatus::try_from(resp.status) {''')
edit(d,'        if !self.features.contains(BlockFeatures::FLUSH) {','''        if !self.features.contains(BlockFeatures::FLUSH) {
            ostd::early_println!("W50 no hardware flush");''')
