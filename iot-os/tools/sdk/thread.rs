// SPDX-License-Identifier: MPL-2.0
fn execute(ctx: &mut Context) {
    App::run(ctx);
    ostd::early_println!("EXT MODEL thread");
}
