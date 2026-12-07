// SPDX-License-Identifier: MPL-2.0

use alloc::{boxed::Box, vec};
#[cfg(feature = "tcp")]
use core::num::NonZeroUsize;

#[cfg(feature = "tcp")]
pub(super) type RawTcpSocket = smoltcp::socket::tcp::Socket<'static>;
pub type RawUdpSocket = smoltcp::socket::udp::Socket<'static>;

#[cfg(feature = "tcp")]
pub(super) fn new_tcp_socket() -> Box<RawTcpSocket> {
    new_tcp_socket_with_buffers(TcpBufferSizes::default())
}

/// Receive and send queue capacities for TCP sockets, in bytes.
#[cfg(feature = "tcp")]
#[derive(Clone, Copy, Debug)]
pub struct TcpBufferSizes {
    receive: NonZeroUsize,
    send: NonZeroUsize,
}

#[cfg(feature = "tcp")]
impl TcpBufferSizes {
    /// Returns the receive queue capacity in bytes.
    pub const fn receive(self) -> usize {
        self.receive.get()
    }

    /// Returns the send queue capacity in bytes.
    pub const fn send(self) -> usize {
        self.send.get()
    }

    /// Selects capacities up to the default for each direction.
    pub const fn new(receive: NonZeroUsize, send: NonZeroUsize) -> Option<Self> {
        if receive.get() > TCP_RECV_BUF_LEN || send.get() > TCP_SEND_BUF_LEN {
            return None;
        }
        Some(Self { receive, send })
    }
}

#[cfg(feature = "tcp")]
impl Default for TcpBufferSizes {
    fn default() -> Self {
        Self {
            receive: NonZeroUsize::new(TCP_RECV_BUF_LEN).unwrap(),
            send: NonZeroUsize::new(TCP_SEND_BUF_LEN).unwrap(),
        }
    }
}

#[cfg(feature = "tcp")]
pub(super) fn new_tcp_socket_with_buffers(sizes: TcpBufferSizes) -> Box<RawTcpSocket> {
    let raw_tcp_socket = {
        let rx_buffer = smoltcp::socket::tcp::SocketBuffer::new(vec![0u8; sizes.receive.get()]);
        let tx_buffer = smoltcp::socket::tcp::SocketBuffer::new(vec![0u8; sizes.send.get()]);
        RawTcpSocket::new(rx_buffer, tx_buffer)
    };
    Box::new(raw_tcp_socket)
}

pub(super) fn new_udp_socket() -> Box<RawUdpSocket> {
    let raw_udp_socket = {
        let metadata = smoltcp::socket::udp::PacketMetadata::EMPTY;
        let rx_buffer = smoltcp::socket::udp::PacketBuffer::new(
            vec![metadata; UDP_METADATA_LEN],
            vec![0u8; UDP_RECV_PAYLOAD_LEN],
        );
        let tx_buffer = smoltcp::socket::udp::PacketBuffer::new(
            vec![metadata; UDP_METADATA_LEN],
            vec![0u8; UDP_SEND_PAYLOAD_LEN],
        );
        RawUdpSocket::new(rx_buffer, tx_buffer)
    };
    Box::new(raw_udp_socket)
}

// TCP socket buffer sizes:
//
// According to
// <https://github.com/torvalds/linux/blob/9852d85ec9d492ebef56dc5f229416c925758edc/include/net/sock.h#L2798-L2806>
// and
// <https://github.com/torvalds/linux/blob/9852d85ec9d492ebef56dc5f229416c925758edc/net/core/sock.c#L286-L287>,
// it seems that the socket buffer should be 256 packets * 256 bytes/packet = 65536 bytes by
// default. However, the loopback MTU is also 65536 bytes, and having the same size for the socket
// buffer and the MTU will cause the implementation of Nagle's algorithm in smoltcp to behave
// abnormally (see <https://github.com/asterinas/asterinas/pull/1396>). So the socket buffer size
// is increased from 64K to 128K.
//
// TODO: Consider allowing user programs to set the socket buffer length via `setsockopt` system calls.
#[cfg(feature = "tcp")]
pub const TCP_RECV_BUF_LEN: usize = 65536 * 2;
#[cfg(feature = "tcp")]
pub const TCP_SEND_BUF_LEN: usize = 65536 * 2;

// UDP socket buffer sizes:
pub const UDP_SEND_PAYLOAD_LEN: usize = 65536;
pub const UDP_RECV_PAYLOAD_LEN: usize = 65536;
const UDP_METADATA_LEN: usize = 256;
