// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#![allow(dead_code)]
#[path = "../runtime/core/dispatch.rs"]
mod dispatch;
#[path = "../runtime/core/lifecycle.rs"]
mod lifecycle;
use std::cell::RefCell;

use dispatch::*;
use lifecycle::*;
type Log = RefCell<Vec<i32>>;
struct Phase<'a>(&'a Log, i32);
struct Finish<'a>(&'a Log, i32);
impl Drop for Finish<'_> {
    fn drop(&mut self) {
        self.0.borrow_mut().push(-self.1)
    }
}
impl<'a> Init<i32> for Phase<'a> {
    type Guard = Finish<'a>;
    fn init(&self, fail: &i32) -> Result<Self::Guard, Error> {
        self.0.borrow_mut().push(self.1);
        if *fail == self.1 {
            return Err(Error::Invalid);
        }
        Ok(Finish(self.0, self.1))
    }
}
#[test]
fn initialization_and_reverse_teardown() {
    let log = Log::default();
    let c = Controller(Chain(Phase(&log, 1), Chain(Phase(&log, 2), Phase(&log, 3))));
    for (fail, expected) in [
        (1, vec![1]),
        (2, vec![1, 2, -1]),
        (3, vec![1, 2, 3, -2, -1]),
    ] {
        assert!(matches!(c.prepare(&fail, || panic!()), Err(Error::Invalid)));
        assert_eq!(log.take(), expected);
    }
    drop(c.prepare(&0, || panic!()).unwrap());
    assert_eq!(log.take(), [1, 2, 3, -3, -2, -1]);
    c.prepare(&0, || log.borrow_mut().push(4)).unwrap().run();
    assert_eq!(log.take(), [1, 2, 3, 4, -3, -2, -1]);
}
#[test]
fn saturation_reuse_and_failed_launch() {
    let slots = Slots::<2>::new();
    let c = Controller(&slots);
    let a = c.prepare(&(), || panic!()).unwrap();
    let b = c.prepare(&(), || {}).unwrap();
    assert_eq!((a.guard().1, b.guard().1), (0, 1));
    assert!(matches!(c.prepare(&(), || {}), Err(Error::Full)));
    drop(a);
    let next = c.prepare(&(), || assert_eq!(slots.live(), 2)).unwrap();
    assert_eq!(next.guard().1, 0);
    next.run();
    b.run();
    assert_eq!(slots.live(), 0);
}
struct Map;
struct Alternate;
struct Thread;
struct Request<'a>(&'a Log);
impl Routine<Thread> for Request<'_> {
    type Output = Result<(), u8>;
    fn serve(self, _: Thread) -> Self::Output {
        self.0.borrow_mut().push(3);
        Err(4)
    }
}
impl Route<Thread, Request<'_>> for Map {
    const ID: u16 = 9;
}
impl Route<Thread, Request<'_>> for Alternate {
    const ID: u16 = 10;
}
impl Injector for Phase<'_> {
    fn enter(&self, _: u16) {
        self.0.borrow_mut().push(self.1)
    }
    fn leave(&self, _: u16) {
        self.0.borrow_mut().push(-self.1)
    }
}
#[test]
fn map_replacement_and_error_path_injection() {
    let log = Log::default();
    let d = Dispatcher(Map, (Phase(&log, 1), Phase(&log, 2)));
    assert_eq!(d.dispatch(Thread, 10, Request(&log)), Err(Unmapped));
    assert!(log.borrow().is_empty());
    assert_eq!(d.dispatch(Thread, 9, Request(&log)), Ok(Err(4)));
    assert_eq!(log.take(), [1, 2, 3, -2, -1]);
    assert_eq!(
        Dispatcher(Alternate, ()).dispatch(Thread, 10, Request(&log)),
        Ok(Err(4))
    );
    assert_eq!(log.take(), [3]);
}

#[test]
fn every_number_on_both_maps() {
    fn replay<M: for<'a> Route<Thread, Request<'a>>>(map: M, expected: u16) {
        let log = Log::default();
        let d = Dispatcher(map, Phase(&log, 1));
        for id in 0..=u16::MAX {
            let reply = d.dispatch(Thread, id, Request(&log));
            if id == expected {
                assert_eq!(reply, Ok(Err(4)));
                assert_eq!(log.take(), [1, 3, -1]);
            } else {
                assert_eq!(reply, Err(Unmapped));
                assert!(log.borrow().is_empty());
            }
        }
    }
    replay(Map, 9);
    replay(Alternate, 10);
}

#[test]
fn every_occupancy_of_eight_slots() {
    let slots = Slots::<8>::new();
    for mask in 0u16..256 {
        let mut held: Vec<_> = (0..8).map(|_| (&slots).init(&()).unwrap()).collect();
        held.retain(|s| mask & (1 << s.1) != 0);
        assert_eq!(slots.live(), mask.count_ones() as usize);
        for index in 0..8 {
            if mask & (1 << index) == 0 {
                let slot = (&slots).init(&()).unwrap();
                assert_eq!(slot.1, index);
                held.push(slot);
            }
        }
        assert!(matches!((&slots).init(&()), Err(Error::Full)));
    }
    assert_eq!(slots.live(), 0);
}
