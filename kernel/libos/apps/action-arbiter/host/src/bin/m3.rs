// SPDX-License-Identifier: MPL-2.0

//! Logical-time fault injection. Only the arbiter is replaceable.
#![forbid(unsafe_code)]

use std::{
    env,
    io::{self, BufRead},
};

use aster_action_arbiter::{
    Arbiter, Authority, Candidate, Command, Cycle, Execution, Mode, Output, Progress,
    ProgressWatchdog, ReceiptTracker, RecoveryRecord, Validation,
    wire::{self, Message},
};

#[derive(Clone, Copy)]
enum Event {
    Observe(Cycle),
    Accept(Candidate),
    Emit(Command),
}

// This owner outlives the arbiter. Only pay for the selected method.
#[derive(Default)]
struct Owner {
    record: Option<RecoveryRecord>,
    retained: Option<Arbiter>,
    log: Vec<Event>,
    last: Option<Candidate>,
    publications: usize,
}

fn transport(m: Message) -> Message {
    wire::decode(wire::encode(m).as_bytes()).unwrap()
}

struct Trial {
    method: String,
    live: Option<Arbiter>,
    owner: Owner,
    resume: Option<u64>,
    restored: String,
    replayed: usize,
}

impl Trial {
    fn publish(&mut self, event: Event) {
        let owner = &mut self.owner;
        owner.publications += 1;
        match self.method.as_str() {
            "selective" => owner.record = self.live.as_ref().unwrap().checkpoint(),
            "replay" => owner.log.push(event),
            "resend" => {
                if let Event::Accept(p) = event {
                    owner.last = Some(p)
                }
            }
            _ => {}
        }
    }

    fn observe(&mut self, c: Cycle) {
        if let Some(a) = &mut self.live
            && a.observe(c)
        {
            self.publish(Event::Observe(c));
        }
    }

    fn propose(&mut self, p: Candidate) -> String {
        let Some(a) = self.live.as_mut() else {
            return "offline".into();
        };
        match a.propose(p) {
            Ok(()) => {
                self.publish(Event::Accept(p));
                "accepted".into()
            }
            Err(e) => format!("{e:?}"),
        }
    }

    fn emit(&mut self) -> Option<Command> {
        let cmd = self.live.as_mut()?.take_command()?;
        self.publish(Event::Emit(cmd));
        let Message::Command(cmd) = transport(Message::Command(cmd)) else {
            unreachable!()
        };
        Some(cmd)
    }

    fn cut(&mut self, current: Cycle, gap: u64) {
        if self.method == "live" {
            return;
        }
        let old = self.live.take().unwrap();
        if self.method == "full" {
            self.owner.retained = Some(old)
        }
        self.resume = Some(current.tick + gap);
        self.restart(current);
    }

    fn restart(&mut self, c: Cycle) {
        if self.resume != Some(c.tick) {
            return;
        }
        self.resume = None;
        self.restored = "ok".into();
        let mut a = Arbiter::default();
        match self.method.as_str() {
            "full" => a = self.owner.retained.take().unwrap(),
            "cold" => {}
            "replay" => {
                for event in &self.owner.log {
                    match *event {
                        Event::Observe(old) => assert!(a.observe(old)),
                        Event::Accept(p) => a.propose(p).unwrap(),
                        // Replay the emission marker without repeating an external effect.
                        Event::Emit(cmd) => assert_eq!(a.take_command(), Some(cmd)),
                    }
                    self.replayed += 1;
                }
            }
            "selective" => {
                if let Some(record) = self.owner.record.take() {
                    match Arbiter::restore(record, c) {
                        Ok(restored) => a = restored,
                        Err(e) => self.restored = format!("{e:?}"),
                    }
                } else {
                    self.restored = "empty".into()
                }
            }
            "resend" => {
                a.observe(c);
                if let Some(p) = self.owner.last
                    && let Err(e) = a.propose(p)
                {
                    self.restored = format!("{e:?}");
                }
            }
            _ => panic!("unknown method"),
        }
        // Re-delivery of the same sample is a no-op, including its emitted bit.
        a.observe(c);
        self.live = Some(a);
    }
}

fn identity(c: Command) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}",
        c.authority().epoch,
        c.authority().policy_session,
        c.observation_tick(),
        c.sequence(),
        c.index(),
        c.tick(),
        c.position_mm()
    )
}

fn main() {
    let args: Vec<_> = env::args().collect();
    assert_eq!(args.len(), 5, "m3 METHOD CUT TICK GAP < schedule");
    let cut = &args[2][..];
    let at: u64 = args[3].parse().unwrap();
    let gap: u64 = args[4].parse().unwrap();
    let mut trial = Trial {
        method: args[1].clone(),
        live: Some(Arbiter::default()),
        owner: Owner::default(),
        resume: None,
        restored: "-".into(),
        replayed: 0,
    };
    let mut e = Execution::new(
        Authority {
            epoch: 40,
            policy_session: 1,
        },
        Validation::AuthorityFence,
    );
    e.arm(1).unwrap();
    let mut progress = ProgressWatchdog::new(e.cycle());
    let mut tracker = ReceiptTracker::default();
    let mut cuts = 0;
    println!(
        "tick,phase,epoch,session,mode,decision,submit,output,action,ack,query,restore,publications,replayed,offline"
    );
    for line in io::stdin().lock().lines() {
        let line = line.unwrap();
        let mut fields = line.split_whitespace();
        let t: u64 = fields.next().unwrap().parse().unwrap();
        assert_eq!(t, e.cycle().tick);
        let phase = if t == at { cut } else { "-" };
        let event = fields.next().unwrap();
        let completed: u64 = fields.next().unwrap().parse().unwrap();
        let mut progress_timeout = false;
        if matches!(event, "revoke" | "rearm" | "switch") {
            e.revoke().unwrap();
            if event != "revoke" {
                e.arm(if event == "switch" { 2 } else { 1 }).unwrap();
                progress = ProgressWatchdog::new(e.cycle());
            }
        }
        if e.cycle().mode == Mode::Nominal && progress.expired(t) {
            e.revoke().unwrap();
            progress_timeout = true;
        }
        let c = e.cycle();
        trial.restored = "-".into();
        trial.restart(c);
        let mut query = "-".to_string();
        if let Some(cmd) = tracker.query(c) {
            let Message::Query(cmd) = transport(Message::Query(cmd)) else {
                unreachable!()
            };
            query = format!("unknown/{}", identity(cmd));
            if event != "lose_reply"
                && let Some(receipt) = e.receipt_for(cmd)
            {
                assert!(tracker.confirm(receipt));
                query = format!("confirmed/{}", identity(cmd));
            }
        }
        if phase == "authority" {
            trial.cut(c, gap);
            cuts += 1;
        }
        if event != "hole" {
            trial.observe(c)
        }
        if phase == "before_input" {
            trial.cut(c, gap);
            cuts += 1;
        }
        // Completion is independent of proposal delivery and arbiter liveness.
        if completed > 0 && c.mode == Mode::Nominal {
            assert!(progress.report(
                c,
                Progress {
                    authority: c.authority,
                    observation_tick: t,
                    sequence: completed,
                }
            ));
        }
        let mut decisions = vec![];
        for spec in fields {
            let nums: Vec<u64> = spec.split(':').map(|n| n.parse().unwrap()).collect();
            let [epoch, policy_session, obs, seq, pos]: [u64; 5] = nums.try_into().unwrap();
            let authority = Authority {
                epoch,
                policy_session,
            };
            let p = Candidate::new(
                authority,
                obs,
                seq,
                obs + 1,
                &[i16::try_from(pos).unwrap(); 8],
            )
            .unwrap();
            let Message::Candidate(p) = transport(Message::Candidate(p)) else {
                unreachable!()
            };
            if phase == "delayed" && seq == 2 {
                trial.cut(c, gap);
                cuts += 1;
            }
            if phase == "before_publish" {
                // A staged acceptance has no external acknowledgement. Retry its input.
                assert!(trial.live.as_mut().unwrap().propose(p).is_ok());

                trial.cut(c, gap);
                cuts += 1;
                if trial.method == "live" || trial.method == "full" {
                    trial.publish(Event::Accept(p));
                    decisions.push("accepted".to_string());
                    continue;
                }
            }
            decisions.push(trial.propose(p));
        }
        if phase == "accepted" {
            trial.cut(c, gap);
            cuts += 1
        }
        let mut submit = vec![];
        let mut send = |trial: &mut Trial, e: &mut Execution, discard: bool| {
            if let Some(cmd) = trial.emit() {
                if discard {
                    submit.push("lost".to_owned());
                    return;
                }
                match e.submit(cmd) {
                    Ok(()) => {
                        tracker.track(cmd);
                        submit.push("queued".to_owned())
                    }
                    Err(err) => submit.push(format!("{err:?}")),
                }
            }
        };
        let discard = phase == "before_send" && trial.method != "live";
        send(&mut trial, &mut e, discard);
        if matches!(phase, "before_send" | "after_send") {
            trial.cut(c, gap);
            cuts += 1;
            if trial.method != "live" {
                send(&mut trial, &mut e, false)
            }
        }
        let result = e.advance(t + 1).unwrap();
        if phase == "before_write" {
            trial.cut(e.cycle(), gap);
            cuts += 1
        }
        let mut ack = "-";
        let mut action = "-".to_string();
        let output = match result {
            Output::Apply(cmd) => {
                action = identity(cmd); // the simulated backend write
                if phase == "after_write" {
                    trial.cut(e.cycle(), gap);
                    cuts += 1
                }
                let receipt = e.commit(cmd).unwrap();
                if phase == "committed" {
                    trial.cut(e.cycle(), gap);
                    cuts += 1
                }
                if event == "lose_ack" || (phase == "committed" && trial.method != "live") {
                    ack = "unknown";
                } else {
                    let Message::Applied(receipt) = transport(Message::Applied(receipt)) else {
                        unreachable!()
                    };
                    assert!(tracker.confirm(receipt));
                    ack = "confirmed";
                }
                if phase == "after_ack" {
                    trial.cut(e.cycle(), gap);
                    cuts += 1
                }
                "apply"
            }
            Output::Watchdog => "watchdog",
            Output::Hold if progress_timeout => "progress_timeout",
            Output::Hold => "hold",
        };
        println!(
            "{},{phase},{},{},{:?},{},{},{output},{action},{ack},{query},{},{},{},{}",
            t + 1,
            c.authority.epoch,
            c.authority.policy_session,
            c.mode,
            decisions.join("|"),
            submit.join("|"),
            trial.restored,
            trial.owner.publications,
            trial.replayed,
            u8::from(trial.live.is_none())
        );
    }
    assert_eq!(cuts, 1, "schedule must reach its cut exactly once");
    assert!(trial.resume.is_none());
}
