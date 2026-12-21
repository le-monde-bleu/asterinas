// SPDX-License-Identifier: MPL-2.0

// Only the generated image selects implementations. The kernel retains the
// bounds, handles and resource commits. Both policies support migration.
pub(super) trait SystemRecipe {
    #[cfg(target_os = "none")]
    fn start();
    const PRODUCT: bool = false;
    const SERVICE: bool = true;
    const PUBLISH: bool = true;
    const CLOCK: bool = true;
    const LABEL: bool = true;
    const SPAWN: bool = true;
    #[cfg(feature = "runtime")]
    type Source: crate::framework::SampleSource;
    #[cfg(feature = "runtime")]
    type Task: iot_api::TaskInitializer + iot_api::TaskFinalizer;
    #[cfg(feature = "runtime")]
    type Selector: iot_api::Select<u8>;
    #[cfg(feature = "runtime")]
    type Hooks: iot_api::SchedulerEventHandler;
    #[cfg(feature = "runtime")]
    type Routine: iot_api::ServiceRoutine;
    #[cfg(feature = "runtime")]
    type Injector: iot_api::ServiceInjector;
    #[cfg(feature = "runtime")]
    type Map: iot_api::EventHandler;
    #[cfg(feature = "runtime")]
    type Admission: iot_api::AdmissionPolicy;
    #[cfg(all(feature = "runtime", not(feature = "mem-pool")))]
    type Pool: iot_api::Placement;
    #[cfg(feature = "runtime")]
    const SENSOR: bool;
    type Extra: OnDispatch;
    type Store<const N: usize>: crate::assembly::queues::QueueStore<N>;
    type Fifo: iot_components::Policy<u8>;
    type Priority: iot_components::Policy<u8>;
    #[cfg(feature = "slice")]
    type Sliced: iot_components::Policy<u8>;
    #[cfg(all(feature = "gateway", not(any(feature = "buddy",feature = "mem-pool"))))]
    type Placement: iot_api::Placement;
    #[cfg(any(feature = "monitor", feature = "actuator"))]
    type Service: Default + iot_api::Stage<iot_api::Message, Output = u16>;
    #[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
    type Classes: iot_api::SlabLimit;
    #[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
    type Order: iot_api::PartialOrder;
    #[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
    type Retention: iot_api::Reclaim;
}

include!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/target/iot-profile.rs"
));

pub(super) type Extra = <Image as SystemRecipe>::Extra;
pub(super) type ReadyStore<const N: usize> = <Image as SystemRecipe>::Store<N>;
pub(super) type Fifo = <Image as SystemRecipe>::Fifo;
pub(super) type Priority = <Image as SystemRecipe>::Priority;
#[cfg(feature = "slice")]
pub(super) type Sliced = <Image as SystemRecipe>::Sliced;
#[cfg(all(feature = "gateway", not(any(feature = "buddy",feature = "mem-pool"))))]
pub(super) type Placement = <Image as SystemRecipe>::Placement;
#[cfg(any(feature = "monitor", feature = "actuator"))]
pub(super) type Service = <Image as SystemRecipe>::Service;
#[cfg(any(feature = "monitor", feature = "actuator"))]
pub(super) type Wire = iot_components::Decode<0x4657>;
#[cfg(any(feature = "heap-pages", feature = "heap-slab"))]
pub(super) type GlobalHeap = crate::heap::Heap<
    <Image as SystemRecipe>::Classes,
    <Image as SystemRecipe>::Order,
    <Image as SystemRecipe>::Retention,
>;
