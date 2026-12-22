// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#[path = "../runtime/core/policies/levels.rs"]
mod levels;
#[path = "../runtime/core/policies/quantum.rs"]
mod quantum;
#[path = "../runtime/core/registry.rs"]
mod registry;
use core::alloc::Layout;

use iot_api::{FreeRegions, Placement};
use iot_components::{Fit, Scan};
use levels::{ByParity, Levels};
use registry::{Error, Registry};

#[test]
fn transitions() {
    let mut fifo = Levels::<ByParity<false>, 8>::new();
    let mut odd = Levels::<ByParity<true>, 8>::new();
    for n in 0..=8 {
        for mut code in 0..4usize.pow(n as u32) {
            let mut ready = [0; 8];
            for r in &mut ready[..n] {
                *r = [0, 1, 254, 255][code % 4];
                code /= 4;
            }
            let ranks = &ready[..n];
            fifo.rebuild(ranks);
            odd.rebuild(ranks);
            let top = ranks.iter().max();
            assert_eq!(
                fifo.pick(),
                top.and_then(|v| ranks.iter().position(|a| a == v))
            );
            assert_eq!(
                odd.pick(),
                top.and_then(|v| if v % 2 == 1 {
                    ranks.iter().rposition(|a| a == v)
                } else {
                    ranks.iter().position(|a| a == v)
                })
            );
        }
    }
    odd.rebuild(&[]);
    assert_eq!(odd.pick(), None);
}
#[test]
fn countdown() {
    let mut q = quantum::Quantum::<3>::new();
    for i in 1..=30 {
        assert_eq!(q.tick(true), i % 3 == 0);
    }
    assert!(!q.tick(true));
    assert!(!q.tick(false));
    assert!(!q.tick(true));
    assert!(!q.tick(true));
    assert!(q.tick(true));
}
#[test]
fn replace_restore() {
    let mut table = Registry::<usize, usize, usize, 3>::new(0);
    assert_eq!(table.invoke(3, 0), Err(Error::Range));
    assert_eq!(table.invoke(1, 0), Err(Error::Missing));
    assert!(matches!(table.replace(1, |_, _| 0), Err(Error::Missing)));
    table
        .register(1, |s, n| {
            *s += n;
            *s
        })
        .unwrap();
    assert_eq!(table.register(1, |_, _| 0), Err(Error::Occupied));
    assert_eq!(table.invoke(1, 7), Ok(7));
    let old = table
        .replace(1, |s, n| {
            *s *= n;
            *s
        })
        .unwrap();
    assert_eq!(table.invoke(1, 3), Ok(21));
    table.replace(1, old).unwrap();
    assert_eq!(table.invoke(1, 2), Ok(23));
    table.remove(1).unwrap();
    assert_eq!(table.remove(1), Err(Error::Missing));
}
struct View(u16);
impl FreeRegions for View {
    fn fits(&self, off: usize, l: Layout) -> bool {
        off % l.align() == 0
            && off + l.size() <= 256
            && (off / 16..(off + l.size()).div_ceil(16)).all(|i| self.0 & (1 << i) == 0)
    }
}
#[test]
fn placement_oracle() {
    for mask in 0..=u16::MAX {
        let v = View(mask);
        for (n, a) in [(1, 1), (17, 16), (32, 32), (48, 64), (128, 128), (256, 256)] {
            let l = Layout::from_size_align(n, a).unwrap();
            let mut runs = Vec::new();
            for i in 0..16 {
                if !v.fits(i * 16, l) {
                    continue;
                }
                let left = (0..i).rev().take_while(|k| mask & (1 << k) == 0).count();
                let right = (i..16).take_while(|k| mask & (1 << k) == 0).count();
                runs.push((left + right, i * 16));
            }
            assert_eq!(
                Scan::<256, 16, false>::propose(&v, l),
                runs.first().map(|r| r.1)
            );
            assert_eq!(
                Scan::<256, 16, true>::propose(&v, l),
                runs.last().map(|r| r.1)
            );
            assert_eq!(
                Fit::<256, 16, false>::propose(&v, l),
                runs.iter().min_by_key(|r| r.0).map(|r| r.1)
            );
            assert_eq!(
                Fit::<256, 16, true>::propose(&v, l),
                runs.iter().min_by_key(|r| 16 - r.0).map(|r| r.1)
            );
        }
    }
}

#[test]
fn independent_event_handlers() {
    use levels::{Cause::*, Oldest, Ranked, Routes};
    type R = Routes<Oldest, Ranked, Ranked, Oldest>;
    for (cause, want) in [(Yield, 0), (Wait, 3), (Exit, 3), (Tick, 0)] {
        assert_eq!(R::choose(&cause, Some(3)), Some(want));
        assert_eq!(R::choose(&cause, None), None);
    }
}

#[allow(dead_code)]
#[path = "../runtime/core/assembly.rs"]
mod assembly;
#[path = "../runtime/core/buddy.rs"]
mod buddy;

#[test]
fn split_coalesce_scrub() {
    use buddy::Pool;
    let mut a = Pool::new().unwrap();
    let mut b = Pool::new().unwrap();
    let whole = Layout::new::<[u8; 256]>();
    let small = Layout::new::<[u8; 17]>();
    let mut blocks = Vec::new();
    for i in 0..8 {
        let (block, offset) = a.allocate(small).unwrap();
        assert_eq!(offset, 32 * i);
        let bytes = a.bytes(&block).unwrap();
        assert_eq!(bytes.len(), 17);
        bytes.fill(42);
        blocks.push(Some(block));
    }
    assert!(a.allocate(small).is_err());
    for i in [1, 3, 5, 7] {
        a.release(blocks[i].take().unwrap()).unwrap();
    }
    assert!(a.allocate(Layout::new::<[u8; 64]>()).is_err());
    for block in blocks.into_iter().flatten() {
        let returned = b.release(block).unwrap_err();
        a.release(returned).unwrap();
    }
    assert!(a.view().fits(0, whole));
    let (block, off) = a.allocate(whole).unwrap();
    assert_eq!(off, 0);
    assert_eq!(a.bytes(&block).unwrap(), &[0; 256]);
    a.release(block).unwrap();
    for size in 1..=256 {
        for align in [1, 16, 32, 64, 128, 256] {
            let (block, offset) = a
                .allocate(Layout::from_size_align(size, align).unwrap())
                .unwrap();
            assert_eq!(offset % align, 0);
            assert_eq!(a.bytes(&block).unwrap().len(), size);
            a.release(block).unwrap();
        }
    }
    assert!(a.allocate(Layout::new::<[u8; 257]>()).is_err());
}
