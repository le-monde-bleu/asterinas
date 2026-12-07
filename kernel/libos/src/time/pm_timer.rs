// SPDX-License-Identifier: MPL-2.0

//! TSC calibration for the QEMU q35 ACPI power-management timer.

use ostd::{
    arch::{device::io_port::ReadOnlyAccess, read_tsc},
    io::IoPort,
};

/// The PM timer is at ACPI I/O base 0x600 plus the timer offset 0x08 on q35.
const PORT: u16 = 0x608;
const MASK: u32 = (1 << 24) - 1;
const FREQUENCY: u64 = 3_579_545;
const SAMPLE_TICKS: u32 = (FREQUENCY / 5) as u32;

pub(super) fn calibrate(tsc_frequency: u64) -> Option<u64> {
    let timer = IoPort::<u32, ReadOnlyAccess>::acquire(PORT).ok()?;
    let limit = tsc_frequency / 2;
    let first = sample(&timer, limit)?;
    let second = sample(&timer, limit)?;
    let lower = first.min(second);
    let difference = first.abs_diff(second);
    // A long deschedule can alias the 24-bit counter. Require two consistent samples.
    (difference <= lower / 20).then_some(lower + difference / 2)
}

fn sample(timer: &IoPort<u32, ReadOnlyAccess>, max_cycles: u64) -> Option<u64> {
    let start = timer.read();
    let start_tsc = read_tsc();
    loop {
        let ticks = timer.read().wrapping_sub(start) & MASK;
        let cycles = read_tsc().wrapping_sub(start_tsc);
        // Stop if the selected device is missing, stalled, or the sample is too long.
        if cycles >= max_cycles || u64::from(ticks) > FREQUENCY {
            return None;
        }
        if ticks >= SAMPLE_TICKS {
            let frequency = u128::from(cycles) * u128::from(FREQUENCY) / u128::from(ticks);
            return u64::try_from(frequency)
                .ok()
                .filter(|&frequency| frequency != 0);
        }
        core::hint::spin_loop();
    }
}
