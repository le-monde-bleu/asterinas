// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#[path = "../../../../runtime/core/engine.rs"]
mod engine;

#[cfg(test)]
mod test {
    use ext_rt_api::*;
    use ext_rt_bitmap::Plugin as Bitmap;
    use ext_rt_edf::Plugin as Edf;
    use ext_rt_fifo::Plugin as Fifo;
    use ext_rt_fixed::Plugin as Fixed;
    use ext_rt_ordered::Plugin as Ordered;
    use ext_rt_ring::Plugin as Ring;
    use ext_rt_split::Plugin as Split;
    use ext_rt_tiered::Plugin as Tiered;

    use super::engine::{Engine, Fault};

    fn queues<Q: ReadyQueue>() {
        let mut q = Q::EMPTY;
        let jobs: Vec<Job> = (0..8)
            .map(|i| Job {
                key: Key {
                    slot: i,
                    generation: 1,
                },
                rank: 2,
                due: 0,
                sequence: i as u64,
            })
            .collect();
        assert!(q.rebuild(&jobs));
        assert!(!q.insert(jobs[2]));
        assert!(!q.rebuild(&[jobs[0], jobs[0]]));
        assert_eq!(
            q.remove(Key {
                slot: 3,
                generation: 2
            }),
            None
        );
        assert_eq!(q.remove(jobs[3].key), Some(jobs[3]));
        assert_eq!(q.at(3), Some(jobs[4]));
        assert!(q.rebuild(&jobs[4..]));
        assert_eq!(q.at(0), Some(jobs[4]));
        assert!(q.rebuild(&[]));
        assert!(q.at(0).is_none());
    }
    #[test]
    fn rebuild() {
        queues::<Bitmap>();
        queues::<Ring>()
    }

    #[test]
    fn faults() {
        let mut s = Engine::<Split, Tiered, Edf>::EMPTY;
        let k = s.reserve(1, 0, 1).unwrap();
        assert_eq!(s.pick(), None);
        s.abort(k).unwrap(); // task construction refused
        assert_eq!(s.abort(k), Err(Fault::Stale));
        assert_eq!(s.enqueue(k, false), Err(Fault::Stale));
        let replacement = s.reserve(1, 0, 1).unwrap();
        assert_eq!(k.slot, replacement.slot);
        assert_ne!(k, replacement);
        for _ in 1..6 {
            s.reserve(1, 0, 1).unwrap();
        }
        assert_eq!(s.reserve(1, 0, 1), Err(Fault::Denied));
        for _ in 0..2 {
            s.reserve(7, 0, 1).unwrap();
        }
        assert_eq!(s.reserve(7, 0, 1), Err(Fault::Full));
        let mut f = Engine::<Fixed, Ordered, Fifo<Ring>>::EMPTY;
        for _ in 0..N {
            let t = f.reserve(2, 0, 3).unwrap();
            f.enqueue(t, false).unwrap();
        }
        assert_eq!(f.reserve(2, 0, 3), Err(Fault::Full));
        while let Some(id) = f.pick() {
            f.detach(id, true).unwrap();
            assert_eq!(f.detach(id, true), Err(Fault::Stale));
        }
        assert_eq!((f.live(), f.finished), (0, N));
    }
    #[derive(Clone, Copy)]
    struct Interrupted;
    impl Module for Interrupted {
        const EMPTY: Self = Self;
    }
    impl TaskRecord for Interrupted {
        fn init(&mut self, _: Key, _: u8) -> bool {
            false
        }
        fn rank(&self, _: Key) -> Option<u8> {
            None
        }
        fn change(&mut self, _: Key, _: u8) {
            panic!()
        }
        fn finish(&mut self, _: Key) {
            panic!("finalized incomplete initialization")
        }
    }
    #[test]
    fn interrupted() {
        let mut s = Engine::<Interrupted, Tiered, Edf>::EMPTY;
        for _ in 0..12 {
            assert_eq!(s.reserve(3, 0, 5), Err(Fault::Denied));
            assert_eq!(s.live(), 0);
            assert_eq!(s.pick(), None);
        }
    }

    // Reference uses an unbounded vector and absolute u128 deadlines. It never
    // calls a queue or scheduler implementation to predict an answer.
    #[derive(Copy, Clone, Debug)]
    struct Ref {
        key: Key,
        rank: u8,
        deadline: u128,
        seq: u64,
    }
    fn run<R: TaskRecord, C: Controller, S: Scheduler>(policy: u8) {
        let mut s = Engine::<R, C, S>::EMPTY;
        let mut list: Vec<Ref> = vec![];
        let mut waiting: Vec<Ref> = vec![];
        let mut running: Option<Ref> = None;
        let mut seq = 0u64;
        let mut random = 91u64;
        let mut finished = 0;
        let mut quantum = 0u8;
        let mut events = [0; 7];
        for step in 0..5000 {
            random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
            let r = (random >> 32) as usize;
            let event = r % 7;
            let earlier = |x: Ref, y: Ref| (x.deadline, x.seq) < (y.deadline, y.seq);
            match event {
                0 if s.live() < 6 => {
                    let rank = (r % 11) as u8;
                    let now = u64::MAX as u128 - 60 + step;
                    let delay = (r % 41 + 1) as u32;
                    let key = s.reserve(rank, now as u64, delay).unwrap();
                    seq += 1;
                    let job = Ref {
                        key,
                        rank,
                        deadline: now + delay as u128,
                        seq,
                    };
                    assert_eq!(
                        s.enqueue(key, false),
                        Ok(policy == 2 && running.is_some_and(|y| earlier(job, y)))
                    );
                    assert_eq!(s.enqueue(key, false), Err(Fault::Stale));
                    list.push(job);
                }
                1 if !waiting.is_empty() => {
                    let mut job = waiting.remove(r % waiting.len());
                    seq += 1;
                    job.seq = seq;
                    assert_eq!(
                        s.enqueue(job.key, true),
                        Ok(policy == 2 && running.is_some_and(|y| earlier(job, y)))
                    );
                    assert_eq!(s.enqueue(job.key, true), Err(Fault::Stale));
                    list.push(job);
                }
                2 | 3 if running.is_some() => {
                    let job = running.take().unwrap();
                    let exit = event == 3;
                    assert_eq!(
                        s.update(if exit { Event::Exit } else { Event::Wait }, 3),
                        !list.is_empty()
                    );
                    s.detach(job.key, exit).unwrap();
                    assert_eq!(s.detach(job.key, exit), Err(Fault::Stale));
                    if exit {
                        finished += 1;
                    } else {
                        waiting.push(job)
                    }
                }
                4 if !list.is_empty() => {
                    let idx = r % list.len();
                    let mut j = list.remove(idx);
                    let old = s.version;
                    j.rank = (r % 10) as u8;
                    assert_eq!(s.change(j.key, j.rank, old), Ok(false));
                    assert_eq!(s.change(j.key, 0, old), Err(Fault::Stale));
                    if policy == 0 {
                        list.push(j)
                    } else {
                        list.insert(idx, j)
                    }
                }
                5 if running.is_some() => {
                    if !list.is_empty() {
                        quantum = (quantum + 1) % 3;
                    }
                    assert_eq!(s.update(Event::Tick, 3), quantum == 0 && !list.is_empty());
                }
                _ => {
                    assert_eq!(s.update(Event::Yield, 3), !list.is_empty());
                    if list.is_empty() {
                        assert_eq!(s.pick(), None);
                    } else {
                        let next = list.remove(0);
                        assert_eq!(s.pick(), Some(next.key));
                        quantum = 0;
                        if let Some(mut old) = running.replace(next) {
                            seq += 1;
                            old.seq = seq;
                            list.push(old)
                        }
                    }
                }
            }
            events[event] += 1;
            if policy == 1 {
                list.sort_by_key(|j| (7 - j.rank.min(7), j.seq))
            }
            if policy == 2 {
                list.sort_by_key(|j| (j.deadline, j.seq))
            }
            assert_eq!(
                s.live(),
                list.len() + waiting.len() + usize::from(running.is_some())
            );
            assert_eq!(s.current, running.map(|j| j.key));
            assert_eq!(s.finished, finished);
            for (i, j) in list.iter().enumerate() {
                let item = s.at(i).unwrap();
                assert_eq!(
                    (item.key, item.rank, item.sequence, item.due),
                    (j.key, j.rank, j.seq, j.deadline as u64)
                );
            }
            assert_eq!(s.at(list.len()), None);
        }
        println!("model policy={policy} events={events:?} finished={finished}");
    }
    fn matrix<R: TaskRecord, C: Controller>() {
        run::<R, C, Fifo<Ring>>(0);
        run::<R, C, Fifo<Bitmap>>(1);
        run::<R, C, Edf>(2);
    }
    #[test]
    fn differential() {
        matrix::<Fixed, Ordered>();
        matrix::<Fixed, Tiered>();
        matrix::<Split, Ordered>();
        matrix::<Split, Tiered>();
    }
}

// Fault-injection adapters are test-only. The log is external to the copy
// transaction so an incorrect rollback cannot erase its own evidence.
#[cfg(test)]
mod rollback {
    use std::sync::Mutex;

    use ext_rt_api::*;

    use super::engine::{Engine, Fault};
    static LOG: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    fn log(v: &'static str) {
        LOG.lock().unwrap().push(v)
    }
    #[derive(Clone, Copy)]
    struct Record(ext_rt_fixed::Plugin);
    impl Module for Record {
        const EMPTY: Self = Self(ext_rt_fixed::Plugin::EMPTY);
    }
    impl TaskRecord for Record {
        fn init(&mut self, k: Key, r: u8) -> bool {
            log("init");
            r != 255 && self.0.init(k, r)
        }
        fn change(&mut self, k: Key, r: u8) {
            self.0.change(k, r)
        }
        fn rank(&self, k: Key) -> Option<u8> {
            self.0.rank(k)
        }
        fn finish(&mut self, k: Key) {
            log("finish");
            self.0.finish(k)
        }
    }
    #[derive(Clone, Copy)]
    struct Control(ext_rt_ordered::Plugin);
    impl Module for Control {
        const EMPTY: Self = Self(ext_rt_ordered::Plugin::EMPTY);
    }
    impl Controller for Control {
        fn plan(&mut self, k: Key, r: u8, step: Step) -> Command {
            log(match step {
                Step::Prepare => "prepare",
                Step::Publish => "publish",
                Step::Exit => "exit",
                Step::Abort => "abort",
                _ => "other",
            });
            self.0.plan(k, r, step)
        }
    }
    #[test]
    fn reverse_and_once() {
        let mut s = Engine::<Record, Control, ext_rt_edf::Plugin>::EMPTY;
        assert_eq!(s.reserve(255, 0, 1), Err(Fault::Denied));
        assert_eq!(s.live(), 0);
        let stale = s.reserve(3, 0, 1).unwrap();
        assert!(s.pick().is_none());
        s.abort(stale).unwrap();
        let real = s.reserve(3, 0, 1).unwrap();
        assert_ne!(stale.generation, real.generation);
        assert_eq!(s.enqueue(stale, false), Err(Fault::Stale));
        s.enqueue(real, false).unwrap();
        assert_eq!(s.pick(), Some(real));
        s.detach(real, true).unwrap();
        assert!(s.detach(real, true).is_err());
        assert_eq!((s.live(), s.finished), (0, 1));
        let entries = LOG.lock().unwrap();
        assert_eq!(
            &entries[..],
            &[
                "prepare", "init", "abort", "prepare", "init", "finish", "abort", "prepare",
                "init", "publish", "exit", "finish"
            ]
        );
        println!("rollback {entries:?}");
    }
    #[test]
    fn deadline_wrap_and_ties() {
        let mut s =
            Engine::<ext_rt_split::Plugin, ext_rt_ordered::Plugin, ext_rt_edf::Plugin>::EMPTY;
        let mut ids = Vec::new();
        for (rank, delay) in [(7, 12), (1, 2), (1, 2)] {
            let k = s.reserve(rank, u64::MAX - 5, delay).unwrap();
            s.enqueue(k, false).unwrap();
            ids.push(k);
        }
        for i in [1, 2, 0] {
            assert_eq!(s.pick(), Some(ids[i]));
            s.detach(ids[i], true).unwrap()
        }
        assert_eq!(s.live(), 0);
    }
}
