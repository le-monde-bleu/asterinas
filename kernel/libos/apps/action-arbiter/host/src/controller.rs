// SPDX-License-Identifier: MPL-2.0

//! Single-axis simulated execution endpoint with local fencing and a trace.

use std::{
    io::{self, BufRead, Write},
    net::SocketAddr,
    sync::mpsc::{self, SyncSender},
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use aster_action_arbiter::{Authority, Cycle, Execution, Mode, Output, wire::Message};

use crate::{POLL_INTERVAL, bind, receive, send};

const PERIOD_MS: u128 = 20;
const LOG_CAPACITY: usize = 256;

pub(super) fn run(arbiter_addr: SocketAddr, policy_addr: SocketAddr) -> io::Result<()> {
    let socket = bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let input = read_input();
    let (records, log) = mpsc::sync_channel::<Record>(LOG_CAPACITY);
    let logger = thread::spawn(move || write_log(log));
    let result = run_controller(&socket, arbiter_addr, policy_addr, &input, &records);
    drop(records);
    let written = logger
        .join()
        .map_err(|_| io::Error::other("trace writer panicked"))?;
    result.and(written)
}

fn run_controller(
    socket: &std::net::UdpSocket,
    arbiter_addr: SocketAddr,
    policy_addr: SocketAddr,
    input: &mpsc::Receiver<Input>,
    records: &SyncSender<Record>,
) -> io::Result<()> {
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| u64::try_from(time.as_nanos()).ok())
        .ok_or_else(|| io::Error::other("cannot assign an execution epoch"))?;
    let mut execution = Execution::new(Authority {
        epoch,
        policy_session: 0,
    });
    let origin = Instant::now();
    let mut position_mm = 0;
    let mut dropped_records = 0_u64;
    eprintln!("controller at {}, starts in backup", socket.local_addr()?);
    eprintln!("commands: arm <session-id>, invalidate, revoke, quit");

    loop {
        let elapsed = origin.elapsed();
        let tick = u64::try_from(elapsed.as_millis() / PERIOD_MS)
            .map_err(|_| io::Error::other("execution tick overflowed"))?;
        let mut event = None;
        let mut applied = None;
        // Apply input before consuming the slot, including on a tick boundary.
        if let Ok(input) = input.try_recv() {
            let transition = match input {
                Input::Quit => break,
                Input::Arm(session) => {
                    event = Some("arm");
                    execution.arm(session)
                }
                Input::Invalidate if execution.cycle().mode == Mode::Nominal => {
                    event = Some("invalidate");
                    execution.arm(execution.cycle().authority.policy_session)
                }
                Input::Invalidate => Ok(()),
                Input::Revoke => {
                    event = Some("revoke");
                    execution.revoke()
                }
            };
            transition.map_err(|error| io::Error::other(format!("{error:?}")))?;
        }

        if tick > execution.cycle().tick {
            let output = execution
                .advance(tick)
                .map_err(|error| io::Error::other(format!("{error:?}")))?;
            match output {
                Output::Apply(command) => {
                    position_mm = command.position_mm();
                    applied = Some((command.observation_tick(), command.sequence()));
                    event = Some("apply");
                }
                Output::Hold => {
                    event.get_or_insert("hold");
                }
                Output::Watchdog => event = Some("watchdog"),
            }
        }
        if let Some(event) = event {
            let cycle = execution.cycle();
            send(socket, arbiter_addr, Message::Cycle(cycle));
            send(socket, policy_addr, Message::Cycle(cycle));
            let record = Record {
                event,
                host_elapsed_us: origin.elapsed().as_micros(),
                cycle,
                position_mm,
                applied,
            };
            if records.try_send(record).is_err() {
                dropped_records = dropped_records.saturating_add(1);
            }
        }

        receive(socket, |message, peer| {
            if peer == arbiter_addr
                && let Message::Command(command) = message
            {
                let _ = execution.submit(command);
            }
        })?;
        thread::sleep(POLL_INTERVAL);
    }
    eprintln!("trace records dropped: {dropped_records}");
    Ok(())
}

enum Input {
    Arm(u64),
    Invalidate,
    Revoke,
    Quit,
}

fn read_input() -> mpsc::Receiver<Input> {
    let (tx, rx) = mpsc::sync_channel(8);
    thread::spawn(move || {
        for line in io::stdin().lock().lines().map_while(Result::ok) {
            let words: Vec<_> = line.split_whitespace().collect();
            let input = match words.as_slice() {
                ["arm", session] => session.parse::<u64>().ok().map(Input::Arm),
                ["invalidate"] => Some(Input::Invalidate),
                ["revoke"] => Some(Input::Revoke),
                ["quit"] => Some(Input::Quit),
                _ => None,
            };
            if let Some(input) = input {
                if tx.send(input).is_err() {
                    return;
                }
            } else {
                eprintln!("commands: arm <session-id>, invalidate, revoke, quit");
            }
        }
    });
    rx
}

struct Record {
    event: &'static str,
    host_elapsed_us: u128,
    cycle: Cycle,
    position_mm: i16,
    applied: Option<(u64, u64)>,
}

fn write_log(records: mpsc::Receiver<Record>) -> io::Result<()> {
    let mut output = io::stdout().lock();
    for record in records {
        let Record {
            event,
            host_elapsed_us,
            cycle,
            position_mm,
            applied,
        } = record;
        let Authority {
            epoch,
            policy_session,
        } = cycle.authority;
        let tick = cycle.tick;
        let mode = cycle.mode;
        write!(
            output,
            "{{\"event\":\"{event}\",\"host_elapsed_us\":{host_elapsed_us},\"tick\":{tick},\
             \"epoch\":{epoch},\"policy_session\":{policy_session},\"mode\":\"{mode:?}\",\
             \"position_mm\":{position_mm}"
        )?;
        if let Some((observation_tick, sequence)) = applied {
            write!(
                output,
                ",\"observation_tick\":{observation_tick},\"sequence\":{sequence}"
            )?;
        }
        writeln!(output, "}}")?;
    }
    output.flush()
}
