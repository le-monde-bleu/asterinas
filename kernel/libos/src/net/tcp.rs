// SPDX-License-Identifier: MPL-2.0

//! TCP listeners and streams driven by the LibOS network polling loop.

use core::{convert::Infallible, time::Duration};

pub use aster_bigtcp::socket::TcpBufferSizes;
use aster_bigtcp::{
    errors::tcp::{IoError, RecvError, SendError},
    iface::BindPortConfig,
    socket::{
        RawTcpOption, ReceiveBehavior, SocketEventObserver, SocketEvents, TcpConnection,
        TcpListener,
    },
};

use super::{
    InterfaceError, IpEndpoint, Ipv4Address, Ipv4Cidr, NetworkInterface, PolledNetwork,
    SocketActivity, notify_background, poll_interface, wait_for_io,
};

/// An error configuring a TCP listener or operating on a connected stream.
#[derive(Debug)]
pub enum TcpError {
    NoDevice,
    InterfaceConfigured,
    InvalidBacklog,
    BindFailed,
    ConnectionReset,
    ReceiveClosed,
    SendClosed,
}

/// A listener on the shared VirtIO IPv4 interface.
pub struct TcpIpv4Listener {
    socket: TcpListener<PolledNetwork>,
    network: &'static NetworkInterface,
    activity: SocketActivity,
}

impl TcpIpv4Listener {
    /// Returns a notifier for changes to the listener's readiness.
    #[cfg(feature = "background-net")]
    pub fn readiness_source(&self) -> super::ReadinessSource {
        self.activity.source()
    }

    /// Configures the VirtIO interface and listens on the given port.
    ///
    /// TCP and UDP sockets on this interface must use the same IPv4 configuration.
    /// The backlog must be nonzero. The interface stays configured if binding the port fails.
    pub fn bind(
        address: Ipv4Cidr,
        gateway: Ipv4Address,
        port: u16,
        backlog: usize,
    ) -> Result<Self, TcpError> {
        Self::bind_with_buffers(address, gateway, port, backlog, TcpBufferSizes::default())
    }

    /// Listens with explicit receive and send queue sizes for incoming connections.
    ///
    /// The queues should accommodate the interface MTU and the application's
    /// in-flight data. The interface stays configured if binding the port fails.
    pub fn bind_with_buffers(
        address: Ipv4Cidr,
        gateway: Ipv4Address,
        port: u16,
        backlog: usize,
        buffer_sizes: TcpBufferSizes,
    ) -> Result<Self, TcpError> {
        if backlog == 0 {
            return Err(TcpError::InvalidBacklog);
        }
        let network =
            NetworkInterface::configure(address, gateway).map_err(|error| match error {
                InterfaceError::NoDevice => TcpError::NoDevice,
                InterfaceError::AlreadyConfigured => TcpError::InterfaceConfigured,
            })?;
        let endpoint = IpEndpoint::new(address.address().into(), port);
        let bound = network
            .iface
            .bind_tcp(BindPortConfig::new(endpoint, false))
            .map_err(|_| TcpError::BindFailed)?;
        let options = RawTcpOption {
            keep_alive: None,
            is_nagle_enabled: false,
        };
        let activity: SocketActivity = Default::default();
        let socket = TcpListener::new_listen_with_buffers(
            bound,
            backlog,
            &options,
            activity.clone(),
            buffer_sizes,
        )
        .map_err(|_| TcpError::BindFailed)?;
        Ok(Self {
            socket,
            network,
            activity,
        })
    }

    /// Processes packets for this listener and for streams accepted from it.
    ///
    /// With background polling enabled, this requests a poll and yields the caller.
    pub fn poll(&self) {
        poll_interface(&self.network.iface);
    }

    /// Returns an established connection if one is waiting.
    ///
    /// The connection remains usable after the listener is dropped.
    pub fn accept(&self) -> Option<TcpStream> {
        self.accept_with_peer().map(|(stream, _)| stream)
    }

    /// Returns an established connection and its peer endpoint, if one is waiting.
    pub fn accept_with_peer(&self) -> Option<(TcpStream, IpEndpoint)> {
        let (socket, peer) = self.socket.accept()?;
        let activity: SocketActivity = Default::default();
        socket.init_observer(activity.clone());
        Some((TcpStream { socket, activity }, peer))
    }

    /// Checks whether an established connection is queued without accepting it.
    pub fn has_pending_connection(&self) -> bool {
        self.socket.can_accept()
    }

    /// Waits for an established connection until a [LibOS monotonic deadline](crate::time::monotonic).
    /// Call from a task context that may block. A timeout returns `None`.
    pub fn accept_until(&self, deadline: Duration) -> Option<TcpStream> {
        wait_for_io(&self.network.iface, &self.activity, deadline, || {
            self.accept()
        })
    }

    /// Waits for a predicate on this listener and the given streams to yield a result.
    ///
    /// Pass every stream whose activity can change the predicate's result. A timeout
    /// returns `None`. Use [the LibOS monotonic clock](crate::time::monotonic) for
    /// the absolute deadline. Call from a task context that may block.
    #[cfg(feature = "background-net")]
    pub fn wait_until_events<T>(
        &self,
        streams: &[&TcpStream],
        deadline: Duration,
        operation: impl FnMut() -> Option<T>,
    ) -> Option<T> {
        let activities =
            core::iter::once(&self.activity).chain(streams.iter().map(|stream| &stream.activity));
        self.network
            .iface
            .sched_poll()
            .wait_until_many(activities, deadline, operation)
    }
}

impl Drop for TcpIpv4Listener {
    fn drop(&mut self) {
        self.socket.close();
        notify_background(&self.network.iface);
    }
}

/// A nonblocking connection serviced by the shared IPv4 polling loop.
///
/// Dropping the stream queues a close. In manual mode, keep polling through
/// another handle to let that close finish. In background mode, the polling
/// task handles the close.
pub struct TcpStream {
    socket: TcpConnection<PolledNetwork>,
    activity: SocketActivity,
}

impl TcpStream {
    /// Returns a notifier for changes to the stream's readiness.
    #[cfg(feature = "background-net")]
    pub fn readiness_source(&self) -> super::ReadinessSource {
        self.activity.source()
    }

    /// Returns `(readable, writable)` without consuming data or errors.
    ///
    /// Read readiness includes end of stream. A terminal error makes the affected
    /// direction ready so that the following operation can report the error.
    pub fn readiness(&self) -> (bool, bool) {
        self.socket.raw_with(|socket| {
            let reset = socket.is_rst_closed();
            let readable =
                reset || socket.is_recv_shut() || socket.can_recv() || !socket.may_recv_new();
            let writable = reset || socket.can_send() || !socket.may_send();
            (readable, writable)
        })
    }

    /// Checks whether all queued bytes have been acknowledged by the peer.
    pub fn is_send_drained(&self) -> Result<bool, TcpError> {
        self.socket.raw_with(|socket| {
            if socket.is_rst_closed() {
                Err(TcpError::ConnectionReset)
            } else if !socket.may_send() {
                Err(TcpError::SendClosed)
            } else {
                Ok(socket.send_queue() == 0)
            }
        })
    }

    /// Returns whether connection teardown has finished or reached TCP TIME-WAIT.
    pub fn is_closed(&self) -> bool {
        self.socket.raw_with(|socket| !socket.is_open())
    }

    /// Closes the sending half after its queued bytes, keeping reads available.
    ///
    /// In manual mode, poll the interface to complete the close.
    pub fn shutdown_send(&self) -> Result<(), TcpError> {
        if !self.socket.shut_send() {
            return Err(TcpError::SendClosed);
        }
        self.activity.on_events(SocketEvents::CLOSED_SEND);
        notify_background(self.socket.iface());
        Ok(())
    }

    /// Resets the connection and discards queued data.
    ///
    /// In manual mode, poll the interface to transmit the reset.
    pub fn abort(&self) {
        self.socket.reset();
        self.activity
            .on_events(SocketEvents::CLOSED_RECV | SocketEvents::CLOSED_SEND);
        notify_background(self.socket.iface());
    }

    /// Processes packets on the shared interface, including after the listener is dropped.
    ///
    /// With background polling enabled, this requests a poll and yields the caller.
    pub fn poll(&self) {
        poll_interface(self.socket.iface());
    }

    /// Drives a connection operation on socket events and its active deadline.
    ///
    /// The callback reports completion or the [LibOS monotonic deadline](crate::time::monotonic) to arm
    /// before sleeping. Call from a task that may block.
    #[cfg(feature = "background-net")]
    pub fn drive_on_events<T>(&self, poll: impl FnMut() -> (Option<T>, Option<Duration>)) -> T {
        self.socket.iface().sched_poll().drive(&self.activity, poll)
    }

    /// Receives bytes, returning `None` when the stream would block.
    /// For a nonempty buffer, `Some(0)` indicates end of stream.
    pub fn recv(&self, mut buffer: &mut [u8]) -> Result<Option<usize>, TcpError> {
        if buffer.is_empty() {
            return Ok(Some(0));
        }
        match self.socket.recv(ReceiveBehavior::Recv, |source| {
            let len = buffer.len().min(source.len());
            let (destination, remaining) = core::mem::take(&mut buffer).split_at_mut(len);
            destination.copy_from_slice(&source[..len]);
            buffer = remaining;
            Ok::<_, (Infallible, usize)>(len)
        }) {
            Ok((len, need_poll)) => {
                if *need_poll {
                    notify_background(self.socket.iface());
                }
                Ok(Some(len.get()))
            }
            Err(IoError::NoProgress) => Ok(None),
            Err(IoError::Socket(RecvError::Finished)) => Ok(Some(0)),
            Err(IoError::Socket(RecvError::ConnReset)) => Err(TcpError::ConnectionReset),
            Err(IoError::Socket(RecvError::InvalidState)) => Err(TcpError::ReceiveClosed),
            Err(IoError::Copy(error)) => match error {},
        }
    }

    /// Queues bytes for transmission, returning `None` when the stream would block.
    pub fn send(&self, mut bytes: &[u8]) -> Result<Option<usize>, TcpError> {
        if bytes.is_empty() {
            return Ok(Some(0));
        }
        match self.socket.send(|destination| {
            let len = destination.len().min(bytes.len());
            let (source, remaining) = bytes.split_at(len);
            destination[..len].copy_from_slice(source);
            bytes = remaining;
            Ok::<_, (Infallible, usize)>(len)
        }) {
            Ok((len, _)) => {
                notify_background(self.socket.iface());
                Ok(Some(len.get()))
            }
            Err(IoError::NoProgress) => Ok(None),
            Err(IoError::Socket(SendError::ConnReset)) => Err(TcpError::ConnectionReset),
            Err(IoError::Socket(SendError::InvalidState)) => Err(TcpError::SendClosed),
            Err(IoError::Copy(error)) => match error {},
        }
    }

    /// Receives until a [LibOS monotonic deadline](crate::time::monotonic), returning `None` on timeout.
    /// Call from a task context that may block.
    pub fn recv_until(
        &self,
        buffer: &mut [u8],
        deadline: Duration,
    ) -> Result<Option<usize>, TcpError> {
        wait_for_io(self.socket.iface(), &self.activity, deadline, || {
            self.recv(buffer).transpose()
        })
        .transpose()
    }

    /// Queues bytes until a [LibOS monotonic deadline](crate::time::monotonic), returning `None` on timeout.
    /// Call from a task context that may block.
    pub fn send_until(&self, bytes: &[u8], deadline: Duration) -> Result<Option<usize>, TcpError> {
        wait_for_io(self.socket.iface(), &self.activity, deadline, || {
            self.send(bytes).transpose()
        })
        .transpose()
    }
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        self.socket.close();
        notify_background(self.socket.iface());
    }
}
