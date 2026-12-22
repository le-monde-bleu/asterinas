// SPDX-License-Identifier: MPL-2.0
//! Trusted capability adapter for configurations with managed tasks. No application
//! callback is invoked under the run queue or allocator lock.
use core::{
    alloc::Layout,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
};

use crate::recipe::{Image, SystemRecipe};
type Task = <Image as SystemRecipe>::Task;
#[cfg(not(feature = "mem-pool"))]
type Memory = <Image as SystemRecipe>::Pool;
type Selector = <Image as SystemRecipe>::Selector;
type Hooks = <Image as SystemRecipe>::Hooks;
type Mapper = <Image as SystemRecipe>::Map;
type Admission = <Image as SystemRecipe>::Admission;
type Service = <Image as SystemRecipe>::Routine;
type Interceptor = <Image as SystemRecipe>::Injector;
use iot_api::*;
use iot_components::Event;

#[cfg(not(feature = "mem-pool"))]
use crate::assembly::Pool;
use crate::{
    assembly::Free,
    dispatch::{Dispatcher, Injector, Route, Routine},
    services,
};
#[cfg(feature = "mem-pool")]
type Pool = crate::arena::Arena<crate::recipe::PoolBackend>;
static ACTIVE: AtomicBool = AtomicBool::new(false);
static LIVE: AtomicUsize = AtomicUsize::new(0);
pub(crate) fn active() -> bool {
    ACTIVE.load(SeqCst)
}
static EXECUTED: AtomicUsize = AtomicUsize::new(0);
static FINALIZED: AtomicUsize = AtomicUsize::new(0);
static TICKS: AtomicUsize = AtomicUsize::new(0);

pub(crate) type Value = <Task as TaskAttribute>::Value;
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
            LIVE.fetch_sub(1, SeqCst);
            crate::scheduler::propose();
        }
    }
}
pub(crate) struct Initialize;
impl crate::lifecycle::Init<Option<u8>> for Initialize {
    type Guard = Guard;
    fn init(&self, rank: &Option<u8>) -> Result<Guard, crate::lifecycle::Error> {
        use crate::lifecycle::Error;
        if !active() {
            return Ok(Guard(None));
        }
        Task::init(rank.ok_or(Error::Invalid)?)
            .map(|value| {
                LIVE.fetch_add(1, SeqCst);
                Guard(Some(value))
            })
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

pub(crate) fn choose(ranks: &[u8]) -> usize {
    crate::framework::select::<Selector>(ranks).unwrap_or_else(|| {
        crate::platform::early_println!("EXT REJECT selector");
        0
    })
}
pub(crate) fn request(event: Event, cur: u8, new: u8) -> bool {
    matches!(event, Event::Wake) && Hooks::PREEMPT_HIGHER && new > cur
}
pub(crate) fn tick() -> bool {
    let q = usize::from(Hooks::QUANTUM);
    q != 0 && (TICKS.fetch_add(1, SeqCst) + 1).is_multiple_of(q)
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
        Interceptor::enter(id)
    }
    fn leave(&self, id: u16) {
        Interceptor::leave(id)
    }
}

// Only a borrowed trait object crosses the boundary. No task, pool, raw
// device or network handle is exposed. A service failure releases its block.
pub(crate) struct Context {
    pool: Pool,
    values: [u32; 4],
    used: usize,
    sensor: crate::framework::Sensor,
}
impl EventContext for Context {
    fn task_label(&self) -> u32 {
        if Image::LABEL {
            Task::label(crate::scheduler::current_value())
        } else {
            0
        }
    }
    fn ticks(&self) -> usize {
        if Image::CLOCK { crate::now() } else { 0 }
    }
    fn service(&mut self, value: u32) -> Result<u32, Denied> {
        if !Image::SERVICE {
            return Err(Denied);
        }
        let layout = Layout::from_size_align(16, 16).unwrap();
        #[cfg(feature = "mem-pool")]
        let (block, offset) = self.pool.allocate(layout).map_err(|_| Denied)?;
        #[cfg(not(feature = "mem-pool"))]
        let (block, offset) = {
            let view = self.pool.view();
            let offset = Memory::propose(&view, layout).ok_or(Denied)?;
            let block = self
                .pool
                .commit(layout, view.propose(offset))
                .map_err(|_| Denied)?;
            (block, offset)
        };
        let result = (|| {
            let buf = self.pool.bytes(&block).map_err(|_| Denied)?;
            buf[..4].copy_from_slice(&value.to_le_bytes());
            let input = u32::from_le_bytes(buf[..4].try_into().unwrap());
            #[cfg(feature = "flow")]
            let input = {
                use ext_flow_api::Request;

                use crate::flow::{Caller, Context, call};
                let id = crate::recipe::OPERATION;
                let request = if id == 95 {
                    Request::Scale(input)
                } else {
                    Request::Value(input)
                };
                let ctx = if cfg!(feature = "flow-event") {
                    Context::Event
                } else {
                    Context::Thread
                };
                match call(Caller::Application, ctx, Image::SERVICE, id, request)
                    .map_err(|_| Denied)?
                {
                    Request::Value(v) | Request::Scale(v) => v,
                    _ => return Err(Denied),
                }
            };
            #[cfg(feature = "flow")]
            {
                let id = u16::from(crate::recipe::OPERATION);
                Check.enter(id);
                let result = Service::call(input);
                Check.leave(id);
                result
            }
            #[cfg(not(feature = "flow"))]
            {
                Dispatcher(Map, Check)
                    .dispatch((), 42, RequestValue(input))
                    .map_err(|_| Denied)?
            }
        })();
        assert!(self.pool.release(block).is_ok());
        crate::platform::early_println!("EXT SERVICE offset={} ok={}", offset, result.is_ok());
        result
    }
    fn publish(&mut self, value: u32) -> Result<(), Denied> {
        if !Image::PUBLISH || !Admission::accept(self.used, self.values.len()) {
            return Err(Denied);
        }
        let dst = self.values.get_mut(self.used).ok_or(Denied)?;
        *dst = value;
        self.used += 1;
        Ok(())
    }
    fn sample(&self) -> Result<u32, Denied> {
        self.sensor.sample()
    }
}
impl ThreadContext for Context {
    fn yield_now(&self) {
        crate::scheduler::propose();
        services::yield_now();
    }
    fn spawn(&mut self, rank: u8, body: fn(&mut dyn ThreadContext)) -> Result<(), Denied> {
        if !Image::SPAWN {
            return Err(Denied);
        }
        spawn(rank, Job::Thread(body))
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Job {
    Idle,
    Thread(fn(&mut dyn ThreadContext)),
    #[cfg(feature = "flow-event")]
    Events(fn(Context, &[u32]) -> Context, &'static [u32]),
    #[cfg(not(feature = "flow-event"))]
    Events(fn(&mut Context, &[u32]), &'static [u32]),
}

#[cfg(feature = "flow-event")]
#[path = "samples.rs"]
mod samples;
#[cfg(feature = "flow-event")]
pub(crate) use samples::events;
#[cfg(not(feature = "flow-event"))]
pub(crate) fn events<A: EventApplication, const PERIOD: usize>(ctx: &mut Context, inputs: &[u32]) {
    let mut app = A::default();
    app.init(ctx);
    let mut events = crate::registry::Registry::<_, u32, (), 1>::new((app, ctx));
    events
        .register(0, |(app, ctx), v| app.handle(v, *ctx))
        .unwrap();
    let old = events
        .replace(0, |(app, ctx), v| {
            if PERIOD != 0 {
                ctx.sensor.observe(v);
            }
            app.handle(crate::framework::map::<Mapper>(v), *ctx)
        })
        .unwrap();
    let mut deadline = crate::now();
    let mut cost = 0u64;
    for &value in inputs {
        if PERIOD != 0 {
            while crate::now().wrapping_sub(deadline) < PERIOD {
                core::hint::spin_loop();
            }
            deadline = crate::now();
        }
        let start = crate::platform::read_tsc();
        let sample =
            <<Image as SystemRecipe>::Source as crate::framework::SampleSource>::read(value);
        events.invoke(0, sample).unwrap();
        cost = cost.wrapping_add(crate::platform::read_tsc().wrapping_sub(start));
    }
    if PERIOD != 0 {
        crate::platform::early_println!(
            "IOT EVENT count={} period={} counter={}",
            inputs.len(),
            PERIOD,
            cost
        );
    }
    events.replace(0, old).unwrap();
    events.remove(0).unwrap();
}

fn spawn(rank: u8, job: Job) -> Result<(), Denied> {
    services::spawn(rank, move || worker(rank, job)).map_err(|_| Denied)
}
fn worker(rank: u8, job: Job) {
    // The rank trace is diagnostic only. It never determines task identity.
    EXECUTED
        .try_update(SeqCst, SeqCst, |old| {
            Some(old.wrapping_mul(10).wrapping_add(rank.into()))
        })
        .unwrap();
    crate::platform::early_println!("EXT RUN rank={}", rank);
    if matches!(job, Job::Idle) {
        return;
    }
    let mut ctx = Context {
        pool: Pool::new().unwrap(),
        values: [0; 4],
        used: 0,
        sensor: crate::framework::Sensor::new(Image::SENSOR),
    };
    #[cfg(feature = "mem-pool")]
    let (header, _) = ctx
        .pool
        .allocate(Layout::from_size_align(16, 16).unwrap())
        .unwrap();
    #[cfg(not(feature = "mem-pool"))]
    let header = ctx
        .pool
        .commit(
            Layout::from_size_align(16, 16).unwrap(),
            ctx.pool.view().propose(0),
        )
        .unwrap();
    if !Image::SENSOR {
        assert!(ctx.sample().is_err());
        crate::platform::early_println!("EXT REJECT sensor");
    }
    crate::platform::early_println!("EXT LABEL {}", ctx.task_label());
    match job {
        Job::Idle => unreachable!(),
        Job::Thread(body) => {
            body(&mut ctx);
            crate::platform::early_println!("EXT MODEL thread");
        }
        Job::Events(body, inputs) => {
            #[cfg(feature = "flow-event")]
            {
                ctx = body(ctx, inputs);
            }
            #[cfg(not(feature = "flow-event"))]
            body(&mut ctx, inputs);
            crate::platform::early_println!("EXT MODEL event");
        }
    }
    assert!(ctx.pool.release(header).is_ok());
    crate::platform::early_println!("EXT OUTPUT {:?}", &ctx.values[..ctx.used]);
}

pub(crate) fn run(jobs: &[(u8, Job)]) {
    const {
        assert!(matches!(Hooks::QUANTUM, 0 | 1 | 3));
    }
    const {
        assert!(size_of::<Value>() <= 64);
    }
    #[cfg(not(feature = "mem-heap"))]
    const {
        assert!(matches!(<Image as SystemRecipe>::Classes::MAX, 256 | 2048));
        assert!(
            <Image as SystemRecipe>::Classes::MAX
                == if cfg!(feature = "heap-small") {
                    256
                } else {
                    2048
                }
        );
        assert!(<Image as SystemRecipe>::Order::OLDEST_FIRST == cfg!(feature = "heap-spread"));
        assert!(<Image as SystemRecipe>::Retention::KEEP_ONE == cfg!(feature = "heap-cache"));
    }
    ACTIVE.store(true, SeqCst);
    let guard = crate::platform::disable_preempt();
    for &(rank, job) in jobs {
        if spawn(rank, job).is_err() {
            crate::platform::early_println!("EXT REJECT init rank={}", rank);
        }
    }
    crate::scheduler::propose();
    drop(guard);
    while LIVE.load(SeqCst) != 0 {
        crate::scheduler::propose();
        services::yield_now();
    }
    ACTIVE.store(false, SeqCst);
    crate::platform::early_println!(
        "EXT ORDER {} finalized={} tag={} quantum={}",
        EXECUTED.load(SeqCst),
        FINALIZED.load(SeqCst),
        size_of::<Value>(),
        Hooks::QUANTUM
    );
}
