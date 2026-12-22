// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
use ext_flow_api::*;
#[derive(Default)]
pub struct Plugin {
    queue: [u64; CAP],
    head: usize,
    len: usize,
    seq: usize,
    handler: Option<Handler>,
    closed: bool,
}
impl Executor for Plugin {
    fn run(&mut self, d: &mut dyn Driver) -> Result<()> {
        loop {
            match d.poll()? {
                Step::Accept(t) => {
                    self.push(t)?;
                    if self.len == CAP {
                        self.drain(d)?
                    }
                }
                Step::Flush => self.drain(d)?,
                Step::Stop => return self.stop(d),
            }
        }
    }
    const WORKERS: usize = 2;
    fn register(&mut self, h: Handler) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        if self.handler.is_some() {
            return Err(Error::Duplicate);
        }
        self.handler = Some(h);
        Ok(())
    }
    fn replace(&mut self, h: Handler) -> Result<Handler> {
        if self.closed {
            return Err(Error::Closed);
        }
        let slot = self.handler.as_mut().ok_or(Error::Unknown)?;
        Ok(core::mem::replace(slot, h))
    }
    fn pending(&self) -> usize {
        self.len
    }
    fn push(&mut self, t: u64) -> Result<()> {
        if self.closed || self.handler.is_none() {
            return Err(Error::Closed);
        }
        if self.len == CAP {
            return Err(Error::Full);
        }
        self.queue[(self.head + self.len) % CAP] = t;
        self.len += 1;
        Ok(())
    }
    fn drain(&mut self, s: &mut dyn Sink) -> Result<()> {
        let h = self.handler.ok_or(Error::Closed)?;
        let mut result = Ok(());
        while self.len > 0 {
            let t = self.queue[self.head];
            self.head = (self.head + 1) % CAP;
            self.len -= 1;
            let r = h(s, t, self.seq % 2);
            self.seq = self.seq.wrapping_add(1);
            result = result.and(r);
        }
        result
    }
    fn stop(&mut self, s: &mut dyn Sink) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        self.closed = true;
        let result = self.drain(s);
        self.handler = None;
        result
    }
}
