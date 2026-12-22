// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#![allow(dead_code, unexpected_cfgs)]
#[path = "../../../../runtime/core/arena.rs"]
mod arena;
#[path = "../../../../runtime/core/assembly.rs"]
mod assembly;
#[cfg(test)]
mod tests {
    use super::arena::Arena;
    use ext_mem_api::*;
    use std::alloc::Layout;
    type Bits = ext_mem_bits::Plugin;
    type Binary = ext_mem_binary::Plugin;
    fn layout(n: usize, a: usize) -> Layout {
        Layout::from_size_align(n, a).unwrap()
    }

    fn exercise<A: Pool>(binary: bool) {
        let mut a = Arena::<A>::new().unwrap();
        let mut b = Arena::<A>::new().unwrap();
        for (n, align) in [(0, 1), (257, 2), (1, 512)] {
            let before = a.view();
            assert!(a.allocate(layout(n, align)).is_err());
            assert_eq!(a.view(), before)
        }
        let (g, _) = a.allocate(layout(32, 32)).unwrap();
        let before = b.view();
        assert!(b.bytes(&g).is_err());
        let g = b.release(g).unwrap_err();
        assert_eq!(b.view(), before);
        a.release(g).unwrap();
        let mut all = (0..16)
            .map(|_| a.allocate(layout(16, 16)).unwrap())
            .collect::<Vec<_>>();
        all.sort_by_key(|e| e.1);
        let before = a.view();
        assert!(a.allocate(layout(1, 1)).is_err());
        assert_eq!(a.view(), before);
        for i in (0..16).rev().step_by(2) {
            a.release(all.remove(i).0).unwrap()
        }
        let before = a.view();
        assert!(a.allocate(layout(32, 16)).is_err());
        assert_eq!(a.view(), before);
        for (g, _) in all {
            a.release(g).unwrap()
        }
        let (g, _) = a.allocate(layout(256, 256)).unwrap();
        a.release(g).unwrap();
        let mut seed = 9123u32;
        let mut live = Vec::new();
        let mut bytes = [false; 256];
        for step in 0..20000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let v = seed as usize;
            if !live.is_empty() && v % 3 == 0 {
                let (g, offset, len, tag) = live.swap_remove(v % live.len());
                assert!(a.bytes(&g).unwrap().iter().all(|&x| x == tag));
                a.release(g).unwrap();
                bytes[offset..offset + len].fill(false);
            } else {
                let n = (v >> 8) % 99 + 1;
                let align = 1 << ((v >> 16) % 9);
                let len = if binary {
                    n.max(align).max(16).next_power_of_two()
                } else {
                    n.div_ceil(16) * 16
                };
                let stride = if binary { len } else { align.max(16) };
                let fits = (0..=256 - len)
                    .step_by(stride)
                    .any(|i| bytes[i..i + len].iter().all(|x| !*x));
                let before = a.view();
                let got = a.allocate(layout(n, align));
                assert_eq!(got.is_ok(), fits);
                if let Ok((g, i)) = got {
                    assert_eq!(i % stride, 0);
                    assert!(bytes[i..i + len].iter().all(|x| !*x));
                    bytes[i..i + len].fill(true);
                    let buf = a.bytes(&g).unwrap();
                    assert_eq!(buf.len(), n);
                    assert!(buf.iter().all(|x| *x == 0));
                    buf.fill(step as u8);
                    live.push((g, i, len, step as u8));
                } else {
                    assert_eq!(before, a.view())
                }
            }
        }
        for (g, _, _, _) in live {
            a.release(g).unwrap()
        }
        let (g, _) = a.allocate(layout(256, 1)).unwrap();
        a.release(g).unwrap();
    }
    #[test]
    fn bitmap() {
        exercise::<Bits>(false)
    }
    #[test]
    fn buddy() {
        exercise::<Binary>(true)
    }
    #[test]
    fn duplicate_and_stale() {
        for mut alg in [Bits::EMPTY] {
            let s = alg.take(layout(1, 1)).unwrap();
            assert!(alg.give(s));
            assert!(!alg.give(s))
        }
        let mut alg = Binary::EMPTY;
        let s = alg.take(layout(17, 1)).unwrap();
        assert!(alg.give(s));
        assert!(!alg.give(s));
        let mut a = super::assembly::Pool::new().unwrap();
        let ticket = a.view().propose(0);
        let g = a.commit(layout(16, 1), ticket).unwrap();
        a.release(g).unwrap();
        assert!(a.commit(layout(16, 1), ticket).is_err());
    }
    #[derive(Clone, Copy)]
    struct Fault;
    impl Pool for Fault {
        const EMPTY: Self = Self;
        fn take(&mut self, _: Layout) -> Option<Span> {
            Some(Span { offset: 0, len: 16 })
        }
        fn occupied(&self) -> u16 {
            0
        }
        fn give(&mut self, _: Span) -> bool {
            true
        }
    }
    #[test]
    fn invalid_index() {
        let mut a = Arena::<Fault>::new().unwrap();
        let before = a.view();
        assert!(a.allocate(layout(16, 1)).is_err());
        assert_eq!(before, a.view())
    }
    #[test]
    fn layout_boundaries() {
        let table = [16, 32, 64, 128, 256, 512, 1024, 2048];
        for n in 0..=8193 {
            for p in 0..14 {
                let a = 1 << p;
                let l = layout(n, a);
                let valid = n > 0 && a <= 4096;
                let large = n.div_ceil(4096) * 4096;
                assert_eq!(classify(&[], l), valid.then_some(large));
                assert_eq!(
                    classify(&table, l),
                    valid.then_some(if n.max(a) > 2048 {
                        large
                    } else {
                        n.max(a).max(16).next_power_of_two()
                    })
                )
            }
        }
    }
    #[test]
    fn heap_reference() {
        let mut h = ext_mem_slabs::Plugin::EMPTY;
        let mut live = [(0usize, 0usize); LIMIT];
        for i in 0..LIMIT {
            let t = h.plan(2048).unwrap();
            assert_eq!(t, Target::New(i));
            h.acquired(t, 2048, false);
            let t = h.plan(2048).unwrap();
            assert_eq!(t, Target::Reuse(i));
            h.acquired(t, 2048, true);
        }
        assert_eq!(h.plan(16), None);
        for i in (0..LIMIT).rev() {
            assert_eq!(h.release(Some(i), 2048, 1), Return::Keep);
            assert_eq!(h.release(Some(i), 2048, 0), Return::Drop)
        }
        let mut seed = 97u32;
        for _ in 0..30000 {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let i = seed as usize % LIMIT;
            if live[i].1 != 0 && seed >> 31 != 0 {
                let (s, count) = live[i];
                let left = count - 1;
                assert_eq!(
                    h.release(Some(i), s, left),
                    if left == 0 {
                        Return::Drop
                    } else {
                        Return::Keep
                    }
                );
                live[i] = (s, left);
            } else {
                let size = 16 << ((seed >> 13) % 8);
                let expected = live
                    .iter()
                    .position(|&(s, n)| s == size && n > 0 && s * n < 4096)
                    .map(Target::Reuse)
                    .or_else(|| live.iter().position(|v| v.1 == 0).map(Target::New));
                assert_eq!(h.plan(size), expected);
                if let Some(t @ (Target::New(j) | Target::Reuse(j))) = expected {
                    live[j] = (size, live[j].1 + 1);
                    h.acquired(t, size, live[j].1 * size == 4096)
                }
            }
        }
        let mut p = ext_mem_pages::Plugin::EMPTY;
        assert!(p.plan(16).is_none());
        for _ in 0..5000 {
            let t = p.plan(8192).unwrap();
            p.acquired(t, 8192, false);
            assert_eq!(p.release(None, 8192, 0), Return::Large)
        }
    }
}
