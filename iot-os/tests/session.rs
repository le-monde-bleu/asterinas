// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#[path = "../src/workloads/net/service.rs"]
mod service;
use service::{Gateway, valid};

fn msg(seq: u32, kind: u8, value: u32) -> [u8; 12] {
    let mut b = [0; 12];
    b[..4].copy_from_slice(&[b'I', b'O', 1, kind]);
    b[4..8].copy_from_slice(&seq.to_be_bytes());
    b[8..].copy_from_slice(&value.to_be_bytes());
    b
}

#[test]
fn validate_before_admission() {
    for n in 0..1520 {
        let mut b = vec![0; n];
        let take = n.min(12);
        b[..take].copy_from_slice(&msg(1, 3, 100)[..take]);
        assert_eq!(valid(&b), n == 12);
    }
    for kind in 0..=255 {
        assert_eq!(valid(&msg(1, kind, 0)), matches!(kind, 3 | 4));
    }
    for b in [
        msg(0, 3, 50),
        msg(1, 3, 101),
        msg(1, 4, 2),
        msg(1, 4, u32::MAX),
    ] {
        assert!(!valid(&b));
    }
}

#[test]
fn ordered_session() {
    let mut g = Gateway::default();
    for n in 1..=1024 {
        let sample = msg(n, 3, if n % 2 == 1 { 10 } else { 70 });
        let response = g.handle(sample);
        assert_eq!(response[9], if n % 2 == 1 { 5 } else { 6 });
        assert_eq!(response[11], if n % 2 == 1 { 0 } else { 7 });
        assert_eq!(g.handle(sample), response);
        assert_eq!(g.handle(msg(n, 4, 0))[8], 1);
        assert_eq!(g.applied, n);
    }
    let last = msg(u32::MAX, 4, 1);
    assert_eq!(g.handle(last)[8], 0);
    assert_eq!(g.handle(msg(1, 3, 60))[8], 1);
    assert_eq!(g.applied, 1025);
    assert_eq!(g.duplicates, 1024);
    assert_eq!(g.rejected, 1025);
}
