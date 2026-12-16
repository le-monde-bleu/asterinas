// SPDX-License-Identifier: MPL-2.0

//! Versioned datagrams shared by the host and LibOS adapters.

use crate::{Authority, Candidate, Command, Cycle, MAX_ACTIONS, Mode, Progress, position_in_range};

const VERSION: u8 = 2;
const CYCLE: u8 = 1;
const CANDIDATE: u8 = 2;
const COMMAND: u8 = 3;
const PROGRESS: u8 = 4;
const CANCEL: u8 = 5;
const CANCEL_ACK: u8 = 6;
const RECEIPT: u8 = 7;
const QUERY: u8 = 8;
pub const MAX_PACKET_BYTES: usize =
    2 + 2 * size_of::<u64>() + 3 * size_of::<u64>() + 1 + MAX_ACTIONS * size_of::<i16>();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Message {
    Cycle(Cycle),
    Candidate(Candidate),
    Command(Command),
    Applied(crate::ExecutionReceipt),
    Query(Command),
    Progress(Progress),
    Cancel(Cycle),
    CancelAck(Authority),
}

pub struct Packet {
    bytes: [u8; MAX_PACKET_BYTES],
    len: usize,
}

impl Packet {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.len]
    }

    fn push(&mut self, bytes: &[u8]) {
        let end = self.len + bytes.len();
        self.bytes[self.len..end].copy_from_slice(bytes);
        self.len = end;
    }

    fn push_authority(&mut self, authority: Authority) {
        self.push(&authority.epoch.to_le_bytes());
        self.push(&authority.policy_session.to_le_bytes());
    }
}

pub fn encode(message: Message) -> Packet {
    let mut packet = Packet {
        bytes: [0; MAX_PACKET_BYTES],
        len: 0,
    };
    match message {
        Message::Cycle(cycle) => {
            packet.push(&[VERSION, CYCLE]);
            packet.push_authority(cycle.authority);
            packet.push(&cycle.tick.to_le_bytes());
            packet.push(&[u8::from(cycle.mode == Mode::Nominal)]);
        }
        Message::Candidate(candidate) => {
            packet.push(&[VERSION, CANDIDATE]);
            packet.push_authority(candidate.authority);
            packet.push(&candidate.observation_tick.to_le_bytes());
            packet.push(&candidate.sequence.to_le_bytes());
            packet.push(&candidate.first_tick.to_le_bytes());
            packet.push(&[candidate.positions_mm().len() as u8]);
            for position_mm in candidate.positions_mm() {
                packet.push(&position_mm.to_le_bytes());
            }
        }
        Message::Command(command)
        | Message::Query(command)
        | Message::Applied(crate::ExecutionReceipt(command)) => {
            let kind = match message {
                Message::Applied(_) => RECEIPT,
                Message::Query(_) => QUERY,
                _ => COMMAND,
            };
            packet.push(&[VERSION, kind]);
            packet.push_authority(command.authority);
            packet.push(&command.observation_tick.to_le_bytes());
            packet.push(&command.sequence.to_le_bytes());
            packet.push(&command.tick.to_le_bytes());
            packet.push(&command.position_mm.to_le_bytes());
            packet.push(&[command.index]);
        }
        Message::Progress(progress) => {
            packet.push(&[VERSION, PROGRESS]);
            packet.push_authority(progress.authority);
            packet.push(&progress.observation_tick.to_le_bytes());
            packet.push(&progress.sequence.to_le_bytes());
        }
        Message::Cancel(cycle) => {
            packet.push(&[VERSION, CANCEL]);
            packet.push_authority(cycle.authority);
            packet.push(&cycle.tick.to_le_bytes());
        }
        Message::CancelAck(authority) => {
            packet.push(&[VERSION, CANCEL_ACK]);
            packet.push_authority(authority);
        }
    }
    packet
}

pub fn decode(mut bytes: &[u8]) -> Option<Message> {
    let [version, kind] = take(&mut bytes)?;
    if version != VERSION {
        return None;
    }
    let authority = Authority {
        epoch: u64::from_le_bytes(take(&mut bytes)?),
        policy_session: u64::from_le_bytes(take(&mut bytes)?),
    };
    let message = match kind {
        CYCLE => {
            let tick = u64::from_le_bytes(take(&mut bytes)?);
            let mode = match take(&mut bytes)? {
                [0] => Mode::Backup,
                [1] => Mode::Nominal,
                _ => return None,
            };
            Message::Cycle(Cycle {
                authority,
                tick,
                mode,
            })
        }
        CANDIDATE => {
            let observation_tick = u64::from_le_bytes(take(&mut bytes)?);
            let sequence = u64::from_le_bytes(take(&mut bytes)?);
            let first_tick = u64::from_le_bytes(take(&mut bytes)?);
            let [len] = take(&mut bytes)?;
            let mut positions = [0; MAX_ACTIONS];
            let active_positions = positions.get_mut(..usize::from(len))?;
            for position in active_positions.iter_mut() {
                *position = i16::from_le_bytes(take(&mut bytes)?);
            }
            Message::Candidate(Candidate::new(
                authority,
                observation_tick,
                sequence,
                first_tick,
                active_positions,
            )?)
        }
        COMMAND | RECEIPT | QUERY => {
            let observation_tick = u64::from_le_bytes(take(&mut bytes)?);
            let sequence = u64::from_le_bytes(take(&mut bytes)?);
            let tick = u64::from_le_bytes(take(&mut bytes)?);
            let position_mm = i16::from_le_bytes(take(&mut bytes)?);
            let [index] = take(&mut bytes)?;
            let first_tick = tick.checked_sub(u64::from(index))?;
            if !position_in_range(position_mm)
                || usize::from(index) >= MAX_ACTIONS
                || !crate::observation_allows(observation_tick, first_tick)
                || !crate::observation_allows(observation_tick, tick)
            {
                return None;
            }
            let command = Command {
                authority,
                observation_tick,
                sequence,
                tick,
                position_mm,
                index,
            };
            match kind {
                RECEIPT => Message::Applied(crate::ExecutionReceipt(command)),
                QUERY => Message::Query(command),
                _ => Message::Command(command),
            }
        }
        PROGRESS => Message::Progress(Progress {
            authority,
            observation_tick: u64::from_le_bytes(take(&mut bytes)?),
            sequence: u64::from_le_bytes(take(&mut bytes)?),
        }),
        CANCEL => Message::Cancel(Cycle {
            authority,
            tick: u64::from_le_bytes(take(&mut bytes)?),
            mode: Mode::Backup,
        }),
        CANCEL_ACK => Message::CancelAck(authority),
        _ => return None,
    };
    bytes.is_empty().then_some(message)
}

fn take<const N: usize>(bytes: &mut &[u8]) -> Option<[u8; N]> {
    let (head, tail) = bytes.split_first_chunk::<N>()?;
    *bytes = tail;
    Some(*head)
}
