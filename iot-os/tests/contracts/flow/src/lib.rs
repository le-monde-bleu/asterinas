// SPDX-License-Identifier: MPL-2.0
#![forbid(unsafe_code)]
#[cfg(test)]
#[path = "../../../../developer/m6/batch.rs"]
mod batch;
#[cfg(test)]
#[path = "../../../../runtime/core/gate.rs"]
mod gate;
#[cfg(test)]
mod tests {
    use std::collections::VecDeque;

    use ext_flow_api::*;
    use ext_flow_basic::Plugin as Basic;
    use ext_flow_dense::Plugin as Dense;
    use ext_flow_scaled::Plugin as Scaled;
    use ext_flow_sparse::Plugin as Sparse;

    use super::{batch, gate::*};

    fn seed(x: &mut u64) -> u64 {
        *x = x.wrapping_mul(6364136223846793005).wrapping_add(1);
        *x >> 17
    }
    fn routes<D: Dispatcher, S: Services>(scaled: bool, trace: u16) {
        assert!(matches!(D::build(&[MAP, MAP]), Err(Error::Duplicate)));
        for s in 1..=10 {
            let mut g = Gate::<D, S>::new().unwrap();
            let mut rng = s;
            let mut count = 0;
            for step in 0..10000 {
                let x = seed(&mut rng);
                let v = (x % 79) as u32;
                let (caller, ctx, grant, id, input, want) = match x % 10 {
                    0 => (
                        Caller::Sensor,
                        Context::Event,
                        true,
                        7,
                        Request::Sample(v),
                        Ok(Request::Sample(v)),
                    ),
                    1 => (
                        Caller::Application,
                        Context::Thread,
                        true,
                        42,
                        Request::Value(v),
                        if v == 13 {
                            Err(Error::Callback)
                        } else {
                            Ok(Request::Value(v + scaled as u32))
                        },
                    ),
                    2 => (
                        Caller::Application,
                        Context::Thread,
                        true,
                        95,
                        Request::Scale(v),
                        if !scaled {
                            Err(Error::Unknown)
                        } else if v == 13 {
                            Err(Error::Callback)
                        } else {
                            Ok(Request::Scale((v + 1) * 2))
                        },
                    ),
                    3 => (
                        Caller::Application,
                        Context::Event,
                        true,
                        95,
                        Request::Scale(v),
                        Err(if scaled {
                            Error::Context
                        } else {
                            Error::Unknown
                        }),
                    ),
                    4 => (
                        Caller::Sensor,
                        Context::Event,
                        false,
                        7,
                        Request::Sample(v),
                        Err(Error::Permission),
                    ),
                    5 => (
                        Caller::Application,
                        Context::Thread,
                        true,
                        42,
                        Request::Sample(v),
                        Err(Error::Signature),
                    ),
                    6 => (
                        Caller::Sensor,
                        Context::Event,
                        true,
                        42,
                        Request::Value(v),
                        Err(Error::Permission),
                    ),
                    7 => (
                        Caller::Sensor,
                        Context::Irq,
                        true,
                        7,
                        Request::Sample(v),
                        Err(Error::Context),
                    ),
                    8 => (
                        Caller::Application,
                        Context::Thread,
                        true,
                        111,
                        Request::Value(v),
                        Err(Error::Unknown),
                    ),
                    _ => (
                        Caller::Application,
                        Context::Thread,
                        true,
                        42,
                        Request::Value(65536),
                        Err(Error::Range),
                    ),
                };
                let got = g.invoke(caller, ctx, grant, id, input);
                assert_eq!(got, want, "seed={s} step={step}");
                if got.is_ok() {
                    count += 1;
                    assert_eq!(g.trace, trace)
                }
                assert_eq!(g.commits, count);
            }
        }
    }
    #[test]
    fn matrix() {
        routes::<Dense, Basic>(false, 1221);
        routes::<Dense, Scaled>(true, 1221);
        routes::<Sparse, Basic>(false, 2112);
        routes::<Sparse, Scaled>(true, 2112);
    }
    struct Bad<const MODE: u8>;
    impl<const M: u8> Dispatcher for Bad<M> {
        fn build(_: &[Route]) -> Result<Self> {
            Ok(Self)
        }
        fn dispatch(&self, _: u8, c: &mut dyn Chain) -> Result<()> {
            c.enter(1)?;
            c.enter(2)?;
            if M == 0 {
                return c.call(UDP);
            }
            c.call(MAP)?;
            if M == 1 {
                let _ = c.call(MAP);
            }
            if M == 2 {
                return Ok(());
            }
            if M == 3 {
                return Err(Error::Callback);
            }
            c.leave(2)?;
            c.leave(1)
        }
    }
    struct Missing;
    impl Services for Missing {
        const TABLE: &'static [Route] = &[SCALE];
        fn apply(r: Request) -> Result<Request> {
            Ok(r)
        }
    }
    #[test]
    fn reject_without_commit() {
        fn check<const N: u8>() {
            let mut g = Gate::<Bad<N>, Basic>::new().unwrap();
            assert!(
                g.invoke(
                    Caller::Application,
                    Context::Thread,
                    true,
                    42,
                    Request::Value(5)
                )
                .is_err()
            );
            assert_eq!(g.commits, 0)
        }
        check::<0>();
        check::<1>();
        check::<2>();
        check::<3>();
        assert!(matches!(
            Gate::<Sparse, Missing>::new(),
            Err(Error::Dependency)
        ));
    }
    struct Oracle {
        inbox: Inbox<u64>,
        queue: VecDeque<u64>,
        seen: usize,
        fail: bool,
    }
    impl Sink for Oracle {
        fn process(&mut self, t: u64, lane: usize) -> Result<()> {
            assert_eq!(lane, self.seen % 2);
            assert_eq!(
                self.inbox.consume(t, lane)?,
                self.queue.pop_front().unwrap()
            );
            self.seen += 1;
            assert_eq!(self.inbox.consume(t, lane), Err(Error::Stale));
            if self.fail {
                self.fail = false;
                return Err(Error::Callback);
            }
            Ok(())
        }
    }
    fn queues<E: Executor>() {
        for s in 1..=10 {
            let mut e = E::default();
            let mut rng = s;
            let mut sink = Oracle {
                inbox: Inbox::new(),
                queue: VecDeque::new(),
                seen: 0,
                fail: false,
            };
            assert_eq!(e.push(0), Err(Error::Closed));
            e.register(reject).unwrap();
            assert_eq!(e.register(deliver), Err(Error::Duplicate));
            let old = e.replace(deliver).unwrap();
            assert_eq!(old(&mut sink, 1, 0), Err(Error::Closed));
            for step in 0..10000 {
                let x = seed(&mut rng);
                if x % 5 == 0 {
                    let failed = x % 35 == 0 && !sink.queue.is_empty();
                    sink.fail = failed;
                    assert_eq!(
                        e.drain(&mut sink),
                        if failed { Err(Error::Callback) } else { Ok(()) }
                    );
                } else if sink.queue.len() == 4 {
                    assert_eq!(e.push(0), Err(Error::Full));
                    assert_eq!(sink.inbox.reserve(x), Err(Error::Full));
                } else {
                    let t = sink.inbox.reserve(x).unwrap();
                    assert_eq!(sink.inbox.consume(t + 1, 0), Err(Error::Stale));
                    assert_eq!(sink.inbox.consume(t, 2), Err(Error::Stale));
                    e.push(t).unwrap();
                    sink.queue.push_back(x);
                }
                assert_eq!(e.pending(), sink.queue.len(), "seed={s} step={step}");
                assert_eq!(sink.inbox.pending(), e.pending());
            }
            if sink.queue.is_empty() {
                e.push(sink.inbox.reserve(0).unwrap()).unwrap();
                sink.queue.push_back(0)
            }
            e.stop(&mut sink).unwrap();
            assert_eq!(e.push(1), Err(Error::Closed));
            assert_eq!(e.stop(&mut sink), Err(Error::Closed));
            assert_eq!(sink.inbox.pending(), 0);
        }
    }
    #[test]
    fn event() {
        queues::<ext_flow_event::Plugin>()
    }
    #[test]
    fn workers() {
        queues::<ext_flow_workers::Plugin>()
    }
    #[test]
    fn external() {
        queues::<batch::Plugin>()
    }
}
