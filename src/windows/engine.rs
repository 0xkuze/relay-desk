//! Routes the selected Discord's IPv4 TCP and UDP through the Shadowsocks relay.
//!
//! A socket-layer handle learns which local ports belong to Discord. The network handle sees
//! outbound TCP and UDP to public addresses other than the VPS and passes other apps' packets
//! back unchanged. Discord's IPv6 is dropped, so it falls back to IPv4. Discord's TCP is
//! reflected over loopback into an in-process listener; its UDP goes straight from the capture
//! to the relay. Replies are injected as if they came from the original remote. Discord packets
//! are never passed through, so they are dropped, not sent direct, whenever the relay cannot
//! carry them.

use super::{
    divert::{self, Address, Handle},
    routing::{self, Endpoints, Ipv6Source, Verdict},
    write_status,
};
use crate::{CONNECTED_STATUS, config::Settings};
use anyhow::{Context, Result, anyhow, bail, ensure};
use shadowsocks_service::shadowsocks::{
    ProxyClientStream, ProxySocket, ServerConfig,
    config::ServerType,
    context::{Context as SsContext, SharedContext},
    crypto::CipherKind,
    net::{ConnectOpts, TcpSocketOpts, UdpSocket},
    relay::{Address as Target, udprelay::options::UdpSocketControlData},
};
use std::{
    collections::HashMap,
    convert::Infallible,
    env,
    ffi::c_void,
    io,
    mem::{offset_of, size_of},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    ptr,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::JoinHandle,
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    NetworkManagement::IpHelper::{
        GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCP6TABLE_OWNER_PID,
        MIB_TCPROW_OWNER_PID, MIB_TCPTABLE_OWNER_PID, MIB_UDP6ROW_OWNER_PID,
        MIB_UDP6TABLE_OWNER_PID, MIB_UDPROW_OWNER_PID, MIB_UDPTABLE_OWNER_PID,
        TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
    },
    Networking::WinSock::{AF_INET, AF_INET6},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    },
};

/// LAN, carrier-grade NAT, link-local, multicast and broadcast destinations stay direct.
// WinDivert only negates single tests, so each excluded range is spelled as "below or above".
const PUBLIC_DESTINATION: &str = "(ip.DstAddr < 10.0.0.0 or ip.DstAddr > 10.255.255.255) \
    and (ip.DstAddr < 100.64.0.0 or ip.DstAddr > 100.127.255.255) \
    and (ip.DstAddr < 169.254.0.0 or ip.DstAddr > 169.254.255.255) \
    and (ip.DstAddr < 172.16.0.0 or ip.DstAddr > 172.31.255.255) \
    and (ip.DstAddr < 192.168.0.0 or ip.DstAddr > 192.168.255.255) \
    and ip.DstAddr < 224.0.0.0";
/// Unique local, link-local, site-local and multicast IPv6 destinations (all from fc00::) stay
/// direct.
const PUBLIC_IPV6_DESTINATION: &str = "ipv6.DstAddr < fc00::";
// Loopback events include the relay's own reflected connections, which reuse Discord's ports.
const SOCKET_EVENTS: &str =
    "!loopback and (tcp or udp) and (event == BIND or event == CONNECT or event == CLOSE)";
/// The largest UDP payload an IPv4 datagram can carry.
const MAX_UDP_PAYLOAD: usize = 65_507;
const UDP_SESSION_IDLE: Duration = Duration::from_secs(180);
/// How long a new connection waits for the socket monitor before asking Windows for its owner.
const SOCKET_EVENT_WAIT: Duration = Duration::from_millis(250);

#[derive(Clone, Copy)]
struct Flow {
    local: SocketAddrV4,
    remote: SocketAddrV4,
    interface: (u32, u32),
}

struct Datagram {
    flow: Flow,
    payload: Vec<u8>,
}

struct Engine {
    network: Handle,
    discord: String,
    relay: SocketAddrV4,
    /// Whether each (protocol, local port) belongs to Discord.
    owners: Mutex<HashMap<(u8, u16), bool>>,
    owners_changed: Condvar,
    /// Discord's TCP connections by local port.
    tcp_flows: Mutex<HashMap<u16, Flow>>,
}

/// Runs until a part of the engine fails. Needs administrator rights.
pub fn run(settings: &Settings) -> Result<()> {
    let folder = env::current_exe()?
        .parent()
        .context("Could not find the Relay Desk folder.")?
        .to_owned();
    divert::load(&folder)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let Err(error) = runtime.block_on(serve(settings));
    Err(error)
}

async fn serve(settings: &Settings) -> Result<Infallible> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
    let SocketAddr::V4(relay) = listener.local_addr()? else {
        bail!("The TCP relay must listen on IPv4.");
    };
    // Fragments are captured too, so Discord's cannot slip past; WinDivert finds no TCP or UDP
    // header in a fragment after the first.
    let filter = format!(
        "(tcp or udp or fragment) and ((outbound and !loopback \
         and ((ip and ip.DstAddr != {} and {PUBLIC_DESTINATION}) or (ipv6 and {PUBLIC_IPV6_DESTINATION}))) \
         or (ip and loopback and tcp.SrcPort == {}))",
        settings.server,
        relay.port()
    );
    let engine = Arc::new(Engine {
        network: Handle::open(&filter, divert::LAYER_NETWORK, 0)?,
        discord: settings
            .discord
            .to_str()
            .context("Invalid Discord path.")?
            .to_owned(),
        relay,
        owners: Mutex::default(),
        owners_changed: Condvar::new(),
        tcp_flows: Mutex::default(),
    });
    let sockets = Handle::open(
        SOCKET_EVENTS,
        divert::LAYER_SOCKET,
        divert::FLAG_SNIFF | divert::FLAG_RECV_ONLY,
    )?;

    let (failures, mut failed) = unbounded_channel();
    let (datagrams, received) = unbounded_channel();
    spawn_part(failures.clone(), {
        let engine = engine.clone();
        move || engine.track_sockets(&sockets)
    });
    spawn_part(failures, {
        let engine = engine.clone();
        move || engine.capture(&datagrams)
    });

    let context = SsContext::new_shared(ServerType::Local);
    let server = Arc::new(ServerConfig::new(
        SocketAddr::from((settings.server, settings.server_port)),
        settings.password.clone(),
        CipherKind::AEAD2022_BLAKE3_AES_256_GCM,
    )?);
    write_status(CONNECTED_STATUS);
    tokio::select! {
        result = relay_tcp(listener, engine.clone(), context.clone(), server.clone()) => result,
        result = relay_udp(received, engine, context, server) => result,
        Some(error) = failed.recv() => Err(error),
    }
}

/// Runs a blocking part on its own thread and reports its failure instead of dropping it.
fn spawn_part(
    failures: UnboundedSender<anyhow::Error>,
    part: impl FnOnce() -> Result<Infallible> + Send + 'static,
) {
    thread::spawn(move || {
        let Err(error) = part();
        // The receiver only closes while the engine is already shutting down.
        let _ = failures.send(error);
    });
}

impl Engine {
    fn track_sockets(&self, sockets: &Handle) -> Result<Infallible> {
        loop {
            let (_, event) = sockets
                .recv(&mut [])
                .context("The socket monitor stopped")?;
            let key = (event.socket_protocol(), event.socket_local_port());
            if event.event() == divert::EVENT_SOCKET_CLOSE {
                lock(&self.owners).remove(&key);
            } else {
                let is_discord = self.is_discord_process(event.socket_process());
                lock(&self.owners).insert(key, is_discord);
                self.owners_changed.notify_all();
            }
        }
    }

    fn capture(&self, datagrams: &UnboundedSender<Datagram>) -> Result<Infallible> {
        let mut buffer = vec![0u8; divert::MTU_MAX];
        loop {
            let (len, address) = self
                .network
                .recv(&mut buffer)
                .context("The packet capture stopped")?;
            let packet = &mut buffer[..len];
            if let Some(source) = routing::parse_ipv6(packet) {
                self.filter_ipv6(packet, &address, &source)?;
                continue;
            }
            // What neither parser reads is a fragment or an IPv6 packet with unusual headers.
            // Windows fragments its own packets only after this layer, so these are hand-built
            // and rare; their owner cannot be known, so they are dropped.
            let Some(endpoints) = routing::parse(packet) else {
                continue;
            };
            if address.is_loopback() {
                self.return_tcp(packet, &endpoints);
                continue;
            }
            let is_connection_start = routing::is_connection_start(packet, &endpoints);
            let owner = self.is_discord_port(
                endpoints.protocol,
                endpoints.source.port(),
                is_connection_start,
            )?;
            match routing::verdict(false, owner) {
                Verdict::Pass => {
                    self.pass(packet, &address);
                    continue;
                }
                Verdict::Drop => {
                    if is_connection_start {
                        eprintln!(
                            "Dropped a new TCP connection from {} until its owner is known",
                            endpoints.source
                        );
                    }
                    continue;
                }
                Verdict::Relay => {}
            }
            let flow = Flow {
                local: endpoints.source,
                remote: endpoints.destination,
                interface: address.interface(),
            };
            if endpoints.protocol == routing::TCP {
                self.redirect_tcp(packet, &endpoints, flow, is_connection_start);
            } else {
                let payload = routing::udp_payload(packet, &endpoints).to_vec();
                datagrams
                    .send(Datagram { flow, payload })
                    .context("The UDP relay stopped")?;
            }
        }
    }

    fn filter_ipv6(&self, packet: &[u8], address: &Address, source: &Ipv6Source) -> Result<()> {
        let owner =
            self.is_discord_port(source.protocol, source.port, source.is_connection_start)?;
        if routing::verdict(true, owner) == Verdict::Pass {
            self.pass(packet, address);
            return Ok(());
        }
        if source.is_connection_start {
            let reason = if owner == Some(true) {
                "it belongs to Discord"
            } else {
                "its owner is not known yet"
            };
            eprintln!("Dropped IPv6 TCP from local port {}: {reason}", source.port);
        }
        Ok(())
    }

    /// Sends one of Discord's TCP packets to the relay listener over loopback.
    fn redirect_tcp(
        &self,
        packet: &mut [u8],
        endpoints: &Endpoints,
        flow: Flow,
        is_connection_start: bool,
    ) {
        let port = flow.local.port();
        {
            let mut flows = lock(&self.tcp_flows);
            if is_connection_start || !flows.contains_key(&port) {
                let kind = if is_connection_start {
                    "new"
                } else {
                    "existing"
                };
                eprintln!(
                    "Routing {kind} Discord TCP {} -> {}",
                    flow.local, flow.remote
                );
                flows.insert(port, flow);
            }
        }
        routing::rewrite(
            packet,
            endpoints,
            SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
            self.relay,
        );
        self.inject(packet, &mut Address::loopback());
    }

    /// Turns a relay listener packet back into one from Discord's original remote.
    fn return_tcp(&self, packet: &mut [u8], endpoints: &Endpoints) {
        let Some(flow) = lock(&self.tcp_flows)
            .get(&endpoints.destination.port())
            .copied()
        else {
            return;
        };
        routing::rewrite(packet, endpoints, flow.remote, flow.local);
        self.inject(packet, &mut Address::inbound(flow.interface));
    }

    /// Whether the socket on a local port belongs to Discord, or `None` while nobody can tell yet.
    /// An unknown owner is not remembered, so the next packet asks again.
    fn is_discord_port(
        &self,
        protocol: u8,
        port: u16,
        is_connection_start: bool,
    ) -> Result<Option<bool>> {
        let key = (protocol, port);
        let mut owners = lock(&self.owners);
        if is_connection_start {
            // Windows reports the connect before the SYN leaves, but the socket monitor may not
            // have read it yet, and the connection table can still miss the new socket.
            owners = self
                .owners_changed
                .wait_timeout_while(owners, SOCKET_EVENT_WAIT, |owners| {
                    !owners.contains_key(&key)
                })
                .expect("a panic stops the whole worker, so locks are never poisoned")
                .0;
        }
        if let Some(&known) = owners.get(&key) {
            return Ok(Some(known));
        }
        drop(owners);
        // Sockets opened before the engine started have no event, so ask Windows for the owner.
        let Some(process) = owning_process(protocol, port)? else {
            return Ok(None);
        };
        let is_discord = self.is_discord_process(process);
        lock(&self.owners).insert(key, is_discord);
        Ok(Some(is_discord))
    }

    fn is_discord_process(&self, process: u32) -> bool {
        process_image(process).is_some_and(|image| routing::is_discord_image(&image, &self.discord))
    }

    // A failed injection loses one packet, like loss on the wire; TCP resends and voice tolerates it.
    fn pass(&self, packet: &[u8], address: &Address) {
        let _ = self.network.pass(packet, address);
    }

    fn inject(&self, packet: &mut [u8], address: &mut Address) {
        let _ = self.network.send(packet, address);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .expect("a panic stops the whole worker, so locks are never poisoned")
}

async fn relay_tcp(
    listener: TcpListener,
    engine: Arc<Engine>,
    context: SharedContext,
    server: Arc<ServerConfig>,
) -> Result<Infallible> {
    let options = Arc::new(ConnectOpts {
        tcp: TcpSocketOpts {
            nodelay: true,
            ..Default::default()
        },
        ..Default::default()
    });
    loop {
        let (client, peer) = listener.accept().await.context("The TCP relay stopped")?;
        let Some(flow) = lock(&engine.tcp_flows).get(&peer.port()).copied() else {
            eprintln!(
                "TCP relay: no Discord connection from local port {}",
                peer.port()
            );
            continue;
        };
        tokio::spawn(relay_connection(
            client,
            flow.remote,
            context.clone(),
            server.clone(),
            options.clone(),
        ));
    }
}

/// A connection the VPS cannot carry is closed, so Discord never falls back to a direct path.
async fn relay_connection(
    mut client: TcpStream,
    remote: SocketAddrV4,
    context: SharedContext,
    server: Arc<ServerConfig>,
    options: Arc<ConnectOpts>,
) {
    let _ = client.set_nodelay(true);
    let upstream =
        ProxyClientStream::connect_with_opts(context, &server, SocketAddr::V4(remote), &options)
            .await;
    let mut upstream = match upstream {
        Ok(upstream) => upstream,
        Err(error) => {
            eprintln!("TCP relay to {remote}: could not reach the VPS: {error}");
            return;
        }
    };
    if let Err(error) = tokio::io::copy_bidirectional(&mut client, &mut upstream).await {
        eprintln!("TCP relay to {remote}: {error}");
    }
}

struct UdpSession {
    socket: Arc<ProxySocket<UdpSocket>>,
    control: UdpSocketControlData,
    replies: JoinHandle<()>,
}

async fn relay_udp(
    mut datagrams: UnboundedReceiver<Datagram>,
    engine: Arc<Engine>,
    context: SharedContext,
    server: Arc<ServerConfig>,
) -> Result<Infallible> {
    let mut sessions: HashMap<u16, UdpSession> = HashMap::new();
    while let Some(datagram) = datagrams.recv().await {
        let port = datagram.flow.local.port();
        let is_open = sessions
            .get(&port)
            .is_some_and(|session| !session.replies.is_finished());
        if !is_open {
            // Without a session the datagram is dropped, never sent direct.
            match open_udp_session(&engine, &context, &server, datagram.flow).await {
                Ok(session) => {
                    eprintln!(
                        "Routing Discord UDP {} -> {}",
                        datagram.flow.local, datagram.flow.remote
                    );
                    sessions.insert(port, session)
                }
                Err(error) => {
                    eprintln!("UDP relay from local port {port}: {error:#}");
                    continue;
                }
            };
        }
        let session = sessions
            .get_mut(&port)
            .expect("the session was opened above");
        session.control.packet_id += 1;
        let target = Target::SocketAddress(SocketAddr::V4(datagram.flow.remote));
        // A failed send loses this datagram, like loss on the wire.
        let _ = session
            .socket
            .send_with_ctrl(&target, &session.control, &datagram.payload)
            .await;
    }
    bail!("The packet capture stopped.")
}

/// Each Discord UDP socket gets its own SS2022 session; a reused session id is dropped as a replay.
async fn open_udp_session(
    engine: &Arc<Engine>,
    context: &SharedContext,
    server: &ServerConfig,
    flow: Flow,
) -> Result<UdpSession> {
    let socket = Arc::new(
        ProxySocket::connect(context.clone(), server)
            .await
            .map_err(|error| anyhow!("{error}"))?,
    );
    let mut session_id = [0u8; 8];
    getrandom::fill(&mut session_id)
        .map_err(|error| anyhow!("Could not generate a session: {error}"))?;
    let mut control = UdpSocketControlData::default();
    control.client_session_id = u64::from_le_bytes(session_id);
    let replies = tokio::spawn(return_udp(socket.clone(), engine.clone(), flow));
    Ok(UdpSession {
        socket,
        control,
        replies,
    })
}

/// Injects relay replies as datagrams from their original sender until the session goes idle.
async fn return_udp(socket: Arc<ProxySocket<UdpSocket>>, engine: Arc<Engine>, flow: Flow) {
    let mut buffer = vec![0u8; MAX_UDP_PAYLOAD];
    loop {
        let Ok(received) = tokio::time::timeout(UDP_SESSION_IDLE, socket.recv(&mut buffer)).await
        else {
            return;
        };
        // Skip datagrams that fail authentication, and replies without an IPv4 sender.
        let Ok((len, Target::SocketAddress(SocketAddr::V4(sender)), _)) = received else {
            continue;
        };
        if let Some(mut packet) = routing::udp_packet(sender, flow.local, &buffer[..len]) {
            engine.inject(&mut packet, &mut Address::inbound(flow.interface));
        }
    }
}

fn process_image(process: u32) -> Option<String> {
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, process) };
    if handle.is_null() {
        return None;
    }
    let mut buffer = [0u16; 2048];
    let mut len = buffer.len() as u32;
    let queried = unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) };
    unsafe { CloseHandle(handle) };
    (queried != 0).then(|| String::from_utf16_lossy(&buffer[..len as usize]))
}

/// The process that owns a socket on the local port, if one still does.
fn owning_process(protocol: u8, port: u16) -> Result<Option<u32>> {
    let sockets = if protocol == routing::TCP {
        tcp_sockets()?
    } else {
        udp_sockets()?
    };
    Ok(sockets
        .into_iter()
        .find(|&(row_port, process)| u16::from_be(row_port as u16) == port && process != 0)
        .map(|(_, process)| process))
}

/// The local port and owning process of every TCP socket. Dual-stack sockets are listed with IPv6.
fn tcp_sockets() -> Result<Vec<(u32, u32)>> {
    let table = |family| {
        move |buffer: *mut c_void, size: &mut u32| unsafe {
            GetExtendedTcpTable(buffer, size, 0, family, TCP_TABLE_OWNER_PID_ALL, 0)
        }
    };
    let ipv4 = rows::<MIB_TCPROW_OWNER_PID>(
        offset_of!(MIB_TCPTABLE_OWNER_PID, table),
        table(AF_INET as u32),
    )?;
    let ipv6 = rows::<MIB_TCP6ROW_OWNER_PID>(
        offset_of!(MIB_TCP6TABLE_OWNER_PID, table),
        table(AF_INET6 as u32),
    )?;
    Ok(ipv4
        .iter()
        .map(|row| (row.dwLocalPort, row.dwOwningPid))
        .chain(ipv6.iter().map(|row| (row.dwLocalPort, row.dwOwningPid)))
        .collect())
}

/// The local port and owning process of every UDP socket. Dual-stack sockets are listed with IPv6.
fn udp_sockets() -> Result<Vec<(u32, u32)>> {
    let table = |family| {
        move |buffer: *mut c_void, size: &mut u32| unsafe {
            GetExtendedUdpTable(buffer, size, 0, family, UDP_TABLE_OWNER_PID, 0)
        }
    };
    let ipv4 = rows::<MIB_UDPROW_OWNER_PID>(
        offset_of!(MIB_UDPTABLE_OWNER_PID, table),
        table(AF_INET as u32),
    )?;
    let ipv6 = rows::<MIB_UDP6ROW_OWNER_PID>(
        offset_of!(MIB_UDP6TABLE_OWNER_PID, table),
        table(AF_INET6 as u32),
    )?;
    Ok(ipv4
        .iter()
        .map(|row| (row.dwLocalPort, row.dwOwningPid))
        .chain(ipv6.iter().map(|row| (row.dwLocalPort, row.dwOwningPid)))
        .collect())
}

fn rows<T: Copy>(offset: usize, fetch: impl Fn(*mut c_void, &mut u32) -> u32) -> Result<Vec<T>> {
    let mut bytes = 0;
    fetch(ptr::null_mut(), &mut bytes);
    for _ in 0..3 {
        ensure!(
            bytes > 0 && bytes < 8_000_000,
            "Invalid connection table size."
        );
        let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
        let result = fetch(buffer.as_mut_ptr().cast(), &mut bytes);
        if result == 122 {
            continue;
        }
        if result != 0 {
            return Err(io::Error::from_raw_os_error(result as i32).into());
        }
        let count = buffer[0] as u32 as usize;
        ensure!(
            offset + count * size_of::<T>() <= buffer.len() * 8,
            "Incomplete connection table."
        );
        // Windows lays each row out using the corresponding repr(C) MIB table.
        return Ok(unsafe {
            std::slice::from_raw_parts(buffer.as_ptr().cast::<u8>().add(offset).cast::<T>(), count)
                .to_vec()
        });
    }
    bail!("The connection table changed while it was being read.")
}
