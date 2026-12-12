//! Checks that TCP and UDP both reach the internet through the relay.

use crate::config::Server;
use anyhow::{Context, Result, anyhow, bail, ensure};
use shadowsocks_service::shadowsocks::{
    ProxyClientStream, ProxySocket, ServerConfig, config::ServerType, context::{Context as SsContext, SharedContext},
    crypto::CipherKind, relay::Address, relay::udprelay::options::UdpSocketControlData,
};
use std::{
    net::{Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub struct Report {
    /// Address the internet sees; it should be the VPS, not the user's own connection.
    pub egress_ip: Ipv4Addr,
    pub tcp_ms: u32,
    pub udp_ms: u32,
}

// DNS query for example.com/A, id 0x5244: a reply proves UDP goes out and comes back through the relay.
const DNS_QUERY: &[u8] = b"\x52\x44\x01\x00\x00\x01\x00\x00\x00\x00\x00\x00\x07example\x03com\x00\x00\x01\x00\x01";

pub fn check(server: &Server) -> Result<Report> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    runtime.block_on(check_relay(server))
}

async fn check_relay(server: &Server) -> Result<Report> {
    let context = SsContext::new_shared(ServerType::Local);
    let config = ServerConfig::new(
        SocketAddr::from((server.host, server.port)),
        server.password.clone(),
        CipherKind::AEAD2022_BLAKE3_AES_256_GCM,
    )?;

    let started = Instant::now();
    let egress_ip = check_tcp(&context, &config).await?;
    let tcp_ms = started.elapsed().as_millis() as u32;
    let started = Instant::now();
    check_udp(context, &config).await?;
    Ok(Report {
        egress_ip,
        tcp_ms,
        udp_ms: started.elapsed().as_millis() as u32,
    })
}

/// Fetches this client's public address through the relay, which is the relay's exit address.
async fn check_tcp(context: &SharedContext, config: &ServerConfig) -> Result<Ipv4Addr> {
    let target = Address::DomainNameAddress("checkip.amazonaws.com".into(), 80);
    let response = tokio::time::timeout(Duration::from_secs(10), async {
        let mut stream = ProxyClientStream::connect(context.clone(), config, target)
            .await
            .context("TCP through the relay failed")?;
        stream
            .write_all(b"GET / HTTP/1.0\r\nHost: checkip.amazonaws.com\r\n\r\n")
            .await?;
        let mut response = Vec::new();
        stream
            .read_to_end(&mut response)
            .await
            .context("The relay rejected the key or closed the connection")?;
        anyhow::Ok(response)
    })
    .await
    .context("TCP through the relay did not answer in 10 seconds.")??;
    let response = String::from_utf8_lossy(&response);
    response
        .rsplit("\r\n\r\n")
        .next()
        .unwrap_or_default()
        .trim()
        .parse()
        .context("The relay returned an unexpected answer.")
}

/// Resolves a name through the relay over UDP, the transport Discord voice uses.
async fn check_udp(context: SharedContext, config: &ServerConfig) -> Result<()> {
    let socket = ProxySocket::connect(context, config)
        .await
        .map_err(|error| anyhow!("UDP through the relay failed: {error}"))?;
    let resolver = Address::SocketAddress(SocketAddr::from((Ipv4Addr::new(1, 1, 1, 1), 53)));
    // SS2022 rejects a reused session and packet id as a replay, so each check needs a fresh session.
    let mut control = UdpSocketControlData::default();
    control.client_session_id = getrandom::u64().context("Could not generate a session.")?;
    let mut reply = [0u8; 1500];
    // UDP may drop a datagram, so resend once per second instead of failing on the first loss.
    let length = loop {
        control.packet_id += 1;
        socket
            .send_with_ctrl(&resolver, &control, DNS_QUERY)
            .await
            .map_err(|error| anyhow!("UDP through the relay failed: {error}"))?;
        match tokio::time::timeout(Duration::from_secs(1), socket.recv(&mut reply)).await {
            Ok(received) => {
                break received.map_err(|error| anyhow!("No UDP answer through the relay: {error}"))?.0;
            }
            Err(_) if control.packet_id < 5 => continue,
            Err(_) => bail!("No UDP answer through the relay. Check that the VPS firewall allows UDP."),
        }
    };
    ensure!(
        length > DNS_QUERY.len() && reply[..2] == DNS_QUERY[..2],
        "The UDP answer through the relay was invalid."
    );
    Ok(())
}
