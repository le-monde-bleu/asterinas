// SPDX-License-Identifier: MPL-2.0

//! Host UDP adapter and protocol-only simulated controller and policy.

#![deny(unsafe_code)]

mod controller;
mod plant;

use std::{
    env, io,
    net::{SocketAddr, UdpSocket},
    process::ExitCode,
    thread,
    time::Duration,
};

use aster_action_arbiter::{
    Arbiter, Candidate, MAX_ACTIONS, Mode, Progress, Validation,
    wire::{self, Message},
};

const EXECUTION_ADDR: &str = "127.0.0.1:18090";
const PROPOSAL_ADDR: &str = "127.0.0.1:18091";
const OBSERVATION_ADDR: &str = "127.0.0.1:18092";
const RECEIVE_BUDGET: usize = 8;
const POLL_INTERVAL: Duration = Duration::from_millis(1);
const REQUEST_INTERVAL_TICKS: u64 = 5;
const USAGE: &str = "usage: aster-action-arbiter-host <command>
  arbiter    [execution-bind] [proposal-bind]
  controller [l0+|l1] [arbiter-address] [policy-address]
  policy     <session-id> [observation-bind] [arbiter-address]
all endpoints default to IPv4 loopback";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let arg = |index, default| args.get(index).map_or(default, String::as_str);
    match arg(0, "help") {
        "arbiter" if args.len() <= 3 => {
            relay(
                arg(1, EXECUTION_ADDR).parse()?,
                arg(2, PROPOSAL_ADDR).parse()?,
            )?;
        }
        "controller" => {
            let (validation, offset) = match arg(1, "") {
                "l0+" => (Validation::CancelAndFlush, 2),
                "l1" => (Validation::AuthorityFence, 2),
                _ => (Validation::AuthorityFence, 1),
            };
            if args.len() > offset + 2 {
                return Err(USAGE.into());
            }
            controller::run(
                validation,
                arg(offset, EXECUTION_ADDR).parse()?,
                arg(offset + 1, OBSERVATION_ADDR).parse()?,
            )?;
        }
        "policy" if (2..=4).contains(&args.len()) => policy(
            args[1].parse()?,
            arg(2, OBSERVATION_ADDR).parse()?,
            arg(3, PROPOSAL_ADDR).parse()?,
        )?,
        "help" | "--help" | "-h" => println!("{USAGE}"),
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn relay(execution_addr: SocketAddr, proposal_addr: SocketAddr) -> io::Result<()> {
    let execution = bind(execution_addr)?;
    let proposals = bind(proposal_addr)?;
    let mut arbiter = Arbiter::default();
    let mut receipts = aster_action_arbiter::ReceiptTracker::default();
    let mut execution_peer = None;
    eprintln!("arbiter listening on {execution_addr} and {proposal_addr}");
    loop {
        receive(&execution, |message, peer| {
            if execution_peer.is_some_and(|expected| expected != peer) {
                return;
            }
            match message {
                Message::Cycle(cycle) if arbiter.observe(cycle) => {
                    execution_peer = Some(peer);
                    if let Some(command) = receipts.query(cycle) {
                        send(&execution, peer, Message::Query(command));
                    }
                }
                Message::Applied(receipt) if execution_peer == Some(peer) => {
                    receipts.confirm(receipt);
                }
                Message::Cancel(cycle) => {
                    if let Some(authority) = arbiter.cancel(cycle) {
                        execution_peer = Some(peer);
                        send(&execution, peer, Message::CancelAck(authority));
                    }
                }
                _ => {}
            }
        })?;
        receive(&proposals, |message, _| {
            if let Message::Candidate(candidate) = message {
                let _ = arbiter.propose(candidate);
            }
        })?;
        if let (Some(peer), Some(command)) = (execution_peer, arbiter.take_command()) {
            receipts.track(command);
            send(&execution, peer, Message::Command(command));
        }
        thread::sleep(POLL_INTERVAL);
    }
}

fn policy(session: u64, observation_addr: SocketAddr, arbiter_addr: SocketAddr) -> io::Result<()> {
    let observations = bind(observation_addr)?;
    let proposals = bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let mut sequence = 0_u64;
    let mut last_observation = None;
    let mut task_start = 0;
    let pick_place = env::var("ASTER_ARBITER_TASK").as_deref() == Ok("pick-place");
    eprintln!("scripted policy session {session} listening on {observation_addr}");
    loop {
        receive(&observations, |message, execution_peer| {
            let Message::Cycle(cycle) = message else {
                return;
            };
            if cycle.mode != Mode::Nominal || cycle.authority.policy_session != session {
                return;
            }
            if last_observation.is_some_and(|(epoch, tick): (u64, u64)| {
                cycle.authority.epoch < epoch
                    || (cycle.authority.epoch == epoch
                        && cycle.tick < tick.saturating_add(REQUEST_INTERVAL_TICKS))
            }) {
                return;
            }
            let Some(first_tick) = cycle.tick.checked_add(1) else {
                return;
            };
            let Some(next_sequence) = sequence.checked_add(1) else {
                return;
            };
            if last_observation.is_none_or(|(epoch, _)| epoch != cycle.authority.epoch) {
                task_start = cycle.tick;
            }
            let positions = core::array::from_fn::<_, MAX_ACTIONS, _>(|offset| {
                let tick = first_tick.saturating_add(offset as u64);
                if pick_place {
                    // Ten seconds for a round trip, at the existing 50 Hz rate.
                    (2 * ((tick - task_start) % 500)) as i16
                } else {
                    scripted_position_mm(tick)
                }
            });
            let Some(candidate) = Candidate::new(
                cycle.authority,
                cycle.tick,
                next_sequence,
                first_tick,
                &positions,
            ) else {
                return;
            };
            sequence = next_sequence;
            last_observation = Some((cycle.authority.epoch, cycle.tick));
            send(
                &observations,
                execution_peer,
                Message::Progress(Progress {
                    authority: cycle.authority,
                    observation_tick: cycle.tick,
                    sequence,
                }),
            );
            send(&proposals, arbiter_addr, Message::Candidate(candidate));
        })?;
        thread::sleep(POLL_INTERVAL);
    }
}

fn scripted_position_mm(tick: u64) -> i16 {
    let phase = (tick % 80) as i16;
    let ramp = phase.min(80 - phase);
    -200 + 10 * ramp
}

fn bind(addr: SocketAddr) -> io::Result<UdpSocket> {
    let socket = UdpSocket::bind(addr)?;
    socket.set_nonblocking(true)?;
    Ok(socket)
}

fn send(socket: &UdpSocket, peer: SocketAddr, message: Message) {
    let packet = wire::encode(message);
    // UDP loss is reflected in the execution-side tick trace.
    let _ = socket.send_to(packet.as_bytes(), peer);
}

fn receive(
    socket: &UdpSocket,
    mut on_message_fn: impl FnMut(Message, SocketAddr),
) -> io::Result<()> {
    let mut bytes = [0; wire::MAX_PACKET_BYTES + 1];
    for _ in 0..RECEIVE_BUDGET {
        match socket.recv_from(&mut bytes) {
            Ok((len, peer)) => {
                if let Some(message) = wire::decode(&bytes[..len]) {
                    on_message_fn(message, peer);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
            // Windows reports an oversized UDP packet as WSAEMSGSIZE after discarding it.
            Err(error) if error.raw_os_error() == Some(10040) && cfg!(windows) => continue,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}
