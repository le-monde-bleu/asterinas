// SPDX-License-Identifier: MPL-2.0
//! Value-only Linux socket and vectored I/O rules. No transport or user access.
#![no_std]
#![forbid(unsafe_code)]

pub const MAX_IOV: usize = 1024;
pub const MAX_BYTES: usize = isize::MAX as usize;
pub const TYPE_MASK: i32 = 0xf;

pub fn socket_type(raw: i32) -> (i32, i32) {
    (raw & TYPE_MASK, raw & !TYPE_MASK)
}

/// Native Linux LP64 msghdr. Ignore padding after the two 32-bit fields.
/// Addresses remain untrusted values until an adapter performs user access.
#[derive(Debug)]
pub struct Message {
    pub name: usize,
    pub name_len: i32,
    pub iov: usize,
    pub count: usize,
    pub control: usize,
    pub control_len: usize,
    pub flags: u32,
}

impl Message {
    pub fn decode([name, n, iov, count, control, control_len, flags]: [usize; 7]) -> Self {
        Self {
            name,
            name_len: n as i32,
            iov,
            count,
            control,
            control_len,
            flags: flags as u32,
        }
    }
}

/// K preserves its clamp policy. Restricted adapters can reject truncation.
pub fn take_length(remaining: &mut usize, length: usize) -> usize {
    let accepted = length.min(*remaining);
    *remaining -= accepted;
    accepted
}

/// A completed prefix includes bytes copied in the failing segment. Callers
/// choose whether to return (error, progress) or expose the Linux short count.
/// Inputs must have already passed aggregate length validation.
pub fn transfer<I, E>(
    items: impl IntoIterator<Item = I>,
    mut step: impl FnMut(I, usize) -> Result<(usize, bool), (E, usize)>,
) -> Result<usize, (E, usize)> {
    let mut done = 0;
    for item in items {
        let (bytes, more) = step(item, done).map_err(|(e, n)| (e, done + n))?;
        done += bytes;
        if !more {
            break;
        }
    }
    Ok(done)
}

/// Adapter for checked vectors and Linux signed return values.
pub fn vectors(
    items: impl IntoIterator<Item = (usize, usize)>,
    mut io: impl FnMut(usize, usize, bool) -> isize,
) -> Result<isize, isize> {
    let result = transfer(items, |(base, len), done| {
        if len == 0 {
            return Ok((0, true));
        }
        let n = io(base, len, done == 0);
        if n < 0 {
            return Err((n, 0));
        }
        Ok((n as usize, n as usize == len))
    });
    match result {
        Err((error, 0)) => Err(error),
        Ok(n) | Err((_, n)) => Ok(n as isize),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_and_lengths() {
        let msg = Message::decode([0, usize::MAX, 22, 1025, 0, 8, usize::MAX]);
        assert_eq!((msg.name_len, msg.iov, msg.count, msg.flags), (-1, 22, MAX_IOV + 1, u32::MAX));
        assert_eq!(socket_type(0x80801), (1, 0x80800));
        let mut left = MAX_BYTES;
        assert_eq!(take_length(&mut left, MAX_BYTES - 1), MAX_BYTES - 1);
        assert_eq!(take_length(&mut left, 3), 1);
    }

    #[test]
    fn partial_or_error() {
        let v = [(0, 0), (1, 3), (2, 4)];
        assert_eq!(vectors(v, |_, _, _| -11), Err(-11));
        assert_eq!(vectors(v, |_, _, first| if first { 3 } else { -14 }), Ok(3));
        assert_eq!(vectors(v, |_, _, first| { assert!(first); 2 }), Ok(2));
        assert_eq!(transfer([1, 2], |i, _| if i == 1 { Ok((2, true)) } else { Err((-14, 1)) }), Err((-14, 3)));
    }
}
