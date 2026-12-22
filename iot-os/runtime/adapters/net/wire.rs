// SPDX-License-Identifier: MPL-2.0

//! Static IPv4 endpoint for the isolated QEMU user network.
pub(super) const MAC: [u8; 6] = [0x52, 0x54, 0, 0x12, 0x34, 0x56];
const IP: [u8; 4] = [10, 0, 2, 15];
const HOST: [u8; 4] = [10, 0, 2, 2];
const PORT: u16 = 10086;

fn word(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}
fn sum(b: &[u8]) -> u32 {
    b.chunks(2)
        .map(|w| u32::from(w[0]) * 256 + u32::from(w.get(1).copied().unwrap_or(0)))
        .sum()
}
fn checksum(mut x: u32) -> u16 {
    while x > 65535 {
        x = (x >> 16) + (x & 65535);
    }
    !(x as u16)
}
fn udp_sum(b: &[u8]) -> u16 {
    checksum(sum(&b[26..34]) + 17 + u32::from(word(&b[38..])) + sum(&b[34..]))
}

pub(super) enum Packet<'a> {
    Arp,
    Data(&'a [u8]),
}

pub(super) fn parse(b: &[u8]) -> Option<Packet<'_>> {
    if b.len() < 42 || b.len() > 1514 || b[6] & 1 != 0 {
        return None;
    }
    if word(&b[12..]) == 0x806 {
        return ((b[..6] == MAC || b[..6] == [255; 6])
            && b[14..22] == [0, 1, 8, 0, 6, 4, 0, 1]
            && b[22..28] == b[6..12]
            && b[38..42] == IP)
            .then_some(Packet::Arp);
    }
    let len = word(&b[16..]) as usize;
    if b[..6] != MAC
        || word(&b[12..]) != 0x800
        || b[14] != 0x45
        || len < 28
        || len + 14 > b.len()
        || word(&b[20..]) & 0xbfff != 0
        || b[22] == 0
        || b[23] != 17
        || b[26..30] != HOST
        || b[30..34] != IP
        || checksum(sum(&b[14..34])) != 0
        || word(&b[34..]) == 0
        || word(&b[36..]) != PORT
        || word(&b[38..]) as usize != len - 20
    {
        return None;
    }
    let packet = &b[..14 + len];
    if word(&b[40..]) != 0 && udp_sum(packet) != 0 {
        return None;
    }
    Some(Packet::Data(&packet[42..]))
}

// Only called on a validated frame. Never echo padding or unparsed bytes.
pub(super) fn reply(b: &[u8], payload: Option<&[u8; 16]>) -> [u8; 60] {
    let mut out = [0; 60];
    out[..6].copy_from_slice(&b[6..12]);
    out[6..12].copy_from_slice(&MAC);
    out[12..14].copy_from_slice(&b[12..14]);
    if let Some(p) = payload {
        out[14] = 0x45;
        out[17] = 44;
        out[22] = 64;
        out[23] = 17;
        out[26..30].copy_from_slice(&IP);
        out[30..34].copy_from_slice(&HOST);
        let c = checksum(sum(&out[14..34]));
        out[24..26].copy_from_slice(&c.to_be_bytes());
        out[34..36].copy_from_slice(&PORT.to_be_bytes());
        out[36..38].copy_from_slice(&b[34..36]);
        out[39] = 24;
        out[42..58].copy_from_slice(p);
        let c = udp_sum(&out[..58]);
        out[40..42].copy_from_slice(&if c == 0 { 65535 } else { c }.to_be_bytes());
    } else {
        out[14..22].copy_from_slice(&[0, 1, 8, 0, 6, 4, 0, 2]);
        out[22..28].copy_from_slice(&MAC);
        out[28..32].copy_from_slice(&IP);
        out[32..42].copy_from_slice(&b[22..32]);
    }
    out
}
