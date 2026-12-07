// SPDX-License-Identifier: MPL-2.0

mod bound;
mod event;
#[cfg(feature = "tcp")]
mod option;
mod unbound;

pub(crate) use bound::UdpSocketBg;
#[cfg(feature = "tcp")]
pub use bound::{ConnectState, NeedIfacePoll, RawTcpSocketExt, TcpConnection, TcpListener};
pub use bound::{ReceiveBehavior, UdpSocket};
#[cfg(feature = "tcp")]
pub(crate) use bound::{TcpConnectionBg, TcpListenerBg, TcpProcessResult};
pub use event::{SocketEventObserver, SocketEvents};
#[cfg(feature = "tcp")]
pub use option::{RawTcpOption, RawTcpSetOption};
pub use unbound::{RawUdpSocket, UDP_RECV_PAYLOAD_LEN, UDP_SEND_PAYLOAD_LEN};
#[cfg(feature = "tcp")]
pub use unbound::{TCP_RECV_BUF_LEN, TCP_SEND_BUF_LEN, TcpBufferSizes};
