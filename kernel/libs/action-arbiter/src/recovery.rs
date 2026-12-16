// SPDX-License-Identifier: MPL-2.0

//! In-memory handoff within one uninterrupted execution authority.

use crate::{Arbiter, Candidate, Cycle, HISTORY_LEN, Mode, Rejection};

/// Retain the latest record outside the replaceable arbiter. A bit represents
/// an actual observation at an age relative to the saved cycle.
#[derive(Debug)]
pub struct RecoveryRecord {
    cycle: Cycle,
    observed: u16,
    accepted: Option<u64>,
    candidate: Option<Candidate>,
    emitted: bool,
}

const _: () = assert!(HISTORY_LEN <= u16::BITS as usize);

impl Arbiter {
    /// Capture between events. Do not roll back to a superseded record.
    pub fn checkpoint(&self) -> Option<RecoveryRecord> {
        let cycle = self.cycle?;
        if cycle.mode != Mode::Nominal {
            return None;
        }
        let mut observed = 0;
        for &tick in self.observations.iter().flatten() {
            if let Some(age) = cycle.tick.checked_sub(tick)
                && age < HISTORY_LEN as u64
            {
                observed |= 1 << age;
            }
        }
        let candidate = self
            .candidate
            .filter(|p| cycle.tick.checked_add(1).and_then(|t| p.at(t)).is_some());
        Some(RecoveryRecord {
            cycle,
            observed,
            accepted: self.accepted,
            candidate,
            emitted: self.emitted,
        })
    }

    /// Supply a fresh cycle from the surviving endpoint. Expired candidates
    /// are discarded without lowering the accepted sequence watermark.
    pub fn restore(record: RecoveryRecord, current: Cycle) -> Result<Self, Rejection> {
        if current.mode != Mode::Nominal {
            return Err(Rejection::Inactive);
        }
        if current.authority != record.cycle.authority {
            return Err(Rejection::WrongAuthority);
        }
        if current.tick < record.cycle.tick || current.tick == u64::MAX {
            return Err(Rejection::WrongTick);
        }
        let mut arbiter = Self::default();
        for age in (0..HISTORY_LEN).rev() {
            if record.observed & (1 << age) != 0 {
                let tick = record.cycle.tick - age as u64;
                if current.tick - tick < HISTORY_LEN as u64 {
                    arbiter.observe(Cycle { tick, ..current });
                }
            }
        }
        if current.tick > record.cycle.tick {
            arbiter.observe(current);
        }
        if let Some(candidate) = record.candidate
            && candidate.at(current.tick + 1).is_some()
        {
            arbiter.propose(candidate)?;
        }
        arbiter.accepted = record.accepted;
        arbiter.emitted = current.tick == record.cycle.tick && record.emitted;
        Ok(arbiter)
    }
}
