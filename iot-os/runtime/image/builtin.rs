// SPDX-License-Identifier: MPL-2.0

#[cfg(feature = "gateway")]
pub(super) type GatewayCodec = iot_apps::Gateway;

#[cfg(feature = "passive")]
type OnWake = Defer;
#[cfg(not(feature = "passive"))]
type OnWake = iot_components::Higher;
#[cfg(feature = "exit-fifo")]
type AfterExit = Oldest;
#[cfg(not(feature = "exit-fifo"))]
type AfterExit = Highest;

pub(super) type Fifo = Schedule<Oldest, Defer, Defer, Defer, Oldest>;
pub(super) type Priority = Schedule<Highest, Defer, OnWake, OnWake, AfterExit>;
#[cfg(feature = "slice")]
pub(super) type Sliced = Schedule<Oldest, Defer, Defer, iot_components::Always, Oldest>;

#[cfg(feature = "counted")]
pub(super) type Extra = core::sync::atomic::AtomicUsize;
#[cfg(not(feature = "counted"))]
pub(super) type Extra = ();
#[cfg(feature = "best-fit")]
pub(super) type Placement = iot_components::Fit<256, 16, false>;
#[cfg(all(feature = "worst-fit", not(feature = "best-fit")))]
pub(super) type Placement = iot_components::Fit<256, 16, true>;
#[cfg(all(
    feature = "gateway",
    not(any(feature = "best-fit", feature = "worst-fit", feature = "buddy"))
))]
pub(super) type Placement = iot_components::Scan<256, 16, { cfg!(feature = "reverse") }>;

#[cfg(any(feature = "monitor", feature = "actuator"))]
pub(super) type Wire = iot_components::Decode<0x4657>;
#[cfg(all(feature = "monitor", not(feature = "actuator")))]
pub(super) type Service = iot_components::Then<
    iot_components::Route<{ 1 << 3 }>,
    iot_components::Handler<iot_apps::Monitor>,
>;
#[cfg(all(feature = "actuator", not(feature = "monitor")))]
pub(super) type Service = iot_components::Then<
    iot_components::Route<{ (1 << 4) | (1 << 5) | (1 << 6) }>,
    iot_components::Handler<iot_apps::Actuator>,
>;

#[cfg(not(feature = "ring"))]
pub(super) use crate::assembly::queues::Packed as ReadyStore;
#[cfg(feature = "ring")]
pub(super) use crate::assembly::queues::Ring as ReadyStore;

// Every allocation and its later deallocation use the same static plan.
#[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
mod memory {
    use iot_components::SlabThrough;

    #[cfg(feature = "heap-pages")]
    type Classes = SlabThrough<0>;
    #[cfg(all(not(feature = "heap-pages"), feature = "heap-small"))]
    type Classes = SlabThrough<256>;
    #[cfg(all(not(feature = "heap-pages"), not(feature = "heap-small")))]
    type Classes = SlabThrough<2048>;

    #[cfg(feature = "heap-spread")]
    type Order = iot_components::Rotate;
    #[cfg(not(feature = "heap-spread"))]
    type Order = iot_components::RecentFirst;
    #[cfg(feature = "heap-cache")]
    type Retention = iot_components::KeepOne;
    #[cfg(not(feature = "heap-cache"))]
    type Retention = iot_components::ReleaseEmpty;

    pub(crate) type GlobalHeap = crate::heap::Heap<Classes, Order, Retention>;
}
#[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
pub(super) use memory::GlobalHeap;
