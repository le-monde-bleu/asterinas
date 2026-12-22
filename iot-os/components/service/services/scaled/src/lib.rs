// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_flow_api::*;
pub struct Plugin;
impl Services for Plugin {
    const TABLE: &'static [Route] = &[SCALE, UDP, READ, MAP];
    fn apply(r: Request) -> Result<Request> {
        match r {
            Request::Value(13) => Err(Error::Callback),
            Request::Scale(v) => Ok(Request::Scale(v.checked_mul(2).ok_or(Error::Range)?)),
            Request::Value(v) => Ok(Request::Value(v.saturating_add(1))),
            _ => Ok(r),
        }
    }
}
