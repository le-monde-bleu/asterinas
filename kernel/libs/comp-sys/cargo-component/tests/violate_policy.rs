// Licensed under the Apache License, Version 2.0 or the MIT License.
// Copyright (C) 2023-2024 Ant Group.

//! This test checks that if controlled resource not in whitelist is visited, cargo-component will
//! report warning message.

mod test_utils;

#[test]
fn violate_policy() {
    let stderr = test_utils::run_audit("violate_policy_test", true);
    assert!(stderr.contains("access controlled entry point is disallowed"));
    assert!(stderr.contains("access foo3::foo_add in bar3"));
    assert!(stderr.contains("access foo3::FOO_ITEM in bar3"));
    assert!(stderr.contains("component-requirement\tbar3\tfoo3::foo_add"));
    assert!(!stderr.contains("component-requirement\tbar3\tfoo3::FOO_ITEM"));
}
