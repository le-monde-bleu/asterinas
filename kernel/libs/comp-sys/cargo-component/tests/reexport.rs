// Licensed under the Apache License, Version 2.0 or the MIT License.
// Copyright (C) 2023-2024 Ant Group.

//! This test checks that if cargo-component can control reexported entry points.

mod test_utils;

#[test]
fn reexport() {
    let stderr = test_utils::run_audit("reexport_test", false);
    assert!(!stderr.contains("access controlled entry point is disallowed"));
    assert!(!stderr.contains("component-requirement"));

    let report = test_utils::run_audit("reexport_test", true);
    assert!(!report.contains("access controlled entry point is disallowed"));
    assert!(report.contains("component-requirement\tbaz\tfoo::Provider::<u32>::get"));
    assert!(!report.contains("component-requirement\tbaz\tfoo::Provider::<u64>::get"));
    assert_eq!(
        report
            .matches("component-requirement\tbaz\tfoo::public_entry")
            .count(),
        1
    );
    assert_eq!(
        report
            .matches("component-requirement\tbaz\tfoo::f1")
            .count(),
        1
    );
}
