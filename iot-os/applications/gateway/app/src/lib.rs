// SPDX-License-Identifier: MPL-2.0
use iot_api::{Frame, Payload, Stage};

const REQUEST: &[u8] = b"\x05\x02WF\x39localhost\x42\x27\x66\x49/moisture\xff";
const HEADER: &[u8] = b"POST /moisture HTTP/1.1\r\nHost: localhost:10086\r\n\r\n";

fn parse(frame: &Frame) -> Option<Payload> {
    frame.strip_prefix(REQUEST).and_then(|p| p.try_into().ok())
}
fn response(bytes: Payload) -> [u8; HEADER.len() + 4] {
    let mut out = [0; HEADER.len() + 4];
    out[..HEADER.len()].copy_from_slice(HEADER);
    out[HEADER.len()..].copy_from_slice(&bytes);
    out
}

#[derive(Default)]
pub struct Plugin;
impl Stage<Frame> for Plugin {
    type Output = Option<Payload>;
    fn apply(&mut self, frame: Frame) -> Self::Output {
        parse(&frame)
    }
}
impl Stage<Payload> for Plugin {
    type Output = [u8; HEADER.len() + 4];
    fn apply(&mut self, bytes: Payload) -> Self::Output {
        response(bytes)
    }
}
