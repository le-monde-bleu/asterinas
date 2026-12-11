// SPDX-License-Identifier: MPL-2.0

//! Host UDP adapter and protocol-only simulated controller and policy.

#![deny(unsafe_code)]

mod controller;

use std::{
    env, io,
    net::{SocketAddr, UdpSocket},
    process::ExitCode,
    thread,
    time::Duration,
};

use aster_action_arbiter::{
    Arbiter, Candidate, MAX_ACTIONS, Mode,
    wire::{self, Message},
};

const EXECUTION_ADDR: &str = "127.0.0.1:18090";
const PROPOSAL_ADDR: &str = "127.0.0.1:18091";
const OBSERVATION_ADDR: &str = "127.0.0.1:18092";
const RECEIVE_BUDGET: usize = 8;
const POLL_INTERVAL: Duration = Duration::from_millis(1);
const REQUEST_INTERVAL_TICKS: u64 = 5;
const USAGE: &str = "+usage: aster-action-arbiter-host <command>
  arbiter    [execution-bind] [proposal-bind]
  controller [arbiter-address] [policy-address]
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
        "controller" if args.len() <= 3 => {
            controller::run(
                arg(1, EXECUTION_ADDR).parse()?,
                arg(2, OBSERVATION_ADDR).parse()?,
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
    let mut execution_peer = None;
    eprintln!("arbiter listening on {execution_addr} and {proposal_addr}");
    loop {
        receive(&execution, |message, peer| {
            if let Message::Cycle(cycle) = message
                && execution_peer.is_none_or(|expected| expected == peer)
                && arbiter.observe(cycle)
            {
                execution_peer = Some(peer);
            }
        })?;
        receive(&proposals, |message, _| {
            if let Message::Candidate(candidate) = message {
                let _ = arbiter.propose(candidate);
            }
        })?;
        if let (Some(peer), Some(command)) = (execution_peer, arbiter.take_command()) {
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
    eprintln!("scripted policy session {session} listening on {observation_addr}");
    loop {
        receive(&observations, |message, _| {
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
            let positions = core::array::from_fn::<_, MAX_ACTIONS, _>(|offset| {
                scripted_position_mm(first_tick.saturating_add(offset as u64))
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
