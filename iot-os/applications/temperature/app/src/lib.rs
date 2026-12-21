// SPDX-License-Identifier: MPL-2.0
use iot_api::{EventApplication, EventContext};

#[derive(Default)]
pub struct Plugin {
    hot: bool,
    last: Option<usize>,
}

impl EventApplication for Plugin {
    fn init(&mut self, _: &mut dyn EventContext) {}
    fn handle(&mut self, event: u32, ctx: &mut dyn EventContext) {
        let at = ctx.ticks();
        if let Some(last) = self.last {
            assert!(at.wrapping_sub(last) >= 1);
        }
        self.last = Some(at);
        let sample = ctx.sample().unwrap();
        assert_eq!(event, sample);
        let status = match sample {
            101.. => 3,
            30.. if !self.hot => {
                self.hot = true;
                1
            }
            ..=28 if self.hot => {
                self.hot = false;
                2
            }
            _ => 0,
        };
        ctx.publish(1000 * status + sample).unwrap();
    }
}
