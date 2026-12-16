// SPDX-License-Identifier: MPL-2.0

//! Execution-side checks that remain in effect when the arbiter is unavailable.

use crate::{Authority, Command, Cycle, Mode, Rejection, WATCHDOG_TICKS, observation_allows};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Output {
    Apply(Command),
    Hold,
    Watchdog,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TransitionError {
    EpochExhausted,
    NonMonotonicTick,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Validation {
    CancelAndFlush,
    AuthorityFence,
}

/// Reports a completed inference observation on a path independent of action delivery.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Progress {
    pub authority: Authority,
    pub observation_tick: u64,
    pub sequence: u64,
}

/// Times inference progress independently of commands applied from the action queue.
pub struct ProgressWatchdog {
    authority: Authority,
    last_progress_tick: u64,
    last_report: Option<Progress>,
}

impl ProgressWatchdog {
    pub const TIMEOUT_TICKS: u64 = 10;

    pub fn new(cycle: Cycle) -> Self {
        Self {
            authority: cycle.authority,
            last_progress_tick: cycle.tick,
            last_report: None,
        }
    }

    pub fn report(&mut self, cycle: Cycle, progress: Progress) -> bool {
        if cycle.mode != Mode::Nominal
            || progress.authority != self.authority
            || cycle.authority != self.authority
            || self.expired(cycle.tick)
            || progress.observation_tick
                < self
                    .last_report
                    .map_or(self.last_progress_tick, |last| last.observation_tick)
            || self.last_report.is_some_and(|last| {
                progress.observation_tick == last.observation_tick
                    || progress.sequence <= last.sequence
            })
            || cycle
                .tick
                .checked_sub(progress.observation_tick)
                .is_none_or(|age| age >= Self::TIMEOUT_TICKS)
        {
            return false;
        }
        self.last_progress_tick = cycle.tick;
        self.last_report = Some(progress);
        true
    }

    pub fn expired(&self, tick: u64) -> bool {
        tick.saturating_sub(self.last_progress_tick) >= Self::TIMEOUT_TICKS
    }
}

/// Tracks the single command slot owned by the next execution tick.
pub struct Execution {
    validation: Validation,
    cycle: Cycle,
    authorized_since: u64,
    last_activity: u64,
    pending: Option<Command>,
    selected: Option<Command>,
    receipts: [Option<crate::ExecutionReceipt>; crate::HISTORY_LEN],
}

impl Execution {
    pub fn new(authority: Authority, validation: Validation) -> Self {
        Self {
            validation,
            cycle: Cycle {
                authority,
                tick: 0,
                mode: Mode::Backup,
            },
            authorized_since: 0,
            last_activity: 0,
            pending: None,
            selected: None,
            receipts: [None; crate::HISTORY_LEN],
        }
    }

    pub fn cycle(&self) -> Cycle {
        self.cycle
    }

    pub fn pending(&self) -> Option<Command> {
        self.pending
    }

    /// Call only after the backend successfully applied this tick's selected command.
    /// A second call cannot commit the same slot. A missing receipt proves nothing.
    pub fn commit(&mut self, command: Command) -> Option<crate::ExecutionReceipt> {
        if self.selected != Some(command) {
            return None;
        }
        self.selected = None;
        let receipt = crate::ExecutionReceipt(command);
        self.receipts[crate::observation_slot(command.tick)] = Some(receipt);
        Some(receipt)
    }

    /// Answer a lost acknowledgement without resubmitting the action.
    pub fn receipt_for(&self, command: Command) -> Option<crate::ExecutionReceipt> {
        if self.cycle.tick.checked_sub(command.tick)? >= crate::OBSERVATION_TICKS {
            return None;
        }
        self.receipts[crate::observation_slot(command.tick)]
            .filter(|receipt| receipt.command() == command)
    }

    pub fn arm(&mut self, policy_session: u64) -> Result<(), TransitionError> {
        self.transition(Mode::Nominal, policy_session)
    }

    pub fn revoke(&mut self) -> Result<(), TransitionError> {
        self.transition(Mode::Backup, self.cycle.authority.policy_session)
    }

    /// Checks authority and timing before retaining a command for the next tick.
    pub fn submit(&mut self, command: Command) -> Result<(), Rejection> {
        if self.cycle.mode != Mode::Nominal {
            return Err(Rejection::Inactive);
        }
        let checks_fence = self.validation == Validation::AuthorityFence;
        if command.authority.policy_session != self.cycle.authority.policy_session
            || (checks_fence && command.authority.epoch != self.cycle.authority.epoch)
        {
            return Err(Rejection::WrongAuthority);
        }
        if Some(command.tick) != self.cycle.tick.checked_add(1) {
            return Err(Rejection::WrongTick);
        }
        if (checks_fence && command.observation_tick < self.authorized_since)
            || !observation_allows(command.observation_tick, command.tick)
        {
            return Err(Rejection::UnknownObservation);
        }
        if self.pending.is_some() {
            return Err(Rejection::AlreadyQueued);
        }
        self.pending = Some(command);
        Ok(())
    }

    /// Advances to the actual execution tick, dropping commands for missed ticks.
    pub fn advance(&mut self, tick: u64) -> Result<Output, TransitionError> {
        if tick <= self.cycle.tick {
            return Err(TransitionError::NonMonotonicTick);
        }
        self.cycle.tick = tick;
        self.selected = None;
        if self.cycle.mode == Mode::Backup {
            return Ok(Output::Hold);
        }
        let pending = self.pending.take().filter(|command| command.tick == tick);
        let idle_ticks = tick - self.last_activity;
        // A command on this tick can fill the slot, but cannot cover earlier gaps.
        let missed_ticks = idle_ticks - u64::from(pending.is_some());
        if missed_ticks >= WATCHDOG_TICKS {
            self.revoke()?;
            return Ok(Output::Watchdog);
        }
        if let Some(command) = pending {
            self.last_activity = tick;
            self.selected = Some(command);
            Ok(Output::Apply(command))
        } else {
            Ok(Output::Hold)
        }
    }

    fn transition(&mut self, mode: Mode, policy_session: u64) -> Result<(), TransitionError> {
        self.pending = None;
        self.selected = None;
        self.cycle.mode = Mode::Backup;
        let epoch = self
            .cycle
            .authority
            .epoch
            .checked_add(1)
            .ok_or(TransitionError::EpochExhausted)?;
        self.cycle.authority = Authority {
            epoch,
            policy_session,
        };
        self.cycle.mode = mode;
        self.authorized_since = self.cycle.tick;
        self.last_activity = self.cycle.tick;
        Ok(())
    }
}
