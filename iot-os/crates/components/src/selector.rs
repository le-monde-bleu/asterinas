// SPDX-License-Identifier: MPL-2.0
use iot_api::{Rank, Select};

pub struct Oldest;
impl<A> Select<A> for Oldest {
    fn pick(ready: &[A]) -> Option<usize> {
        (!ready.is_empty()).then_some(0)
    }
}
pub struct Highest;
impl<A: Rank> Select<A> for Highest {
    fn pick(ready: &[A]) -> Option<usize> {
        ready
            .iter()
            .enumerate()
            .min_by_key(|(_, p)| u8::MAX - p.rank())
            .map(|(i, _)| i)
    }
}
