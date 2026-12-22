// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#[path = "../runtime/adapters/net/wire.rs"]
mod wire;
use wire::{Packet, parse, reply};
const FRAME: [u8; 54] = [
    82, 84, 0, 18, 52, 86, 82, 85, 10, 0, 2, 2, 8, 0, 69, 0, 0, 40, 0, 0, 64, 0, 64, 17, 34, 181,
    10, 0, 2, 2, 10, 0, 2, 15, 128, 1, 39, 102, 0, 20, 245, 230, 73, 79, 1, 3, 0, 0, 0, 1, 0, 0, 0,
    20,
];

#[test]
fn truncated_and_corrupt() {
    for n in 0..FRAME.len() {
        assert!(parse(&FRAME[..n]).is_none());
    }
    for i in [
        0, 12, 14, 16, 17, 20, 21, 23, 24, 26, 30, 34, 36, 38, 40, 42, 53,
    ] {
        let mut f = FRAME;
        f[i] ^= 1;
        assert!(parse(&f).is_none(), "{i}");
    }
    let mut no_check = FRAME;
    no_check[40..42].fill(0);
    assert!(matches!(parse(&no_check), Some(Packet::Data(_))));
}
#[test]
fn reply_lengths_and_padding() {
    let Some(Packet::Data(d)) = parse(&FRAME) else {
        panic!()
    };
    assert_eq!(d, &FRAME[42..]);
    let out = reply(&FRAME, Some(&[7; 16]));
    assert_eq!(out[42..58], [7; 16]);
    assert_eq!(out[58..], [0; 2]);
    assert_eq!(out[34..38], [39, 102, 128, 1]);
    assert_eq!(out[26..30], [10, 0, 2, 15]);
}
#[test]
fn arp_target() {
    let mut f = FRAME;
    f[..6].fill(255);
    f[12..22].copy_from_slice(&[8, 6, 0, 1, 8, 0, 6, 4, 0, 1]);
    f.copy_within(6..12, 22);
    f[38..42].copy_from_slice(&[10, 0, 2, 15]);
    assert!(matches!(parse(&f), Some(Packet::Arp)));
    let out = reply(&f, None);
    assert_eq!(out[21], 2);
    assert_eq!(out[32..42], f[22..32]);
    f[41] = 16;
    assert!(parse(&f).is_none());
}
