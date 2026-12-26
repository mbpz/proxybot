//! Rust-native WireGuard data plane for GW-R2 (MIN-17).
//!
//! Protocol security (Noise_IKpsk2 handshake, transport encryption and key
//! rotation) is delegated to `boringtun`. IPv4/TCP and the minimal UDP/53 DNS
//! relay use `smoltcp`. No `wg`, `wireguard-go`, sing-box, Python or Node
//! process is involved.
//!
//! GW-R5 traffic policy is explicit and fail-closed: IPv4 TCP/80 and TCP/443
//! enter the local capture handoff; UDP/53 to the server tunnel address is
//! relayed to the configured upstream; all other UDP (including QUIC/UDP 443)
//! and all IPv6 payloads are dropped and counted per class. No direct UDP NAT
//! or QUIC/DNS decryption is claimed. DNS uses a non-blocking connected UDP
//! socket with a bounded pending map; the main loop never waits for upstream
//! network I/O.

use crate::gateway_handoff::HandoffSigner;
use crate::gateway_transport::{
    HandoffRequest, HandoffStream, PeerContext, PeerHandoff, TrafficPolicy,
};
use crate::wireguard_peer::{
    WireGuardPeerManager, WireGuardRuntimeMaterial, WireGuardServerConfig,
};
use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use boringtun::noise::rate_limiter::RateLimiter;
use boringtun::noise::{Packet, Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use smoltcp::iface::{Config as IfaceConfig, Interface, SocketSet};
use smoltcp::phy::{ChecksumCapabilities, Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{tcp, udp};
use smoltcp::time::Instant as SmolInstant;
use smoltcp::wire::{HardwareAddress, IpAddress, IpCidr};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_UDP_PACKET: usize = 65_535;
const WG_MTU: usize = 1420;
const MAX_TCP_RX: usize = 64 * 1024;
const MAX_TCP_TX: usize = 64 * 1024;
const MAX_PENDING_PROXY: usize = 256 * 1024;
const MAX_EVENTS: usize = 64;
const MAX_DNS_PENDING: usize = 64;
const MAX_DNS_QUERY: usize = 4096;
const DNS_PENDING_TIMEOUT: Duration = Duration::from_secs(3);
const RELOAD_INTERVAL: Duration = Duration::from_millis(250);
const POLL_INTERVAL: Duration = Duration::from_millis(5);

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn monotonic_ms(start: Instant) -> i64 {
    start.elapsed().as_millis() as i64
}

fn decode_key_base64(value: &str) -> Result<[u8; 32]> {
    let decoded = BASE64
        .decode(value.as_bytes())
        .map_err(|_| anyhow!("invalid WireGuard key encoding"))?;
    if decoded.len() != 32 {
        bail!("WireGuard key must decode to 32 bytes");
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&decoded);
    Ok(key)
}

fn parse_cidr(value: &str) -> Result<(Ipv4Addr, u8)> {
    let (address, prefix) = value
        .split_once('/')
        .ok_or_else(|| anyhow!("invalid IPv4 CIDR: {value}"))?;
    let address: Ipv4Addr = address
        .parse()
        .map_err(|_| anyhow!("invalid IPv4 address: {address}"))?;
    let prefix: u8 = prefix
        .parse()
        .map_err(|_| anyhow!("invalid IPv4 prefix: {prefix}"))?;
    if prefix > 32 {
        bail!("invalid IPv4 prefix: {prefix}");
    }
    Ok((address, prefix))
}

fn parse_peer_allowed_ipv4(values: &[String]) -> Vec<(Ipv4Addr, u8)> {
    values
        .iter()
        .filter_map(|value| parse_cidr(value).ok())
        .collect()
}

fn ip_allowed(ip: Ipv4Addr, cidr: &[(Ipv4Addr, u8)]) -> bool {
    cidr.iter().any(|(network, prefix)| {
        let mask = if *prefix == 0 {
            0
        } else {
            u32::MAX << (32 - *prefix)
        };
        (u32::from(ip) & mask) == (u32::from(*network) & mask)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ipv4PolicyClass {
    Http,
    Https,
    Dns,
    BlockedQuic,
    BlockedUdp,
    BlockedOther,
}

fn classify_ipv4_packet(packet: &[u8], server_ip: Ipv4Addr) -> Ipv4PolicyClass {
    if packet.len() < 20 || packet[0] >> 4 != 4 {
        return Ipv4PolicyClass::BlockedOther;
    }
    let header_len = usize::from(packet[0] & 0x0f) * 4;
    if header_len < 20 || packet.len() < header_len + 4 {
        return Ipv4PolicyClass::BlockedOther;
    }
    let protocol = packet[9];
    let destination_ip = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
    let destination_port = u16::from_be_bytes([packet[header_len + 2], packet[header_len + 3]]);
    match protocol {
        6 => match destination_port {
            80 => Ipv4PolicyClass::Http,
            443 => Ipv4PolicyClass::Https,
            _ => Ipv4PolicyClass::BlockedOther,
        },
        17 if destination_ip == server_ip && destination_port == 53 => Ipv4PolicyClass::Dns,
        17 if destination_port == 443 => Ipv4PolicyClass::BlockedQuic,
        17 => Ipv4PolicyClass::BlockedUdp,
        _ => Ipv4PolicyClass::BlockedOther,
    }
}

fn ipv6_udp_destination_port(packet: &[u8]) -> Option<u16> {
    if packet.len() < 48 || packet[0] >> 4 != 6 || packet[6] != 17 {
        return None;
    }
    Some(u16::from_be_bytes([packet[42], packet[43]]))
}

#[derive(Debug, Clone)]
pub struct WireGuardRuntimeConfig {
    pub state_path: PathBuf,
    pub bind_ip: IpAddr,
    /// `None` uses the persisted server listen port; `Some(0)` requests an
    /// ephemeral port (primarily for tests).
    pub listen_port: Option<u16>,
    pub dns_upstream: Option<SocketAddr>,
    pub policy: TrafficPolicy,
    pub max_peers: usize,
    pub max_tcp_connections: usize,
}

#[derive(Debug, Clone)]
pub struct WireGuardPeerStatus {
    pub context: PeerContext,
}

#[derive(Debug, Clone)]
pub struct WireGuardRuntimeStatus {
    pub health: crate::gateway_transport::GatewayHealth,
    pub listen_addr: Option<SocketAddr>,
    pub server_public_key: String,
    pub peers: Vec<WireGuardPeerStatus>,
    pub instance_id: String,
    pub started_at_ms: i64,
    pub last_heartbeat_at_ms: i64,
    pub last_error: Option<String>,
    pub events: Vec<crate::gateway_transport::TransportEvent>,
    pub policy: TrafficPolicy,
    pub traffic_updated_at_ms: i64,
    pub http_captured: u64,
    pub https_captured: u64,
    pub dns_queries: u64,
    pub dns_relayed: u64,
    pub dns_failures: u64,
    pub dns_local_addr: Option<SocketAddr>,
    pub rejected_packets: u64,
    pub ipv6_dropped: u64,
    pub udp_blocked: u64,
    pub quic_blocked: u64,
    pub other_dropped: u64,
    pub unsupported_protocol_dropped: u64,
    pub tcp_accepted: u64,
    pub tcp_completed: u64,
    pub tcp_active: usize,
    pub tcp_dropped: u64,
}

impl WireGuardRuntimeStatus {
    fn new(instance_id: String, started_at_ms: i64, policy: TrafficPolicy) -> Self {
        Self {
            health: crate::gateway_transport::GatewayHealth::Starting,
            listen_addr: None,
            server_public_key: String::new(),
            peers: Vec::new(),
            instance_id,
            started_at_ms,
            last_heartbeat_at_ms: started_at_ms,
            last_error: None,
            events: Vec::new(),
            policy,
            traffic_updated_at_ms: started_at_ms,
            http_captured: 0,
            https_captured: 0,
            dns_queries: 0,
            dns_relayed: 0,
            dns_failures: 0,
            dns_local_addr: None,
            rejected_packets: 0,
            ipv6_dropped: 0,
            udp_blocked: 0,
            quic_blocked: 0,
            other_dropped: 0,
            unsupported_protocol_dropped: 0,
            tcp_accepted: 0,
            tcp_completed: 0,
            tcp_active: 0,
            tcp_dropped: 0,
        }
    }

    pub fn traffic_observability(&self) -> crate::gateway_transport::TrafficObservability {
        crate::gateway_transport::TrafficObservability::wireguard(self)
    }

    fn push_event(&mut self, event: crate::gateway_transport::TransportEvent) {
        if self.events.len() >= MAX_EVENTS {
            self.events.remove(0);
        }
        self.events.push(event);
    }
}

/// In-memory IP device for smoltcp. RX packets are decrypted WireGuard IPv4
/// payloads; TX packets are encrypted by the peer's boringtun Tunn.
struct QueueDevice {
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}

impl QueueDevice {
    fn new() -> Self {
        Self {
            rx: VecDeque::new(),
            tx: VecDeque::new(),
        }
    }
}

struct RxPacket(Vec<u8>);

impl RxToken for RxPacket {
    fn consume<R, F>(self, f: F) -> R
    where
        F: FnOnce(&[u8]) -> R,
    {
        f(&self.0)
    }
}

struct TxPacket<'a>(&'a mut VecDeque<Vec<u8>>);

impl TxToken for TxPacket<'_> {
    fn consume<R, F>(self, len: usize, f: F) -> R
    where
        F: FnOnce(&mut [u8]) -> R,
    {
        let mut buffer = vec![0u8; len];
        let result = f(&mut buffer);
        if self.0.len() < 256 {
            self.0.push_back(buffer);
        }
        result
    }
}

impl Device for QueueDevice {
    type RxToken<'a>
        = RxPacket
    where
        Self: 'a;
    type TxToken<'a>
        = TxPacket<'a>
    where
        Self: 'a;

    fn receive(
        &mut self,
        _timestamp: SmolInstant,
    ) -> Option<(Self::RxToken<'_>, Self::TxToken<'_>)> {
        let packet = self.rx.pop_front()?;
        Some((RxPacket(packet), TxPacket(&mut self.tx)))
    }

    fn transmit(&mut self, _timestamp: SmolInstant) -> Option<Self::TxToken<'_>> {
        Some(TxPacket(&mut self.tx))
    }

    fn capabilities(&self) -> DeviceCapabilities {
        let mut capabilities = DeviceCapabilities::default();
        capabilities.medium = Medium::Ip;
        capabilities.max_transmission_unit = WG_MTU;
        capabilities.checksum = ChecksumCapabilities::default();
        capabilities
    }
}

struct TcpConnection {
    handle: smoltcp::iface::SocketHandle,
    peer_key: String,
    peer_context: PeerContext,
    destination: SocketAddr,
    stream: Option<Box<dyn HandoffStream>>,
    pending_to_proxy: VecDeque<u8>,
    pending_to_peer: VecDeque<u8>,
    proxy_eof: bool,
}

impl HandoffStream for TcpStream {
    fn set_nonblocking_mode(&mut self, nonblocking: bool) -> io::Result<()> {
        self.set_nonblocking(nonblocking)
    }
}

/// R2 local handoff: connect to the existing transparent adapter. The typed
/// PeerContext is delivered to this interface, but the transparent adapter
/// cannot yet receive it; no raw spoofable capture headers are introduced here.
pub struct LocalTransparentHandoff {
    addr: SocketAddr,
    signer: Option<Arc<HandoffSigner>>,
}

impl LocalTransparentHandoff {
    pub fn new(addr: SocketAddr) -> Self {
        Self { addr, signer: None }
    }

    /// Production WireGuard handoff: sign a typed WireGuardPeer token for each
    /// stream using the same instance key file that capture verifies. The raw
    /// token is never logged or persisted in status.
    pub fn with_signer(addr: SocketAddr, signer: Arc<HandoffSigner>) -> Self {
        Self {
            addr,
            signer: Some(signer),
        }
    }

    fn peer_token(&self, peer: &PeerContext) -> io::Result<Option<String>> {
        let Some(signer) = self.signer.as_ref() else {
            return Ok(None);
        };
        if peer.transport != crate::gateway_transport::TransportId::WireGuard
            || peer.identity != crate::gateway_transport::PeerIdentity::TransportConfirmed
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "WireGuard handoff requires a transport-confirmed WireGuard peer",
            ));
        }
        let Some(public_key) = peer.transport_peer_id.as_ref() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "WireGuard handoff peer is missing its public key",
            ));
        };
        let Some(tunnel_addr) = peer.tunnel_addr else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "WireGuard handoff peer is missing its tunnel address",
            ));
        };
        let handoff_peer = crate::gateway_handoff::HandoffPeer::wireguard_peer(
            public_key.clone(),
            tunnel_addr,
            peer.display_name.clone(),
        );
        signer
            .sign(handoff_peer)
            .map(Some)
            .map_err(|_| io::Error::other("sign WireGuard handoff token failed"))
    }
}

impl PeerHandoff for LocalTransparentHandoff {
    fn connect(&self, request: &HandoffRequest) -> io::Result<Box<dyn HandoffStream>> {
        tracing::debug!(
            transport = ?request.peer.transport,
            destination = %request.destination,
            handoff = %self.addr,
            "WireGuard local handoff"
        );
        let token = self.peer_token(&request.peer)?;
        let mut stream = TcpStream::connect(self.addr)?;
        stream.set_nodelay(true)?;
        if let Some(token) = token {
            stream.write_all(format!("PBWG1 {token}\r\n").as_bytes())?;
            stream.flush()?;
        }
        Ok(Box::new(stream))
    }
}

struct PeerRuntime {
    public_key: String,
    name: String,
    tunnel_ip: Ipv4Addr,
    allowed_ips: Vec<(Ipv4Addr, u8)>,
    index: u32,
    tunnel: Tunn,
    endpoint: Option<SocketAddr>,
    last_error: Option<String>,
}

impl PeerRuntime {
    fn context(&self) -> PeerContext {
        PeerContext::wireguard_transport_confirmed(
            self.public_key.clone(),
            IpAddr::V4(self.tunnel_ip),
        )
        .with_display_name(self.name.clone())
    }
}

fn make_peer(
    server_private: &StaticSecret,
    rate_limiter: &Arc<RateLimiter>,
    public_key: &str,
    name: &str,
    tunnel_ip: Ipv4Addr,
    allowed_ips: &[String],
    index: u32,
) -> Result<PeerRuntime> {
    let peer_key_bytes = decode_key_base64(public_key)?;
    let peer_public = PublicKey::from(peer_key_bytes);
    let tunn = Tunn::new(
        server_private.clone(),
        peer_public,
        None,
        None,
        index,
        Some(rate_limiter.clone()),
    );
    Ok(PeerRuntime {
        public_key: public_key.to_string(),
        name: name.to_string(),
        tunnel_ip,
        allowed_ips: parse_peer_allowed_ipv4(allowed_ips),
        index,
        tunnel: tunn,
        endpoint: None,
        last_error: None,
    })
}

struct LoadedMaterial {
    server_private: StaticSecret,
    server_public: PublicKey,
    server_public_key: String,
    server_ip: Ipv4Addr,
    server_prefix: u8,
    listen_port: u16,
    peers: Vec<WireGuardRuntimePeer>,
}

use crate::wireguard_peer::WireGuardRuntimePeer;

fn load_material(path: &Path) -> Result<LoadedMaterial> {
    let manager = match WireGuardPeerManager::open_existing(path) {
        Ok(manager) => manager,
        Err(_) => WireGuardPeerManager::open_or_init(path, WireGuardServerConfig::default())
            .map_err(|error| anyhow!("open WireGuard peer state: {error}"))?,
    };
    let material: WireGuardRuntimeMaterial = manager
        .runtime_material()
        .map_err(|error| anyhow!("read WireGuard runtime material: {error}"))?;
    material_to_loaded(&material)
}

/// Side-effect-free readiness check for the WireGuard backend. Starting the
/// runtime itself may initialize default peer state; preflight refuses to
/// create a fresh secret file implicitly.
pub(crate) fn preflight_state(path: &Path) -> Result<()> {
    if !path.exists() {
        bail!(
            "WireGuard peer state not initialized at {}; add peers with the gateway peer CLI first",
            path.display()
        );
    }
    let manager = WireGuardPeerManager::open_existing(path)
        .map_err(|error| anyhow!("open WireGuard peer state: {error}"))?;
    manager
        .runtime_material()
        .map(|_| ())
        .map_err(|error| anyhow!("read WireGuard runtime material: {error}"))
}

fn material_to_loaded(material: &WireGuardRuntimeMaterial) -> Result<LoadedMaterial> {
    let private_bytes = decode_key_base64(material.server_private_key_base64())?;
    let public_bytes = decode_key_base64(&material.server_public_key)?;
    let (server_ip, server_prefix) = parse_cidr(&material.server_address)?;
    Ok(LoadedMaterial {
        server_private: StaticSecret::from(private_bytes),
        server_public: PublicKey::from(public_bytes),
        server_public_key: material.server_public_key.clone(),
        server_ip,
        server_prefix,
        listen_port: material.listen_port,
        peers: material.peers.clone(),
    })
}

struct Worker {
    config: WireGuardRuntimeConfig,
    udp: UdpSocket,
    handoff: Arc<dyn PeerHandoff>,
    device: QueueDevice,
    iface: Interface,
    sockets: SocketSet<'static>,
    tcp_listeners: Vec<(u16, smoltcp::iface::SocketHandle)>,
    tcp_connections: Vec<TcpConnection>,
    dns_socket: smoltcp::iface::SocketHandle,
    dns_upstream_socket: Option<UdpSocket>,
    dns_pending: HashMap<u16, PendingDns>,
    next_dns_txid: u16,
    start: Instant,
    server_private: StaticSecret,
    server_public: PublicKey,
    server_public_key: String,
    peers: Vec<PeerRuntime>,
    next_peer_index: u32,
    rate_limiter: Arc<RateLimiter>,
    shared: Arc<Mutex<WireGuardRuntimeStatus>>,
    server_ip: Ipv4Addr,
    last_error: Option<String>,
    http_captured: u64,
    https_captured: u64,
    dns_queries: u64,
    dns_relayed: u64,
    dns_failures: u64,
    rejected_packets: u64,
    ipv6_dropped: u64,
    udp_blocked: u64,
    quic_blocked: u64,
    other_dropped: u64,
    unsupported_protocol_dropped: u64,
    tcp_accepted: u64,
    tcp_completed: u64,
    tcp_dropped: u64,
}

#[derive(Debug)]
struct PendingDns {
    original_id: [u8; 2],
    metadata: udp::UdpMetadata,
    sent_at: Instant,
}

fn add_tcp_listener(
    sockets: &mut SocketSet<'static>,
    port: u16,
) -> Result<smoltcp::iface::SocketHandle> {
    let mut socket = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0u8; MAX_TCP_RX]),
        tcp::SocketBuffer::new(vec![0u8; MAX_TCP_TX]),
    );
    socket
        .listen(port)
        .map_err(|error| anyhow!("listen TCP/{port}: {error:?}"))?;
    Ok(sockets.add(socket))
}

fn add_dns_socket(sockets: &mut SocketSet<'static>) -> Result<smoltcp::iface::SocketHandle> {
    let mut socket = udp::Socket::new(
        udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 8], vec![0u8; 8192]),
        udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 8], vec![0u8; 8192]),
    );
    socket
        .bind(53)
        .map_err(|error| anyhow!("bind UDP/53: {error}"))?;
    Ok(sockets.add(socket))
}

fn ip_from_smoltcp(addr: IpAddress) -> IpAddr {
    match addr {
        IpAddress::Ipv4(addr) => IpAddr::V4(addr),
    }
}

fn connect_dns_upstream(upstream: Option<SocketAddr>) -> Result<Option<UdpSocket>> {
    let Some(upstream) = upstream else {
        return Ok(None);
    };
    let bind = if upstream.is_ipv4() {
        SocketAddr::from(([0, 0, 0, 0], 0))
    } else {
        SocketAddr::from(([0u16, 0, 0, 0, 0, 0, 0, 0], 0))
    };
    let socket = UdpSocket::bind(bind).context("bind DNS upstream socket")?;
    socket
        .connect(upstream)
        .with_context(|| format!("connect DNS upstream {upstream}"))?;
    socket
        .set_nonblocking(true)
        .context("set DNS upstream nonblocking")?;
    Ok(Some(socket))
}

impl Worker {
    fn new(
        config: WireGuardRuntimeConfig,
        handoff: Arc<dyn PeerHandoff>,
        shared: Arc<Mutex<WireGuardRuntimeStatus>>,
    ) -> Result<Self> {
        let loaded = load_material(&config.state_path)?;
        let bind_port = config.listen_port.unwrap_or(loaded.listen_port);
        let udp = UdpSocket::bind(SocketAddr::new(config.bind_ip, bind_port))
            .with_context(|| format!("bind WireGuard UDP {bind_port}"))?;
        udp.set_nonblocking(true)
            .context("set WireGuard UDP nonblocking")?;
        let actual_addr = udp
            .local_addr()
            .context("read WireGuard UDP local address")?;
        let start = Instant::now();
        let mut device = QueueDevice::new();
        let mut iface_config = IfaceConfig::new(HardwareAddress::Ip);
        iface_config.random_seed = ((now_ms() as u64) << 1) ^ u64::from(std::process::id());
        let mut iface = Interface::new(iface_config, &mut device, SmolInstant::from_millis(0));
        let mut address_result = Ok(());
        iface.update_ip_addrs(|addrs| {
            address_result = addrs
                .push(IpCidr::new(
                    IpAddress::Ipv4(loaded.server_ip),
                    loaded.server_prefix,
                ))
                .map_err(|_| anyhow!("add WireGuard server address to smoltcp interface"));
        });
        address_result?;
        iface.set_any_ip(true);
        let _ = iface.routes_mut().add_default_ipv4_route(loaded.server_ip);

        let mut sockets = SocketSet::new(Vec::new());
        let dns_socket = add_dns_socket(&mut sockets)?;
        let mut tcp_listeners = Vec::new();
        for port in [80u16, 443u16] {
            tcp_listeners.push((port, add_tcp_listener(&mut sockets, port)?));
        }
        let rate_limiter = Arc::new(RateLimiter::new(&loaded.server_public, 10));
        let dns_upstream_socket = connect_dns_upstream(config.dns_upstream)?;
        let mut peers = Vec::new();
        let mut next_peer_index = 1u32;
        let total_peers = loaded.peers.len();
        for peer in loaded.peers.into_iter().take(config.max_peers) {
            let index = next_peer_index;
            next_peer_index = next_peer_index.wrapping_add(1).max(1);
            peers.push(make_peer(
                &loaded.server_private,
                &rate_limiter,
                &peer.public_key,
                &peer.name,
                peer.tunnel_ip,
                &peer.allowed_ips,
                index,
            )?);
        }
        let peer_limit_error = if total_peers > peers.len() {
            Some(format!(
                "WireGuard peer list truncated at configured max_peers={}",
                config.max_peers
            ))
        } else {
            None
        };
        {
            let mut status = shared
                .lock()
                .map_err(|_| anyhow!("WireGuard status lock poisoned"))?;
            status.health = crate::gateway_transport::GatewayHealth::Running;
            status.listen_addr = Some(actual_addr);
            status.server_public_key = loaded.server_public_key.clone();
            status.policy = config.policy;
            let initialized_at = now_ms();
            status.last_heartbeat_at_ms = initialized_at;
            status.traffic_updated_at_ms = initialized_at;
            status.last_error = peer_limit_error.clone();
            status.dns_local_addr = dns_upstream_socket
                .as_ref()
                .and_then(|socket| socket.local_addr().ok());
            status.peers = peers
                .iter()
                .map(|peer| WireGuardPeerStatus {
                    context: peer.context(),
                })
                .collect();
            let instance_id = status.instance_id.clone();
            status.push_event(crate::gateway_transport::TransportEvent::Started {
                transport: crate::gateway_transport::TransportId::WireGuard,
                instance_id: Some(instance_id),
            });
        }
        Ok(Self {
            config,
            udp,
            handoff,
            device,
            iface,
            sockets,
            tcp_listeners,
            tcp_connections: Vec::new(),
            dns_socket,
            dns_upstream_socket,
            dns_pending: HashMap::new(),
            next_dns_txid: 0,
            start,
            server_private: loaded.server_private,
            server_public: loaded.server_public,
            server_public_key: loaded.server_public_key,
            peers,
            next_peer_index,
            rate_limiter,
            shared,
            server_ip: loaded.server_ip,
            last_error: peer_limit_error,
            http_captured: 0,
            https_captured: 0,
            dns_queries: 0,
            dns_relayed: 0,
            dns_failures: 0,
            rejected_packets: 0,
            ipv6_dropped: 0,
            udp_blocked: 0,
            quic_blocked: 0,
            other_dropped: 0,
            unsupported_protocol_dropped: 0,
            tcp_accepted: 0,
            tcp_completed: 0,
            tcp_dropped: 0,
        })
    }

    fn run(mut self, stop: Arc<AtomicBool>) {
        let mut last_reload = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            let now = SmolInstant::from_millis(monotonic_ms(self.start));
            let _ = self.iface.poll(now, &mut self.device, &mut self.sockets);
            self.drain_device_tx();
            self.poll_udp_rx();
            self.poll_dns();
            self.poll_tcp();
            self.poll_tunnel_timers();
            let now = SmolInstant::from_millis(monotonic_ms(self.start));
            let _ = self.iface.poll(now, &mut self.device, &mut self.sockets);
            self.drain_device_tx();
            if last_reload.elapsed() >= RELOAD_INTERVAL {
                self.reload_peers();
                last_reload = Instant::now();
            }
            self.publish(false);
            thread::sleep(POLL_INTERVAL);
        }
        self.shutdown();
        self.publish(true);
    }

    fn shutdown(&mut self) {
        for connection in self.tcp_connections.drain(..) {
            let _ = self.sockets.remove(connection.handle);
        }
    }

    fn drain_device_tx(&mut self) {
        while let Some(packet) = self.device.tx.front().cloned() {
            self.device.tx.pop_front();
            let Some(destination) = Tunn::dst_address(&packet) else {
                self.other_dropped += 1;
                self.unsupported_protocol_dropped += 1;
                continue;
            };
            let Some(peer_index) = self
                .peers
                .iter()
                .position(|peer| IpAddr::V4(peer.tunnel_ip) == destination)
            else {
                self.other_dropped += 1;
                self.unsupported_protocol_dropped += 1;
                continue;
            };
            let mut output = vec![0u8; MAX_UDP_PACKET];
            let mut network_packets = Vec::new();
            {
                let peer = &mut self.peers[peer_index];
                let result = peer.tunnel.encapsulate(&packet, &mut output);
                match result {
                    TunnResult::WriteToNetwork(data) => network_packets.push(data.to_vec()),
                    TunnResult::Done => {}
                    TunnResult::Err(error) => {
                        peer.last_error = Some(format!("wireguard encapsulate: {error:?}"));
                    }
                    TunnResult::WriteToTunnelV4(_, _) | TunnResult::WriteToTunnelV6(_, _) => {}
                }
                if let Some(endpoint) = peer.endpoint {
                    for datagram in network_packets {
                        let _ = self.udp.send_to(&datagram, endpoint);
                    }
                }
            }
        }
    }

    fn poll_udp_rx(&mut self) {
        let mut buffer = vec![0u8; MAX_UDP_PACKET];
        for _ in 0..64 {
            let (length, source) = match self.udp.recv_from(&mut buffer) {
                Ok(value) => value,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    self.last_error = Some(format!("WireGuard UDP receive: {error}"));
                    break;
                }
            };
            let datagram = buffer[..length].to_vec();
            self.handle_datagram(source, &datagram);
        }
    }

    fn poll_tunnel_timers(&mut self) {
        let mut output = Vec::new();
        for peer in &mut self.peers {
            let mut buffer = vec![0u8; MAX_UDP_PACKET];
            for _ in 0..8 {
                match peer.tunnel.update_timers(&mut buffer) {
                    TunnResult::WriteToNetwork(packet) => {
                        if let Some(endpoint) = peer.endpoint {
                            output.push((endpoint, packet.to_vec()));
                        }
                    }
                    TunnResult::Err(error) => {
                        peer.last_error = Some(format!("wireguard timers: {error:?}"));
                        break;
                    }
                    TunnResult::Done => break,
                    TunnResult::WriteToTunnelV4(_, _) | TunnResult::WriteToTunnelV6(_, _) => break,
                }
            }
        }
        for (endpoint, packet) in output {
            let _ = self.udp.send_to(&packet, endpoint);
        }
    }

    fn handle_datagram(&mut self, source: SocketAddr, datagram: &[u8]) {
        let parsed = match Tunn::parse_incoming_packet(datagram) {
            Ok(packet) => packet,
            Err(_) => {
                self.rejected_packets += 1;
                return;
            }
        };
        let peer_index = match &parsed {
            Packet::HandshakeInit(initiation) => {
                match boringtun::noise::handshake::parse_handshake_anon(
                    &self.server_private,
                    &self.server_public,
                    initiation,
                ) {
                    Ok(half) => {
                        let key = BASE64.encode(half.peer_static_public);
                        self.peers.iter().position(|peer| peer.public_key == key)
                    }
                    Err(_) => None,
                }
            }
            Packet::HandshakeResponse(response) => {
                let index = response.receiver_idx >> 8;
                self.peers.iter().position(|peer| peer.index == index)
            }
            Packet::PacketCookieReply(reply) => {
                let index = reply.receiver_idx >> 8;
                self.peers.iter().position(|peer| peer.index == index)
            }
            Packet::PacketData(data) => {
                let index = data.receiver_idx >> 8;
                self.peers.iter().position(|peer| peer.index == index)
            }
        };
        let Some(peer_index) = peer_index else {
            self.rejected_packets += 1;
            return;
        };
        self.decapsulate_peer(peer_index, source, datagram);
    }

    fn decapsulate_peer(&mut self, peer_index: usize, source: SocketAddr, datagram: &[u8]) {
        let mut destination = vec![0u8; MAX_UDP_PACKET];
        let mut network_packets = Vec::new();
        let mut tunnel_packets = Vec::new();
        let mut error = None;
        let mut first = true;
        {
            let peer = &mut self.peers[peer_index];
            for _ in 0..64 {
                let result = peer.tunnel.decapsulate(
                    if first { Some(source.ip()) } else { None },
                    if first { datagram } else { &[] },
                    &mut destination,
                );
                first = false;
                match result {
                    TunnResult::Done => break,
                    TunnResult::Err(wireguard_error) => {
                        self.rejected_packets += 1;
                        error = Some(format!("wireguard decapsulate: {wireguard_error:?}"));
                        break;
                    }
                    TunnResult::WriteToNetwork(packet) => {
                        network_packets.push(packet.to_vec());
                    }
                    TunnResult::WriteToTunnelV4(packet, source_ip) => {
                        let allowed =
                            source_ip == peer.tunnel_ip || ip_allowed(source_ip, &peer.allowed_ips);
                        if !allowed {
                            self.rejected_packets += 1;
                            error = Some("WireGuard packet source outside peer AllowedIPs".into());
                        } else {
                            match classify_ipv4_packet(packet, self.server_ip) {
                                Ipv4PolicyClass::Http
                                | Ipv4PolicyClass::Https
                                | Ipv4PolicyClass::Dns => tunnel_packets.push(packet.to_vec()),
                                Ipv4PolicyClass::BlockedQuic => {
                                    self.udp_blocked += 1;
                                    self.quic_blocked += 1;
                                    self.unsupported_protocol_dropped += 1;
                                    error = Some(
                                        "WireGuard IPv4 QUIC/UDP 443 blocked by fail-closed policy; packet dropped"
                                            .into(),
                                    );
                                }
                                Ipv4PolicyClass::BlockedUdp => {
                                    self.udp_blocked += 1;
                                    self.unsupported_protocol_dropped += 1;
                                    error = Some(
                                        "WireGuard IPv4 non-DNS UDP blocked by fail-closed policy; packet dropped"
                                            .into(),
                                    );
                                }
                                Ipv4PolicyClass::BlockedOther => {
                                    self.other_dropped += 1;
                                    self.unsupported_protocol_dropped += 1;
                                    error = Some(
                                        "WireGuard IPv4 traffic outside TCP 80/443 or UDP/53 relay blocked by fail-closed policy; packet dropped"
                                            .into(),
                                    );
                                }
                            }
                        }
                    }
                    TunnResult::WriteToTunnelV6(packet, _) => {
                        self.ipv6_dropped += 1;
                        if let Some(port) = ipv6_udp_destination_port(packet) {
                            self.udp_blocked += 1;
                            if port == 443 {
                                self.quic_blocked += 1;
                            }
                        }
                        error = Some(
                            "WireGuard IPv6 payload blocked (IPv4-first fail-closed policy)".into(),
                        );
                    }
                }
            }
            peer.endpoint = Some(source);
            if error.is_some() {
                peer.last_error = error;
            } else {
                peer.last_error = None;
            }
        }
        for packet in network_packets {
            let _ = self.udp.send_to(&packet, source);
        }
        for packet in tunnel_packets {
            self.device.rx.push_back(packet);
        }
    }

    fn poll_dns(&mut self) {
        self.poll_dns_responses();
        let now = Instant::now();
        let expired: Vec<u16> = self
            .dns_pending
            .iter()
            .filter_map(|(id, pending)| {
                (now.duration_since(pending.sent_at) >= DNS_PENDING_TIMEOUT).then_some(*id)
            })
            .collect();
        for id in expired {
            self.dns_pending.remove(&id);
            self.dns_failures += 1;
        }
        for _ in 0..16 {
            let received = {
                let socket = self.sockets.get_mut::<udp::Socket>(self.dns_socket);
                match socket.recv() {
                    Ok((data, metadata)) => Some((data.to_vec(), metadata)),
                    Err(_) => None,
                }
            };
            let Some((query, metadata)) = received else {
                break;
            };
            self.dns_queries += 1;
            if query.len() < 12 || query.len() > MAX_DNS_QUERY || query[2] & 0x80 != 0 {
                self.dns_failures += 1;
                continue;
            }
            if self.dns_pending.len() >= MAX_DNS_PENDING {
                self.dns_failures += 1;
                self.last_error = Some("DNS pending queue is full; dropping query".into());
                continue;
            }
            let Some(upstream) = self.dns_upstream_socket.as_ref() else {
                self.dns_failures += 1;
                continue;
            };
            let id = loop {
                self.next_dns_txid = self.next_dns_txid.wrapping_add(1);
                if self.next_dns_txid != 0 && !self.dns_pending.contains_key(&self.next_dns_txid) {
                    break self.next_dns_txid;
                }
            };
            let mut outgoing = query.clone();
            outgoing[0..2].copy_from_slice(&id.to_be_bytes());
            let send_result = upstream.send(&outgoing);
            match send_result {
                Ok(length) if length == outgoing.len() => {
                    self.dns_pending.insert(
                        id,
                        PendingDns {
                            original_id: [query[0], query[1]],
                            metadata,
                            sent_at: Instant::now(),
                        },
                    );
                }
                Ok(_) => {
                    self.dns_failures += 1;
                }
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.kind() == io::ErrorKind::Interrupted =>
                {
                    self.dns_failures += 1;
                }
                Err(error) => {
                    self.dns_failures += 1;
                    self.last_error = Some(format!("DNS upstream send: {error}"));
                }
            }
        }
    }

    fn poll_dns_responses(&mut self) {
        if self.dns_upstream_socket.is_none() {
            return;
        }
        let mut buffer = vec![0u8; MAX_UDP_PACKET];
        for _ in 0..64 {
            let receive_result = self
                .dns_upstream_socket
                .as_ref()
                .map(|socket| socket.recv(&mut buffer));
            let Some(receive_result) = receive_result else {
                break;
            };
            match receive_result {
                Ok(length) => {
                    if length < 12 {
                        self.dns_failures += 1;
                        continue;
                    }
                    let id = u16::from_be_bytes([buffer[0], buffer[1]]);
                    let Some(pending) = self.dns_pending.remove(&id) else {
                        self.dns_failures += 1;
                        continue;
                    };
                    buffer[0..2].copy_from_slice(&pending.original_id);
                    let socket = self.sockets.get_mut::<udp::Socket>(self.dns_socket);
                    if socket
                        .send_slice(&buffer[..length], pending.metadata)
                        .is_err()
                    {
                        self.dns_failures += 1;
                    } else {
                        self.dns_relayed += 1;
                    }
                }
                Err(error)
                    if error.kind() == io::ErrorKind::WouldBlock
                        || error.kind() == io::ErrorKind::Interrupted =>
                {
                    break;
                }
                Err(error) => {
                    self.dns_failures += 1;
                    self.last_error = Some(format!("DNS upstream receive: {error}"));
                    break;
                }
            }
        }
    }

    fn poll_tcp(&mut self) {
        let mut listener_index = 0;
        while listener_index < self.tcp_listeners.len() {
            let (port, handle) = self.tcp_listeners[listener_index];
            let (state, remote, local) = {
                let socket = self.sockets.get_mut::<tcp::Socket>(handle);
                (
                    socket.state(),
                    socket.remote_endpoint(),
                    socket.local_endpoint(),
                )
            };
            if state == tcp::State::Listen {
                listener_index += 1;
                continue;
            }
            self.tcp_listeners.remove(listener_index);
            match add_tcp_listener(&mut self.sockets, port) {
                Ok(replacement) => self.tcp_listeners.push((port, replacement)),
                Err(error) => self.last_error = Some(format!("{error:#}")),
            }
            let Some((remote, local)) = remote.zip(local) else {
                let socket = self.sockets.get_mut::<tcp::Socket>(handle);
                socket.abort();
                self.tcp_dropped += 1;
                continue;
            };
            let remote_ip = ip_from_smoltcp(remote.addr);
            let Some(peer_index) = self
                .peers
                .iter()
                .position(|peer| IpAddr::V4(peer.tunnel_ip) == remote_ip)
            else {
                let socket = self.sockets.get_mut::<tcp::Socket>(handle);
                socket.abort();
                self.tcp_dropped += 1;
                continue;
            };
            if self.tcp_connections.len() >= self.config.max_tcp_connections {
                let socket = self.sockets.get_mut::<tcp::Socket>(handle);
                socket.abort();
                self.tcp_dropped += 1;
                continue;
            }
            let peer = &self.peers[peer_index];
            self.tcp_connections.push(TcpConnection {
                handle,
                peer_key: peer.public_key.clone(),
                peer_context: peer.context(),
                destination: SocketAddr::new(ip_from_smoltcp(local.addr), local.port),
                stream: None,
                pending_to_proxy: VecDeque::new(),
                pending_to_peer: VecDeque::new(),
                proxy_eof: false,
            });
        }

        let mut index = 0;
        while index < self.tcp_connections.len() {
            let mut remove = false;
            let mut abort = false;
            {
                let connection = &mut self.tcp_connections[index];
                let peer_active = self
                    .peers
                    .iter()
                    .any(|peer| peer.public_key == connection.peer_key);
                let socket = self.sockets.get_mut::<tcp::Socket>(connection.handle);
                if !peer_active {
                    socket.abort();
                    abort = true;
                } else if matches!(socket.state(), tcp::State::Closed | tcp::State::TimeWait)
                    && !socket.is_active()
                {
                    remove = true;
                } else {
                    if socket.state() == tcp::State::Established && connection.stream.is_none() {
                        let request = HandoffRequest {
                            peer: connection.peer_context.clone(),
                            destination: connection.destination,
                        };
                        match self.handoff.connect(&request) {
                            Ok(mut stream) => match stream.set_nonblocking_mode(true) {
                                Ok(()) => {
                                    connection.stream = Some(stream);
                                    self.tcp_accepted += 1;
                                    match connection.destination.port() {
                                        80 => self.http_captured += 1,
                                        443 => self.https_captured += 1,
                                        _ => {}
                                    }
                                }
                                Err(error) => {
                                    connection.peer_context.last_error =
                                        Some(format!("handoff nonblocking: {error}"));
                                    socket.abort();
                                    abort = true;
                                }
                            },
                            Err(error) => {
                                connection.peer_context.last_error =
                                    Some(format!("handoff connect: {error}"));
                                socket.abort();
                                abort = true;
                            }
                        }
                    }
                    if let Some(stream) = connection.stream.as_mut() {
                        let mut buffer = [0u8; 8192];
                        while socket.can_recv()
                            && connection.pending_to_proxy.len() < MAX_PENDING_PROXY
                        {
                            match socket.recv_slice(&mut buffer) {
                                Ok(0) => break,
                                Ok(length) => connection.pending_to_proxy.extend(&buffer[..length]),
                                Err(_) => break,
                            }
                        }
                        while !connection.pending_to_proxy.is_empty() && !abort {
                            let write_result = {
                                let slice = connection.pending_to_proxy.make_contiguous();
                                stream.write(slice)
                            };
                            match write_result {
                                Ok(0) => break,
                                Ok(written) => {
                                    connection.pending_to_proxy.drain(..written);
                                }
                                Err(error)
                                    if error.kind() == io::ErrorKind::WouldBlock
                                        || error.kind() == io::ErrorKind::Interrupted =>
                                {
                                    break;
                                }
                                Err(_) => abort = true,
                            }
                        }
                        if !abort {
                            while connection.pending_to_peer.len() < MAX_PENDING_PROXY {
                                match stream.read(&mut buffer) {
                                    Ok(0) => {
                                        connection.proxy_eof = true;
                                        break;
                                    }
                                    Ok(length) => {
                                        connection.pending_to_peer.extend(&buffer[..length]);
                                    }
                                    Err(error)
                                        if error.kind() == io::ErrorKind::WouldBlock
                                            || error.kind() == io::ErrorKind::Interrupted =>
                                    {
                                        break;
                                    }
                                    Err(_) => {
                                        abort = true;
                                        break;
                                    }
                                }
                            }
                        }
                        while !abort && !connection.pending_to_peer.is_empty() && socket.can_send()
                        {
                            let sent = {
                                let slice = connection.pending_to_peer.make_contiguous();
                                socket.send_slice(slice)
                            };
                            match sent {
                                Ok(length) => {
                                    connection.pending_to_peer.drain(..length);
                                }
                                Err(_) => {
                                    abort = true;
                                }
                            }
                        }
                        if connection.proxy_eof
                            && connection.pending_to_proxy.is_empty()
                            && connection.pending_to_peer.is_empty()
                            && socket.may_send()
                        {
                            socket.close();
                        }
                    }
                    if matches!(socket.state(), tcp::State::Closed | tcp::State::TimeWait)
                        && !socket.is_active()
                    {
                        remove = true;
                    }
                }
            }
            if abort || remove {
                if abort {
                    self.tcp_dropped += 1;
                }
                let connection = self.tcp_connections.remove(index);
                let _ = self.sockets.remove(connection.handle);
                if remove {
                    self.tcp_completed += 1;
                }
                continue;
            }
            index += 1;
        }
    }

    fn reload_peers(&mut self) {
        let loaded = match load_material(&self.config.state_path) {
            Ok(loaded) => loaded,
            Err(error) => {
                self.last_error = Some(format!("reload WireGuard peers: {error:#}"));
                return;
            }
        };
        if loaded.server_public_key != self.server_public_key {
            self.last_error =
                Some("WireGuard server key rotated; restart transport to adopt the new key".into());
            return;
        }
        let total = loaded.peers.len();
        let active: Vec<_> = loaded
            .peers
            .into_iter()
            .take(self.config.max_peers)
            .collect();
        let mut old = std::mem::take(&mut self.peers);
        let mut peers = Vec::with_capacity(active.len());
        for remote in active {
            if let Some(position) = old
                .iter()
                .position(|peer| peer.public_key == remote.public_key)
            {
                let mut peer = old.remove(position);
                peer.name = remote.name;
                peer.tunnel_ip = remote.tunnel_ip;
                peer.allowed_ips = parse_peer_allowed_ipv4(&remote.allowed_ips);
                peers.push(peer);
            } else {
                let index = self.next_peer_index;
                self.next_peer_index = self.next_peer_index.wrapping_add(1).max(1);
                match make_peer(
                    &self.server_private,
                    &self.rate_limiter,
                    &remote.public_key,
                    &remote.name,
                    remote.tunnel_ip,
                    &remote.allowed_ips,
                    index,
                ) {
                    Ok(peer) => peers.push(peer),
                    Err(error) => {
                        self.last_error = Some(format!("load WireGuard peer: {error:#}"));
                    }
                }
            }
        }
        self.peers = peers;
        if total > self.config.max_peers {
            self.last_error = Some(format!(
                "WireGuard peer list truncated at configured max_peers={}",
                self.config.max_peers
            ));
        }
    }

    fn publish(&self, final_stop: bool) {
        let Ok(mut status) = self.shared.lock() else {
            return;
        };
        let previous_health = status.health;
        if final_stop {
            status.health = crate::gateway_transport::GatewayHealth::Stopped;
        } else if status.health != crate::gateway_transport::GatewayHealth::RecoveryFailed {
            status.health = crate::gateway_transport::GatewayHealth::Running;
        }
        let published_at = now_ms();
        status.listen_addr = self.udp.local_addr().ok();
        status.server_public_key = self.server_public_key.clone();
        status.policy = self.config.policy;
        status.last_heartbeat_at_ms = published_at;
        status.traffic_updated_at_ms = published_at;
        status.last_error = self.last_error.clone();
        status.http_captured = self.http_captured;
        status.https_captured = self.https_captured;
        status.dns_queries = self.dns_queries;
        status.dns_relayed = self.dns_relayed;
        status.dns_failures = self.dns_failures;
        status.dns_local_addr = self
            .dns_upstream_socket
            .as_ref()
            .and_then(|socket| socket.local_addr().ok());
        status.rejected_packets = self.rejected_packets;
        status.ipv6_dropped = self.ipv6_dropped;
        status.udp_blocked = self.udp_blocked;
        status.quic_blocked = self.quic_blocked;
        status.other_dropped = self.other_dropped;
        status.unsupported_protocol_dropped = self.unsupported_protocol_dropped;
        status.tcp_accepted = self.tcp_accepted;
        status.tcp_completed = self.tcp_completed;
        status.tcp_dropped = self.tcp_dropped;
        status.tcp_active = self
            .tcp_connections
            .iter()
            .filter(|c| c.stream.is_some())
            .count();
        status.peers = self
            .peers
            .iter()
            .map(|peer| {
                let (since_handshake, tx, rx, _, _) = peer.tunnel.stats();
                let mut context = peer.context();
                context.last_handshake_at_ms = since_handshake
                    .map(|elapsed| now_ms().saturating_sub(elapsed.as_millis() as i64));
                context.rx_bytes = rx as u64;
                context.tx_bytes = tx as u64;
                context.last_error = peer.last_error.clone();
                WireGuardPeerStatus { context }
            })
            .collect();
        if final_stop && previous_health != crate::gateway_transport::GatewayHealth::Stopped {
            status.push_event(crate::gateway_transport::TransportEvent::Stopped {
                transport: crate::gateway_transport::TransportId::WireGuard,
            });
        }
    }
}

pub struct WireGuardRuntime {
    stop: Arc<AtomicBool>,
    shared: Arc<Mutex<WireGuardRuntimeStatus>>,
    join: Option<JoinHandle<()>>,
}

impl WireGuardRuntime {
    pub fn start(config: WireGuardRuntimeConfig, handoff: Arc<dyn PeerHandoff>) -> Result<Self> {
        let instance_id = format!("wg-{}-{}", now_ms(), std::process::id());
        let shared = Arc::new(Mutex::new(WireGuardRuntimeStatus::new(
            instance_id,
            now_ms(),
            config.policy,
        )));
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<(), String>>(1);
        let thread_shared = shared.clone();
        let thread_stop = stop.clone();
        let join = thread::Builder::new()
            .name("proxybot-wireguard".into())
            .spawn(
                move || match Worker::new(config, handoff, thread_shared.clone()) {
                    Ok(worker) => {
                        let _ = ready_tx.send(Ok(()));
                        worker.run(thread_stop);
                    }
                    Err(error) => {
                        let message = format!("{error:#}");
                        if let Ok(mut status) = thread_shared.lock() {
                            status.health = crate::gateway_transport::GatewayHealth::RecoveryFailed;
                            status.last_error = Some(message.clone());
                            status.push_event(
                                crate::gateway_transport::TransportEvent::RecoveryFailed {
                                    transport: crate::gateway_transport::TransportId::WireGuard,
                                    errors: vec![message.clone()],
                                },
                            );
                        }
                        let _ = ready_tx.send(Err(message));
                    }
                },
            )
            .context("spawn WireGuard runtime worker")?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self {
                stop,
                shared,
                join: Some(join),
            }),
            Ok(Err(message)) => {
                let _ = join.join();
                bail!("start WireGuard runtime: {message}");
            }
            Err(error) => {
                stop.store(true, Ordering::Relaxed);
                let _ = join.join();
                bail!("WireGuard runtime did not become ready: {error}");
            }
        }
    }

    pub fn status(&self) -> WireGuardRuntimeStatus {
        self.shared
            .lock()
            .map(|status| status.clone())
            .unwrap_or_else(|_| {
                WireGuardRuntimeStatus::new(String::new(), 0, TrafficPolicy::default())
            })
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        if let Ok(mut status) = self.shared.lock() {
            if status.health != crate::gateway_transport::GatewayHealth::Stopped {
                status.health = crate::gateway_transport::GatewayHealth::Stopped;
            }
        }
    }
}

impl Drop for WireGuardRuntime {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway_transport::{
        PeerIdentity, TrafficCountersStatus, TrafficHandling, TrafficInspection, TrafficPolicy,
        TransportId,
    };
    use crate::wireguard_peer::{PeerDelivery, WireGuardPeerManager, WireGuardServerConfig};
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};
    use std::sync::Mutex;
    use std::time::Duration;

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new() -> Self {
            let counter = TEST_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "proxybot-wg-r2-{}-{}-{}",
                std::process::id(),
                now_ms(),
                counter
            ));
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn peer_state() -> (TestDir, PathBuf, WireGuardPeerManager) {
        let dir = TestDir::new();
        let path = dir.path.join("peers.json");
        let manager =
            WireGuardPeerManager::open_or_init(&path, WireGuardServerConfig::default()).unwrap();
        (dir, path, manager)
    }

    fn runtime_config(
        path: &Path,
        _handoff_addr: SocketAddr,
        dns_upstream: Option<SocketAddr>,
    ) -> WireGuardRuntimeConfig {
        WireGuardRuntimeConfig {
            state_path: path.to_path_buf(),
            bind_ip: IpAddr::V4(Ipv4Addr::LOCALHOST),
            listen_port: Some(0),
            dns_upstream,
            policy: TrafficPolicy::default(),
            max_peers: 8,
            max_tcp_connections: 8,
        }
    }

    struct RecordingHandoff {
        target: SocketAddr,
        requests: Arc<Mutex<Vec<HandoffRequest>>>,
    }

    impl PeerHandoff for RecordingHandoff {
        fn connect(&self, request: &HandoffRequest) -> io::Result<Box<dyn HandoffStream>> {
            self.requests.lock().unwrap().push(request.clone());
            let stream = TcpStream::connect(self.target)?;
            stream.set_nodelay(true)?;
            Ok(Box::new(stream))
        }
    }

    fn client_tunn(delivery: &PeerDelivery, index: u32) -> Tunn {
        let private = decode_key_base64(delivery.device_private_key_base64()).unwrap();
        let server_public = decode_key_base64(delivery.server_public_key()).unwrap();
        Tunn::new(
            StaticSecret::from(private),
            PublicKey::from(server_public),
            None,
            None,
            index,
            None,
        )
    }

    fn client_handshake(
        tunn: &mut Tunn,
        udp: &UdpSocket,
        server_addr: SocketAddr,
    ) -> Result<(), String> {
        let mut buffer = vec![0u8; MAX_UDP_PACKET];
        let initiation = match tunn.format_handshake_initiation(&mut buffer, false) {
            TunnResult::WriteToNetwork(packet) => packet.to_vec(),
            other => return Err(format!("unexpected initiation result: {other:?}")),
        };
        udp.send_to(&initiation, server_addr)
            .map_err(|e| e.to_string())?;
        let mut incoming = vec![0u8; MAX_UDP_PACKET];
        let (length, _) = udp.recv_from(&mut incoming).map_err(|e| e.to_string())?;
        let mut output = vec![0u8; MAX_UDP_PACKET];
        let mut first = true;
        loop {
            let result = tunn.decapsulate(
                if first { Some(server_addr.ip()) } else { None },
                if first { &incoming[..length] } else { &[] },
                &mut output,
            );
            first = false;
            match result {
                TunnResult::WriteToNetwork(packet) => {
                    udp.send_to(packet, server_addr)
                        .map_err(|e| e.to_string())?;
                }
                TunnResult::Done => break,
                TunnResult::Err(error) => return Err(format!("client decapsulate: {error:?}")),
                TunnResult::WriteToTunnelV4(_, _) | TunnResult::WriteToTunnelV6(_, _) => {}
            }
        }
        Ok(())
    }

    fn send_handshake_init_expect_no_reply(
        private: [u8; 32],
        server_public: &str,
        server_addr: SocketAddr,
    ) {
        let server_public = decode_key_base64(server_public).unwrap();
        let mut tunn = Tunn::new(
            StaticSecret::from(private),
            PublicKey::from(server_public),
            None,
            None,
            77,
            None,
        );
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.set_read_timeout(Some(Duration::from_millis(250)))
            .unwrap();
        let mut buffer = vec![0u8; MAX_UDP_PACKET];
        let initiation = match tunn.format_handshake_initiation(&mut buffer, false) {
            TunnResult::WriteToNetwork(packet) => packet.to_vec(),
            other => panic!("unexpected initiation result: {other:?}"),
        };
        udp.send_to(&initiation, server_addr).unwrap();
        let mut reply = [0u8; MAX_UDP_PACKET];
        assert!(
            udp.recv_from(&mut reply).is_err(),
            "unauthorized peer must not receive a handshake response"
        );
    }

    struct TestClient {
        tunn: Tunn,
        udp: UdpSocket,
        server_addr: SocketAddr,
        device: QueueDevice,
        iface: Interface,
        sockets: SocketSet<'static>,
        start: Instant,
    }

    impl TestClient {
        fn new(delivery: &PeerDelivery, server_addr: SocketAddr, index: u32) -> Self {
            let mut tunn = client_tunn(delivery, index);
            let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
            udp.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
            client_handshake(&mut tunn, &udp, server_addr).unwrap();
            udp.set_nonblocking(true).unwrap();
            let mut device = QueueDevice::new();
            let mut config = IfaceConfig::new(HardwareAddress::Ip);
            config.random_seed = 0xabcde;
            let mut iface = Interface::new(config, &mut device, SmolInstant::from_millis(0));
            iface.update_ip_addrs(|addrs| {
                addrs
                    .push(IpCidr::new(IpAddress::Ipv4(delivery.peer().tunnel_ip), 24))
                    .unwrap();
            });
            iface
                .routes_mut()
                .add_default_ipv4_route(Ipv4Addr::new(10, 7, 0, 1))
                .unwrap();
            let sockets = SocketSet::new(Vec::new());
            Self {
                tunn,
                udp,
                server_addr,
                device,
                iface,
                sockets,
                start: Instant::now(),
            }
        }

        fn drain_tx(&mut self) {
            while let Some(packet) = self.device.tx.pop_front() {
                let mut output = vec![0u8; MAX_UDP_PACKET];
                match self.tunn.encapsulate(&packet, &mut output) {
                    TunnResult::WriteToNetwork(data) => {
                        let _ = self.udp.send_to(data, self.server_addr);
                    }
                    TunnResult::Done => {}
                    TunnResult::Err(error) => panic!("client encapsulate: {error:?}"),
                    TunnResult::WriteToTunnelV4(_, _) | TunnResult::WriteToTunnelV6(_, _) => {}
                }
            }
        }

        fn recv_udp(&mut self) {
            let mut incoming = vec![0u8; MAX_UDP_PACKET];
            loop {
                let (length, _) = match self.udp.recv_from(&mut incoming) {
                    Ok(value) => value,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                    Err(error) => panic!("client UDP receive: {error}"),
                };
                let datagram = incoming[..length].to_vec();
                let mut output = vec![0u8; MAX_UDP_PACKET];
                let mut first = true;
                for _ in 0..64 {
                    let result = self.tunn.decapsulate(
                        if first {
                            Some(self.server_addr.ip())
                        } else {
                            None
                        },
                        if first { &datagram } else { &[] },
                        &mut output,
                    );
                    first = false;
                    match result {
                        TunnResult::Done => break,
                        TunnResult::WriteToNetwork(data) => {
                            let _ = self.udp.send_to(data, self.server_addr);
                        }
                        TunnResult::WriteToTunnelV4(packet, _) => {
                            self.device.rx.push_back(packet.to_vec());
                        }
                        TunnResult::WriteToTunnelV6(_, _) => {}
                        TunnResult::Err(error) => panic!("client decapsulate: {error:?}"),
                    }
                }
            }
        }

        fn pump(&mut self) {
            let now = SmolInstant::from_millis(monotonic_ms(self.start));
            let _ = self.iface.poll(now, &mut self.device, &mut self.sockets);
            self.drain_tx();
            self.recv_udp();
            let now = SmolInstant::from_millis(monotonic_ms(self.start));
            let _ = self.iface.poll(now, &mut self.device, &mut self.sockets);
            self.drain_tx();
            let mut timers = vec![0u8; MAX_UDP_PACKET];
            if let TunnResult::WriteToNetwork(data) = self.tunn.update_timers(&mut timers) {
                let _ = self.udp.send_to(data, self.server_addr);
            }
        }

        fn pump_until<F>(&mut self, timeout: Duration, mut condition: F)
        where
            F: FnMut(&mut Self) -> bool,
        {
            let deadline = Instant::now() + timeout;
            loop {
                self.pump();
                if condition(self) {
                    return;
                }
                assert!(Instant::now() < deadline, "client condition timed out");
                thread::sleep(Duration::from_millis(2));
            }
        }

        fn tcp_connect(
            &mut self,
            destination: Ipv4Addr,
            port: u16,
            local_port: u16,
        ) -> smoltcp::iface::SocketHandle {
            let mut socket = tcp::Socket::new(
                tcp::SocketBuffer::new(vec![0u8; 64 * 1024]),
                tcp::SocketBuffer::new(vec![0u8; 64 * 1024]),
            );
            socket
                .connect(
                    self.iface.context(),
                    (IpAddress::Ipv4(destination), port),
                    local_port,
                )
                .unwrap();
            self.sockets.add(socket)
        }
    }

    /// Synchronous Read/Write bridge over one smoltcp socket, used by a real
    /// rustls client to drive an end-to-end TLS MITM through WireGuard.
    struct TestClientIo<'a> {
        client: &'a mut TestClient,
        handle: smoltcp::iface::SocketHandle,
    }

    impl std::io::Read for TestClientIo<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            if buffer.is_empty() {
                return Ok(0);
            }
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                {
                    let socket = self.client.sockets.get_mut::<tcp::Socket>(self.handle);
                    if socket.can_recv() {
                        return socket
                            .recv_slice(buffer)
                            .map_err(|error| std::io::Error::other(format!("{error:?}")));
                    }
                    if matches!(
                        socket.state(),
                        tcp::State::Closed
                            | tcp::State::CloseWait
                            | tcp::State::TimeWait
                            | tcp::State::Listen
                    ) {
                        return Ok(0);
                    }
                }
                if Instant::now() >= deadline {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "WireGuard TLS read timed out",
                    ));
                }
                self.client.pump();
                thread::sleep(Duration::from_millis(2));
            }
        }
    }

    impl std::io::Write for TestClientIo<'_> {
        fn write(&mut self, buffer: &[u8]) -> std::io::Result<usize> {
            if buffer.is_empty() {
                return Ok(0);
            }
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                {
                    let socket = self.client.sockets.get_mut::<tcp::Socket>(self.handle);
                    if socket.can_send() {
                        let written = socket
                            .send_slice(buffer)
                            .map_err(|error| std::io::Error::other(format!("{error:?}")))?;
                        if written > 0 {
                            self.client.pump();
                            return Ok(written);
                        }
                    }
                    if matches!(
                        socket.state(),
                        tcp::State::Closed | tcp::State::TimeWait | tcp::State::Listen
                    ) {
                        return Err(std::io::Error::new(
                            std::io::ErrorKind::BrokenPipe,
                            "WireGuard TCP socket closed",
                        ));
                    }
                }
                if Instant::now() >= deadline {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "WireGuard TLS write timed out",
                    ));
                }
                self.client.pump();
                thread::sleep(Duration::from_millis(2));
            }
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.client.pump();
            Ok(())
        }
    }

    #[test]
    fn real_handshake_and_tcp_loop_reach_typed_handoff() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("alice", Some("127.0.0.1")).unwrap();
        let server_public = manager.server_public_key();
        let _ = server_public;

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target = listener.local_addr().unwrap();
        let target_thread = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = vec![0u8; 2048];
            let length = stream.read(&mut buffer).unwrap();
            let request = buffer[..length].to_vec();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok")
                .unwrap();
            request
        });
        let requests = Arc::new(Mutex::new(Vec::new()));
        let handoff = Arc::new(RecordingHandoff {
            target,
            requests: requests.clone(),
        });
        let mut config = runtime_config(&path, target, None);
        config.dns_upstream = None;
        let runtime = WireGuardRuntime::start(config, handoff).unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();

        let mut client = TestClient::new(&delivery, server_addr, 11);
        let handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 40_000);
        client.pump_until(Duration::from_secs(4), |client| {
            client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
        });
        let socket = client.sockets.get_mut::<tcp::Socket>(handle);
        socket
            .send_slice(b"GET /through-wireguard HTTP/1.1\r\nHost: example.test\r\n\r\n")
            .unwrap();
        let mut response = Vec::new();
        client.pump_until(Duration::from_secs(4), |client| {
            let socket = client.sockets.get_mut::<tcp::Socket>(handle);
            let mut buffer = [0u8; 2048];
            if socket.can_recv() {
                if let Ok(length) = socket.recv_slice(&mut buffer) {
                    response.extend_from_slice(&buffer[..length]);
                }
            }
            response.windows(2).any(|window| window == b"ok")
        });
        let request = target_thread.join().unwrap();
        assert!(String::from_utf8_lossy(&request).starts_with("GET /through-wireguard "));
        let recorded = requests.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        let peer = &recorded[0].peer;
        assert_eq!(peer.transport, TransportId::WireGuard);
        assert_eq!(peer.identity, PeerIdentity::TransportConfirmed);
        assert_eq!(
            peer.transport_peer_id.as_deref(),
            Some(delivery.peer().public_key.as_deref().unwrap())
        );
        assert_eq!(
            peer.tunnel_addr,
            Some(IpAddr::V4(delivery.peer().tunnel_ip))
        );
        assert_eq!(recorded[0].destination.port(), 80);

        let status = runtime.status();
        assert_eq!(
            status.health,
            crate::gateway_transport::GatewayHealth::Running
        );
        assert!(status.dns_queries == 0);
        assert!(status.tcp_accepted >= 1);
        assert!(status.http_captured >= 1);
        assert_eq!(status.https_captured, 0);
        assert!(status
            .peers
            .iter()
            .any(|peer| peer.context.last_handshake_at_ms.is_some()));
        let traffic = status.traffic_observability();
        assert_eq!(traffic.policy.http.handling, TrafficHandling::Captured);
        assert_eq!(traffic.policy.http.inspection, TrafficInspection::Inspected);
        assert_eq!(traffic.policy.https.handling, TrafficHandling::Captured);
        assert_eq!(traffic.policy.dns.handling, TrafficHandling::Relay);
        assert_eq!(
            traffic.policy.dns.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(traffic.policy.udp.handling, TrafficHandling::Blocked);
        assert_eq!(traffic.policy.quic.handling, TrafficHandling::Blocked);
        assert_eq!(
            traffic.policy.quic.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(traffic.policy.ipv6.handling, TrafficHandling::Blocked);
        assert_eq!(traffic.counters.http_captured, Some(status.http_captured));
        assert_eq!(traffic.counters.quic_direct, Some(0));
        assert_eq!(traffic.counters.udp_direct, Some(0));
        assert_eq!(traffic.counters_status, TrafficCountersStatus::Live);
        assert!(traffic.updated_at_ms.is_some_and(|ts| ts > 0));
        drop(runtime);
        drop(dir);
    }

    #[test]
    fn real_handshake_rejects_unknown_and_dynamically_revoked_peer() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("revocable", Some("127.0.0.1")).unwrap();
        let peer_id = delivery.peer().id.clone();
        let server_public = manager.server_public_key();
        let handoff = Arc::new(RecordingHandoff {
            target: SocketAddr::from(([127, 0, 0, 1], 1)),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let runtime = WireGuardRuntime::start(
            runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None),
            handoff,
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();

        let unknown_private = [7u8; 32];
        let before = runtime.status().rejected_packets;
        send_handshake_init_expect_no_reply(unknown_private, &server_public, server_addr);
        thread::sleep(Duration::from_millis(40));
        assert!(runtime.status().rejected_packets > before);

        let mut authorized = client_tunn(&delivery, 21);
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        client_handshake(&mut authorized, &udp, server_addr).unwrap();
        thread::sleep(Duration::from_millis(80));
        assert!(runtime
            .status()
            .peers
            .iter()
            .any(|peer| peer.context.transport_peer_id.is_some()));

        let mut external = WireGuardPeerManager::open_existing(&path).unwrap();
        external.revoke_peer(&peer_id).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline && !runtime.status().peers.is_empty() {
            thread::sleep(Duration::from_millis(30));
        }
        assert!(
            runtime.status().peers.is_empty(),
            "revoked peer must be removed after reload"
        );
        let before = runtime.status().rejected_packets;
        let private = decode_key_base64(delivery.device_private_key_base64()).unwrap();
        send_handshake_init_expect_no_reply(private, &server_public, server_addr);
        thread::sleep(Duration::from_millis(50));
        assert!(runtime.status().rejected_packets > before);
        drop(runtime);
        drop(dir);
    }

    #[test]
    fn multi_peer_handshakes_and_restart_releases_udp_port() {
        let (dir, path, mut manager) = peer_state();
        let alice = manager.add_peer("alice", Some("127.0.0.1")).unwrap();
        let bob = manager.add_peer("bob", Some("127.0.0.1")).unwrap();
        let handoff = Arc::new(RecordingHandoff {
            target: SocketAddr::from(([127, 0, 0, 1], 1)),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let mut runtime = WireGuardRuntime::start(
            runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None),
            handoff.clone(),
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        assert_eq!(
            runtime.status().peers.len(),
            2,
            "initial snapshot must already publish authorized peer contexts"
        );

        let mut alice_client = TestClient::new(&alice, server_addr, 31);
        let mut bob_client = TestClient::new(&bob, server_addr, 32);
        alice_client.pump();
        bob_client.pump();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let status = runtime.status();
            if status.peers.len() == 2
                && status
                    .peers
                    .iter()
                    .filter(|p| p.context.last_handshake_at_ms.is_some())
                    .count()
                    == 2
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "both peers must complete a handshake"
            );
            thread::sleep(Duration::from_millis(20));
        }
        let status = runtime.status();
        for peer in &status.peers {
            assert!(peer.context.transport_peer_id.is_some());
            assert!(peer.context.last_handshake_at_ms.is_some());
        }
        runtime.stop();
        assert_eq!(
            runtime.status().health,
            crate::gateway_transport::GatewayHealth::Stopped
        );
        let probe = UdpSocket::bind(server_addr).expect("UDP port must be released after stop");
        drop(probe);
        let mut config = runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None);
        config.listen_port = Some(server_addr.port());
        let restarted = WireGuardRuntime::start(config, handoff).unwrap();
        assert_eq!(
            restarted.status().listen_addr.unwrap().port(),
            server_addr.port()
        );
        drop(restarted);
        drop(dir);
    }

    #[test]
    fn tcp_connection_limit_is_enforced_for_extra_connections() {
        let (_dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("limit-peer", Some("127.0.0.1")).unwrap();
        let target_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target = target_listener.local_addr().unwrap();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let target_thread = std::thread::spawn(move || {
            let (stream, _) = target_listener.accept().unwrap();
            let _ = release_rx.recv();
            drop(stream);
        });
        let handoff = Arc::new(RecordingHandoff {
            target,
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let mut config = runtime_config(&path, target, None);
        config.max_tcp_connections = 1;
        let runtime = WireGuardRuntime::start(config, handoff).unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 74);
        let first = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 40_020);
        let second = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 40_021);
        let deadline = Instant::now() + Duration::from_secs(4);
        while Instant::now() < deadline {
            client.pump();
            if runtime.status().tcp_active == 1 {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(runtime.status().tcp_active, 1);
        // Pump both pending SYN handshakes for a while; the second connection
        // must never raise the active connection count above the configured cap.
        let extra_deadline = Instant::now() + Duration::from_millis(400);
        while Instant::now() < extra_deadline {
            client.pump();
            assert_eq!(runtime.status().tcp_active, 1);
            thread::sleep(Duration::from_millis(2));
        }
        let status = runtime.status();
        assert_eq!(status.tcp_accepted, 1);
        assert_eq!(status.tcp_active, 1);
        let first_state = client.sockets.get_mut::<tcp::Socket>(first).state();
        let second_state = client.sockets.get_mut::<tcp::Socket>(second).state();
        assert_eq!(
            usize::from(first_state == tcp::State::Established)
                + usize::from(second_state == tcp::State::Established),
            1,
            "exactly one connection should be established: first={first_state:?} second={second_state:?}"
        );
        let _ = release_tx.send(());
        let _ = target_thread.join();
        drop(runtime);
    }

    #[test]
    #[ignore = "R10 manual concurrency/stability benchmark: run with --release --ignored --nocapture"]
    fn r10_wireguard_concurrent_connection_benchmark() {
        let (_dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("r10-concurrent", Some("127.0.0.1")).unwrap();
        let target_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target = target_listener.local_addr().unwrap();
        target_listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let target_thread = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match target_listener.accept() {
                    Ok((mut stream, _)) => {
                        thread::spawn(move || {
                            let _ = stream.set_nonblocking(false);
                            let mut request = Vec::new();
                            let mut buffer = [0u8; 1024];
                            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                                match stream.read(&mut buffer) {
                                    Ok(0) | Err(_) => break,
                                    Ok(length) => request.extend_from_slice(&buffer[..length]),
                                }
                            }
                            let _ = stream.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                            );
                        });
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        let handoff = Arc::new(RecordingHandoff {
            target,
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let mut config = runtime_config(&path, target, None);
        config.max_tcp_connections = 32;
        let runtime = WireGuardRuntime::start(config, handoff).unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 75);
        const CONNECTIONS: usize = 24;
        let mut handles = Vec::new();
        for index in 0..CONNECTIONS {
            let handle = client.tcp_connect(
                Ipv4Addr::new(93, 184, 216, 34),
                80,
                41_000 + index as u16,
            );
            handles.push(handle);
            client.pump_until(Duration::from_secs(4), |client| {
                client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
            });
        }
        let started = Instant::now();
        for (index, handle) in handles.iter().enumerate() {
            client
                .sockets
                .get_mut::<tcp::Socket>(*handle)
                .send_slice(
                    format!(
                        "GET /concurrent-{index} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .unwrap();
        }
        let mut responses = vec![Vec::<u8>::new(); CONNECTIONS];
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            client.pump();
            let mut all_done = true;
            for (index, handle) in handles.iter().enumerate() {
                let socket = client.sockets.get_mut::<tcp::Socket>(*handle);
                while socket.can_recv() {
                    let mut buffer = [0u8; 256];
                    if let Ok(length) = socket.recv_slice(&mut buffer) {
                        responses[index].extend_from_slice(&buffer[..length]);
                    } else {
                        break;
                    }
                }
                if !responses[index].windows(2).any(|window| window == b"ok") {
                    all_done = false;
                }
            }
            if all_done {
                break;
            }
            assert!(Instant::now() < deadline, "concurrent benchmark timed out");
            thread::sleep(Duration::from_millis(2));
        }
        let elapsed = started.elapsed();
        let status = runtime.status();
        eprintln!(
            "R10 WireGuard concurrent smoke: connections={CONNECTIONS} elapsed_ms={:.1} connections_per_sec={:.1} tcp_accepted={} tcp_active={} tcp_dropped={}",
            elapsed.as_secs_f64() * 1000.0,
            CONNECTIONS as f64 / elapsed.as_secs_f64(),
            status.tcp_accepted,
            status.tcp_active,
            status.tcp_dropped
        );
        assert!(status.tcp_accepted >= CONNECTIONS as u64);
        assert!(status.tcp_active <= 32);
        stop.store(true, Ordering::Relaxed);
        let _ = target_thread.join();
        drop(runtime);
    }

    struct SlowSinkStream;

    impl std::io::Read for SlowSinkStream {
        fn read(&mut self, _buffer: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "slow sink read",
            ))
        }
    }

    impl std::io::Write for SlowSinkStream {
        fn write(&mut self, _buffer: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::WouldBlock,
                "slow sink write",
            ))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl HandoffStream for SlowSinkStream {
        fn set_nonblocking_mode(&mut self, _nonblocking: bool) -> std::io::Result<()> {
            Ok(())
        }
    }

    struct NeverDrainHandoff;

    impl PeerHandoff for NeverDrainHandoff {
        fn connect(&self, _request: &HandoffRequest) -> std::io::Result<Box<dyn HandoffStream>> {
            Ok(Box::new(SlowSinkStream))
        }
    }

    #[test]
    fn slow_handoff_sink_backpressures_wireguard_without_unbounded_queue_growth() {
        let (_dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("slow-peer", Some("127.0.0.1")).unwrap();
        let runtime = WireGuardRuntime::start(
            runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None),
            Arc::new(NeverDrainHandoff),
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 76);
        let handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 42_000);
        client.pump_until(Duration::from_secs(4), |client| {
            client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
        });
        client.pump_until(Duration::from_secs(4), |_| runtime.status().tcp_accepted == 1);

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut sent = 0usize;
        let payload = [b'x'; 16 * 1024];
        while Instant::now() < deadline && sent < 2 * 1024 * 1024 {
            let write = {
                let socket = client.sockets.get_mut::<tcp::Socket>(handle);
                if socket.can_send() {
                    socket.send_slice(&payload).unwrap_or(0)
                } else {
                    0
                }
            };
            sent += write;
            client.pump();
            if write == 0 && sent > 0 {
                // Once the bounded queues are full there is no progress; keep
                // pumping a few rounds to let TCP windows update.
                for _ in 0..20 {
                    client.pump();
                    if client.sockets.get_mut::<tcp::Socket>(handle).can_send() {
                        break;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
        assert!(
            sent < 2 * 1024 * 1024,
            "slow sink should apply backpressure well before 2 MiB (sent {sent})"
        );
        let status = runtime.status();
        assert_eq!(status.tcp_active, 1);
        assert!(status.tcp_dropped == 0);
        assert_eq!(status.http_captured, 1);
        drop(runtime);
    }

    #[test]
    fn minimal_dns_udp53_relay_works_through_tunnel() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("dns-client", Some("127.0.0.1")).unwrap();
        let upstream_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let upstream_addr = upstream_socket.local_addr().unwrap();
        let upstream = thread::spawn(move || {
            let mut query = [0u8; 512];
            let (length, client) = upstream_socket.recv_from(&mut query).unwrap();
            let mut response = query[..length].to_vec();
            if response.len() >= 4 {
                response[2] = 0x81;
                response[3] = 0x80;
            }
            upstream_socket.send_to(&response, client).unwrap();
        });
        let handoff = Arc::new(RecordingHandoff {
            target: SocketAddr::from(([127, 0, 0, 1], 1)),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let mut config = runtime_config(
            &path,
            SocketAddr::from(([127, 0, 0, 1], 1)),
            Some(upstream_addr),
        );
        config.dns_upstream = Some(upstream_addr);
        let runtime = WireGuardRuntime::start(config, handoff).unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 41);
        let mut udp_socket = udp::Socket::new(
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
        );
        udp_socket.bind(53001).unwrap();
        let udp_handle = client.sockets.add(udp_socket);
        let query = [
            0x12u8, 0x34, 0x01, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 7, b'e', b'x', b'a', b'm',
            b'p', b'l', b'e', 0, 0, 1, 0, 1,
        ];
        client
            .sockets
            .get_mut::<udp::Socket>(udp_handle)
            .send_slice(&query, (IpAddress::Ipv4(Ipv4Addr::new(10, 7, 0, 1)), 53))
            .unwrap();
        let mut response = Vec::new();
        client.pump_until(Duration::from_secs(4), |client| {
            let socket = client.sockets.get_mut::<udp::Socket>(udp_handle);
            if let Ok((data, _)) = socket.recv() {
                response = data.to_vec();
            }
            !response.is_empty()
        });
        assert_eq!(response[0..2], query[0..2]);
        assert_eq!(response[2], 0x81);
        assert_eq!(response[3], 0x80);
        upstream.join().unwrap();
        let status = runtime.status();
        assert_eq!(status.dns_queries, 1);
        assert_eq!(status.dns_relayed, 1);
        assert_eq!(status.dns_failures, 0);
        let traffic = status.traffic_observability();
        assert_eq!(traffic.policy.dns.handling, TrafficHandling::Relay);
        assert_eq!(
            traffic.policy.dns.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(traffic.counters.dns_queries, Some(1));
        assert_eq!(traffic.counters.dns_relayed, Some(1));
        assert_eq!(traffic.counters.dns_direct, Some(0));
        assert_eq!(traffic.counters_status, TrafficCountersStatus::Live);
        assert!(traffic.updated_at_ms.is_some());
        drop(runtime);
        drop(dir);
    }

    fn dns_query_bytes() -> Vec<u8> {
        vec![
            0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0, 7, b'e', b'x', b'a', b'm', b'p',
            b'l', b'e', 0, 0, 1, 0, 1,
        ]
    }

    fn send_client_dns_query(client: &mut TestClient, handle: smoltcp::iface::SocketHandle) {
        client
            .sockets
            .get_mut::<udp::Socket>(handle)
            .send_slice(
                &dns_query_bytes(),
                (IpAddress::Ipv4(Ipv4Addr::new(10, 7, 0, 1)), 53),
            )
            .unwrap();
    }

    #[test]
    fn slow_dns_upstream_does_not_block_tcp_or_loop() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("slow-dns", Some("127.0.0.1")).unwrap();
        let upstream_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let upstream_addr = upstream_socket.local_addr().unwrap();
        let upstream = thread::spawn(move || {
            let mut query = [0u8; 512];
            let (length, client) = upstream_socket.recv_from(&mut query).unwrap();
            thread::sleep(Duration::from_millis(900));
            let mut response = query[..length].to_vec();
            if response.len() >= 4 {
                response[2] = 0x81;
                response[3] = 0x80;
                response.extend_from_slice(b"SLOW-DNS-OK");
            }
            let _ = upstream_socket.send_to(&response, client);
        });

        let echo_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let echo_target = echo_listener.local_addr().unwrap();
        let echo = thread::spawn(move || {
            let (mut stream, _) = echo_listener.accept().unwrap();
            let mut buffer = [0u8; 4];
            stream.read_exact(&mut buffer).unwrap();
            stream.write_all(b"pong").unwrap();
        });
        let handoff = Arc::new(RecordingHandoff {
            target: echo_target,
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let runtime = WireGuardRuntime::start(
            runtime_config(&path, echo_target, Some(upstream_addr)),
            handoff,
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 61);
        let mut udp_socket = udp::Socket::new(
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
        );
        udp_socket.bind(53003).unwrap();
        let dns_handle = client.sockets.add(udp_socket);
        send_client_dns_query(&mut client, dns_handle);

        let started = Instant::now();
        let tcp_handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 40_001);
        client.pump_until(Duration::from_secs(2), |client| {
            client.sockets.get_mut::<tcp::Socket>(tcp_handle).state() == tcp::State::Established
        });
        client
            .sockets
            .get_mut::<tcp::Socket>(tcp_handle)
            .send_slice(b"ping")
            .unwrap();
        let mut pong = Vec::new();
        client.pump_until(Duration::from_secs(2), |client| {
            let socket = client.sockets.get_mut::<tcp::Socket>(tcp_handle);
            let mut buffer = [0u8; 16];
            if socket.can_recv() {
                if let Ok(length) = socket.recv_slice(&mut buffer) {
                    pong.extend_from_slice(&buffer[..length]);
                }
            }
            pong == b"pong"
        });
        assert!(
            started.elapsed() < Duration::from_millis(700),
            "TCP must not wait for the slow DNS upstream: {:?}",
            started.elapsed()
        );
        echo.join().unwrap();
        upstream.join().unwrap();
        let mut dns_response = Vec::new();
        client.pump_until(Duration::from_secs(2), |client| {
            let socket = client.sockets.get_mut::<udp::Socket>(dns_handle);
            if let Ok((data, _)) = socket.recv() {
                dns_response = data.to_vec();
            }
            dns_response.ends_with(b"SLOW-DNS-OK")
        });
        let status = runtime.status();
        assert_eq!(status.dns_queries, 1);
        assert_eq!(status.dns_relayed, 1);
        assert_eq!(status.dns_failures, 0);
        drop(runtime);
        drop(dir);
    }

    #[test]
    fn dns_rejects_wrong_source_and_wrong_txid() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("dns-spoof", Some("127.0.0.1")).unwrap();
        let upstream_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let upstream_addr = upstream_socket.local_addr().unwrap();
        let (query_tx, query_rx) = std::sync::mpsc::channel::<Vec<u8>>();
        let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
        let upstream = thread::spawn(move || {
            let mut query = [0u8; 512];
            let (length, client) = upstream_socket.recv_from(&mut query).unwrap();
            let original = query[..length].to_vec();
            query_tx.send(original.clone()).unwrap();
            go_rx.recv().unwrap();
            let mut wrong_txid = original.clone();
            wrong_txid[0] ^= 0xff;
            wrong_txid[2] = 0x81;
            wrong_txid.extend_from_slice(b"WRONG-TXID");
            upstream_socket.send_to(&wrong_txid, client).unwrap();
            thread::sleep(Duration::from_millis(40));
            let mut genuine = original;
            genuine[2] = 0x81;
            genuine[3] = 0x80;
            genuine.extend_from_slice(b"GENUINE-UPSTREAM");
            upstream_socket.send_to(&genuine, client).unwrap();
            thread::sleep(Duration::from_millis(80));
        });
        let handoff = Arc::new(RecordingHandoff {
            target: SocketAddr::from(([127, 0, 0, 1], 1)),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let runtime = WireGuardRuntime::start(
            runtime_config(
                &path,
                SocketAddr::from(([127, 0, 0, 1], 1)),
                Some(upstream_addr),
            ),
            handoff,
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let runtime_dns_addr = runtime
            .status()
            .dns_local_addr
            .expect("DNS upstream socket exists");
        let mut client = TestClient::new(&delivery, server_addr, 62);
        let mut udp_socket = udp::Socket::new(
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
        );
        udp_socket.bind(53004).unwrap();
        let dns_handle = client.sockets.add(udp_socket);
        send_client_dns_query(&mut client, dns_handle);
        let deadline = Instant::now() + Duration::from_secs(2);
        let upstream_query_bytes = loop {
            client.pump();
            match query_rx.try_recv() {
                Ok(query) => break query,
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    assert!(
                        Instant::now() < deadline,
                        "upstream did not receive DNS query"
                    );
                    thread::sleep(Duration::from_millis(2));
                }
                Err(error) => panic!("DNS query channel closed: {error}"),
            }
        };
        // Send a response with the correct rewritten txid from a different
        // source port. The connected UDP socket must reject it by source.
        let mut forged = upstream_query_bytes.clone();
        forged[2] = 0x81;
        forged.extend_from_slice(b"WRONG-SOURCE");
        let forged_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        forged_socket.send_to(&forged, runtime_dns_addr).unwrap();
        thread::sleep(Duration::from_millis(20));
        go_tx.send(()).unwrap();
        let mut response = Vec::new();
        client.pump_until(Duration::from_secs(4), |client| {
            let socket = client.sockets.get_mut::<udp::Socket>(dns_handle);
            if let Ok((data, _)) = socket.recv() {
                response = data.to_vec();
            }
            !response.is_empty()
        });
        assert!(response.ends_with(b"GENUINE-UPSTREAM"));
        assert!(!response.windows(10).any(|window| window == b"WRONG-SOUR"));
        upstream.join().unwrap();
        let status = runtime.status();
        assert!(
            status.dns_failures >= 1,
            "wrong txid must be rejected and counted"
        );
        assert_eq!(status.dns_queries, 1);
        assert_eq!(
            status.dns_relayed, 1,
            "only the genuine upstream response is relayed"
        );
        drop(runtime);
        drop(dir);
    }

    #[test]
    fn wireguard_tcp_enters_real_transparent_adapter_to_fake_proxy() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("adapter-loop", Some("127.0.0.1")).unwrap();
        let proxy_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy_addr = proxy_listener.local_addr().unwrap();
        let proxy_thread = thread::spawn(move || {
            let (mut stream, _) = proxy_listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                let length = stream.read(&mut buffer).unwrap();
                if length == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..length]);
                if request.windows(4).any(|window| window == b"\r\n\r\n")
                    || request.len() > 64 * 1024
                {
                    break;
                }
            }
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nadapter-ok",
                )
                .unwrap();
            request
        });

        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let transparent_addr = reserved.local_addr().unwrap();
        drop(reserved);
        let tokio_runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let handoff_path = path.with_extension("handoff.json");
        crate::gateway_handoff::HandoffSigner::generate_instance_lifetime(
            "adapter-loop",
            1,
            "test-network",
        )
        .unwrap()
        .write_key_file(&handoff_path, None)
        .unwrap();
        let handoff_runtime = crate::gateway_handoff::HandoffRuntime::with_key_file(&handoff_path);
        let server_task = tokio_runtime.handle().spawn(async move {
            let _ = crate::transparent::serve(transparent_addr, proxy_addr, Some(handoff_runtime))
                .await;
        });
        let probe_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match TcpStream::connect_timeout(&transparent_addr, Duration::from_millis(100)) {
                Ok(probe) => {
                    drop(probe);
                    break;
                }
                Err(_) if Instant::now() < probe_deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("real transparent adapter did not start: {error}"),
            }
        }

        let runtime = WireGuardRuntime::start(
            runtime_config(&path, transparent_addr, None),
            Arc::new(LocalTransparentHandoff::new(transparent_addr)),
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 71);
        let handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 40_010);
        client.pump_until(Duration::from_secs(4), |client| {
            client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
        });
        client
            .sockets
            .get_mut::<tcp::Socket>(handle)
            .send_slice(
                b"GET /adapter-loop HTTP/1.1\r\nHost: example.test\r\nConnection: close\r\n\r\n",
            )
            .unwrap();
        let mut response = Vec::new();
        client.pump_until(Duration::from_secs(4), |client| {
            let socket = client.sockets.get_mut::<tcp::Socket>(handle);
            let mut buffer = [0u8; 2048];
            if socket.can_recv() {
                if let Ok(length) = socket.recv_slice(&mut buffer) {
                    response.extend_from_slice(&buffer[..length]);
                }
            }
            response.ends_with(b"adapter-ok")
        });
        let proxy_request = proxy_thread.join().unwrap();
        let proxy_text = String::from_utf8_lossy(&proxy_request);
        assert!(
            proxy_text.starts_with("GET http://example.test/adapter-loop HTTP/1.1\r\n"),
            "transparent adapter must rewrite the HTTP request before the proxy: {proxy_text:?}"
        );
        let proxy_lower = proxy_text.to_ascii_lowercase();
        assert!(proxy_lower.contains("x-proxybot-handoff: v1."));
        assert!(
            !proxy_lower.contains("x-proxybot-source:"),
            "legacy unauthenticated handoff headers must not be emitted"
        );
        assert!(response.ends_with(b"adapter-ok"));
        drop(runtime);
        server_task.abort();
        tokio_runtime.shutdown_background();
        drop(dir);
    }

    #[test]
    fn wireguard_typed_handoff_reaches_real_hudsucker_capture_and_confirmed_registry_device() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("e2e-wg", Some("127.0.0.1")).unwrap();
        let peer_public_key = delivery.peer().public_key.clone().unwrap();
        let peer_tunnel_ip = delivery.peer().tunnel_ip;

        let handoff_path = dir.path.join("handoff.json");
        let signer = crate::gateway_handoff::HandoffSigner::generate_instance_lifetime(
            "wg-e2e-instance",
            1,
            "wg-e2e-network",
        )
        .unwrap();
        signer.write_key_file(&handoff_path, None).unwrap();
        let verifier = crate::gateway_handoff::HandoffRuntime::with_key_file(&handoff_path);
        let direct_token = signer
            .sign(crate::gateway_handoff::HandoffPeer::wireguard_peer(
                peer_public_key.clone(),
                IpAddr::V4(peer_tunnel_ip),
                Some("e2e-wg".into()),
            ))
            .unwrap();
        let direct_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let verified_direct = verifier.verify_token(&direct_token, direct_now).unwrap();
        assert_eq!(verified_direct.display_name(), Some("e2e-wg"));

        let capture_db = dir.path.join("history.sqlite");
        let store = Arc::new(crate::store::Store::open(&capture_db).unwrap());
        let (events, _) = tokio::sync::broadcast::channel::<String>(64);
        let capture_state = Arc::new(crate::capture::CaptureState {
            store: store.clone(),
            events,
            rules: Arc::new(tokio::sync::RwLock::new(crate::rules::Rules::default())),
            passthrough: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            handoff: verifier.clone(),
        });
        let ca_material = crate::ca::load_or_create(&dir.path.join("proxy-ca")).unwrap();
        let issuer = crate::ca::issuer(&ca_material).unwrap();
        let authority = hudsucker::certificate_authority::RcgenAuthority::new(
            issuer,
            24 * 3600,
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        );

        let tokio_runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let hudsucker_listener = tokio_runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let hudsucker_addr = hudsucker_listener.local_addr().unwrap();
        let proxy = hudsucker::Proxy::builder()
            .with_listener(hudsucker_listener)
            .with_ca(authority)
            .with_rustls_connector(hudsucker::rustls::crypto::aws_lc_rs::default_provider())
            .with_http_handler(crate::capture::CaptureHandler::new(capture_state.clone()))
            .with_websocket_handler(crate::capture::CaptureHandler::new(capture_state.clone()))
            .build()
            .unwrap();
        let proxy_task = tokio_runtime.spawn(async move {
            let _ = proxy.start().await;
        });

        let upstream_listener = tokio_runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let upstream_addr = upstream_listener.local_addr().unwrap();
        let upstream_task = tokio_runtime.spawn(async move {
            let (mut stream, _) = upstream_listener.accept().await.unwrap();
            let mut request = [0u8; 4096];
            let _ = tokio::io::AsyncReadExt::read(&mut stream, &mut request).await;
            let _ = tokio::io::AsyncWriteExt::write_all(
                &mut stream,
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
            )
            .await;
        });

        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let transparent_addr = reserved.local_addr().unwrap();
        drop(reserved);
        let transparent_verifier = verifier.clone();
        let transparent_task = tokio_runtime.spawn(async move {
            let _ = crate::transparent::serve(
                transparent_addr,
                hudsucker_addr,
                Some(transparent_verifier),
            )
            .await;
        });
        let probe_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match TcpStream::connect_timeout(&transparent_addr, Duration::from_millis(100)) {
                Ok(probe) => {
                    drop(probe);
                    break;
                }
                Err(_) if Instant::now() < probe_deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("transparent adapter did not start: {error}"),
            }
        }

        let runtime = WireGuardRuntime::start(
            runtime_config(&path, transparent_addr, None),
            Arc::new(LocalTransparentHandoff::with_signer(
                transparent_addr,
                Arc::new(signer),
            )),
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 72);
        let handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 40_011);
        client.pump_until(Duration::from_secs(4), |client| {
            client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
        });
        client
            .sockets
            .get_mut::<tcp::Socket>(handle)
            .send_slice(
                format!(
                    "GET /wireguard-e2e HTTP/1.1\r\nHost: {upstream_addr}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
        let mut response = Vec::new();
        client.pump_until(Duration::from_secs(4), |client| {
            let socket = client.sockets.get_mut::<tcp::Socket>(handle);
            let mut buffer = [0u8; 2048];
            if socket.can_recv() {
                if let Ok(length) = socket.recv_slice(&mut buffer) {
                    response.extend_from_slice(&buffer[..length]);
                }
            }
            response.ends_with(b"ok")
        });
        let wait_deadline = Instant::now() + Duration::from_secs(4);
        let rows = loop {
            let rows = store.list(&crate::store::ListFilter::default()).unwrap();
            if rows.iter().any(|row| row.path == "/wireguard-e2e")
                || Instant::now() >= wait_deadline
            {
                break rows;
            }
            thread::sleep(Duration::from_millis(20));
        };
        let row = rows
            .iter()
            .find(|row| row.path == "/wireguard-e2e")
            .expect("captured request row from WireGuard TLS/HTTP handoff");
        assert_eq!(row.source_type, "gateway");
        assert_eq!(row.identity_source, "wireguard_peer");
        assert_eq!(row.confidence, "confirmed");
        let device_id = row
            .device_id
            .clone()
            .expect("confirmed device_id must be assigned");
        let registry = store.device_registry();
        let device = registry
            .get_device(&device_id)
            .unwrap()
            .expect("device row exists");
        assert_eq!(
            device.transport,
            crate::device_registry::DeviceTransport::WireGuard
        );
        assert_eq!(device.identity_source, "wireguard_peer");
        assert_eq!(device.confidence, "confirmed");
        assert_eq!(device.public_key.as_deref(), Some(peer_public_key.as_str()));
        assert_eq!(device.tunnel_addr, Some(IpAddr::V4(peer_tunnel_ip)));
        assert_eq!(device.display_name, "e2e-wg");

        drop(runtime);
        transparent_task.abort();
        upstream_task.abort();
        proxy_task.abort();
        tokio_runtime.shutdown_background();
        drop(dir);
    }

    #[test]
    fn wireguard_typed_handoff_reaches_real_hudsucker_tls_mitm_with_confirmed_device() {
        use std::io::{Read as _, Write as _};

        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("tls-e2e-wg", Some("127.0.0.1")).unwrap();
        let peer_public_key = delivery.peer().public_key.clone().unwrap();
        let peer_tunnel_ip = delivery.peer().tunnel_ip;

        let handoff_path = dir.path.join("handoff.json");
        let signer = crate::gateway_handoff::HandoffSigner::generate_instance_lifetime(
            "wg-tls-e2e-instance",
            1,
            "wg-tls-e2e-network",
        )
        .unwrap();
        signer.write_key_file(&handoff_path, None).unwrap();
        let verifier = crate::gateway_handoff::HandoffRuntime::with_key_file(&handoff_path);

        let capture_db = dir.path.join("history-tls.sqlite");
        let store = Arc::new(crate::store::Store::open(&capture_db).unwrap());
        let (events, _) = tokio::sync::broadcast::channel::<String>(64);
        let capture_state = Arc::new(crate::capture::CaptureState {
            store: store.clone(),
            events,
            rules: Arc::new(tokio::sync::RwLock::new(crate::rules::Rules::default())),
            passthrough: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            handoff: verifier.clone(),
        });

        let ca_material = crate::ca::load_or_create(&dir.path.join("tls-e2e-ca")).unwrap();
        let ca_body: String = ca_material
            .cert_pem
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect();
        let ca_der = {
            use base64::Engine as _;
            base64::engine::general_purpose::STANDARD
                .decode(ca_body)
                .unwrap()
        };
        let hudsucker_issuer = crate::ca::issuer(&ca_material).unwrap();
        let authority = hudsucker::certificate_authority::RcgenAuthority::new(
            hudsucker_issuer,
            24 * 3600,
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        );

        // Local HTTPS upstream, signed by the same test CA used by Hudsucker.
        let upstream_key = hudsucker::rcgen::KeyPair::from_pem(&ca_material.key_pem).unwrap();
        let upstream_issuer =
            hudsucker::rcgen::Issuer::from_ca_cert_pem(&ca_material.cert_pem, upstream_key)
                .unwrap();
        let server_key = hudsucker::rcgen::KeyPair::generate().unwrap();
        let mut server_params =
            hudsucker::rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        server_params
            .distinguished_name
            .push(hudsucker::rcgen::DnType::CommonName, "ProxyBot R10 TLS upstream");
        server_params
            .extended_key_usages
            .push(hudsucker::rcgen::ExtendedKeyUsagePurpose::ServerAuth);
        let server_cert = server_params.signed_by(&server_key, &upstream_issuer).unwrap();
        let server_cert_der = server_cert.der().clone();
        let server_key_der = hudsucker::rustls::pki_types::PrivateKeyDer::Pkcs8(
            hudsucker::rustls::pki_types::PrivatePkcs8KeyDer::from(server_key.serialize_der()),
        );
        let server_config = Arc::new(
            hudsucker::rustls::ServerConfig::builder_with_provider(Arc::new(
                hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![server_cert_der.clone()], server_key_der)
            .unwrap(),
        );
        let upstream_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let upstream_port = upstream_listener.local_addr().unwrap().port();
        let upstream_thread = thread::spawn(move || {
            let (stream, _) = upstream_listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let connection = hudsucker::rustls::ServerConnection::new(server_config).unwrap();
            let mut tls = hudsucker::rustls::StreamOwned::new(connection, stream);
            let mut request = Vec::new();
            let mut buffer = [0u8; 4096];
            loop {
                match tls.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(length) => {
                        request.extend_from_slice(&buffer[..length]);
                        if request.windows(4).any(|window| window == b"\r\n\r\n") {
                            break;
                        }
                    }
                    Err(error) => panic!("test TLS upstream read failed: {error}"),
                }
            }
            let request_text = String::from_utf8_lossy(&request).into_owned();
            let body = "tls-wireguard-ok";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            tls.write_all(response.as_bytes()).unwrap();
            tls.flush().unwrap();
            tls.conn.send_close_notify();
            let _ = tls.conn.write_tls(&mut tls.sock);
            let _ = tls.sock.flush();
            request_text
        });

        let tokio_runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let hudsucker_listener = tokio_runtime
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))
            .unwrap();
        let hudsucker_addr = hudsucker_listener.local_addr().unwrap();
        let mut upstream_roots = hudsucker::rustls::RootCertStore::empty();
        upstream_roots
            .add(hudsucker::rustls::pki_types::CertificateDer::from(
                ca_der.clone(),
            ))
            .unwrap();
        let upstream_tls_config =
            hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
                hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(upstream_roots)
            .with_no_client_auth();
        let upstream_connector = hyper_rustls::HttpsConnectorBuilder::new()
            .with_tls_config(upstream_tls_config)
            .https_or_http()
            .enable_http1()
            .build();
        let proxy = hudsucker::Proxy::builder()
            .with_listener(hudsucker_listener)
            .with_ca(authority)
            .with_http_connector(upstream_connector)
            .with_http_handler(crate::capture::CaptureHandler::new(capture_state.clone()))
            .with_websocket_handler(crate::capture::CaptureHandler::new(capture_state.clone()))
            .build()
            .unwrap();
        let proxy_task = tokio_runtime.spawn(async move {
            let _ = proxy.start().await;
        });

        let reserved = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let transparent_addr = reserved.local_addr().unwrap();
        drop(reserved);
        let transparent_verifier = verifier.clone();
        let transparent_task = tokio_runtime.spawn(async move {
            let _ = crate::transparent::serve_with_tls_port(
                transparent_addr,
                hudsucker_addr,
                Some(transparent_verifier),
                upstream_port,
            )
            .await;
        });
        let probe_deadline = Instant::now() + Duration::from_secs(2);
        loop {
            match TcpStream::connect_timeout(&transparent_addr, Duration::from_millis(100)) {
                Ok(probe) => {
                    drop(probe);
                    break;
                }
                Err(_) if Instant::now() < probe_deadline => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("transparent adapter did not start: {error}"),
            }
        }

        let runtime = WireGuardRuntime::start(
            runtime_config(&path, transparent_addr, None),
            Arc::new(LocalTransparentHandoff::with_signer(
                transparent_addr,
                Arc::new(signer),
            )),
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 73);
        let handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 443, 40_013);
        client.pump_until(Duration::from_secs(4), |client| {
            client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
        });

        let mut client_roots = hudsucker::rustls::RootCertStore::empty();
        client_roots
            .add(hudsucker::rustls::pki_types::CertificateDer::from(
                ca_der.clone(),
            ))
            .unwrap();
        let client_config =
            hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
                hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(client_roots)
            .with_no_client_auth();
        let server_name =
            hudsucker::rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let connection =
            hudsucker::rustls::ClientConnection::new(Arc::new(client_config), server_name).unwrap();
        let mut tls = hudsucker::rustls::StreamOwned::new(
            connection,
            TestClientIo {
                client: &mut client,
                handle,
            },
        );
        tls.write_all(
            b"GET /wireguard-tls HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        )
        .unwrap();
        tls.flush().unwrap();
        let mut response = Vec::new();
        let mut buffer = [0u8; 2048];
        loop {
            match tls.read(&mut buffer) {
                Ok(0) => break,
                Ok(length) => {
                    response.extend_from_slice(&buffer[..length]);
                    if response.windows(16).any(|window| window == b"tls-wireguard-ok") {
                        break;
                    }
                }
                Err(error) => {
                    assert!(
                        !response.is_empty() || error.kind() == std::io::ErrorKind::UnexpectedEof,
                        "TLS client read failed: {error}"
                    );
                    break;
                }
            }
        }
        assert!(
            String::from_utf8_lossy(&response).contains("tls-wireguard-ok"),
            "decrypted HTTP response missing: {}",
            String::from_utf8_lossy(&response)
        );
        drop(tls);

        let upstream_request = upstream_thread.join().unwrap();
        assert!(upstream_request.contains("GET /wireguard-tls"), "{upstream_request}");
        let wait_deadline = Instant::now() + Duration::from_secs(4);
        let rows = loop {
            let rows = store.list(&crate::store::ListFilter::default()).unwrap();
            if rows.iter().any(|row| row.path == "/wireguard-tls") || Instant::now() >= wait_deadline {
                break rows;
            }
            thread::sleep(Duration::from_millis(20));
        };
        let row = rows
            .iter()
            .find(|row| row.path == "/wireguard-tls")
            .expect("TLS MITM request captured");
        assert_eq!(row.source_type, "gateway");
        assert_eq!(row.identity_source, "wireguard_peer");
        assert_eq!(row.confidence, "confirmed");
        let device_id = row.device_id.clone().expect("confirmed TLS device_id");
        let device = store
            .device_registry()
            .get_device(&device_id)
            .unwrap()
            .expect("TLS device row");
        assert_eq!(
            device.transport,
            crate::device_registry::DeviceTransport::WireGuard
        );
        assert_eq!(device.confidence, "confirmed");
        assert_eq!(device.public_key.as_deref(), Some(peer_public_key.as_str()));
        assert_eq!(device.tunnel_addr, Some(IpAddr::V4(peer_tunnel_ip)));

        drop(runtime);
        transparent_task.abort();
        proxy_task.abort();
        tokio_runtime.shutdown_background();
        drop(dir);
    }

    #[test]
    fn local_transparent_handoff_is_a_real_local_tcp_connection() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buffer = [0u8; 4];
            stream.read_exact(&mut buffer).unwrap();
            assert_eq!(&buffer, b"ping");
            stream.write_all(b"pong").unwrap();
        });
        let request = HandoffRequest {
            peer: PeerContext::wireguard_transport_confirmed(
                "peer-key",
                "10.7.0.2".parse().unwrap(),
            ),
            destination: SocketAddr::from(([127, 0, 0, 1], 8089)),
        };
        let mut stream = LocalTransparentHandoff::new(addr)
            .connect(&request)
            .unwrap();
        stream.write_all(b"ping").unwrap();
        let mut response = [0u8; 4];
        stream.read_exact(&mut response).unwrap();
        assert_eq!(&response, b"pong");
        server.join().unwrap();
    }

    #[test]
    fn malformed_packet_classifiers_are_boundary_safe() {
        let server_ip = Ipv4Addr::new(10, 7, 0, 1);
        for length in 0..=64 {
            let zeros = vec![0u8; length];
            assert_eq!(classify_ipv4_packet(&zeros, server_ip), Ipv4PolicyClass::BlockedOther);
            assert_eq!(ipv6_udp_destination_port(&zeros), None);
        }
        for header_len_words in 0..=15u8 {
            for declared_len in 0..80usize {
                let mut packet = vec![0u8; declared_len];
                if let Some(first) = packet.first_mut() {
                    *first = 0x40 | (header_len_words & 0x0f);
                }
                if packet.len() > 9 {
                    packet[9] = 17;
                }
                // Must never panic regardless of IHL/total length mismatch.
                let _ = classify_ipv4_packet(&packet, server_ip);
            }
        }
        for truncated in 0..80usize {
            let mut record = vec![0u8; truncated];
            if record.len() >= 2 {
                record[0] = 0x16;
                record[1] = 0x03;
            }
            let _ = crate::transparent::parse_sni(&record);
        }
    }

    #[test]
    fn unsupported_udp_quic_and_ipv6_are_dropped_and_counted() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("drop-check", Some("127.0.0.1")).unwrap();
        let handoff = Arc::new(RecordingHandoff {
            target: SocketAddr::from(([127, 0, 0, 1], 1)),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let runtime = WireGuardRuntime::start(
            runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None),
            handoff,
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 51);
        let mut udp_socket = udp::Socket::new(
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 2], vec![0u8; 512]),
            udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 2], vec![0u8; 512]),
        );
        udp_socket.bind(53002).unwrap();
        let udp_handle = client.sockets.add(udp_socket);
        client
            .sockets
            .get_mut::<udp::Socket>(udp_handle)
            .send_slice(
                b"quic-payload",
                (IpAddress::Ipv4(Ipv4Addr::new(10, 7, 0, 1)), 443),
            )
            .unwrap();
        client.pump_until(Duration::from_secs(3), |_| {
            runtime.status().quic_blocked >= 1
        });

        let mut ipv6 = vec![0u8; 48];
        ipv6[0] = 0x60;
        ipv6[5] = 8;
        ipv6[6] = 17;
        ipv6[7] = 64;
        ipv6[8..24].copy_from_slice(&[0xfd; 16]);
        ipv6[24..40].copy_from_slice(&[0xfd; 16]);
        ipv6[42] = 0x01;
        ipv6[43] = 0xbb; // UDP/443 (QUIC) over IPv6 is dropped too
        let mut encrypted = vec![0u8; MAX_UDP_PACKET];
        if let TunnResult::WriteToNetwork(data) = client.tunn.encapsulate(&ipv6, &mut encrypted) {
            client.udp.send_to(data, server_addr).unwrap();
        } else {
            panic!("client must have a session for the IPv6 drop check");
        }
        client.pump_until(Duration::from_secs(3), |_| {
            runtime.status().ipv6_dropped >= 1
        });
        let status = runtime.status();
        assert!(status.unsupported_protocol_dropped >= 1);
        assert!(status.ipv6_dropped >= 1);
        assert!(status.udp_blocked >= 2);
        assert!(status.quic_blocked >= 2);
        assert!(status.udp_blocked >= status.quic_blocked);
        assert_eq!(status.other_dropped, 0);
        let traffic = status.traffic_observability();
        assert_eq!(traffic.policy.udp.handling, TrafficHandling::Blocked);
        assert_eq!(
            traffic.policy.udp.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(traffic.policy.quic.handling, TrafficHandling::Blocked);
        assert_eq!(
            traffic.policy.quic.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(traffic.policy.ipv6.handling, TrafficHandling::Blocked);
        assert_eq!(traffic.counters.udp_direct, Some(0));
        assert_eq!(traffic.counters.quic_direct, Some(0));
        assert_eq!(traffic.counters.quic_blocked, Some(status.quic_blocked));
        assert_eq!(traffic.counters.ipv6_dropped, Some(status.ipv6_dropped));
        assert_eq!(traffic.counters_status, TrafficCountersStatus::Live);
        assert!(traffic.updated_at_ms.is_some());
        drop(runtime);
        drop(dir);
    }

    #[test]
    fn http_and_https_handoffs_have_separate_captured_counters() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager
            .add_peer("capture-split", Some("127.0.0.1"))
            .unwrap();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let target = listener.local_addr().unwrap();
        let target_thread = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut buffer = [0u8; 1024];
                let _ = stream.read(&mut buffer);
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
            }
        });
        let handoff = Arc::new(RecordingHandoff {
            target,
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let runtime =
            WireGuardRuntime::start(runtime_config(&path, target, None), handoff).unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let mut client = TestClient::new(&delivery, server_addr, 13);
        for (port, local_port, path) in [(80u16, 40_020u16, "/http"), (443u16, 40_021u16, "/https")]
        {
            let handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), port, local_port);
            client.pump_until(Duration::from_secs(4), |client| {
                client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
            });
            let socket = client.sockets.get_mut::<tcp::Socket>(handle);
            socket
                .send_slice(format!("GET {path} HTTP/1.1\r\nHost: example.test\r\n\r\n").as_bytes())
                .unwrap();
            let mut response = Vec::new();
            client.pump_until(Duration::from_secs(4), |client| {
                let socket = client.sockets.get_mut::<tcp::Socket>(handle);
                let mut buffer = [0u8; 512];
                if socket.can_recv() {
                    if let Ok(length) = socket.recv_slice(&mut buffer) {
                        response.extend_from_slice(&buffer[..length]);
                    }
                }
                response.windows(2).any(|window| window == b"ok")
            });
        }
        target_thread.join().unwrap();
        let status = runtime.status();
        assert!(status.http_captured >= 1);
        assert!(status.https_captured >= 1);
        assert!(status.tcp_accepted >= 2);
        let traffic = status.traffic_observability();
        assert_eq!(traffic.counters.http_captured, Some(status.http_captured));
        assert_eq!(traffic.counters.https_captured, Some(status.https_captured));
        assert_eq!(traffic.policy.http.handling, TrafficHandling::Captured);
        assert_eq!(traffic.policy.https.handling, TrafficHandling::Captured);
        drop(runtime);
        drop(dir);
    }

    #[test]
    fn restart_does_not_inherit_counters_or_policy_state() {
        let (dir, path, mut manager) = peer_state();
        let _delivery = manager
            .add_peer("restart-policy", Some("127.0.0.1"))
            .unwrap();
        let handoff = Arc::new(RecordingHandoff {
            target: SocketAddr::from(([127, 0, 0, 1], 1)),
            requests: Arc::new(Mutex::new(Vec::new())),
        });
        let mut runtime = WireGuardRuntime::start(
            runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None),
            handoff.clone(),
        )
        .unwrap();
        let server_addr = runtime.status().listen_addr.unwrap();
        let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
        udp.send_to(b"not-a-valid-wireguard-datagram", server_addr)
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let status = runtime.status();
            if status.rejected_packets >= 1 {
                break;
            }
            assert!(Instant::now() < deadline, "rejected packet wasn't counted");
            thread::sleep(Duration::from_millis(5));
        }
        let first = runtime.status();
        assert!(first.rejected_packets >= 1);
        let first_traffic = first.traffic_observability();
        assert_eq!(first_traffic.counters_status, TrafficCountersStatus::Live);
        let first_updated = first_traffic.updated_at_ms.unwrap();
        assert!(first_updated > 0);
        runtime.stop();

        let mut config = runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None);
        config.policy = TrafficPolicy::new(true);
        let mut restarted = WireGuardRuntime::start(config, handoff).unwrap();
        let second = restarted.status();
        assert!(second.policy.block_quic);
        assert_eq!(second.rejected_packets, 0);
        assert_eq!(second.http_captured, 0);
        assert_eq!(second.https_captured, 0);
        assert_eq!(second.dns_queries, 0);
        assert_eq!(second.dns_relayed, 0);
        assert_eq!(second.dns_failures, 0);
        assert_eq!(second.udp_blocked, 0);
        assert_eq!(second.quic_blocked, 0);
        assert_eq!(second.ipv6_dropped, 0);
        assert!(second.traffic_updated_at_ms >= first_updated);
        let second_traffic = second.traffic_observability();
        assert_eq!(
            second_traffic.policy.quic.handling,
            TrafficHandling::Blocked
        );
        assert_eq!(
            second_traffic.policy.quic.inspection,
            TrafficInspection::Uninspected
        );
        assert_eq!(second_traffic.counters.quic_direct, Some(0));
        assert_eq!(second_traffic.counters_status, TrafficCountersStatus::Live);
        assert_eq!(second_traffic.counters.rejected_packets, Some(0));
        assert!(second_traffic.updated_at_ms.is_some());
        restarted.stop();
        drop(dir);
    }
}
