// SPDX-License-Identifier: MPL-2.0
#![no_std]
#![forbid(unsafe_code)]

//! Static composition over immutable inputs. No queue or device authority.
use core::{alloc::Layout, marker::PhantomData};

use iot_api::{Device, FreeRegions, Message, Placement, Rank, Request, Select, Stage};

#[path = "../../../components/execution/policies/events.rs"]
mod events;
#[path = "../../../components/scheduling/policies/selector.rs"]
mod selector;
pub use selector::{Highest, Oldest};

include!("../../../components/scheduling/policies/schedule.rs");
include!("../../../components/memory/policies/scan.rs");
include!("../../../components/service/policies/pipeline.rs");
/// Standard implementations share the public client contracts.
pub struct Standard;
include!("../../../components/memory/policies/heap.rs");
include!("../../../components/task/policies/lifecycle.rs");
include!("../../../components/scheduling/policies/events.rs");
include!("../../../components/service/policies/routine.rs");
include!("../../../components/network/policies/admission.rs");
