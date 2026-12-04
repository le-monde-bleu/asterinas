// Licensed under the Apache License, Version 2.0 or the MIT License.
// Copyright (C) 2023-2024 Ant Group.

#![expect(unused)]

use std::{
    path::PathBuf,
    process::{Command, Output},
    sync::LazyLock,
};

#[macro_export]
macro_rules! run_cargo_component_cmd {
    () => {{
        let file = file!();
        let path = std::path::PathBuf::from(file);
        let filename = path.file_name().unwrap().to_string_lossy();
        let test_name = format!("{}_test", filename.trim_end_matches(".rs"));
        test_utils::run_cargo_component(&test_name)
    }};
}

static CARGO_COMPONENT_PATH: LazyLock<PathBuf> =
    LazyLock::new(|| PathBuf::from(env!("CARGO_BIN_EXE_cargo-component")));

pub fn run_cargo_component(test_name: &str) -> String {
    let output = run_component(test_name, false);
    String::from_utf8_lossy(&output.stderr).into_owned()
}

pub fn run_audit(test_name: &str, report_requirements: bool) -> String {
    let output = run_component(test_name, report_requirements);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "component audit failed: {stderr}");
    stderr.into_owned()
}

fn run_component(test_name: &str, report_requirements: bool) -> Output {
    let root_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let target_dir = root_dir.join("target").join(test_name);
    let cwd = root_dir.join("tests").join(test_name);
    let output = cargo_clean(&cwd, &target_dir);
    assert!(output.status.success());

    let output = cargo_component(&cwd, &target_dir, report_requirements);
    println!("stderr: {}", String::from_utf8_lossy(&output.stderr));
    clean_after_test(&cwd, &target_dir);
    output
}

fn cargo_clean(cwd: &PathBuf, target_dir: &PathBuf) -> Output {
    Command::new("cargo")
        .arg("clean")
        .current_dir(cwd)
        .env("CARGO_TARGET_DIR", target_dir)
        .output()
        .unwrap()
}

fn cargo_component(cwd: &PathBuf, target_dir: &PathBuf, report_requirements: bool) -> Output {
    let report = if report_requirements { "1" } else { "0" };
    Command::new(&*CARGO_COMPONENT_PATH)
        .current_dir(cwd)
        .env("CARGO_INCREMENTAL", "0")
        .env("CARGO_TARGET_DIR", target_dir)
        .env("ASTER_COMPONENT_REPORT_REQUIREMENTS", report)
        .output()
        .unwrap()
}

fn clean_after_test(cwd: &PathBuf, target_dir: &PathBuf) {
    cargo_clean(cwd, target_dir);
    let cargo_lock = cwd.join("Cargo.lock");
    std::fs::remove_file(cargo_lock);
}
