//! Routing decisions and packet rewrites for the Windows capture engine. Plain byte handling, so
//! its tests also run on other platforms.

use std::net::{Ipv4Addr, SocketAddrV4};

pub const TCP: u8 = 6;
pub const UDP: u8 = 17;

/// The protocol and endpoints of an IPv4 TCP or UDP packet.
pub struct Endpoints {
    pub protocol: u8,
    pub source: SocketAddrV4,
    pub destination: SocketAddrV4,
    transport_offset: usize,
}

/// Reads an IPv4 TCP or UDP packet. Fragments are refused: only the first carries the ports,
/// and none of them holds the whole payload.
pub fn parse(packet: &[u8]) -> Option<Endpoints> {
    let (protocol, header_len) = ipv4_transport(packet)?;
    let endpoint = |address: usize, port: usize| {
        SocketAddrV4::new(
            Ipv4Addr::new(
                packet[address],
                packet[address + 1],
                packet[address + 2],
                packet[address + 3],
            ),
            u16::from_be_bytes([packet[port], packet[port + 1]]),
        )
    };
    Some(Endpoints {
        protocol,
        source: endpoint(12, header_len),
        destination: endpoint(16, header_len + 2),
        transport_offset: header_len,
    })
}

/// The local socket of an IPv6 TCP or UDP packet.
pub struct Ipv6Source {
    pub protocol: u8,
    pub port: u16,
    pub is_connection_start: bool,
}

/// Reads an IPv6 TCP or UDP packet. Fragments and unknown extension headers are refused.
pub fn parse_ipv6(packet: &[u8]) -> Option<Ipv6Source> {
    let (protocol, offset) = ipv6_transport(packet)?;
    Some(Ipv6Source {
        protocol,
        port: u16::from_be_bytes([packet[offset], packet[offset + 1]]),
        is_connection_start: is_tcp_syn(packet, protocol, offset),
    })
}

/// The protocol and offset of the TCP or UDP header of an unfragmented IPv4 packet.
fn ipv4_transport(packet: &[u8]) -> Option<(u8, usize)> {
    let header_len = usize::from(packet.first()? & 0x0f) * 4;
    let flags_and_offset = u16::from_be_bytes([*packet.get(6)?, *packet.get(7)?]);
    let is_fragment = flags_and_offset & 0x3fff != 0;
    if packet[0] >> 4 != 4 || header_len < 20 || is_fragment {
        return None;
    }
    tcp_or_udp(packet, *packet.get(9)?, header_len)
}

/// The protocol and offset of the TCP or UDP header of an IPv6 packet.
fn ipv6_transport(packet: &[u8]) -> Option<(u8, usize)> {
    if packet.first()? >> 4 != 6 {
        return None;
    }
    let mut protocol = *packet.get(6)?;
    let mut offset = 40;
    // Hop-by-hop, routing and destination options headers may come before TCP or UDP.
    while matches!(protocol, 0 | 43 | 60) {
        protocol = *packet.get(offset)?;
        offset += (usize::from(*packet.get(offset + 1)?) + 1) * 8;
    }
    tcp_or_udp(packet, protocol, offset)
}

/// Accepts a TCP or UDP header that fits in the packet at the offset.
fn tcp_or_udp(packet: &[u8], protocol: u8, offset: usize) -> Option<(u8, usize)> {
    let header_len = match protocol {
        TCP => 20,
        UDP => 8,
        _ => return None,
    };
    (packet.len() >= offset + header_len).then_some((protocol, offset))
}

/// A SYN without ACK opens a new TCP connection.
fn is_tcp_syn(packet: &[u8], protocol: u8, offset: usize) -> bool {
    protocol == TCP && packet[offset + 13] & 0x12 == 0x02
}

/// What the capture does with an outbound packet.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    Pass,
    Relay,
    Drop,
}

/// Other apps' packets pass. Discord's IPv4 goes to the relay; its IPv6 is dropped, so Discord
/// falls back to IPv4. While the owner is unknown the packet is dropped, never passed: TCP resends
/// a SYN about a second later, when the owner is known, and a dropped datagram is ordinary UDP loss.
pub fn verdict(is_ipv6: bool, is_discord: Option<bool>) -> Verdict {
    match is_discord {
        Some(false) => Verdict::Pass,
        Some(true) if !is_ipv6 => Verdict::Relay,
        _ => Verdict::Drop,
    }
}

pub fn is_connection_start(packet: &[u8], endpoints: &Endpoints) -> bool {
    is_tcp_syn(packet, endpoints.protocol, endpoints.transport_offset)
}

/// Replaces both endpoints in place. The caller recomputes the checksums.
pub fn rewrite(
    packet: &mut [u8],
    endpoints: &Endpoints,
    source: SocketAddrV4,
    destination: SocketAddrV4,
) {
    let ports = endpoints.transport_offset;
    packet[12..16].copy_from_slice(&source.ip().octets());
    packet[16..20].copy_from_slice(&destination.ip().octets());
    packet[ports..ports + 2].copy_from_slice(&source.port().to_be_bytes());
    packet[ports + 2..ports + 4].copy_from_slice(&destination.port().to_be_bytes());
}

pub fn udp_payload<'a>(packet: &'a [u8], endpoints: &Endpoints) -> &'a [u8] {
    &packet[endpoints.transport_offset + 8..]
}

/// Builds an IPv4 UDP datagram with zero checksums, or `None` when the payload cannot fit in one.
pub fn udp_packet(
    source: SocketAddrV4,
    destination: SocketAddrV4,
    payload: &[u8],
) -> Option<Vec<u8>> {
    let total_len = u16::try_from(28 + payload.len()).ok()?;
    let udp_len = total_len - 20;
    let mut packet = Vec::with_capacity(usize::from(total_len));
    // Version 4, 20-byte header, don't fragment, TTL 64.
    packet.extend_from_slice(&[0x45, 0]);
    packet.extend_from_slice(&total_len.to_be_bytes());
    packet.extend_from_slice(&[0, 0, 0x40, 0, 64, UDP, 0, 0]);
    packet.extend_from_slice(&source.ip().octets());
    packet.extend_from_slice(&destination.ip().octets());
    packet.extend_from_slice(&source.port().to_be_bytes());
    packet.extend_from_slice(&destination.port().to_be_bytes());
    packet.extend_from_slice(&udp_len.to_be_bytes());
    packet.extend_from_slice(&[0, 0]);
    packet.extend_from_slice(payload);
    Some(packet)
}

/// Whether a process image is the selected Discord build. Discord runs several processes and
/// updates into sibling `app-1.0.xxxx` folders, so any executable with the selected name under
/// the install root counts.
pub fn is_discord_image(image: &str, selected: &str) -> bool {
    let image = image.to_lowercase();
    let selected = selected.to_lowercase();
    let Some((selected_dir, name)) = selected.rsplit_once('\\') else {
        return false;
    };
    let root = match selected_dir.rsplit_once('\\') {
        Some((parent, folder)) if folder.starts_with("app-") => parent,
        _ => selected_dir,
    };
    image
        .strip_prefix(root)
        .and_then(|rest| rest.strip_prefix('\\'))
        .and_then(|rest| rest.rsplit('\\').next())
        .is_some_and(|image_name| image_name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(text: &str) -> SocketAddrV4 {
        text.parse().unwrap()
    }

    fn tcp_syn(source: SocketAddrV4, destination: SocketAddrV4) -> Vec<u8> {
        let mut packet = udp_packet(source, destination, &[0; 12]).unwrap();
        packet[9] = TCP;
        packet[20 + 12] = 0x50;
        packet[20 + 13] = 0x02;
        packet
    }

    #[test]
    fn rewriting_a_tcp_syn_moves_it_to_the_relay_and_keeps_it_a_connection_start() {
        let mut packet = tcp_syn(
            endpoint("192.168.1.5:50000"),
            endpoint("162.159.130.234:443"),
        );
        let endpoints = parse(&packet).unwrap();
        assert_eq!(endpoints.destination, endpoint("162.159.130.234:443"));
        assert!(is_connection_start(&packet, &endpoints));

        rewrite(
            &mut packet,
            &endpoints,
            endpoint("127.0.0.1:50000"),
            endpoint("127.0.0.1:61000"),
        );
        let moved = parse(&packet).unwrap();
        assert_eq!(
            (moved.protocol, moved.source, moved.destination),
            (
                TCP,
                endpoint("127.0.0.1:50000"),
                endpoint("127.0.0.1:61000")
            )
        );
        assert!(is_connection_start(&packet, &moved));
        packet[20 + 13] = 0x12;
        assert!(!is_connection_start(&packet, &moved));
    }

    #[test]
    fn udp_packets_round_trip_their_endpoints_and_payload() {
        let packet = udp_packet(
            endpoint("66.22.196.10:50004"),
            endpoint("10.0.0.2:61234"),
            b"voice",
        )
        .unwrap();
        let header = [
            0x45, 0, 0, 33, 0, 0, 0x40, 0, 64, UDP, 0, 0, 66, 22, 196, 10, 10, 0, 0, 2, 0xc3, 0x54,
            0xef, 0x32, 0, 13, 0, 0,
        ];
        assert_eq!(packet[..28], header);
        let endpoints = parse(&packet).unwrap();
        assert_eq!(
            (endpoints.protocol, endpoints.source, endpoints.destination),
            (
                UDP,
                endpoint("66.22.196.10:50004"),
                endpoint("10.0.0.2:61234")
            )
        );
        assert_eq!(udp_payload(&packet, &endpoints), b"voice");
        assert!(udp_packet(endpoints.source, endpoints.destination, &[0; 65508]).is_none());
    }

    #[test]
    fn packets_with_an_unknown_owner_are_dropped_not_passed() {
        assert_eq!(verdict(false, Some(false)), Verdict::Pass);
        assert_eq!(verdict(false, Some(true)), Verdict::Relay);
        assert_eq!(verdict(false, None), Verdict::Drop);
    }

    #[test]
    fn discord_ipv6_is_dropped_and_other_ipv6_passes() {
        assert_eq!(verdict(true, Some(true)), Verdict::Drop);
        assert_eq!(verdict(true, Some(false)), Verdict::Pass);
        assert_eq!(verdict(true, None), Verdict::Drop);
    }

    /// An IPv6 header with the given next header, followed by `rest`.
    fn ipv6(next_header: u8, rest: &[u8]) -> Vec<u8> {
        let mut packet = vec![0x60, 0, 0, 0, 0, 0, next_header, 64];
        packet.extend_from_slice(&[0; 32]);
        packet.extend_from_slice(rest);
        packet
    }

    #[test]
    fn ipv6_parse_reads_the_local_port_past_extension_headers() {
        let mut syn = [0u8; 20];
        syn[..2].copy_from_slice(&50_000u16.to_be_bytes());
        syn[13] = 0x02;
        let source = parse_ipv6(&ipv6(TCP, &syn)).unwrap();
        assert_eq!((source.protocol, source.port), (TCP, 50_000));
        assert!(source.is_connection_start);

        let mut hop_by_hop = vec![UDP, 0, 0, 0, 0, 0, 0, 0];
        hop_by_hop.extend_from_slice(&[0xc3, 0x54, 0, 53, 0, 8, 0, 0]);
        let source = parse_ipv6(&ipv6(0, &hop_by_hop)).unwrap();
        assert_eq!((source.protocol, source.port), (UDP, 50_004));
        assert!(!source.is_connection_start);

        syn[13] = 0x12;
        assert!(!parse_ipv6(&ipv6(TCP, &syn)).unwrap().is_connection_start);
    }

    #[test]
    fn ipv6_parse_refuses_fragments_ipv4_and_truncated_headers() {
        let fragment = [UDP, 0, 0, 1, 0, 0, 0, 1, 0xc3, 0x54, 0, 53, 0, 8, 0, 0];
        assert!(parse_ipv6(&ipv6(44, &fragment)).is_none());
        assert!(parse_ipv6(&ipv6(UDP, &[0; 7])).is_none());
        assert!(parse_ipv6(&ipv6(0, &[UDP, 0])).is_none());
        let ipv4 = udp_packet(endpoint("1.1.1.1:1"), endpoint("2.2.2.2:2"), b"").unwrap();
        assert!(parse_ipv6(&ipv4).is_none());
    }

    #[test]
    fn parse_refuses_ipv4_fragments() {
        let mut packet = udp_packet(endpoint("1.1.1.1:1"), endpoint("2.2.2.2:2"), b"").unwrap();
        assert!(parse(&packet).is_some());
        packet[6] = 0x20; // More fragments.
        assert!(parse(&packet).is_none());
        packet[6] = 0;
        packet[7] = 0x10; // A later fragment.
        assert!(parse(&packet).is_none());
    }

    #[test]
    fn parse_skips_other_protocols_and_truncated_headers() {
        let mut packet = udp_packet(endpoint("1.1.1.1:1"), endpoint("2.2.2.2:2"), b"").unwrap();
        assert!(parse(&packet[..27]).is_none());
        packet[9] = 1;
        assert!(parse(&packet).is_none());
    }

    #[test]
    fn discord_images_match_by_name_anywhere_under_the_install_root() {
        let selected = r"C:\Users\Ana\AppData\Local\Discord\app-1.0.9200\Discord.exe";
        assert!(is_discord_image(
            r"C:\Users\Ana\AppData\Local\Discord\app-1.0.9201\DISCORD.EXE",
            selected
        ));
        assert!(is_discord_image(selected, selected));
        assert!(!is_discord_image(
            r"C:\Users\Ana\AppData\Local\Discord\Update.exe",
            selected
        ));
        assert!(!is_discord_image(
            r"C:\Users\Ana\AppData\Local\DiscordCanary\app-1.0.1\Discord.exe",
            selected
        ));
        assert!(!is_discord_image(r"C:\Tools\Discord.exe", selected));
        assert!(!is_discord_image(selected, "Discord.exe"));

        let phoenix = r"C:\Users\Ana\AppData\Local\DiscordPhoenix\app\Discord.exe";
        assert!(is_discord_image(phoenix, phoenix));
        assert!(!is_discord_image(
            r"C:\Users\Ana\AppData\Local\DiscordPhoenix\Discord.exe",
            phoenix
        ));
    }
}
