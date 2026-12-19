// SPDX-License-Identifier: MPL-2.0

//! QEMU ISA NE2000, 8-bit programmed I/O. Remote DMA addresses are offsets
//! in the NIC's own RAM. No guest physical addresses are given to the NIC.
use ostd::{arch::device::io_port::ReadWriteAccess, io::IoPort};

use super::wire::MAC;
use crate::assembly::Lease;

const START: u8 = 0x46;
const STOP: u8 = 0x80;
const TX: u8 = 0x40;
const DATA: usize = 16;

pub(super) struct Nic {
    ports: [IoPort<u8, ReadWriteAccess>; 17],
    _grant: Lease<16>,
}

impl Nic {
    fn put(&self, r: usize, v: u8) {
        self.ports[r].write(v);
    }
    fn get(&self, r: usize) -> u8 {
        self.ports[r].read()
    }

    pub(super) fn open() -> Self {
        let grant = Lease::claim().expect("NIC lease");
        let dev = Self {
            ports: core::array::from_fn(|i| IoPort::acquire(0x300 + i as u16).expect("NIC port")),
            _grant: grant,
        };
        assert!(IoPort::<u8, ReadWriteAccess>::acquire(0x300).is_err());
        dev.init();
        dev
    }

    fn init(&self) {
        self.put(0, 0x21);
        self.put(14, 0x48);
        self.put(10, 0);
        self.put(11, 0);
        self.put(12, 0x20);
        self.put(13, 2);
        self.put(1, START);
        self.put(2, STOP);
        self.put(3, START);
        self.put(7, 255);
        self.put(15, 0);
        self.put(0, 0x61);
        for (i, b) in MAC.iter().enumerate() {
            self.put(i + 1, *b);
        }
        self.put(7, START + 1);
        self.put(0, 0x22);
        self.put(13, 0);
        self.put(12, 4);
        assert_eq!(self.get(3), START, "missing NE2000");
    }

    fn transfer(&self, address: u16, n: usize, command: u8) {
        self.put(0, 0x22);
        self.put(8, address as u8);
        self.put(9, (address >> 8) as u8);
        self.put(10, n as u8);
        self.put(11, (n >> 8) as u8);
        self.put(0, command);
    }

    pub(super) fn send(&mut self, data: &[u8]) -> bool {
        // QEMU completes transmission synchronously. Never spin on a stuck NIC.
        if self.get(0) & 4 != 0 || !(60..=1514).contains(&data.len()) {
            return false;
        }
        self.transfer(u16::from(TX) << 8, data.len(), 0x12);
        for b in data {
            self.put(DATA, *b);
        }
        self.put(4, TX);
        self.put(5, data.len() as u8);
        self.put(6, (data.len() >> 8) as u8);
        self.put(0, 0x26);
        self.get(4) & 1 != 0
    }

    pub(super) fn recv(&mut self, buf: &mut [u8]) -> Option<usize> {
        let mut page = self.get(3).wrapping_add(1);
        if page == STOP {
            page = START;
        }
        self.put(0, 0x62);
        let current = self.get(7);
        self.put(0, 0x22);
        if page == current {
            return None;
        }
        if !(START..STOP).contains(&page) || !(START..STOP).contains(&current) {
            self.init();
            return Some(0);
        }
        self.transfer(u16::from(page) << 8, 4, 0x0a);
        let [status, next, lo, hi] = core::array::from_fn(|_| self.get(DATA));
        let size = usize::from(u16::from_le_bytes([lo, hi]));
        if !(START..STOP).contains(&next) || next == page {
            self.init();
            return Some(0);
        }
        let n = if status & 1 != 0 && (18..=buf.len() + 4).contains(&size) {
            self.transfer((u16::from(page) << 8) + 4, size - 4, 0x0a);
            for byte in &mut buf[..size - 4] {
                *byte = self.get(DATA);
            }
            size - 4
        } else {
            0
        };
        self.put(3, if next == START { STOP - 1 } else { next - 1 });
        self.put(7, 0xff);
        Some(n)
    }
}
