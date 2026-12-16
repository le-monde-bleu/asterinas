// SPDX-License-Identifier: MPL-2.0

//! Bounded, exact-match acknowledgements for the simulated execution endpoint.

use crate::{Command, Cycle, HISTORY_LEN, OBSERVATION_TICKS, observation_slot};

/// Evidence of one applied setpoint, not of task completion.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExecutionReceipt(pub(crate) Command);

impl ExecutionReceipt {
    pub fn command(self) -> Command {
        self.0
    }
}

/// Kept by the transport so replacing an arbiter need not lose in-flight identities.
/// Unanswered entries age out as unknown. No acknowledgement authorizes another write.
#[derive(Default)]
pub struct ReceiptTracker {
    pending: [Option<Command>; HISTORY_LEN],
}

impl ReceiptTracker {
    pub fn track(&mut self, command: Command) {
        self.pending[observation_slot(command.tick)] = Some(command);
    }

    /// Returns true once for an exact outstanding command.
    pub fn confirm(&mut self, receipt: ExecutionReceipt) -> bool {
        let command = receipt.command();
        let slot = &mut self.pending[observation_slot(command.tick)];
        if *slot != Some(command) {
            return false;
        }
        *slot = None;
        true
    }

    /// Ask about one missing receipt one cycle after its scheduled tick.
    /// Never resend a command, even if the query itself is lost.
    pub fn query(&mut self, cycle: Cycle) -> Option<Command> {
        for entry in &mut self.pending {
            if entry.is_some_and(|c| {
                c.authority != cycle.authority
                    || cycle.tick.saturating_sub(c.tick) >= OBSERVATION_TICKS
            }) {
                *entry = None;
            }
        }
        let tick = cycle.tick.checked_sub(1)?;
        self.pending[observation_slot(tick)].filter(|c| c.tick == tick)
    }
}
