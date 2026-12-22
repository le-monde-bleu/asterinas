// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#[path = "../runtime/adapters/net/admission.rs"]
mod admission;
use std::collections::VecDeque;

use admission::{Queue, valid};
fn exercise<const R: bool>() {
    for pattern in 0..4096 {
        let mut q = Queue::<usize, R>::new();
        let mut reports = VecDeque::new();
        let mut controls = VecDeque::new();
        let mut fifo = VecDeque::new();
        for i in 0..12 {
            let control = pattern & (1 << i) != 0;
            let expected = fifo.len() < 8 && (!R || control || reports.len() < 6);
            let r = q.push(control, i);
            assert_eq!(r, if expected { Ok(()) } else { Err(i) });
            if expected {
                fifo.push_back(i);
                if control {
                    controls.push_back(i);
                } else {
                    reports.push_back(i);
                }
            }
        }
        let order = if R {
            controls.extend(reports);
            controls
        } else {
            fifo
        };
        assert_eq!(q.len, order.len());
        for i in order {
            assert_eq!(q.pop(), Some(i));
        }
        assert_eq!(q.pop(), None);
        for i in 0..6 {
            assert!(q.push(false, i).is_ok());
        }
    }
}
#[test]
fn compare() {
    exercise::<false>();
    exercise::<true>();
}
#[test]
fn protocol() {
    let mut d = [73, 79, 2, 3, 0, 0, 0, 1, 50, 30, 0, 100];
    assert!(valid(&d));
    d[8] = 101;
    assert!(!valid(&d));
    d[3] = 4;
    assert!(!valid(&d));
    d[8..].copy_from_slice(&[0, 0, 0, 1]);
    assert!(valid(&d));
    d[7] = 0;
    assert!(!valid(&d));
    for i in 0..12 {
        assert!(!valid(&d[..i]));
    }
}
