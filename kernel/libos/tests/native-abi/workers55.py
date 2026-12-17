# SPDX-License-Identifier: MPL-2.0
"""Enable the existing SMP placement checker in a disposable Memcached port."""
from pathlib import Path
import sys

port = Path(sys.argv[1]).resolve()
assert (port / ".workers55").is_file()
p = port / "guest/src/lib.rs"
s = p.read_text().replace('feature = "smp-check"', 'feature = "network"')
key = "regs.rax = match threads.send_message("
assert s.count(key) == 1
p.write_text(s.replace(key, """static SENT: AtomicU32 = AtomicU32::new(0);
                    if let Some(mask) = 1u32.checked_shl(thread_id)
                        && SENT.fetch_or(mask, Ordering::Relaxed) & mask == 0
                    {
                        smp_check::record(thread_id, "sendmsg");
                    }
                    """ + key))

# The placement decision moved into the task adapter in H6.1.
adapter = p.with_name("task.rs")
source = adapter.read_text()
assert source.count('feature = "smp-check"') == 1
adapter.write_text(source.replace('feature = "smp-check"', 'feature = "network"'))
