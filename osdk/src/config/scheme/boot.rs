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
    /// Command line arguments for the guest init process
    #[serde(default)]
    pub init_args: Vec<String>,
    /// The path of initramfs
    pub initramfs: Option<PathBuf>,
    /// The infrastructures used to boot the guest
    pub method: Option<BootMethod>,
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
            initramfs: self.initramfs,
            method: self.method.unwrap_or(BootMethod::VmmDirect),
        }
    }
}

impl Boot {
    /// Returns the first required token missing from the rendered kernel command line.
    pub fn missing_kernel_argument(&self) -> Option<&str> {
        if self.required_kcmd_args.is_empty() {
            return None;
        }

        // Asterinas treats ASCII whitespace as a separator outside double quotes.
        // Single quotes and backslashes are literal characters in the guest parser.
        let command_line = self.kcmdline.join(" ");
        let mut in_quotes = false;
        let kernel_arguments: Vec<_> = command_line
            .split(|c: char| {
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
            .collect();

        self.required_kcmd_args
            .iter()
            .map(String::as_str)
            .find(|required| !kernel_arguments.contains(required))
    }
}

#[cfg(test)]
mod tests {
    use super::BootScheme;

    #[test]
    fn required_argument_must_be_a_kernel_token() {
        for (argument, missing) in [
            ("loglevel=info earlycon", None),
            ("\"earlycon\"", None),
            ("'earlycon'", Some("earlycon")),
            ("earlycon=ttyS0", Some("earlycon")),
            ("message=\"enable earlycon\"", Some("earlycon")),
            ("-- earlycon", Some("earlycon")),
        ] {
            let boot = BootScheme {
                kcmd_args: vec![argument.into()],
                required_kcmd_args: vec!["earlycon".into()],
                init_args: vec!["earlycon".into()],
                ..Default::default()
            }
            .finalize();
            assert_eq!(boot.missing_kernel_argument(), missing, "{argument:?}");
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
            action.clone().finalize().missing_kernel_argument(),
            Some("earlycon")
        );
        action.kcmd_args.push("earlycon".into());
        assert_eq!(
            action.clone().finalize().missing_kernel_argument(),
            Some("console=ttyS0")
        );
        action.kcmd_args.push("console=ttyS0".into());
        assert_eq!(action.finalize().missing_kernel_argument(), None);
    }
}
