pub(super) type GatewayCodec = iot_apps::Gateway;
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/runtime/core/policies/checked.rs"));
pub(super) struct Image;
impl SystemRecipe for Image {
    #[cfg(target_os="none")]
    fn start() { crate::workloads::launch() }
    type Extra = ();
    type Store<const N: usize> = crate::assembly::queues::Ring<N>;
    type Fifo = Schedule<Oldest, Defer, Defer, Defer, Oldest>;
    type Priority = Schedule<Highest, Defer, iot_components::Higher, iot_components::Higher, Highest>;
    type Placement = Checked<ext_memory::Plugin, iot_components::Scan<256, 16, false>>;
    type Classes = iot_components::SlabThrough<2048>;
    type Order = iot_components::RecentFirst;
    type Retention = iot_components::ReleaseEmpty;
}
const _: () = assert!(cfg!(target_arch = "aarch64"));
const _: () = assert!(!cfg!(feature = "actuator"), "profile mismatch: actuator");
const _: () = assert!(cfg!(feature = "assembled"), "profile mismatch: assembled");
const _: () = assert!(!cfg!(feature = "best-fit"), "profile mismatch: best-fit");
const _: () = assert!(!cfg!(feature = "buddy"), "profile mismatch: buddy");
const _: () = assert!(!cfg!(feature = "counted"), "profile mismatch: counted");
const _: () = assert!(!cfg!(feature = "dense"), "profile mismatch: dense");
const _: () = assert!(!cfg!(feature = "dual"), "profile mismatch: dual");
const _: () = assert!(!cfg!(feature = "exit-fifo"), "profile mismatch: exit-fifo");
const _: () = assert!(cfg!(feature = "gateway"), "profile mismatch: gateway");
const _: () = assert!(!cfg!(feature = "heap-cache"), "profile mismatch: heap-cache");
const _: () = assert!(!cfg!(feature = "heap-check"), "profile mismatch: heap-check");
const _: () = assert!(!cfg!(feature = "heap-pages"), "profile mismatch: heap-pages");
const _: () = assert!(cfg!(feature = "heap-slab"), "profile mismatch: heap-slab");
const _: () = assert!(!cfg!(feature = "heap-small"), "profile mismatch: heap-small");
const _: () = assert!(!cfg!(feature = "heap-spread"), "profile mismatch: heap-spread");
const _: () = assert!(!cfg!(feature = "levels"), "profile mismatch: levels");
const _: () = assert!(!cfg!(feature = "mixed"), "profile mismatch: mixed");
const _: () = assert!(!cfg!(feature = "monitor"), "profile mismatch: monitor");
const _: () = assert!(!cfg!(feature = "parity"), "profile mismatch: parity");
const _: () = assert!(!cfg!(feature = "passive"), "profile mismatch: passive");
const _: () = assert!(cfg!(feature = "priority"), "profile mismatch: priority");
const _: () = assert!(!cfg!(feature = "quantum3"), "profile mismatch: quantum3");
const _: () = assert!(!cfg!(feature = "reserved"), "profile mismatch: reserved");
const _: () = assert!(!cfg!(feature = "reverse"), "profile mismatch: reverse");
const _: () = assert!(cfg!(feature = "ring"), "profile mismatch: ring");
const _: () = assert!(!cfg!(feature = "runtime"), "profile mismatch: runtime");
const _: () = assert!(!cfg!(feature = "segmented"), "profile mismatch: segmented");
const _: () = assert!(!cfg!(feature = "single"), "profile mismatch: single");
const _: () = assert!(!cfg!(feature = "slice"), "profile mismatch: slice");
const _: () = assert!(!cfg!(feature = "thread-events"), "profile mismatch: thread-events");
const _: () = assert!(!cfg!(feature = "udp"), "profile mismatch: udp");
const _: () = assert!(!cfg!(feature = "wait-oldest"), "profile mismatch: wait-oldest");
const _: () = assert!(!cfg!(feature = "worst-fit"), "profile mismatch: worst-fit");
