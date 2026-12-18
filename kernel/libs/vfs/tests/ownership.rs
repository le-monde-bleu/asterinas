// SPDX-License-Identifier: MPL-2.0

use std::{cell::Cell, collections::BTreeSet};

use aster_vfs::{locks, path, writeback::{self, Stage}};

#[test]
fn permission_before_dot_or_child() {
    for name in [".", "..", "db"] {
        let result: Result<(), i32> = path::lookup(
            name, || Err(13), || panic!(), || panic!(), |_| panic!(),
        );
        assert_eq!(result, Err(13));
    }
    assert_eq!(path::component("dir///db"), ("dir", "db", true));
    assert_eq!(path::component("dir/"), ("dir", "", true));
    assert_eq!(path::component("db"), ("db", "", false));
    assert_eq!(path::check_name("é", 1, 36), Err(36));
}

#[test]
fn first_conflicting_owner_and_half_open_ranges() {
    let held = [(1, (0, 9)), (2, (0, 3)), (3, (4, usize::MAX)), (4, (3, 7))];
    let conflict = |item: &(usize, (usize, usize))| {
        item.0 != 1 && locks::overlaps(item.1, (3, 5))
    };
    assert_eq!(locks::first(held, conflict), Some(held[2]));
    assert_eq!(locks::first(held[..2].iter().copied(), conflict), None);
    assert!(!locks::overlaps((5, 8), (2, 5)));
}

#[test]
fn prepared_does_not_cancel_an_older_request() {
    for stage in [Stage::Prepared, Stage::Submitting] {
        let dirty = Cell::new(false);
        let busy = Cell::new(true);
        stage.rollback(|| dirty.set(true), || {
            assert!(dirty.get());
            busy.set(false);
        });
        assert!(dirty.get());
        assert_eq!(busy.get(), stage == Stage::Prepared);
    }
}

#[test]
fn alias_dedup_stops_on_error_and_retry_revisits_failed_object() {
    let mut called = Vec::new();
    for attempt in 0..2 {
        let mut seen = BTreeSet::new();
        let result = [1, 1, 2, 2, 3].into_iter().try_for_each(|key| {
            writeback::once(key, |id| seen.insert(id), || {
                called.push(key);
                if attempt == 0 && key == 2 { Err(5) } else { Ok(()) }
            })
        });
        assert_eq!(result, if attempt == 0 { Err(5) } else { Ok(()) });
    }
    assert_eq!(called, [1, 2, 1, 2, 3]);
}
