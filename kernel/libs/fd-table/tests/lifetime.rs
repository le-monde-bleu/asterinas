// SPDX-License-Identifier: MPL-2.0

use std::{
    ops::Range,
    sync::{Arc, Mutex, Weak, atomic::{AtomicUsize, Ordering}},
    thread,
};

use aster_fd_table::{Access, Descriptor, FdTable, Reservation};

struct Table(Mutex<(FdTable<Slot>, usize)>);
struct Slot(Arc<usize>);

impl Access for &Table {
    type Entry = Slot;
    fn with<R>(&self, op: impl FnOnce(&mut FdTable<Slot>, Range<usize>) -> R) -> R {
        let mut state = self.0.lock().unwrap();
        let limit = state.1;
        op(&mut state.0, 3..limit)
    }
}

impl Descriptor for Slot {
    type Object = usize;
    type Owner = (Weak<Table>, Arc<AtomicUsize>);

    fn object(&self) -> &Arc<usize> {
        &self.0
    }

    fn on_close(&self, owner: &Self::Owner) {
        assert!(owner.0.upgrade().unwrap().0.try_lock().is_ok());
        owner.1.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn claim_bound_to_table_across_limit_change_and_abort() {
    let a = Table(Mutex::new((FdTable::new(), 4)));
    let b = Table(Mutex::new((FdTable::new(), 4)));
    let claim = Reservation::acquire(&a).unwrap();
    let other = Reservation::acquire(&b).unwrap();
    assert!(Reservation::acquire(&a).is_none());
    thread::scope(|s| {
        s.spawn(|| {
            let mut state = a.0.lock().unwrap();
            assert!(state.0.opened(3).is_none());
            state.1 = 3;
        });
    });
    assert_eq!(claim.publish(Slot(Arc::new(7))), 3);
    drop(other);
    assert_eq!(Reservation::acquire(&b).unwrap().publish(Slot(Arc::new(8))), 3);
    assert_eq!((&a).with(|t, _| **t.opened(3).unwrap()), 7);
    assert_eq!((&b).with(|t, _| **t.opened(3).unwrap()), 8);
    drop((&a).with(|t, _| t.remove(3)));
    assert!(Reservation::acquire(&a).is_none());
    a.0.lock().unwrap().1 = 4;
    for _ in 0..64 {
        drop(Reservation::acquire(&a).unwrap());
    }
    assert!(Reservation::acquire(&a).is_some());
}

#[test]
fn detach_once_per_alias_and_final_release_after_last_pin() {
    let a = Arc::new(Table(Mutex::new((FdTable::new(), 5))));
    let calls = Arc::new(AtomicUsize::new(0));
    let owner = (Arc::downgrade(&a), calls.clone());
    let t = a.as_ref();
    let fd = Reservation::acquire(t).unwrap().publish(Slot(Arc::new(7)));
    let alias = t.with(|tab, range| tab.dup_lowest(fd, range, Slot)).unwrap();
    let pin = t.with(|tab, _| tab.opened(fd).unwrap().clone());
    let weak = Arc::downgrade(&pin);
    assert!(t.with(|tab, range| tab.dup_lowest(fd, range, Slot)).is_none());
    let detached = t.with(|tab, _| tab.detach(fd, owner.clone())).unwrap();
    assert!(t.with(|tab, _| tab.detach(fd, owner.clone())).is_none());
    assert_eq!(Reservation::acquire(t).unwrap().publish(Slot(Arc::new(9))), fd);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    drop(detached);
    drop(t.with(|tab, _| tab.detach(alias, owner.clone())).unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(Arc::strong_count(&pin), 1);
    assert_eq!(*pin, 7);
    drop(pin);
    assert!(weak.upgrade().is_none());
    assert_eq!(t.with(|tab, _| **tab.opened(fd).unwrap()), 9);
    drop(t.with(|tab, _| tab.detach(fd, owner)).unwrap());
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    assert!(t.with(|tab, _| tab.idxes_and_items().next().is_none()));
}
