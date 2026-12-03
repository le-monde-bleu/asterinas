// SPDX-License-Identifier: MPL-2.0

use std::collections::{BTreeMap, BTreeSet};

use super::apply_cargo_selection;
use crate::{
    arch::Arch,
    commands::util::cargo,
    config::scheme::{Boot, Build},
};

pub(super) fn validate(
    boot: &Boot,
    build: &Build,
    arch: Arch,
    rustflags: &str,
) -> Result<(), String> {
    // Resolve from the generated workspace with the flags used by the image build.
    let mut command = cargo();
    command.env_remove("RUSTUP_TOOLCHAIN");
    command.env("RUSTFLAGS", rustflags);
    command.args([
        "tree",
        "--prefix",
        "depth",
        "--format",
        "|{p}",
        "-e",
        "normal,no-proc-macro",
        "--color",
        "never",
    ]);
    apply_cargo_selection(&mut command, build, arch);
    let output = command.output().map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(format!(
            "Failed to resolve boot component dependencies: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let tree = String::from_utf8(output.stdout).map_err(|error| error.to_string())?;
    let required_names = boot
        .component_kcmd_args
        .iter()
        .flat_map(|rule| rule.components.iter().map(String::as_str))
        .collect();
    let paths = component_paths(&tree, &required_names)?;
    let mut arguments = Vec::new();
    for rule in &boot.component_kcmd_args {
        if rule.components.is_empty() {
            return Err(format!(
                "Missing components for boot argument rule `{}`",
                rule.argument
            ));
        }
        if let Some(origins) = rule
            .components
            .iter()
            .map(|name| paths.get(name.as_str()).map(String::as_str))
            .collect::<Option<Vec<_>>>()
        {
            arguments.push((rule.argument.as_str(), origins.join(", ")));
        }
    }
    boot.validate_kernel_command_line_with(&arguments)
}

fn component_paths<'a>(
    tree: &'a str,
    names: &BTreeSet<&str>,
) -> Result<BTreeMap<&'a str, String>, String> {
    let mut paths = BTreeMap::new();
    let mut parents = Vec::new();
    let invalid_tree = || "Unexpected Cargo dependency tree format".to_string();
    for line in tree.lines() {
        let (depth, package) = line.split_once('|').ok_or_else(invalid_tree)?;
        let depth = depth.parse::<usize>().map_err(|_| invalid_tree())?;
        if depth > parents.len() {
            return Err(invalid_tree());
        }
        let name = package
            .split_ascii_whitespace()
            .next()
            .ok_or_else(invalid_tree)?;
        parents.truncate(depth);
        parents.push(name);
        if names.contains(name) {
            paths.entry(name).or_insert_with(|| parents.join(" -> "));
        }
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::component_paths;

    #[test]
    fn records_selected_component_paths() {
        let tree = "0|entry v1\n1|virtio v1\n2|cmdline v1\n1|uart v1\n2|cmdline v1 (*)";
        let names = BTreeSet::from(["cmdline", "uart", "console"]);
        let paths = component_paths(tree, &names).unwrap();
        assert_eq!(paths["cmdline"], "entry -> virtio -> cmdline");
        assert_eq!(paths["uart"], "entry -> uart");
        assert!(!paths.contains_key("console"));
        assert!(component_paths("2|cmdline v1", &names).is_err());
    }
}
