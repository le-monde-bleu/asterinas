// SPDX-License-Identifier: MPL-2.0

//! Polled IPv4 sockets over the guest's VirtIO network device.

extern crate alloc;

use alloc::sync::Arc;
use core::time::Duration;

pub use aster_bigtcp::wire::{IpEndpoint, Ipv4Address, Ipv4Cidr};
use aster_bigtcp::{
    errors::udp::SendError,
    ext::Ext,
    iface::{BindPortConfig, Iface, InterfaceFlags, InterfaceName},
    socket::{ReceiveBehavior, UdpSocket},
};
#[cfg(feature = "background-net")]
use aster_event_wait::{ProbeMode, scan_ready};
use aster_virtio_net_iface::VirtioNet;
use spin::Once;

#[cfg(feature = "background-net")]
mod background;
#[cfg(feature = "tcp")]
pub mod tcp;

#[cfg(feature = "background-net")]
use background::{BackgroundPoll as PollMode, ReadinessNotifier as SocketActivity};
#[cfg(feature = "background-net")]
pub use background::{ReadinessNotifier, ReadinessSource};

#[cfg(not(feature = "background-net"))]
#[derive(Clone, Default)]
struct SocketActivity;

#[cfg(not(feature = "background-net"))]
impl aster_bigtcp::socket::SocketEventObserver for SocketActivity {
    fn on_events(&self, _: aster_bigtcp::socket::SocketEvents) {}
}

/// An error configuring a UDP socket or transferring a datagram.
#[derive(Debug)]
pub enum UdpError {
    NoDevice,
    InterfaceConfigured,
    BindFailed,
    SendFailed,
    ReceiveBufferTooSmall,
}

struct NetworkInterface {
    address: Ipv4Cidr,
    gateway: Ipv4Address,
    iface: Arc<dyn Iface<PolledNetwork>>,
}

static NETWORK: Once<NetworkInterface> = Once::new();

impl NetworkInterface {
    fn configure(address: Ipv4Cidr, gateway: Ipv4Address) -> Result<&'static Self, InterfaceError> {
        let device = VirtioNet::find().ok_or(InterfaceError::NoDevice)?;
        let network = NETWORK.call_once(|| {
            let iface = device.into_iface::<PolledNetwork>(
                address,
                gateway,
                InterfaceName::from_str_truncated("eth0"),
                PollMode::new(),
                InterfaceFlags::UP | InterfaceFlags::RUNNING | InterfaceFlags::BROADCAST,
            );
            #[cfg(feature = "background-net")]
            iface.sched_poll().start(iface.clone());
            NetworkInterface {
                address,
                gateway,
                iface,
            }
        });
        if address != network.address || gateway != network.gateway {
            return Err(InterfaceError::AlreadyConfigured);
        }
        Ok(network)
    }
}

enum InterfaceError {
    NoDevice,
    AlreadyConfigured,
}

/// A UDP socket on the shared LibOS IPv4 interface.
pub struct UdpIpv4 {
    socket: UdpSocket<PolledNetwork>,
    local: IpEndpoint,
    iface: Arc<dyn Iface<PolledNetwork>>,
    activity: SocketActivity,
}

impl UdpIpv4 {
    /// Configures the VirtIO Ethernet interface and binds a UDP port on it.
    ///
    /// Subsequent sockets share the interface and must use the same IPv4 configuration.
    /// The interface stays configured if binding the port fails.
    pub fn bind(address: Ipv4Cidr, gateway: Ipv4Address, port: u16) -> Result<Self, UdpError> {
        Self::bind_with_reuse(address, gateway, port, false)
    }

    /// Binds a UDP port and optionally allows other reusable sockets to share it.
    pub fn bind_with_reuse(
        address: Ipv4Cidr,
        gateway: Ipv4Address,
        port: u16,
        reuse: bool,
    ) -> Result<Self, UdpError> {
        let network =
            NetworkInterface::configure(address, gateway).map_err(|error| match error {
                InterfaceError::NoDevice => UdpError::NoDevice,
                InterfaceError::AlreadyConfigured => UdpError::InterfaceConfigured,
            })?;
        let iface = network.iface.clone();
        let endpoint = IpEndpoint::new(address.address().into(), port);
        let bound = iface
            .bind_udp(BindPortConfig::new(endpoint, reuse))
            .map_err(|_| UdpError::BindFailed)?;
        let local = bound.endpoint();
        let activity: SocketActivity = Default::default();
        let socket =
            UdpSocket::new_bind(bound, activity.clone()).map_err(|_| UdpError::BindFailed)?;
        Ok(Self {
            socket,
            local,
            iface,
            activity,
        })
    }

    /// Returns the actual bound endpoint, including an allocated ephemeral port.
    pub fn local_endpoint(&self) -> IpEndpoint {
        self.local
    }

    /// Selects a peer to receive from, or restores reception from any peer.
    pub fn set_peer(&self, peer: Option<IpEndpoint>) {
        self.socket.set_peer(peer);
    }

    /// Returns the selected peer.
    pub fn peer(&self) -> Option<IpEndpoint> {
        self.socket.peer()
    }

    /// Returns the receive and send payload capacities, in bytes.
    pub fn buffer_sizes(&self) -> (usize, usize) {
        self.socket.raw_with(|socket| {
            (
                socket.payload_recv_capacity(),
                socket.payload_send_capacity(),
            )
        })
    }

    /// Returns whether the socket can receive and send, respectively.
    pub fn readiness(&self) -> (bool, bool) {
        self.socket
            .raw_with(|socket| (socket.can_recv(), socket.can_send()))
    }

    /// Returns a notifier for changes to the socket's readiness.
    #[cfg(feature = "background-net")]
    pub fn readiness_source(&self) -> ReadinessSource {
        self.activity.source()
    }

    /// Processes incoming and queued outgoing packets.
    ///
    /// With background polling enabled, this requests a poll and yields the caller.
    pub fn poll(&mut self) {
        poll_interface(&self.iface);
    }

    /// Queues a datagram for transmission on the next poll.
    /// With background polling enabled, this also wakes the polling task.
    pub fn send_to(&mut self, bytes: &[u8], peer: IpEndpoint) -> Result<(), UdpError> {
        if self.try_send_to(bytes, peer)? {
            Ok(())
        } else {
            Err(UdpError::SendFailed)
        }
    }

    /// Queues a datagram, returning false if the send queue has no space.
    pub fn try_send_to(&self, bytes: &[u8], peer: IpEndpoint) -> Result<bool, UdpError> {
        match self
            .socket
            .send(bytes.len(), peer, |buffer| buffer.copy_from_slice(bytes))
        {
            Ok(()) => {}
            Err(SendError::BufferFull) => return Ok(false),
            Err(_) => return Err(UdpError::SendFailed),
        }
        notify_background(&self.iface);
        Ok(true)
    }

    /// Consumes one datagram and passes its payload and peer to `receive`.
    pub fn receive<R>(&self, receive: impl FnOnce(&[u8], IpEndpoint) -> R) -> Option<R> {
        self.socket
            .recv(ReceiveBehavior::Recv, |bytes, meta| {
                receive(bytes, meta.endpoint)
            })
            .ok()
    }

    /// Returns cumulative device notifications, callback polls, background
    /// polls, and receive-budget exhaustion counts, in that order.
    #[cfg(feature = "net-poll-metrics")]
    pub fn poll_metrics(&self) -> [u64; 4] {
        self.iface.sched_poll().metrics()
    }

    /// Receives a datagram if one is ready.
    ///
    /// An oversized datagram is discarded and reported as an error.
    pub fn recv_from(&self, buffer: &mut [u8]) -> Result<Option<(usize, IpEndpoint)>, UdpError> {
        self.receive(|bytes, peer| {
            let destination = buffer
                .get_mut(..bytes.len())
                .ok_or(UdpError::ReceiveBufferTooSmall)?;
            destination.copy_from_slice(bytes);
            Ok((bytes.len(), peer))
        })
        .transpose()
    }

    /// Receives a datagram by a [LibOS monotonic deadline](crate::time::monotonic).
    /// A timeout returns `None` and socket errors are returned immediately.
    /// Call this from a task context that may block.
    pub fn recv_from_until(
        &mut self,
        buffer: &mut [u8],
        deadline: Duration,
    ) -> Result<Option<(usize, IpEndpoint)>, UdpError> {
        wait_for_io(&self.iface, &self.activity, deadline, || {
            self.recv_from(buffer).transpose()
        })
        .transpose()
    }

    /// Waits until any socket can receive a datagram or the deadline expires.
    ///
    /// Use [the LibOS monotonic clock](crate::time::monotonic) for the absolute deadline.
    /// Each result indicates whether the corresponding socket was readable
    /// when checked. It does not consume datagrams or reserve them for the
    /// caller. A timeout returns all false. Call from a task that may block.
    #[cfg(feature = "background-net")]
    pub fn wait_readable_until<const N: usize>(
        sockets: [&Self; N],
        deadline: Duration,
    ) -> [bool; N] {
        let Some(first) = sockets.first() else {
            return [false; N];
        };
        let activities = sockets.iter().map(|socket| &socket.activity);
        first
            .iface
            .sched_poll()
            .wait_until_many(activities, deadline, || {
                let mut readable = [false; N];
                let count = scan_ready(N, ProbeMode::Query, |index, _| {
                    let ready = sockets[index].socket.raw_with(|socket| socket.can_recv());
                    readable[index] = ready;
                    ready
                });
                (count != 0).then_some(readable)
            })
            .unwrap_or([false; N])
    }
}

enum PolledNetwork {}

impl Ext for PolledNetwork {
    fn monotonic_time() -> Duration {
        crate::time::monotonic()
    }

    type ScheduleNextPoll = PollMode;
    type TcpEventObserver = SocketActivity;
    type UdpEventObserver = SocketActivity;
}

fn notify_background(_iface: &Arc<dyn Iface<PolledNetwork>>) {
    #[cfg(feature = "background-net")]
    _iface.sched_poll().notify();
}

fn poll_interface(iface: &Arc<dyn Iface<PolledNetwork>>) {
    #[cfg(feature = "background-net")]
    {
        notify_background(iface);
        // LibOS uses OSTD's default scheduler. Halting the CPU does not hand
        // control to a runnable task under this cooperative scheduling policy.
        ostd::task::Task::yield_now();
    }
    #[cfg(not(feature = "background-net"))]
    iface.poll();
}

fn wait_for_io<T>(
    iface: &Arc<dyn Iface<PolledNetwork>>,
    _activity: &SocketActivity,
    deadline: Duration,
    mut operation: impl FnMut() -> Option<T>,
) -> Option<T> {
    #[cfg(feature = "background-net")]
    {
        iface
            .sched_poll()
            .wait_until(_activity, deadline, &mut operation)
    }
    #[cfg(not(feature = "background-net"))]
    {
        while crate::time::monotonic() < deadline {
            iface.poll();
            if let Some(result) = operation() {
                return Some(result);
            }
            ostd::task::halt_cpu();
        }
        None
    }
}

#[cfg(not(feature = "background-net"))]
struct PollMode;

#[cfg(not(feature = "background-net"))]
impl PollMode {
    const fn new() -> Self {
        Self
    }
}

#[cfg(not(feature = "background-net"))]
impl aster_bigtcp::iface::ScheduleNextPoll for PollMode {
    fn schedule_next_poll(&self, _ms: Option<u64>) {}
}
