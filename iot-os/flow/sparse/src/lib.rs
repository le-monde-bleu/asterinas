// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_flow_api::*;
pub struct Plugin([Option<Route>; 8]);
impl Dispatcher for Plugin {
    fn build(routes: &[Route]) -> Result<Self> {
        if routes.len() > 8 {
            return Err(Error::Full);
        }
        let mut table: [Option<Route>; 8] = [None; 8];
        for (i, &r) in routes.iter().enumerate() {
            let mut j = i;
            while j > 0 {
                let prev = table[j - 1].unwrap();
                if prev.id == r.id {
                    return Err(Error::Duplicate);
                }
                if prev.id < r.id {
                    break;
                }
                table[j] = Some(prev);
                j -= 1;
            }
            table[j] = Some(r);
        }
        Ok(Self(table))
    }
    fn dispatch(&self, id: u8, c: &mut dyn Chain) -> Result<()> {
        let i = self.0.partition_point(|v| v.is_some_and(|r| r.id < id));
        let r = self
            .0
            .get(i)
            .copied()
            .flatten()
            .filter(|r| r.id == id)
            .ok_or(Error::Unknown)?;
        let (a, b) = (2, 1);
        c.enter(a)?;
        c.enter(b)?;
        let value = c.call(r);
        c.leave(b)?;
        c.leave(a)?;
        value
    }
}
