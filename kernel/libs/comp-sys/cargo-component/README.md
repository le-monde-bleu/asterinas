## Overview

`cargo-component` is a host-side Cargo subcommand that audits Asterinas
component-level access-control policies.
It invokes `cargo check` and analyzes MIR to verify accesses to items marked
with `#[component_access_control::controlled]` against `Components.toml`.

## Installation

From this directory, install the tool and its compiler driver together:

```shell
cargo install --path .
```

This installs `cargo-component` and `component-driver` in Cargo's binary
directory, normally `$HOME/.cargo/bin`.

## Usage

Run the command from a project directory that contains `Components.toml`:

```shell
cargo component audit
```

`cargo component` and `cargo component check` are accepted aliases for the
same audit operation.

The audited project uses the repository root `rust-toolchain.toml`.

Set `ASTER_COMPONENT_REPORT_REQUIREMENTS=1` to report direct calls to
cross-crate controlled items in the analyzed MIR. Use a fresh target directory
so that Cargo runs the analyzer for each crate:

```shell
ASTER_COMPONENT_REPORT_REQUIREMENTS=1 CARGO_TARGET_DIR="$(mktemp -d)" cargo component audit
```

Each tab-separated report row contains `component-requirement`, the consumer
crate and the qualified provider item. Repeated calls within a consumer
produce one row. The existing whitelist audit runs with either setting.
To report additional public entry points, add qualified Rust paths to the
top-level `requirement_entry_points` array in `Components.toml`. These entries
affect the requirement report and preserve the existing access policy.
Inlined calls, indirect calls and runtime resource conditions require
separate evidence.

## Known limitations

This tool uses rustc private APIs, which is highly unstable. So if the rust
toolchain is updated, the tool may need updates too.
