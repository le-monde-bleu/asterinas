// SPDX-License-Identifier: MPL-2.0

use core::alloc::Layout;

use crate::assembly::{Lease, Pool, Reject, Tasks};

pub(crate) fn verify() {
    let mut p = Pool::new().unwrap();
    let half = Layout::from_size_align(128, 16).unwrap();
    let a = p.commit(half, p.view().propose(0)).unwrap();
    let b = p.commit(half, p.view().propose(128)).unwrap();
    p.bytes(&a).unwrap().fill(0x55);
    p.bytes(&b).unwrap().fill(0xaa);
    let before = p.view();
    let replay = before.propose(128);
    assert_eq!(p.commit(half, replay).unwrap_err(), Reject::Busy);
    assert_eq!(p.view(), before);
    assert_eq!(p.bytes(&a).unwrap(), [0x55; 128]);
    assert_eq!(p.bytes(&b).unwrap(), [0xaa; 128]);
    p.release(a).unwrap();
    p.release(b).unwrap();
    assert_eq!(p.commit(half, replay).unwrap_err(), Reject::Stale);
    let all = p
        .commit(
            Layout::from_size_align(256, 256).unwrap(),
            p.view().propose(0),
        )
        .unwrap();
    assert_eq!(p.bytes(&all).unwrap(), [0; 256]);
    p.release(all).unwrap();

    let mut tasks = Tasks::<u8, 2>::new();
    let old = tasks.spawn(1).unwrap();
    tasks.dispatch(old).unwrap();
    assert_eq!(tasks.dispatch(old), Err(Reject::Stale));
    tasks.block().unwrap();
    assert_eq!(tasks.dispatch(old), Err(Reject::Stale));
    let wake = tasks.wake(&1).unwrap();
    assert_eq!(tasks.wake(&1), Err(Reject::Busy));
    tasks.dispatch(wake).unwrap();
    assert_eq!(tasks.exit(), Some(1));
    let new = tasks.spawn(2).unwrap();
    let before = tasks.ready();
    assert_eq!(tasks.dispatch(wake), Err(Reject::Stale));
    assert_eq!(tasks.ready(), before);
    tasks.dispatch(new).unwrap();
    assert_eq!(tasks.current(), Some(&2));

    let uart = Lease::<1>::claim().unwrap();
    assert_eq!(Lease::<3>::claim().unwrap_err(), Reject::Busy);
    let sensor = Lease::<2>::claim().unwrap();
    drop((uart, sensor));
    drop(Lease::<3>::claim().unwrap());
}
