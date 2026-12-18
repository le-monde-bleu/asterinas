// SPDX-License-Identifier: MPL-2.0
#![cfg(all(feature = "regular", feature = "eventfd"))]

use aster_file::{
    eventfd::{AddError, MAX, add, consume, readiness},
    regular::{Access, Offset},
};

#[test]
fn permission_precedes_dispatch() {
    let mut access = Access { path_only: true, readable: true, writable: false };
    assert_eq!(access.plan(false, Some(4), true), None);
    access.path_only = false;
    assert_eq!(access.plan(true, None, true), None);
    assert_eq!(access.plan(false, None, true), Some(Offset::Sequential));
    assert_eq!(access.plan(false, None, false), Some(Offset::At(0)));
    let at = access.plan(false, Some(4), true).unwrap();
    assert_eq!(at.run(|p| p, |_| panic!("cursor lock")), 4);
    assert_eq!(Offset::Sequential.run(|p| p, |op| op(7)), 7);
}

#[test]
fn kernel_signal_and_user_limit_are_distinct() {
    let mut count = u64::MAX;
    assert!(readiness(count).error);
    assert_eq!(add(&mut count, 0), Err(AddError::WouldBlock));
    assert_eq!(consume(&mut count, true), Some(1));
    assert!(!readiness(count).write);
    assert_eq!(add(&mut count, 1), Err(AddError::WouldBlock));
    assert_eq!(add(&mut count, u64::MAX), Err(AddError::Invalid));
    assert_eq!(consume(&mut count, false), Some(MAX));
    assert_eq!(consume(&mut count, false), None);
    assert!(!readiness(count).read && readiness(count).write);
}
