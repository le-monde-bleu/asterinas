// SPDX-License-Identifier: MPL-2.0

//! Fixed EmulationController request profile. Each worker owns one mailbox.
use core::{
    alloc::Layout,
    sync::atomic::{AtomicUsize, Ordering::SeqCst},
};

use crate::platform::sync::{SpinLock, WaitQueue};
#[cfg(not(any(feature = "buddy", feature = "mem-pool")))]
use iot_api::Placement;

#[cfg(not(any(feature = "buddy", feature = "mem-pool")))]
use crate::assembly::{Block, Free, Pool};
#[cfg(feature = "buddy")]
use crate::buddy::{Block, Pool};
use crate::serial;
const WORKERS: usize = if cfg!(feature = "single") { 1 } else { 3 };

static FRAMES: SpinLock<Option<Pool>> = SpinLock::new(None);
#[cfg(not(any(feature = "buddy", feature = "mem-pool")))]
impl iot_api::FreeRegions for Free {
    fn fits(&self, offset: usize, layout: Layout) -> bool {
        Free::fits(self, offset, layout)
    }
}

#[cfg(feature = "mem-pool")]
use crate::arena::Block;
#[cfg(feature = "mem-pool")]
type Pool = crate::arena::Arena<crate::recipe::PoolBackend>;
#[cfg(any(feature = "buddy", feature = "mem-pool"))]
fn stage(frame: [u8; 32]) -> (Block, usize) {
    let mut guard = FRAMES.lock();
    let pool = guard.as_mut().unwrap();
    let (block, offset) = pool.allocate(Layout::new::<[u8; 32]>()).unwrap();
    pool.bytes(&block).unwrap().copy_from_slice(&frame);
    (block, offset)
}

#[cfg(not(any(feature = "buddy", feature = "mem-pool")))]
fn stage(frame: [u8; 32]) -> (Block, usize) {
    let layout = Layout::new::<[u8; 32]>();
    let snapshot = FRAMES.lock().as_ref().unwrap().view();
    let offset =
        crate::recipe::Placement::propose(&snapshot, layout).expect("at most three live frames");
    let mut guard = FRAMES.lock();
    let pool = guard.as_mut().unwrap();
    let block = pool.commit(layout, snapshot.propose(offset)).unwrap();
    pool.bytes(&block).unwrap().copy_from_slice(&frame);
    (block, offset)
}

struct Worker {
    input: SpinLock<Option<Block>>,
    output: SpinLock<Option<Option<[u8; 4]>>>,
    available: WaitQueue,
    done: WaitQueue,
    jobs: AtomicUsize,
}

static POOL: [Worker; WORKERS] = [const {
    Worker {
        input: SpinLock::new(None),
        output: SpinLock::new(None),
        available: WaitQueue::new(),
        done: WaitQueue::new(),
        jobs: AtomicUsize::new(0),
    }
}; WORKERS];

impl Worker {
    fn run(&self) {
        loop {
            let block = self.available.wait_until(|| self.input.lock().take());
            let frame: [u8; 32] = {
                let mut guard = FRAMES.lock();
                let pool = guard.as_mut().unwrap();
                let bytes = pool.bytes(&block).unwrap().try_into().unwrap();
                pool.release(block).unwrap();
                bytes
            };
            let payload = crate::services::decode(&frame);
            self.jobs.fetch_add(1, SeqCst);
            *self.output.lock() = Some(payload);
            self.done.wake_one();
        }
    }
    fn collect(&self, port: &mut serial::Port) {
        match self.done.wait_until(|| self.output.lock().take()) {
            None => port.reply(b"bad"),
            Some(bytes) => {
                let reply: [u8; 54] =
                    iot_api::Stage::apply(&mut crate::recipe::GatewayCodec::default(), bytes);
                port.reply(&reply);
            }
        }
    }
}

pub(super) fn run(mut port: serial::Port, context: crate::contract::Thread) {
    crate::contract::blocking(context);
    *FRAMES.lock() = Some(Pool::new().unwrap());
    for (i, w) in POOL.iter().enumerate() {
        crate::services::spawn((i + 1) as u8, move || w.run()).unwrap();
    }
    crate::services::yield_now();
    crate::platform::early_println!("IOT READY gateway");
    let mut first_offset = None;
    let (mut busy, mut wakes, mut peak) = (0, 0, 0);
    loop {
        let n = usize::from(port.read::<1>()[0]);
        if n == 0 {
            break;
        }
        if n > WORKERS {
            busy += 1;
            port.reply(b"busy");
            continue;
        }
        // Admit a complete batch before allowing a worker to preempt.
        let mut frames = [[0; 32]; WORKERS];
        for frame in &mut frames[..n] {
            *frame = port.read();
        }
        let guard = crate::platform::disable_preempt();
        for (w, frame) in POOL[..n].iter().zip(frames) {
            let (block, offset) = stage(frame);
            first_offset.get_or_insert(offset);
            *w.input.lock() = Some(block);
            wakes += usize::from(w.available.wake_one());
        }
        peak = peak.max(n);
        drop(guard);
        for w in &POOL[..n] {
            w.collect(&mut port);
        }
    }
    assert!(FRAMES
        .lock()
        .as_ref()
        .unwrap()
        .view()
        .fits(0, Layout::new::<[u8; 256]>()));
    if let Some(first) = first_offset {
        crate::platform::early_println!("IOT PLACEMENT first={}", first);
    }
    crate::platform::early_println!("IOT FRAMES free=256");
    for (i, w) in POOL.iter().enumerate() {
        crate::platform::early_println!("IOT WORKER {} {}", i, w.jobs.load(SeqCst));
    }
    crate::platform::early_println!("IOT POOL peak={} busy={} wakes={}", peak, busy, wakes);
}
