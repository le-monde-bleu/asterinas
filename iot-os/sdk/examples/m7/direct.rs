// SPDX-License-Identifier: MPL-2.0
use ext_flow_api::*;
#[derive(Default)]
pub struct Plugin {
    slots: [u64; CAP],
    len: usize,
    next: usize,
    handler: Option<Handler>,
    closed: bool,
}
impl Executor for Plugin {
    const WORKERS: usize = 0;
    fn run(&mut self, d: &mut dyn Driver) -> Result<()> {
        loop {
            match d.poll()? {
                Step::Accept(v) => {
                    self.push(v)?;
                    self.drain(d)?
                }
                Step::Flush => self.drain(d)?,
                Step::Stop => return self.stop(d),
            }
        }
    }
    fn register(&mut self, f: Handler) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        if self.handler.is_some() {
            return Err(Error::Duplicate);
        }
        self.handler = Some(f);
        Ok(())
    }
    fn replace(&mut self, f: Handler) -> Result<Handler> {
        if self.closed {
            return Err(Error::Closed);
        }
        let old = self.handler.ok_or(Error::Unknown)?;
        self.handler = Some(f);
        Ok(old)
    }
    fn push(&mut self, n: u64) -> Result<()> {
        if self.closed || self.handler.is_none() {
            return Err(Error::Closed);
        }
        *self.slots.get_mut(self.len).ok_or(Error::Full)? = n;
        self.len += 1;
        Ok(())
    }
    fn pending(&self) -> usize {
        self.len
    }
    fn drain(&mut self, s: &mut dyn Sink) -> Result<()> {
        let f = self.handler.ok_or(Error::Closed)?;
        let mut result = Ok(());
        for t in &self.slots[..core::mem::take(&mut self.len)] {
            result = result.and(f(s, *t, self.next));
            self.next ^= 1;
        }
        result
    }
    fn stop(&mut self, s: &mut dyn Sink) -> Result<()> {
        if self.closed {
            return Err(Error::Closed);
        }
        self.closed = true;
        let r = self.drain(s);
        self.handler = None;
        r
    }
}
