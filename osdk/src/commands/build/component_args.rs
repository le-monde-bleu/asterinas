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
        "|{p}|{f}",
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
        .chain(boot.required_capabilities.iter().flat_map(|rule| {
            rule.providers.iter().flat_map(|provider| {
                [
                    provider.as_str(),
                    provider.split_once('/').map_or(provider, |(pkg, _)| pkg),
                ]
            })
        }))
        .collect();
    let (root, paths) = component_paths(&tree, &required_names)?;
    validate_capabilities(boot, root, &paths)?;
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

fn validate_capabilities(
    boot: &Boot,
    root: &str,
    paths: &BTreeMap<String, String>,
) -> Result<(), String> {
    for rule in &boot.required_capabilities {
        if rule.capability.trim().is_empty()
            || rule.providers.is_empty()
            || rule.providers.iter().any(|provider| {
                provider
                    .split('/')
                    .any(|part| part.is_empty() || part.contains(char::is_whitespace))
                    || provider.matches('/').count() > 1
            })
        {
            return Err(format!(
                "Invalid provider list for capability `{}`",
                rule.capability
            ));
        }
        if let Some((provider, path)) = rule
            .providers
            .iter()
            .find_map(|provider| paths.get(provider.as_str()).map(|path| (provider, path)))
        {
            info!(
                "Capability `{}` resolved by `{provider}` through {path}",
                rule.capability
            );
            continue;
        }
        let candidates = rule
            .providers
            .iter()
            .map(|provider| {
                if let Some((package, feature)) = provider.split_once('/')
                    && let Some(path) = paths.get(package)
                {
                    format!("`{provider}` ({path} lacks feature `{feature}`)")
                } else {
                    format!("`{provider}`")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "Missing capability `{}` for `{root}`; expected a target dependency providing one of {candidates}",
            rule.capability
        ));
    }
    Ok(())
}

fn component_paths<'a>(
    tree: &'a str,
    names: &BTreeSet<&str>,
) -> Result<(&'a str, BTreeMap<String, String>), String> {
    let mut paths = BTreeMap::new();
    let mut parents = Vec::new();
    let invalid_tree = || "Unexpected Cargo dependency tree format".to_string();
    let mut root = None;
    for line in tree.lines() {
        let (depth, package_and_features) = line.split_once('|').ok_or_else(invalid_tree)?;
        let (package, features) = package_and_features
            .rsplit_once('|')
            .ok_or_else(invalid_tree)?;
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
        if depth == 0 {
            root.get_or_insert(name);
        }
        if names.contains(name) {
            paths
                .entry(name.to_owned())
                .or_insert_with(|| parents.join(" -> "));
        }
        let features = features.strip_suffix(" (*)").unwrap_or(features);
        for feature in features.split(',').filter(|feature| !feature.is_empty()) {
            let key = format!("{name}/{feature}");
            if names.contains(key.as_str()) {
                paths.entry(key).or_insert_with(|| parents.join(" -> "));
            }
        }
    }
    Ok((root.ok_or_else(invalid_tree)?, paths))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use crate::config::scheme::{Boot, CapabilityRequirement};

    use super::{component_paths, validate_capabilities};

    #[test]
    fn records_selected_component_paths() {
        let tree = "0|entry v1|\n1|virtio v1|block\n2|cmdline v1|\n1|uart v1|\n2|cmdline v1| (*)";
        let names = BTreeSet::from(["cmdline", "uart", "console"]);
        let (root, paths) = component_paths(tree, &names).unwrap();
        assert_eq!(root, "entry");
        assert_eq!(paths["cmdline"], "entry -> virtio -> cmdline");
        assert_eq!(paths["uart"], "entry -> uart");
        assert!(!paths.contains_key("console"));
        assert!(component_paths("2|cmdline v1|", &names).is_err());
    }

    #[test]
    fn checks_capability_against_selected_target_features() {
        let tree = "0|storage-app v1|\n1|aster-libos v1|block,ext2\n2|aster-ext2 v1|";
        let names = BTreeSet::from([
            "aster-libos",
            "aster-libos/ext2",
            "aster-libos/net",
            "aster-ramfs",
            "aster-ext2",
        ]);
        let (root, paths) = component_paths(tree, &names).unwrap();
        assert_eq!(paths["aster-libos/ext2"], "storage-app -> aster-libos");

        let mut boot = Boot::default();
        boot.required_capabilities.push(CapabilityRequirement {
            capability: "writable-files".into(),
            providers: vec!["aster-ramfs".into(), "aster-ext2".into()],
        });
        assert_eq!(validate_capabilities(&boot, root, &paths), Ok(()));
        boot.required_capabilities.push(CapabilityRequirement {
            capability: "ip-network".into(),
            providers: vec!["aster-libos/net".into()],
        });
        assert!(
            validate_capabilities(&boot, root, &paths)
                .unwrap_err()
                .contains("`aster-libos/net` (storage-app -> aster-libos lacks feature `net`)")
        );
    }
}
