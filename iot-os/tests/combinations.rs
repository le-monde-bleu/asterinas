// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]

use core::alloc::Layout;

use iot_api::{Device, FreeRegions, Message, Placement, Stage};
use iot_components::*;

#[path = "../runtime/core/assembly.rs"]
mod assembly;
use assembly::{Free, Pool, Reject};

impl FreeRegions for Free {
    fn fits(&self, offset: usize, layout: Layout) -> bool {
        Free::fits(self, offset, layout)
    }
}

type Standard = Schedule<Highest, Defer, Higher, Higher, Highest>;
type Mixed = Schedule<Highest, Higher, Defer, Always, Oldest>;
type Plain = Schedule<Oldest, Defer, Defer, Defer, Oldest>;

#[test]
fn change_one_hook_without_reordering_others() {
    for a in 0..=3u8 {
        for b in 0..=3u8 {
            let ready = [a, b];
            let best = Some(usize::from(b > a));
            assert_eq!(Standard::pick(&ready, false), best);
            assert_eq!(Standard::pick(&ready, true), best);
            assert_eq!(Mixed::pick(&ready, false), best);
            assert_eq!(Mixed::pick(&ready, true), Some(0));
            assert_eq!(Mixed::request(Event::Spawn, &a, &b), b > a);
            assert!(!Mixed::request(Event::Wake, &a, &b));
            assert!(Mixed::request(Event::Tick, &a, &b));
            assert!(!Standard::request(Event::Spawn, &a, &b));
            assert_eq!(Standard::request(Event::Wake, &a, &b), b > a);
            assert_eq!(Standard::request(Event::Tick, &a, &b), b > a);
        }
    }
    assert_eq!(Plain::pick(&[(), ()], false), Some(0));
    assert_eq!(Plain::pick(&[] as &[()], true), None);
    assert_eq!(Standard::pick(&[] as &[u8], false), None);
}

#[test]
fn both_placement_orders_obey_the_same_authority() {
    type Front = Scan<256, 16, false>;
    type Back = Scan<256, 16, true>;
    let l = Layout::new::<[u8; 32]>();
    for reverse in [false, true] {
        let mut pool = Pool::new().unwrap();
        let mut blocks = Vec::new();
        for i in 0..8 {
            let view = pool.view();
            let offset = if reverse {
                Back::propose(&view, l)
            } else {
                Front::propose(&view, l)
            }
            .unwrap();
            assert_eq!(offset, if reverse { 224 - i * 32 } else { i * 32 });
            let region = view.propose(offset);
            let block = pool.commit(l, region).unwrap();
            pool.bytes(&block).unwrap().fill(i as u8);
            let after = pool.view();
            assert_eq!(pool.commit(l, region).unwrap_err(), Reject::Busy);
            assert_eq!(pool.view(), after);
            blocks.push((block, region));
        }
        assert_eq!(Front::propose(&pool.view(), l), None);
        assert_eq!(Back::propose(&pool.view(), l), None);
        for (i, (block, region)) in blocks.into_iter().enumerate() {
            assert_eq!(pool.bytes(&block).unwrap(), [i as u8; 32]);
            pool.release(block).unwrap();
            let after = pool.view();
            assert_eq!(pool.commit(l, region).unwrap_err(), Reject::Stale);
            assert_eq!(pool.view(), after);
        }
        assert!(pool.view().fits(0, Layout::new::<[u8; 256]>()));
    }
}

#[derive(Default)]
struct Echo;
impl Device for Echo {
    fn handle(&mut self, m: Message) -> u16 {
        m.kind
    }
}

#[test]
fn nested_service_filters_invalid_and_unknown_identifiers() {
    type Service = Then<Decode<0x4657>, Then<Route<{ 1 << 3 }>, Handler<Echo>>>;
    let mut service = Service::default();
    for id in 0..=u16::MAX {
        let [lo, hi] = id.to_le_bytes();
        assert_eq!(
            service.apply([0x57, 0x46, lo, hi, 0, 0, 0, 0]),
            if id == 3 { 3 } else { 0 }
        );
    }
    assert_eq!(service.apply([0, 0, 3, 0, 0, 0, 0, 0]), 0);
}
