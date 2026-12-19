// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]

extern crate self as ostd;
#[path = "../../ostd/src/assembly.rs"]
mod assembly;
#[path = "../src/contract.rs"]
mod contract;
#[path = "../src/safety.rs"]
mod safety;
use core::alloc::Layout;

use assembly::*;

#[test]
fn same_faults_as_boot() {
    safety::verify()
}

#[test]
fn wrong_pool_and_bad_layout_do_not_mutate() {
    let mut a = Pool::new().unwrap();
    let mut b = Pool::new().unwrap();
    let view = a.view();
    let l = Layout::from_size_align(32, 32).unwrap();
    for (offset, error) in [
        (16, Reject::Alignment),
        (240, Reject::Range),
        (usize::MAX, Reject::Range),
    ] {
        assert_eq!(a.commit(l, view.propose(offset)).unwrap_err(), error);
        assert_eq!(view, a.view());
    }
    for (size, align, err) in [
        (0, 1, Reject::Range),
        (257, 1, Reject::Range),
        (8, 512, Reject::Alignment),
    ] {
        assert_eq!(
            a.commit(
                Layout::from_size_align(size, align).unwrap(),
                view.propose(0)
            )
            .unwrap_err(),
            err
        );
        assert_eq!(a.view(), view);
    }
    assert_eq!(b.commit(l, view.propose(0)).unwrap_err(), Reject::Stale);
    let grant = a.commit(l, view.propose(0)).unwrap();
    let before = b.view();
    assert_eq!(b.bytes(&grant), Err(Reject::Stale));
    let grant = b.release(grant).unwrap_err();
    assert_eq!(b.view(), before);
    a.release(grant).unwrap();
    assert_eq!(a.commit(l, view.propose(0)).unwrap_err(), Reject::Stale);
}

#[test]
fn every_overlap_and_fragmentation() {
    let mut pool = Pool::new().unwrap();
    let l = Layout::from_size_align(16, 16).unwrap();
    let mut grants = Vec::new();
    for i in 0..16 {
        let g = pool.commit(l, pool.view().propose(i * 16)).unwrap();
        pool.bytes(&g).unwrap().fill(i as u8);
        grants.push(g);
    }
    let view = pool.view();
    for i in 0..16 {
        for count in 1..=16 - i {
            let request = Layout::from_size_align(count * 16, 16).unwrap();
            assert_eq!(
                pool.commit(request, view.propose(i * 16)).unwrap_err(),
                Reject::Busy
            );
            assert_eq!(pool.view(), view);
        }
    }
    for i in (0..16).step_by(2).rev() {
        pool.release(grants.remove(i)).unwrap();
    }
    assert!(
        !(0..256)
            .step_by(16)
            .any(|i| pool.view().fits(i, Layout::new::<[u8; 32]>()))
    );
    for (i, g) in grants.into_iter().enumerate() {
        assert_eq!(pool.bytes(&g).unwrap(), [(2 * i + 1) as u8; 16]);
        pool.release(g).unwrap();
    }
    assert!(pool.view().fits(0, Layout::new::<[u8; 256]>()));
}

#[test]
fn failed_migrations_preserve_the_current_and_ready_set() {
    let mut t = Tasks::<u8, 3>::new();
    let a = t.spawn(1).unwrap();
    let b = t.spawn(2).unwrap();
    let c = t.spawn(3).unwrap();
    t.dispatch(a).unwrap();
    let before = t.ready();
    assert_eq!(t.candidate(b), Some(&2));
    assert_eq!(t.candidate(a), None);
    assert_eq!(t.spawn(4), Err(Reject::Full));
    assert_eq!(t.spawn(1), Err(Reject::Busy));
    assert_eq!(t.migrate(&[c, b], 1), Err(Reject::Full));
    for bad in [&[c, c][..], &[b], &[a, b], &[a, b, c]] {
        assert_eq!(t.migrate(bad, 3), Err(Reject::Membership));
        assert_eq!(t.ready(), before);
        assert_eq!(t.current(), Some(&1));
    }
    t.migrate(&[c, b], 2).unwrap();
    assert_eq!(t.ready().items(), &[c, b]);
    t.dispatch(c).unwrap();
    assert_eq!(t.dispatch(a), Err(Reject::Stale));
    assert_eq!(t.current(), Some(&3));
    t.dispatch(b).unwrap();
    assert_eq!(t.exit(), Some(2));
}

#[test]
fn cross_table_and_recycled_slot() {
    let mut t = Tasks::<u8, 1>::new();
    let foreign = Tasks::<u8, 1>::new().spawn(3).unwrap();
    let mut old = foreign;
    for _ in 0..10000 {
        let live = t.spawn(3).unwrap();
        assert_eq!(t.dispatch(old), Err(Reject::Stale));
        assert_eq!(t.ready().items(), &[live]);
        t.dispatch(live).unwrap();
        t.block().unwrap();
        assert_eq!(t.dispatch(live), Err(Reject::Stale));
        let wake = t.wake(&3).unwrap();
        assert_eq!(t.dispatch(live), Err(Reject::Stale));
        t.dispatch(wake).unwrap();
        assert_eq!(t.exit(), Some(3));
        old = wake;
    }
}

#[test]
fn competing_claims_have_one_winner() {
    let barrier = std::sync::Barrier::new(8);
    std::thread::scope(|scope| {
        let attempts: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    let lease = Lease::<64>::claim();
                    barrier.wait();
                    lease.is_ok()
                })
            })
            .collect();
        assert_eq!(
            attempts
                .into_iter()
                .map(|a| a.join().unwrap() as usize)
                .sum::<usize>(),
            1
        );
    });
    drop(Lease::<64>::claim().unwrap());
    assert_eq!(Lease::<0>::claim().unwrap_err(), Reject::Range);
}

#[test]
fn positive_bindings_and_timer_absence() {
    use contract::*;
    assert!(Timer::observed(0).is_none());
    let _timer = bind(RoundRobin, Timer::observed(1).unwrap());
    assert_eq!(bind(Priority, Ranked(4)).0, 4);
    assert_eq!(attributes(5).0, 5);
    blocking(Thread);
    let _event = Event;
}
