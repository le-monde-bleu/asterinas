// SPDX-License-Identifier: MPL-2.0
use aster_vfs::{open, writeback::Errors};
use std::sync::{Arc, Mutex};
use std::thread;

#[test]
fn independent_subscribers_and_concurrent_aliases() {
    let errors = Errors::default();
    let a = errors.subscribe();
    let b = errors.subscribe();
    errors.record();
    let late = errors.subscribe();
    thread::scope(|scope| {
        let aliases: Vec<_> = (0..16).map(|_| scope.spawn(|| errors.consume(&a))).collect();
        assert_eq!(aliases.into_iter().map(|t| t.join().unwrap() as usize).sum::<usize>(), 1);
    });
    assert!(errors.consume(&b));
    assert!(!errors.consume(&late));
    errors.record();
    assert!(errors.consume(&late));
    assert!(errors.consume(&a));
    assert!(errors.consume(&b));
}

#[test]
fn rejected_construction_does_not_publish() {
    let mut slot = None;
    let put = |slot: &mut Option<u32>, value| {
        open::insert(slot, |s| s.is_some(), || 17, || value, |s, v| *s = Some(*v))
    };
    assert_eq!(put(&mut slot, Err(12)), Err(12));
    assert_eq!(slot, None);
    assert_eq!(put(&mut slot, Ok(42)), Ok(42));
    assert_eq!(put(&mut slot, Ok(99)), Err(17));
    assert_eq!(slot, Some(42));
}

#[cfg(feature = "page-cache")]
#[test]
fn failed_fault_and_racing_retries() {
    use aster_vfs::cache::*;
    let page = Mutex::new(None::<Arc<u32>>);
    let get = |fail| acquire(|| page.lock().unwrap(), |p| (**p).clone(), |mut p| {
        if fail { return Err(5); }
        Ok(p.insert(Arc::new(42)).clone())
    });
    assert_eq!(get(true), Err(5));
    thread::scope(|s| {
        let jobs: Vec<_> = (0..16).map(|_| s.spawn(|| get(false).unwrap())).collect();
        let pages: Vec<_> = jobs.into_iter().map(|j| j.join().unwrap()).collect();
        assert!(pages.iter().all(|p| Arc::ptr_eq(p, &pages[0])));
    });
    assert_eq!(Arc::strong_count(page.lock().unwrap().as_ref().unwrap()), 1);
    assert_eq!(zero_tail(9000, 4097, 4096), Some(4097..8192));
    assert_eq!(zero_tail(4096, 4097, 4096), None);
}

#[cfg(feature = "record-lock")]
#[test]
fn fragments_preserve_exact_byte_set() {
    use aster_vfs::record::subtract;
    for i in 0..12 {
        for j in i+1..=12 {
            for x in 0..12 {
                for y in x+1..=12 {
                    let parts = subtract((i,j), (x,y));
                    let kept: Vec<_> = parts.into_iter().flatten().flat_map(|(l,h)| l..h).collect();
                    assert_eq!(kept, (x..y).filter(|k| !(i..j).contains(k)).collect::<Vec<_>>());
                }
            }
        }
    }
}

#[cfg(feature = "block-layout")]
#[test]
fn ext2_limits_and_first_error() {
    use aster_vfs::ext2::*;
    assert!(!valid(true, 0, 12, 12));
    assert!(!valid(true, 5, 12, 16));
    assert!(!valid(true, 5, 16, 12));
    assert!(valid(true, 5, 16, 16));
    let mut attempts = Vec::new();
    assert_eq!(allocate(100, 33, 16, 20, |n| {
        attempts.push(n);
        (n == 4).then_some(n)
    }), Some(4));
    assert_eq!(attempts, [16,8,4]);
    assert_eq!(allocate(1,0,1,1, |_| panic!()), None::<usize>);
    for fail in 1..=3 {
        let mut n = 0;
        assert_eq!(sync(|stage| {
            n += 1;
            assert_eq!(stage as usize, n-1);
            if n == fail { Err(5) } else { Ok(()) }
        }), Err(5));
        assert_eq!(n, fail);
    }
}
