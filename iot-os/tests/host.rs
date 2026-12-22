// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]

#[path = "../runtime/core/assembly.rs"]
mod assembly;
#[path = "../runtime/core/contract.rs"]
mod contract;
#[path = "../runtime/core/safety.rs"]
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

fn storage_trace<const N: usize, S: queues::QueueStore<N>>() {
    let mut table = Tasks::<usize, N, S>::new();
    let mut expected = Vec::new();
    for i in 0..N {
        table.spawn(i).unwrap();
        expected.push(i);
    }
    assert_eq!(table.spawn(N), Err(Reject::Full));
    if N == 0 {
        return;
    }
    // Rotate the physical head through every position, then mix middle,
    // head and tail dispatches. The oracle only stores logical task IDs.
    for turn in 0..1024 {
        let ready = table.ready();
        let ids = ready.items();
        assert_eq!(
            ids.iter()
                .map(|&id| *table.candidate(id).unwrap())
                .collect::<Vec<_>>(),
            expected
        );
        if turn % 37 == 36 {
            let mut order = ids.to_vec();
            if order.len() > 1 {
                order[0] = order[1];
                assert_eq!(table.migrate(&order, N), Err(Reject::Membership));
                assert_eq!(table.ready(), ready);
            }
            let mut order = ids.to_vec();
            order.reverse();
            table.migrate(&order, N).unwrap();
            expected.reverse();
            continue;
        }
        let pos = if turn % 20 < 10 { 0 } else { turn % ids.len() };
        let selected = ids[pos];
        let previous = table.current().copied();
        table.dispatch(selected).unwrap();
        let running = expected.remove(pos);
        assert_eq!(table.current(), Some(&running));
        if let Some(id) = previous {
            expected.push(id);
        }
        assert_eq!(table.dispatch(selected), Err(Reject::Stale));
        if N == 1 || turn % 3 == 0 {
            table.block().unwrap();
            table.wake(&running).unwrap();
            assert_eq!(table.wake(&running), Err(Reject::Busy));
            expected.push(running);
        } else if turn % 5 == 0 {
            assert_eq!(table.exit(), Some(running));
            table.spawn(running).unwrap();
            expected.push(running);
        }
    }
}

#[test]
fn interchangeable_storage_preserves_logical_order() {
    use queues::{Packed, Ring};
    storage_trace::<0, Packed<0>>();
    storage_trace::<0, Ring<0>>();
    storage_trace::<1, Packed<1>>();
    storage_trace::<1, Ring<1>>();
    storage_trace::<5, Packed<5>>();
    storage_trace::<5, Ring<5>>();
    storage_trace::<8, Packed<8>>();
    storage_trace::<8, Ring<8>>();
}
