# LibOS capabilities and contracts

An application selects its services through the public `aster-libos` features
and configures its guest through OSDK. Linux ABI images assemble
`aster-core` and their Linux interfaces. Both paths can use the shared
providers below. The `Components.toml` registry describes packages with
component initialization hooks. Shared libraries can also provide capabilities
that initialize through constructors at a call site.

## Selectable services

| Capability | Native application configuration | Linux ABI provider or consumer |
| --- | --- | --- |
| Console | `console` with a UART | Console and UART component crates |
| UDP over VirtIO | `net` with caller-driven polling | IP sockets and `aster-virtio-net-iface` |
| TCP over VirtIO | `tcp` with the UDP network dependencies | IP sockets and the same protocol stack |
| Background network polling | `background-net`, optionally `direct-net-poll` | Linux supplies its own polling tasks and callbacks |
| Multi-socket readiness | `UdpIpv4::wait_readable_until` with `background-net` | `poll` and `ppoll` use the shared scan |
| Embedded file bytes | `files::StaticFiles` | Applications may choose the shared library directly |
| Boot archive file bytes | `files` for scan or index, `files-tree` for directory lookup and offset reads | Read-only `bootarchive` mount, enabled by default |
| Volatile writable regular files | `ramfs` via `files::ramfs::RamFs`, no block device | Linux RAMFS/tmpfs via its VFS |
| Writable ext2 regular files | `ext2` with VirtIO block | Existing Linux VFS ext2 independently reads the same volume |
| Host-exported read-only regular files | `virtiofs` via `files::virtiofs::SharedRoot` | Linux virtiofs uses the same FUSE protocol and VirtIO filesystem transport through VFS |
| Raw disk I/O | `block` with VirtIO block | Linux block devices, partitions and file systems |
| Guest–host stream sockets | Linux ABI profile | `vsock` selects Linux socket, transport and VirtIO driver |
| Optional Linux ptrace policy | Linux ABI profile | `lsm-yama` selects Yama hooks and procfs controls |
| Confidential guest support | Linux ABI profile for a supported platform | `cvm_guest` supplies device and TSM facilities on x86_64 TDX |

Native TCP listeners can select receive and send queue capacities for incoming
connections through `TcpIpv4Listener::bind_with_buffers`. The default listener
and outgoing connections use the existing TCP capacities.

Linux process identity, credentials, capability checks, namespaces, resource
limits, POSIX signals, ELF loading, Unix sockets and Netlink are currently
provided by the Linux ABI. Linux mount namespaces, descriptor tables and page
cache still belong to that assembly. The remaining VFS adapters are in
`kernel/core/src/fs/fs_impls`, including ramfs, tmpfs, ext2, exfat, virtiofs,
overlayfs, procfs, sysfs, cgroupfs, configfs, devtmpfs and devpts. Ramfs and
tmpfs share a memory backend. Pseudo-filesystem support also serves internal
pipe, socket, namespace and descriptor objects.

## Shared providers

| Provider | Provides | Requires | Initialization stage | Initialization order | Boot arguments | Execution context | Ready when |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `aster-event-wait` | Scoped registration, retry and multi-source scan | Rust core and caller-supplied probes and wait operation | Call site | Register before probing and blocking | None | Probe and wait contexts determined by the caller | Wake target and sources are available |
| `aster-readonly-files` | Embedded lookup, archive scan and index, optional directory lookup and offset reads | Rust core, plus allocation and a raw `newc` archive for archive profiles | App setup or Linux mount | Acquire archive, parse and index, then construct the tree | None in the provider | Tree building allocates. Opened bytes are borrowed. | Source data is available and path rules have been checked |
| `aster-virtio-net-iface` | VirtIO interface construction and poll notification registration | VirtIO network device and protocol stack | After device components | Find device before interface creation and callback registration | Platform and application network setup | Device callbacks can run without sleeping | Interface and callback are installed |
| `aster-deadline-queue` | Register, cancel and pop deadlines | Caller supplies time and synchronization | Call site | Construct queue before accepting deadlines | None | Caller enforces synchronization | Clock and expiry dispatch are available |
| `aster-work-state` | Pending, reserve, release and claim operations | Rust core atomics | Call site | Construct state before publishing notifications | None | Atomic operations with no allocation or sleeping | Queue or worker is ready to consume work |
| `aster-virtio` block driver | Disk registration and a request worker | PCI or MMIO, DMA, block registry and runnable worker | Device setup, then task setup | Register the disk, start worker, then submit synchronous I/O | Device configured by QEMU | Submission may sleep. Interrupts publish completions. | Disk and worker are both ready |

## Native ext2 provider

| Provides | Requires | Initialization stage | Initialization order | Boot arguments | Execution context | Ready when |
| --- | --- | --- | --- | --- | --- | --- |
| Open, create, read, write, truncate, sync and remove ordinary files by absolute path (up to 2 GiB minus one byte in logical size; removal requires one link) | `aster-ext2`, `aster-block`, OSTD and a supported ext2 volume | Application entry | Start the block worker, find device, then mount | None in the provider | Exclusive mount in sleepable task context | Device accepts I/O and the volume is clean |

## Native virtiofs provider

| Provides | Requires | Initialization stage | Initialization order | Boot arguments | Execution context | Ready when |
| --- | --- | --- | --- | --- | --- | --- |
| Open, offset read and close of regular files via canonical relative paths. Path traversal requires directories and rejects symbolic links | `aster-fuse`, `aster-virtio/filesystem`, OSTD and a host export | Application setup | Find a matching device tag, acquire a shared FUSE session, then open files | The caller supplies a tag. The picoserve profile uses `aster-virtiofs` | Sleepable task context, including file close and drop | The daemon and device are connected and FUSE negotiation has completed |

## Linux-only choices

| Provider | Provides | Requires | Initialization stage | Initialization order | Boot arguments | Execution context | Ready when |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `aster-core/bootarchive` | Mountable directory view of the archive | Archive tree, VFS, anonymous device ID and `CAP_SYS_ADMIN` | Filesystem registration and mount | Register type, authorize mount, then build tree | Raw initramfs supplied by OSDK | Mount and file operations run in Linux task context | Valid archive and authorized mount |
| `aster-core/vsock` | Linux `AF_VSOCK` stream socket | Linux socket objects and `aster-virtio/vsock`, which uses BigTCP packet buffers | VirtIO probe, then network initialization | Find device before installing callbacks and opening transport | Guest CID supplied by QEMU | Socket calls run in task context. Completions use softirq. | VirtIO device and transport are registered |
| `aster-core/lsm-yama` | Optional ptrace policy and procfs control | LSM hooks, task credentials and process ancestry | LSM stack selection | Mandatory capability policy then optional policies | `lsm=` and `security=` | Linux task context checks under existing credential and ancestry rules | Yama is selected in the active stack |
| Linux capability policy | Mandatory capability and process-access checks | Credentials, user namespaces and LSM hooks | LSM stack selection | First in the active stack | Always active | Linux task authorization | Process credentials and namespace are present |

## What the checks establish

- The Cargo graph identifies linked dependencies and enabled features. OSDK
  resolves component-dependent boot arguments from that graph. Startup traces
  show which component callbacks ran in `Bootstrap` and `Kthread`.
- `cargo component audit` checks accesses to annotated providers against
  the whitelist. Its optional MIR report exposes direct call edges present in
  that analysis. Unannotated providers and dynamic calls require additional
  evidence. The repository's report fixture exercises controlled calls and
  re-exports.
- A guest test proves the behavior of a specific profile. Use
  `python3 kernel/libos/external_assembly_test.py` to boot a new external
  application with an embedded or archive-backed input, inspect its
  dependency graph and ELF, and verify how it handles an absent archive.
