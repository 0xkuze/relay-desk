//! Routing decisions and IPv4 rewrites for the Windows capture engine. Plain byte handling, so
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

pub fn parse(packet: &[u8]) -> Option<Endpoints> {
    let header_len = usize::from(packet.first()? & 0x0f) * 4;
    let protocol = *packet.get(9)?;
    let transport_len = if protocol == TCP { 20 } else { 8 };
    let is_tcp_or_udp = protocol == TCP || protocol == UDP;
    if packet[0] >> 4 != 4 || header_len < 20 || !is_tcp_or_udp {
        return None;
    }
    if packet.len() < header_len + transport_len {
        return None;
    }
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

/// What the capture does with an outbound packet.
#[derive(Debug, PartialEq)]
pub enum Verdict {
    Pass,
    Relay,
    Drop,
}

/// Other apps' packets pass and Discord's go to the relay. While the owner is unknown the packet
/// is dropped, never passed: TCP resends a SYN about a second later, when the owner is known,
/// and a dropped datagram is ordinary UDP loss.
pub fn verdict(is_discord: Option<bool>) -> Verdict {
    match is_discord {
        Some(false) => Verdict::Pass,
        Some(true) => Verdict::Relay,
        None => Verdict::Drop,
    }
}

/// A SYN without ACK opens a new TCP connection.
pub fn is_connection_start(packet: &[u8], endpoints: &Endpoints) -> bool {
    endpoints.protocol == TCP && packet[endpoints.transport_offset + 13] & 0x12 == 0x02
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
        assert_eq!(verdict(Some(false)), Verdict::Pass);
        assert_eq!(verdict(Some(true)), Verdict::Relay);
        assert_eq!(verdict(None), Verdict::Drop);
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
