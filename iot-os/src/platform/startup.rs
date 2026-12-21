// SPDX-License-Identifier: MPL-2.0
//! The platform supplies trusted operations, never client callbacks.
pub(crate) fn launch(
    cpus: usize,
    install: impl FnOnce(),
    root: impl FnOnce() -> Result<(), ()>,
) -> Result<(), ()> {
    if cpus != 1 {
        return Err(());
    }
    install();
    root()
}

pub(crate) fn clock(register: impl FnOnce(), enable: impl FnOnce()) {
    register();
    enable();
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn reject_before_effects() {
        for n in [0, 2] {
            assert!(launch(n, || panic!(), || panic!()).is_err());
        }
    }

    #[test]
    fn root_failure_propagates_after_install() {
        let ready = Cell::new(false);
        assert!(
            launch(
                1,
                || ready.set(true),
                || {
                    assert!(ready.get());
                    Err(())
                }
            )
            .is_err()
        );
    }

    #[test]
    fn start_and_arm_in_order() {
        let stage = Cell::new(0);
        launch(
            1,
            || stage.set(1),
            || {
                assert_eq!(stage.get(), 1);
                clock(
                    || stage.set(2),
                    || {
                        assert_eq!(stage.get(), 2);
                        stage.set(3);
                    },
                );
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(stage.get(), 3);
    }
}
