// SPDX-License-Identifier: MPL-2.0

use alloc::vec::Vec;

use ostd::{
    mm::{FallibleVmRead, FallibleVmWrite, VmReader, VmSpace, VmWriter},
    sync::{Mutex, WaitQueue},
};

pub(super) const REQUEST_HEADER: usize = 12;
pub(super) const RESPONSE_HEADER: usize = 16;
#[cfg(feature = "thumbnailer-http")]
pub(super) const MAX_INPUT: usize = 32 * 1024 * 1024;
pub(super) const MAX_OUTPUT: usize = 16 * 1024 * 1024;

/// The HTTP server serializes requests to one persistent user task.
pub(super) struct Worker {
    state: Mutex<State>,
    requests: WaitQueue,
    responses: WaitQueue,
}

#[derive(Default)]
struct State {
    request: Vec<u8>,
    request_offset: usize,
    response: Vec<u8>,
    stopped: bool,
}

pub(super) fn field(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

impl Worker {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(State::default()),
            requests: WaitQueue::new(),
            responses: WaitQueue::new(),
        }
    }

    pub fn exchange(&self, request: Vec<u8>) -> Option<Vec<u8>> {
        {
            let mut state = self.state.lock();
            if state.stopped || !state.request.is_empty() || !state.response.is_empty() {
                return None;
            }
            state.request = request;
        }
        self.requests.wake_one();
        self.responses.wait_until(|| {
            let mut state = self.state.lock();
            if state.response.len() >= RESPONSE_HEADER {
                let length = field(&state.response, 4) as usize;
                if length > MAX_OUTPUT || state.response.len() > RESPONSE_HEADER + length {
                    state.stopped = true;
                    return Some(None);
                }
                if state.response.len() == RESPONSE_HEADER + length {
                    return Some(Some(core::mem::take(&mut state.response)));
                }
            }
            state.stopped.then_some(None)
        })
    }

    pub fn stop(&self) {
        self.state.lock().stopped = true;
        self.requests.wake_one();
        self.responses.wake_one();
    }

    pub fn read(&self, space: &VmSpace, addr: usize, len: usize, wait: bool) -> isize {
        if len == 0 {
            return 0;
        }
        let read_ready = || {
            let mut state = self.state.lock();
            if state.stopped {
                return Some(0);
            }
            let offset = state.request_offset;
            if state.request.is_empty() {
                return None;
            }
            let count = len.min(state.request.len() - offset);
            let Ok(mut writer) = space.writer(addr, count) else {
                return Some(-14);
            };
            let mut input = VmReader::from(&state.request[offset..offset + count]);
            let written = match writer.write_fallible(&mut input) {
                Ok(written) => written,
                Err((_, 0)) => return Some(-14),
                Err((_, partial)) => partial,
            };
            state.request_offset += written;
            if state.request_offset == state.request.len() {
                state.request = Vec::new();
                state.request_offset = 0;
            }
            Some(written as isize)
        };
        if wait {
            self.requests.wait_until(read_ready)
        } else {
            read_ready().unwrap_or(0)
        }
    }

    pub fn write(&self, space: &VmSpace, addr: usize, len: usize) -> isize {
        let mut state = self.state.lock();
        if state.stopped {
            return -32;
        }
        let start = state.response.len();
        if len > MAX_OUTPUT + RESPONSE_HEADER - start {
            return -27;
        }
        let Ok(mut reader) = space.reader(addr, len) else {
            return -14;
        };
        if state.response.try_reserve(len).is_err() {
            return -12;
        }
        state.response.resize(start + len, 0);
        let mut output = VmWriter::from(&mut state.response[start..]);
        let written = match reader.read_fallible(&mut output) {
            Ok(written) => written,
            Err((_, partial)) => partial,
        };
        state.response.truncate(start + written);
        drop(state);
        self.responses.wake_one();
        if written == 0 && len != 0 {
            -14
        } else {
            written as isize
        }
    }
}
