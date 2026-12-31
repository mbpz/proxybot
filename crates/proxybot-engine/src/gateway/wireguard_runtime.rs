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

use crate::gateway::handoff::HandoffSigner;
use crate::gateway::transport::{
    HandoffRequest, HandoffStream, PeerContext, PeerHandoff, TrafficPolicy,
};
use crate::gateway::wireguard_peer::{
    WireGuardPeerManager, WireGuardRuntimeMaterial, WireGuardServerConfig,
};
use anyhow::{anyhow, bail, Context, Result};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use boringtun::noise::rate_limiter::RateLimiter;
use boringtun::noise::{Packet, Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use proxybot_core::{
    Confidence, DeviceTransport, EvidenceFreshness, EvidenceLayer, FlowDirection,
    FlowEvidenceBuffer, FlowEvidenceCounters, FlowEvidenceSnapshot, FlowOutcome, FlowRecord,
    FlowTuple, IdentitySource, IpProtocol, IpVersion,
};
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
const MAX_FLOW_EVIDENCE_RECORDS: usize = 256;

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

fn udp_send_was_complete(result: &io::Result<usize>, expected_len: usize) -> bool {
    matches!(result, Ok(sent) if *sent == expected_len)
}

fn parse_flow_tuple(packet: &[u8]) -> Option<FlowTuple> {
    let version = packet.first()? >> 4;
    match version {
        4 => parse_ipv4_flow_tuple(packet),
        6 => parse_ipv6_flow_tuple(packet),
        _ => None,
    }
}

fn parse_ipv4_flow_tuple(packet: &[u8]) -> Option<FlowTuple> {
    if packet.len() < 20 || packet[0] >> 4 != 4 {
        return None;
    }
    let header_len = usize::from(packet[0] & 0x0f) * 4;
    if header_len < 20 || packet.len() < header_len {
        return None;
    }
    let total_len = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
    if total_len < header_len || total_len > packet.len() {
        return None;
    }
    let packet = &packet[..total_len];
    let protocol = IpProtocol::from_number(packet[9]);
    let fragment_offset = (u16::from(packet[6] & 0x1f) << 8) | u16::from(packet[7]);
    let fragmented = fragment_offset != 0 || packet[6] & 0x20 != 0;
    let ports = (!fragmented)
        .then(|| transport_ports(packet, header_len, protocol))
        .flatten();
    Some(FlowTuple {
        ip_version: IpVersion::Ipv4,
        protocol,
        source_ip: Some(Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]).into()),
        source_port: ports.map(|(source, _)| source),
        destination_ip: Some(Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]).into()),
        destination_port: ports.map(|(_, destination)| destination),
    })
}

fn parse_ipv6_flow_tuple(packet: &[u8]) -> Option<FlowTuple> {
    if packet.len() < 40 || packet[0] >> 4 != 6 {
        return None;
    }
    let source = <[u8; 16]>::try_from(&packet[8..24]).ok()?;
    let destination = <[u8; 16]>::try_from(&packet[24..40]).ok()?;
    let payload_len = usize::from(u16::from_be_bytes([packet[4], packet[5]]));
    let total_len = 40usize.checked_add(payload_len)?;
    if total_len > packet.len() {
        return None;
    }
    let packet = &packet[..total_len];
    let mut next_header = packet[6];
    let mut offset = 40usize;
    let mut fragmented = false;

    // Walk the common unencrypted IPv6 extension headers only far enough to
    // recover the real transport protocol and ports. Unknown/encrypted tail
    // headers remain represented as their own protocol with unknown ports.
    for _ in 0..8 {
        match next_header {
            0 | 43 | 60 => {
                let header = packet.get(offset..offset + 2)?;
                let extension_len = (usize::from(header[1]) + 1).checked_mul(8)?;
                let end = offset.checked_add(extension_len)?;
                if end > packet.len() {
                    return None;
                }
                next_header = header[0];
                offset = end;
            }
            44 => {
                let header = packet.get(offset..offset + 8)?;
                next_header = header[0];
                // Ports on any fragment are withheld: only a complete
                // unfragmented transport header proves the full tuple.
                fragmented = true;
                offset = offset.checked_add(8)?;
            }
            51 => {
                let header = packet.get(offset..offset + 2)?;
                // RFC 4302 encodes AH length in 32-bit words minus two. A
                // zero value is below the mandatory 12-byte minimum and
                // cannot be used to walk into a fabricated transport header.
                if header[1] == 0 {
                    return None;
                }
                let extension_len = (usize::from(header[1]) + 2).checked_mul(4)?;
                let end = offset.checked_add(extension_len)?;
                if end > packet.len() {
                    return None;
                }
                next_header = header[0];
                offset = end;
            }
            _ => break,
        }
    }

    let protocol = IpProtocol::from_number(next_header);
    let ports = (!fragmented)
        .then(|| transport_ports(packet, offset, protocol))
        .flatten();
    Some(FlowTuple {
        ip_version: IpVersion::Ipv6,
        protocol,
        source_ip: Some(std::net::Ipv6Addr::from(source).into()),
        source_port: ports.map(|(source, _)| source),
        destination_ip: Some(std::net::Ipv6Addr::from(destination).into()),
        destination_port: ports.map(|(_, destination)| destination),
    })
}

/// Return transport ports only when the complete unfragmented TCP or UDP
/// header is present and its own length/header fields agree with the IP
/// payload. A four-byte port prefix alone is not enough evidence for L4.
fn transport_ports(packet: &[u8], offset: usize, protocol: IpProtocol) -> Option<(u16, u16)> {
    let payload = packet.get(offset..)?;
    match protocol {
        IpProtocol::Tcp => {
            if payload.len() < 20 {
                return None;
            }
            let data_offset = usize::from(payload[12] >> 4) * 4;
            if data_offset < 20 || data_offset > payload.len() {
                return None;
            }
        }
        IpProtocol::Udp => {
            if payload.len() < 8 {
                return None;
            }
            let datagram_len = usize::from(u16::from_be_bytes([payload[4], payload[5]]));
            if datagram_len < 8 || datagram_len > payload.len() {
                return None;
            }
        }
        _ => return None,
    }
    Some((
        u16::from_be_bytes([payload[0], payload[1]]),
        u16::from_be_bytes([payload[2], payload[3]]),
    ))
}

/// Bounded, payload-free flow table fed only by packets actually observed on
/// the native WireGuard data plane. Records aggregate matching observations;
/// cumulative packet/byte counters survive record eviction. `l4_flows` is the
/// number of L4 flow records still retained in the bounded table.
#[derive(Debug)]
struct WireGuardFlowCollector {
    records: FlowEvidenceBuffer,
    l3_packets: u64,
    l3_bytes: u64,
    l4_packets: u64,
    l4_bytes: u64,
    started_at_ms: i64,
    updated_at_ms: i64,
    revision: u64,
}

impl WireGuardFlowCollector {
    fn new(capacity: usize, started_at_ms: i64) -> Self {
        Self {
            records: FlowEvidenceBuffer::new(capacity),
            l3_packets: 0,
            l3_bytes: 0,
            l4_packets: 0,
            l4_bytes: 0,
            started_at_ms,
            updated_at_ms: started_at_ms,
            revision: 0,
        }
    }

    fn revision(&self) -> u64 {
        self.revision
    }

    fn observe(
        &mut self,
        peer: Option<&PeerRuntime>,
        packet: &[u8],
        direction: FlowDirection,
        outcome: FlowOutcome,
        observed_at_ms: i64,
    ) {
        let tuple = parse_flow_tuple(packet).unwrap_or_default();
        let layer = if tuple.kind() == proxybot_core::TupleKind::FiveTuple {
            EvidenceLayer::L4Flow
        } else {
            EvidenceLayer::L3Packet
        };
        let bytes = packet.len() as u64;
        self.l3_packets = self.l3_packets.saturating_add(1);
        self.l3_bytes = self.l3_bytes.saturating_add(bytes);
        if layer == EvidenceLayer::L4Flow {
            self.l4_packets = self.l4_packets.saturating_add(1);
            self.l4_bytes = self.l4_bytes.saturating_add(bytes);
        }
        let identity = peer.map(|peer| {
            (
                Some(peer.public_key.clone()),
                Some(IdentitySource::WireGuardPeer),
                Some(Confidence::Confirmed),
            )
        });
        let (device_id, identity_source, confidence) = identity.unwrap_or((None, None, None));
        let key = FlowRecord {
            layer,
            backend: Some(DeviceTransport::WireGuard),
            device_id,
            identity_source,
            confidence,
            tuple,
            direction,
            outcome,
            packets: None,
            bytes: None,
            started_at_ms: None,
            last_seen_at_ms: None,
        };
        if self.records.capacity() == 0 {
            self.updated_at_ms = observed_at_ms;
            self.revision = self.revision.wrapping_add(1);
            return;
        }
        let updated = self
            .records
            .iter_mut()
            .find(|record| {
                record.layer == key.layer
                    && record.backend == key.backend
                    && record.device_id == key.device_id
                    && record.identity_source == key.identity_source
                    && record.confidence == key.confidence
                    && record.tuple == key.tuple
                    && record.direction == key.direction
                    && record.outcome == key.outcome
            })
            .map(|record| {
                record.packets = Some(record.packets.unwrap_or(0).saturating_add(1));
                record.bytes = Some(record.bytes.unwrap_or(0).saturating_add(bytes));
                record.last_seen_at_ms = Some(observed_at_ms);
            })
            .is_some();
        if !updated {
            self.records.push(FlowRecord {
                packets: Some(1),
                bytes: Some(bytes),
                started_at_ms: Some(observed_at_ms),
                last_seen_at_ms: Some(observed_at_ms),
                ..key
            });
        }
        self.updated_at_ms = observed_at_ms;
        self.revision = self.revision.wrapping_add(1);
    }

    fn snapshot(&self, freshness: EvidenceFreshness) -> FlowEvidenceSnapshot {
        let retained_l4_flows = self
            .records
            .iter()
            .filter(|record| record.layer == EvidenceLayer::L4Flow)
            .count();
        FlowEvidenceSnapshot {
            records: self.records.records(),
            counters: FlowEvidenceCounters {
                l3_packets: Some(self.l3_packets),
                l3_bytes: Some(self.l3_bytes),
                l4_flows: Some(retained_l4_flows as u64),
                l4_packets: Some(self.l4_packets),
                l4_bytes: Some(self.l4_bytes),
                ..FlowEvidenceCounters::default()
            },
            freshness,
            updated_at_ms: Some(self.updated_at_ms.max(self.started_at_ms)),
        }
    }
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
    pub health: crate::gateway::transport::GatewayHealth,
    pub listen_addr: Option<SocketAddr>,
    pub server_public_key: String,
    pub peers: Vec<WireGuardPeerStatus>,
    pub instance_id: String,
    pub started_at_ms: i64,
    pub last_heartbeat_at_ms: i64,
    pub last_error: Option<String>,
    pub events: Vec<crate::gateway::transport::TransportEvent>,
    pub policy: TrafficPolicy,
    pub traffic_updated_at_ms: i64,
    pub flow_evidence: FlowEvidenceSnapshot,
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
            health: crate::gateway::transport::GatewayHealth::Starting,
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
            flow_evidence: FlowEvidenceSnapshot::unavailable(),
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

    pub fn traffic_observability(&self) -> crate::gateway::transport::TrafficObservability {
        let counters = crate::gateway::transport::TrafficCounters {
            http_captured: Some(self.http_captured),
            https_captured: Some(self.https_captured),
            dns_queries: Some(self.dns_queries),
            dns_relayed: Some(self.dns_relayed),
            dns_direct: Some(0),
            dns_failures: Some(self.dns_failures),
            udp_direct: Some(0),
            udp_blocked: Some(self.udp_blocked),
            quic_direct: Some(0),
            quic_blocked: Some(self.quic_blocked),
            ipv6_dropped: Some(self.ipv6_dropped),
            other_dropped: Some(self.other_dropped),
            rejected_packets: Some(self.rejected_packets),
        };
        crate::gateway::transport::TrafficObservability::wireguard(
            counters,
            self.health,
            self.traffic_updated_at_ms,
        )
    }

    fn push_event(&mut self, event: crate::gateway::transport::TransportEvent) {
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
        if peer.transport != crate::gateway::transport::TransportId::WireGuard
            || peer.identity != crate::gateway::transport::PeerIdentity::TransportConfirmed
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
        let handoff_peer = crate::gateway::handoff::HandoffPeer::wireguard_peer(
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

use crate::gateway::wireguard_peer::WireGuardRuntimePeer;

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
    flow_collector: WireGuardFlowCollector,
    published_flow_revision: u64,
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
        let initialized_at = now_ms();
        let flow_collector = WireGuardFlowCollector::new(MAX_FLOW_EVIDENCE_RECORDS, initialized_at);
        {
            let mut status = shared
                .lock()
                .map_err(|_| anyhow!("WireGuard status lock poisoned"))?;
            status.health = crate::gateway::transport::GatewayHealth::Running;
            status.listen_addr = Some(actual_addr);
            status.server_public_key = loaded.server_public_key.clone();
            status.policy = config.policy;
            status.last_heartbeat_at_ms = initialized_at;
            status.traffic_updated_at_ms = initialized_at;
            status.flow_evidence = flow_collector.snapshot(EvidenceFreshness::Live);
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
            status.push_event(crate::gateway::transport::TransportEvent::Started {
                transport: crate::gateway::transport::TransportId::WireGuard,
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
            flow_collector,
            published_flow_revision: 0,
        })
    }

    fn run(mut self, stop: Arc<AtomicBool>) {
        let mut last_reload = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            // boringtun deliberately delegates the shared handshake rate-limit
            // window reset to its device loop. This runtime owns the loop, so
            // without this call the count never rolls over and every peer is
            // treated as under load after the initial handshake allowance.
            self.rate_limiter.reset_count();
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
                self.flow_collector.observe(
                    None,
                    &packet,
                    FlowDirection::RemoteToDevice,
                    FlowOutcome::Dropped,
                    now_ms(),
                );
                continue;
            };
            let Some(peer_index) = self
                .peers
                .iter()
                .position(|peer| IpAddr::V4(peer.tunnel_ip) == destination)
            else {
                self.other_dropped += 1;
                self.unsupported_protocol_dropped += 1;
                self.flow_collector.observe(
                    None,
                    &packet,
                    FlowDirection::RemoteToDevice,
                    FlowOutcome::Dropped,
                    now_ms(),
                );
                continue;
            };
            let peer_key = self.peers[peer_index].public_key.clone();
            let mut outcome = FlowOutcome::Unknown;
            let mut output = vec![0u8; MAX_UDP_PACKET];
            let mut network_packets = Vec::new();
            {
                let peer = &mut self.peers[peer_index];
                let result = peer.tunnel.encapsulate(&packet, &mut output);
                match result {
                    TunnResult::WriteToNetwork(data) => {
                        network_packets.push(data.to_vec());
                        outcome = FlowOutcome::Relayed;
                    }
                    TunnResult::Done => {}
                    TunnResult::Err(error) => {
                        peer.last_error = Some(format!("wireguard encapsulate: {error:?}"));
                        outcome = FlowOutcome::Dropped;
                    }
                    TunnResult::WriteToTunnelV4(_, _) | TunnResult::WriteToTunnelV6(_, _) => {}
                }
                if let Some(endpoint) = peer.endpoint {
                    let mut all_sent = outcome == FlowOutcome::Relayed;
                    for datagram in network_packets {
                        let send_result = self.udp.send_to(&datagram, endpoint);
                        if !udp_send_was_complete(&send_result, datagram.len()) {
                            all_sent = false;
                            peer.last_error = Some(match send_result {
                                Ok(sent) => format!(
                                    "wireguard UDP send incomplete: sent {sent} of {} bytes",
                                    datagram.len()
                                ),
                                Err(error) => format!("wireguard UDP send: {error}"),
                            });
                        }
                    }
                    if outcome == FlowOutcome::Relayed && !all_sent {
                        outcome = FlowOutcome::Dropped;
                    }
                } else if outcome == FlowOutcome::Relayed {
                    outcome = FlowOutcome::Dropped;
                }
            }
            let peer = self.peers.iter().find(|peer| peer.public_key == peer_key);
            self.flow_collector.observe(
                peer,
                &packet,
                FlowDirection::RemoteToDevice,
                outcome,
                now_ms(),
            );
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
                            self.flow_collector.observe(
                                Some(peer),
                                packet,
                                FlowDirection::DeviceToRemote,
                                FlowOutcome::Dropped,
                                now_ms(),
                            );
                            error = Some("WireGuard packet source outside peer AllowedIPs".into());
                        } else {
                            match classify_ipv4_packet(packet, self.server_ip) {
                                Ipv4PolicyClass::Http
                                | Ipv4PolicyClass::Https
                                | Ipv4PolicyClass::Dns => {
                                    self.flow_collector.observe(
                                        Some(peer),
                                        packet,
                                        FlowDirection::DeviceToRemote,
                                        FlowOutcome::Unknown,
                                        now_ms(),
                                    );
                                    tunnel_packets.push(packet.to_vec());
                                }
                                Ipv4PolicyClass::BlockedQuic => {
                                    self.flow_collector.observe(
                                        Some(peer),
                                        packet,
                                        FlowDirection::DeviceToRemote,
                                        FlowOutcome::Dropped,
                                        now_ms(),
                                    );
                                    self.udp_blocked += 1;
                                    self.quic_blocked += 1;
                                    self.unsupported_protocol_dropped += 1;
                                    error = Some(
                                        "WireGuard IPv4 QUIC/UDP 443 blocked by fail-closed policy; packet dropped"
                                            .into(),
                                    );
                                }
                                Ipv4PolicyClass::BlockedUdp => {
                                    self.flow_collector.observe(
                                        Some(peer),
                                        packet,
                                        FlowDirection::DeviceToRemote,
                                        FlowOutcome::Dropped,
                                        now_ms(),
                                    );
                                    self.udp_blocked += 1;
                                    self.unsupported_protocol_dropped += 1;
                                    error = Some(
                                        "WireGuard IPv4 non-DNS UDP blocked by fail-closed policy; packet dropped"
                                            .into(),
                                    );
                                }
                                Ipv4PolicyClass::BlockedOther => {
                                    self.flow_collector.observe(
                                        Some(peer),
                                        packet,
                                        FlowDirection::DeviceToRemote,
                                        FlowOutcome::Dropped,
                                        now_ms(),
                                    );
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
                        self.flow_collector.observe(
                            Some(peer),
                            packet,
                            FlowDirection::DeviceToRemote,
                            FlowOutcome::Dropped,
                            now_ms(),
                        );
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

    fn publish(&mut self, final_stop: bool) {
        let Ok(mut status) = self.shared.lock() else {
            return;
        };
        let previous_health = status.health;
        if final_stop {
            status.health = crate::gateway::transport::GatewayHealth::Stopped;
        } else if status.health != crate::gateway::transport::GatewayHealth::RecoveryFailed {
            status.health = crate::gateway::transport::GatewayHealth::Running;
        }
        let published_at = now_ms();
        status.listen_addr = self.udp.local_addr().ok();
        status.server_public_key = self.server_public_key.clone();
        status.policy = self.config.policy;
        status.last_heartbeat_at_ms = published_at;
        status.traffic_updated_at_ms = published_at;
        let flow_revision = self.flow_collector.revision();
        if final_stop || flow_revision != self.published_flow_revision {
            status.flow_evidence = self.flow_collector.snapshot(if final_stop {
                EvidenceFreshness::Stale
            } else {
                EvidenceFreshness::Live
            });
            self.published_flow_revision = flow_revision;
        }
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
        if final_stop && previous_health != crate::gateway::transport::GatewayHealth::Stopped {
            status.push_event(crate::gateway::transport::TransportEvent::Stopped {
                transport: crate::gateway::transport::TransportId::WireGuard,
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
                            status.health =
                                crate::gateway::transport::GatewayHealth::RecoveryFailed;
                            status.last_error = Some(message.clone());
                            status.push_event(
                                crate::gateway::transport::TransportEvent::RecoveryFailed {
                                    transport: crate::gateway::transport::TransportId::WireGuard,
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
            if status.health != crate::gateway::transport::GatewayHealth::Stopped {
                status.health = crate::gateway::transport::GatewayHealth::Stopped;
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
    use crate::gateway::transport::{
        PeerIdentity, TrafficCountersStatus, TrafficHandling, TrafficInspection, TrafficPolicy,
        TransportId,
    };
    use crate::gateway::wireguard_peer::{
        PeerDelivery, WireGuardPeerManager, WireGuardServerConfig,
    };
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
            crate::gateway::transport::GatewayHealth::Running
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
        let evidence = &status.flow_evidence;
        assert_eq!(evidence.freshness, EvidenceFreshness::Live);
        assert!(evidence.counters.l3_packets.is_some_and(|count| count >= 2));
        assert!(evidence
            .records
            .iter()
            .any(|record| record.layer == EvidenceLayer::L4Flow
                && record.tuple.ip_version == IpVersion::Ipv4
                && record.tuple.protocol == IpProtocol::Tcp
                && record.tuple.destination_port == Some(80)
                && record.direction == FlowDirection::DeviceToRemote
                && record.outcome == FlowOutcome::Unknown
                && record.device_id.as_deref() == delivery.peer().public_key.as_deref()));
        assert!(evidence
            .records
            .iter()
            .any(|record| record.direction == FlowDirection::RemoteToDevice
                && record.outcome == FlowOutcome::Relayed));
        drop(runtime);
        drop(dir);
    }

    #[test]
    fn wireguard_handshake_rate_limiter_rolls_over() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("burst-client", Some("127.0.0.1")).unwrap();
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

        let handshake_reply_type = |index: u32| {
            let mut tunn = client_tunn(&delivery, index);
            let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
            udp.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
            let mut buffer = vec![0u8; MAX_UDP_PACKET];
            let initiation = match tunn.format_handshake_initiation(&mut buffer, false) {
                TunnResult::WriteToNetwork(packet) => packet.to_vec(),
                other => panic!("unexpected initiation result: {other:?}"),
            };
            udp.send_to(&initiation, server_addr).unwrap();
            let mut reply = [0u8; MAX_UDP_PACKET];
            let (length, _) = udp.recv_from(&mut reply).unwrap();
            assert!(length >= 4);
            reply[0]
        };

        // boringtun allows ten handshakes in a one-second window, then issues
        // a cookie reply for additional handshake initiations.
        for index in 0..10 {
            assert_eq!(handshake_reply_type(400 + index), 2);
        }
        assert_eq!(handshake_reply_type(410), 3);

        // The runtime loop must roll the counter over just as boringtun's
        // device loop does. Without this reset the peer remains permanently
        // "under load" and every later handshake gets another cookie reply.
        thread::sleep(Duration::from_millis(1_100));
        assert_eq!(handshake_reply_type(411), 2);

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
            crate::gateway::transport::GatewayHealth::Stopped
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
        let delivery = manager
            .add_peer("r10-concurrent", Some("127.0.0.1"))
            .unwrap();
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
            let handle =
                client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 41_000 + index as u16);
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
        client.pump_until(Duration::from_secs(4), |_| {
            runtime.status().tcp_accepted == 1
        });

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
    #[ignore = "R10b slow-sink soak: run minimal/r10b-daemon-soak.sh or --ignored r10b_"]
    fn r10b_slow_sink_rounds_soak() {
        let _r10b_serial = r10b_serial_guard();
        let process_pid = std::process::id();
        let baseline = r10b_sample_process(process_pid);
        let rounds = std::env::var("R10B_SLOW_SINK_ROUNDS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(3)
            .max(1);
        let mut sent_per_round = Vec::new();
        for round in 0..rounds {
            let (_dir, path, mut manager) = peer_state();
            let delivery = manager
                .add_peer("r10b-slow-sink", Some("127.0.0.1"))
                .unwrap();
            let runtime = WireGuardRuntime::start(
                runtime_config(&path, SocketAddr::from(([127, 0, 0, 1], 1)), None),
                Arc::new(NeverDrainHandoff),
            )
            .unwrap();
            let server_addr = runtime.status().listen_addr.unwrap();
            let mut client = TestClient::new(&delivery, server_addr, 400 + round as u32);
            let handle =
                client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, 46_000 + round as u16);
            client.pump_until(Duration::from_secs(4), |client| {
                client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
            });
            client.pump_until(Duration::from_secs(4), |_| {
                runtime.status().tcp_accepted == 1
            });
            let started = Instant::now();
            let deadline = started + Duration::from_millis(800);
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
                thread::sleep(Duration::from_millis(1));
            }
            assert!(
                sent < 2 * 1024 * 1024,
                "slow sink round {round} allowed unbounded send {sent}"
            );
            assert!(
                sent > 0,
                "slow sink round {round} made no write progress; backpressure assertion would be vacuous"
            );
            let status = runtime.status();
            assert_eq!(status.tcp_active, 1);
            assert_eq!(status.tcp_dropped, 0);
            sent_per_round.push(sent);
            drop(runtime);
        }
        let final_sample = r10b_sample_process(process_pid);
        eprintln!(
            "R10B-SLOW-SOAK rounds={rounds} sent_bytes={sent_per_round:?} baseline={baseline:?} final={final_sample:?}"
        );
        assert!(
            final_sample.rss_kb <= baseline.rss_kb + 64 * 1024,
            "slow sink soak RSS growth: baseline={} final={}",
            baseline.rss_kb,
            final_sample.rss_kb
        );
        assert!(
            final_sample.fds <= baseline.fds + 24,
            "slow sink soak fd growth: baseline={} final={}",
            baseline.fds,
            final_sample.fds
        );
        assert!(
            final_sample.threads <= baseline.threads + 16,
            "slow sink soak thread growth: baseline={} final={}",
            baseline.threads,
            final_sample.threads
        );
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
        crate::gateway::handoff::HandoffSigner::generate_instance_lifetime(
            "adapter-loop",
            1,
            "test-network",
        )
        .unwrap()
        .write_key_file(&handoff_path, None)
        .unwrap();
        let handoff_runtime = crate::gateway::handoff::HandoffRuntime::with_key_file(&handoff_path);
        let server_task = tokio_runtime.handle().spawn(async move {
            let _ = crate::runtime::transparent::serve(
                transparent_addr,
                proxy_addr,
                Some(handoff_runtime),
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

    static R10B_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn r10b_serial_guard() -> std::sync::MutexGuard<'static, ()> {
        R10B_SERIAL
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn r10b_binary() -> PathBuf {
        if let Some(path) = std::env::var_os("PROXYBOT_BIN") {
            return PathBuf::from(path);
        }
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let repo = manifest
            .parent()
            .and_then(|path| path.parent())
            .unwrap_or(manifest.as_path());
        for profile in ["release", "debug"] {
            let candidate = repo
                .join("minimal")
                .join("target")
                .join(profile)
                .join("proxybot");
            if candidate.is_file() {
                return candidate;
            }
        }
        panic!(
            "build `cargo build --release --manifest-path minimal/Cargo.toml` or set PROXYBOT_BIN"
        );
    }

    fn r10b_free_tcp_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn r10b_free_udp_port() -> u16 {
        std::net::UdpSocket::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port()
    }

    fn r10b_http_ready(port: u16, path: &str) -> bool {
        let mut stream = match TcpStream::connect_timeout(
            &SocketAddr::from(([127, 0, 0, 1], port)),
            Duration::from_millis(150),
        ) {
            Ok(stream) => stream,
            Err(_) => return false,
        };
        if stream
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .is_err()
        {
            return false;
        }
        let mut response = [0u8; 256];
        matches!(stream.read(&mut response), Ok(length) if length > 0 && response[..length].starts_with(b"HTTP/1.1 200"))
    }

    fn r10b_start_http_upstream() -> (SocketAddr, Arc<AtomicBool>, thread::JoinHandle<()>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let join = thread::spawn(move || {
            while !stop_thread.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        thread::spawn(move || {
                            let _ = stream.set_nonblocking(false);
                            let mut request = Vec::new();
                            let mut chunk = [0u8; 1024];
                            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                                match stream.read(&mut chunk) {
                                    Ok(0) | Err(_) => break,
                                    Ok(length) => request.extend_from_slice(&chunk[..length]),
                                }
                            }
                            let _ = stream.write_all(
                                b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 7\r\nConnection: close\r\n\r\nr10b-ok",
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
        (addr, stop, join)
    }

    fn r10b_http_through_daemon(
        delivery: &PeerDelivery,
        server_addr: SocketAddr,
        upstream_addr: SocketAddr,
        path: &str,
        local_port: u16,
        index: u32,
    ) -> String {
        let mut client = TestClient::new(delivery, server_addr, index);
        let handle = client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 80, local_port);
        client.pump_until(Duration::from_secs(6), |client| {
            client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
        });
        client
            .sockets
            .get_mut::<tcp::Socket>(handle)
            .send_slice(
                format!(
                    "GET {path} HTTP/1.1\r\nHost: {upstream_addr}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
        let mut response = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            client.pump();
            let socket = client.sockets.get_mut::<tcp::Socket>(handle);
            let mut buffer = [0u8; 2048];
            while socket.can_recv() {
                match socket.recv_slice(&mut buffer) {
                    Ok(length) if length > 0 => response.extend_from_slice(&buffer[..length]),
                    _ => break,
                }
            }
            if response.windows(7).any(|window| window == b"r10b-ok") {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "daemon HTTP capture timed out for {path}: {}",
                String::from_utf8_lossy(&response)
            );
            thread::sleep(Duration::from_millis(2));
        }
        let response = String::from_utf8_lossy(&response).into_owned();
        assert!(response.contains("200 OK"), "response: {response}");
        client.sockets.get_mut::<tcp::Socket>(handle).close();
        let close_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < close_deadline {
            client.pump();
            if matches!(
                client.sockets.get_mut::<tcp::Socket>(handle).state(),
                tcp::State::Closed | tcp::State::TimeWait
            ) {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }
        response
    }

    #[derive(Debug, Clone, Copy)]
    struct R10bSample {
        rss_kb: u64,
        cpu_percent: f64,
        fds: usize,
        threads: usize,
    }

    fn r10b_sample_process(pid: u32) -> R10bSample {
        let ps = std::process::Command::new("ps")
            .args(["-o", "rss=,%cpu=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&ps.stdout);
        let mut fields = text.split_whitespace();
        let rss_kb = fields.next().and_then(|v| v.parse().ok()).unwrap_or(0);
        let cpu_percent = fields.next().and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let lsof = std::process::Command::new("lsof")
            .args(["-p", &pid.to_string(), "-Fn"])
            .output()
            .unwrap();
        let fds = String::from_utf8_lossy(&lsof.stdout)
            .lines()
            .filter(|line| line.starts_with('f'))
            .count();
        let threads_ps = std::process::Command::new("ps")
            .args(["-M", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let threads = String::from_utf8_lossy(&threads_ps.stdout)
            .lines()
            .count()
            .saturating_sub(1);
        R10bSample {
            rss_kb,
            cpu_percent,
            fds,
            threads,
        }
    }

    fn r10b_dns_upstream() -> (SocketAddr, Arc<AtomicBool>, thread::JoinHandle<()>) {
        let socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let addr = socket.local_addr().unwrap();
        socket.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_thread = stop.clone();
        let join = thread::spawn(move || {
            let mut query = [0u8; 512];
            while !stop_thread.load(Ordering::Relaxed) {
                match socket.recv_from(&mut query) {
                    Ok((length, client)) => {
                        let mut response = query[..length].to_vec();
                        if response.len() >= 4 {
                            response[2] = 0x81;
                            response[3] = 0x80;
                        }
                        let _ = socket.send_to(&response, client);
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        (addr, stop, join)
    }

    struct R10bCleanup {
        binary: PathBuf,
        data_dir: PathBuf,
        key_path: PathBuf,
        proxy: Option<std::process::Child>,
        daemon_pid: Option<u32>,
    }

    impl Drop for R10bCleanup {
        fn drop(&mut self) {
            if self.daemon_pid.is_some() {
                let _ = std::process::Command::new(&self.binary)
                    .args(["gateway", "stop"])
                    .env("PROXYBOT_DATA_DIR", &self.data_dir)
                    .env("PROXYBOT_HANDOFF_KEY_FILE", &self.key_path)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
            }
            if let Some(proxy) = self.proxy.as_mut() {
                let _ = proxy.kill();
                let _ = proxy.wait();
            }
        }
    }

    fn r10b_pid_alive(pid: u32) -> bool {
        unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
    }

    #[test]
    #[ignore = "R10b real detached daemon process E2E: run minimal/r10b-daemon-soak.sh or build release binary and run with --ignored"]
    fn r10b_detached_daemon_key_lifecycle_process_e2e() {
        let _r10b_serial = r10b_serial_guard();
        use std::os::unix::fs::PermissionsExt as _;

        let binary = r10b_binary();
        let dir = TestDir::new();
        let data_dir = dir.path.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let key_path = data_dir.join("gateway-handoff.json");
        let peers_dir = data_dir.join("wireguard");
        fs::create_dir_all(&peers_dir).unwrap();
        let peers_path = peers_dir.join("peers.json");
        let server_config = WireGuardServerConfig {
            listen_port: r10b_free_udp_port(),
            ..WireGuardServerConfig::default()
        };
        let mut manager = WireGuardPeerManager::open_or_init(&peers_path, server_config).unwrap();
        let delivery = manager.add_peer("r10b-peer", Some("127.0.0.1")).unwrap();
        let peer_id = delivery.peer().id.clone();
        let peer_public_key = delivery.peer().public_key.clone().unwrap();
        let tunnel_ip = delivery.peer().tunnel_ip;
        let (upstream_addr, upstream_stop, upstream_thread) = r10b_start_http_upstream();

        let proxy_port = r10b_free_tcp_port();
        let transparent_port = r10b_free_tcp_port();
        let web_port = r10b_free_tcp_port();
        let ca_port = r10b_free_tcp_port();
        let proxy_log_path = dir.path.join("proxy.log");
        let proxy_log = std::fs::File::create(&proxy_log_path).unwrap();
        let proxy_log_err = proxy_log.try_clone().unwrap();
        let proxy = std::process::Command::new(&binary)
            .args(["start", "--data-dir"])
            .arg(&data_dir)
            .args([
                "--proxy-port",
                &proxy_port.to_string(),
                "--transparent-port",
                &transparent_port.to_string(),
                "--web-port",
                &web_port.to_string(),
                "--ca-port",
                &ca_port.to_string(),
                "--lan-ip",
                "127.0.0.1",
                "--no-open",
            ])
            .env("PROXYBOT_DATA_DIR", &data_dir)
            .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(proxy_log))
            .stderr(std::process::Stdio::from(proxy_log_err))
            .spawn()
            .unwrap();
        let mut cleanup = R10bCleanup {
            binary: binary.clone(),
            data_dir: data_dir.clone(),
            key_path: key_path.clone(),
            proxy: Some(proxy),
            daemon_pid: None,
        };

        let wait_deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if r10b_http_ready(web_port, "/api/setup")
                && TcpStream::connect_timeout(
                    &SocketAddr::from(([127, 0, 0, 1], transparent_port)),
                    Duration::from_millis(100),
                )
                .is_ok()
            {
                break;
            }
            if Instant::now() >= wait_deadline {
                let log = fs::read_to_string(&proxy_log_path).unwrap_or_default();
                panic!("proxy process did not become ready:\n{log}");
            }
            if let Ok(Some(status)) = cleanup.proxy.as_mut().unwrap().try_wait() {
                let log = fs::read_to_string(&proxy_log_path).unwrap_or_default();
                panic!("proxy exited before ready ({status}):\n{log}");
            }
            thread::sleep(Duration::from_millis(50));
        }

        let start_daemon = |expected_new: bool| -> (u32, String, SocketAddr, String) {
            let output = std::process::Command::new(&binary)
                .args([
                    "gateway",
                    "start",
                    "--transport",
                    "wireguard",
                    "--wg-state",
                    &peers_path.display().to_string(),
                    "--wg-handoff",
                    &format!("127.0.0.1:{transparent_port}"),
                    "--wg-bind",
                    "127.0.0.1",
                    "--wg-dns-upstream",
                    "127.0.0.1:9",
                ])
                .env("PROXYBOT_DATA_DIR", &data_dir)
                .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "gateway start failed (new={expected_new}): stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let state_path = data_dir.join("wireguard-daemon").join("state.json");
            let state_text = fs::read_to_string(&state_path).unwrap();
            let state: serde_json::Value = serde_json::from_str(&state_text).unwrap();
            let pid = state["pid"].as_u64().unwrap() as u32;
            let instance = state["instance_id"].as_str().unwrap().to_string();
            let addr: SocketAddr = state["listen_addr"].as_str().unwrap().parse().unwrap();
            (pid, instance, addr, state_text)
        };

        // ---- first daemon instance: 0600/0700 permissions + capture ----
        let (pid1, instance1, udp1, state_text1) = start_daemon(true);
        let cleanup_state_path = data_dir.join("wireguard-daemon").join("state.json");
        cleanup.daemon_pid = Some(pid1);
        assert!(r10b_pid_alive(pid1));
        let state1: serde_json::Value = serde_json::from_str(&state_text1).unwrap();
        assert_eq!(state1["health"], "running");
        assert!(state1["peers"].as_array().unwrap().iter().any(|peer| {
            peer["transport_peer_id"].as_str() == Some(peer_public_key.as_str())
                && peer["identity"] == "transport_confirmed"
        }));
        assert_eq!(
            fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
            0o600,
            "handoff key file must be 0600"
        );
        assert_eq!(
            fs::metadata(&data_dir).unwrap().permissions().mode() & 0o777,
            0o700,
            "handoff key parent directory must be 0700"
        );
        let daemon_dir = data_dir.join("wireguard-daemon");
        assert_eq!(
            fs::metadata(&daemon_dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(&cleanup_state_path)
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        let old_key_bytes = fs::read(&key_path).unwrap();
        let old_key_text = String::from_utf8(old_key_bytes.clone()).unwrap();
        let old_key_json: serde_json::Value = serde_json::from_str(&old_key_text).unwrap();
        let old_instance = old_key_json["instance_id"].as_str().unwrap().to_string();
        let old_secret = old_key_json["key"].as_str().unwrap().to_string();
        assert!(!old_secret.is_empty());
        let daemon_log_path = daemon_dir.join("daemon.log");
        let daemon_log_text = fs::read_to_string(&daemon_log_path).unwrap_or_default();
        assert!(
            !state_text1.contains(&old_secret),
            "state must not leak handoff key"
        );
        assert!(
            !daemon_log_text.contains(&old_secret),
            "log must not leak handoff key"
        );
        assert!(
            !state_text1.contains("PBWG1"),
            "state must not contain handoff token"
        );
        assert!(
            !daemon_log_text.contains("PBWG1"),
            "log must not contain handoff token"
        );
        let old_signer = crate::gateway::handoff::HandoffSigner::from_file(&key_path).unwrap();
        let old_token = old_signer
            .sign(crate::gateway::handoff::HandoffPeer::wireguard_peer(
                peer_public_key.clone(),
                IpAddr::V4(tunnel_ip),
                Some("r10b-peer".into()),
            ))
            .unwrap();
        let old_verifier = crate::gateway::handoff::HandoffRuntime::with_key_file(&key_path);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert!(old_verifier.verify_token(&old_token, now).is_ok());

        r10b_http_through_daemon(
            &delivery,
            udp1,
            upstream_addr,
            "/r10b-process-first",
            43_001,
            81,
        );
        let history_path = data_dir.join("history.sqlite");
        let wait_deadline = Instant::now() + Duration::from_secs(10);
        let (store1, first_row) = loop {
            if let Ok(store) = crate::store::Store::open(&history_path) {
                if let Ok(rows) = store.list(&proxybot_core::ListFilter::default()) {
                    if let Some(row) = rows
                        .iter()
                        .find(|row| row.path == "/r10b-process-first")
                        .cloned()
                    {
                        break (store, row);
                    }
                }
            }
            assert!(Instant::now() < wait_deadline, "first capture row missing");
            thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(first_row.source_type, "gateway");
        assert_eq!(first_row.identity_source, "wireguard_peer");
        assert_eq!(first_row.confidence, "confirmed");
        let first_device_id = first_row.device_id.clone().expect("confirmed device id");
        let first_device = store1
            .device_registry()
            .get_device(&first_device_id)
            .unwrap()
            .expect("confirmed device row");
        assert_eq!(first_device.confidence, "confirmed");
        assert_eq!(first_device.identity_source, "wireguard_peer");
        assert_eq!(
            first_device.public_key.as_deref(),
            Some(peer_public_key.as_str())
        );
        assert_eq!(first_device.tunnel_addr, Some(IpAddr::V4(tunnel_ip)));
        let first_session_count = first_device.session_count;

        // ---- stop: key removed, pid gone, state gone, UDP port released ----
        let stop_output = std::process::Command::new(&binary)
            .args(["gateway", "stop"])
            .env("PROXYBOT_DATA_DIR", &data_dir)
            .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
            .output()
            .unwrap();
        assert!(
            stop_output.status.success(),
            "gateway stop failed: {}",
            String::from_utf8_lossy(&stop_output.stderr)
        );
        let stop_deadline = Instant::now() + Duration::from_secs(10);
        while r10b_pid_alive(pid1) && Instant::now() < stop_deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !r10b_pid_alive(pid1),
            "daemon pid {pid1} still alive/orphaned"
        );
        cleanup.daemon_pid = None;
        assert!(
            !key_path.exists(),
            "handoff key file must be removed on stop"
        );
        assert!(!cleanup_state_path.exists(), "daemon state must be removed");
        let udp_probe = std::net::UdpSocket::bind(udp1);
        assert!(
            udp_probe.is_ok(),
            "UDP port {udp1} not released: {udp_probe:?}"
        );
        drop(udp_probe);
        let after_stop_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert!(
            crate::gateway::handoff::HandoffRuntime::with_key_file(&key_path)
                .verify_token(&old_token, after_stop_now)
                .is_err()
        );
        let _ = fs::remove_file(&key_path); // already gone; defensive

        // ---- restart: new key/instance, old token rejected, same confirmed device ----
        let (pid2, instance2, udp2, state_text2) = start_daemon(false);
        cleanup.daemon_pid = Some(pid2);
        assert_ne!(pid2, pid1);
        assert_ne!(instance2, instance1);
        assert_ne!(instance2, old_instance);
        assert!(key_path.exists());
        assert_eq!(
            fs::metadata(&key_path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let new_key_bytes = fs::read(&key_path).unwrap();
        assert_ne!(new_key_bytes, old_key_bytes);
        let new_verifier = crate::gateway::handoff::HandoffRuntime::with_key_file(&key_path);
        let restart_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        assert!(
            new_verifier.verify_token(&old_token, restart_now).is_err(),
            "old handoff token must be rejected after daemon restart/key rotation"
        );
        assert!(!state_text2.contains(&old_secret));

        r10b_http_through_daemon(
            &delivery,
            udp2,
            upstream_addr,
            "/r10b-process-second",
            43_002,
            82,
        );
        let wait_deadline = Instant::now() + Duration::from_secs(10);
        let second_row = loop {
            if let Ok(store) = crate::store::Store::open(&history_path) {
                if let Ok(rows) = store.list(&proxybot_core::ListFilter::default()) {
                    if let Some(row) = rows
                        .iter()
                        .find(|row| row.path == "/r10b-process-second")
                        .cloned()
                    {
                        break (store, row);
                    }
                }
            }
            assert!(
                Instant::now() < wait_deadline,
                "restart capture row missing"
            );
            thread::sleep(Duration::from_millis(50));
        };
        let (store2, second_row) = second_row;
        assert_eq!(second_row.identity_source, "wireguard_peer");
        assert_eq!(second_row.confidence, "confirmed");
        assert_eq!(
            second_row.device_id.as_deref(),
            Some(first_device_id.as_str()),
            "WireGuard public key identity must be stable across daemon restart"
        );
        let second_device = store2
            .device_registry()
            .get_device(&first_device_id)
            .unwrap()
            .unwrap();
        assert!(
            second_device.session_count > first_session_count,
            "restart observation must update the same registry device session count"
        );

        // ---- live peer key rotation: old peer key rejected, new delivery captures ----
        let rotated = manager
            .rotate_peer_key(&peer_id, Some("127.0.0.1"))
            .unwrap();
        let rotated_public = rotated.peer().public_key.clone().unwrap();
        assert_ne!(rotated_public, peer_public_key);
        thread::sleep(Duration::from_millis(700));
        let state2_text = fs::read_to_string(&cleanup_state_path).unwrap();
        let state2: serde_json::Value = serde_json::from_str(&state2_text).unwrap();
        let server_public = state2["server_public_key"].as_str().unwrap().to_string();
        let old_private = decode_key_base64(delivery.device_private_key_base64()).unwrap();
        send_handshake_init_expect_no_reply(old_private, &server_public, udp2);
        thread::sleep(Duration::from_millis(80));
        r10b_http_through_daemon(
            &rotated,
            udp2,
            upstream_addr,
            "/r10b-process-rotated",
            43_003,
            83,
        );
        let wait_deadline = Instant::now() + Duration::from_secs(10);
        let rotated_row = loop {
            if let Ok(store) = crate::store::Store::open(&history_path) {
                if let Ok(rows) = store.list(&proxybot_core::ListFilter::default()) {
                    if let Some(row) = rows
                        .iter()
                        .find(|row| row.path == "/r10b-process-rotated")
                        .cloned()
                    {
                        break row;
                    }
                }
            }
            assert!(
                Instant::now() < wait_deadline,
                "rotated peer capture missing"
            );
            thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(rotated_row.confidence, "confirmed");
        assert_ne!(
            rotated_row.device_id.as_deref(),
            Some(first_device_id.as_str()),
            "rotated peer public key must be a new confirmed device, even if tunnel IP is reused"
        );

        // ---- server key rotation requires restart; old device config rejected ----
        let rotation = manager.rotate_server_key().unwrap();
        thread::sleep(Duration::from_millis(700));
        let state3_text = fs::read_to_string(&cleanup_state_path).unwrap();
        let state3: serde_json::Value = serde_json::from_str(&state3_text).unwrap();
        assert!(
            state3["last_error"]
                .as_str()
                .unwrap_or("")
                .contains("server key rotated"),
            "running daemon must report server key rotation until restart: {state3_text}"
        );
        let stop_output = std::process::Command::new(&binary)
            .args(["gateway", "stop"])
            .env("PROXYBOT_DATA_DIR", &data_dir)
            .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
            .output()
            .unwrap();
        assert!(stop_output.status.success());
        let stop_deadline = Instant::now() + Duration::from_secs(10);
        while r10b_pid_alive(pid2) && Instant::now() < stop_deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !r10b_pid_alive(pid2),
            "daemon pid {pid2} still alive/orphaned"
        );
        cleanup.daemon_pid = None;
        assert!(!key_path.exists());
        assert!(!cleanup_state_path.exists());
        let udp_probe = std::net::UdpSocket::bind(udp2);
        assert!(
            udp_probe.is_ok(),
            "UDP port {udp2} not released after second stop"
        );
        drop(udp_probe);

        let (pid3, instance3, udp3, state_text3) = start_daemon(false);
        cleanup.daemon_pid = Some(pid3);
        assert_ne!(pid3, pid2);
        assert_ne!(instance3, instance2);
        let state4: serde_json::Value = serde_json::from_str(&state_text3).unwrap();
        assert_eq!(
            state4["server_public_key"].as_str(),
            Some(rotation.server_public_key.as_str())
        );
        let rotated_private = decode_key_base64(rotated.device_private_key_base64()).unwrap();
        // The old device config embeds the previous server public key; the
        // restarted daemon with its rotated server key cannot decrypt or answer.
        send_handshake_init_expect_no_reply(rotated_private, &server_public, udp3);
        thread::sleep(Duration::from_millis(80));
        let reissued = manager.reissue_peer(&peer_id, Some("127.0.0.1")).unwrap();
        thread::sleep(Duration::from_millis(700));
        r10b_http_through_daemon(
            &reissued,
            udp3,
            upstream_addr,
            "/r10b-process-server-rotated",
            43_004,
            84,
        );
        let wait_deadline = Instant::now() + Duration::from_secs(10);
        let final_row = loop {
            if let Ok(store) = crate::store::Store::open(&history_path) {
                if let Ok(rows) = store.list(&proxybot_core::ListFilter::default()) {
                    if let Some(row) = rows
                        .iter()
                        .find(|row| row.path == "/r10b-process-server-rotated")
                        .cloned()
                    {
                        break row;
                    }
                }
            }
            assert!(
                Instant::now() < wait_deadline,
                "reissued peer capture missing"
            );
            thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(final_row.identity_source, "wireguard_peer");
        assert_eq!(final_row.confidence, "confirmed");
        assert!(final_row.device_id.is_some());

        // ---- final stop cleanup ----
        let stop_output = std::process::Command::new(&binary)
            .args(["gateway", "stop"])
            .env("PROXYBOT_DATA_DIR", &data_dir)
            .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
            .output()
            .unwrap();
        assert!(stop_output.status.success());
        let stop_deadline = Instant::now() + Duration::from_secs(10);
        while r10b_pid_alive(pid3) && Instant::now() < stop_deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(
            !r10b_pid_alive(pid3),
            "daemon pid {pid3} still alive/orphaned"
        );
        cleanup.daemon_pid = None;
        assert!(!key_path.exists());
        assert!(!cleanup_state_path.exists());
        let udp_probe = std::net::UdpSocket::bind(udp3);
        assert!(
            udp_probe.is_ok(),
            "UDP port {udp3} not released after final stop"
        );
        drop(udp_probe);

        if let Some(mut proxy) = cleanup.proxy.take() {
            let _ = proxy.kill();
            let _ = proxy.wait();
        }
        upstream_stop.store(true, Ordering::Relaxed);
        let _ = upstream_thread.join();
        drop(dir);
    }

    #[test]
    #[ignore = "R10b moderate soak with live detached daemon: run minimal/r10b-daemon-soak.sh or --ignored r10b_"]
    fn r10b_detached_daemon_soak_with_resource_sampling() {
        let _r10b_serial = r10b_serial_guard();
        let rounds: usize = std::env::var("R10B_SOAK_ROUNDS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(16)
            .max(2);
        let pause_ms: u64 = std::env::var("R10B_SOAK_SLEEP_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(60);
        let min_wall_ms: u64 = std::env::var("R10B_SOAK_DURATION_MS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let min_wall = Duration::from_millis(min_wall_ms);
        let binary = r10b_binary();
        let binary_source = if std::env::var_os("PROXYBOT_BIN").is_some() {
            "PROXYBOT_BIN"
        } else {
            "repo-fallback"
        };
        eprintln!(
            "R10B-SOAK binary={} source={binary_source} min_rounds={rounds} min_wall_ms={min_wall_ms}",
            binary.display()
        );
        let dir = TestDir::new();
        let data_dir = dir.path.join("data");
        fs::create_dir_all(&data_dir).unwrap();
        let key_path = data_dir.join("gateway-handoff.json");
        let peers_dir = data_dir.join("wireguard");
        fs::create_dir_all(&peers_dir).unwrap();
        let peers_path = peers_dir.join("peers.json");
        let server_config = WireGuardServerConfig {
            listen_port: r10b_free_udp_port(),
            ..WireGuardServerConfig::default()
        };
        let mut manager = WireGuardPeerManager::open_or_init(&peers_path, server_config).unwrap();
        let delivery = manager
            .add_peer("r10b-soak-peer", Some("127.0.0.1"))
            .unwrap();
        let peer_id = delivery.peer().id.clone();
        let (upstream_addr, upstream_stop, upstream_thread) = r10b_start_http_upstream();
        let (dns_addr, dns_stop, dns_thread) = r10b_dns_upstream();
        let proxy_port = r10b_free_tcp_port();
        let transparent_port = r10b_free_tcp_port();
        let web_port = r10b_free_tcp_port();
        let ca_port = r10b_free_tcp_port();
        let proxy_log_path = dir.path.join("proxy.log");
        let proxy_log = std::fs::File::create(&proxy_log_path).unwrap();
        let proxy_log_err = proxy_log.try_clone().unwrap();
        let proxy = std::process::Command::new(&binary)
            .args(["start", "--data-dir"])
            .arg(&data_dir)
            .args([
                "--proxy-port",
                &proxy_port.to_string(),
                "--transparent-port",
                &transparent_port.to_string(),
                "--web-port",
                &web_port.to_string(),
                "--ca-port",
                &ca_port.to_string(),
                "--lan-ip",
                "127.0.0.1",
                "--no-open",
            ])
            .env("PROXYBOT_DATA_DIR", &data_dir)
            .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::from(proxy_log))
            .stderr(std::process::Stdio::from(proxy_log_err))
            .spawn()
            .unwrap();
        let mut cleanup = R10bCleanup {
            binary: binary.clone(),
            data_dir: data_dir.clone(),
            key_path: key_path.clone(),
            proxy: Some(proxy),
            daemon_pid: None,
        };
        let wait_deadline = Instant::now() + Duration::from_secs(20);
        while !(r10b_http_ready(web_port, "/api/setup")
            && TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], transparent_port)),
                Duration::from_millis(100),
            )
            .is_ok())
        {
            if Instant::now() >= wait_deadline {
                let log = fs::read_to_string(&proxy_log_path).unwrap_or_default();
                panic!("soak proxy did not become ready:\n{log}");
            }
            thread::sleep(Duration::from_millis(50));
        }
        let start = std::process::Command::new(&binary)
            .args([
                "gateway",
                "start",
                "--transport",
                "wireguard",
                "--wg-state",
                &peers_path.display().to_string(),
                "--wg-handoff",
                &format!("127.0.0.1:{transparent_port}"),
                "--wg-bind",
                "127.0.0.1",
                "--wg-dns-upstream",
                &dns_addr.to_string(),
            ])
            .env("PROXYBOT_DATA_DIR", &data_dir)
            .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
            .output()
            .unwrap();
        assert!(
            start.status.success(),
            "soak daemon start failed: {}",
            String::from_utf8_lossy(&start.stderr)
        );
        let state_path = data_dir.join("wireguard-daemon").join("state.json");
        let initial_state: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        let daemon_pid = initial_state["pid"].as_u64().unwrap() as u32;
        cleanup.daemon_pid = Some(daemon_pid);
        let udp_addr: SocketAddr = initial_state["listen_addr"]
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        let server_public = initial_state["server_public_key"]
            .as_str()
            .unwrap()
            .to_string();
        let proxy_pid = cleanup.proxy.as_ref().unwrap().id();
        let baseline_daemon = r10b_sample_process(daemon_pid);
        let baseline_proxy = r10b_sample_process(proxy_pid);
        eprintln!("R10B-SOAK baseline daemon={baseline_daemon:?} proxy={baseline_proxy:?}");

        let history_path = data_dir.join("history.sqlite");
        let soak_started = Instant::now();
        let mut completed_rounds = 0usize;
        while completed_rounds < rounds || (min_wall_ms > 0 && soak_started.elapsed() < min_wall) {
            let round = completed_rounds;
            let mut client = TestClient::new(&delivery, udp_addr, 200 + round as u32);
            // Reuse the dedicated diagnostic range after 20k completed rounds
            // so wall-clock runs longer than a u16 round index cannot wrap an
            // arithmetic addition or collide with an active client (one client
            // exists at a time).
            let tcp_handle = client.tcp_connect(
                Ipv4Addr::new(93, 184, 216, 34),
                80,
                44_000 + (round % 20_000) as u16,
            );
            let establish_deadline = Instant::now() + Duration::from_secs(6);
            loop {
                client.pump();
                let state = client.sockets.get_mut::<tcp::Socket>(tcp_handle).state();
                if state == tcp::State::Established {
                    break;
                }
                if Instant::now() >= establish_deadline {
                    let daemon_state = fs::read_to_string(&state_path).unwrap_or_default();
                    panic!(
                        "soak TCP establish timeout round {round} (completed rounds={round}) state={state:?} daemon_state={daemon_state}"
                    );
                }
                thread::sleep(Duration::from_millis(2));
            }
            let path = format!("/r10b-soak-{round}");
            client
                .sockets
                .get_mut::<tcp::Socket>(tcp_handle)
                .send_slice(
                    format!(
                        "GET {path} HTTP/1.1\r\nHost: {upstream_addr}\r\nConnection: close\r\n\r\n"
                    )
                    .as_bytes(),
                )
                .unwrap();
            let mut response = Vec::new();
            let response_deadline = Instant::now() + Duration::from_secs(8);
            loop {
                client.pump();
                let socket = client.sockets.get_mut::<tcp::Socket>(tcp_handle);
                let mut buffer = [0u8; 2048];
                while socket.can_recv() {
                    match socket.recv_slice(&mut buffer) {
                        Ok(length) if length > 0 => response.extend_from_slice(&buffer[..length]),
                        _ => break,
                    }
                }
                if response.windows(7).any(|window| window == b"r10b-ok") {
                    break;
                }
                assert!(
                    Instant::now() < response_deadline,
                    "soak HTTP response timeout round {round}"
                );
                thread::sleep(Duration::from_millis(2));
            }

            let mut dns_socket = udp::Socket::new(
                udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
                udp::PacketBuffer::new(vec![udp::PacketMetadata::EMPTY; 4], vec![0u8; 2048]),
            );
            dns_socket.bind(53_000 + (round % 12_000) as u16).unwrap();
            let dns_handle = client.sockets.add(dns_socket);
            send_client_dns_query(&mut client, dns_handle);
            let mut dns_response = Vec::new();
            let dns_deadline = Instant::now() + Duration::from_secs(4);
            loop {
                client.pump();
                let socket = client.sockets.get_mut::<udp::Socket>(dns_handle);
                if let Ok((data, _)) = socket.recv() {
                    dns_response = data.to_vec();
                }
                if !dns_response.is_empty() {
                    break;
                }
                assert!(
                    Instant::now() < dns_deadline,
                    "soak DNS timeout round {round}"
                );
                thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(&dns_response[..4], &[0x12, 0x34, 0x81, 0x80]);
            client.sockets.get_mut::<tcp::Socket>(tcp_handle).close();
            let close_deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < close_deadline {
                client.pump();
                if matches!(
                    client.sockets.get_mut::<tcp::Socket>(tcp_handle).state(),
                    tcp::State::Closed | tcp::State::TimeWait
                ) {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            drop(client);
            completed_rounds += 1;
            // Space successive rounds without adding an unused delay after the
            // final round (which made large spacing values double the runtime
            // of a two-round diagnostic).
            let more_rounds = completed_rounds < rounds;
            let more_wall_time = min_wall_ms > 0 && soak_started.elapsed() < min_wall;
            if pause_ms > 0 && (more_rounds || more_wall_time) {
                thread::sleep(Duration::from_millis(pause_ms));
            }
            if completed_rounds == 1 || completed_rounds == rounds {
                eprintln!(
                    "R10B-SOAK round={} daemon={:?} proxy={:?}",
                    completed_rounds,
                    r10b_sample_process(daemon_pid),
                    r10b_sample_process(proxy_pid)
                );
            }
            if completed_rounds % 100 == 0 {
                eprintln!(
                    "R10B-SOAK progress round={} daemon={:?} proxy={:?}",
                    completed_rounds,
                    r10b_sample_process(daemon_pid),
                    r10b_sample_process(proxy_pid)
                );
            }
        }
        let elapsed = soak_started.elapsed();
        thread::sleep(Duration::from_millis(400));
        let final_state: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        let final_daemon = r10b_sample_process(daemon_pid);
        let final_proxy = r10b_sample_process(proxy_pid);
        eprintln!(
            "R10B-SOAK final rounds={completed_rounds} elapsed_ms={:.0} daemon={final_daemon:?} proxy={final_proxy:?} daemon_cpu={:.1}% proxy_cpu={:.1}% state_counters=http_captured={} tcp_accepted={} tcp_active={} tcp_dropped={} dns_queries={} dns_relayed={} dns_failures={}",
            elapsed.as_secs_f64() * 1000.0,
            final_daemon.cpu_percent,
            final_proxy.cpu_percent,
            final_state["http_captured"],
            final_state["tcp_accepted"],
            final_state["tcp_active"],
            final_state["tcp_dropped"],
            final_state["dns_queries"],
            final_state["dns_relayed"],
            final_state["dns_failures"]
        );
        assert!(min_wall_ms == 0 || elapsed >= min_wall);
        assert!(completed_rounds >= rounds);
        assert!(final_state["http_captured"].as_u64().unwrap() >= completed_rounds as u64);
        assert!(final_state["tcp_accepted"].as_u64().unwrap() >= completed_rounds as u64);
        assert!(final_state["dns_queries"].as_u64().unwrap() >= completed_rounds as u64);
        assert!(final_state["dns_relayed"].as_u64().unwrap() >= completed_rounds as u64);
        assert_eq!(final_state["dns_failures"].as_u64().unwrap(), 0);
        assert_eq!(final_state["tcp_dropped"].as_u64().unwrap(), 0);
        assert!(final_state["tcp_active"].as_u64().unwrap() <= 64);
        let rss_growth_daemon = final_daemon.rss_kb.saturating_sub(baseline_daemon.rss_kb);
        let rss_growth_proxy = final_proxy.rss_kb.saturating_sub(baseline_proxy.rss_kb);
        assert!(
            rss_growth_daemon < 32 * 1024,
            "daemon RSS grew {rss_growth_daemon} KiB during {completed_rounds} rounds"
        );
        assert!(
            rss_growth_proxy < 64 * 1024,
            "proxy RSS grew {rss_growth_proxy} KiB during {completed_rounds} rounds"
        );
        assert!(
            final_daemon.fds <= baseline_daemon.fds + 16,
            "daemon fd growth: baseline={} final={}",
            baseline_daemon.fds,
            final_daemon.fds
        );
        assert!(
            final_proxy.fds <= baseline_proxy.fds + 32,
            "proxy fd growth: baseline={} final={}",
            baseline_proxy.fds,
            final_proxy.fds
        );
        assert!(
            final_daemon.threads <= baseline_daemon.threads + 8,
            "daemon thread growth: baseline={} final={}",
            baseline_daemon.threads,
            final_daemon.threads
        );
        assert!(
            final_proxy.threads <= baseline_proxy.threads + 16,
            "proxy thread growth: baseline={} final={}",
            baseline_proxy.threads,
            final_proxy.threads
        );

        // The proxy persisted every soak request through the confirmed path.
        let soak_store = crate::store::Store::open(&history_path).unwrap();
        let mut soak_rows = Vec::new();
        let mut cursor = None;
        loop {
            let page = soak_store
                .list_page(&proxybot_core::ListFilter::default(), 1000, cursor)
                .unwrap();
            soak_rows.extend(page.items);
            cursor = page
                .next_cursor
                .as_deref()
                .and_then(proxybot_core::PageCursor::parse);
            if cursor.is_none() {
                break;
            }
        }
        let captured: Vec<_> = soak_rows
            .iter()
            .filter(|row| row.path.starts_with("/r10b-soak-"))
            .collect();
        // SQLite deliberately retains only the newest MAX_ROWS requests. A
        // wall-clock soak can complete far more rounds than that bounded
        // window, so verify the exact retained range instead of requiring the
        // database to grow with wall time.
        let retained = completed_rounds.min(proxybot_core::MAX_ROWS as usize);
        assert_eq!(
            captured.len(),
            retained,
            "retained soak rows: {} expected: {}",
            captured.len(),
            retained
        );
        let first_retained = completed_rounds.saturating_sub(retained);
        let expected_paths = (first_retained..completed_rounds)
            .map(|round| format!("/r10b-soak-{round}"))
            .collect::<std::collections::HashSet<_>>();
        let actual_paths = captured
            .iter()
            .map(|row| row.path.clone())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(
            actual_paths, expected_paths,
            "retained rows must be the newest bounded window"
        );
        assert!(captured.iter().all(|row| {
            row.source_type == "gateway"
                && row.identity_source == "wireguard_peer"
                && row.confidence == "confirmed"
                && row.device_id.is_some()
        }));

        // Peer revoke at the end of the soak: old key must stop working.
        manager.revoke_peer(&peer_id).unwrap();
        let revoke_deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let state: serde_json::Value =
                serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
            if state["peers"]
                .as_array()
                .is_some_and(|peers| peers.is_empty())
            {
                break;
            }
            assert!(
                Instant::now() < revoke_deadline,
                "soak peer revoke not reloaded"
            );
            thread::sleep(Duration::from_millis(50));
        }
        let old_private = decode_key_base64(delivery.device_private_key_base64()).unwrap();
        send_handshake_init_expect_no_reply(old_private, &server_public, udp_addr);
        let stop = std::process::Command::new(&binary)
            .args(["gateway", "stop"])
            .env("PROXYBOT_DATA_DIR", &data_dir)
            .env("PROXYBOT_HANDOFF_KEY_FILE", &key_path)
            .output()
            .unwrap();
        assert!(stop.status.success());
        let stop_deadline = Instant::now() + Duration::from_secs(10);
        while r10b_pid_alive(daemon_pid) && Instant::now() < stop_deadline {
            thread::sleep(Duration::from_millis(50));
        }
        assert!(!r10b_pid_alive(daemon_pid));
        cleanup.daemon_pid = None;
        assert!(!key_path.exists());
        assert!(!state_path.exists());
        let udp_probe = std::net::UdpSocket::bind(udp_addr);
        assert!(udp_probe.is_ok(), "soak UDP port not released");
        drop(udp_probe);
        if let Some(mut proxy) = cleanup.proxy.take() {
            let _ = proxy.kill();
            let _ = proxy.wait();
        }
        upstream_stop.store(true, Ordering::Relaxed);
        let _ = upstream_thread.join();
        dns_stop.store(true, Ordering::Relaxed);
        let _ = dns_thread.join();
        drop(dir);
    }

    #[test]
    fn wireguard_typed_handoff_reaches_real_hudsucker_capture_and_confirmed_registry_device() {
        let (dir, path, mut manager) = peer_state();
        let delivery = manager.add_peer("e2e-wg", Some("127.0.0.1")).unwrap();
        let peer_public_key = delivery.peer().public_key.clone().unwrap();
        let peer_tunnel_ip = delivery.peer().tunnel_ip;

        let handoff_path = dir.path.join("handoff.json");
        let signer = crate::gateway::handoff::HandoffSigner::generate_instance_lifetime(
            "wg-e2e-instance",
            1,
            "wg-e2e-network",
        )
        .unwrap();
        signer.write_key_file(&handoff_path, None).unwrap();
        let verifier = crate::gateway::handoff::HandoffRuntime::with_key_file(&handoff_path);
        let direct_token = signer
            .sign(crate::gateway::handoff::HandoffPeer::wireguard_peer(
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
        let store = Arc::new(crate::Engine::open(&capture_db).unwrap());
        let capture_state = Arc::new(crate::runtime::capture::CaptureState {
            store: store.clone(),
            rules: Arc::new(tokio::sync::RwLock::new(crate::rules::Rules::default())),
            passthrough: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            handoff: verifier.clone(),
        });
        let ca_material = crate::runtime::ca::load_or_create(&dir.path.join("proxy-ca")).unwrap();
        let issuer = crate::runtime::ca::issuer(&ca_material).unwrap();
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
            .with_http_handler(crate::runtime::capture::CaptureHandler::new(
                capture_state.clone(),
            ))
            .with_websocket_handler(crate::runtime::capture::CaptureHandler::new(
                capture_state.clone(),
            ))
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
            let _ = crate::runtime::transparent::serve(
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
            let rows = store.list(&proxybot_core::ListFilter::default()).unwrap();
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
        assert_eq!(device.transport, proxybot_core::DeviceTransport::WireGuard);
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
        let signer = crate::gateway::handoff::HandoffSigner::generate_instance_lifetime(
            "wg-tls-e2e-instance",
            1,
            "wg-tls-e2e-network",
        )
        .unwrap();
        signer.write_key_file(&handoff_path, None).unwrap();
        let verifier = crate::gateway::handoff::HandoffRuntime::with_key_file(&handoff_path);

        let capture_db = dir.path.join("history-tls.sqlite");
        let store = Arc::new(crate::Engine::open(&capture_db).unwrap());
        let capture_state = Arc::new(crate::runtime::capture::CaptureState {
            store: store.clone(),
            rules: Arc::new(tokio::sync::RwLock::new(crate::rules::Rules::default())),
            passthrough: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            handoff: verifier.clone(),
        });

        let ca_material = crate::runtime::ca::load_or_create(&dir.path.join("tls-e2e-ca")).unwrap();
        let ca_key_pem =
            std::fs::read_to_string(dir.path.join("tls-e2e-ca").join("ca.key")).unwrap();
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
        let hudsucker_issuer = crate::runtime::ca::issuer(&ca_material).unwrap();
        let authority = hudsucker::certificate_authority::RcgenAuthority::new(
            hudsucker_issuer,
            24 * 3600,
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        );

        // Local HTTPS upstream, signed by the same test CA used by Hudsucker.
        let upstream_key = hudsucker::rcgen::KeyPair::from_pem(&ca_key_pem).unwrap();
        let upstream_issuer =
            hudsucker::rcgen::Issuer::from_ca_cert_pem(&ca_material.cert_pem, upstream_key)
                .unwrap();
        let server_key = hudsucker::rcgen::KeyPair::generate().unwrap();
        let mut server_params =
            hudsucker::rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        server_params.distinguished_name.push(
            hudsucker::rcgen::DnType::CommonName,
            "ProxyBot R10 TLS upstream",
        );
        server_params
            .extended_key_usages
            .push(hudsucker::rcgen::ExtendedKeyUsagePurpose::ServerAuth);
        let server_cert = server_params
            .signed_by(&server_key, &upstream_issuer)
            .unwrap();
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
        let upstream_tls_config = hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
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
            .with_http_handler(crate::runtime::capture::CaptureHandler::new(
                capture_state.clone(),
            ))
            .with_websocket_handler(crate::runtime::capture::CaptureHandler::new(
                capture_state.clone(),
            ))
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
            let _ = crate::runtime::transparent::serve_with_tls_port(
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
        let client_config = hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(client_roots)
        .with_no_client_auth();
        let server_name = hudsucker::rustls::pki_types::ServerName::try_from("localhost").unwrap();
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
                    if response
                        .windows(16)
                        .any(|window| window == b"tls-wireguard-ok")
                    {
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
        assert!(
            upstream_request.contains("GET /wireguard-tls"),
            "{upstream_request}"
        );
        let wait_deadline = Instant::now() + Duration::from_secs(4);
        let rows = loop {
            let rows = store.list(&proxybot_core::ListFilter::default()).unwrap();
            if rows.iter().any(|row| row.path == "/wireguard-tls")
                || Instant::now() >= wait_deadline
            {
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
        assert_eq!(device.transport, proxybot_core::DeviceTransport::WireGuard);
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
    #[ignore = "R10b TLS MITM soak: run minimal/r10b-daemon-soak.sh or --ignored r10b_"]
    fn r10b_tls_mitm_soak_with_resource_sampling() {
        let _r10b_serial = r10b_serial_guard();
        use std::io::{Read as _, Write as _};

        let rounds: usize = std::env::var("R10B_TLS_SOAK_ROUNDS")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(12)
            .max(2);
        let (dir, path, mut manager) = peer_state();
        let delivery = manager
            .add_peer("r10b-tls-soak-peer", Some("127.0.0.1"))
            .unwrap();
        let handoff_path = dir.path.join("handoff.json");
        let signer = crate::gateway::handoff::HandoffSigner::generate_instance_lifetime(
            "r10b-tls-soak-instance",
            1,
            "r10b-tls-soak-network",
        )
        .unwrap();
        signer.write_key_file(&handoff_path, None).unwrap();
        let verifier = crate::gateway::handoff::HandoffRuntime::with_key_file(&handoff_path);
        let store =
            Arc::new(crate::Engine::open(&dir.path.join("history-tls-soak.sqlite")).unwrap());
        let capture_state = Arc::new(crate::runtime::capture::CaptureState {
            store: store.clone(),
            rules: Arc::new(tokio::sync::RwLock::new(crate::rules::Rules::default())),
            passthrough: Arc::new(tokio::sync::RwLock::new(Vec::new())),
            handoff: verifier.clone(),
        });
        let ca_material =
            crate::runtime::ca::load_or_create(&dir.path.join("tls-soak-ca")).unwrap();
        let ca_key_pem =
            std::fs::read_to_string(dir.path.join("tls-soak-ca").join("ca.key")).unwrap();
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
        let authority = hudsucker::certificate_authority::RcgenAuthority::new(
            crate::runtime::ca::issuer(&ca_material).unwrap(),
            24 * 3600,
            hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
        );
        let upstream_key = hudsucker::rcgen::KeyPair::from_pem(&ca_key_pem).unwrap();
        let upstream_issuer =
            hudsucker::rcgen::Issuer::from_ca_cert_pem(&ca_material.cert_pem, upstream_key)
                .unwrap();
        let server_key = hudsucker::rcgen::KeyPair::generate().unwrap();
        let mut server_params =
            hudsucker::rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        server_params.distinguished_name.push(
            hudsucker::rcgen::DnType::CommonName,
            "ProxyBot R10b TLS soak upstream",
        );
        server_params
            .extended_key_usages
            .push(hudsucker::rcgen::ExtendedKeyUsagePurpose::ServerAuth);
        let server_cert = server_params
            .signed_by(&server_key, &upstream_issuer)
            .unwrap();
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
        upstream_listener.set_nonblocking(true).unwrap();
        let upstream_stop = Arc::new(AtomicBool::new(false));
        let upstream_stop_thread = upstream_stop.clone();
        let upstream_thread = thread::spawn(move || {
            while !upstream_stop_thread.load(Ordering::Relaxed) {
                match upstream_listener.accept() {
                    Ok((stream, _)) => {
                        stream.set_nonblocking(false).unwrap();
                        stream
                            .set_read_timeout(Some(Duration::from_secs(5)))
                            .unwrap();
                        let connection =
                            hudsucker::rustls::ServerConnection::new(server_config.clone())
                                .unwrap();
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
                                Err(_) => break,
                            }
                        }
                        let body = "tls-wireguard-ok";
                        let response = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            body.len(),
                            body
                        );
                        let _ = tls.write_all(response.as_bytes());
                        let _ = tls.flush();
                        tls.conn.send_close_notify();
                        let _ = tls.conn.write_tls(&mut tls.sock);
                        let _ = tls.sock.flush();
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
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
        let upstream_tls_config = hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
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
            .with_http_handler(crate::runtime::capture::CaptureHandler::new(
                capture_state.clone(),
            ))
            .with_websocket_handler(crate::runtime::capture::CaptureHandler::new(
                capture_state.clone(),
            ))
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
            let _ = crate::runtime::transparent::serve_with_tls_port(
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
                Err(error) => panic!("TLS soak adapter did not start: {error}"),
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
        let mut client_roots = hudsucker::rustls::RootCertStore::empty();
        client_roots
            .add(hudsucker::rustls::pki_types::CertificateDer::from(
                ca_der.clone(),
            ))
            .unwrap();
        let client_config = Arc::new(
            hudsucker::rustls::ClientConfig::builder_with_provider(Arc::new(
                hudsucker::rustls::crypto::aws_lc_rs::default_provider(),
            ))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(client_roots)
            .with_no_client_auth(),
        );

        let process_pid = std::process::id();
        let mut baseline = None;
        let soak_started = Instant::now();
        for round in 0..rounds {
            let mut client = TestClient::new(&delivery, server_addr, 300 + round as u32);
            let handle =
                client.tcp_connect(Ipv4Addr::new(93, 184, 216, 34), 443, 45_000 + round as u16);
            client.pump_until(Duration::from_secs(6), |client| {
                client.sockets.get_mut::<tcp::Socket>(handle).state() == tcp::State::Established
            });
            let server_name =
                hudsucker::rustls::pki_types::ServerName::try_from("localhost").unwrap();
            let connection =
                hudsucker::rustls::ClientConnection::new(client_config.clone(), server_name)
                    .unwrap();
            let mut tls = hudsucker::rustls::StreamOwned::new(
                connection,
                TestClientIo {
                    client: &mut client,
                    handle,
                },
            );
            tls.write_all(
                format!(
                    "GET /r10b-tls-soak-{round} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
            tls.flush().unwrap();
            let mut response = Vec::new();
            let mut buffer = [0u8; 2048];
            let read_deadline = Instant::now() + Duration::from_secs(8);
            loop {
                match tls.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(length) => {
                        response.extend_from_slice(&buffer[..length]);
                        if response
                            .windows(16)
                            .any(|window| window == b"tls-wireguard-ok")
                        {
                            break;
                        }
                    }
                    Err(error) => {
                        assert!(
                            !response.is_empty()
                                || error.kind() == std::io::ErrorKind::UnexpectedEof,
                            "TLS soak read failed round {round}: {error}"
                        );
                        break;
                    }
                }
                assert!(
                    Instant::now() < read_deadline,
                    "TLS soak response timeout round {round}"
                );
            }
            assert!(
                String::from_utf8_lossy(&response).contains("tls-wireguard-ok"),
                "TLS soak response missing round {round}"
            );
            drop(tls);
            client.sockets.get_mut::<tcp::Socket>(handle).close();
            let close_deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < close_deadline {
                client.pump();
                if matches!(
                    client.sockets.get_mut::<tcp::Socket>(handle).state(),
                    tcp::State::Closed | tcp::State::TimeWait
                ) {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            if round == 0 {
                baseline = Some(r10b_sample_process(process_pid));
            }
        }
        let elapsed = soak_started.elapsed();
        let active_deadline = Instant::now() + Duration::from_secs(3);
        while runtime.status().tcp_active != 0 && Instant::now() < active_deadline {
            thread::sleep(Duration::from_millis(20));
        }
        thread::sleep(Duration::from_millis(300));
        let final_sample = r10b_sample_process(process_pid);
        let baseline = baseline.unwrap();
        let rows = store.list(&proxybot_core::ListFilter::default()).unwrap();
        let tls_rows: Vec<_> = rows
            .iter()
            .filter(|row| row.path.starts_with("/r10b-tls-soak-"))
            .collect();
        assert_eq!(tls_rows.len(), rounds);
        assert!(tls_rows.iter().all(|row| {
            row.source_type == "gateway"
                && row.identity_source == "wireguard_peer"
                && row.confidence == "confirmed"
                && row.device_id.is_some()
        }));
        let device_id = tls_rows[0].device_id.clone().unwrap();
        let device = store
            .device_registry()
            .get_device(&device_id)
            .unwrap()
            .unwrap();
        assert_eq!(device.confidence, "confirmed");
        assert!(device.session_count >= rounds as u64);
        let status = runtime.status();
        assert!(status.https_captured >= rounds as u64);
        assert_eq!(
            status.tcp_active, 0,
            "TLS soak left active WireGuard tunnels after graceful close"
        );
        assert_eq!(status.tcp_dropped, 0);
        eprintln!(
            "R10B-TLS-SOAK rounds={rounds} elapsed_ms={:.0} baseline={baseline:?} final={final_sample:?} captured_rows={} session_count={} https_captured={} tcp_active={} tcp_dropped={}",
            elapsed.as_secs_f64() * 1000.0,
            tls_rows.len(),
            device.session_count,
            status.https_captured,
            status.tcp_active,
            status.tcp_dropped
        );
        assert!(
            final_sample.rss_kb <= baseline.rss_kb + 64 * 1024,
            "TLS soak process RSS growth: baseline={} final={}",
            baseline.rss_kb,
            final_sample.rss_kb
        );
        assert!(
            final_sample.fds <= baseline.fds + 24,
            "TLS soak process fd growth: baseline={} final={}",
            baseline.fds,
            final_sample.fds
        );
        assert!(
            final_sample.threads <= baseline.threads + 16,
            "TLS soak process thread growth: baseline={} final={}",
            baseline.threads,
            final_sample.threads
        );
        drop(runtime);
        transparent_task.abort();
        proxy_task.abort();
        tokio_runtime.shutdown_background();
        upstream_stop.store(true, Ordering::Relaxed);
        let _ = upstream_thread.join();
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
            assert_eq!(
                classify_ipv4_packet(&zeros, server_ip),
                Ipv4PolicyClass::BlockedOther
            );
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
            let _ = crate::runtime::transparent::parse_sni(&record);
        }
    }

    #[test]
    fn wireguard_flow_tuple_parser_handles_ipv4_ipv6_and_fragments() {
        let mut ipv4 = vec![0u8; 40];
        ipv4[0] = 0x45;
        ipv4[2..4].copy_from_slice(&40u16.to_be_bytes());
        ipv4[9] = 6;
        ipv4[12..16].copy_from_slice(&[10, 7, 0, 2]);
        ipv4[16..20].copy_from_slice(&[93, 184, 216, 34]);
        ipv4[20..22].copy_from_slice(&50_000u16.to_be_bytes());
        ipv4[22..24].copy_from_slice(&443u16.to_be_bytes());
        ipv4[32] = 0x50; // TCP data offset: five 32-bit words / 20 bytes
        let tuple = parse_flow_tuple(&ipv4).unwrap();
        assert_eq!(tuple.ip_version, IpVersion::Ipv4);
        assert_eq!(tuple.protocol, IpProtocol::Tcp);
        assert_eq!(tuple.source_port, Some(50_000));
        assert_eq!(tuple.destination_port, Some(443));
        assert_eq!(tuple.kind(), proxybot_core::TupleKind::FiveTuple);

        // A non-initial IPv4 fragment cannot claim transport ports.
        ipv4[6] = 0;
        ipv4[7] = 1;
        let fragment = parse_flow_tuple(&ipv4).unwrap();
        assert_eq!(fragment.protocol, IpProtocol::Tcp);
        assert_eq!(fragment.source_port, None);
        assert_eq!(fragment.destination_port, None);
        assert_eq!(fragment.kind(), proxybot_core::TupleKind::Unknown);

        // A port prefix or a declared length that does not contain a complete
        // TCP header must not become an L4 five-tuple.
        let mut short_tcp = ipv4.clone();
        short_tcp[6] = 0;
        short_tcp[7] = 0;
        short_tcp[2..4].copy_from_slice(&24u16.to_be_bytes());
        let short_tcp = parse_flow_tuple(&short_tcp[..24]).unwrap();
        assert_eq!(short_tcp.protocol, IpProtocol::Tcp);
        assert_eq!(short_tcp.source_port, None);
        assert_eq!(short_tcp.destination_port, None);
        assert!(parse_flow_tuple(&ipv4[..24]).is_none());

        // IPv6 Hop-by-Hop followed by UDP still exposes a real five-tuple.
        let mut ipv6 = vec![0u8; 56];
        ipv6[0] = 0x60;
        ipv6[4..6].copy_from_slice(&16u16.to_be_bytes());
        ipv6[6] = 0; // Hop-by-Hop extension
        ipv6[7] = 64;
        ipv6[8..24].copy_from_slice(&[0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2]);
        ipv6[24..40].copy_from_slice(&[0x20, 0x01, 0x0d, 0xb8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        ipv6[40] = 17;
        ipv6[41] = 0;
        ipv6[48..50].copy_from_slice(&53_000u16.to_be_bytes());
        ipv6[50..52].copy_from_slice(&53u16.to_be_bytes());
        ipv6[52..54].copy_from_slice(&8u16.to_be_bytes());
        let tuple = parse_flow_tuple(&ipv6).unwrap();
        assert_eq!(tuple.ip_version, IpVersion::Ipv6);
        assert_eq!(tuple.protocol, IpProtocol::Udp);
        assert_eq!(tuple.source_port, Some(53_000));
        assert_eq!(tuple.destination_port, Some(53));
        assert_eq!(tuple.kind(), proxybot_core::TupleKind::FiveTuple);

        let mut short_udp = ipv6.clone();
        short_udp.truncate(52);
        short_udp[4..6].copy_from_slice(&12u16.to_be_bytes());
        let short_udp = parse_flow_tuple(&short_udp).unwrap();
        assert_eq!(short_udp.protocol, IpProtocol::Udp);
        assert_eq!(short_udp.source_port, None);
        assert_eq!(short_udp.destination_port, None);
        let mut wrong_payload_length = ipv6.clone();
        wrong_payload_length[4..6].copy_from_slice(&17u16.to_be_bytes());
        assert!(parse_flow_tuple(&wrong_payload_length).is_none());

        // RFC 4302 AH must be at least 12 bytes. An illegal len=0 header
        // followed by a plausible TCP header cannot promote the packet to L4.
        let mut illegal_ah = vec![0u8; 88];
        illegal_ah[0] = 0x60;
        illegal_ah[4..6].copy_from_slice(&48u16.to_be_bytes());
        illegal_ah[6] = 51;
        illegal_ah[7] = 64;
        illegal_ah[8..24].copy_from_slice(&[0xfd; 16]);
        illegal_ah[24..40].copy_from_slice(&[0xfd; 16]);
        illegal_ah[40] = 6;
        illegal_ah[41] = 0;
        illegal_ah[48..50].copy_from_slice(&50_000u16.to_be_bytes());
        illegal_ah[50..52].copy_from_slice(&443u16.to_be_bytes());
        illegal_ah[60] = 0x50;
        assert!(parse_flow_tuple(&illegal_ah).is_none());

        assert!(parse_flow_tuple(&[]).is_none());
        assert!(parse_flow_tuple(&[0u8; 40]).is_none());
    }

    #[test]
    fn wireguard_flow_collector_aggregates_and_bounds_without_payload() {
        let mut first = vec![0u8; 30];
        first[0] = 0x45;
        first[2..4].copy_from_slice(&30u16.to_be_bytes());
        first[9] = 17;
        first[12..16].copy_from_slice(&[10, 7, 0, 2]);
        first[16..20].copy_from_slice(&[198, 51, 100, 10]);
        first[20..22].copy_from_slice(&40_000u16.to_be_bytes());
        first[22..24].copy_from_slice(&443u16.to_be_bytes());
        first[24..26].copy_from_slice(&10u16.to_be_bytes());
        let mut second = first.clone();
        second[22..24].copy_from_slice(&8443u16.to_be_bytes());
        let mut collector = WireGuardFlowCollector::new(1, 1_000);

        collector.observe(
            None,
            &first,
            FlowDirection::DeviceToRemote,
            FlowOutcome::Dropped,
            1_001,
        );
        collector.observe(
            None,
            &first,
            FlowDirection::DeviceToRemote,
            FlowOutcome::Dropped,
            1_002,
        );
        let snapshot = collector.snapshot(EvidenceFreshness::Live);
        assert_eq!(snapshot.records.len(), 1);
        assert_eq!(snapshot.records[0].layer, EvidenceLayer::L4Flow);
        assert_eq!(snapshot.records[0].packets, Some(2));
        assert_eq!(snapshot.records[0].bytes, Some(60));
        assert_eq!(snapshot.records[0].started_at_ms, Some(1_001));
        assert_eq!(snapshot.records[0].last_seen_at_ms, Some(1_002));
        assert_eq!(snapshot.counters.l3_packets, Some(2));
        assert_eq!(snapshot.counters.l3_bytes, Some(60));
        assert_eq!(snapshot.counters.l4_flows, Some(1));
        assert_eq!(snapshot.counters.l4_packets, Some(2));
        assert_eq!(snapshot.counters.l4_bytes, Some(60));
        assert_eq!(snapshot.records[0].device_id, None);
        assert_eq!(snapshot.records[0].identity_source, None);

        // Capacity one evicts the old flow, while cumulative counters retain
        // what the collector really observed since start.
        collector.observe(
            None,
            &second,
            FlowDirection::DeviceToRemote,
            FlowOutcome::Dropped,
            1_003,
        );
        let snapshot = collector.snapshot(EvidenceFreshness::Stale);
        assert_eq!(snapshot.freshness, EvidenceFreshness::Stale);
        assert_eq!(snapshot.records.len(), 1);
        assert_eq!(snapshot.records[0].tuple.destination_port, Some(8443));
        assert_eq!(snapshot.records[0].packets, Some(1));
        assert_eq!(snapshot.counters.l3_packets, Some(3));
        assert_eq!(snapshot.counters.l3_bytes, Some(90));
        assert_eq!(snapshot.counters.l4_flows, Some(1));
        assert_eq!(snapshot.counters.l4_packets, Some(3));
        assert_eq!(snapshot.updated_at_ms, Some(1_003));
        assert_eq!(collector.revision(), 3);

        let serialized = serde_json::to_string(&snapshot).unwrap();
        assert!(!serialized.contains("payload"));
        assert!(!serialized.contains("captured"));
        assert!(!serialized.contains("decrypted"));

        // Malformed bytes are still honest L3 observations: tuple stays unknown
        // and never gets counted as a fabricated L4 flow.
        collector.observe(
            None,
            &[0xff, 0x00],
            FlowDirection::DeviceToRemote,
            FlowOutcome::Dropped,
            1_004,
        );
        let snapshot = collector.snapshot(EvidenceFreshness::Live);
        assert_eq!(snapshot.counters.l3_packets, Some(4));
        assert_eq!(snapshot.counters.l4_packets, Some(3));
        assert!(snapshot
            .records
            .iter()
            .any(|record| record.layer == EvidenceLayer::L3Packet
                && record.tuple.kind() == proxybot_core::TupleKind::Unknown));
    }

    #[test]
    fn udp_send_outcome_requires_the_complete_datagram() {
        assert!(udp_send_was_complete(&Ok(48), 48));
        assert!(!udp_send_was_complete(&Ok(47), 48));
        assert!(!udp_send_was_complete(
            &Err(io::Error::new(io::ErrorKind::WouldBlock, "full send queue")),
            48
        ));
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
        ipv6[44..46].copy_from_slice(&8u16.to_be_bytes());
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
        let evidence = &status.flow_evidence;
        assert_eq!(evidence.freshness, EvidenceFreshness::Live);
        assert_eq!(evidence.counters.l3_packets, Some(2));
        assert_eq!(evidence.counters.l4_flows, Some(2));
        assert_eq!(evidence.counters.l4_packets, Some(2));
        assert_eq!(evidence.records.len(), 2);
        for record in &evidence.records {
            assert_eq!(record.layer, EvidenceLayer::L4Flow);
            assert_eq!(record.backend, Some(DeviceTransport::WireGuard));
            assert_eq!(record.direction, FlowDirection::DeviceToRemote);
            assert_eq!(record.outcome, FlowOutcome::Dropped);
            assert_eq!(record.identity_source, Some(IdentitySource::WireGuardPeer));
            assert_eq!(record.confidence, Some(Confidence::Confirmed));
            assert_eq!(
                record.device_id.as_deref(),
                delivery.peer().public_key.as_deref()
            );
            assert_eq!(record.tuple.protocol, IpProtocol::Udp);
            assert_eq!(record.tuple.destination_port, Some(443));
        }
        assert!(evidence
            .records
            .iter()
            .any(|record| record.tuple.ip_version == IpVersion::Ipv4));
        assert!(evidence
            .records
            .iter()
            .any(|record| record.tuple.ip_version == IpVersion::Ipv6));
        let serialized = serde_json::to_string(evidence).unwrap();
        assert!(!serialized.contains("quic-payload"));
        assert!(!serialized.contains("captured"));
        assert!(!serialized.contains("decrypted"));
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
