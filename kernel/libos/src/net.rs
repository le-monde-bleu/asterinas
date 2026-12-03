// SPDX-License-Identifier: MPL-2.0

//! Polled IPv4 sockets over the guest's VirtIO network device.

extern crate alloc;

use alloc::sync::Arc;

pub use aster_bigtcp::wire::{IpEndpoint, Ipv4Address, Ipv4Cidr};
use aster_bigtcp::{
    device::{AnyNetworkDevice, WithDevice},
    ext::Ext,
    iface::{BindPortConfig, EtherIface, Iface, InterfaceFlags, InterfaceName, ScheduleNextPoll},
    socket::{ReceiveBehavior, UdpSocket},
};
use aster_softirq::BottomHalfDisabled;
use aster_virtio::device::network::{DEVICE_NAME, device::NetworkDevice};
use ostd::sync::SpinLock;
use spin::Once;

#[cfg(feature = "tcp")]
pub mod tcp;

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
            let iface = EtherIface::new(
                VirtioNet(device),
                mac,
                address,
                gateway,
                InterfaceName::from_str_truncated("eth0"),
                ManualPoll,
                InterfaceFlags::UP | InterfaceFlags::RUNNING | InterfaceFlags::BROADCAST,
            );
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

/// A UDP socket with an application-owned polling loop.
pub struct UdpIpv4 {
    socket: UdpSocket<PolledNetwork>,
    iface: Arc<dyn Iface<PolledNetwork>>,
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
        let socket = UdpSocket::new_bind(bound, ()).map_err(|_| UdpError::BindFailed)?;
        Ok(Self { socket, iface })
    }

    /// Processes incoming and queued outgoing packets.
    pub fn poll(&mut self) {
        self.iface.poll();
    }

    /// Queues a datagram for transmission on the next poll.
    pub fn send_to(&mut self, bytes: &[u8], peer: IpEndpoint) -> Result<(), UdpError> {
        self.socket
            .send(bytes.len(), peer, |buffer| buffer.copy_from_slice(bytes))
            .map_err(|_| UdpError::SendFailed)
    }

    /// Receives a datagram if one is ready.
    ///
    /// An oversized datagram is discarded and reported as an error.
    pub fn recv_from(
        &mut self,
        buffer: &mut [u8],
    ) -> Result<Option<(usize, IpEndpoint)>, UdpError> {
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
    type ScheduleNextPoll = ManualPoll;
    type TcpEventObserver = ();
    type UdpEventObserver = ();
}

struct ManualPoll;

impl ScheduleNextPoll for ManualPoll {
    fn schedule_next_poll(&self, _ms: Option<u64>) {}
}
