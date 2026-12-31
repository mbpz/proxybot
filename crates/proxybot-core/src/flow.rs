//! L3/L4 flow and packet evidence contract for MIN-86 / ADR-0022 WP2.
//!
//! This module defines the typed, bounded, payload-free evidence schema. The
//! native WireGuard collector owns a [`FlowEvidenceBuffer`] and publishes its
//! snapshot through runtime status; the daemon persists only the aggregate
//! summary and never per-flow records. The external sing-box supervisor
//! persists its aggregate summary, and [`FlowEvidenceSummary`] is the
//! aggregate-only projection consumed by typed gateway UI status. Per-flow
//! records remain in bounded process memory; long-term per-flow persistence
//! and application-layer parsing do not feed or surface these types. Every
//! optional field and counter is `None` when its source cannot prove a value;
//! `None` means unknown or unavailable, never zero.
//!
//! Layer semantics follow the owner's M1 decision: in-scope traffic must have
//! at least L3/L4 metadata; application plaintext is conditional on a
//! client-trusted CA without pinning. An L3/L4 record never implies TLS
//! termination, HTTP capture, payload storage or decryption.

use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

use crate::identity::{Confidence, DeviceTransport, IdentitySource};

/// Evidence layer that produced a record. `Unknown` is the compatibility
/// default so partial/legacy JSON never claims L3 or L4 evidence.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceLayer {
    L3Packet,
    L4Flow,
    #[default]
    Unknown,
}

impl EvidenceLayer {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L3Packet => "l3_packet",
            Self::L4Flow => "l4_flow",
            Self::Unknown => "unknown",
        }
    }
}

/// Version of the IP header carried by a record. Missing/legacy values are
/// unknown rather than assumed IPv4.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpVersion {
    Ipv4,
    Ipv6,
    #[default]
    Unknown,
}

impl IpVersion {
    pub const fn from_ip(ip: IpAddr) -> Self {
        match ip {
            IpAddr::V4(_) => Self::Ipv4,
            IpAddr::V6(_) => Self::Ipv6,
        }
    }
}

/// IP protocol carried by a packet/flow. Protocols outside the common TCP/UDP/
/// ICMP set stay explicitly represented instead of being dropped or relabelled.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IpProtocol {
    Tcp,
    Udp,
    Icmp,
    Icmpv6,
    Other {
        number: u8,
    },
    #[default]
    Unknown,
}

impl IpProtocol {
    pub const fn from_number(number: u8) -> Self {
        match number {
            6 => Self::Tcp,
            17 => Self::Udp,
            1 => Self::Icmp,
            58 => Self::Icmpv6,
            other => Self::Other { number: other },
        }
    }

    pub const fn number(self) -> Option<u8> {
        match self {
            Self::Tcp => Some(6),
            Self::Udp => Some(17),
            Self::Icmp => Some(1),
            Self::Icmpv6 => Some(58),
            Self::Other { number } => Some(number),
            Self::Unknown => None,
        }
    }
}

/// Tuple width proven by a record. A missing port/address is unknown, not an
/// implicit zero or wildcard.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TupleKind {
    ThreeTuple,
    FiveTuple,
    #[default]
    Unknown,
}

/// Address/protocol tuple for one record. L3 packet metadata may omit ports;
/// L4 flows fill both endpoints. Fields stay optional to avoid inventing data
/// unavailable from a collector.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowTuple {
    #[serde(default)]
    pub ip_version: IpVersion,
    #[serde(default)]
    pub protocol: IpProtocol,
    #[serde(default)]
    pub source_ip: Option<IpAddr>,
    #[serde(default)]
    pub source_port: Option<u16>,
    #[serde(default)]
    pub destination_ip: Option<IpAddr>,
    #[serde(default)]
    pub destination_port: Option<u16>,
}

impl FlowTuple {
    /// TCP/UDP need both endpoints and both ports for a 5-tuple. Other IP
    /// protocols need both endpoints for a 3-tuple. Anything incomplete stays
    /// unknown.
    pub fn kind(&self) -> TupleKind {
        let has_endpoints = self.source_ip.is_some() && self.destination_ip.is_some();
        match self.protocol {
            IpProtocol::Tcp | IpProtocol::Udp => {
                if has_endpoints && self.source_port.is_some() && self.destination_port.is_some() {
                    TupleKind::FiveTuple
                } else {
                    TupleKind::Unknown
                }
            }
            IpProtocol::Icmp | IpProtocol::Icmpv6 | IpProtocol::Other { .. } => {
                if has_endpoints {
                    TupleKind::ThreeTuple
                } else {
                    TupleKind::Unknown
                }
            }
            IpProtocol::Unknown => TupleKind::Unknown,
        }
    }
}

/// Direction relative to the phone's internet-bound gateway path, not a
/// generic host inbound/outbound label. Missing direction stays unknown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowDirection {
    DeviceToRemote,
    RemoteToDevice,
    #[default]
    Unknown,
}

/// What the observed path did with the packet/flow. This is routing/forwarding
/// outcome only; it never means captured plaintext. Blocking or dropping is not
/// capture.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowOutcome {
    Forwarded,
    Relayed,
    Dropped,
    #[default]
    Unknown,
}

/// Stable, payload-free traffic classes for aggregate L3/L4 observation.
/// Every valid packet is counted under exactly one class derived from proven
/// IP version/protocol/port metadata. Missing or unproven transport metadata
/// stays in the per-IP-version `*_other` bucket instead of guessing a port.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowClass {
    #[serde(rename = "ipv4_tcp_80")]
    Ipv4Tcp80,
    #[serde(rename = "ipv4_tcp_443")]
    Ipv4Tcp443,
    #[serde(rename = "ipv4_tcp_other")]
    Ipv4TcpOther,
    #[serde(rename = "ipv4_udp_53")]
    Ipv4Udp53,
    #[serde(rename = "ipv4_udp_443")]
    Ipv4Udp443,
    #[serde(rename = "ipv4_udp_other")]
    Ipv4UdpOther,
    #[serde(rename = "ipv4_other")]
    Ipv4Other,
    #[serde(rename = "ipv6_tcp_80")]
    Ipv6Tcp80,
    #[serde(rename = "ipv6_tcp_443")]
    Ipv6Tcp443,
    #[serde(rename = "ipv6_tcp_other")]
    Ipv6TcpOther,
    #[serde(rename = "ipv6_udp_53")]
    Ipv6Udp53,
    #[serde(rename = "ipv6_udp_443")]
    Ipv6Udp443,
    #[serde(rename = "ipv6_udp_other")]
    Ipv6UdpOther,
    #[serde(rename = "ipv6_icmpv6")]
    Ipv6Icmpv6,
    #[serde(rename = "ipv6_other")]
    Ipv6Other,
}

impl FlowClass {
    pub const ALL: [Self; 15] = [
        Self::Ipv4Tcp80,
        Self::Ipv4Tcp443,
        Self::Ipv4TcpOther,
        Self::Ipv4Udp53,
        Self::Ipv4Udp443,
        Self::Ipv4UdpOther,
        Self::Ipv4Other,
        Self::Ipv6Tcp80,
        Self::Ipv6Tcp443,
        Self::Ipv6TcpOther,
        Self::Ipv6Udp53,
        Self::Ipv6Udp443,
        Self::Ipv6UdpOther,
        Self::Ipv6Icmpv6,
        Self::Ipv6Other,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ipv4Tcp80 => "ipv4_tcp_80",
            Self::Ipv4Tcp443 => "ipv4_tcp_443",
            Self::Ipv4TcpOther => "ipv4_tcp_other",
            Self::Ipv4Udp53 => "ipv4_udp_53",
            Self::Ipv4Udp443 => "ipv4_udp_443",
            Self::Ipv4UdpOther => "ipv4_udp_other",
            Self::Ipv4Other => "ipv4_other",
            Self::Ipv6Tcp80 => "ipv6_tcp_80",
            Self::Ipv6Tcp443 => "ipv6_tcp_443",
            Self::Ipv6TcpOther => "ipv6_tcp_other",
            Self::Ipv6Udp53 => "ipv6_udp_53",
            Self::Ipv6Udp443 => "ipv6_udp_443",
            Self::Ipv6UdpOther => "ipv6_udp_other",
            Self::Ipv6Icmpv6 => "ipv6_icmpv6",
            Self::Ipv6Other => "ipv6_other",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::Ipv4Tcp80 => 0,
            Self::Ipv4Tcp443 => 1,
            Self::Ipv4TcpOther => 2,
            Self::Ipv4Udp53 => 3,
            Self::Ipv4Udp443 => 4,
            Self::Ipv4UdpOther => 5,
            Self::Ipv4Other => 6,
            Self::Ipv6Tcp80 => 7,
            Self::Ipv6Tcp443 => 8,
            Self::Ipv6TcpOther => 9,
            Self::Ipv6Udp53 => 10,
            Self::Ipv6Udp443 => 11,
            Self::Ipv6UdpOther => 12,
            Self::Ipv6Icmpv6 => 13,
            Self::Ipv6Other => 14,
        }
    }

    /// Classify a tuple using only proven fields. TCP/UDP without a proven
    /// destination port (for example fragments) and unknown protocols stay in
    /// `*_other`; no port is invented.
    pub fn from_tuple(tuple: &FlowTuple) -> Option<Self> {
        let destination_port = tuple.destination_port;
        match tuple.ip_version {
            IpVersion::Ipv4 => Some(match tuple.protocol {
                IpProtocol::Tcp => match destination_port {
                    Some(80) => Self::Ipv4Tcp80,
                    Some(443) => Self::Ipv4Tcp443,
                    Some(_) => Self::Ipv4TcpOther,
                    None => Self::Ipv4Other,
                },
                IpProtocol::Udp => match destination_port {
                    Some(53) => Self::Ipv4Udp53,
                    Some(443) => Self::Ipv4Udp443,
                    Some(_) => Self::Ipv4UdpOther,
                    None => Self::Ipv4Other,
                },
                IpProtocol::Icmp | IpProtocol::Icmpv6 | IpProtocol::Other { .. } => Self::Ipv4Other,
                // A valid IPv4 packet with an unknown transport protocol is
                // still L3 evidence; it belongs to the conservative other
                // bucket rather than being dropped from per-class totals.
                IpProtocol::Unknown => Self::Ipv4Other,
            }),
            IpVersion::Ipv6 => Some(match tuple.protocol {
                IpProtocol::Tcp => match destination_port {
                    Some(80) => Self::Ipv6Tcp80,
                    Some(443) => Self::Ipv6Tcp443,
                    Some(_) => Self::Ipv6TcpOther,
                    None => Self::Ipv6Other,
                },
                IpProtocol::Udp => match destination_port {
                    Some(53) => Self::Ipv6Udp53,
                    Some(443) => Self::Ipv6Udp443,
                    Some(_) => Self::Ipv6UdpOther,
                    None => Self::Ipv6Other,
                },
                IpProtocol::Icmpv6 => Self::Ipv6Icmpv6,
                IpProtocol::Icmp | IpProtocol::Other { .. } => Self::Ipv6Other,
                IpProtocol::Unknown => Self::Ipv6Other,
            }),
            IpVersion::Unknown => None,
        }
    }
}

/// Cumulative observed packets/bytes for one [`FlowClass`]. Both fields are
/// optional so unavailable collectors remain unknown instead of zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowClassCounter {
    #[serde(default)]
    pub packets: Option<u64>,
    #[serde(default)]
    pub bytes: Option<u64>,
}

/// One bounded, payload-free L3/L4 evidence record. All count/timestamp fields
/// are optional so an unavailable source remains unknown top-to-bottom.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowRecord {
    #[serde(default)]
    pub layer: EvidenceLayer,
    /// Gateway backend that produced the evidence, when known.
    #[serde(default)]
    pub backend: Option<DeviceTransport>,
    /// Device registry id when the collector can resolve one. Never guessed.
    #[serde(default)]
    pub device_id: Option<String>,
    /// Identity evidence carried by the flow, if any.
    #[serde(default)]
    pub identity_source: Option<IdentitySource>,
    #[serde(default)]
    pub confidence: Option<Confidence>,
    #[serde(default)]
    pub tuple: FlowTuple,
    #[serde(default)]
    pub direction: FlowDirection,
    #[serde(default)]
    pub outcome: FlowOutcome,
    /// Observed packets for this record; `None` means unknown/unavailable.
    #[serde(default)]
    pub packets: Option<u64>,
    /// Observed bytes for this record; `None` means unknown/unavailable.
    #[serde(default)]
    pub bytes: Option<u64>,
    #[serde(default)]
    pub started_at_ms: Option<i64>,
    #[serde(default)]
    pub last_seen_at_ms: Option<i64>,
}

/// Evidence freshness, separate from route configuration and policy. Missing
/// or unreachable collectors are unknown/unavailable, never live.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceFreshness {
    Live,
    Stale,
    Unavailable,
    #[default]
    Unknown,
}

impl EvidenceFreshness {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Stale => "stale",
            Self::Unavailable => "unavailable",
            Self::Unknown => "unknown",
        }
    }
}

/// Aggregate L3/L4 evidence counters. Each value is `Option<u64>`; an absent
/// collector reports `None`, never a fabricated zero. L3 and L4 counters
/// describe different observation layers and may overlap; they are not added
/// together as a single packet total.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowEvidenceCounters {
    #[serde(default)]
    pub l3_packets: Option<u64>,
    #[serde(default)]
    pub l3_bytes: Option<u64>,
    #[serde(default)]
    pub l4_flows: Option<u64>,
    #[serde(default)]
    pub l4_packets: Option<u64>,
    #[serde(default)]
    pub l4_bytes: Option<u64>,
    /// Per-class cumulative L3 packet/byte observations. Empty means the
    /// collector does not publish per-class data (or legacy unknown state),
    /// never a fabricated zero.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub per_class: BTreeMap<FlowClass, FlowClassCounter>,
}

fn count_text(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into())
}

impl FlowEvidenceCounters {
    pub fn summary(&self) -> String {
        format!(
            "l3_packets={} l3_bytes={} l4_flows={} l4_packets={} l4_bytes={}",
            count_text(self.l3_packets),
            count_text(self.l3_bytes),
            count_text(self.l4_flows),
            count_text(self.l4_packets),
            count_text(self.l4_bytes)
        )
    }
}

/// Read-only snapshot a collector may expose. The default/unavailable value
/// carries no records, no counters, unknown freshness and no timestamp.
/// Full records stay in bounded process memory; persisted state and UI use
/// [`FlowEvidenceSummary`] or an equivalent aggregate-only view.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowEvidenceSnapshot {
    #[serde(default)]
    pub records: Vec<FlowRecord>,
    #[serde(default)]
    pub counters: FlowEvidenceCounters,
    #[serde(default)]
    pub freshness: EvidenceFreshness,
    #[serde(default)]
    pub updated_at_ms: Option<i64>,
}

impl FlowEvidenceSnapshot {
    /// The only snapshot available while no collector exists: everything is
    /// unknown and there are no records or counters.
    pub fn unavailable() -> Self {
        Self::default()
    }

    pub fn summary(&self) -> String {
        format!(
            "freshness={} records={} updated_at_ms={} {}",
            self.freshness.as_str(),
            self.records.len(),
            self.updated_at_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".into()),
            self.counters.summary()
        )
    }
}

/// Aggregate-only L3/L4 evidence projection for state/UI boundaries. It has
/// no record/endpoint/payload field by construction, so status consumers
/// cannot accidentally expose per-flow tuples. `freshness` and optional
/// counters preserve the unknown/unavailable distinction; missing fields in
/// legacy JSON default to unknown rather than zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlowEvidenceSummary {
    #[serde(default)]
    pub counters: FlowEvidenceCounters,
    #[serde(default)]
    pub freshness: EvidenceFreshness,
    #[serde(default)]
    pub updated_at_ms: Option<i64>,
}

impl FlowEvidenceSummary {
    pub fn from_snapshot(snapshot: &FlowEvidenceSnapshot) -> Self {
        Self {
            counters: snapshot.counters.clone(),
            freshness: snapshot.freshness,
            updated_at_ms: snapshot.updated_at_ms,
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "freshness={} updated_at_ms={} {}",
            self.freshness.as_str(),
            self.updated_at_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".into()),
            self.counters.summary()
        )
    }

    /// Downgrade live evidence when its runtime owner is no longer alive.
    pub fn mark_stale_if_live(&mut self) {
        if self.freshness == EvidenceFreshness::Live {
            self.freshness = EvidenceFreshness::Stale;
        }
    }
}

/// Bounded in-memory retention primitive for collectors. The native WireGuard
/// runtime owns an instance for its payload-free L3/L4 observations. It stores
/// records only (no payloads, credentials, certificates or packet bytes) and
/// evicts the oldest record first.
#[derive(Debug, Clone, Default)]
pub struct FlowEvidenceBuffer {
    capacity: usize,
    records: VecDeque<FlowRecord>,
}

impl FlowEvidenceBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            records: VecDeque::new(),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn len(&self) -> usize {
        self.records.len()
    }

    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    /// Keep `record` if the buffer has capacity, evicting the oldest record
    /// once full. A zero-capacity buffer retains nothing and returns `false`.
    pub fn push(&mut self, record: FlowRecord) -> bool {
        if self.capacity == 0 {
            return false;
        }
        while self.records.len() >= self.capacity {
            self.records.pop_front();
        }
        self.records.push_back(record);
        true
    }

    pub fn iter(&self) -> impl Iterator<Item = &FlowRecord> {
        self.records.iter()
    }

    /// Mutable access lets a collector aggregate repeated observations of the
    /// same flow without giving up the buffer's capacity bound.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut FlowRecord> {
        self.records.iter_mut()
    }

    /// Move an existing record to the newest end of the bounded retention
    /// order without cloning or rebuilding the buffer. Returns `false` when
    /// `index` is out of range.
    pub fn promote(&mut self, index: usize) -> bool {
        let Some(record) = self.records.remove(index) else {
            return false;
        };
        self.records.push_back(record);
        true
    }

    /// Remove and return the oldest retained record. Collectors use this
    /// before inserting a new record at capacity so they can account for the
    /// exact eviction without rebuilding the buffer.
    pub fn pop_oldest(&mut self) -> Option<FlowRecord> {
        self.records.pop_front()
    }

    pub fn records(&self) -> Vec<FlowRecord> {
        self.records.iter().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.records.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn tcp_tuple(source_port: Option<u16>, destination_port: Option<u16>) -> FlowTuple {
        FlowTuple {
            ip_version: IpVersion::Ipv4,
            protocol: IpProtocol::Tcp,
            source_ip: Some("10.7.0.2".parse().unwrap()),
            source_port,
            destination_ip: Some("198.51.100.10".parse().unwrap()),
            destination_port,
        }
    }

    #[test]
    fn defaults_and_legacy_partial_json_stay_unknown() {
        assert_eq!(EvidenceLayer::default(), EvidenceLayer::Unknown);
        assert_eq!(IpVersion::default(), IpVersion::Unknown);
        assert_eq!(IpProtocol::default(), IpProtocol::Unknown);
        assert_eq!(TupleKind::default(), TupleKind::Unknown);
        assert_eq!(FlowDirection::default(), FlowDirection::Unknown);
        assert_eq!(FlowOutcome::default(), FlowOutcome::Unknown);
        assert_eq!(EvidenceFreshness::default(), EvidenceFreshness::Unknown);

        // Partial JSON from an older/future writer must not acquire L3/L4,
        // direction, outcome, counters or timestamps it never reported.
        let legacy = r#"{"layer":"l4_flow","tuple":{"protocol":"tcp"}}"#;
        let record: FlowRecord = serde_json::from_str(legacy).unwrap();
        assert_eq!(record.layer, EvidenceLayer::L4Flow);
        assert_eq!(record.tuple.protocol, IpProtocol::Tcp);
        assert_eq!(record.tuple.kind(), TupleKind::Unknown);
        assert_eq!(record.direction, FlowDirection::Unknown);
        assert_eq!(record.outcome, FlowOutcome::Unknown);
        assert!(record.packets.is_none());
        assert!(record.bytes.is_none());
        assert!(record.started_at_ms.is_none());
        assert!(record.last_seen_at_ms.is_none());
        assert!(record.backend.is_none());
        assert!(record.identity_source.is_none());
        assert!(record.confidence.is_none());

        let snapshot: FlowEvidenceSnapshot = serde_json::from_str("{}").unwrap();
        assert_eq!(snapshot, FlowEvidenceSnapshot::unavailable());
        assert_eq!(snapshot.freshness, EvidenceFreshness::Unknown);
        assert!(snapshot.records.is_empty());
        assert!(snapshot.counters.l3_packets.is_none());
        assert!(snapshot.counters.l4_flows.is_none());
        assert!(snapshot.updated_at_ms.is_none());
    }

    #[test]
    fn tuple_kind_requires_proven_ports_or_endpoints() {
        assert_eq!(
            tcp_tuple(Some(50000), Some(443)).kind(),
            TupleKind::FiveTuple
        );
        // A TCP packet without ports is not promoted to a 5-tuple.
        assert_eq!(tcp_tuple(None, Some(443)).kind(), TupleKind::Unknown);
        assert_eq!(tcp_tuple(Some(50000), None).kind(), TupleKind::Unknown);

        let icmp = FlowTuple {
            ip_version: IpVersion::Ipv4,
            protocol: IpProtocol::Icmp,
            source_ip: Some("10.7.0.2".parse().unwrap()),
            source_port: None,
            destination_ip: Some("198.51.100.10".parse().unwrap()),
            destination_port: None,
        };
        assert_eq!(icmp.kind(), TupleKind::ThreeTuple);

        let missing_destination = FlowTuple {
            destination_ip: None,
            ..icmp
        };
        assert_eq!(missing_destination.kind(), TupleKind::Unknown);

        assert_eq!(FlowTuple::default().kind(), TupleKind::Unknown);
    }

    #[test]
    fn protocol_numbers_round_trip_and_preserve_other_protocols() {
        assert_eq!(IpProtocol::from_number(6), IpProtocol::Tcp);
        assert_eq!(IpProtocol::from_number(17), IpProtocol::Udp);
        assert_eq!(IpProtocol::from_number(1), IpProtocol::Icmp);
        assert_eq!(IpProtocol::from_number(58), IpProtocol::Icmpv6);
        assert_eq!(
            IpProtocol::from_number(47),
            IpProtocol::Other { number: 47 }
        );
        assert_eq!(IpProtocol::Other { number: 47 }.number(), Some(47));
        assert_eq!(IpProtocol::Tcp.number(), Some(6));
        assert_eq!(IpProtocol::Unknown.number(), None);
        assert_eq!(
            IpVersion::from_ip("192.0.2.1".parse().unwrap()),
            IpVersion::Ipv4
        );
        assert_eq!(
            IpVersion::from_ip("2001:db8::1".parse().unwrap()),
            IpVersion::Ipv6
        );
    }

    #[test]
    fn unavailable_snapshot_never_fabricates_zero_or_capture() {
        let snapshot = FlowEvidenceSnapshot::unavailable();
        assert_eq!(snapshot.freshness, EvidenceFreshness::Unknown);
        assert_eq!(snapshot.freshness.as_str(), "unknown");
        assert!(snapshot.updated_at_ms.is_none());
        assert!(snapshot.records.is_empty());
        assert!(snapshot.counters.l3_packets.is_none());
        assert!(snapshot.counters.l3_bytes.is_none());
        assert!(snapshot.counters.l4_flows.is_none());
        assert!(snapshot.counters.l4_packets.is_none());
        assert!(snapshot.counters.l4_bytes.is_none());
        assert!(snapshot.summary().contains("freshness=unknown"));
        assert!(snapshot.summary().contains("l3_packets=unknown"));
        assert!(!snapshot.counters.summary().contains("=0"));

        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["counters"]["l3_packets"], Value::Null);
        assert_eq!(json["counters"]["l4_flows"], Value::Null);
        assert_eq!(json["freshness"], Value::String("unknown".into()));
        assert_eq!(json["updated_at_ms"], Value::Null);
        let raw = serde_json::to_string(&snapshot).unwrap();
        assert!(raw.contains("\"l3_packets\":null"));
        assert!(!raw.contains("\"l3_packets\":0"));
    }

    #[test]
    fn bounded_buffer_retains_newest_records_and_honors_zero_capacity() {
        let mut buffer = FlowEvidenceBuffer::new(2);
        for port in [1001u16, 1002, 1003] {
            let record = FlowRecord {
                layer: EvidenceLayer::L4Flow,
                tuple: tcp_tuple(Some(40000), Some(port)),
                ..FlowRecord::default()
            };
            assert!(buffer.push(record));
        }
        assert_eq!(buffer.capacity(), 2);
        assert_eq!(buffer.len(), 2);
        let ports: Vec<u16> = buffer
            .iter()
            .filter_map(|record| record.tuple.destination_port)
            .collect();
        assert_eq!(ports, vec![1002, 1003], "oldest record is evicted first");

        buffer.clear();
        assert!(buffer.is_empty());

        let mut disabled = FlowEvidenceBuffer::new(0);
        let retained = disabled.push(FlowRecord {
            layer: EvidenceLayer::L3Packet,
            ..FlowRecord::default()
        });
        assert!(!retained);
        assert!(disabled.is_empty());
    }

    #[test]
    fn bounded_buffer_updates_and_promotes_records_in_place() {
        let mut buffer = FlowEvidenceBuffer::new(2);
        for port in [1001u16, 1002] {
            assert!(buffer.push(FlowRecord {
                layer: EvidenceLayer::L4Flow,
                tuple: tcp_tuple(Some(40000), Some(port)),
                ..FlowRecord::default()
            }));
        }

        let mut updated = 0;
        for record in buffer.iter_mut() {
            if record.tuple.destination_port == Some(1001) {
                record.packets = Some(3);
                updated += 1;
            }
        }
        assert_eq!(updated, 1);
        assert!(buffer.promote(0));
        assert!(!buffer.promote(99));

        let oldest = buffer.pop_oldest().expect("oldest record");
        assert_eq!(oldest.tuple.destination_port, Some(1002));
        let remaining = buffer.pop_oldest().expect("promoted record");
        assert_eq!(remaining.tuple.destination_port, Some(1001));
        assert_eq!(remaining.packets, Some(3));
        assert!(buffer.is_empty());
    }

    #[test]
    fn fake_backend_emits_l3_and_l4_without_application_claims() {
        // A fake collector can supply only what it really observed. Unknown
        // counters and device identity remain null in the serialized snapshot.
        let l3 = FlowRecord {
            layer: EvidenceLayer::L3Packet,
            backend: Some(DeviceTransport::SingBox),
            tuple: FlowTuple {
                ip_version: IpVersion::Ipv4,
                protocol: IpProtocol::Icmp,
                source_ip: Some("10.7.0.2".parse().unwrap()),
                destination_ip: Some("198.51.100.10".parse().unwrap()),
                ..FlowTuple::default()
            },
            direction: FlowDirection::DeviceToRemote,
            outcome: FlowOutcome::Forwarded,
            packets: Some(3),
            bytes: Some(252),
            started_at_ms: Some(1_000),
            last_seen_at_ms: Some(1_500),
            ..FlowRecord::default()
        };
        let l4 = FlowRecord {
            layer: EvidenceLayer::L4Flow,
            backend: Some(DeviceTransport::WireGuard),
            device_id: Some("device-1".into()),
            identity_source: Some(IdentitySource::WireGuardPeer),
            confidence: Some(Confidence::Confirmed),
            tuple: tcp_tuple(Some(50000), Some(443)),
            direction: FlowDirection::DeviceToRemote,
            outcome: FlowOutcome::Dropped,
            packets: Some(7),
            bytes: None,
            started_at_ms: Some(2_000),
            last_seen_at_ms: Some(2_100),
        };
        let mut buffer = FlowEvidenceBuffer::new(8);
        assert!(buffer.push(l3));
        assert!(buffer.push(l4.clone()));

        let snapshot = FlowEvidenceSnapshot {
            records: buffer.records(),
            counters: FlowEvidenceCounters {
                l3_packets: Some(3),
                l4_flows: Some(1),
                ..FlowEvidenceCounters::default()
            },
            freshness: EvidenceFreshness::Live,
            updated_at_ms: Some(2_200),
        };
        assert_eq!(snapshot.records.len(), 2);
        assert_eq!(snapshot.records[1], l4);
        assert_eq!(snapshot.counters.l4_bytes, None);
        assert!(snapshot.summary().contains("l4_bytes=unknown"));

        let json = serde_json::to_value(&snapshot).unwrap();
        assert_eq!(json["records"][0]["layer"], "l3_packet");
        assert_eq!(json["records"][1]["layer"], "l4_flow");
        assert_eq!(json["records"][0]["tuple"]["protocol"], "icmp");
        assert_eq!(json["records"][1]["tuple"]["protocol"], "tcp");
        assert_eq!(json["records"][1]["bytes"], Value::Null);
        assert_eq!(json["records"][1]["device_id"], "device-1");
        assert_eq!(json["records"][1]["identity_source"], "wireguard_peer");
        assert_eq!(json["records"][1]["confidence"], "confirmed");
        assert_eq!(json["counters"]["l4_bytes"], Value::Null);
        assert_eq!(json["counters"]["l4_flows"], 1);
        // L3/L4 evidence is not an application capture or decryption claim.
        let raw = serde_json::to_string(&snapshot).unwrap();
        assert!(!raw.contains("captured"));
        assert!(!raw.contains("inspected"));
        assert!(!raw.contains("decrypted"));
        assert!(!raw.contains("payload"));
        assert!(!raw.contains("\"http\""));
    }

    #[test]
    fn flow_class_taxonomy_covers_all_protocol_port_buckets_without_guessing() {
        let cases = [
            (
                IpVersion::Ipv4,
                IpProtocol::Tcp,
                Some(80),
                FlowClass::Ipv4Tcp80,
            ),
            (
                IpVersion::Ipv4,
                IpProtocol::Tcp,
                Some(443),
                FlowClass::Ipv4Tcp443,
            ),
            (
                IpVersion::Ipv4,
                IpProtocol::Tcp,
                Some(22),
                FlowClass::Ipv4TcpOther,
            ),
            (
                IpVersion::Ipv4,
                IpProtocol::Udp,
                Some(53),
                FlowClass::Ipv4Udp53,
            ),
            (
                IpVersion::Ipv4,
                IpProtocol::Udp,
                Some(443),
                FlowClass::Ipv4Udp443,
            ),
            (
                IpVersion::Ipv4,
                IpProtocol::Udp,
                Some(123),
                FlowClass::Ipv4UdpOther,
            ),
            (
                IpVersion::Ipv4,
                IpProtocol::Icmp,
                None,
                FlowClass::Ipv4Other,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Tcp,
                Some(80),
                FlowClass::Ipv6Tcp80,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Tcp,
                Some(443),
                FlowClass::Ipv6Tcp443,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Tcp,
                Some(8443),
                FlowClass::Ipv6TcpOther,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Udp,
                Some(53),
                FlowClass::Ipv6Udp53,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Udp,
                Some(443),
                FlowClass::Ipv6Udp443,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Udp,
                Some(5353),
                FlowClass::Ipv6UdpOther,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Icmpv6,
                None,
                FlowClass::Ipv6Icmpv6,
            ),
            (
                IpVersion::Ipv6,
                IpProtocol::Other { number: 47 },
                None,
                FlowClass::Ipv6Other,
            ),
        ];
        for (ip_version, protocol, destination_port, expected) in cases {
            let tuple = FlowTuple {
                ip_version,
                protocol,
                destination_port,
                ..FlowTuple::default()
            };
            assert_eq!(FlowClass::from_tuple(&tuple), Some(expected));
        }
        assert_eq!(FlowClass::ALL.len(), cases.len());
        for (index, class) in FlowClass::ALL.into_iter().enumerate() {
            assert_eq!(class.index(), index);
            let json = serde_json::to_value(class).unwrap();
            assert_eq!(json, class.as_str());
        }
        // Unproven port/version never invents a port-specific or family class.
        assert_eq!(
            FlowClass::from_tuple(&tcp_tuple(Some(50000), None)),
            Some(FlowClass::Ipv4Other)
        );
        assert_eq!(FlowClass::from_tuple(&FlowTuple::default()), None);
        assert_eq!(
            FlowClass::from_tuple(&FlowTuple {
                ip_version: IpVersion::Ipv4,
                protocol: IpProtocol::Unknown,
                ..FlowTuple::default()
            }),
            Some(FlowClass::Ipv4Other)
        );
        assert_eq!(
            FlowClass::from_tuple(&FlowTuple {
                ip_version: IpVersion::Ipv6,
                protocol: IpProtocol::Unknown,
                ..FlowTuple::default()
            }),
            Some(FlowClass::Ipv6Other)
        );
    }

    #[test]
    fn per_class_counters_default_to_unknown_and_serialize_as_aggregate_only() {
        let legacy: FlowEvidenceCounters =
            serde_json::from_value(serde_json::json!({"l3_packets": 3})).unwrap();
        assert!(legacy.per_class.is_empty());
        assert_eq!(legacy.l3_packets, Some(3));

        let mut counters = FlowEvidenceCounters::default();
        counters.per_class.insert(
            FlowClass::Ipv4Tcp80,
            FlowClassCounter {
                packets: Some(2),
                bytes: Some(120),
            },
        );
        let json = serde_json::to_value(&counters).unwrap();
        assert_eq!(json["per_class"]["ipv4_tcp_80"]["packets"], 2);
        assert_eq!(json["per_class"]["ipv4_tcp_80"]["bytes"], 120);
        assert_eq!(json["l3_packets"], Value::Null);
        let raw = serde_json::to_string(&counters).unwrap();
        assert!(!raw.contains("source_ip"));
        assert!(!raw.contains("destination_port"));
        assert!(!raw.contains("payload"));
    }
}
