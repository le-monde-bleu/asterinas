// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use core::alloc::Layout;
/// Offsets and lengths are bytes. A backend may reserve more than requested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub offset: usize,
    pub len: usize,
}
pub trait Pool: Copy + Send {
    const EMPTY: Self;
    fn take(&mut self, layout: Layout) -> Option<Span>;
    fn give(&mut self, span: Span) -> bool;
    /// Occupied 16-byte quanta, independently checked by the storage owner.
    fn occupied(&self) -> u16;
}
pub const LIMIT: usize = 256;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Large,
    New(usize),
    Reuse(usize),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Return {
    Large,
    Keep,
    Drop,
}
pub trait Heap: Send {
    const EMPTY: Self;
    /// No state change until the storage owner confirms a successful allocation.
    fn plan(&self, size: usize) -> Option<Target>;
    fn acquired(&mut self, target: Target, size: usize, full: bool);
    fn release(&mut self, index: Option<usize>, size: usize, remaining: usize) -> Return;
}
pub const fn classify(table: &[usize], layout: Layout) -> Option<usize> {
    if layout.size() == 0 || layout.align() > 4096 {
        return None;
    }
    let mut i = 0;
    while i < table.len() {
        if layout.size() <= table[i] && layout.align() <= table[i] {
            return Some(table[i]);
        }
        i += 1;
    }
    Some(layout.size().div_ceil(4096) * 4096)
}
