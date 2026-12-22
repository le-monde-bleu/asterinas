// SPDX-License-Identifier: MPL-2.0
use iot_api::{ThreadApplication, ThreadContext};

pub struct Plugin;
impl ThreadApplication for Plugin {
    fn run(ctx: &mut dyn ThreadContext) {
        // Extra deployment grants alone do not extend the app view.
        assert!(ctx.sample().is_err());
        assert!(ctx.spawn(1, |_| panic!()).is_err());
        assert_eq!(ctx.ticks(), 0);
        for value in [5, 7] {
            let output = ctx.service(value).unwrap();
            ctx.publish(output).unwrap();
            ctx.yield_now();
        }
    }
}
