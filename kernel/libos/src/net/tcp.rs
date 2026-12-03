// SPDX-License-Identifier: MPL-2.0

//! TCP listeners and streams driven by the LibOS network polling loop.

use core::convert::Infallible;

use aster_bigtcp::{
    errors::tcp::{IoError, RecvError, SendError},
    iface::BindPortConfig,
    socket::{RawTcpOption, ReceiveBehavior, TcpConnection, TcpListener},
};

use super::{InterfaceError, IpEndpoint, Ipv4Address, Ipv4Cidr, NetworkInterface, PolledNetwork};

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
}

impl TcpIpv4Listener {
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
        let socket = TcpListener::new_listen(bound, backlog, &options, ())
            .map_err(|_| TcpError::BindFailed)?;
        Ok(Self { socket, network })
    }

    /// Processes packets for this listener and for streams accepted from it.
    pub fn poll(&self) {
        self.network.iface.poll();
    }

    /// Returns an established connection if one is waiting.
    ///
    /// The connection remains usable after the listener is dropped.
    pub fn accept(&self) -> Option<TcpStream> {
        let (socket, _) = self.socket.accept()?;
        Some(TcpStream { socket })
    }
}

impl Drop for TcpIpv4Listener {
    fn drop(&mut self) {
        self.socket.close();
    }
}

/// A nonblocking connection serviced by the shared IPv4 polling loop.
///
/// Poll the shared interface to progress I/O. Dropping the stream queues a close.
/// Keep polling through another handle to let that close finish.
pub struct TcpStream {
    socket: TcpConnection<PolledNetwork>,
}

impl TcpStream {
    /// Processes packets on the shared interface, including after the listener is dropped.
    pub fn poll(&self) {
        self.socket.iface().poll();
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
            Ok((len, _)) => Ok(Some(len.get())),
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
            Ok((len, _)) => Ok(Some(len.get())),
            Err(IoError::NoProgress) => Ok(None),
            Err(IoError::Socket(SendError::ConnReset)) => Err(TcpError::ConnectionReset),
            Err(IoError::Socket(SendError::InvalidState)) => Err(TcpError::SendClosed),
            Err(IoError::Copy(error)) => match error {},
        }
    }
}

impl Drop for TcpStream {
    fn drop(&mut self) {
        self.socket.close();
    }
}
