//! Payload-free TUN packet capture source for the macOS Wi-Fi-only Gateway
//! supervisor (MIN-86 / ADR-0022 WP2b).
//!
//! Permission and mechanism boundary (verified on a macOS host):
//!
//! * `/dev/bpf*` is normally `root:wheel 0600`. Even a user in the
//!   `access_bpf` group could not open it without matching device access;
//!   `tcpdump -D` lists `utun*` interfaces but non-root capture on them fails
//!   with `Operation not permitted`.
//! * A second process cannot share sing-box's `PF_SYSTEM`/`utun_control`
//!   datagram unit; the existing owner already reads it. Host BPF/pcap on the
//!   TUN interface is the supervisor-side observer. The supervisor already
//!   requires root, so it can open the capture.
//! * macOS may expose a TUN interface as `DLT_NULL` (4-byte address family),
//!   `DLT_RAW` (IP bytes directly), or another link type depending on the
//!   interface. The source therefore checks the actual link type and strips
//!   it explicitly; unsupported link types fail closed as an unavailable
//!   capture instead of guessing. No Ethernet assumption is made.
//! * Capture is bounded to a header-sized snaplen and a fixed kernel buffer.
//!   The packet prefix is parsed immediately into payload-free L3/L4 metadata;
//!   no frame bytes, payload, endpoint snapshot or device state is persisted.
//!   The only published form is [`TunFlowHandle::aggregate_snapshot`], whose
//!   record list is empty.
//! * Capture intentionally does not use pcap immediate mode: that mode makes
//!   the configured read timeout ineffective, which would leave the worker
//!   blocked in `next_packet()` during an idle shutdown. The bounded timeout
//!   lets the worker re-check its stop flag and join within roughly one read
//!   interval.
//! * Tests use a scriptable [`TunPacketSource`] (and may use a local datagram
//!   channel in their own harness) so the worker, panic/unwind cleanup, read
//!   failures and stop ordering run without root, BPF or a real TUN.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use anyhow::{bail, Context, Result};
use pcap::Linktype;
use proxybot_core::{Confidence, FlowDirection, FlowEvidenceSnapshot, IdentitySource};

use crate::gateway::flow_collector::{TunFlowCollector, TunPacketContext, MAX_TUN_FLOW_RECORDS};
use crate::gateway::singbox_config::Device;

/// Copy at most the IP header plus a bounded transport/extension-header
/// prefix. This is intentionally far below a full frame: payload bytes beyond
/// the header prefix are not needed for L3/L4 metadata.
pub const TUN_CAPTURE_SNAPLEN: i32 = 256;
/// Fixed kernel capture buffer bound (bytes).
pub const TUN_CAPTURE_BUFFER_BYTES: i32 = 256 * 1024;
/// pcap read timeout; also the upper bound between stop checks in the worker.
pub const TUN_CAPTURE_TIMEOUT_MS: i32 = 100;
/// Only network-layer IPv4/IPv6 packets are accepted. The TUN path is already
/// IPv4-only via pf `inet`, but the filter keeps IPv6 observations truthful
/// if the interface ever carries them and excludes non-IP link traffic.
pub const TUN_CAPTURE_FILTER: &str = "ip or ip6";

/// One event returned by a capture source. `frame` is a captured prefix that
/// still contains whatever link-layer header the source reports; `wire_len` is
/// the original frame length before the snaplen truncation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TunPacketSourceEvent {
    Packet {
        timestamp_ms: i64,
        frame: Vec<u8>,
        wire_len: usize,
    },
    Idle,
    Failed(String),
}

/// Injectable packet source. The production implementation is
/// [`PcapTunSource`]; tests supply scripted packets or failures so the real
/// worker/collector lifecycle runs without root.
pub trait TunPacketSource: Send {
    fn next_event(&mut self) -> TunPacketSourceEvent;
}

/// Link-layer result after stripping. `network` starts at the IPv4 or IPv6
/// header and `link_header_len` is subtracted from the pcap wire length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StrippedFrame<'a> {
    pub network: &'a [u8],
    pub link_header_len: usize,
}

fn family_to_ip_version(family: u32) -> Option<u8> {
    match family {
        2 => Some(4),
        // macOS AF_INET6 is 30; other BSD/Linux values are tolerated for
        // DLT_NULL/DLT_LOOP captures but the IP nibble is still verified.
        10 | 24 | 28 | 30 => Some(6),
        _ => None,
    }
}

/// Strip the link layer for every pcap link type we are willing to observe on
/// a TUN interface. Unknown or inconsistent headers return `None` rather than
/// passing ambiguous bytes into the IP parser.
pub fn strip_link_layer(linktype: Linktype, frame: &[u8]) -> Option<StrippedFrame<'_>> {
    if linktype == Linktype::NULL || linktype == Linktype::LOOP {
        if frame.len() < 4 {
            return None;
        }
        let bytes = [frame[0], frame[1], frame[2], frame[3]];
        let family = if linktype == Linktype::NULL {
            u32::from_ne_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        };
        let expected_version = family_to_ip_version(family)?;
        let network = &frame[4..];
        if network.first()? >> 4 != expected_version {
            return None;
        }
        return Some(StrippedFrame {
            network,
            link_header_len: 4,
        });
    }
    if linktype == Linktype::RAW || linktype == Linktype::IPV4 || linktype == Linktype::IPV6 {
        let version = frame.first()? >> 4;
        if !matches!(version, 4 | 6) {
            return None;
        }
        if (linktype == Linktype::IPV4 && version != 4)
            || (linktype == Linktype::IPV6 && version != 6)
        {
            return None;
        }
        return Some(StrippedFrame {
            network: frame,
            link_header_len: 0,
        });
    }
    if linktype == Linktype::ETHERNET {
        if frame.len() < 14 {
            return None;
        }
        let mut offset = 12usize;
        let ethertype = loop {
            if frame.len() < offset.checked_add(2)? {
                return None;
            }
            let value = u16::from_be_bytes([frame[offset], frame[offset + 1]]);
            if matches!(value, 0x8100 | 0x88a8 | 0x9100) {
                // TPID + TCI; the next EtherType follows the 4-byte tag.
                offset = offset.checked_add(4)?;
                continue;
            }
            break value;
        };
        let link_header_len = offset.checked_add(2)?;
        let expected_version = match ethertype {
            0x0800 => 4,
            0x86dd => 6,
            _ => return None,
        };
        let network = frame.get(link_header_len..)?;
        if network.first()? >> 4 != expected_version {
            return None;
        }
        return Some(StrippedFrame {
            network,
            link_header_len,
        });
    }
    None
}

/// pcap/BPF source attached to the supervisor-owned TUN interface.
pub struct PcapTunSource {
    capture: pcap::Capture<pcap::Active>,
    linktype: Linktype,
}

impl PcapTunSource {
    pub fn open(interface: &str) -> Result<Self> {
        let mut capture = pcap::Capture::from_device(interface)
            .with_context(|| format!("open capture device {interface}"))?
            .promisc(false)
            .snaplen(TUN_CAPTURE_SNAPLEN)
            .timeout(TUN_CAPTURE_TIMEOUT_MS)
            .buffer_size(TUN_CAPTURE_BUFFER_BYTES)
            .open()
            .with_context(|| {
                format!(
                    "open BPF/pcap capture on TUN interface {interface} (root/BPF access required)"
                )
            })?;
        let linktype = capture.get_datalink();
        if linktype != Linktype::NULL
            && linktype != Linktype::LOOP
            && linktype != Linktype::RAW
            && linktype != Linktype::ETHERNET
            && linktype != Linktype::IPV4
            && linktype != Linktype::IPV6
        {
            bail!(
                "unsupported TUN capture link type {linktype:?}; refusing to guess the link layer"
            );
        }
        capture
            .filter(TUN_CAPTURE_FILTER, true)
            .with_context(|| format!("install IP-only capture filter on {interface}"))?;
        Ok(Self { capture, linktype })
    }

    pub fn linktype(&self) -> Linktype {
        self.linktype
    }
}

/// Human-readable pcap link type label for diagnostic evidence. The real
/// value is always read from the activated pcap handle, never assumed.
pub fn linktype_label(linktype: Linktype) -> &'static str {
    if linktype == Linktype::NULL {
        "DLT_NULL"
    } else if linktype == Linktype::LOOP {
        "DLT_LOOP"
    } else if linktype == Linktype::RAW {
        "DLT_RAW"
    } else if linktype == Linktype::ETHERNET {
        "DLT_ETHERNET"
    } else if linktype == Linktype::IPV4 {
        "DLT_IPV4"
    } else if linktype == Linktype::IPV6 {
        "DLT_IPV6"
    } else {
        "DLT_UNSUPPORTED"
    }
}

impl TunPacketSource for PcapTunSource {
    fn next_event(&mut self) -> TunPacketSourceEvent {
        match self.capture.next_packet() {
            Ok(packet) => {
                let ts = packet.header.ts;
                let timestamp_ms = ts
                    .tv_sec
                    .saturating_mul(1000)
                    .saturating_add(i64::from(ts.tv_usec) / 1000);
                TunPacketSourceEvent::Packet {
                    timestamp_ms,
                    frame: packet.data.to_vec(),
                    wire_len: packet.header.len as usize,
                }
            }
            Err(pcap::Error::TimeoutExpired) => TunPacketSourceEvent::Idle,
            Err(error) => TunPacketSourceEvent::Failed(format!("pcap read failed on TUN: {error}")),
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Ipv4Range {
    start: u32,
    end: u32,
}

impl Ipv4Range {
    fn parse(value: &str) -> Option<Self> {
        let (address, prefix) = value.split_once('/')?;
        let address: Ipv4Addr = address.parse().ok()?;
        let prefix: u8 = prefix.parse().ok()?;
        if prefix > 32 {
            return None;
        }
        let raw = u32::from(address);
        let mask = if prefix == 0 {
            0
        } else {
            u32::MAX << (32 - prefix)
        };
        let start = raw & mask;
        let end = start | !mask;
        Some(Self { start, end })
    }

    fn contains(&self, ip: Ipv4Addr) -> bool {
        let raw = u32::from(ip);
        raw >= self.start && raw <= self.end
    }
}

#[derive(Debug, Clone)]
struct DeviceBinding {
    device_key: String,
    range: Ipv4Range,
}

#[derive(Debug, Clone, Copy)]
struct Ipv6Range {
    start: u128,
    end: u128,
}

impl Ipv6Range {
    fn parse(value: &str) -> Option<Self> {
        let (address, prefix) = value.split_once('/')?;
        let address: Ipv6Addr = address.parse().ok()?;
        let prefix: u8 = prefix.parse().ok()?;
        if prefix > 128 {
            return None;
        }
        let mask = if prefix == 0 {
            0
        } else {
            u128::MAX << (128 - prefix)
        };
        let raw = u128::from(address);
        let start = raw & mask;
        let end = start | !mask;
        Some(Self { start, end })
    }

    fn contains(&self, ip: Ipv6Addr) -> bool {
        let raw = u128::from(ip);
        raw >= self.start && raw <= self.end
    }
}

/// Trusted context supplied by the existing supervisor configuration: the
/// detected LAN IPv4/IPv6 CIDRs, optional legacy `--client-ip`, and the
/// validated device registry (`source_ip_cidr` -> `device_key`, IPv4-only).
/// Direction is only inferred from these scopes. The device registry has no
/// IPv6 source mapping yet, so IPv6 identity is only the operator-supplied
/// inferred client IP when it matches; otherwise identity stays missing.
/// Without a detected LAN IPv6 prefix, IPv6 direction/identity stay unknown.
#[derive(Debug, Clone)]
pub struct TunContextResolver {
    lan: Option<Ipv4Range>,
    lan6: Option<Ipv6Range>,
    client_ip: Option<IpAddr>,
    devices: Vec<DeviceBinding>,
}

impl TunContextResolver {
    pub fn new(lan_cidr: &str, client_ip: Option<&str>, devices: Option<&[Device]>) -> Self {
        let lan = Ipv4Range::parse(lan_cidr);
        let client_ip = client_ip.and_then(|value| value.parse::<IpAddr>().ok());
        let devices = devices
            .map(|devices| {
                devices
                    .iter()
                    .filter_map(|device| {
                        let range = Ipv4Range::parse(&device.source_ip_cidr)?;
                        Some(DeviceBinding {
                            device_key: device.device_key.clone(),
                            range,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            lan,
            lan6: None,
            client_ip,
            devices,
        }
    }

    /// Add the trusted LAN IPv6 prefix detected from the LAN interface. Only
    /// packets from this prefix can be classified as device-to-remote; no
    /// IPv6 device-registry identity is invented.
    pub fn with_ipv6_lan(mut self, lan_cidr6: &str) -> Self {
        self.lan6 = Ipv6Range::parse(lan_cidr6);
        self
    }

    fn is_lan(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(ip) => {
                self.lan.is_some_and(|range| range.contains(ip))
                    || self.client_ip == Some(IpAddr::V4(ip))
                    || self.devices.iter().any(|device| device.range.contains(ip))
            }
            IpAddr::V6(ip) => {
                self.lan6.is_some_and(|range| range.contains(ip))
                    || self.client_ip == Some(IpAddr::V6(ip))
            }
        }
    }

    fn device_key_for(&self, ip: IpAddr) -> Option<&str> {
        match ip {
            IpAddr::V4(ip) => self
                .devices
                .iter()
                .find(|device| device.range.contains(ip))
                .map(|device| device.device_key.as_str()),
            IpAddr::V6(_) => None,
        }
    }

    pub fn context_for(&self, packet: &[u8], timestamp_ms: i64) -> TunPacketContext {
        let Some((source_ip, destination_ip)) = ip_endpoints(packet) else {
            return TunPacketContext::observed(timestamp_ms, FlowDirection::Unknown);
        };
        let source_lan = self.is_lan(source_ip);
        let destination_lan = self.is_lan(destination_ip);
        let (direction, device_ip) = if source_lan && !destination_lan {
            (FlowDirection::DeviceToRemote, Some(source_ip))
        } else if destination_lan && !source_lan {
            (FlowDirection::RemoteToDevice, Some(destination_ip))
        } else {
            (FlowDirection::Unknown, None)
        };
        let mut context = TunPacketContext::observed(timestamp_ms, direction);
        if let Some(device_ip) = device_ip {
            if let Some(device_key) = self.device_key_for(device_ip) {
                context.device_id = Some(device_key.to_string());
                context.identity_source = Some(IdentitySource::TunSourceIp);
                context.confidence = Some(Confidence::Inferred);
            } else if self.client_ip == Some(device_ip) {
                // The legacy single-device flag is operator-supplied and has
                // no registry key; keep identity unconfirmed like the signed
                // TUN source-IP handoff does.
                context.identity_source = Some(IdentitySource::TunSourceIp);
                context.confidence = Some(Confidence::Inferred);
            }
        }
        context
    }
}

fn ip_endpoints(packet: &[u8]) -> Option<(IpAddr, IpAddr)> {
    match packet.first()? >> 4 {
        4 if packet.len() >= 20 => Some((
            IpAddr::V4(Ipv4Addr::new(
                packet[12], packet[13], packet[14], packet[15],
            )),
            IpAddr::V4(Ipv4Addr::new(
                packet[16], packet[17], packet[18], packet[19],
            )),
        )),
        6 if packet.len() >= 40 => {
            let source: [u8; 16] = packet[8..24].try_into().ok()?;
            let destination: [u8; 16] = packet[24..40].try_into().ok()?;
            Some((
                IpAddr::V6(Ipv6Addr::from(source)),
                IpAddr::V6(Ipv6Addr::from(destination)),
            ))
        }
        _ => None,
    }
}

struct CaptureShared {
    collector: TunFlowCollector,
    error: Option<String>,
    active: bool,
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic payload".into()
    }
}

fn lock_shared(shared: &Mutex<CaptureShared>) -> std::sync::MutexGuard<'_, CaptureShared> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Running capture worker plus its bounded collector. Dropping the session
/// stops the worker and marks evidence stale; a read failure or worker panic
/// marks evidence unavailable with an error string.
pub struct TunFlowSession {
    shared: Arc<Mutex<CaptureShared>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    linktype_label: &'static str,
}

impl TunFlowSession {
    pub fn start<S: TunPacketSource + 'static>(
        mut source: S,
        linktype: Linktype,
        resolver: TunContextResolver,
        capacity: usize,
    ) -> Self {
        let capacity = capacity.min(MAX_TUN_FLOW_RECORDS);
        let mut collector = TunFlowCollector::new(capacity);
        collector.mark_live();
        let shared = Arc::new(Mutex::new(CaptureShared {
            collector,
            error: None,
            active: true,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let shared_thread = Arc::clone(&shared);
        let stop_thread = Arc::clone(&stop);
        let handle = thread::Builder::new()
            .name("proxybot-tun-capture".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
                    while !stop_thread.load(Ordering::SeqCst) {
                        match source.next_event() {
                            TunPacketSourceEvent::Packet {
                                timestamp_ms,
                                frame,
                                wire_len,
                            } => {
                                let Some(stripped) = strip_link_layer(linktype, &frame) else {
                                    continue;
                                };
                                let Some(network_wire_len) =
                                    wire_len.checked_sub(stripped.link_header_len)
                                else {
                                    continue;
                                };
                                if network_wire_len < stripped.network.len() {
                                    continue;
                                }
                                let context = resolver.context_for(stripped.network, timestamp_ms);
                                lock_shared(&shared_thread).collector.ingest_captured(
                                    stripped.network,
                                    network_wire_len,
                                    &context,
                                );
                            }
                            TunPacketSourceEvent::Idle => {}
                            TunPacketSourceEvent::Failed(error) => {
                                // A requested teardown (supervisor stop, PF
                                // failure or child shutdown) may remove the
                                // TUN before the final read returns. That is
                                // an expected close, not a collector error.
                                if stop_thread.load(Ordering::SeqCst) {
                                    break;
                                }
                                lock_shared(&shared_thread).error = Some(error);
                                break;
                            }
                        }
                    }
                }));
                let mut shared = lock_shared(&shared_thread);
                shared.active = false;
                if let Err(payload) = result {
                    shared.error.get_or_insert_with(|| {
                        format!("capture worker panicked: {}", panic_message(payload))
                    });
                }
                if shared.error.is_some() || !stop_thread.load(Ordering::SeqCst) {
                    shared.collector.mark_unavailable();
                } else {
                    shared.collector.mark_stale();
                }
            })
            .expect("spawn TUN capture worker");
        Self {
            shared,
            stop,
            handle: Some(handle),
            linktype_label: linktype_label(linktype),
        }
    }

    pub fn aggregate_snapshot(&self) -> FlowEvidenceSnapshot {
        lock_shared(&self.shared).collector.aggregate_snapshot()
    }

    pub fn error(&self) -> Option<String> {
        lock_shared(&self.shared).error.clone()
    }

    #[cfg(test)]
    pub fn is_active(&self) -> bool {
        lock_shared(&self.shared).active
    }

    pub fn linktype_label(&self) -> &'static str {
        self.linktype_label
    }

    /// Signal the worker to finish without joining. The supervisor uses this
    /// before tearing down the TUN/sing-box so a disappearing interface is an
    /// expected close (stale) rather than a read failure.
    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Stop the worker, wait for its bounded read to return, and return the
    /// final aggregate snapshot. A clean stop marks evidence stale while
    /// retaining the last observation/counters for diagnosis.
    pub fn stop(&mut self) -> FlowEvidenceSnapshot {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            if handle.join().is_err() {
                let mut shared = lock_shared(&self.shared);
                shared.active = false;
                if shared.error.is_none() {
                    shared.error = Some("capture worker join failed".into());
                }
                shared.collector.mark_unavailable();
            }
        }
        self.aggregate_snapshot()
    }
}

impl Drop for TunFlowSession {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub(crate) fn unavailable_snapshot() -> FlowEvidenceSnapshot {
    let mut collector = TunFlowCollector::new(0);
    collector.mark_unavailable();
    collector.aggregate_snapshot()
}

/// Supervisor-facing handle that always has an aggregate snapshot, even when
/// opening the capture failed. Opening failure is reported through [`error`]
/// and freshness `unavailable`, never as a live empty collector.
///
/// [`error`]: Self::error
pub struct TunFlowHandle {
    session: Option<TunFlowSession>,
    open_error: Option<String>,
}

impl TunFlowHandle {
    pub fn unavailable(error: impl Into<String>) -> Self {
        Self {
            session: None,
            open_error: Some(error.into()),
        }
    }

    pub fn from_session(session: TunFlowSession) -> Self {
        Self {
            session: Some(session),
            open_error: None,
        }
    }

    /// Start a source for tests or an external capture owner. Production uses
    /// [`Self::open_pcap`].
    #[cfg(test)]
    pub fn from_source<S: TunPacketSource + 'static>(
        source: S,
        linktype: Linktype,
        resolver: TunContextResolver,
    ) -> Self {
        Self::from_session(TunFlowSession::start(
            source,
            linktype,
            resolver,
            MAX_TUN_FLOW_RECORDS,
        ))
    }

    /// Open BPF/pcap on the supervisor-owned TUN interface. A failure is kept
    /// as an unavailable observation so routing can still proceed while status
    /// reports no trustworthy evidence.
    pub fn open_pcap(interface: &str, resolver: TunContextResolver) -> Self {
        match PcapTunSource::open(interface) {
            Ok(source) => {
                let linktype = source.linktype();
                Self::from_session(TunFlowSession::start(
                    source,
                    linktype,
                    resolver,
                    MAX_TUN_FLOW_RECORDS,
                ))
            }
            Err(error) => Self::unavailable(format!("{error:#}")),
        }
    }

    pub fn aggregate_snapshot(&self) -> FlowEvidenceSnapshot {
        match &self.session {
            Some(session) => session.aggregate_snapshot(),
            None => unavailable_snapshot(),
        }
    }

    pub fn error(&self) -> Option<String> {
        match &self.session {
            Some(session) => session.error().or_else(|| self.open_error.clone()),
            None => self.open_error.clone(),
        }
    }

    #[cfg(test)]
    pub fn is_active(&self) -> bool {
        self.session
            .as_ref()
            .map(TunFlowSession::is_active)
            .unwrap_or(false)
    }

    pub fn linktype_label(&self) -> Option<&'static str> {
        self.session.as_ref().map(TunFlowSession::linktype_label)
    }

    pub fn request_stop(&self) {
        if let Some(session) = &self.session {
            session.request_stop();
        }
    }

    pub fn stop(&mut self) -> FlowEvidenceSnapshot {
        match self.session.as_mut() {
            Some(session) => session.stop(),
            None => unavailable_snapshot(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
    use std::time::Duration;
    use std::time::Instant;

    fn ipv4_tcp_packet(source: [u8; 4], destination: [u8; 4], declared_len: u16) -> Vec<u8> {
        let mut packet = vec![0u8; 44];
        packet[0] = 0x45;
        packet[2..4].copy_from_slice(&declared_len.to_be_bytes());
        packet[8] = 64;
        packet[9] = 6;
        packet[12..16].copy_from_slice(&source);
        packet[16..20].copy_from_slice(&destination);
        packet[20..22].copy_from_slice(&40_000u16.to_be_bytes());
        packet[22..24].copy_from_slice(&443u16.to_be_bytes());
        packet[32] = 0x50;
        packet
    }

    fn null_frame(packet: &[u8]) -> Vec<u8> {
        let mut frame = 2u32.to_ne_bytes().to_vec();
        frame.extend_from_slice(packet);
        frame
    }

    fn ipv6_udp_packet() -> Vec<u8> {
        let mut packet = vec![0u8; 48];
        packet[0] = 0x60;
        packet[4..6].copy_from_slice(&8u16.to_be_bytes());
        packet[6] = 17;
        packet[7] = 64;
        packet[8..24].fill(0x11);
        packet[24..40].fill(0x22);
        packet[40..42].copy_from_slice(&40_000u16.to_be_bytes());
        packet[42..44].copy_from_slice(&53u16.to_be_bytes());
        packet[44..46].copy_from_slice(&8u16.to_be_bytes());
        packet
    }

    fn ipv6_udp_packet_with(source: Ipv6Addr, destination: Ipv6Addr) -> Vec<u8> {
        let mut packet = ipv6_udp_packet();
        packet[8..24].copy_from_slice(&source.octets());
        packet[24..40].copy_from_slice(&destination.octets());
        packet
    }

    #[test]
    fn strip_null_loop_raw_ethernet_and_reject_unknown_or_malformed() {
        let tcp = ipv4_tcp_packet([192, 0, 2, 10], [198, 51, 100, 10], 44);
        let null = null_frame(&tcp);
        let stripped = strip_link_layer(Linktype::NULL, &null).unwrap();
        assert_eq!(stripped.link_header_len, 4);
        assert_eq!(stripped.network, tcp.as_slice());

        let mut loop_frame = 2u32.to_be_bytes().to_vec();
        loop_frame.extend_from_slice(&tcp);
        let stripped = strip_link_layer(Linktype::LOOP, &loop_frame).unwrap();
        assert_eq!(stripped.link_header_len, 4);
        assert_eq!(stripped.network, tcp.as_slice());

        let raw = strip_link_layer(Linktype::RAW, &tcp).unwrap();
        assert_eq!(raw.link_header_len, 0);

        let v6 = ipv6_udp_packet();
        let mut null_v6 = 30u32.to_ne_bytes().to_vec();
        null_v6.extend_from_slice(&v6);
        let stripped = strip_link_layer(Linktype::NULL, &null_v6).unwrap();
        assert_eq!(stripped.network, v6.as_slice());

        // Ethernet with a single 802.1Q tag.
        let mut ethernet = vec![0u8; 14];
        ethernet[12..14].copy_from_slice(&0x8100u16.to_be_bytes());
        ethernet.extend_from_slice(&[0x00, 0x01, 0x08, 0x00]);
        ethernet.extend_from_slice(&tcp);
        let stripped = strip_link_layer(Linktype::ETHERNET, &ethernet).unwrap();
        assert_eq!(stripped.link_header_len, 18);
        assert_eq!(stripped.network, tcp.as_slice());

        assert!(strip_link_layer(Linktype::NULL, &[0u8; 3]).is_none());
        assert!(strip_link_layer(Linktype::NULL, &9u32.to_ne_bytes()).is_none());
        let mut wrong_version = 2u32.to_ne_bytes().to_vec();
        wrong_version.extend_from_slice(&[0x60; 40]);
        assert!(strip_link_layer(Linktype::NULL, &wrong_version).is_none());
        assert!(strip_link_layer(Linktype(999), &tcp).is_none());
        assert!(strip_link_layer(Linktype::ETHERNET, &ethernet[..13]).is_none());
    }

    #[test]
    fn context_resolver_uses_only_trusted_lan_and_device_scope() {
        let devices = vec![
            Device {
                device_key: "phone-a".into(),
                source_ip_cidr: "192.0.2.10/32".into(),
                client_ip: "192.0.2.10".into(),
            },
            Device {
                device_key: "phone-b".into(),
                source_ip_cidr: "192.0.2.32/28".into(),
                client_ip: "192.0.2.33".into(),
            },
        ];
        let resolver = TunContextResolver::new("192.0.2.0/24", Some("192.0.2.20"), Some(&devices));
        let tcp = ipv4_tcp_packet([192, 0, 2, 10], [198, 51, 100, 10], 44);
        let outbound = resolver.context_for(&tcp, 100);
        assert_eq!(outbound.direction, FlowDirection::DeviceToRemote);
        assert_eq!(outbound.device_id.as_deref(), Some("phone-a"));
        assert_eq!(outbound.identity_source, Some(IdentitySource::TunSourceIp));
        assert_eq!(outbound.confidence, Some(Confidence::Inferred));

        let inbound = ipv4_tcp_packet([198, 51, 100, 10], [192, 0, 2, 33], 44);
        let context = resolver.context_for(&inbound, 101);
        assert_eq!(context.direction, FlowDirection::RemoteToDevice);
        assert_eq!(context.device_id.as_deref(), Some("phone-b"));

        // Unregistered LAN source: direction is proven by the LAN scope, but
        // identity stays missing (no address-derived device id).
        let unknown = ipv4_tcp_packet([192, 0, 2, 30], [198, 51, 100, 10], 44);
        let context = resolver.context_for(&unknown, 102);
        assert_eq!(context.direction, FlowDirection::DeviceToRemote);
        assert_eq!(context.device_id, None);
        assert_eq!(context.identity_source, None);
        assert_eq!(context.confidence, None);

        // The explicit --client-ip is an operator-supplied inferred identity
        // without a registry device key.
        let client = ipv4_tcp_packet([192, 0, 2, 20], [198, 51, 100, 10], 44);
        let context = resolver.context_for(&client, 103);
        assert_eq!(context.direction, FlowDirection::DeviceToRemote);
        assert_eq!(context.device_id, None);
        assert_eq!(context.identity_source, Some(IdentitySource::TunSourceIp));
        assert_eq!(context.confidence, Some(Confidence::Inferred));

        // Same-LAN, non-LAN and IPv6 packets keep direction/identity unknown.
        let same_lan = ipv4_tcp_packet([192, 0, 2, 10], [192, 0, 2, 30], 44);
        assert_eq!(
            resolver.context_for(&same_lan, 104).direction,
            FlowDirection::Unknown
        );
        let outside = ipv4_tcp_packet([203, 0, 113, 1], [198, 51, 100, 10], 44);
        assert_eq!(
            resolver.context_for(&outside, 105).direction,
            FlowDirection::Unknown
        );
        let v6 = ipv6_udp_packet();
        let context = resolver.context_for(&v6, 106);
        assert_eq!(context.direction, FlowDirection::Unknown);
        assert_eq!(context.device_id, None);
    }

    #[test]
    fn context_resolver_ipv6_lan_direction_and_client_identity() {
        let source: Ipv6Addr = "2001:db8:1::2".parse().unwrap();
        let remote: Ipv6Addr = "2001:db8:9::1".parse().unwrap();
        let resolver = TunContextResolver::new("192.0.2.0/24", Some(&source.to_string()), None)
            .with_ipv6_lan("2001:db8:1::/64");
        let outbound = ipv6_udp_packet_with(source, remote);
        let context = resolver.context_for(&outbound, 200);
        assert_eq!(context.direction, FlowDirection::DeviceToRemote);
        assert_eq!(context.device_id, None);
        assert_eq!(context.identity_source, Some(IdentitySource::TunSourceIp));
        assert_eq!(context.confidence, Some(Confidence::Inferred));

        let inbound = ipv6_udp_packet_with(remote, source);
        let context = resolver.context_for(&inbound, 201);
        assert_eq!(context.direction, FlowDirection::RemoteToDevice);
        assert_eq!(context.identity_source, Some(IdentitySource::TunSourceIp));

        // Without a trusted IPv6 LAN/client scope, IPv6 stays unknown rather
        // than guessing direction from addresses.
        let unscoped = TunContextResolver::new("192.0.2.0/24", None, None);
        let context = unscoped.context_for(&outbound, 202);
        assert_eq!(context.direction, FlowDirection::Unknown);
        assert_eq!(context.device_id, None);
        assert_eq!(context.identity_source, None);

        // An arbitrary IPv6 peer in the LAN prefix with no client-ip/device
        // match keeps identity missing.
        let peer: Ipv6Addr = "2001:db8:1::99".parse().unwrap();
        let context = resolver.context_for(&ipv6_udp_packet_with(peer, remote), 203);
        assert_eq!(context.direction, FlowDirection::DeviceToRemote);
        assert_eq!(context.identity_source, None);
        assert_eq!(context.confidence, None);
    }

    struct FakeSource {
        rx: Receiver<TunPacketSourceEvent>,
    }

    impl TunPacketSource for FakeSource {
        fn next_event(&mut self) -> TunPacketSourceEvent {
            match self.rx.recv_timeout(Duration::from_millis(20)) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => TunPacketSourceEvent::Idle,
                Err(RecvTimeoutError::Disconnected) => {
                    thread::sleep(Duration::from_millis(5));
                    TunPacketSourceEvent::Idle
                }
            }
        }
    }

    fn fake_handle(rx: Receiver<TunPacketSourceEvent>) -> TunFlowHandle {
        let resolver = TunContextResolver::new("192.0.2.0/24", Some("192.0.2.10"), None);
        TunFlowHandle::from_source(FakeSource { rx }, Linktype::NULL, resolver)
    }

    fn wait_until(mut predicate: impl FnMut() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(2);
        while !predicate() {
            assert!(
                Instant::now() < deadline,
                "condition was not reached in time"
            );
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn session_starts_live_without_fabricating_zero_counters() {
        let (_tx, rx) = channel();
        let mut handle = fake_handle(rx);
        let initial = handle.aggregate_snapshot();
        assert_eq!(initial.freshness, proxybot_core::EvidenceFreshness::Live);
        assert!(initial.records.is_empty());
        assert_eq!(initial.counters.l3_packets, None);
        assert_eq!(initial.counters.l4_flows, None);
        assert!(handle.is_active());

        let stopped = handle.stop();
        assert_eq!(stopped.freshness, proxybot_core::EvidenceFreshness::Stale);
        assert!(stopped.records.is_empty());
        assert_eq!(stopped.counters.l3_packets, None);
        assert!(handle.error().is_none());
    }

    #[test]
    fn session_feeds_payload_free_frame_prefix_and_stale_stop_retains_aggregate() {
        let (tx, rx) = channel();
        let mut handle = fake_handle(rx);
        let tcp = ipv4_tcp_packet([192, 0, 2, 10], [198, 51, 100, 10], 1400);
        assert_eq!(tcp.len(), 44);
        let frame = null_frame(&tcp);
        tx.send(TunPacketSourceEvent::Packet {
            timestamp_ms: 1234,
            frame,
            wire_len: 4 + 1400,
        })
        .unwrap();
        wait_until(|| handle.aggregate_snapshot().counters.l3_packets == Some(1));
        let live = handle.aggregate_snapshot();
        assert_eq!(live.freshness, proxybot_core::EvidenceFreshness::Live);
        assert!(live.records.is_empty());
        assert_eq!(live.counters.l3_bytes, Some(1400));
        assert_eq!(live.counters.l4_packets, Some(1));
        assert_eq!(live.counters.l4_bytes, Some(1400));
        assert_eq!(live.counters.l4_flows, Some(1));
        assert_eq!(live.updated_at_ms, Some(1234));

        // The aggregate JSON that the supervisor persists must not carry
        // endpoints, ports, payload or device identity.
        let json = serde_json::to_string(&live).unwrap();
        assert!(!json.contains("192.0.2.10"));
        assert!(!json.contains("198.51.100.10"));
        assert!(!json.contains("source_ip"));
        assert!(!json.contains("destination_port"));
        assert!(!json.contains("\"records\":[{"));
        assert!(!json.contains("payload"));

        let stopped = handle.stop();
        assert_eq!(stopped.freshness, proxybot_core::EvidenceFreshness::Stale);
        assert_eq!(stopped.counters.l3_packets, Some(1));
        assert_eq!(stopped.counters.l4_packets, Some(1));
    }

    #[test]
    fn session_read_failure_marks_unavailable_without_fake_evidence() {
        let (tx, rx) = channel();
        let mut handle = fake_handle(rx);
        tx.send(TunPacketSourceEvent::Failed(
            "pcap read failed on TUN: injected".into(),
        ))
        .unwrap();
        wait_until(|| handle.error().is_some());
        let snapshot = handle.aggregate_snapshot();
        assert_eq!(
            snapshot.freshness,
            proxybot_core::EvidenceFreshness::Unavailable
        );
        assert!(snapshot.records.is_empty());
        assert_eq!(snapshot.counters.l3_packets, None);
        assert_eq!(snapshot.counters.l4_flows, None);
        assert_eq!(snapshot.updated_at_ms, None);
        assert!(handle.error().unwrap().contains("injected"));
        assert!(!handle.is_active());
        let stopped = handle.stop();
        assert_eq!(
            stopped.freshness,
            proxybot_core::EvidenceFreshness::Unavailable
        );
    }

    #[test]
    fn requested_stop_turns_interface_disappearance_into_clean_stale() {
        struct RequestedStopFailureSource {
            entered: std::sync::mpsc::Sender<()>,
            release: std::sync::mpsc::Receiver<()>,
        }
        impl TunPacketSource for RequestedStopFailureSource {
            fn next_event(&mut self) -> TunPacketSourceEvent {
                let _ = self.entered.send(());
                let _ = self.release.recv();
                TunPacketSourceEvent::Failed(
                    "pcap read failed on TUN: The interface disappeared".into(),
                )
            }
        }
        let (entered_tx, entered_rx) = channel();
        let (release_tx, release_rx) = channel();
        let resolver = TunContextResolver::new("192.0.2.0/24", None, None);
        let mut handle = TunFlowHandle::from_source(
            RequestedStopFailureSource {
                entered: entered_tx,
                release: release_rx,
            },
            Linktype::NULL,
            resolver,
        );
        entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        handle.request_stop();
        release_tx.send(()).unwrap();
        wait_until(|| !handle.is_active());
        let snapshot = handle.aggregate_snapshot();
        assert_eq!(snapshot.freshness, proxybot_core::EvidenceFreshness::Stale);
        assert!(snapshot.records.is_empty());
        assert!(handle.error().is_none());
        let stopped = handle.stop();
        assert_eq!(stopped.freshness, proxybot_core::EvidenceFreshness::Stale);
    }

    struct PanicSource {
        panic: bool,
    }

    impl TunPacketSource for PanicSource {
        fn next_event(&mut self) -> TunPacketSourceEvent {
            if self.panic {
                panic!("injected capture panic");
            }
            thread::sleep(Duration::from_millis(5));
            TunPacketSourceEvent::Idle
        }
    }

    #[test]
    fn worker_panic_is_caught_and_marks_unavailable() {
        let resolver = TunContextResolver::new("192.0.2.0/24", None, None);
        let mut handle =
            TunFlowHandle::from_source(PanicSource { panic: true }, Linktype::NULL, resolver);
        wait_until(|| handle.error().is_some());
        assert!(handle.error().unwrap().contains("panicked"));
        let snapshot = handle.aggregate_snapshot();
        assert_eq!(
            snapshot.freshness,
            proxybot_core::EvidenceFreshness::Unavailable
        );
        assert_eq!(snapshot.counters.l3_packets, None);
        let _ = handle.stop();
    }

    #[test]
    fn dropping_session_stops_worker_and_marks_stale() {
        let resolver = TunContextResolver::new("192.0.2.0/24", None, None);
        let session = TunFlowSession::start(
            PanicSource { panic: false },
            Linktype::NULL,
            resolver,
            MAX_TUN_FLOW_RECORDS,
        );
        let shared = Arc::clone(&session.shared);
        drop(session);
        let shared = lock_shared(&shared);
        assert!(!shared.active);
        assert!(shared.error.is_none());
        assert_eq!(
            shared.collector.aggregate_snapshot().freshness,
            proxybot_core::EvidenceFreshness::Stale
        );
    }

    #[test]
    fn open_failure_is_unavailable_and_never_live() {
        let handle = TunFlowHandle::unavailable("open BPF failed: permission denied");
        let snapshot = handle.aggregate_snapshot();
        assert_eq!(
            snapshot.freshness,
            proxybot_core::EvidenceFreshness::Unavailable
        );
        assert!(snapshot.records.is_empty());
        assert_eq!(snapshot.counters.l3_packets, None);
        assert_eq!(snapshot.updated_at_ms, None);
        assert!(handle.error().unwrap().contains("permission denied"));
        assert!(!handle.is_active());
    }
}
