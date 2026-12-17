# SPDX-License-Identifier: MPL-2.0
"""Instrument a disposable guest source copy only, after stable lookup."""
from pathlib import Path
import sys
p=Path(sys.argv[1])/"guest/src/descriptor/sqlite_file.rs"
s=p.read_text()
key="        |handle, start, length| {\n            if write {"
assert s.count(key)==1
p.write_text(s.replace(key,key+"""
                if start == 123 && length == 1 {
                    ostd::early_println!("PIN old");
                    space.writer(address+1,1).unwrap().write_val(&1u8).unwrap();
                    while space.reader(address+2,1).unwrap().read_val::<u8>().unwrap()==0 {
                        ostd::task::Task::yield_now();
                    }
                    ostd::early_println!("RESUME old");
                }"""))
