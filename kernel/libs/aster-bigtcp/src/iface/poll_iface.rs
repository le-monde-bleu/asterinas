// SPDX-License-Identifier: MPL-2.0

#[cfg(feature = "tcp")]
mod pending;

#[cfg(feature = "tcp")]
use alloc::sync::Arc;
use alloc::vec::Vec;
#[cfg(not(feature = "tcp"))]
use core::marker::PhantomData;

#[cfg(feature = "tcp")]
use pending::PendingConnSet;
#[cfg(feature = "tcp")]
pub(crate) use pending::PollKey;
use smoltcp::iface::Route;

use crate::ext::Ext;
#[cfg(feature = "tcp")]
use crate::socket::{NeedIfacePoll, TcpConnectionBg};

/// An interface with auxiliary data that makes it pollable.
///
/// This is used, for example, when updating a socket's next poll time and finding a socket to
/// poll.
pub(crate) struct PollableIface<E: Ext> {
    interface: smoltcp::iface::Interface,
    #[cfg(feature = "tcp")]
    pending_conns: PendingConnSet<E>,
    #[cfg(not(feature = "tcp"))]
    extension: PhantomData<fn() -> E>,
}

impl<E: Ext> PollableIface<E> {
    pub(super) fn new(interface: smoltcp::iface::Interface) -> Self {
        Self {
            interface,
            #[cfg(feature = "tcp")]
            pending_conns: PendingConnSet::new(),
            #[cfg(not(feature = "tcp"))]
            extension: PhantomData,
        }
    }

    pub(super) fn as_mut(&mut self) -> PollableIfaceMut<'_, E> {
        PollableIfaceMut {
            context: self.interface.context(),
            #[cfg(feature = "tcp")]
            pending_conns: &mut self.pending_conns,
            #[cfg(not(feature = "tcp"))]
            extension: PhantomData,
        }
    }

    pub(super) fn ipv4_cidr(&self) -> Option<smoltcp::wire::Ipv4Cidr> {
        self.interface.ip_addrs().iter().find_map(|cidr| {
            if let smoltcp::wire::IpCidr::Ipv4(ipv4_cidr) = cidr {
                Some(*ipv4_cidr)
            } else {
                None
            }
        })
    }

    pub(super) fn ipv6_cidr(&self) -> Option<smoltcp::wire::Ipv6Cidr> {
        self.interface.ip_addrs().iter().find_map(|cidr| {
            if let smoltcp::wire::IpCidr::Ipv6(ipv6_cidr) = cidr {
                Some(*ipv6_cidr)
            } else {
                None
            }
        })
    }

    pub(super) fn routes(&mut self) -> Vec<Route> {
        let mut routes = Vec::new();
        self.interface.routes_mut().update(|route_entries| {
            routes.extend(route_entries.iter().copied());
        });
        routes
    }

    #[cfg(feature = "tcp")]
    /// Returns the next poll time.
    pub(super) fn next_poll_at_ms(&self) -> Option<u64> {
        self.pending_conns.next_poll_at_ms()
    }
}

impl<E: Ext> PollableIface<E> {
    /// Returns the `smoltcp` context for passing to the `smoltcp` APIs.
    pub(crate) fn context_mut(&mut self) -> &mut smoltcp::iface::Context {
        self.interface.context()
    }

    #[cfg(feature = "tcp")]
    /// Updates the next poll time of `socket` to `poll_at`.
    ///
    /// This method (or [`PollableIfaceMut::update_next_poll_at_ms`]) should be called after network or
    /// user events that change the poll time occur.
    pub(crate) fn update_next_poll_at_ms(
        &mut self,
        socket: &Arc<TcpConnectionBg<E>>,
        poll_at: smoltcp::socket::PollAt,
    ) -> NeedIfacePoll {
        self.pending_conns.update_next_poll_at_ms(socket, poll_at)
    }

    /// Maps an address to the local unicast address if it is a broadcast address.
    ///
    /// For example, if the interface is configured with the address `10.0.2.15/24`, this method
    ///  - will return `10.0.2.15` for `10.0.2.255`, and
    ///  - will return the original address for `10.0.2.15` and `10.0.2.16`.
    ///
    /// Note: "local" means that the IP address belongs to the local interface, not to be confused
    /// with the localhost IP (`127.0.0.1`).
    pub(crate) fn map_broadcast_to_local(
        &self,
        addr: smoltcp::wire::IpAddress,
    ) -> smoltcp::wire::IpAddress {
        use smoltcp::wire::IpAddress;

        if let IpAddress::Ipv4(addr_v4) = addr
            && let Some(cidr_v4) = self.ipv4_cidr()
            && cidr_v4.broadcast() == Some(addr_v4)
        {
            return IpAddress::Ipv4(cidr_v4.address());
        }

        addr
    }
}

/// A mutable reference to a [`PollableIface`].
///
/// This type is reconstructed from mutable references to fields in [`PollableIface`], since the fields
/// must be broken into individual fields during interface polling due to limitations of the
/// [`smoltcp`] APIs.
pub(crate) struct PollableIfaceMut<'a, E: Ext> {
    context: &'a mut smoltcp::iface::Context,
    #[cfg(feature = "tcp")]
    pending_conns: &'a mut PendingConnSet<E>,
    #[cfg(not(feature = "tcp"))]
    extension: PhantomData<fn() -> E>,
}

// FIXME: We provide `new()` and `inner_mut()` as `pub(crate)` methods because it's necessary to
// allow the Rust compiler to check the lifetime for separate fields. We should find better ways to
// avoid these `pub(crate)` methods in the future.
#[cfg(feature = "tcp")]
impl<'a, E: Ext> PollableIfaceMut<'a, E> {
    pub(crate) fn new(
        context: &'a mut smoltcp::iface::Context,
        pending_conns: &'a mut PendingConnSet<E>,
    ) -> Self {
        Self {
            context,
            pending_conns,
        }
    }

    pub(crate) fn inner_mut(&mut self) -> (&mut smoltcp::iface::Context, &mut PendingConnSet<E>) {
        (self.context, self.pending_conns)
    }
}

impl<E: Ext> PollableIfaceMut<'_, E> {
    #[cfg(feature = "tcp")]
    pub(super) fn pop_pending_tcp(&mut self) -> Option<Arc<TcpConnectionBg<E>>> {
        let now = self.context.now.total_millis() as u64;
        self.pending_conns.pop_tcp_before_now(now)
    }
}

impl<E: Ext> PollableIfaceMut<'_, E> {
    /// Returns an immutable reference to the `smoltcp` context.
    pub(crate) fn context(&self) -> &smoltcp::iface::Context {
        self.context
    }

    /// Returns the `smoltcp` context for passing to the `smoltcp` APIs.
    pub(crate) fn context_mut(&mut self) -> &mut smoltcp::iface::Context {
        self.context
    }

    #[cfg(feature = "tcp")]
    /// Updates the next poll time of `socket` to `poll_at`.
    ///
    /// This method (or [`PollableIface::update_next_poll_at_ms`]) should be called after network
    /// or user events that change the poll time occur.
    pub(crate) fn update_next_poll_at_ms(
        &mut self,
        socket: &Arc<TcpConnectionBg<E>>,
        poll_at: smoltcp::socket::PollAt,
    ) -> NeedIfacePoll {
        self.pending_conns.update_next_poll_at_ms(socket, poll_at)
    }
}

/// An extension trait for an interface context.
pub(super) trait IsUnicast {
    /// Returns whether the destination address is a unicast address of an interface.
    ///
    /// For example, if the interface is configured with the address `10.0.2.15/24`, this method
    ///  - will return true for `10.0.2.15` and `10.0.2.254`, and
    ///  - will return false for `10.0.2.255` and `255.255.255.255`.
    ///
    /// Note: This excludes broadcast addresses, link-local broadcast addresses, and multicast
    /// addresses.
    fn is_unicast(&self, dst_addr: smoltcp::wire::IpAddress) -> bool;

    /// Returns whether the destination address is a local unicast address of an interface.
    ///
    /// For example, if the interface is configured with the address `10.0.2.15/24`, this method
    ///  - will return true for `10.0.2.15`, and
    ///  - will return false for `10.0.2.14`, `10.0.2.255`, and `255.255.255.255`.
    ///
    /// Note: "local" means that the IP address belongs to the local interface, not to be confused
    /// with the localhost IP (`127.0.0.1`).
    fn is_unicast_local(&self, dst_addr: smoltcp::wire::IpAddress) -> bool;
}

impl IsUnicast for smoltcp::iface::Context {
    fn is_unicast(&self, dst_addr: smoltcp::wire::IpAddress) -> bool {
        !self.is_broadcast(&dst_addr) && !dst_addr.is_multicast()
    }

    fn is_unicast_local(&self, dst_addr: smoltcp::wire::IpAddress) -> bool {
        use smoltcp::wire::IpAddress;

        match dst_addr {
            IpAddress::Ipv4(dst_addr) => self.ipv4_addr().is_some_and(|addr| {
                // All IPv4 loopback addresses are handled by the same loopback interface.
                // Treating them as local allows direct socket delivery without traversing the
                // device queues.
                addr == dst_addr || (addr.is_loopback() && dst_addr.is_loopback())
            }),
            IpAddress::Ipv6(dst_addr) => self.ipv6_addr().is_some_and(|addr| addr == dst_addr),
        }
    }
}
