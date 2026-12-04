// SPDX-License-Identifier: MPL-2.0

//! Connects the registered VirtIO network device to an Ethernet interface.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

use alloc::sync::Arc;

use aster_bigtcp::{
    device::{AnyNetworkDevice, WithDevice},
    ext::Ext,
    iface::{EtherIface, Iface, InterfaceFlags, InterfaceName},
    wire::{Ipv4Address, Ipv4Cidr},
};
use aster_softirq::BottomHalfDisabled;
use aster_virtio::device::network::{DEVICE_NAME, device::NetworkDevice};
use ostd::sync::SpinLock;

/// A handle to the guest's registered VirtIO network device.
pub struct VirtioNet(Arc<SpinLock<dyn AnyNetworkDevice, BottomHalfDisabled>>);

impl VirtioNet {
    /// Looks up the device after the network registry and VirtIO driver initialize.
    pub fn find() -> Option<Self> {
        aster_network::get_device(DEVICE_NAME).map(Self)
    }

    /// Creates an interface with address and polling policy supplied by the caller.
    pub fn into_iface<E: Ext + 'static>(
        self,
        address: Ipv4Cidr,
        gateway: Ipv4Address,
        name: InterfaceName,
        scheduler: E::ScheduleNextPoll,
        flags: InterfaceFlags,
    ) -> Arc<dyn Iface<E>> {
        let mac = self.0.lock().mac_addr();
        EtherIface::new(self, mac, address, gateway, name, scheduler, flags)
    }
}

impl WithDevice for VirtioNet {
    type Device = NetworkDevice;

    fn with<F, R>(&self, f: F) -> R
    where
        F: FnOnce(&mut dyn AnyNetworkDevice) -> R,
    {
        f(&mut *self.0.lock())
    }
}

/// Registers a callback for packet reception and transmission completion.
///
/// Call after the device is registered. The caller owns the polling policy.
/// The network registry invokes the callback in softirq context while holding
/// its registry lock. The callback must not sleep or call into that registry.
pub fn register_poll_callback(callback: impl Fn() + Clone + Send + Sync + 'static) {
    aster_network::register_recv_callback(DEVICE_NAME, callback.clone());
    aster_network::register_send_callback(DEVICE_NAME, callback);
}
