// SPDX-License-Identifier: MPL-2.0
use iot_api::{EventApplication, EventContext};

#[derive(Default)]
pub struct Plugin {
    history: [u32; 3],
    received: usize,
}

impl EventApplication for Plugin {
    fn init(&mut self, ctx: &mut dyn EventContext) {
        // The application has no service or task metadata grant.
        assert!(ctx.service(0).is_err());
        assert_eq!(ctx.task_label(), 0);
    }

    fn handle(&mut self, _: u32, ctx: &mut dyn EventContext) {
        self.history[self.received % 3] = ctx.sample().unwrap();
        self.received += 1;
        let sum: u64 = self.history.iter().map(|&v| u64::from(v)).sum();
        ctx.publish((sum / self.received.min(3) as u64) as u32).unwrap();
    }
}
