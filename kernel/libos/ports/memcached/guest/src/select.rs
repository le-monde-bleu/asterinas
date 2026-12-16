// SPDX-License-Identifier: MPL-2.0

use alloc::vec::Vec;
use core::time::Duration;

use aster_libos::time::monotonic;
use ostd::{mm::VmSpace, sync::Waiter};

use super::{Threads, descriptor::FD_LIMIT};

const BAD_FD: isize = -9;
const FAULT: isize = -14;
const INVALID: isize = -22;
const WORD_BITS: usize = u64::BITS as usize;
const SET_WORDS: usize = FD_LIMIT as usize / WORD_BITS;
type FdSet = [u64; SET_WORDS];

pub(super) fn wait(
    threads: &Threads,
    space: &VmSpace,
    nfds: usize,
    addresses: [usize; 3],
    timeout: usize,
) -> isize {
    match select(threads, space, nfds, addresses, timeout) {
        Ok(count) => count as isize,
        Err(errno) => errno,
    }
}

fn select(
    threads: &Threads,
    space: &VmSpace,
    nfds: usize,
    addresses: [usize; 3],
    timeout: usize,
) -> Result<usize, isize> {
    if nfds > FD_LIMIT as usize {
        return Err(INVALID);
    }
    let words = nfds.div_ceil(WORD_BITS);
    let mut requested = [[0; SET_WORDS]; 3];
    for (address, set) in addresses.into_iter().zip(&mut requested) {
        if address == 0 || words == 0 {
            continue;
        }
        let mut reader = space
            .reader(address, words * size_of::<u64>())
            .map_err(|_| FAULT)?;
        for word in &mut set[..words] {
            *word = reader.read_val::<u64>().map_err(|_| FAULT)?;
        }
    }
    let deadline = if timeout == 0 {
        None
    } else {
        let mut reader = space.reader(timeout, 16).map_err(|_| FAULT)?;
        let secs = reader.read_val::<i64>().map_err(|_| FAULT)?;
        let micros = reader.read_val::<i64>().map_err(|_| FAULT)?;
        if secs < 0 || !(0..1_000_000).contains(&micros) {
            return Err(INVALID);
        }
        let duration = Duration::new(secs as u64, micros as u32 * 1_000);
        Some(monotonic().checked_add(duration).ok_or(INVALID)?)
    };

    let monitored = (0..nfds).filter(|fd| requested.iter().any(|set| has_fd(set, *fd)));
    let (waiter, waker) = Waiter::new_pair();
    let (count, ready) = loop {
        let _changes = threads.changes.register(&waker);
        if threads
            .group_exit
            .load(core::sync::atomic::Ordering::Acquire)
            != 0
        {
            return Err(-4);
        }
        let sources: Vec<_> = {
            let files = threads.files.lock();
            monitored
                .clone()
                .filter_map(|fd| files.readiness_source(fd as i32))
                .collect()
        };
        let _registrations: Vec<_> = sources
            .iter()
            .map(|source| source.register(&waker))
            .collect();
        let mut ready = [[0; SET_WORDS]; 3];
        let mut count = 0;
        {
            let files = threads.files.lock();
            for fd in monitored.clone() {
                let (readable, writable) = files.readiness(fd as i32).ok_or(BAD_FD)?;
                // The supported descriptors have no out-of-band data.
                for (index, is_ready) in [readable, writable].into_iter().enumerate() {
                    if is_ready && has_fd(&requested[index], fd) {
                        ready[index][fd / WORD_BITS] |= 1 << (fd % WORD_BITS);
                        count += 1;
                    }
                }
            }
        }
        if count != 0 || deadline.is_some_and(|when| monotonic() >= when) {
            break (count, ready);
        }
        threads.deadlines.wait(&waiter, &waker, deadline);
    };

    for (address, set) in addresses.into_iter().zip(&ready) {
        if address == 0 || words == 0 {
            continue;
        }
        let mut writer = space
            .writer(address, words * size_of::<u64>())
            .map_err(|_| FAULT)?;
        for word in &set[..words] {
            writer.write_val(word).map_err(|_| FAULT)?;
        }
    }
    if let Some(deadline) = deadline {
        let remaining = deadline.saturating_sub(monotonic());
        let secs = remaining.as_secs() as i64;
        let micros = i64::from(remaining.subsec_micros());
        let mut writer = space.writer(timeout, 16).map_err(|_| FAULT)?;
        writer.write_val(&secs).map_err(|_| FAULT)?;
        writer.write_val(&micros).map_err(|_| FAULT)?;
    }
    Ok(count)
}

fn has_fd(set: &FdSet, fd: usize) -> bool {
    set[fd / WORD_BITS] & (1 << (fd % WORD_BITS)) != 0
}
