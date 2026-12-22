// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]
pub const N: usize = 8;
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub slot: u8,
    pub generation: u64,
}
impl Key {
    pub fn i(self) -> usize {
        self.slot as usize
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Job {
    pub key: Key,
    pub rank: u8,
    pub due: u64,
    pub sequence: u64,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Event {
    Spawn,
    Wake,
    Wait,
    Yield,
    Exit,
    Tick,
    Change,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Prepare,
    Publish,
    Block,
    Wake,
    Exit,
    Abort,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Reserve,
    Admit,
    Park,
    Resume,
    Release,
    Deny,
}
pub trait Module: Copy + Send + 'static {
    const EMPTY: Self;
}
pub trait TaskRecord: Module {
    fn init(&mut self, key: Key, rank: u8) -> bool;
    fn rank(&self, key: Key) -> Option<u8>;
    fn change(&mut self, key: Key, rank: u8);
    fn finish(&mut self, key: Key);
}
pub trait Controller: Module {
    fn plan(&mut self, key: Key, rank: u8, step: Step) -> Command;
}
pub trait ReadyQueue: Module {
    fn insert(&mut self, job: Job) -> bool;
    fn remove(&mut self, key: Key) -> Option<Job>;
    fn at(&self, index: usize) -> Option<Job>;
    fn rebuild(&mut self, valid: &[Job]) -> bool {
        let mut next = Self::EMPTY;
        for &job in valid {
            if !next.insert(job) {
                return false;
            }
        }
        *self = next;
        true
    }
}
/// Only bounded, synchronous operations on a private copy. No handles.
pub trait Scheduler: Module {
    fn event(&mut self, event: Event, subject: Job, running: Option<Job>) -> bool;
    fn at(&self, index: usize) -> Option<Job>;
    fn take(&mut self, key: Key) -> Option<Job>;
    fn requeue(&mut self, running: Job);
    fn tick(&mut self, quantum: u8) -> bool;
}
