// SPDX-License-Identifier: MPL-2.0

use std::sync::Arc;

use aster_fd_table::{DupError, FdTable};

#[test]
fn holes_and_lowered_limit() {
    let mut t = FdTable::new();
    assert_eq!(t.install(10, 5..8), Ok(5));
    assert_eq!(t.install_many([11, 12], 3..6).unwrap(), [3, 4]);
    assert_eq!(t.remove(3), Some(11));
    assert_eq!(t.vacant(3..7), Some([3, 6]));
    assert_eq!(t.install(13, 3..4), Ok(3));
    assert_eq!(t.install(14, 3..4), Err(14));
    assert_eq!(t.get(5), Some(&10));
    assert_eq!(t.duplicate(99, 6, 4, Clone::clone), Err(DupError::Target));
    assert_eq!(t.duplicate(99, 3, 4, Clone::clone), Err(DupError::Source));
    assert_eq!(t.duplicate(5, 3, 4, Clone::clone), Ok(Some(13)));
    assert_eq!(t.remove(3), Some(10));
}

#[test]
fn rollback_owns_prefix_failed_and_tail() {
    let mut t = FdTable::new();
    let values = [1, 2, 3].map(Arc::new);
    let err = t.install_many(values.clone(), 3..4).unwrap_err();
    assert_eq!(err.detached, 1);
    assert_eq!(err.entries, values);
    assert!(t.get(3).is_none());
    assert!(values.iter().all(|v| Arc::strong_count(v) == 2));
    drop(err);
    assert!(values.iter().all(|v| Arc::strong_count(v) == 1));
}

#[test]
fn copied_table_independent_shared_object_survives_reuse() {
    let mut t = FdTable::new();
    t.install(Arc::new(7), 0..1).unwrap();
    let child = t.clone();
    let pin = t.remove(0).unwrap();
    t.install(Arc::new(8), 0..1).unwrap();
    assert!(Arc::ptr_eq(child.get(0).unwrap(), &pin));
    assert!(!Arc::ptr_eq(t.get(0).unwrap(), &pin));
}

#[test]
fn invisible_claim_survives_replacement_and_pair_rollback() {
    let mut t = FdTable::new();
    assert_eq!(t.install(1, 0..3), Ok(0));
    let fd = t.reserve(0..3).unwrap();
    assert_eq!(t.remove(fd), None);
    assert_eq!(t.duplicate(0, fd, 3, Clone::clone), Err(DupError::Busy));
    assert_eq!(t.install_many([2, 3], 0..3).unwrap_err().detached, 1);
    assert_eq!(t.clone().vacant(0..3), Some([1, 2]));
    assert_eq!(t.vacant(0..3), Some([2]));
    t.publish(fd, 4);
    assert_eq!(t.get(1), Some(&4));
    let next = t.reserve(0..3).unwrap();
    t.cancel(next);
    assert_eq!(t.install(5, 0..3), Ok(2));
}
