// SPDX-License-Identifier: MPL-2.0
use core::sync::atomic::{AtomicUsize, Ordering::SeqCst};

use crate::{
    contract::{MayBlock, Thread},
    dispatch::{Dispatcher, Injector, Route, Routine},
    lifecycle::{Chain, Controller, Error, Init, Slots},
    recipe,
};

static SLOTS: Slots<{ crate::scheduler::LIMIT }> = Slots::new();
static CLOSED: AtomicUsize = AtomicUsize::new(0);

struct Validate;
struct Close(u8);
impl Init<Option<u8>> for Validate {
    type Guard = Close;
    fn init(&self, rank: &Option<u8>) -> Result<Close, Error> {
        Ok(Close(rank.ok_or(Error::Invalid)?))
    }
}
impl Drop for Close {
    fn drop(&mut self) {
        CLOSED.fetch_add(1, SeqCst);
    }
}
struct Kernel;
struct Create<F>(Option<u8>, F);
struct Yield;
struct Interrupt;
struct Tick;
const CREATE: u16 = 1;
const YIELD: u16 = 2;
const TIMER: u16 = 0x100;
impl<C: MayBlock, F: FnOnce() + Send + 'static> Routine<C> for Create<F> {
    type Output = Result<(), Error>;
    fn serve(self, _: C) -> Self::Output {
        #[cfg(feature = "modular")]
        {
            crate::scheduler::spawn(self.0.ok_or(Error::Invalid)?, self.1)
        }
        #[cfg(not(feature = "modular"))]
        {
            let init = Chain(&SLOTS, Validate);
            #[cfg(feature = "runtime")]
            let init = Chain(init, crate::runtime::Initialize);
            let entry = Controller(init).prepare(&self.0, self.1)?;
            #[cfg(feature = "runtime")]
            let (tag, attrs) = entry.guard();
            #[cfg(not(feature = "runtime"))]
            let attrs = entry.guard();
            let (rank, slot) = attrs;
            let data = recipe::task(rank.0, slot.1);
            #[cfg(feature = "runtime")]
            let data = recipe::Record {
                extension: tag.field(),
                ..data
            };
            crate::platform::spawn(move || entry.run(), data).map_err(|_| Error::Build)
        }
    }
}
impl<C: MayBlock> Routine<C> for Yield {
    type Output = ();
    fn serve(self, _: C) {
        crate::platform::yield_now()
    }
}
impl Routine<Interrupt> for Tick {
    type Output = ();
    fn serve(self, _: Interrupt) {
        super::on_tick()
    }
}
impl<F: FnOnce() + Send + 'static> Route<Thread, Create<F>> for Kernel {
    const ID: u16 = CREATE;
}
impl Route<Thread, Yield> for Kernel {
    const ID: u16 = YIELD;
}
impl Route<Interrupt, Tick> for Kernel {
    const ID: u16 = TIMER;
}

struct Meter;
static ENTER: AtomicUsize = AtomicUsize::new(0);
static LEAVE: AtomicUsize = AtomicUsize::new(0);
impl Injector for Meter {
    fn enter(&self, id: u16) {
        if id == CREATE {
            ENTER.fetch_add(1, SeqCst);
        }
    }
    fn leave(&self, id: u16) {
        if id == CREATE {
            LEAVE.fetch_add(1, SeqCst);
        }
    }
}
pub(super) fn spawn(rank: u8, body: impl FnOnce() + Send + 'static) -> Result<(), Error> {
    Dispatcher(Kernel, Meter)
        .dispatch(Thread, CREATE, Create(Some(rank), body))
        .unwrap()
}
pub(super) fn yield_now() {
    Dispatcher(Kernel, ())
        .dispatch(Thread, YIELD, Yield)
        .unwrap()
}
pub(super) fn tick() {
    Dispatcher(Kernel, ())
        .dispatch(Interrupt, TIMER, Tick)
        .unwrap()
}

#[cfg(feature = "gateway")]
struct Decode<'a>(&'a [u8; 32]);
#[cfg(feature = "gateway")]
impl Routine<Thread> for Decode<'_> {
    type Output = Option<[u8; 4]>;
    fn serve(self, _: Thread) -> Self::Output {
        iot_api::Stage::apply(&mut crate::recipe::GatewayCodec::default(), *self.0)
    }
}
#[cfg(feature = "gateway")]
impl Route<Thread, Decode<'_>> for Kernel {
    const ID: u16 = 3;
}
#[cfg(feature = "gateway")]
pub(super) fn decode(frame: &[u8; 32]) -> Option<[u8; 4]> {
    Dispatcher(Kernel, ())
        .dispatch(Thread, 3, Decode(frame))
        .unwrap()
}

pub(super) fn verify() {
    assert_eq!(SLOTS.live(), 1);
    assert_eq!(CLOSED.load(SeqCst), 6);
    assert_eq!(
        Dispatcher(Kernel, Meter)
            .dispatch(Thread, CREATE, Create(None, || panic!("invalid entry")))
            .unwrap(),
        Err(Error::Invalid)
    );
    assert_eq!(SLOTS.live(), 1);
    assert_eq!(CLOSED.load(SeqCst), 6);
    assert!(
        Dispatcher(Kernel, Meter)
            .dispatch(Thread, YIELD, Create(Some(1), || panic!("wrong route")))
            .is_err()
    );
    // The bootstrap spawn may still be suspended while root is executing.
    let n = ENTER.load(SeqCst);
    assert_eq!(n, 8);
    assert!((n - 1..=n).contains(&LEAVE.load(SeqCst)));
    crate::platform::early_println!("IOT LIFE live=1 finalized=6 rollback=ok");
    crate::platform::early_println!("IOT ROUTE create=8 mismatch=reject tick=ok");
}
