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

/// Tracks the single command slot owned by the next execution tick.
pub struct Execution {
    cycle: Cycle,
    authorized_since: u64,
    last_activity: u64,
    pending: Option<Command>,
}

impl Execution {
    pub fn new(authority: Authority) -> Self {
        Self {
            cycle: Cycle {
                authority,
                tick: 0,
                mode: Mode::Backup,
            },
            authorized_since: 0,
            last_activity: 0,
            pending: None,
        }
    }

    pub fn cycle(&self) -> Cycle {
        self.cycle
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
        if command.authority != self.cycle.authority {
            return Err(Rejection::WrongAuthority);
        }
        if Some(command.tick) != self.cycle.tick.checked_add(1) {
            return Err(Rejection::WrongTick);
        }
        if command.observation_tick < self.authorized_since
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
            Ok(Output::Apply(command))
        } else {
            Ok(Output::Hold)
        }
    }

    fn transition(&mut self, mode: Mode, policy_session: u64) -> Result<(), TransitionError> {
        self.pending = None;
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
