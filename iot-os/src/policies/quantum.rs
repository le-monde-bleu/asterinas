// SPDX-License-Identifier: MPL-2.0
//! Charge only ticks with competition. A dispatch starts a fresh quantum.
pub(crate) struct Quantum<const TICKS: u8>(u8);
impl<const T: u8> Quantum<T> {
    pub(crate) const fn new() -> Self {
        assert!(T > 0);
        Self(T)
    }
    pub(crate) fn tick(&mut self, contended: bool) -> bool {
        if !contended {
            self.0 = T;
            return false;
        }
        self.0 -= 1;
        if self.0 == 0 {
            self.0 = T;
            true
        } else {
            false
        }
    }
}
