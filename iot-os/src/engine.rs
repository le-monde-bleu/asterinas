// SPDX-License-Identifier: MPL-2.0
//! Pure bounded ledger. No ordering information other than stable tie stamps.
//! The sole order is inside S. Only the platform adapter owns Arc<Task>.
use ext_rt_api::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Free,
    Reserved,
    Ready,
    Running,
    Blocked,
}
#[derive(Clone, Copy)]
struct Slot {
    epoch: u64,
    phase: Phase,
    due: u64,
    seq: u64,
}
const FREE: Slot = Slot {
    epoch: 0,
    phase: Phase::Free,
    due: 0,
    seq: 0,
};
#[derive(Debug, PartialEq, Eq)]
pub enum Fault {
    Full,
    Stale,
    Denied,
    Contract,
}
#[derive(Clone, Copy)]
pub struct Engine<R: TaskRecord, C: Controller, S: Scheduler> {
    slots: [Slot; N],
    record: R,
    controller: C,
    order: S,
    clock: u64,
    pub current: Option<Key>,
    pub version: u64,
    pub finished: usize,
    pub requests: usize,
    pub picks: usize,
    pub blocks: usize,
    pub wakes: usize,
}
impl<R: TaskRecord, C: Controller, S: Scheduler> Engine<R, C, S> {
    pub const EMPTY: Self = Self {
        slots: [FREE; N],
        record: R::EMPTY,
        controller: C::EMPTY,
        order: S::EMPTY,
        clock: 0,
        current: None,
        version: 0,
        finished: 0,
        requests: 0,
        picks: 0,
        blocks: 0,
        wakes: 0,
    };
    pub fn live(&self) -> usize {
        self.slots.iter().filter(|s| s.phase != Phase::Free).count()
    }
    fn valid(&self, k: Key, p: Phase) -> bool {
        self.slots
            .get(k.i())
            .is_some_and(|s| s.epoch == k.generation && s.phase == p)
    }
    fn stamp(&mut self, k: Key) {
        self.clock = self.clock.checked_add(1).unwrap();
        self.slots[k.i()].seq = self.clock;
    }
    fn job(&self, k: Key) -> Job {
        let s = self.slots[k.i()];
        Job {
            key: k,
            rank: self.record.rank(k).unwrap(),
            due: s.due,
            sequence: s.seq,
        }
    }
    fn current_job(&self) -> Option<Job> {
        self.current.map(|k| self.job(k))
    }
    pub fn at(&self, i: usize) -> Option<Job> {
        self.order.at(i)
    }
    fn command(&mut self, k: Key, step: Step, expected: Command) {
        let rank = self.record.rank(k).unwrap();
        assert_eq!(self.controller.plan(k, rank, step), expected);
    }
    fn commit(&mut self, mut next: Self) -> Result<(), Fault> {
        let mut mask = 0u8;
        for i in 0..=N {
            let Some(j) = next.at(i) else { break };
            if !next.valid(j.key, Phase::Ready)
                || mask & (1 << j.key.i()) != 0
                || j != next.job(j.key)
            {
                return Err(Fault::Contract);
            }
            mask |= 1 << j.key.i();
        }
        for (i, s) in next.slots.iter().enumerate() {
            if (s.phase == Phase::Ready) != (mask & (1 << i) != 0) {
                return Err(Fault::Contract);
            }
        }
        next.version = self.version.checked_add(1).unwrap();
        *self = next;
        Ok(())
    }
    pub fn reserve(&mut self, rank: u8, now: u64, relative: u32) -> Result<Key, Fault> {
        let i = self
            .slots
            .iter()
            .position(|s| s.phase == Phase::Free)
            .ok_or(Fault::Full)?;
        let k = Key {
            slot: i as u8,
            generation: self.slots[i].epoch.checked_add(1).ok_or(Fault::Full)?,
        };
        let mut n = *self;
        if n.controller.plan(k, rank, Step::Prepare) != Command::Reserve {
            return Err(Fault::Denied);
        }
        if !n.record.init(k, rank) {
            n.controller.plan(k, rank, Step::Abort);
            return Err(Fault::Denied);
        }
        if n.record.rank(k) != Some(rank) {
            return Err(Fault::Contract);
        }
        n.slots[i] = Slot {
            phase: Phase::Reserved,
            epoch: k.generation,
            due: now.wrapping_add(relative as u64),
            seq: 0,
        };
        self.commit(n)?;
        Ok(k)
    }
    pub fn abort(&mut self, k: Key) -> Result<(), Fault> {
        if !self.valid(k, Phase::Reserved) {
            return Err(Fault::Stale);
        }
        let mut n = *self;
        let r = n.record.rank(k).unwrap();
        n.record.finish(k);
        assert_eq!(n.controller.plan(k, r, Step::Abort), Command::Release);
        n.slots[k.i()].phase = Phase::Free;
        self.commit(n)
    }
    pub fn enqueue(&mut self, k: Key, wake: bool) -> Result<bool, Fault> {
        if !self.valid(
            k,
            if wake {
                Phase::Blocked
            } else {
                Phase::Reserved
            },
        ) {
            return Err(Fault::Stale);
        }
        let mut n = *self;
        let e = if wake {
            n.command(k, Step::Wake, Command::Resume);
            n.wakes += 1;
            Event::Wake
        } else {
            n.command(k, Step::Publish, Command::Admit);
            Event::Spawn
        };
        n.slots[k.i()].phase = Phase::Ready;
        n.stamp(k);
        let ask = n.order.event(e, n.job(k), n.current_job());
        self.commit(n)?;
        Ok(ask)
    }
    pub fn change(&mut self, k: Key, rank: u8, version: u64) -> Result<bool, Fault> {
        if version != self.version
            || !(self.valid(k, Phase::Ready) || self.valid(k, Phase::Running))
        {
            return Err(Fault::Stale);
        }
        let mut n = *self;
        n.record.change(k, rank);
        if n.record.rank(k) != Some(rank) {
            return Err(Fault::Contract);
        }
        let ask = n.order.event(Event::Change, n.job(k), n.current_job());
        self.commit(n)?;
        Ok(ask)
    }
    pub fn update(&mut self, event: Event, q: u8) -> bool {
        let Some(j) = self.current_job() else {
            return self.at(0).is_some();
        };
        assert!(matches!(
            event,
            Event::Wait | Event::Exit | Event::Yield | Event::Tick
        ));
        let mut n = *self;
        let mut ask = n.order.event(event, j, Some(j));
        if event == Event::Tick {
            ask |= n.order.tick(q);
            if ask {
                n.requests += 1
            }
        }
        let ready = n.at(0).is_some();
        if matches!(event, Event::Wait | Event::Exit) {
            assert_eq!(ask, ready)
        }
        assert!(!ask || ready);
        self.commit(n).expect("scheduler event");
        ask
    }
    pub fn detach(&mut self, k: Key, exit: bool) -> Result<(), Fault> {
        if self.current != Some(k) {
            return Err(Fault::Stale);
        }
        let mut n = *self;
        n.current = None;
        if exit {
            n.command(k, Step::Exit, Command::Release);
            n.record.finish(k);
            assert!(n.record.rank(k).is_none());
            n.slots[k.i()].phase = Phase::Free;
            n.finished += 1;
        } else {
            n.command(k, Step::Block, Command::Park);
            n.slots[k.i()].phase = Phase::Blocked;
            n.blocks += 1
        }
        self.commit(n)
    }
    pub fn pick(&mut self) -> Option<Key> {
        let job = self.at(0)?;
        let mut n = *self;
        assert!(n.valid(job.key, Phase::Ready));
        assert_eq!(n.order.take(job.key), Some(job));
        if let Some(cur) = n.current {
            n.stamp(cur);
            n.slots[cur.i()].phase = Phase::Ready;
            n.order.requeue(n.job(cur))
        }
        n.slots[job.key.i()].phase = Phase::Running;
        n.current = Some(job.key);
        n.picks += 1;
        self.commit(n).expect("scheduler choice");
        Some(job.key)
    }
}
