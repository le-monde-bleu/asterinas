// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Kind {
    Sample,
    Value,
    Packet,
    Scale,
}
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Request {
    Sample(u32),
    Value(u32),
    Packet([u8; 12]),
    Scale(u32),
}
impl Request {
    pub fn kind(self) -> Kind {
        match self {
            Self::Sample(_) => Kind::Sample,
            Self::Value(_) => Kind::Value,
            Self::Packet(_) => Kind::Packet,
            Self::Scale(_) => Kind::Scale,
        }
    }
}
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub struct Route {
    pub id: u8,
    pub kind: Kind,
    pub requires: Option<u8>,
    pub blocking: bool,
}
pub const READ: Route = Route {
    id: 7,
    kind: Kind::Sample,
    requires: None,
    blocking: false,
};
pub const MAP: Route = Route {
    id: 42,
    kind: Kind::Value,
    requires: None,
    blocking: false,
};
pub const UDP: Route = Route {
    id: 83,
    kind: Kind::Packet,
    requires: None,
    blocking: false,
};
pub const SCALE: Route = Route {
    id: 95,
    kind: Kind::Scale,
    requires: Some(42),
    blocking: true,
};
#[derive(Debug, Copy, Clone, Eq, PartialEq)]
pub enum Error {
    Unknown,
    Duplicate,
    Signature,
    Permission,
    Context,
    Range,
    Stale,
    Chain,
    Callback,
    Full,
    Closed,
    Dependency,
}
pub type Result<T> = core::result::Result<T, Error>;
pub trait Services {
    const TABLE: &'static [Route];
    fn apply(request: Request) -> Result<Request>;
}
/// Only immutable typed requests cross this interface. No hardware operation is exposed.
pub trait Chain {
    fn enter(&mut self, layer: u8) -> Result<()>;
    fn call(&mut self, route: Route) -> Result<()>;
    fn leave(&mut self, layer: u8) -> Result<()>;
}
pub trait Dispatcher: Sized {
    fn build(routes: &[Route]) -> Result<Self>;
    fn dispatch(&self, id: u8, chain: &mut dyn Chain) -> Result<()>;
}
pub trait Sink {
    fn process(&mut self, ticket: u64, lane: usize) -> Result<()>;
}
pub type Handler = fn(&mut dyn Sink, u64, usize) -> Result<()>;
pub fn deliver(s: &mut dyn Sink, t: u64, lane: usize) -> Result<()> {
    s.process(t, lane)
}
pub fn reject(_: &mut dyn Sink, _: u64, _: usize) -> Result<()> {
    Err(Error::Closed)
}
pub const CAP: usize = 4;
pub enum Step {
    Accept(u64),
    Flush,
    Stop,
}
pub trait Driver: Sink {
    fn poll(&mut self) -> Result<Step>;
}
pub trait Executor: Default {
    fn run(&mut self, d: &mut dyn Driver) -> Result<()>;
    /// Stateful streams use at most one worker. Stateless datagrams may alternate two.
    const WORKERS: usize;
    fn register(&mut self, h: Handler) -> Result<()>;
    fn replace(&mut self, h: Handler) -> Result<Handler>;
    fn push(&mut self, t: u64) -> Result<()>;
    fn pending(&self) -> usize;
    fn drain(&mut self, s: &mut dyn Sink) -> Result<()>;
    fn stop(&mut self, s: &mut dyn Sink) -> Result<()>;
}
