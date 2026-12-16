// SPDX-License-Identifier: MPL-2.0

//! Shared simulated execution loop and trace for L0+ and L1.

use std::{
    io::{self, BufRead, Write},
    net::{SocketAddr, UdpSocket},
    sync::mpsc::{self, SyncSender},
    thread,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use aster_action_arbiter::{
    Authority, Command, Cycle, Execution, Mode, Output, Progress, ProgressWatchdog,
    TransitionError, Validation, wire::Message,
};

use crate::{POLL_INTERVAL, bind, plant::Plant, receive, send};

const PERIOD_MS: u128 = 20;
const LOG_CAPACITY: usize = 256;

pub(super) fn run(
    validation: Validation,
    arbiter_addr: SocketAddr,
    policy_addr: SocketAddr,
) -> io::Result<()> {
    let socket = bind(SocketAddr::from(([127, 0, 0, 1], 0)))?;
    let input = read_input();
    let (records, log) = mpsc::sync_channel::<Record>(LOG_CAPACITY);
    let group = match validation {
        Validation::CancelAndFlush => "l0+",
        Validation::AuthorityFence => "l1",
    };
    let logger = thread::spawn(move || write_log(group, log));
    let result = run_controller(
        &socket,
        arbiter_addr,
        policy_addr,
        validation,
        &input,
        records,
    );
    let written = logger
        .join()
        .map_err(|_| io::Error::other("trace writer panicked"))?;
    result.and(written)
}

fn run_controller(
    socket: &UdpSocket,
    arbiter_addr: SocketAddr,
    policy_addr: SocketAddr,
    validation: Validation,
    input: &mpsc::Receiver<Input>,
    records: SyncSender<Record>,
) -> io::Result<()> {
    let epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|time| u64::try_from(time.as_nanos()).ok())
        .ok_or_else(|| io::Error::other("cannot assign an execution epoch"))?;
    let execution = Execution::new(
        Authority {
            epoch,
            policy_session: 0,
        },
        validation,
    );
    let mut controller = Controller {
        plant: Plant::from_env()?,
        progress: ProgressWatchdog::new(execution.cycle()),
        execution,
        cancel_pending: None,
        position_mm: 0,
        trace: Trace {
            origin: Instant::now(),
            records,
            dropped: 0,
            event_index: 0,
        },
    };
    eprintln!("controller at {}, starts in backup", socket.local_addr()?);
    eprintln!("commands: arm <session-id>, invalidate, disturb, revoke, mark <number>, quit");

    loop {
        let elapsed = controller.trace.origin.elapsed();
        let tick = u64::try_from(elapsed.as_millis() / PERIOD_MS)
            .map_err(|_| io::Error::other("execution tick overflowed"))?;
        let mut publish = false;
        if let Ok(input) = input.try_recv() {
            match input {
                Input::Quit => break,
                Input::Mark(marker) => {
                    let mut event = Event::new("marker");
                    event.marker = Some(marker);
                    controller.log(event);
                }
                Input::Arm(session) => {
                    publish = controller.arm(session).map_err(transition_error)?;
                }
                Input::Invalidate | Input::Disturb | Input::Revoke
                    if controller.execution.cycle().mode == Mode::Nominal =>
                {
                    let reason = match input {
                        Input::Invalidate => "observation_invalidated",
                        Input::Disturb => {
                            let plant = controller.plant.as_mut().ok_or_else(|| {
                                io::Error::other("disturb needs the MuJoCo plant")
                            })?;
                            plant.disturb()?;
                            controller.log(Event::new("physics_disturbance"));
                            "observation_invalidated"
                        }
                        _ => "operator_revoked",
                    };
                    controller.cancel(reason).map_err(transition_error)?;
                    publish = true;
                }
                Input::Invalidate | Input::Disturb | Input::Revoke => {}
            }
        }

        if tick > controller.execution.cycle().tick {
            if let Some(receipt) = controller.advance(tick)? {
                send(socket, arbiter_addr, Message::Applied(receipt));
            }
            publish = true;
        }
        if publish {
            let cycle = controller.execution.cycle();
            let control = if controller.cancel_pending.is_some() {
                Message::Cancel(cycle)
            } else {
                Message::Cycle(cycle)
            };
            send(socket, arbiter_addr, control);
            send(socket, policy_addr, Message::Cycle(cycle));
        }

        receive(socket, |message, peer| match message {
            Message::Command(command) if peer == arbiter_addr => controller.submit(command),
            Message::Query(command) if peer == arbiter_addr => {
                let mut event = Event::new("receipt_unknown");
                if let Some(receipt) = controller.execution.receipt_for(command) {
                    send(socket, peer, Message::Applied(receipt));
                    event = Event::new("receipt_replied");
                }
                event.command = Some(command);
                controller.log(event);
            }
            Message::CancelAck(authority) if peer == arbiter_addr => controller.confirm(authority),
            Message::Progress(progress) if peer == policy_addr => controller.progress(progress),
            _ => {}
        })?;
        thread::sleep(POLL_INTERVAL);
    }
    eprintln!("trace records dropped: {}", controller.trace.dropped);
    Ok(())
}

struct Controller {
    plant: Option<Plant>,
    execution: Execution,
    progress: ProgressWatchdog,
    cancel_pending: Option<Authority>,
    position_mm: i16,
    trace: Trace,
}

impl Controller {
    fn arm(&mut self, policy_session: u64) -> Result<bool, TransitionError> {
        if self.cancel_pending.is_some() || self.execution.cycle().mode != Mode::Backup {
            self.log(Event::new("arm_denied").reason("cancel_unconfirmed_or_already_nominal"));
            return Ok(false);
        }
        self.execution.arm(policy_session)?;
        self.progress = ProgressWatchdog::new(self.execution.cycle());
        self.log(Event::new("arm"));
        Ok(true)
    }

    fn cancel(&mut self, reason: &'static str) -> Result<(), TransitionError> {
        let pending = self.execution.pending();
        self.execution.revoke()?;
        self.begin_confirmation(reason, pending);
        Ok(())
    }

    fn begin_confirmation(&mut self, reason: &'static str, pending: Option<Command>) {
        let authority = self.execution.cycle().authority;
        self.cancel_pending = Some(authority);
        self.log(
            Event::new("cancel_requested")
                .reason(reason)
                .cancel(authority),
        );
        let mut cleared = Event::new("execution_queue_cleared")
            .reason(reason)
            .cancel(authority);
        cleared.command = pending;
        cleared.cleared_slots = Some(u8::from(pending.is_some()));
        self.log(cleared);
        // The local takeover completes before the peer's acknowledgement can arrive.
        self.log(Event::new("takeover").reason(reason).cancel(authority));
    }

    fn confirm(&mut self, authority: Authority) {
        if self.cancel_pending == Some(authority) {
            self.cancel_pending = None;
            self.log(Event::new("cancel_confirmed").cancel(authority));
        }
    }

    fn progress(&mut self, progress: Progress) {
        if self.progress.report(self.execution.cycle(), progress) {
            let mut event = Event::new("inference_progress");
            event.progress = Some(progress);
            self.log(event);
        }
    }

    fn submit(&mut self, command: Command) {
        let mut event = match self.execution.submit(command) {
            Ok(()) => Event::new("command_queued"),
            Err(rejection) => {
                let mut event = Event::new("command_rejected");
                event.rejection = Some(rejection);
                event
            }
        };
        event.command = Some(command);
        self.log(event);
    }

    fn advance(&mut self, tick: u64) -> io::Result<Option<aster_action_arbiter::ExecutionReceipt>> {
        let pending = self.execution.pending();
        let inference_expired =
            self.execution.cycle().mode == Mode::Nominal && self.progress.expired(tick);
        let output = if inference_expired {
            // Advance this tick in backup so a queued action cannot win the deadline boundary.
            self.execution.revoke().map_err(transition_error)?;
            self.execution.advance(tick).map_err(transition_error)?;
            self.begin_confirmation("inference_progress_timeout", pending);
            Output::Hold
        } else {
            self.execution.advance(tick).map_err(transition_error)?
        };
        if output == Output::Watchdog {
            self.begin_confirmation("command_timeout", pending);
        }
        if let Some(plant) = self.plant.as_mut() {
            let action = match output {
                Output::Apply(command) => Some(command),
                _ => None,
            };
            plant.step(tick, self.execution.cycle().mode == Mode::Backup, action)?;
        }
        match output {
            Output::Apply(command) => {
                self.position_mm = command.position_mm();
                let receipt = self
                    .execution
                    .commit(command)
                    .ok_or_else(|| io::Error::other("applied command lost its selected slot"))?;
                let mut event = Event::new("action_applied");
                event.command = Some(command);
                self.log(event);
                return Ok(Some(receipt));
            }
            Output::Hold => self.log(Event::new("hold")),
            Output::Watchdog => {}
        }
        Ok(None)
    }

    fn log(&mut self, event: Event) {
        self.trace
            .record(self.execution.cycle(), self.position_mm, event);
    }
}

fn transition_error(error: TransitionError) -> io::Error {
    io::Error::other(format!("{error:?}"))
}

enum Input {
    Arm(u64),
    Invalidate,
    Disturb,
    Mark(u64),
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
                ["disturb"] => Some(Input::Disturb),
                ["mark", number] => number.parse::<u64>().ok().map(Input::Mark),
                ["revoke"] => Some(Input::Revoke),
                ["quit"] => Some(Input::Quit),
                _ => None,
            };
            if let Some(input) = input {
                if tx.send(input).is_err() {
                    return;
                }
            } else {
                eprintln!(
                    "commands: arm <session-id>, invalidate, disturb, revoke, mark <number>, quit"
                );
            }
        }
    });
    rx
}

struct Event {
    name: &'static str,
    reason: Option<&'static str>,
    cancel: Option<Authority>,
    command: Option<Command>,
    progress: Option<Progress>,
    rejection: Option<aster_action_arbiter::Rejection>,
    cleared_slots: Option<u8>,
    marker: Option<u64>,
}

impl Event {
    fn new(name: &'static str) -> Self {
        Self {
            name,
            reason: None,
            cancel: None,
            command: None,
            progress: None,
            rejection: None,
            cleared_slots: None,
            marker: None,
        }
    }

    fn reason(mut self, reason: &'static str) -> Self {
        self.reason = Some(reason);
        self
    }

    fn cancel(mut self, authority: Authority) -> Self {
        self.cancel = Some(authority);
        self
    }
}

struct Trace {
    origin: Instant,
    records: SyncSender<Record>,
    dropped: u64,
    event_index: u64,
}

impl Trace {
    fn record(&mut self, cycle: Cycle, position_mm: i16, event: Event) {
        let record = Record {
            event_index: self.event_index,
            host_elapsed_us: self.origin.elapsed().as_micros(),
            cycle,
            position_mm,
            event,
        };
        self.event_index = self.event_index.saturating_add(1);
        if self.records.try_send(record).is_err() {
            self.dropped = self.dropped.saturating_add(1);
        }
    }
}

struct Record {
    event_index: u64,
    host_elapsed_us: u128,
    cycle: Cycle,
    position_mm: i16,
    event: Event,
}

fn write_log(group: &str, records: mpsc::Receiver<Record>) -> io::Result<()> {
    let mut output = io::stdout().lock();
    for record in records {
        let Record {
            event_index,
            host_elapsed_us,
            cycle,
            position_mm,
            event,
        } = record;
        let Authority {
            epoch,
            policy_session,
        } = cycle.authority;
        let tick = cycle.tick;
        let mode = cycle.mode;
        let name = event.name;
        write!(
            output,
            "{{\"group\":\"{group}\",\"event\":\"{name}\",\"event_index\":{event_index},\
             \"host_elapsed_us\":{host_elapsed_us},\"tick\":{tick},\"epoch\":\"{epoch}\",\"policy_session\":\"{policy_session}\",\
             \"mode\":\"{mode:?}\",\"position_mm\":{position_mm}"
        )?;
        if let Some(reason) = event.reason {
            write!(output, ",\"reason\":\"{reason}\"")?;
        }
        if let Some(rejection) = event.rejection {
            write!(output, ",\"rejection\":\"{rejection:?}\"")?;
        }
        if let Some(cancel) = event.cancel {
            write!(output, ",\"cancel_id\":\"{}\"", cancel.epoch)?;
        }
        if let Some(count) = event.cleared_slots {
            write!(output, ",\"cleared_slots\":{count}")?;
        }
        if let Some(marker) = event.marker {
            write!(output, ",\"marker\":{marker}")?;
        }
        if let Some(command) = event.command {
            write!(
                output,
                ",\"action_id\":\"{}\",\"action_index\":{},\"command_epoch\":\"{}\",\"command_policy_session\":\"{}\",\"observation_tick\":{},\
                 \"sequence\":{},\"scheduled_tick\":{}",
                crate::plant::ActionId(command),
                command.index(),
                command.authority().epoch,
                command.authority().policy_session,
                command.observation_tick(),
                command.sequence(),
                command.tick(),
            )?;
        }
        if let Some(Progress {
            observation_tick,
            sequence,
            ..
        }) = event.progress
        {
            write!(
                output,
                ",\"observation_tick\":{observation_tick},\"sequence\":{sequence}"
            )?;
        }
        writeln!(output, "}}")?;
    }
    output.flush()
}

#[cfg(test)]
mod tests {
    use aster_action_arbiter::{Arbiter, Candidate};

    use super::*;

    #[test]
    fn both_groups_stop_queued_commands_when_inference_progress_stalls() {
        for validation in [Validation::CancelAndFlush, Validation::AuthorityFence] {
            let (records, log) = mpsc::sync_channel(LOG_CAPACITY);
            let execution = Execution::new(
                Authority {
                    epoch: 20,
                    policy_session: 1,
                },
                validation,
            );
            let mut controller = Controller {
                plant: None,
                progress: ProgressWatchdog::new(execution.cycle()),
                execution,
                cancel_pending: None,
                position_mm: 0,
                trace: Trace {
                    origin: Instant::now(),
                    records,
                    dropped: 0,
                    event_index: 0,
                },
            };
            assert!(controller.arm(1).unwrap());
            let mut arbiter = Arbiter::default();
            for tick in 1..=ProgressWatchdog::TIMEOUT_TICKS {
                let cycle = controller.execution.cycle();
                arbiter.observe(cycle);
                arbiter
                    .propose(Candidate::new(cycle.authority, cycle.tick, tick, tick, &[5]).unwrap())
                    .unwrap();
                controller.submit(arbiter.take_command().unwrap());
                controller.advance(tick).unwrap();
            }

            let authority = controller.execution.cycle().authority;
            assert!(!controller.arm(1).unwrap());
            controller.confirm(Authority {
                epoch: authority.epoch - 1,
                ..authority
            });
            assert!(!controller.arm(1).unwrap());
            controller.confirm(arbiter.cancel(controller.execution.cycle()).unwrap());
            assert!(controller.arm(1).unwrap());

            let events: Vec<_> = log.try_iter().collect();
            assert_eq!(
                events
                    .iter()
                    .filter(|record| record.event.name == "action_applied")
                    .count(),
                ProgressWatchdog::TIMEOUT_TICKS as usize - 1
            );
            let cancellation: Vec<_> = events
                .iter()
                .filter(|record| record.event.cancel == Some(authority))
                .map(|record| record.event.name)
                .collect();
            assert_eq!(
                cancellation,
                [
                    "cancel_requested",
                    "execution_queue_cleared",
                    "takeover",
                    "cancel_confirmed"
                ]
            );
            let cleared = events
                .iter()
                .find(|record| record.event.name == "execution_queue_cleared")
                .unwrap();
            assert_eq!(cleared.event.cleared_slots, Some(1));
            assert_eq!(cleared.event.reason, Some("inference_progress_timeout"));
        }
    }
}
