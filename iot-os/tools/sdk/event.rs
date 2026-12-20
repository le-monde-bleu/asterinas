// SPDX-License-Identifier: MPL-2.0
fn execute(ctx: &mut Context) {
    let mut app = App::default();
    app.init(ctx);
    let mut events = crate::extension_registry::Registry::<_, u32, (), 1>::new((app, ctx));
    events
        .register(0, |(app, ctx), v| app.handle(v, *ctx))
        .unwrap();
    let original = events
        .replace(0, |(app, ctx), v| app.handle(Events::map(v), *ctx))
        .unwrap();
    for v in [4, 6] {
        events.invoke(0, v).unwrap();
    }
    events.replace(0, original).unwrap();
    events.remove(0).unwrap();
    ostd::early_println!("EXT MODEL event");
}
