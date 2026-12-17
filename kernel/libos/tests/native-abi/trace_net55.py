# SPDX-License-Identifier: MPL-2.0
"""Instrument only an explicitly marked disposable VM checkout."""
from pathlib import Path
import sys

root = Path(sys.argv[1]).resolve()
assert (root / ".net55-trace").is_file()
p = root / "kernel/core/comps/virtio/src/device/network/device.rs"
s = p.read_text()
for key, insert in [
    ("device.transport.finish_init();", 'ostd::early_println!("N55 callbacks registered");'),
    ("let packet = rx_buffer.finish_dma(len as usize);", '''
        static RX: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        let n = RX.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
        if n.is_power_of_two() { ostd::early_println!("N55 rx finished {}", n); }'''),
    ("self.tx_buffers[token as usize] = Some(tx_buffer);", '''
        static SENT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
        let n = SENT.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
        if n.is_power_of_two() { ostd::early_println!("N55 tx retained {}", n); }'''),
    ("self.tx_buffers[token as usize] = None;", '''
            static USED: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
            let n = USED.fetch_add(1, core::sync::atomic::Ordering::Relaxed) + 1;
            if n.is_power_of_two() { ostd::early_println!("N55 tx retired {}", n); }''')
]:
    assert s.count(key) == 1
    s = s.replace(key, key + "\n        " + insert)
s = s.replace("debug_assert!(self.tx_buffers[token as usize].is_none());",
              "assert!(self.tx_buffers[token as usize].is_none());")
s = s.replace("self.tx_buffers[token as usize] = None;",
              "assert!(self.tx_buffers[token as usize].take().is_some());")
p.write_text(s)
p = root / "kernel/libos/src/net/background.rs"
s = p.read_text()
key = "timer::register_callback_on_cpu(move || state.tick());"
assert s.count(key) == 1
p.write_text(s.replace(key, key + '\n        ostd::early_println!("N55 poll and timer armed");'))
