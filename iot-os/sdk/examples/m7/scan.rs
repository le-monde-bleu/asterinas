// SPDX-License-Identifier: MPL-2.0
use ext_flow_api::*;
pub struct Plugin([Option<Route>; 4]);
impl Dispatcher for Plugin {
    fn build(rs: &[Route]) -> Result<Self> {
        let mut a = Self([None; 4]);
        for (i, &r) in rs.iter().enumerate() {
            if rs[..i].iter().any(|v| v.id == r.id) {
                return Err(Error::Duplicate);
            }
            *a.0.get_mut(i).ok_or(Error::Full)? = Some(r);
        }
        Ok(a)
    }
    fn dispatch(&self, id: u8, c: &mut dyn Chain) -> Result<()> {
        let r = *self
            .0
            .iter()
            .flatten()
            .find(|v| v.id == id)
            .ok_or(Error::Unknown)?;
        for k in [2, 1] {
            c.enter(k)?
        }
        let status = c.call(r);
        for k in [1, 2] {
            c.leave(k)?
        }
        status
    }
}
