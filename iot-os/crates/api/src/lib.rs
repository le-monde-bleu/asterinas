// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Value-only messages and read-only policy inputs. No authority is exported.
use core::alloc::Layout;

include!("../../../contracts/app/values.rs");
include!("../../../contracts/policy/selection.rs");
include!("../../../contracts/app/context.rs");
include!("../../../contracts/policy/hooks.rs");
include!("../../../contracts/app/datagram.rs");
