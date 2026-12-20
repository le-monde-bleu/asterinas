// SPDX-License-Identifier: MPL-2.0
//! Trusted adapter for a bounded external worker batch. No application
//! callback is invoked under the run queue or allocator lock.
use core::{
    alloc::Layout,
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

use ext_app::Plugin as App;
use ext_events::Plugin as Events;
use ext_memory::Plugin as Memory;
use ext_selector::Plugin as Selector;
use ext_service::Plugin as Service;
use ext_task::Plugin as Task;
use iot_api::*;
use iot_components::{Event, Policy};

use crate::{
    assembly::{Free, Pool},
    dispatch::{Dispatcher, Injector, Route, Routine},
    services,
};

include!("bindings.rs");

static ORDER: AtomicUsize = AtomicUsize::new(0);
static EXECUTED: AtomicUsize = AtomicUsize::new(0);
static FINALIZED: AtomicUsize = AtomicUsize::new(0);
static TICKS: AtomicUsize = AtomicUsize::new(0);

type Value = <Task as TaskAttribute>::Value;
pub(crate) struct Field(Option<Value>);
impl Default for Field {
    fn default() -> Self {
        Self(None)
    }
}
impl crate::recipe::OnDispatch for Field {
    fn dispatched(&self) {}
}

pub(crate) struct Guard(Option<Value>);
impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(value) = self.0.take() {
            Task::finish(value);
            FINALIZED.fetch_add(1, SeqCst);
        }
    }
}
pub(crate) struct Initialize;
impl crate::lifecycle::Init<Option<u8>> for Initialize {
    type Guard = Guard;
    fn init(&self, rank: &Option<u8>) -> Result<Guard, crate::lifecycle::Error> {
        use crate::lifecycle::Error;
        if ORDER.load(SeqCst) == 0 {
            return Ok(Guard(None));
        }
        Task::init(rank.ok_or(Error::Invalid)?)
            .map(|value| Guard(Some(value)))
            .map_err(|_| Error::Invalid)
    }
}
impl Guard {
    pub(crate) fn field(&self) -> Field {
        Field(self.0)
    }
}
impl Field {
    pub(crate) fn value(&self) -> Option<Value> {
        self.0
    }
}

// Only invoke the selector on the worker thread before publication. Compile
// its ordering to a bounded rank table and dispatch only live ready tickets.
fn plan() -> usize {
    let mut ranks = [3u8, 1, 2];
    let mut order = 0;
    for n in (1..=3).rev() {
        let i = Selector::pick(&ranks[..n])
            .filter(|&i| i < n)
            .unwrap_or_else(|| {
                ostd::early_println!("EXT REJECT selector");
                0
            });
        order |= n << (2 * ranks[i]);
        ranks.copy_within(i + 1..n, i);
    }
    order
}

pub(crate) struct Dispatch;
impl Policy<u8> for Dispatch {
    fn request(event: Event, cur: &u8, new: &u8) -> bool {
        if BUILTIN_HOOKS || ORDER.load(SeqCst) == 0 {
            return Builtin::request(event, cur, new);
        }
        match event {
            Event::Spawn => false,
            Event::Wake => Hooks::PREEMPT_HIGHER && new > cur,
            Event::Tick => {
                let quantum = usize::from(Hooks::QUANTUM);
                quantum != 0 && (TICKS.fetch_add(1, SeqCst) + 1).is_multiple_of(quantum)
            }
        }
    }
    fn pick(ready: &[u8], exit: bool) -> Option<usize> {
        let order = ORDER.load(SeqCst);
        if order == 0 {
            return Builtin::pick(ready, exit);
        }
        let mut best = None;
        let mut score = 0;
        for (i, &rank) in ready.iter().enumerate() {
            let value = if rank <= 3 {
                (order >> (2 * rank)) & 3
            } else {
                0
            };
            if best.is_none() || value > score {
                score = value;
                best = Some(i);
            }
        }
        best
    }
}

impl FreeRegions for Free {
    fn fits(&self, offset: usize, layout: Layout) -> bool {
        Free::fits(self, offset, layout)
    }
}
struct Map;
struct Check;
struct RequestValue(u32);
impl Routine<()> for RequestValue {
    type Output = Result<u32, Denied>;
    fn serve(self, _: ()) -> Self::Output {
        Service::call(self.0)
    }
}
impl Route<(), RequestValue> for Map {
    const ID: u16 = 42;
}
impl Injector for Check {
    fn enter(&self, id: u16) {
        Service::enter(id)
    }
    fn leave(&self, id: u16) {
        Service::leave(id)
    }
}

// Only a borrowed trait object crosses the boundary. No task, pool, raw
// device or network handle is exposed. A service failure releases its block.
struct Context {
    pool: Pool,
    values: [u32; 4],
    used: usize,
}
impl EventContext for Context {
    fn task_label(&self) -> u32 {
        Task::label(crate::scheduler::external_value())
    }
    fn ticks(&self) -> usize {
        crate::now()
    }
    fn service(&mut self, value: u32) -> Result<u32, Denied> {
        let layout = Layout::from_size_align(16, 16).unwrap();
        let view = self.pool.view();
        let offset = Memory::propose(&view, layout).ok_or(Denied)?;
        let block = self
            .pool
            .commit(layout, view.propose(offset))
            .map_err(|_| Denied)?;
        let result = (|| {
            let buf = self.pool.bytes(&block).map_err(|_| Denied)?;
            buf[..4].copy_from_slice(&value.to_le_bytes());
            let input = u32::from_le_bytes(buf[..4].try_into().unwrap());
            Dispatcher(Map, Check)
                .dispatch((), 42, RequestValue(input))
                .map_err(|_| Denied)?
        })();
        assert!(self.pool.release(block).is_ok());
        ostd::early_println!("EXT SERVICE offset={} ok={}", offset, result.is_ok());
        result
    }
    fn publish(&mut self, value: u32) -> Result<(), Denied> {
        if !Events::accept(self.used, self.values.len()) {
            return Err(Denied);
        }
        let dst = self.values.get_mut(self.used).ok_or(Denied)?;
        *dst = value;
        self.used += 1;
        Ok(())
    }
    fn sample(&self) -> Result<u32, Denied> {
        if SENSOR { Ok(10) } else { Err(Denied) }
    }
}
impl ThreadContext for Context {
    fn yield_now(&self) {
        services::yield_now();
    }
}

fn worker(rank: u8) {
    EXECUTED
        .try_update(SeqCst, SeqCst, |old| Some(old * 10 + usize::from(rank)))
        .unwrap();
    if rank != 1 {
        return;
    }
    let mut ctx = Context {
        pool: Pool::new().unwrap(),
        values: [0; 4],
        used: 0,
    };
    let header = ctx
        .pool
        .commit(
            Layout::from_size_align(16, 16).unwrap(),
            ctx.pool.view().propose(0),
        )
        .unwrap();
    if !SENSOR {
        assert!(ctx.sample().is_err());
        ostd::early_println!("EXT REJECT sensor");
    }
    ostd::early_println!("EXT LABEL {}", ctx.task_label());
    execute(&mut ctx);
    assert!(ctx.pool.release(header).is_ok());
    ostd::early_println!("EXT OUTPUT {:?}", &ctx.values[..ctx.used]);
}

pub(super) fn run() {
    const {
        assert!(matches!(Hooks::QUANTUM, 0 | 1 | 3));
    }
    const {
        assert!(size_of::<Value>() <= 64);
    }
    const {
        assert!(
            Memory::MAX
                == if cfg!(feature = "heap-small") {
                    256
                } else {
                    2048
                }
        );
        assert!(Memory::OLDEST_FIRST == cfg!(feature = "heap-spread"));
        assert!(Memory::KEEP_ONE == cfg!(feature = "heap-cache"));
    }
    let order = plan();
    ORDER.store(order, SeqCst);
    let guard = ostd::task::disable_preempt();
    let mut started = 0;
    for rank in [3, 1, 2] {
        match services::spawn(rank, move || worker(rank)) {
            Ok(()) => started += 1,
            Err(_) => ostd::early_println!("EXT REJECT init rank={}", rank),
        }
    }
    drop(guard);
    while FINALIZED.load(SeqCst) < started {
        services::yield_now();
    }
    ORDER.store(0, SeqCst);
    ostd::early_println!(
        "EXT ORDER {} finalized={} tag={} quantum={}",
        EXECUTED.load(SeqCst),
        FINALIZED.load(SeqCst),
        size_of::<Value>(),
        Hooks::QUANTUM
    );
}
