# SPDX-License-Identifier: MPL-2.0
"""Single-vCPU Memcached lock checkpoints, in a disposable source copy."""
from pathlib import Path
import sys

src = Path(sys.argv[1]) / "guest/src"
p = src / "descriptor.rs"
s = p.read_text()
s += """
impl Files {
    pub(super) fn test_net(&self, id: usize, name: &str) {
        use core::sync::atomic::{AtomicUsize, Ordering};
        static SEEN: AtomicUsize = AtomicUsize::new(0);
        if SEEN.fetch_or(1 << id, Ordering::Relaxed) & (1 << id) == 0 {
            assert!(self.table.try_lock().is_some());
            ostd::early_println!("NET table free {}", name);
        }
    }
}
"""
for i, (key, name) in enumerate([
    ("let Ok(listener) = TcpIpv4Listener::bind", "listen"),
    ("let Some((stream, peer)) = listener.accept_with_peer()", "accept"),
    ("let event = if operation == 2 {", "epoll_ctl"),

]):
    assert s.count(key) == 1, key
    s = s.replace(key, f'self.test_net({i}, "{name}");\n        ' + key)
# H4.8 consumes both values in retire. Probe only after it has released the lock.
key = "aster_linux_ops::writeback::retire(files, retired);"
assert s.count(key) == 1
s = s.replace(key, key + '\n        self.test_net(3, "retire");')
p.write_text(s)
p = src / "lib.rs"
s = p.read_text()
for i, (key, name) in enumerate([
    ("let result = operation(object);", "socket_io"),
    ("if let Some(ready) = descriptor::Files::ready(", "epoll_wait"),
    ("file.write_vectors(space, vectors,", "sendmsg"),
    ("let transferred = self.files.read_vectors(", "readv"),
], start=4):
    assert key in s
    s = s.replace(key, f'self.files.test_net({i}, "{name}");\n        ' + key)
p.write_text(s)
