// SPDX-License-Identifier: MPL-2.0
// Appended to the P13 module declarations in a disposable build tree.
#[ostd::main]
fn main() {
    ostd::early_println!("M0 ENTRY");
    if LEVEL == 0 {
        done();
    } else {
        assert_eq!(ostd::cpu::num_cpus(), 1);
        scheduler::install();
        services::spawn(0u8, run).unwrap();
    }
}
fn run() {
    timer::register_callback_on_cpu(services::tick);
    ostd::task::scheduler::enable_preemption_on_cpu();
    while now() == 0 {
        core::hint::spin_loop();
    }
    if LEVEL >= 2 {
        <recipe::Image as recipe::SystemRecipe>::start();
    }
    done();
}
fn done() {
    #[cfg(feature = "heap-check")]
    heap::report();
    ostd::early_println!("M0 DONE level={} ticks={}", LEVEL, now());
    poweroff(ExitCode::Success);
}
