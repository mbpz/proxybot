//! Root-only smoke for the real macOS `PcapTunSource` (MIN-86 WP2c).
//!
//! This creates a real utun, opens the production pcap/BPF source on it,
//! injects payload-free-test packets (metadata only is retained), verifies
//! counters/freshness/privacy and exercises idle stop, Drop and open-failure
//! cleanup timing. It never claims payload capture or application plaintext.

use anyhow::{bail, Context, Result};
use proxybot_engine::gateway::tun_capture::{
    TunContextResolver, TunFlowHandle, TUN_CAPTURE_BUFFER_BYTES, TUN_CAPTURE_FILTER,
    TUN_CAPTURE_SNAPLEN, TUN_CAPTURE_TIMEOUT_MS,
};
use std::io::Write;
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

const SMOKE_PAYLOAD_MARKER: &str = "PROXYBOT_PCAP_SMOKE_PAYLOAD_MARKER";
const SMOKE_PACKET_LEN: usize = 1400;

#[derive(clap::Args)]
pub struct TunPcapSmokeArgs {
    /// Maximum wait for injected packets to appear in aggregate evidence.
    #[arg(long, default_value_t = 5000)]
    pub timeout_ms: u64,
    /// Local utun address (IPv4).
    #[arg(long, default_value = "198.18.0.1")]
    pub address: String,
    /// Point-to-point utun peer address (IPv4).
    #[arg(long, default_value = "198.18.0.2")]
    pub peer: String,
}

pub fn run(args: TunPcapSmokeArgs) -> Result<()> {
    match run_inner(args) {
        Ok(()) => {
            println!("TUN_PCAP_SMOKE_RESULT: PASS");
            Ok(())
        }
        Err(error) => {
            println!("TUN_PCAP_SMOKE_RESULT: FAIL: {error:#}");
            Err(error)
        }
    }
}

fn run_inner(args: TunPcapSmokeArgs) -> Result<()> {
    ensure_root()?;
    let address: Ipv4Addr = args.address.parse().context("parse --address")?;
    let peer: Ipv4Addr = args.peer.parse().context("parse --peer")?;
    if address == peer {
        bail!("--address and --peer must differ");
    }

    let mut config = tun::Configuration::default();
    config
        .address(address)
        .destination(peer)
        .netmask((255, 255, 255, 252))
        .mtu(1500)
        .up();
    let mut device = tun::create(&config).context("create utun for pcap smoke")?;
    use tun::Device as _;
    let name = device.name().to_string();
    println!("TUN_PCAP_SMOKE: created interface={name} local={address} peer={peer}");
    std::thread::sleep(Duration::from_millis(150));

    let resolver =
        TunContextResolver::new(&format!("{address}/32"), Some(&address.to_string()), None);
    let mut handle = TunFlowHandle::open_pcap(&name, resolver.clone());
    if let Some(error) = handle.error() {
        let snapshot = handle.aggregate_snapshot();
        println!(
            "TUN_PCAP_SMOKE: open_failed interface={name} freshness={} error={error}",
            snapshot.freshness.as_str()
        );
        bail!("real pcap open failed on {name}: {error}");
    }
    println!(
        "TUN_PCAP_SMOKE: capture_open interface={name} linktype={} snaplen={} buffer_bytes={} timeout_ms={} filter={}",
        handle.linktype_label().unwrap_or("unknown"),
        TUN_CAPTURE_SNAPLEN,
        TUN_CAPTURE_BUFFER_BYTES,
        TUN_CAPTURE_TIMEOUT_MS,
        TUN_CAPTURE_FILTER,
    );

    // A 1400-byte IPv4/UDP packet with a recognizable payload marker. Only
    // L3/L4 metadata may be retained; the marker must not appear in any
    // aggregate snapshot. The packet is larger than the 256-byte snaplen so
    // this also exercises the bounded-prefix path.
    let udp_len = SMOKE_PACKET_LEN - 20;
    let payload_len = udp_len - 8;
    let mut payload = vec![0u8; payload_len];
    payload[..SMOKE_PAYLOAD_MARKER.len()].copy_from_slice(SMOKE_PAYLOAD_MARKER.as_bytes());
    for (index, byte) in payload
        .iter_mut()
        .enumerate()
        .skip(SMOKE_PAYLOAD_MARKER.len())
    {
        *byte = b'A' + (index % 26) as u8;
    }
    let mut packet = vec![0u8; SMOKE_PACKET_LEN];
    packet[0] = 0x45;
    packet[2..4].copy_from_slice(&(SMOKE_PACKET_LEN as u16).to_be_bytes());
    packet[4..6].copy_from_slice(&0x5a5au16.to_be_bytes());
    packet[8] = 64;
    packet[9] = 17;
    packet[12..16].copy_from_slice(&address.octets());
    packet[16..20].copy_from_slice(&peer.octets());
    packet[20..22].copy_from_slice(&49_152u16.to_be_bytes());
    packet[22..24].copy_from_slice(&9_999u16.to_be_bytes());
    packet[24..26].copy_from_slice(&(udp_len as u16).to_be_bytes());
    packet[28..].copy_from_slice(&payload);
    let checksum = ipv4_checksum(&packet[..20]);
    packet[10..12].copy_from_slice(&checksum.to_be_bytes());

    // Try the direct utun write (4-byte address-family header) and a normal
    // UDP send to the peer route; either path must be observed by BPF.
    let mut frame = 2u32.to_be_bytes().to_vec();
    frame.extend_from_slice(&packet);
    let direct = device.write_all(&frame);
    println!(
        "TUN_PCAP_SMOKE: inject direct_write={}",
        if direct.is_ok() { "ok" } else { "error" }
    );
    let mut socket_result = "not_sent";
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        match socket.send_to(&payload, (peer, 9_999)) {
            Ok(bytes) if bytes == payload.len() => socket_result = "ok",
            Ok(_) => socket_result = "short_write",
            Err(_) => socket_result = "error",
        }
    }
    println!("TUN_PCAP_SMOKE: inject udp_socket={socket_result}");

    let deadline = Instant::now() + Duration::from_millis(args.timeout_ms);
    let mut live = handle.aggregate_snapshot();
    while Instant::now() < deadline {
        live = handle.aggregate_snapshot();
        if live.counters.l3_packets.unwrap_or(0) >= 1
            && live.counters.l4_flows.unwrap_or(0) >= 1
            && live.counters.l3_bytes.unwrap_or(0) >= SMOKE_PACKET_LEN as u64
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if let Some(error) = handle.error() {
        bail!("capture worker failed during smoke: {error}");
    }
    let l3_packets = live.counters.l3_packets.unwrap_or(0);
    let l3_bytes = live.counters.l3_bytes.unwrap_or(0);
    let l4_flows = live.counters.l4_flows.unwrap_or(0);
    let l4_packets = live.counters.l4_packets.unwrap_or(0);
    let l4_bytes = live.counters.l4_bytes.unwrap_or(0);
    println!(
        "TUN_PCAP_SMOKE: aggregate freshness={} l3_packets={l3_packets} l3_bytes={l3_bytes} l4_flows={l4_flows} l4_packets={l4_packets} l4_bytes={l4_bytes} records={}",
        live.freshness.as_str(),
        live.records.len()
    );
    if live.freshness != proxybot_core::EvidenceFreshness::Live
        || l3_packets < 1
        || l4_flows < 1
        || l3_bytes < SMOKE_PACKET_LEN as u64
    {
        bail!(
            "real utun pcap did not observe the injected packet (freshness={} l3_packets={l3_packets} l3_bytes={l3_bytes} l4_flows={l4_flows})",
            live.freshness.as_str()
        );
    }
    if !live.records.is_empty() {
        bail!("aggregate snapshot unexpectedly exposed per-flow records");
    }
    let json = serde_json::to_string(&live).context("serialize aggregate flow snapshot")?;
    for forbidden in [
        SMOKE_PAYLOAD_MARKER,
        "source_ip",
        "source_port",
        "destination_ip",
        "destination_port",
        "payload",
    ] {
        if json.contains(forbidden) {
            bail!("aggregate snapshot leaked forbidden field/data: {forbidden}");
        }
    }

    // Idle stop must return promptly without waiting for a packet (no pcap
    // immediate mode) and mark evidence stale while retaining counters.
    let mut idle = TunFlowHandle::open_pcap(&name, resolver.clone());
    if let Some(error) = idle.error() {
        bail!("second real pcap open failed: {error}");
    }
    std::thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    let stopped = idle.stop();
    let idle_stop_ms = started.elapsed().as_millis();
    println!(
        "TUN_PCAP_SMOKE: idle_stop ms={idle_stop_ms} freshness={} records={}",
        stopped.freshness.as_str(),
        stopped.records.len()
    );
    if idle_stop_ms > 2_000
        || stopped.freshness != proxybot_core::EvidenceFreshness::Stale
        || !stopped.records.is_empty()
    {
        bail!(
            "idle stop was not prompt/stale (ms={idle_stop_ms} freshness={})",
            stopped.freshness.as_str()
        );
    }

    // Dropping a live session must also join promptly (panic/error cleanup).
    let live_drop = TunFlowHandle::open_pcap(&name, resolver.clone());
    if let Some(error) = live_drop.error() {
        bail!("third real pcap open failed: {error}");
    }
    let started = Instant::now();
    drop(live_drop);
    let drop_ms = started.elapsed().as_millis();
    println!("TUN_PCAP_SMOKE: drop_cleanup ms={drop_ms}");
    if drop_ms > 2_000 {
        bail!("live Drop cleanup blocked for {drop_ms}ms");
    }

    // An unavailable interface must report unavailable/error immediately and
    // never fabricate a live or zero-filled snapshot.
    let started = Instant::now();
    let mut unavailable = TunFlowHandle::open_pcap("proxybot-no-such-utun", resolver);
    let unavailable_ms = started.elapsed().as_millis();
    let snapshot = unavailable.aggregate_snapshot();
    let error = unavailable.error().unwrap_or_default();
    println!(
        "TUN_PCAP_SMOKE: unavailable_cleanup ms={unavailable_ms} freshness={} error_present={} l3_packets={:?}",
        snapshot.freshness.as_str(),
        !error.is_empty(),
        snapshot.counters.l3_packets
    );
    if unavailable_ms > 2_000
        || snapshot.freshness != proxybot_core::EvidenceFreshness::Unavailable
        || snapshot.records != Vec::new()
        || snapshot.counters.l3_packets.is_some()
        || error.is_empty()
    {
        bail!("open failure did not report unavailable honestly");
    }
    let _ = unavailable.stop();

    println!("TUN_PCAP_SMOKE: PASS linktype={} packet_observed=true idle_stop_ms={idle_stop_ms} drop_ms={drop_ms} unavailable_ms={unavailable_ms}", handle.linktype_label().unwrap_or("unknown"));
    let _ = handle.stop();
    Ok(())
}

fn ipv4_checksum(header: &[u8]) -> u16 {
    let mut sum = 0u32;
    let mut chunks = header.chunks_exact(2);
    for chunk in &mut chunks {
        sum += u32::from(u16::from_be_bytes([chunk[0], chunk[1]]));
    }
    if let Some(remainder) = chunks.remainder().first() {
        sum += u32::from(*remainder) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn ensure_root() -> Result<()> {
    let output = std::process::Command::new("id")
        .arg("-u")
        .output()
        .context("run id -u")?;
    if String::from_utf8_lossy(&output.stdout).trim() != "0" {
        bail!("tun-pcap-smoke requires root: sudo proxybot tun-pcap-smoke ...");
    }
    Ok(())
}
