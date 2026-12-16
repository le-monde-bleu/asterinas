// SPDX-License-Identifier: MPL-2.0

//! Bounded action arbitration and execution-side fencing for a simulated controller.

#![no_std]
#![deny(unsafe_code)]

mod execution;
mod receipt;
mod recovery;
pub mod wire;

pub use execution::{Execution, Output, Progress, ProgressWatchdog, TransitionError, Validation};
pub use receipt::{ExecutionReceipt, ReceiptTracker};
pub use recovery::RecoveryRecord;

pub const MAX_ACTIONS: usize = 8;
pub const OBSERVATION_TICKS: u64 = 9;
pub const WATCHDOG_TICKS: u64 = 3;
pub const POSITION_LIMIT_MM: i16 = 1000;
const HISTORY_LEN: usize = OBSERVATION_TICKS as usize;

/// Identifies who may act and which observations remain valid.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Authority {
    pub epoch: u64,
    pub policy_session: u64,
}

/// An execution-side clock sample. Its tick is also the observation identifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cycle {
    pub authority: Authority,
    pub tick: u64,
    pub mode: Mode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Backup,
    Nominal,
}

/// A bounded proposal containing successive simulated position setpoints.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate {
    authority: Authority,
    observation_tick: u64,
    sequence: u64,
    first_tick: u64,
    positions_mm: [i16; MAX_ACTIONS],
    len: usize,
}

impl Candidate {
    pub fn new(
        authority: Authority,
        observation_tick: u64,
        sequence: u64,
        first_tick: u64,
        positions_mm: &[i16],
    ) -> Option<Self> {
        if positions_mm.is_empty()
            || positions_mm.len() > MAX_ACTIONS
            || !positions_mm.iter().copied().all(position_in_range)
        {
            return None;
        }
        let last_tick = first_tick.checked_add(positions_mm.len() as u64 - 1)?;
        if !observation_allows(observation_tick, first_tick)
            || !observation_allows(observation_tick, last_tick)
        {
            return None;
        }
        let len = positions_mm.len();
        let mut positions = [0; MAX_ACTIONS];
        positions[..len].copy_from_slice(positions_mm);
        Some(Self {
            authority,
            observation_tick,
            sequence,
            first_tick,
            positions_mm: positions,
            len,
        })
    }

    fn positions_mm(&self) -> &[i16] {
        &self.positions_mm[..self.len]
    }

    fn at(&self, tick: u64) -> Option<i16> {
        let index = usize::try_from(tick.checked_sub(self.first_tick)?).ok()?;
        self.positions_mm().get(index).copied()
    }
}

/// One position setpoint for one execution tick.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Command {
    authority: Authority,
    observation_tick: u64,
    sequence: u64,
    tick: u64,
    position_mm: i16,
    index: u8,
}

impl Command {
    /// Zero-based offset in the originating proposal, including after recovery.
    pub fn index(&self) -> u8 {
        self.index
    }

    pub fn authority(&self) -> Authority {
        self.authority
    }

    pub fn observation_tick(&self) -> u64 {
        self.observation_tick
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn tick(&self) -> u64 {
        self.tick
    }

    pub fn position_mm(&self) -> i16 {
        self.position_mm
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rejection {
    Inactive,
    WrongAuthority,
    UnknownObservation,
    StaleSequence,
    WrongTick,
    AlreadyQueued,
}

/// Keeps only the newest accepted proposal and emits at most one command per tick.
#[derive(Default)]
pub struct Arbiter {
    cycle: Option<Cycle>,
    observations: [Option<u64>; HISTORY_LEN],
    accepted: Option<u64>,
    candidate: Option<Candidate>,
    emitted: bool,
}

impl Arbiter {
    /// Confirms a cancellation only once the candidate queue for that epoch is gone.
    pub fn cancel(&mut self, cycle: Cycle) -> Option<Authority> {
        if cycle.mode != Mode::Backup {
            return None;
        }
        if self.cycle.is_some_and(|current| {
            current.authority == cycle.authority && current.mode == Mode::Backup
        }) || self.observe(cycle)
        {
            return Some(cycle.authority);
        }
        None
    }

    /// Records the execution side's clock and discards state at authority changes.
    pub fn observe(&mut self, cycle: Cycle) -> bool {
        if let Some(previous) = self.cycle {
            if cycle.authority.epoch < previous.authority.epoch
                || (cycle.authority.epoch == previous.authority.epoch
                    && (cycle.tick <= previous.tick
                        || cycle.authority != previous.authority
                        || cycle.mode != previous.mode))
            {
                return false;
            }
        }
        if self
            .cycle
            .is_none_or(|previous| previous.authority != cycle.authority)
        {
            self.observations.fill(None);
            self.accepted = None;
            self.candidate = None;
        }
        self.cycle = Some(cycle);
        self.emitted = false;
        if cycle.mode == Mode::Nominal {
            self.observations[observation_slot(cycle.tick)] = Some(cycle.tick);
        }
        true
    }

    pub fn propose(&mut self, candidate: Candidate) -> Result<(), Rejection> {
        let cycle = self.cycle.ok_or(Rejection::Inactive)?;
        if cycle.mode != Mode::Nominal {
            return Err(Rejection::Inactive);
        }
        if candidate.authority != cycle.authority {
            return Err(Rejection::WrongAuthority);
        }
        let next_tick = cycle.tick.checked_add(1).ok_or(Rejection::WrongTick)?;
        if self.observations[observation_slot(candidate.observation_tick)]
            != Some(candidate.observation_tick)
            || !observation_allows(candidate.observation_tick, next_tick)
        {
            return Err(Rejection::UnknownObservation);
        }
        if self
            .accepted
            .is_some_and(|sequence| candidate.sequence <= sequence)
        {
            return Err(Rejection::StaleSequence);
        }
        if candidate.at(next_tick).is_none() {
            return Err(Rejection::WrongTick);
        }
        self.accepted = Some(candidate.sequence);
        self.candidate = Some(candidate);
        Ok(())
    }

    pub fn take_command(&mut self) -> Option<Command> {
        let cycle = self.cycle?;
        let candidate = self.candidate?;
        if self.emitted {
            return None;
        }
        let tick = cycle.tick.checked_add(1)?;
        let position_mm = candidate.at(tick)?;
        self.emitted = true;
        Some(Command {
            authority: cycle.authority,
            observation_tick: candidate.observation_tick,
            sequence: candidate.sequence,
            tick,
            position_mm,
            index: (tick - candidate.first_tick) as u8,
        })
    }
}

fn observation_slot(tick: u64) -> usize {
    (tick % OBSERVATION_TICKS) as usize
}

fn observation_allows(observation_tick: u64, tick: u64) -> bool {
    tick.checked_sub(observation_tick)
        .is_some_and(|age| (1..=OBSERVATION_TICKS).contains(&age))
}

fn position_in_range(position_mm: i16) -> bool {
    (-POSITION_LIMIT_MM..=POSITION_LIMIT_MM).contains(&position_mm)
}

#[cfg(test)]
mod tests;
