// SPDX-License-Identifier: MPL-2.0

//! TCP ingress processing and egress dispatch for the shared poll loop.

use smoltcp::{
    storage::SliceLike,
    wire::{IpRepr, TcpControl, TcpRepr},
};

use super::{PollContext, SocketTableAction};
use crate::{
    ext::Ext,
    iface::{
        common::{PollPhy, TxPacketWithDst},
        packet_slice::PacketSlice,
        poll_iface::IsUnicast,
        wire::{ip, tcp},
    },
    packet::{RxPacket, TransportLayer},
    socket::{TcpConnectionBg, TcpProcessResult},
    socket_table::{ConnectionKey, ListenerKey},
};

impl<E: Ext> PollContext<'_, E> {
    pub(super) fn parse_and_process_tcp(
        &mut self,
        phy: &dyn PollPhy,
        ip_repr: &IpRepr,
        packet: RxPacket<TransportLayer>,
        verify_checksum: bool,
    ) -> Option<TxPacketWithDst> {
        // TCP connections can only be established between unicast addresses. Ignore the packet if
        // this is not the case. See
        // <https://datatracker.ietf.org/doc/html/rfc9293#section-3.9.2.3>.
        if !self.iface.context().is_unicast(ip_repr.src_addr())
            || !self.iface.context().is_unicast(ip_repr.dst_addr())
        {
            return None;
        }

        // Parse the TCP header. Ignore the packet if the header is ill-formed.
        let (packet, tcp_repr) = tcp::parse(packet, ip_repr, verify_checksum)?;

        let (ip_repr, tcp_repr) =
            self.process_tcp_until_outgoing(ip_repr, &tcp_repr, packet.reader().into())?;
        self.emit_tcp(phy, &ip_repr, &tcp_repr)
    }

    fn process_tcp_until_outgoing(
        &mut self,
        ip_repr: &IpRepr,
        tcp_repr: &TcpRepr,
        payload: PacketSlice<'_>,
    ) -> Option<(IpRepr, TcpRepr<'static>)> {
        let (mut ip_repr, mut tcp_repr) = self.process_tcp(ip_repr, tcp_repr, payload)?;

        loop {
            if !self.iface.context().is_unicast_local(ip_repr.dst_addr()) {
                return Some((ip_repr, tcp_repr));
            }

            let payload = PacketSlice::from(tcp_repr.payload);
            let (new_ip_repr, new_tcp_repr) = self.process_tcp(&ip_repr, &tcp_repr, payload)?;
            ip_repr = new_ip_repr;
            tcp_repr = new_tcp_repr;
        }
    }

    fn process_tcp(
        &mut self,
        ip_repr: &IpRepr,
        tcp_repr: &TcpRepr,
        payload: PacketSlice<'_>,
    ) -> Option<(IpRepr, TcpRepr<'static>)> {
        // Process packets belonging to existing connections first.
        // Note that we must do this first because SYN packets may match existing TIME-WAIT
        // sockets. See comments in `TcpConnectionBg::process` for details.
        let connection_key = ConnectionKey::new(
            ip_repr.dst_addr(),
            tcp_repr.dst_port,
            ip_repr.src_addr(),
            tcp_repr.src_port,
        );
        let mut connection_in_table = self.sockets.tcp.lookup_connection(&connection_key);

        loop {
            // First try the connection in the socket table, as this is the most common. If it
            // fails, it might mean that the connection is dead, the next step is to try the new
            // connections instead.
            let (should_break, connection) = if let Some(conn) = connection_in_table.take() {
                (false, Some(conn))
            } else {
                // Find in reverse order because old connections must have been dead.
                (
                    true,
                    self.actions
                        .iter()
                        .rev()
                        .flat_map(|action| match action {
                            SocketTableAction::AddTcpConn(conn) => Some(conn),
                            SocketTableAction::DelTcpConn(_) => None,
                        })
                        .find(|conn| conn.connection_key() == &connection_key),
                )
            };

            if let Some(connection) = connection {
                let (process_result, became_dead) =
                    connection.process(&mut self.iface, ip_repr, tcp_repr, payload.clone());
                if *became_dead {
                    self.actions
                        .push(SocketTableAction::DelTcpConn(*connection.connection_key()));
                }
                match process_result {
                    TcpProcessResult::NotProcessed => {}
                    TcpProcessResult::Processed => return None,
                    TcpProcessResult::ProcessedWithReply(ip_repr, tcp_repr) => {
                        return Some((ip_repr, tcp_repr));
                    }
                }
            }

            if should_break {
                break;
            }
        }

        // Process packets that request to create new connections second.
        if tcp_repr.control == TcpControl::Syn && tcp_repr.ack_number.is_none() {
            let listener_key = ListenerKey::new(ip_repr.dst_addr(), tcp_repr.dst_port);
            if let Some(listener) = self.sockets.tcp.lookup_listener(&listener_key) {
                let (processed, new_tcp_conn) =
                    listener.process(&mut self.iface, ip_repr, tcp_repr, payload.clone());

                if let Some(tcp_conn) = new_tcp_conn {
                    self.actions.push(SocketTableAction::AddTcpConn(tcp_conn));
                }

                match processed {
                    TcpProcessResult::NotProcessed => {}
                    TcpProcessResult::Processed => return None,
                    TcpProcessResult::ProcessedWithReply(ip_repr, tcp_repr) => {
                        return Some((ip_repr, tcp_repr));
                    }
                }
            }
        }

        // "In no case does receipt of a segment containing RST give rise to a RST in response."
        // See <https://datatracker.ietf.org/doc/html/rfc9293#section-4-1.64>.
        if tcp_repr.control == TcpControl::Rst {
            return None;
        }

        let (ip_repr, mut reply_repr) = smoltcp::socket::tcp::Socket::rst_reply(ip_repr, tcp_repr);
        if reply_repr.ack_number.is_some() {
            // Fix the ACK number, as the payload is kept outside of `TcpRepr`.
            reply_repr.ack_number =
                Some(tcp_repr.seq_number + tcp_repr.control.len() + payload.len());
        }
        Some((ip_repr, reply_repr))
    }

    fn emit_tcp(
        &self,
        phy: &dyn PollPhy,
        ip_repr: &IpRepr,
        tcp_repr: &TcpRepr<'_>,
    ) -> Option<TxPacketWithDst> {
        let checksum_caps = self.iface.context().checksum_caps();

        let packet = Self::copy_payload(phy, tcp_repr.payload)?;
        let packet = tcp::emit(packet, ip_repr, tcp_repr, checksum_caps.tcp.tx());
        let packet = ip::emit(packet, ip_repr, checksum_caps.ipv4.tx());

        Some(TxPacketWithDst {
            packet,
            dst_addr: ip_repr.dst_addr(),
        })
    }

    pub(super) fn dispatch_tcp(&mut self, phy: &dyn PollPhy) -> (bool, Option<TxPacketWithDst>) {
        let mut tx_packet = None;
        let mut did_something = false;

        loop {
            let Some(socket) = self.iface.pop_pending_tcp() else {
                break;
            };

            // We set `did_something` even if no packets are actually generated. This is because a
            // timer can expire, but no packets are actually generated.
            did_something = true;

            let mut deferred = None;

            let (reply, became_dead) =
                TcpConnectionBg::dispatch(&socket, &mut self.iface, |iface, ip_repr, tcp_repr| {
                    let mut this = PollContext::new(iface, self.sockets, self.actions);

                    if !this.iface.context().is_unicast_local(ip_repr.dst_addr()) {
                        tx_packet = this.emit_tcp(phy, ip_repr, tcp_repr);
                        return None;
                    }

                    if !socket.can_process(tcp_repr.dst_port) {
                        return this.process_tcp(
                            ip_repr,
                            tcp_repr,
                            PacketSlice::from(tcp_repr.payload),
                        );
                    }

                    // We cannot call `process_tcp` now because it may cause deadlocks. We will copy
                    // the payload and call `process_tcp` after releasing the socket lock.
                    let repr: TcpRepr<'static> = TcpRepr {
                        payload: &[],
                        ..*tcp_repr
                    };
                    deferred = Some((ip_repr.clone(), repr, tcp_repr.payload.to_vec()));

                    None
                });

            if *became_dead {
                self.actions
                    .push(SocketTableAction::DelTcpConn(*socket.connection_key()));
            }

            match (deferred, reply) {
                (None, None) => (),
                (Some((ip_repr, tcp_repr, payload)), None) => {
                    if let Some((ip_repr, tcp_repr)) = self.process_tcp_until_outgoing(
                        &ip_repr,
                        &tcp_repr,
                        PacketSlice::from(payload.as_slice()),
                    ) {
                        tx_packet = self.emit_tcp(phy, &ip_repr, &tcp_repr);
                    }
                }
                (None, Some((ip_repr, tcp_repr)))
                    if !self.iface.context().is_unicast_local(ip_repr.dst_addr()) =>
                {
                    tx_packet = self.emit_tcp(phy, &ip_repr, &tcp_repr);
                }
                (None, Some((ip_repr, tcp_repr))) => {
                    if let Some((new_ip_repr, new_tcp_repr)) = self.process_tcp_until_outgoing(
                        &ip_repr,
                        &tcp_repr,
                        PacketSlice::from(tcp_repr.payload),
                    ) {
                        tx_packet = self.emit_tcp(phy, &new_ip_repr, &new_tcp_repr);
                    }
                }
                (Some(_), Some(_)) => unreachable!(),
            }

            if tx_packet.is_some() {
                break;
            }
        }

        (did_something, tx_packet)
    }
}
