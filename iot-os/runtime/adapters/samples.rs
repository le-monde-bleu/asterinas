// SPDX-License-Identifier: MPL-2.0
use alloc::sync::Arc;

use ext_flow_api::*;
use iot_api::EventApplication;

use super::{Context, Image, Mapper, SystemRecipe};
use crate::{
    flow::{self, Caller, Channel, Inbox},
    recipe::Runner,
};

struct State<A> {
    app: A,
    ctx: Context,
}
impl<A: EventApplication> State<A> {
    fn handle(&mut self, v: u32) {
        #[cfg(feature = "m7-meter")]
        crate::meter::time(5, || self.dispatch(v));
        #[cfg(not(feature = "m7-meter"))]
        self.dispatch(v);
    }
    #[inline(always)]
    fn dispatch(&mut self, v: u32) {
        self.ctx.sensor.observe(v);
        self.app
            .handle(crate::framework::map::<Mapper>(v), &mut self.ctx);
    }
}
type Link = Arc<Channel<Option<u32>, Option<Context>>>;
enum Endpoint<A> {
    Inline(State<A>),
    Queued(Link),
}
struct Source<'a, A, const PERIOD: usize> {
    samples: core::slice::Iter<'a, u32>,
    values: Inbox<u32>,
    endpoint: Endpoint<A>,
    last: usize,
}
impl<A: EventApplication, const P: usize> Driver for Source<'_, A, P> {
    fn poll(&mut self) -> Result<Step> {
        if self.samples.len() == 0 {
            return Ok(Step::Stop);
        }
        if self.values.pending() > 0 {
            return Ok(Step::Flush);
        }
        while crate::now().wrapping_sub(self.last) < P {
            core::hint::spin_loop()
        }
        if !Image::SENSOR {
            return Err(Error::Permission);
        }
        let v = <<Image as SystemRecipe>::Source as crate::framework::SampleSource>::read(
            *self.samples.next().unwrap(),
        );
        Ok(Step::Accept(self.values.reserve(v)?))
    }
}
impl<A: EventApplication, const P: usize> Sink for Source<'_, A, P> {
    fn process(&mut self, t: u64, lane: usize) -> Result<()> {
        let value = self.values.consume(t, lane)?;
        let Request::Sample(sample) = flow::call(
            Caller::Sensor,
            flow::Context::Event,
            Image::SENSOR,
            READ.id,
            Request::Sample(value),
        )?
        else {
            return Err(Error::Signature);
        };
        match &mut self.endpoint {
            Endpoint::Inline(state) => state.handle(sample),
            Endpoint::Queued(link) => assert!(link.exchange(Some(sample)).is_none()),
        }
        // Measure from completion. Dispatch or a worker may span several ticks.
        self.last = crate::now();
        Ok(())
    }
}
pub(crate) fn events<A: EventApplication + 'static, const PERIOD: usize>(
    mut ctx: Context,
    inputs: &[u32],
) -> Context {
    let start = crate::platform::read_tsc();
    let endpoint = if Runner::WORKERS == 0 {
        let mut app = A::default();
        app.init(&mut ctx);
        Endpoint::Inline(State { app, ctx })
    } else {
        let link: Link = Arc::new(Channel::new());
        let worker = link.clone();
        crate::services::spawn(1, move || {
            let mut app = A::default();
            app.init(&mut ctx);
            let mut state = State { app, ctx };
            while let Some(v) = worker.take() {
                state.handle(v);
                worker.complete(None)
            }
            worker.complete(Some(state.ctx))
        })
        .unwrap();
        Endpoint::Queued(link)
    };
    let mut d = Source::<A, PERIOD> {
        samples: inputs.iter(),
        values: Inbox::new(),
        endpoint,
        last: crate::now(),
    };
    let mut e = flow::start::<Runner>();
    e.run(&mut d).unwrap();
    assert_eq!(
        (d.samples.len(), d.values.pending(), e.pending()),
        (0, 0, 0)
    );
    let result = match d.endpoint {
        Endpoint::Inline(s) => s.ctx,
        Endpoint::Queued(link) => link.exchange(None).unwrap(),
    };
    crate::platform::early_println!(
        "IOT EVENT count={} period={} counter={}",
        inputs.len(),
        PERIOD,
        crate::platform::read_tsc().wrapping_sub(start)
    );
    crate::platform::early_println!(
        "M6 workers={} pending=0 executor_bytes={}",
        usize::from(Runner::WORKERS > 0),
        size_of::<Runner>()
    );
    result
}
