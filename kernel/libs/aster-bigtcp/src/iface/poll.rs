// SPDX-License-Identifier: MPL-2.0

#[cfg(feature = "tcp")]
mod tcp;

#[cfg(feature = "tcp")]
use alloc::{sync::Arc, vec::Vec};

use ostd::mm::{Infallible, VmReader};
use smoltcp::wire::{
    IPV4_HEADER_LEN, IPV4_MIN_MTU, Icmpv4DstUnreachable, IpAddress, IpProtocol, IpRepr,
    Ipv4Address, Ipv4Repr, UDP_HEADER_LEN, UdpRepr,
};

use super::{
    common::{PhyProcessResult, PollPhy, TxPacketWithDst},
    packet_slice::PacketSlice,
    poll_iface::PollableIfaceMut,
    wire::{
        icmp,
        ip::{self, IpReprWithLen},
        udp,
    },
};
use crate::{
    device::{AnyNetworkDevice, NetError},
    ext::Ext,
    iface::poll_iface::IsUnicast,
    packet::{ApplicationLayer, NetworkLayer, RxPacket, TransportLayer, TxPacket},
    socket_table::SocketTable,
};
#[cfg(feature = "tcp")]
use crate::{socket::TcpConnectionBg, socket_table::ConnectionKey};

pub(super) struct PollContext<'a, E: Ext> {
    iface: PollableIfaceMut<'a, E>,
    sockets: &'a SocketTable<E>,
    #[cfg(feature = "tcp")]
    actions: &'a mut Vec<SocketTableAction<E>>,
}

/// Socket table actions such as adding or removing TCP connections.
///
/// Note that they must be performed in order. This is because the same connection key can occur
/// multiple times, but with different types of operations (e.g., add or remove).
#[cfg(feature = "tcp")]
pub(super) enum SocketTableAction<E: Ext> {
    AddTcpConn(Arc<TcpConnectionBg<E>>),
    DelTcpConn(ConnectionKey),
}

impl<'a, E: Ext> PollContext<'a, E> {
    pub(super) fn new(
        iface: PollableIfaceMut<'a, E>,
        sockets: &'a SocketTable<E>,
        #[cfg(feature = "tcp")] actions: &'a mut Vec<SocketTableAction<E>>,
    ) -> Self {
        Self {
            iface,
            sockets,
            #[cfg(feature = "tcp")]
            actions,
        }
    }
}

impl<E: Ext> PollContext<'_, E> {
    pub(super) fn poll_ingress(
        &mut self,
        device: &mut dyn AnyNetworkDevice,
        phy: &dyn PollPhy,
        budget: usize,
    ) -> bool {
        for _ in 0..budget {
            let rx_packet = match device.receive() {
                Ok(packet) => packet,
                Err(NetError::NotReady) => return false,
                Err(err) => {
                    ostd::error!("failed to receive a network packet: {:?}", err);
                    return false;
                }
            };

            let Some(processed) = phy.process(rx_packet, self.iface.context_mut()) else {
                continue;
            };
            let (packet, ip_version) = match processed {
                PhyProcessResult::Ip(packet) => (packet, None),
                PhyProcessResult::Ipv4(packet) => (packet, Some(ip::Version::V4)),
                PhyProcessResult::Ipv6(packet) => (packet, Some(ip::Version::V6)),
                PhyProcessResult::Tx(packet) => {
                    if let Err(err) = device.send(packet) {
                        ostd::error!("failed to send a network packet: {:?}", err);
                    }
                    continue;
                }
            };

            if let Some(reply) = self.parse_and_process_ip(phy, packet, ip_version)
                && let Some(tx_packet) = phy.dispatch(reply, self.iface.context_mut())
                && let Err(err) = device.send(tx_packet)
            {
                ostd::error!("failed to send a network packet: {:?}", err);
            }
        }
        true
    }

    fn parse_and_process_ip(
        &mut self,
        phy: &dyn PollPhy,
        packet: RxPacket<NetworkLayer>,
        ip_version: Option<ip::Version>,
    ) -> Option<TxPacketWithDst> {
        // Parse the IP header. Ignore the packet if the header is ill-formed.
        let checksum_caps = self.iface.context().checksum_caps();
        let (packet, ip_repr) = ip::parse(packet, ip_version, checksum_caps.ipv4.rx())?;

        let can_process = {
            let cx = self.iface.context();
            let dst_addr = ip_repr.inner.dst_addr();
            cx.is_broadcast(&dst_addr) || cx.is_unicast_local(dst_addr)
        };
        if !can_process {
            return self.generate_icmp_unreachable(
                phy,
                &ip_repr.inner,
                packet.reader_with_header(ip_repr.header_len),
                Icmpv4DstUnreachable::HostUnreachable,
            );
        }

        match ip_repr.inner.next_header() {
            #[cfg(feature = "tcp")]
            IpProtocol::Tcp => {
                self.parse_and_process_tcp(phy, &ip_repr.inner, packet, checksum_caps.tcp.rx())
            }
            IpProtocol::Udp => {
                self.parse_and_process_udp(phy, &ip_repr, packet, checksum_caps.udp.rx())
            }
            _ => None,
        }
    }

    fn parse_and_process_udp(
        &mut self,
        phy: &dyn PollPhy,
        ip_repr: &IpReprWithLen,
        packet: RxPacket<TransportLayer>,
        verify_checksum: bool,
    ) -> Option<TxPacketWithDst> {
        // Parse the UDP header. Ignore the packet if the header is ill-formed.
        let (packet, udp_repr) = udp::parse(packet, &ip_repr.inner, verify_checksum)?;

        if !Self::process_udp(
            self.sockets,
            self.iface.context_mut(),
            &ip_repr.inner,
            &udp_repr,
            packet.reader().into(),
        ) {
            return self.generate_icmp_unreachable(
                phy,
                &ip_repr.inner,
                packet.reader_with_header(ip_repr.header_len + UDP_HEADER_LEN),
                Icmpv4DstUnreachable::PortUnreachable,
            );
        }

        None
    }

    fn process_udp(
        sockets: &SocketTable<E>,
        cx: &mut smoltcp::iface::Context,
        ip_repr: &IpRepr,
        udp_repr: &UdpRepr,
        udp_payload: PacketSlice<'_>,
    ) -> bool {
        let mut processed = false;
        let is_unicast = cx.is_unicast(ip_repr.dst_addr());

        // A connected UDP socket takes precedence over a listener sharing its port.
        if is_unicast
            && sockets.udp_socket_iter().any(|socket| {
                socket.can_process(udp_repr.dst_port)
                    && socket.process(cx, ip_repr, udp_repr, udp_payload.clone(), Some(true))
            })
        {
            return true;
        }
        for socket in sockets.udp_socket_iter() {
            if !socket.can_process(udp_repr.dst_port) {
                continue;
            }

            processed |= socket.process(
                cx,
                ip_repr,
                udp_repr,
                udp_payload.clone(),
                is_unicast.then_some(false),
            );
            if processed && is_unicast {
                break;
            }
        }

        processed
    }

    fn generate_icmp_unreachable(
        &mut self,
        phy: &dyn PollPhy,
        ip_repr: &IpRepr,
        mut ip_buffer: VmReader<'_, Infallible>,
        reason: Icmpv4DstUnreachable,
    ) -> Option<TxPacketWithDst> {
        // "An ICMP error message MUST NOT be sent as the result of receiving [..] a datagram
        // destined to an IP broadcast or IP multicast address, or [..] a datagram whose source
        // address does not define a single host."
        // Reference: <https://datatracker.ietf.org/doc/html/rfc1122#page-39>.
        if !self.iface.context().is_unicast(ip_repr.src_addr())
            || !self.iface.context().is_unicast(ip_repr.dst_addr())
        {
            return None;
        }

        if self.iface.context().is_unicast_local(ip_repr.src_addr()) {
            // In this case, the generating ICMP message will have a local IP address as the
            // destination. However, since we don't have the ability to handle ICMP messages, we'll
            // just skip the generation.
            //
            // TODO: Generate the ICMP message here once we're able to handle incoming ICMP
            // messages.
            return None;
        }

        let IpRepr::Ipv4(ipv4_repr) = ip_repr else {
            // TODO: Generate an IPv6 ICMP unreachable message.
            return None;
        };

        // "[..] the ICMP datagram SHOULD contain as much of the original datagram as possible
        // without the length of the ICMP datagram exceeding 576 bytes". See
        // <https://datatracker.ietf.org/doc/html/rfc1812#section-4.3.2.3>.
        let quote_len = ip_buffer
            .remain()
            .min(IPV4_MIN_MTU - IPV4_HEADER_LEN - icmp::HEADER_LEN);
        let mut builder = match phy.alloc_tx_buffer(quote_len) {
            Ok(buffer) => buffer.to_builder(),
            Err(err) => {
                ostd::error!("failed to allocate a network packet: {:?}", err);
                return None;
            }
        };
        let written_len = builder.append_writer().write(&mut ip_buffer);
        debug_assert_eq!(written_len, quote_len);
        builder.commit(written_len);

        let reply_ip_repr = IpRepr::Ipv4(Ipv4Repr {
            src_addr: self
                .iface
                .context()
                .ipv4_addr()
                .unwrap_or(Ipv4Address::UNSPECIFIED),
            dst_addr: ipv4_repr.src_addr,
            next_header: IpProtocol::Icmp,
            payload_len: icmp::HEADER_LEN + quote_len,
            hop_limit: 64,
        });
        let checksum_caps = self.iface.context().checksum_caps();
        let packet = icmp::emit_dst_unreachable(builder.build(), reason, checksum_caps.icmpv4.tx());
        let packet = ip::emit(packet, &reply_ip_repr, checksum_caps.ipv4.tx());

        Some(TxPacketWithDst {
            packet,
            dst_addr: reply_ip_repr.dst_addr(),
        })
    }

    fn emit_udp(
        cx: &smoltcp::iface::Context,
        phy: &dyn PollPhy,
        ip_repr: &IpRepr,
        udp_repr: &UdpRepr,
        payload: &[u8],
    ) -> Option<TxPacketWithDst> {
        let checksum_caps = cx.checksum_caps();

        let packet = Self::copy_payload(phy, payload)?;
        let packet = udp::emit(packet, ip_repr, udp_repr, checksum_caps.udp.tx());
        let packet = ip::emit(packet, ip_repr, checksum_caps.ipv4.tx());

        let mut dst_addr = ip_repr.dst_addr();
        if !cx.is_unicast(dst_addr) {
            // Force the link layer to emit a broadcast link-layer address.
            dst_addr = IpAddress::Ipv4(Ipv4Address::BROADCAST);
        }

        Some(TxPacketWithDst { packet, dst_addr })
    }

    fn copy_payload(phy: &dyn PollPhy, payload: &[u8]) -> Option<TxPacket<ApplicationLayer>> {
        let mut builder = match phy.alloc_tx_buffer(payload.len()) {
            Ok(buffer) => buffer.to_builder(),
            Err(err) => {
                ostd::error!("failed to allocate a network packet: {:?}", err);
                return None;
            }
        };

        let written_len = builder.append_writer().write(&mut VmReader::from(payload));
        debug_assert_eq!(written_len, payload.len());
        builder.commit(written_len);

        Some(builder.build())
    }
}

impl<E: Ext> PollContext<'_, E> {
    pub(super) fn poll_egress(&mut self, device: &mut dyn AnyNetworkDevice, phy: &dyn PollPhy) {
        while device.can_send() {
            let (did_something, packet) = self.dispatch_ip(phy);

            if let Some(packet) = packet
                && let Some(tx_packet) = phy.dispatch(packet, self.iface.context_mut())
                && let Err(err) = device.send(tx_packet)
            {
                ostd::error!("failed to send a network packet: {:?}", err);
                break;
            }

            if !did_something {
                break;
            }
        }
    }

    fn dispatch_ip(&mut self, phy: &dyn PollPhy) -> (bool, Option<TxPacketWithDst>) {
        #[cfg(feature = "tcp")]
        let did_something_tcp = {
            let (did_something, tx_packet) = self.dispatch_tcp(phy);
            if tx_packet.is_some() {
                return (did_something, tx_packet);
            }
            did_something
        };
        #[cfg(not(feature = "tcp"))]
        let did_something_tcp = false;

        let (did_something_udp, tx_packet) = self.dispatch_udp(phy);

        (did_something_tcp || did_something_udp, tx_packet)
    }

    fn dispatch_udp(&mut self, phy: &dyn PollPhy) -> (bool, Option<TxPacketWithDst>) {
        let mut tx_packet = None;
        let mut did_something = false;

        for socket in self.sockets.udp_socket_iter() {
            if !socket.need_dispatch() {
                continue;
            }

            // We set `did_something` even if no packets are actually generated. This is because a
            // timer can expire, but no packets are actually generated.
            did_something = true;

            let mut deferred = None;

            socket.dispatch(
                self.iface.context_mut(),
                |cx, ip_repr, udp_repr, udp_payload| {
                    let is_broadcast = cx.is_broadcast(&ip_repr.dst_addr());
                    if is_broadcast || !cx.is_unicast_local(ip_repr.dst_addr()) {
                        tx_packet = Self::emit_udp(cx, phy, ip_repr, udp_repr, udp_payload);
                        if !is_broadcast {
                            return;
                        }
                    }

                    if !socket.can_process(udp_repr.dst_port) {
                        // TODO: Generate the ICMP message here once we're able to handle incoming ICMP
                        // messages.
                        let _ = Self::process_udp(
                            self.sockets,
                            cx,
                            ip_repr,
                            udp_repr,
                            PacketSlice::from(udp_payload),
                        );
                        return;
                    }

                    // We cannot call `process_udp` now because it may cause deadlocks. We will copy
                    // the payload and call `process_udp` after releasing the socket lock.
                    deferred = Some((ip_repr.clone(), *udp_repr, udp_payload.to_vec()));
                },
            );

            if let Some((ip_repr, udp_repr, payload)) = deferred {
                let _ = Self::process_udp(
                    self.sockets,
                    self.iface.context_mut(),
                    &ip_repr,
                    &udp_repr,
                    PacketSlice::from(payload.as_slice()),
                );
            }

            if tx_packet.is_some() {
                break;
            }
        }

        (did_something, tx_packet)
    }
}
