// SPDX-License-Identifier: MPL-2.0

//! Polled IPv4 sockets over the guest's VirtIO network device.

extern crate alloc;

use alloc::sync::Arc;
use core::time::Duration;

pub use aster_bigtcp::wire::{IpEndpoint, Ipv4Address, Ipv4Cidr};
use aster_bigtcp::{
    device::{AnyNetworkDevice, WithDevice},
    ext::Ext,
    iface::{BindPortConfig, EtherIface, Iface, InterfaceFlags, InterfaceName},
    socket::{ReceiveBehavior, UdpSocket},
};
use aster_softirq::BottomHalfDisabled;
use aster_virtio::device::network::{DEVICE_NAME, device::NetworkDevice};
use ostd::sync::SpinLock;
use spin::Once;

#[cfg(feature = "background-net")]
mod background;
#[cfg(feature = "tcp")]
pub mod tcp;

#[cfg(feature = "background-net")]
use background::{BackgroundPoll as PollMode, SocketActivity};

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
        let device = aster_network::get_device(DEVICE_NAME).ok_or(InterfaceError::NoDevice)?;
        let network = NETWORK.call_once(|| {
            let mac = device.lock().mac_addr();
            let iface: Arc<dyn Iface<PolledNetwork>> = EtherIface::new(
                VirtioNet(device),
                mac,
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
    iface: Arc<dyn Iface<PolledNetwork>>,
    activity: SocketActivity,
}

impl UdpIpv4 {
    /// Configures the VirtIO Ethernet interface and binds a UDP port on it.
    ///
    /// Subsequent sockets share the interface and must use the same IPv4 configuration.
    /// The interface stays configured if binding the port fails.
    pub fn bind(address: Ipv4Cidr, gateway: Ipv4Address, port: u16) -> Result<Self, UdpError> {
        let network =
            NetworkInterface::configure(address, gateway).map_err(|error| match error {
                InterfaceError::NoDevice => UdpError::NoDevice,
                InterfaceError::AlreadyConfigured => UdpError::InterfaceConfigured,
            })?;
        let iface = network.iface.clone();
        let endpoint = IpEndpoint::new(address.address().into(), port);
        let bound = iface
            .bind_udp(BindPortConfig::new(endpoint, false))
            .map_err(|_| UdpError::BindFailed)?;
        let activity: SocketActivity = Default::default();
        let socket =
            UdpSocket::new_bind(bound, activity.clone()).map_err(|_| UdpError::BindFailed)?;
        Ok(Self {
            socket,
            iface,
            activity,
        })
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
        self.socket
            .send(bytes.len(), peer, |buffer| buffer.copy_from_slice(bytes))
            .map_err(|_| UdpError::SendFailed)?;
        notify_background(&self.iface);
        Ok(())
    }

    /// Receives a datagram if one is ready.
    ///
    /// An oversized datagram is discarded and reported as an error.
    pub fn recv_from(&self, buffer: &mut [u8]) -> Result<Option<(usize, IpEndpoint)>, UdpError> {
        self.socket
            .recv(ReceiveBehavior::Recv, |bytes, meta| {
                let destination = buffer
                    .get_mut(..bytes.len())
                    .ok_or(UdpError::ReceiveBufferTooSmall)?;
                destination.copy_from_slice(bytes);
                Ok((bytes.len(), meta.endpoint))
            })
            .ok()
            .transpose()
    }

    /// Receives a datagram by an absolute deadline measured from guest boot.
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
}

struct VirtioNet(Arc<SpinLock<dyn AnyNetworkDevice, BottomHalfDisabled>>);

impl WithDevice for VirtioNet {
    type Device = NetworkDevice;

    fn with<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&mut dyn AnyNetworkDevice) -> R,
    {
        f(&mut *self.0.lock())
    }
}

enum PolledNetwork {}

impl Ext for PolledNetwork {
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
        while ostd::timer::Jiffies::elapsed().as_duration() < deadline {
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
