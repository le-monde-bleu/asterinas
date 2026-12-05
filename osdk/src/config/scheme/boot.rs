// SPDX-License-Identifier: MPL-2.0

use clap::ValueEnum;

use std::path::PathBuf;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct BootScheme {
    /// Command line arguments for the guest kernel
    #[serde(default)]
    pub kcmd_args: Vec<String>,
    /// Kernel argument tokens that must be present before the init argument separator.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_kcmd_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub component_kcmd_args: Vec<ComponentKernelArgument>,
    /// Capabilities required by the application, matched against the target dependency tree.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_capabilities: Vec<CapabilityRequirement>,
    /// Command line arguments for the guest init process
    #[serde(default)]
    pub init_args: Vec<String>,
    /// The path of initramfs
    pub initramfs: Option<PathBuf>,
    /// The infrastructures used to boot the guest
    pub method: Option<BootMethod>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct ComponentKernelArgument {
    pub argument: String,
    pub components: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct CapabilityRequirement {
    pub capability: String,
    /// Alternative providers, each a Cargo package or `package/feature`.
    pub providers: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
pub enum BootMethod {
    /// Boot the kernel by making a rescue CD image.
    GrubRescueIso,
    /// Boot the kernel by making a Qcow2 image with Grub as the bootloader.
    GrubQcow2,
    /// Boot the kernel by supplying the kernel image directly to the VMM,
    /// without a GRUB boot device.
    #[default]
    VmmDirect,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Boot {
    pub kcmdline: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    required_kcmd_args: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) component_kcmd_args: Vec<ComponentKernelArgument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) required_capabilities: Vec<CapabilityRequirement>,
    pub initramfs: Option<PathBuf>,
    pub method: BootMethod,
}

impl BootScheme {
    pub fn inherit(&mut self, from: &Self) {
        self.kcmd_args = {
            let mut kcmd_args = from.kcmd_args.clone();
            kcmd_args.extend(self.kcmd_args.clone());
            kcmd_args
        };
        let mut required = from.required_kcmd_args.clone();
        required.append(&mut self.required_kcmd_args);
        self.required_kcmd_args = required;
        let mut component_kcmd_args = from.component_kcmd_args.clone();
        component_kcmd_args.append(&mut self.component_kcmd_args);
        self.component_kcmd_args = component_kcmd_args;
        let mut required_capabilities = from.required_capabilities.clone();
        required_capabilities.append(&mut self.required_capabilities);
        self.required_capabilities = required_capabilities;
        self.init_args = {
            let mut init_args = from.init_args.clone();
            init_args.extend(self.init_args.clone());
            init_args
        };
        if self.initramfs.is_none() {
            self.initramfs.clone_from(&from.initramfs);
        }
        if self.method.is_none() {
            self.method = from.method;
        }
    }

    pub fn finalize(self) -> Boot {
        let mut kcmdline = self.kcmd_args;
        kcmdline.push("--".to_owned());
        kcmdline.extend(self.init_args);
        Boot {
            kcmdline,
            required_kcmd_args: self.required_kcmd_args,
            component_kcmd_args: self.component_kcmd_args,
            required_capabilities: self.required_capabilities,
            initramfs: self.initramfs,
            method: self.method.unwrap_or(BootMethod::VmmDirect),
        }
    }
}

impl Boot {
    pub(crate) fn kernel_command_line(&self) -> String {
        self.kcmdline.join(" ")
    }

    /// Checks required tokens and the syntax allowed by the selected boot method.
    pub(crate) fn validate_kernel_command_line(&self) -> Result<(), String> {
        self.validate_kernel_command_line_with(&[])
    }

    pub(crate) fn validate_kernel_command_line_with(
        &self,
        inferred: &[(&str, String)],
    ) -> Result<(), String> {
        if self.required_kcmd_args.is_empty() && inferred.is_empty() {
            return Ok(());
        }

        let command_line = self.kernel_command_line();
        // GRUB parses the rendered line as a script before handing it to the guest.
        // Accept only literal words and separators when validating a GRUB command line.
        if self.method != BootMethod::VmmDirect
            && command_line.chars().any(|c| {
                matches!(
                    c,
                    '\'' | '"' | '\\' | '#' | '$' | ';' | '{' | '}' | '|' | '&' | '<' | '>'
                ) || (c.is_control() && c != '\t')
            })
        {
            return Err(
                "GRUB kernel command lines with required_kcmd_args must use literal words".into(),
            );
        }

        let kernel_arguments: Vec<_> = kernel_arguments(&command_line).collect();
        if let Some(required) = self
            .required_kcmd_args
            .iter()
            .find(|required| !kernel_arguments.contains(&required.as_str()))
        {
            return Err(format!("Missing required kernel argument `{required}`"));
        }
        if let Some((required, origin)) = inferred
            .iter()
            .find(|(required, _)| !kernel_arguments.contains(required))
        {
            return Err(format!(
                "Missing required kernel argument `{required}` ({origin})"
            ));
        }
        Ok(())
    }
}

fn kernel_arguments(command_line: &str) -> impl Iterator<Item = &str> {
    // Match the early parser in aster-cmdline. Its kernel tests and the OSDK
    // tests cover quoting, exact tokens, and the init argument separator.
    let mut in_quotes = false;
    command_line
        .split(move |c: char| {
            if c == '"' {
                in_quotes = !in_quotes;
            }
            c.is_ascii_whitespace() && !in_quotes
        })
        .map(|token| match token.strip_prefix('"') {
            Some(quoted) => quoted.strip_suffix('"').unwrap_or(quoted),
            None => token,
        })
        .take_while(|token| *token != "--")
        .filter(|token| !token.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{BootMethod, BootScheme};

    #[test]
    fn required_argument_must_be_a_kernel_token() {
        for (argument, present) in include!("boot_arg_test_cases.in") {
            let boot = BootScheme {
                kcmd_args: vec![argument.into()],
                required_kcmd_args: vec!["earlycon".into()],
                init_args: vec!["earlycon".into()],
                ..Default::default()
            }
            .finalize();
            let expected = if present {
                Ok(())
            } else {
                Err("Missing required kernel argument `earlycon`".into())
            };
            assert_eq!(
                boot.validate_kernel_command_line(),
                expected,
                "{argument:?}"
            );
        }
    }

    #[test]
    fn grub_required_arguments_cannot_be_changed_by_script_syntax() {
        for method in [BootMethod::GrubRescueIso, BootMethod::GrubQcow2] {
            for argument in ["# about earlycon", "'earlycon'", "earlycon; echo example"] {
                let mut scheme = BootScheme {
                    method: Some(method),
                    kcmd_args: vec![argument.into()],
                    required_kcmd_args: vec!["earlycon".into()],
                    ..Default::default()
                };
                assert!(
                    scheme
                        .clone()
                        .finalize()
                        .validate_kernel_command_line()
                        .is_err(),
                    "{argument:?}"
                );
                scheme.required_kcmd_args.clear();
                assert!(scheme.finalize().validate_kernel_command_line().is_ok());
            }
            let scheme = BootScheme {
                method: Some(method),
                kcmd_args: vec!["loglevel=info earlycon".into()],
                required_kcmd_args: vec!["earlycon".into()],
                ..Default::default()
            };
            assert_eq!(scheme.finalize().validate_kernel_command_line(), Ok(()));
        }
    }

    #[test]
    fn inherits_required_arguments_and_keeps_action_requirements() {
        let defaults = BootScheme {
            required_kcmd_args: vec!["earlycon".into()],
            ..Default::default()
        };
        let mut action = BootScheme {
            required_kcmd_args: vec!["console=ttyS0".into()],
            ..Default::default()
        };
        action.inherit(&defaults);
        assert_eq!(
            action.clone().finalize().validate_kernel_command_line(),
            Err("Missing required kernel argument `earlycon`".into())
        );
        action.kcmd_args.push("earlycon".into());
        assert_eq!(
            action.clone().finalize().validate_kernel_command_line(),
            Err("Missing required kernel argument `console=ttyS0`".into())
        );
        action.kcmd_args.push("console=ttyS0".into());
        assert_eq!(action.finalize().validate_kernel_command_line(), Ok(()));
    }
}
