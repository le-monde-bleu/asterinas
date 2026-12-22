// SPDX-License-Identifier: MPL-2.0
//! No component can select a caller or invoke a privileged handler.
//! A chain only stages a result. Publication happens after complete unwinding.
use ext_flow_api::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caller {
    Sensor,
    Application,
    Endpoint,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Context {
    Event,
    Thread,
    Irq,
}

struct Pending<S> {
    expected: Route,
    input: Request,
    layers: [u8; 2],
    depth: usize,
    result: Option<Result<Request>>,
    invalid: bool,
    trace: u16,
    marker: core::marker::PhantomData<S>,
}
impl<S: Services> Chain for Pending<S> {
    fn enter(&mut self, x: u8) -> Result<()> {
        if self.depth == 2
            || self.result.is_some()
            || !(1..=2).contains(&x)
            || self.layers.contains(&x)
        {
            self.invalid = true;
            return Err(Error::Chain);
        }
        self.layers[self.depth] = x;
        self.depth += 1;
        self.trace = self.trace * 10 + x as u16;
        Ok(())
    }
    fn call(&mut self, r: Route) -> Result<()> {
        if self.result.is_some() {
            self.invalid = true;
            return Err(Error::Duplicate);
        }
        if self.depth != 2 || self.invalid {
            self.invalid = true;
            return Err(Error::Chain);
        }
        if r != self.expected {
            self.invalid = true;
            return Err(Error::Permission);
        }
        let result = S::apply(self.input).and_then(|v| {
            if v.kind() == r.kind {
                Ok(v)
            } else {
                Err(Error::Signature)
            }
        });
        self.result = Some(result);
        result.map(|_| ())
    }
    fn leave(&mut self, x: u8) -> Result<()> {
        if self.result.is_none() || self.depth == 0 || self.layers[self.depth - 1] != x {
            self.invalid = true;
            return Err(Error::Chain);
        }
        self.depth -= 1;
        self.trace = self.trace * 10 + x as u16;
        Ok(())
    }
}
pub struct Gate<D, S> {
    router: D,
    marker: core::marker::PhantomData<S>,
    pub trace: u16,
    pub commits: usize,
}
impl<D: Dispatcher, S: Services> Gate<D, S> {
    pub fn new() -> Result<Self> {
        let router = D::build(S::TABLE)?;
        for &r in S::TABLE {
            if ![READ, MAP, UDP, SCALE].contains(&r) {
                return Err(Error::Signature);
            }
            if let Some(dep) = r.requires {
                if !S::TABLE.iter().any(|v| v.id == dep) {
                    return Err(Error::Dependency);
                }
            }
        }
        Ok(Self {
            router,
            marker: core::marker::PhantomData,
            trace: 0,
            commits: 0,
        })
    }
    fn stage(&mut self, r: Route, input: Request) -> Result<Request> {
        let mut p = Pending::<S> {
            expected: r,
            input,
            layers: [0; 2],
            depth: 0,
            result: None,
            invalid: false,
            trace: 0,
            marker: core::marker::PhantomData,
        };
        let status = self.router.dispatch(r.id, &mut p);
        if p.invalid || p.depth != 0 {
            return Err(Error::Chain);
        }
        self.trace = p.trace;
        status?;
        p.result.ok_or(Error::Chain)?
    }
    pub fn invoke(
        &mut self,
        caller: Caller,
        context: Context,
        allowed: bool,
        id: u8,
        mut input: Request,
    ) -> Result<Request> {
        if !allowed {
            return Err(Error::Permission);
        }
        let r = *S::TABLE.iter().find(|r| r.id == id).ok_or(Error::Unknown)?;
        if input.kind() != r.kind {
            return Err(Error::Signature);
        }
        if context == Context::Irq || r.blocking && context != Context::Thread {
            return Err(Error::Context);
        }
        match (caller, input) {
            (Caller::Application, Request::Scale(n) | Request::Value(n)) if n <= 65535 => (),
            (Caller::Application, Request::Scale(_) | Request::Value(_)) => {
                return Err(Error::Range);
            }
            (Caller::Sensor, Request::Sample(_)) | (Caller::Endpoint, Request::Packet(_)) => (),
            _ => return Err(Error::Permission),
        }
        if let Request::Scale(n) = input {
            let Request::Value(mapped) = self.stage(MAP, Request::Value(n))? else {
                return Err(Error::Signature);
            };
            input = Request::Scale(mapped);
        }
        let result = self.stage(r, input)?;
        // Device payloads and readings are immutable in the business routing layer.
        if matches!(input, Request::Packet(_) | Request::Sample(_)) && input != result {
            return Err(Error::Signature);
        }
        self.commits += 1;
        Ok(result)
    }
}

/// FIFO ownership and replay protection, independent of executor storage.
pub struct Inbox<T> {
    slots: [Option<T>; CAP],
    issued: u64,
    consumed: u64,
}
impl<T> Inbox<T> {
    pub const fn new() -> Self {
        Self {
            slots: [const { None }; CAP],
            issued: 0,
            consumed: 0,
        }
    }
    pub fn pending(&self) -> usize {
        (self.issued - self.consumed) as usize
    }
    pub fn reserve(&mut self, v: T) -> Result<u64> {
        if self.pending() == CAP {
            return Err(Error::Full);
        }
        let t = self.issued.checked_add(1).ok_or(Error::Full)?;

        self.slots[(self.issued % CAP as u64) as usize] = Some(v);
        self.issued = t;
        Ok(t)
    }
    pub fn consume(&mut self, t: u64, lane: usize) -> Result<T> {
        if lane >= 2 || self.pending() == 0 || t != self.consumed + 1 {
            return Err(Error::Stale);
        }
        let v = self.slots[(self.consumed % CAP as u64) as usize]
            .take()
            .ok_or(Error::Stale)?;
        self.consumed = t;
        Ok(v)
    }
}
