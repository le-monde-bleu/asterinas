// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_flow_api::*;
pub struct Plugin([Option<Route>; 96]);
impl Dispatcher for Plugin {
    fn build(routes: &[Route]) -> Result<Self> {
        let mut table = [None; 96];
        for &r in routes {
            let slot = table.get_mut(r.id as usize).ok_or(Error::Range)?;
            if slot.is_some() {
                return Err(Error::Duplicate);
            }
            *slot = Some(r);
        }
        Ok(Self(table))
    }
    fn dispatch(&self, id: u8, c: &mut dyn Chain) -> Result<()> {
        let r = self
            .0
            .get(id as usize)
            .copied()
            .flatten()
            .ok_or(Error::Unknown)?;
        let (a, b) = (1, 2);
        c.enter(a)?;
        c.enter(b)?;
        let value = c.call(r);
        c.leave(b)?;
        c.leave(a)?;
        value
    }
}
