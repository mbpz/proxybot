//! Payload-free L3/L4 evidence collector for packets entering the macOS
//! Wi-Fi-only Gateway TUN path (MIN-86 / ADR-0022 WP2a).
//!
//! This module is deliberately independent of pcap/BPF, root privilege and the
//! sing-box process. A privileged supervisor can pass the raw IP layer bytes
//! from the TUN capture source into [`TunFlowCollector::ingest`]. The collector
//! proves only what it directly observed. It never records payload bytes and
//! never turns an observation into a `Forwarded` or `Relayed` claim.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use proxybot_core::{
    Confidence, DeviceTransport, EvidenceFreshness, EvidenceLayer, FlowClass, FlowClassCounter,
    FlowDirection, FlowEvidenceBuffer, FlowEvidenceCounters, FlowEvidenceSnapshot, FlowOutcome,
    FlowRecord, FlowTuple, IdentitySource, IpProtocol, IpVersion,
};

/// Hard upper bound for a supervisor-owned in-memory flow table. Callers may
/// request a smaller capacity, but cannot accidentally turn raw-packet input
/// into an unbounded endpoint-memory store.
pub const MAX_TUN_FLOW_RECORDS: usize = 1_024;

/// Metadata supplied by the capture source for one observed IP packet.
///
/// Direction and identity are supplied, never inferred from addresses here.
/// Missing identity stays missing. A TUN source-IP inference may populate all
/// three identity fields after its own scoped registry lookup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunPacketContext {
    pub timestamp_ms: i64,
    pub direction: FlowDirection,
    pub device_id: Option<String>,
    pub identity_source: Option<IdentitySource>,
    pub confidence: Option<Confidence>,
}

impl TunPacketContext {
    pub fn observed(timestamp_ms: i64, direction: FlowDirection) -> Self {
        Self {
            timestamp_ms,
            direction,
            device_id: None,
            identity_source: None,
            confidence: None,
        }
    }

    pub fn with_device(
        mut self,
        device_id: impl Into<String>,
        identity_source: IdentitySource,
        confidence: Confidence,
    ) -> Self {
        self.device_id = Some(device_id.into());
        self.identity_source = Some(identity_source);
        self.confidence = Some(confidence);
        self
    }
}

/// Result of ingesting one buffer. `retained` is false when the configured
/// record capacity is zero; cumulative packet counters still advance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TunIngestOutcome {
    RejectedIp,
    L3Packet { retained: bool },
    L4Flow { retained: bool },
}

/// Lifetime counters for the kernel. Valid L3 totals include packets that also
/// prove L4. Malformed transport counts a valid IP packet whose TCP/UDP header
/// could not prove ports; that packet remains an L3 record. Eviction/unretained
/// counters never rewrite the cumulative packet totals.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TunCollectorStats {
    /// All ingest calls, including rejected or empty IP input.
    pub observed_packets: u64,
    /// Sum of validated IPv4 total lengths / IPv6 payload lengths; trailing
    /// capture padding and rejected IP declarations never contribute.
    pub observed_bytes: u64,
    pub valid_l3_packets: u64,
    pub rejected_ip_packets: u64,
    pub malformed_transport_packets: u64,
    pub incomplete_extension_packets: u64,
    pub malformed_extension_packets: u64,
    pub fragmented_packets: u64,
    pub evicted_records: u64,
    pub unretained_records: u64,
}

#[derive(Debug, Clone)]
struct ParsedPacket {
    tuple: FlowTuple,
    layer: EvidenceLayer,
    wire_bytes: u64,
    malformed_transport: bool,
    incomplete_extension: bool,
    malformed_extension: bool,
    fragmented: bool,
}

/// Bounded, payload-free aggregator for raw IP packets observed at the TUN
/// ingress. Records are keyed by layer, proven tuple, direction and supplied
/// identity. Outbound and return packets therefore remain two directional
/// records; each one aggregates its own packet/byte totals.
#[derive(Debug, Clone)]
pub struct TunFlowCollector {
    capacity: usize,
    records: FlowEvidenceBuffer,
    stats: TunCollectorStats,
    have_valid_packet: bool,
    l3_packets: u64,
    l3_bytes: u64,
    l4_packets: u64,
    l4_bytes: u64,
    class_packets: [u64; FlowClass::ALL.len()],
    class_bytes: [u64; FlowClass::ALL.len()],
    freshness: EvidenceFreshness,
    updated_at_ms: Option<i64>,
}

impl TunFlowCollector {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.min(MAX_TUN_FLOW_RECORDS);
        Self {
            capacity,
            records: FlowEvidenceBuffer::new(capacity),
            stats: TunCollectorStats::default(),
            have_valid_packet: false,
            l3_packets: 0,
            l3_bytes: 0,
            l4_packets: 0,
            l4_bytes: 0,
            class_packets: [0; FlowClass::ALL.len()],
            class_bytes: [0; FlowClass::ALL.len()],
            freshness: EvidenceFreshness::Unknown,
            updated_at_ms: None,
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

    pub fn stats(&self) -> &TunCollectorStats {
        &self.stats
    }

    /// Ingest one raw IP packet. `packet` must begin at the IPv4 or IPv6
    /// header, after any capture link-layer header. Trailing link padding is
    /// ignored because only the IP header's validated declared length is
    /// counted. Rejected IP packets increment `observed_packets` but cannot
    /// contribute an untrusted byte count.
    pub fn ingest(&mut self, packet: &[u8], context: &TunPacketContext) -> TunIngestOutcome {
        self.ingest_with_wire_len(packet, packet.len(), context)
    }

    /// Ingest an IP packet whose captured prefix may be shorter than the
    /// declared on-wire packet (for example a bounded pcap snaplen that only
    /// copies L3/L4 headers). `wire_len` is the full network-layer length
    /// measured at capture time, excluding any link-layer header. The IP
    /// declaration must not exceed `wire_len`, and the captured prefix must
    /// contain the complete IP/extension/transport header needed to prove a
    /// tuple. Byte totals always use the validated IP declared length, never
    /// `wire_len` blindly.
    pub fn ingest_captured(
        &mut self,
        packet: &[u8],
        wire_len: usize,
        context: &TunPacketContext,
    ) -> TunIngestOutcome {
        self.ingest_with_wire_len(packet, wire_len, context)
    }

    fn ingest_with_wire_len(
        &mut self,
        packet: &[u8],
        wire_len: usize,
        context: &TunPacketContext,
    ) -> TunIngestOutcome {
        self.stats.observed_packets = self.stats.observed_packets.saturating_add(1);
        self.freshness = EvidenceFreshness::Live;
        self.updated_at_ms = Some(match self.updated_at_ms {
            Some(current) => current.max(context.timestamp_ms),
            None => context.timestamp_ms,
        });

        let Some(parsed) = parse_ip_packet(packet, wire_len) else {
            self.stats.rejected_ip_packets = self.stats.rejected_ip_packets.saturating_add(1);
            return TunIngestOutcome::RejectedIp;
        };

        self.have_valid_packet = true;
        self.stats.valid_l3_packets = self.stats.valid_l3_packets.saturating_add(1);
        self.stats.observed_bytes = self.stats.observed_bytes.saturating_add(parsed.wire_bytes);
        if parsed.malformed_transport {
            self.stats.malformed_transport_packets =
                self.stats.malformed_transport_packets.saturating_add(1);
        }
        if parsed.incomplete_extension {
            self.stats.incomplete_extension_packets =
                self.stats.incomplete_extension_packets.saturating_add(1);
        }
        if parsed.malformed_extension {
            self.stats.malformed_extension_packets =
                self.stats.malformed_extension_packets.saturating_add(1);
        }
        if parsed.fragmented {
            self.stats.fragmented_packets = self.stats.fragmented_packets.saturating_add(1);
        }
        self.l3_packets = self.l3_packets.saturating_add(1);
        self.l3_bytes = self.l3_bytes.saturating_add(parsed.wire_bytes);
        if let Some(class) = FlowClass::from_tuple(&parsed.tuple) {
            let index = class.index();
            self.class_packets[index] = self.class_packets[index].saturating_add(1);
            self.class_bytes[index] = self.class_bytes[index].saturating_add(parsed.wire_bytes);
        }
        if parsed.layer == EvidenceLayer::L4Flow {
            self.l4_packets = self.l4_packets.saturating_add(1);
            self.l4_bytes = self.l4_bytes.saturating_add(parsed.wire_bytes);
        }

        // Aggregate in place. This path may run for every packet entering the
        // TUN, so it must neither clone the bounded table nor allocate a new
        // record merely to update an existing flow.
        let existing = self
            .records
            .iter_mut()
            .enumerate()
            .find_map(|(index, record)| {
                if same_aggregate_key(record, parsed.layer, &parsed.tuple, context) {
                    update_record(record, parsed.wire_bytes, context.timestamp_ms);
                    Some(index)
                } else {
                    None
                }
            });
        let retained = if self.capacity > 0 {
            if let Some(index) = existing {
                let promoted = self.records.promote(index);
                debug_assert!(promoted, "existing record index must remain valid");
            } else {
                if self.records.len() >= self.capacity && self.records.pop_oldest().is_some() {
                    self.stats.evicted_records = self.stats.evicted_records.saturating_add(1);
                }
                let pushed = self.records.push(new_record(&parsed, context));
                debug_assert!(pushed, "capacity was checked before insertion");
            }
            true
        } else {
            self.stats.unretained_records = self.stats.unretained_records.saturating_add(1);
            false
        };

        match parsed.layer {
            EvidenceLayer::L4Flow => TunIngestOutcome::L4Flow { retained },
            EvidenceLayer::L3Packet | EvidenceLayer::Unknown => {
                TunIngestOutcome::L3Packet { retained }
            }
        }
    }

    /// The capture source is running. This is useful before the first packet
    /// arrives so status can distinguish a live idle collector from one whose
    /// runtime is unavailable. It does not fabricate record/counter zeros.
    pub fn mark_live(&mut self) {
        self.freshness = EvidenceFreshness::Live;
    }

    /// Stop/failure with the last observation retained for diagnosis.
    pub fn mark_stale(&mut self) {
        self.freshness = EvidenceFreshness::Stale;
    }

    /// Collector is no longer available. Evidence is cleared and counters
    /// return to unknown; lifetime source/stats counters remain available for
    /// diagnostics but are not published as flow evidence.
    pub fn mark_unavailable(&mut self) {
        self.records.clear();
        self.have_valid_packet = false;
        self.l3_packets = 0;
        self.l3_bytes = 0;
        self.l4_packets = 0;
        self.l4_bytes = 0;
        self.class_packets = [0; FlowClass::ALL.len()];
        self.class_bytes = [0; FlowClass::ALL.len()];
        self.freshness = EvidenceFreshness::Unavailable;
        self.updated_at_ms = None;
    }

    /// Read-only snapshot. `l4_flows` is the number of retained L4 directional
    /// records, not a cumulative open-flow count. Packet/byte counters remain
    /// cumulative even after a record is evicted.
    pub fn snapshot(&self) -> FlowEvidenceSnapshot {
        FlowEvidenceSnapshot {
            records: self.records.records(),
            counters: self.aggregate_counters(),
            freshness: self.freshness,
            updated_at_ms: self.updated_at_ms,
        }
    }

    /// Aggregate-only form suitable for periodic daemon status persistence.
    /// It preserves freshness and cumulative counters but contains no endpoint
    /// tuples, ports or device ids. Full records remain in bounded process
    /// memory and require an explicit IPC/privacy decision before exposure.
    pub fn aggregate_snapshot(&self) -> FlowEvidenceSnapshot {
        FlowEvidenceSnapshot {
            records: Vec::new(),
            counters: self.aggregate_counters(),
            freshness: self.freshness,
            updated_at_ms: self.updated_at_ms,
        }
    }

    fn aggregate_counters(&self) -> FlowEvidenceCounters {
        let l4_flows = self
            .records
            .iter()
            .filter(|record| record.layer == EvidenceLayer::L4Flow)
            .count() as u64;
        if self.have_valid_packet {
            let per_class: BTreeMap<FlowClass, FlowClassCounter> = FlowClass::ALL
                .into_iter()
                .map(|class| {
                    let index = class.index();
                    (
                        class,
                        FlowClassCounter {
                            packets: Some(self.class_packets[index]),
                            bytes: Some(self.class_bytes[index]),
                        },
                    )
                })
                .collect();
            FlowEvidenceCounters {
                l3_packets: Some(self.l3_packets),
                l3_bytes: Some(self.l3_bytes),
                l4_flows: Some(l4_flows),
                l4_packets: Some(self.l4_packets),
                l4_bytes: Some(self.l4_bytes),
                per_class,
            }
        } else {
            FlowEvidenceCounters::default()
        }
    }
}

fn new_record(parsed: &ParsedPacket, context: &TunPacketContext) -> FlowRecord {
    FlowRecord {
        layer: parsed.layer,
        backend: Some(DeviceTransport::SingBox),
        device_id: context.device_id.clone(),
        identity_source: context.identity_source,
        confidence: context.confidence,
        tuple: parsed.tuple.clone(),
        direction: context.direction,
        // Ingress observation proves that the packet reached the collector.
        // It does not prove that sing-box later forwarded or rejected it.
        outcome: FlowOutcome::Unknown,
        packets: Some(1),
        bytes: Some(parsed.wire_bytes),
        started_at_ms: Some(context.timestamp_ms),
        last_seen_at_ms: Some(context.timestamp_ms),
    }
}

fn update_record(record: &mut FlowRecord, wire_bytes: u64, timestamp_ms: i64) {
    record.packets = Some(record.packets.unwrap_or(0).saturating_add(1));
    record.bytes = Some(record.bytes.unwrap_or(0).saturating_add(wire_bytes));
    record.started_at_ms = Some(
        record
            .started_at_ms
            .map_or(timestamp_ms, |current| current.min(timestamp_ms)),
    );
    record.last_seen_at_ms = Some(
        record
            .last_seen_at_ms
            .map_or(timestamp_ms, |current| current.max(timestamp_ms)),
    );
}

fn same_aggregate_key(
    record: &FlowRecord,
    layer: EvidenceLayer,
    tuple: &FlowTuple,
    context: &TunPacketContext,
) -> bool {
    record.layer == layer
        && record.backend == Some(DeviceTransport::SingBox)
        && record.device_id == context.device_id
        && record.identity_source == context.identity_source
        && record.confidence == context.confidence
        && record.tuple == *tuple
        && record.direction == context.direction
        && record.outcome == FlowOutcome::Unknown
}

fn parse_ip_packet(packet: &[u8], wire_len: usize) -> Option<ParsedPacket> {
    match packet.first()? >> 4 {
        4 => parse_ipv4(packet, wire_len),
        6 => parse_ipv6(packet, wire_len),
        _ => None,
    }
}

fn parse_ipv4(packet: &[u8], wire_len: usize) -> Option<ParsedPacket> {
    if packet.len() < 20 {
        return None;
    }
    let header_len = usize::from(packet[0] & 0x0f).checked_mul(4)?;
    let total_len = usize::from(u16::from_be_bytes([packet[2], packet[3]]));
    if header_len < 20
        || total_len < header_len
        || total_len > wire_len
        || header_len > packet.len()
    {
        return None;
    }
    let captured_end = total_len.min(packet.len());
    let packet = &packet[..captured_end];
    let protocol = IpProtocol::from_number(packet[9]);
    let source_ip = IpAddr::V4(Ipv4Addr::new(
        packet[12], packet[13], packet[14], packet[15],
    ));
    let destination_ip = IpAddr::V4(Ipv4Addr::new(
        packet[16], packet[17], packet[18], packet[19],
    ));
    let fragment = u16::from_be_bytes([packet[6], packet[7]]);
    let malformed_flags = fragment & 0x8000 != 0;
    let fragmented = fragment & 0x3fff != 0;
    let mut tuple = FlowTuple {
        ip_version: IpVersion::Ipv4,
        protocol,
        source_ip: Some(source_ip),
        source_port: None,
        destination_ip: Some(destination_ip),
        destination_port: None,
    };

    let mut layer = EvidenceLayer::L3Packet;
    let mut malformed_transport = false;
    if matches!(protocol, IpProtocol::Tcp | IpProtocol::Udp) && !fragmented && !malformed_flags {
        let payload = &packet[header_len..];
        let declared_payload_len = total_len - header_len;
        if let Some((source_port, destination_port)) =
            transport_ports(payload, declared_payload_len, protocol)
        {
            tuple.source_port = Some(source_port);
            tuple.destination_port = Some(destination_port);
            layer = EvidenceLayer::L4Flow;
        } else {
            malformed_transport = true;
        }
    }

    Some(ParsedPacket {
        tuple,
        layer,
        wire_bytes: total_len as u64,
        malformed_transport,
        incomplete_extension: false,
        malformed_extension: false,
        fragmented,
    })
}

fn parse_ipv6(packet: &[u8], wire_len: usize) -> Option<ParsedPacket> {
    if packet.len() < 40 {
        return None;
    }
    let payload_len = usize::from(u16::from_be_bytes([packet[4], packet[5]]));
    // Payload length zero can describe an empty IPv6 packet. With a
    // Hop-by-Hop Next Header it can also be the Jumbo Payload encoding, whose
    // real length requires option parsing; reject that unsupported form rather
    // than guessing a length from the capture buffer.
    if payload_len == 0 && packet[6] == 0 {
        return None;
    }
    let total_len = 40usize.checked_add(payload_len)?;
    if total_len > wire_len {
        return None;
    }
    let captured_end = total_len.min(packet.len());
    let packet = &packet[..captured_end];
    let source_ip = IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&packet[8..24]).ok()?));
    let destination_ip = IpAddr::V6(Ipv6Addr::from(<[u8; 16]>::try_from(&packet[24..40]).ok()?));

    let mut next_header = packet[6];
    let mut offset = 40usize;
    let mut fragmented = false;
    let mut malformed_extension = false;
    let mut incomplete_extension = false;
    let mut extension_limit_reached = true;

    for _ in 0..32 {
        match next_header {
            0 | 43 | 60 => {
                let Some(header) = packet.get(offset..offset.saturating_add(2)) else {
                    malformed_extension = true;
                    break;
                };
                let extension_len = (usize::from(header[1]) + 1).saturating_mul(8);
                let Some(end) = offset.checked_add(extension_len) else {
                    malformed_extension = true;
                    break;
                };
                if extension_len < 8 || end > packet.len() {
                    malformed_extension = true;
                    break;
                }
                next_header = header[0];
                offset = end;
            }
            44 => {
                let Some(header) = packet.get(offset..offset.saturating_add(8)) else {
                    malformed_extension = true;
                    break;
                };
                fragmented = true;
                let fragment = u16::from_be_bytes([header[2], header[3]]);
                let non_initial = fragment & 0xfff8 != 0;
                next_header = header[0];
                offset += 8;
                if non_initial && is_extension_header(next_header) {
                    incomplete_extension = true;
                    break;
                }
            }
            51 => {
                let Some(header) = packet.get(offset..offset.saturating_add(2)) else {
                    malformed_extension = true;
                    break;
                };
                // RFC 4302: Payload Len counts 32-bit words minus two. Zero
                // would describe an illegal 8-byte AH header below the
                // mandatory 12-byte minimum.
                if header[1] == 0 {
                    malformed_extension = true;
                    break;
                }
                let extension_len = (usize::from(header[1]) + 2).saturating_mul(4);
                let Some(end) = offset.checked_add(extension_len) else {
                    malformed_extension = true;
                    break;
                };
                if extension_len < 12 || end > packet.len() {
                    malformed_extension = true;
                    break;
                }
                next_header = header[0];
                offset = end;
            }
            _ => {
                extension_limit_reached = false;
                break;
            }
        }
    }

    let protocol = if malformed_extension || incomplete_extension || extension_limit_reached {
        IpProtocol::Unknown
    } else {
        IpProtocol::from_number(next_header)
    };
    let mut tuple = FlowTuple {
        ip_version: IpVersion::Ipv6,
        protocol,
        source_ip: Some(source_ip),
        source_port: None,
        destination_ip: Some(destination_ip),
        destination_port: None,
    };

    let mut layer = EvidenceLayer::L3Packet;
    let mut malformed_transport = false;
    if matches!(protocol, IpProtocol::Tcp | IpProtocol::Udp) && !fragmented {
        let declared_payload_len = total_len.saturating_sub(offset);
        if let Some(payload) = packet.get(offset..) {
            if let Some((source_port, destination_port)) =
                transport_ports(payload, declared_payload_len, protocol)
            {
                tuple.source_port = Some(source_port);
                tuple.destination_port = Some(destination_port);
                layer = EvidenceLayer::L4Flow;
            } else {
                malformed_transport = true;
            }
        } else {
            malformed_transport = true;
        }
    }

    Some(ParsedPacket {
        tuple,
        layer,
        wire_bytes: total_len as u64,
        malformed_transport,
        incomplete_extension,
        malformed_extension,
        fragmented,
    })
}

fn is_extension_header(number: u8) -> bool {
    matches!(number, 0 | 43 | 44 | 51 | 60)
}

fn transport_ports(
    payload: &[u8],
    declared_len: usize,
    protocol: IpProtocol,
) -> Option<(u16, u16)> {
    match protocol {
        IpProtocol::Tcp => {
            if payload.len() < 20 {
                return None;
            }
            let header_len = usize::from(payload[12] >> 4) * 4;
            if header_len < 20 || header_len > declared_len {
                return None;
            }
        }
        IpProtocol::Udp => {
            if payload.len() < 8 {
                return None;
            }
            let datagram_len = usize::from(u16::from_be_bytes([payload[4], payload[5]]));
            if datagram_len < 8 || datagram_len > declared_len {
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

#[cfg(test)]
mod tests {
    use super::*;
    use proxybot_core::TupleKind;

    fn ipv4_tcp(source: [u8; 4], destination: [u8; 4], sport: u16, dport: u16) -> Vec<u8> {
        let mut packet = vec![0u8; 44];
        packet[0] = 0x45;
        packet[2..4].copy_from_slice(&44u16.to_be_bytes());
        packet[8] = 64;
        packet[9] = 6;
        packet[12..16].copy_from_slice(&source);
        packet[16..20].copy_from_slice(&destination);
        packet[20..22].copy_from_slice(&sport.to_be_bytes());
        packet[22..24].copy_from_slice(&dport.to_be_bytes());
        packet[32] = 0x50;
        packet
    }

    fn ipv4_udp(source: [u8; 4], destination: [u8; 4], sport: u16, dport: u16) -> Vec<u8> {
        let mut packet = vec![0u8; 32];
        packet[0] = 0x45;
        packet[2..4].copy_from_slice(&32u16.to_be_bytes());
        packet[8] = 64;
        packet[9] = 17;
        packet[12..16].copy_from_slice(&source);
        packet[16..20].copy_from_slice(&destination);
        packet[20..22].copy_from_slice(&sport.to_be_bytes());
        packet[22..24].copy_from_slice(&dport.to_be_bytes());
        packet[24..26].copy_from_slice(&12u16.to_be_bytes());
        packet
    }

    fn ipv6_udp(next_header: u8, prefix: &[u8], sport: u16, dport: u16) -> Vec<u8> {
        let mut packet = vec![0u8; 40 + prefix.len() + 8];
        packet[0] = 0x60;
        packet[4..6].copy_from_slice(&((prefix.len() + 8) as u16).to_be_bytes());
        packet[6] = next_header;
        packet[7] = 64;
        packet[8..24].fill(0x11);
        packet[24..40].fill(0x22);
        packet[40..40 + prefix.len()].copy_from_slice(prefix);
        let udp = 40 + prefix.len();
        packet[udp..udp + 2].copy_from_slice(&sport.to_be_bytes());
        packet[udp + 2..udp + 4].copy_from_slice(&dport.to_be_bytes());
        packet[udp + 4..udp + 6].copy_from_slice(&8u16.to_be_bytes());
        packet
    }

    fn context(ts: i64, direction: FlowDirection) -> TunPacketContext {
        TunPacketContext::observed(ts, direction)
    }

    fn assert_class_totals_match_l3(snapshot: &FlowEvidenceSnapshot) {
        let packets: u64 = snapshot
            .counters
            .per_class
            .values()
            .map(|counter| counter.packets.unwrap_or(0))
            .sum();
        let bytes: u64 = snapshot
            .counters
            .per_class
            .values()
            .map(|counter| counter.bytes.unwrap_or(0))
            .sum();
        assert_eq!(Some(packets), snapshot.counters.l3_packets);
        assert_eq!(Some(bytes), snapshot.counters.l3_bytes);
    }

    #[test]
    fn observes_ipv4_tcp_other_ports_and_aggregates_both_directions() {
        let mut collector = TunFlowCollector::new(8);
        let outbound = ipv4_tcp([10, 255, 0, 2], [93, 184, 216, 34], 40_000, 8443);
        assert_eq!(
            collector.ingest(&outbound, &context(1_000, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );
        assert_eq!(
            collector.ingest(&outbound, &context(1_100, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );
        let inbound = ipv4_tcp([93, 184, 216, 34], [10, 255, 0, 2], 8443, 40_000);
        assert_eq!(
            collector.ingest(&inbound, &context(1_200, FlowDirection::RemoteToDevice)),
            TunIngestOutcome::L4Flow { retained: true }
        );

        let snapshot = collector.snapshot();
        assert_eq!(snapshot.freshness, EvidenceFreshness::Live);
        assert_eq!(snapshot.records.len(), 2);
        assert_eq!(snapshot.records[0].tuple.destination_port, Some(8443));
        assert_eq!(snapshot.records[0].direction, FlowDirection::DeviceToRemote);
        assert_eq!(snapshot.records[0].packets, Some(2));
        assert_eq!(snapshot.records[0].bytes, Some(88));
        assert_eq!(snapshot.records[0].started_at_ms, Some(1_000));
        assert_eq!(snapshot.records[0].last_seen_at_ms, Some(1_100));
        assert_eq!(snapshot.records[0].outcome, FlowOutcome::Unknown);
        assert_eq!(snapshot.records[1].tuple.destination_port, Some(40_000));
        assert_eq!(snapshot.records[1].direction, FlowDirection::RemoteToDevice);
        assert_eq!(snapshot.counters.l3_packets, Some(3));
        assert_eq!(snapshot.counters.l4_packets, Some(3));
        assert_eq!(snapshot.counters.l4_flows, Some(2));
        assert_eq!(snapshot.counters.l4_bytes, Some(132));
    }

    #[test]
    fn udp_dns_quic_icmp_and_other_ip_protocol_keep_honest_layer() {
        let mut collector = TunFlowCollector::new(8);
        let dns = ipv4_udp([10, 255, 0, 2], [192, 0, 2, 53], 53_001, 53);
        let quic = ipv4_udp([10, 255, 0, 2], [192, 0, 2, 1], 53_002, 443);
        assert_eq!(
            collector.ingest(&dns, &context(1, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );
        assert_eq!(
            collector.ingest(&quic, &context(2, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );

        let mut icmp = vec![0u8; 28];
        icmp[0] = 0x45;
        icmp[2..4].copy_from_slice(&28u16.to_be_bytes());
        icmp[9] = 1;
        icmp[12..16].copy_from_slice(&[10, 255, 0, 2]);
        icmp[16..20].copy_from_slice(&[198, 51, 100, 7]);
        assert_eq!(
            collector.ingest(&icmp, &context(3, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );

        let mut gre = icmp.clone();
        gre[9] = 47;
        assert_eq!(
            collector.ingest(&gre, &context(4, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let snapshot = collector.snapshot();
        assert_eq!(snapshot.records.len(), 4);
        assert_eq!(snapshot.records[0].layer, EvidenceLayer::L4Flow);
        assert_eq!(snapshot.records[0].tuple.destination_port, Some(53));
        assert_eq!(snapshot.records[1].tuple.destination_port, Some(443));
        assert_eq!(snapshot.records[2].layer, EvidenceLayer::L3Packet);
        assert_eq!(snapshot.records[2].tuple.protocol, IpProtocol::Icmp);
        assert_eq!(snapshot.records[2].tuple.kind(), TupleKind::ThreeTuple);
        assert_eq!(
            snapshot.records[3].tuple.protocol,
            IpProtocol::Other { number: 47 }
        );
        assert_eq!(snapshot.counters.l3_packets, Some(4));
        assert_eq!(snapshot.counters.l4_packets, Some(2));
        assert_eq!(snapshot.counters.l4_flows, Some(2));
    }

    #[test]
    fn ipv6_hbh_udp_proves_l4_but_fragment_and_malformed_extensions_do_not() {
        let mut collector = TunFlowCollector::new(8);
        let mut hbh = vec![0u8; 8];
        hbh[0] = 17;
        hbh[1] = 0;
        let valid = ipv6_udp(0, &hbh, 53_010, 53);
        assert_eq!(
            collector.ingest(&valid, &context(10, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );

        let mut fragment = vec![0u8; 8];
        fragment[0] = 17;
        let fragmented = ipv6_udp(44, &fragment, 53_011, 443);
        assert_eq!(
            collector.ingest(&fragmented, &context(11, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );

        let mut illegal_ah = vec![0u8; 8];
        illegal_ah[0] = 17;
        illegal_ah[1] = 0;
        let malformed = ipv6_udp(51, &illegal_ah, 53_012, 443);
        assert_eq!(
            collector.ingest(&malformed, &context(12, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let snapshot = collector.snapshot();
        assert_eq!(snapshot.records[0].tuple.kind(), TupleKind::FiveTuple);
        assert_eq!(snapshot.records[0].tuple.destination_port, Some(53));
        assert_eq!(snapshot.records[1].tuple.protocol, IpProtocol::Udp);
        assert_eq!(snapshot.records[1].tuple.kind(), TupleKind::Unknown);
        assert_eq!(snapshot.records[2].tuple.protocol, IpProtocol::Unknown);
        assert_eq!(snapshot.records[2].tuple.kind(), TupleKind::Unknown);
        assert_eq!(collector.stats().incomplete_extension_packets, 0);
        assert_eq!(collector.stats().malformed_extension_packets, 1);
        assert_eq!(collector.stats().fragmented_packets, 1);
        assert_eq!(collector.stats().malformed_transport_packets, 0);
        assert_eq!(snapshot.counters.l3_packets, Some(3));
        assert_eq!(snapshot.counters.l4_packets, Some(1));
        assert_class_totals_match_l3(&snapshot);
        assert_eq!(
            snapshot.counters.per_class[&FlowClass::Ipv6Other].packets,
            Some(2),
            "fragment with unknown ports and malformed AH both count as ipv6_other"
        );
    }

    #[test]
    fn empty_ipv6_no_next_header_stays_l3_while_jumbogram_encoding_is_rejected() {
        let mut collector = TunFlowCollector::new(4);
        let mut empty = vec![0u8; 40];
        empty[0] = 0x60;
        empty[6] = 59;
        empty[7] = 64;
        empty[8..24].fill(0x11);
        empty[24..40].fill(0x22);
        assert_eq!(
            collector.ingest(&empty, &context(30, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let snapshot = collector.snapshot();
        assert_eq!(
            snapshot.records[0].tuple.protocol,
            IpProtocol::Other { number: 59 }
        );
        assert_eq!(snapshot.records[0].bytes, Some(40));

        // Payload Length 0 with Hop-by-Hop is the jumbogram encoding. Its
        // actual length is not proven by the capture buffer alone.
        let mut jumbogram_encoding = empty;
        jumbogram_encoding[6] = 0;
        assert_eq!(
            collector.ingest(
                &jumbogram_encoding,
                &context(31, FlowDirection::DeviceToRemote)
            ),
            TunIngestOutcome::RejectedIp
        );
    }

    #[test]
    fn ipv4_fragments_remain_l3_without_forging_ports() {
        let mut collector = TunFlowCollector::new(4);
        let mut fragment = ipv4_udp([198, 51, 100, 1], [10, 255, 0, 2], 8443, 40_000);
        fragment[6..8].copy_from_slice(&0x2000u16.to_be_bytes());
        assert_eq!(
            collector.ingest(&fragment, &context(40, FlowDirection::RemoteToDevice)),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let record = &collector.snapshot().records[0];
        assert_eq!(record.layer, EvidenceLayer::L3Packet);
        assert_eq!(record.tuple.protocol, IpProtocol::Udp);
        assert_eq!(record.tuple.kind(), TupleKind::Unknown);
        assert_eq!(collector.stats().fragmented_packets, 1);
        assert_eq!(collector.stats().malformed_transport_packets, 0);
        let snapshot = collector.snapshot();
        assert_class_totals_match_l3(&snapshot);
        assert_eq!(
            snapshot.counters.per_class[&FlowClass::Ipv4Other].packets,
            Some(1)
        );
    }

    #[test]
    fn truncated_or_inconsistent_ip_and_transport_lengths_never_forge_l4() {
        let mut collector = TunFlowCollector::new(8);
        let valid = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);

        assert_eq!(
            collector.ingest(&valid[..24], &context(20, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::RejectedIp
        );
        let mut short_tcp = valid.clone();
        short_tcp[2..4].copy_from_slice(&28u16.to_be_bytes());
        assert_eq!(
            collector.ingest(
                &short_tcp[..28],
                &context(21, FlowDirection::DeviceToRemote)
            ),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let mut bad_offset = valid.clone();
        bad_offset[32] = 0x00;
        assert_eq!(
            collector.ingest(&bad_offset, &context(22, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let mut bad_udp = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        bad_udp[24..26].copy_from_slice(&99u16.to_be_bytes());
        assert_eq!(
            collector.ingest(&bad_udp, &context(23, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );

        let snapshot = collector.snapshot();
        assert_eq!(snapshot.counters.l4_packets, Some(0));
        assert_eq!(snapshot.counters.l4_bytes, Some(0));
        assert_eq!(snapshot.counters.l4_flows, Some(0));
        assert_eq!(snapshot.counters.l3_packets, Some(3));
        assert!(snapshot.records.iter().all(|record| {
            record.layer == EvidenceLayer::L3Packet
                && record.tuple.source_port.is_none()
                && record.tuple.destination_port.is_none()
        }));
        assert_eq!(collector.stats().rejected_ip_packets, 1);
        assert_eq!(collector.stats().malformed_transport_packets, 3);
    }

    #[test]
    fn bounded_capture_prefix_uses_declared_wire_length_for_l3_l4() {
        let mut collector = TunFlowCollector::new(8);

        // A snaplen capture can hold only the IPv4/TCP header prefix while the
        // full packet declared 1400 bytes on the wire. The proven L4 tuple and
        // declared size are preserved without needing payload bytes.
        let mut tcp = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        tcp[2..4].copy_from_slice(&1400u16.to_be_bytes());
        assert_eq!(
            collector.ingest_captured(&tcp, 1400, &context(30, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );

        let mut udp = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        udp[2..4].copy_from_slice(&220u16.to_be_bytes());
        udp[24..26].copy_from_slice(&200u16.to_be_bytes());
        assert_eq!(
            collector.ingest_captured(&udp[..28], 220, &context(31, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );

        // A capture-side wire length shorter than the IP declaration is not a
        // trustworthy observation and is rejected rather than partially kept.
        assert_eq!(
            collector.ingest_captured(&tcp, 1399, &context(32, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::RejectedIp
        );
        // A prefix that does not even contain the complete TCP header stays L3
        // with no invented ports.
        assert_eq!(
            collector.ingest_captured(
                &tcp[..24],
                1400,
                &context(33, FlowDirection::DeviceToRemote)
            ),
            TunIngestOutcome::L3Packet { retained: true }
        );

        let snapshot = collector.snapshot();
        assert_eq!(snapshot.counters.l3_packets, Some(3));
        assert_eq!(snapshot.counters.l3_bytes, Some(3020));
        assert_eq!(snapshot.counters.l4_packets, Some(2));
        assert_eq!(snapshot.counters.l4_bytes, Some(1620));
        assert_eq!(snapshot.counters.l4_flows, Some(2));
        assert_eq!(snapshot.records[0].layer, EvidenceLayer::L4Flow);
        assert_eq!(snapshot.records[0].bytes, Some(1400));
        assert_eq!(snapshot.records[0].tuple.destination_port, Some(443));
        assert_eq!(snapshot.records[1].layer, EvidenceLayer::L4Flow);
        assert_eq!(snapshot.records[1].bytes, Some(220));
        assert_eq!(snapshot.records[2].layer, EvidenceLayer::L3Packet);
        assert_eq!(snapshot.records[2].tuple.source_port, None);
        assert_eq!(snapshot.records[2].tuple.destination_port, None);
        assert_eq!(collector.stats().observed_packets, 4);
        assert_eq!(collector.stats().rejected_ip_packets, 1);
        assert_eq!(collector.stats().malformed_transport_packets, 1);
    }

    #[test]
    fn bounded_capture_prefix_handles_truncated_ipv6_and_rejects_bad_declarations() {
        let mut collector = TunFlowCollector::new(4);
        let mut v6 = ipv6_udp(17, &[], 40_000, 53);
        v6[4..6].copy_from_slice(&200u16.to_be_bytes());
        assert_eq!(
            collector.ingest_captured(&v6, 240, &context(40, FlowDirection::RemoteToDevice)),
            TunIngestOutcome::L4Flow { retained: true }
        );
        assert_eq!(
            collector.ingest_captured(&v6, 239, &context(41, FlowDirection::RemoteToDevice)),
            TunIngestOutcome::RejectedIp
        );
        // Truncated IPv6 UDP header (4 captured bytes) is L3 only.
        assert_eq!(
            collector.ingest_captured(&v6[..44], 240, &context(42, FlowDirection::RemoteToDevice)),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let snapshot = collector.snapshot();
        assert_eq!(snapshot.counters.l3_packets, Some(2));
        assert_eq!(snapshot.counters.l3_bytes, Some(480));
        assert_eq!(snapshot.counters.l4_packets, Some(1));
        assert_eq!(snapshot.counters.l4_flows, Some(1));
        assert_eq!(snapshot.records[0].bytes, Some(240));
        assert_eq!(snapshot.records[0].tuple.destination_port, Some(53));
        assert_eq!(snapshot.records[1].layer, EvidenceLayer::L3Packet);
        assert_eq!(collector.stats().rejected_ip_packets, 1);
        assert_eq!(collector.stats().malformed_transport_packets, 1);
    }

    #[test]
    fn reserved_ipv4_flag_never_promotes_transport_ports_to_l4() {
        let mut collector = TunFlowCollector::new(2);
        let mut reserved = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        reserved[6..8].copy_from_slice(&0x8000u16.to_be_bytes());

        assert_eq!(
            collector.ingest(&reserved, &context(1, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L3Packet { retained: true }
        );
        let snapshot = collector.snapshot();
        assert_eq!(snapshot.records[0].layer, EvidenceLayer::L3Packet);
        assert_eq!(snapshot.records[0].tuple.protocol, IpProtocol::Tcp);
        assert_eq!(snapshot.records[0].tuple.source_port, None);
        assert_eq!(snapshot.records[0].tuple.destination_port, None);
        assert_eq!(snapshot.counters.l4_packets, Some(0));
        assert_eq!(snapshot.counters.l4_bytes, Some(0));
        assert_eq!(collector.stats().malformed_transport_packets, 0);
    }

    #[test]
    fn observed_bytes_use_validated_ip_length_and_ignore_trailing_padding() {
        let mut collector = TunFlowCollector::new(2);
        let mut padded = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        let declared = padded.len() as u64;
        padded.extend_from_slice(b"capture-link-padding");
        assert_eq!(
            collector.ingest(&padded, &context(1, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: true }
        );
        assert_eq!(collector.stats().observed_bytes, declared);
        assert_eq!(collector.snapshot().records[0].bytes, Some(declared));

        assert_eq!(
            collector.ingest(&[0x40, 0, 0], &context(2, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::RejectedIp
        );
        assert_eq!(collector.stats().observed_packets, 2);
        assert_eq!(collector.stats().observed_bytes, declared);
    }

    #[test]
    fn full_capacity_steady_state_updates_in_place_without_eviction() {
        let mut collector = TunFlowCollector::new(MAX_TUN_FLOW_RECORDS);
        let packets: Vec<_> = (0..MAX_TUN_FLOW_RECORDS)
            .map(|index| {
                ipv4_udp(
                    [10, 255, 0, 2],
                    [198, 51, 100, (index % 200) as u8],
                    40_000 + index as u16,
                    443,
                )
            })
            .collect();
        for (index, packet) in packets.iter().enumerate() {
            assert_eq!(
                collector.ingest(
                    packet,
                    &context(1_000 + index as i64, FlowDirection::DeviceToRemote)
                ),
                TunIngestOutcome::L4Flow { retained: true }
            );
        }
        assert_eq!(collector.len(), MAX_TUN_FLOW_RECORDS);

        for round in 0..10_000i64 {
            let packet = &packets[(round as usize) % packets.len()];
            assert_eq!(
                collector.ingest(
                    packet,
                    &context(3_000 + round, FlowDirection::DeviceToRemote)
                ),
                TunIngestOutcome::L4Flow { retained: true }
            );
        }

        let snapshot = collector.snapshot();
        assert_eq!(snapshot.records.len(), MAX_TUN_FLOW_RECORDS);
        assert_eq!(
            snapshot.counters.l3_packets,
            Some((MAX_TUN_FLOW_RECORDS + 10_000) as u64)
        );
        assert_eq!(collector.stats().evicted_records, 0);
        assert_eq!(collector.stats().unretained_records, 0);
    }

    #[test]
    fn capacity_evicts_least_recent_directional_record_without_losing_totals() {
        let mut collector = TunFlowCollector::new(2);
        let first = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 53);
        let second = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 2], 40_001, 443);
        let third = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 3], 40_002, 8443);
        for (offset, packet) in [&first, &second, &first].into_iter().enumerate() {
            let _ = collector.ingest(
                packet,
                &context(100 + offset as i64, FlowDirection::DeviceToRemote),
            );
        }
        let _ = collector.ingest(&third, &context(104, FlowDirection::DeviceToRemote));
        let snapshot = collector.snapshot();
        assert_eq!(snapshot.records.len(), 2);
        let ports: Vec<u16> = snapshot
            .records
            .iter()
            .filter_map(|record| record.tuple.destination_port)
            .collect();
        assert_eq!(ports, vec![53, 8443]);
        assert_eq!(snapshot.records[0].packets, Some(2));
        assert_eq!(snapshot.counters.l3_packets, Some(4));
        assert_eq!(snapshot.counters.l4_flows, Some(2));
        assert_eq!(collector.stats().evicted_records, 1);
    }

    #[test]
    fn zero_capacity_still_counts_but_retains_no_records() {
        let mut collector = TunFlowCollector::new(0);
        let packet = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        assert_eq!(
            collector.ingest(&packet, &context(1, FlowDirection::DeviceToRemote)),
            TunIngestOutcome::L4Flow { retained: false }
        );
        let snapshot = collector.snapshot();
        assert!(snapshot.records.is_empty());
        assert_eq!(snapshot.counters.l3_packets, Some(1));
        assert_eq!(snapshot.counters.l4_flows, Some(0));
        assert_eq!(snapshot.freshness, EvidenceFreshness::Live);
        assert_eq!(collector.stats().unretained_records, 1);
    }

    #[test]
    fn requested_capacity_is_hard_bounded() {
        let collector = TunFlowCollector::new(usize::MAX);
        assert_eq!(collector.capacity(), MAX_TUN_FLOW_RECORDS);
        assert_eq!(collector.snapshot().records.capacity(), 0);
    }

    #[test]
    fn identity_is_only_what_source_supplied_and_lifecycle_never_fabricates_evidence() {
        let fresh = TunFlowCollector::new(4);
        let unavailable = fresh.snapshot();
        assert_eq!(unavailable.freshness, EvidenceFreshness::Unknown);
        assert_eq!(unavailable.counters.l3_packets, None);
        assert!(unavailable.records.is_empty());

        let mut collector = fresh;
        collector.mark_live();
        assert_eq!(collector.snapshot().freshness, EvidenceFreshness::Live);
        assert_eq!(collector.snapshot().counters.l3_packets, None);

        let packet = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        let inferred = TunPacketContext::observed(2_000, FlowDirection::DeviceToRemote)
            .with_device(
                "tun-device-1",
                IdentitySource::TunSourceIp,
                Confidence::Inferred,
            );
        let _ = collector.ingest(&packet, &inferred);
        let record = &collector.snapshot().records[0];
        assert_eq!(record.backend, Some(DeviceTransport::SingBox));
        assert_eq!(record.device_id.as_deref(), Some("tun-device-1"));
        assert_eq!(record.identity_source, Some(IdentitySource::TunSourceIp));
        assert_eq!(record.confidence, Some(Confidence::Inferred));
        assert_eq!(record.outcome, FlowOutcome::Unknown);

        collector.mark_stale();
        let stale = collector.snapshot();
        assert_eq!(stale.freshness, EvidenceFreshness::Stale);
        assert_eq!(stale.records.len(), 1);
        assert_eq!(stale.updated_at_ms, Some(2_000));

        collector.mark_unavailable();
        let gone = collector.snapshot();
        assert_eq!(gone.freshness, EvidenceFreshness::Unavailable);
        assert!(gone.records.is_empty());
        assert_eq!(gone.counters.l3_packets, None);
        assert!(gone.counters.per_class.is_empty());
        assert_eq!(gone.updated_at_ms, None);
        assert_eq!(collector.stats().valid_l3_packets, 1);
    }

    #[test]
    fn payload_bytes_never_enter_records_or_snapshot_json() {
        let mut collector = TunFlowCollector::new(2);
        let mut packet = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 443);
        packet.extend_from_slice(b"TOP-SECRET-PAYLOAD-MUST-NOT-BE-RETAINED");
        let packet_len = packet.len() as u16;
        packet[2..4].copy_from_slice(&packet_len.to_be_bytes());
        // A TCP header with data offset 5 is valid even when application bytes follow.
        let adjacent = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_001, 443);
        let mut extended = adjacent;
        extended.extend_from_slice(b"ANOTHER-SECRET");
        let extended_len = extended.len() as u16;
        extended[2..4].copy_from_slice(&extended_len.to_be_bytes());
        let _ = collector.ingest(&packet, &context(1, FlowDirection::DeviceToRemote));
        let _ = collector.ingest(&extended, &context(2, FlowDirection::DeviceToRemote));
        let raw = serde_json::to_string(&collector.snapshot()).unwrap();
        assert!(!raw.contains("TOP-SECRET"));
        assert!(!raw.contains("ANOTHER-SECRET"));
        assert!(!raw.contains("payload"));
        assert_eq!(
            collector.snapshot().records[0].bytes,
            Some(packet.len() as u64)
        );
        assert_eq!(
            collector.snapshot().records[1].bytes,
            Some(extended_len as u64)
        );
        let aggregate = collector.aggregate_snapshot();
        assert!(aggregate.records.is_empty());
        assert_eq!(aggregate.counters, collector.snapshot().counters);
        let aggregate_raw = serde_json::to_string(&aggregate).unwrap();
        assert!(!aggregate_raw.contains("10.255.0.2"));
        assert!(!aggregate_raw.contains("40_000"));
        assert!(!aggregate_raw.contains("TOP-SECRET"));
    }

    #[test]
    fn per_class_counters_cover_observed_ipv4_ipv6_and_account_for_every_packet() {
        let mut collector = TunFlowCollector::new(8);
        let ipv4_tcp_80 = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_000, 80);
        let ipv4_tcp_443 = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_001, 443);
        let ipv4_tcp_other = ipv4_tcp([10, 255, 0, 2], [198, 51, 100, 1], 40_002, 8080);
        let ipv4_udp_53 = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 1], 40_003, 53);
        let ipv4_udp_443 = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 1], 40_004, 443);
        let ipv4_udp_other = ipv4_udp([10, 255, 0, 2], [198, 51, 100, 1], 40_005, 123);
        let mut ipv4_icmp = vec![0u8; 20];
        ipv4_icmp[0] = 0x45;
        ipv4_icmp[2..4].copy_from_slice(&20u16.to_be_bytes());
        ipv4_icmp[8] = 64;
        ipv4_icmp[9] = 1;
        let ipv6_udp_53 = ipv6_udp(17, &[], 40_006, 53);
        let ipv6_udp_443 = ipv6_udp(17, &[], 40_007, 443);
        let ipv6_udp_other = ipv6_udp(17, &[], 40_008, 5353);
        let ipv6_icmpv6 = ipv6_udp(58, &[], 0, 0);
        let ipv6_other = ipv6_udp(47, &[], 0, 0);
        let packets = [
            (&ipv4_tcp_80[..], FlowClass::Ipv4Tcp80),
            (&ipv4_tcp_443[..], FlowClass::Ipv4Tcp443),
            (&ipv4_tcp_other[..], FlowClass::Ipv4TcpOther),
            (&ipv4_udp_53[..], FlowClass::Ipv4Udp53),
            (&ipv4_udp_443[..], FlowClass::Ipv4Udp443),
            (&ipv4_udp_other[..], FlowClass::Ipv4UdpOther),
            (&ipv4_icmp[..], FlowClass::Ipv4Other),
            (&ipv6_udp_53[..], FlowClass::Ipv6Udp53),
            (&ipv6_udp_443[..], FlowClass::Ipv6Udp443),
            (&ipv6_udp_other[..], FlowClass::Ipv6UdpOther),
            (&ipv6_icmpv6[..], FlowClass::Ipv6Icmpv6),
            (&ipv6_other[..], FlowClass::Ipv6Other),
        ];
        for (packet, expected) in packets {
            let _ = collector.ingest(packet, &context(1, FlowDirection::DeviceToRemote));
            let snapshot = collector.aggregate_snapshot();
            let counter = snapshot
                .counters
                .per_class
                .get(&expected)
                .unwrap_or_else(|| panic!("missing class {expected:?}"));
            assert_eq!(counter.packets, Some(1), "{expected:?}");
            assert_eq!(counter.bytes, Some(packet.len() as u64), "{expected:?}");
        }
        let aggregate = collector.aggregate_snapshot();
        assert_eq!(aggregate.records.len(), 0);
        let class_packets: u64 = aggregate
            .counters
            .per_class
            .values()
            .map(|counter| counter.packets.unwrap_or(0))
            .sum();
        let class_bytes: u64 = aggregate
            .counters
            .per_class
            .values()
            .map(|counter| counter.bytes.unwrap_or(0))
            .sum();
        assert_eq!(class_packets, aggregate.counters.l3_packets.unwrap());
        assert_eq!(class_bytes, aggregate.counters.l3_bytes.unwrap());
        assert_eq!(aggregate.counters.per_class.len(), FlowClass::ALL.len());
        for missing in [
            FlowClass::Ipv6Tcp80,
            FlowClass::Ipv6Tcp443,
            FlowClass::Ipv6TcpOther,
        ] {
            assert_eq!(
                aggregate.counters.per_class[&missing].packets,
                Some(0),
                "{missing:?}"
            );
        }
        let raw = serde_json::to_string(&aggregate).unwrap();
        assert!(!raw.contains("10.255.0.2"));
        assert!(!raw.contains("198.51.100.1"));
        assert!(!raw.contains("payload"));
        assert!(!raw.contains("source_port"));
    }
}
