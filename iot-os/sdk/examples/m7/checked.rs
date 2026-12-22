// SPDX-License-Identifier: MPL-2.0
use ext_flow_api::*;
pub struct Plugin;
impl Services for Plugin {
    const TABLE: &'static [Route] = &[MAP, READ, UDP];
    fn apply(r: Request) -> Result<Request> {
        if matches!(r, Request::Value(13)) {
            return Err(Error::Callback);
        }
        if Self::TABLE.iter().any(|v| v.kind == r.kind()) {
            Ok(r)
        } else {
            Err(Error::Unknown)
        }
    }
}
