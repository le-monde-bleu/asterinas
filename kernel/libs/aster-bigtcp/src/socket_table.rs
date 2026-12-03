// SPDX-License-Identifier: MPL-2.0

//! This module defines the socket table, which manages all TCP and UDP sockets,
//! for efficiently inserting, looking up, and removing sockets.

#[cfg(feature = "tcp")]
mod tcp;

use alloc::{sync::Arc, vec::Vec};

#[cfg(feature = "tcp")]
pub(crate) use tcp::{ConnectionKey, ListenerKey};

use crate::{ext::Ext, socket::UdpSocketBg};

pub type SocketHash = u32;

/// The socket table manages TCP and UDP sockets.
///
/// Unlike the Linux inet hashtable, which is shared across a single network namespace,
/// this table is currently limited to a single interface.
///
// TODO: Modify the table to be shared across a single network namespace
// to support INADDR_ANY (0.0.0.0).
pub(crate) struct SocketTable<E: Ext> {
    #[cfg(feature = "tcp")]
    pub(crate) tcp: tcp::TcpSocketTable<E>,
    // Linux does not include UDP sockets in the inet hashtable.
    // Here we include UDP sockets in the socket table for simplicity.
    // Note that multiple UDP sockets can be bound to the same address,
    // so we cannot use (addr, port) as a _unique_ key for UDP sockets.
    udp_sockets: Vec<Arc<UdpSocketBg<E>>>,
}

impl<E: Ext> SocketTable<E> {
    pub(crate) fn new() -> Self {
        Self {
            #[cfg(feature = "tcp")]
            tcp: tcp::TcpSocketTable::new(),
            udp_sockets: Vec::new(),
        }
    }

    pub(crate) fn insert_udp_socket(&mut self, udp_socket: Arc<UdpSocketBg<E>>) {
        debug_assert!(
            !self
                .udp_sockets
                .iter()
                .any(|socket| Arc::ptr_eq(socket, &udp_socket))
        );
        self.udp_sockets.push(udp_socket);
    }

    pub(crate) fn remove_udp_socket(
        &mut self,
        socket: &Arc<UdpSocketBg<E>>,
    ) -> Option<Arc<UdpSocketBg<E>>> {
        let index = self
            .udp_sockets
            .iter()
            .position(|udp_socket| Arc::ptr_eq(udp_socket, socket))?;
        Some(self.udp_sockets.swap_remove(index))
    }

    pub(crate) fn udp_socket_iter(&self) -> impl Iterator<Item = &Arc<UdpSocketBg<E>>> {
        self.udp_sockets.iter()
    }
}

impl<E: Ext> Default for SocketTable<E> {
    fn default() -> Self {
        Self::new()
    }
}
