// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_flow_api::*;
pub struct Plugin;
impl Services for Plugin {
    const TABLE: &'static [Route] = &[UDP, READ, MAP];
    fn apply(r: Request) -> Result<Request> {
        match r {
            Request::Scale(_) => Err(Error::Unknown),
            Request::Value(13) => Err(Error::Callback),
            _ => Ok(r),
        }
    }
}
