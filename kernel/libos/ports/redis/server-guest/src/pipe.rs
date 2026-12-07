// SPDX-License-Identifier: MPL-2.0
use alloc::collections::VecDeque;

use crate::State;

pub const FIRST: i32 = crate::FIRST_CLIENT_FD + crate::CLIENT_SLOTS;
const CAPACITY: usize = 4096;

pub struct Pipe {
    bytes: VecDeque<u8>,
    pub open: [bool; 2],
    pub flags: [[bool; 2]; 2],
}

impl Pipe {
    pub fn new() -> Self {
        Self {
            bytes: VecDeque::new(),
            open: [true; 2],
            flags: [[false; 2]; 2],
        }
    }

    pub fn readable(&self) -> bool {
        !self.bytes.is_empty()
    }

    pub fn read(&mut self, target: &mut [u8]) -> usize {
        let count = target.len().min(self.bytes.len());
        for (dest, byte) in target[..count].iter_mut().zip(self.bytes.drain(..count)) {
            *dest = byte;
        }
        count
    }

    pub fn write(&mut self, source: &[u8]) -> usize {
        let count = source.len().min(CAPACITY - self.bytes.len());
        self.bytes.extend(source[..count].iter().copied());
        count
    }
}

pub fn get<'a>(state: &'a State<'_>, fd: i32) -> Option<(&'a Pipe, usize)> {
    let offset = usize::try_from(fd.checked_sub(FIRST)?).ok()?;
    let end = offset % 2;
    let pipe = state.pipes.get(offset / 2)?;
    pipe.open[end].then_some((pipe, end))
}

pub fn get_mut<'a>(state: &'a mut State<'_>, fd: i32) -> Option<(&'a mut Pipe, usize)> {
    let offset = usize::try_from(fd.checked_sub(FIRST)?).ok()?;
    let end = offset % 2;
    let pipe = state.pipes.get_mut(offset / 2)?;
    pipe.open[end].then_some((pipe, end))
}
