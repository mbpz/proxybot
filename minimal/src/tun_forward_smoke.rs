//! Root-only IPv4 UDP forwarding/drop smoke for MIN-86 WP3/WP4.
//!
//! Injects a payload-marked IPv4/UDP datagram from a synthetic source utun
//! through a temporary pf `route-to` anchor into the already-running production
//! Gateway utun. A local UDP listener on the host LAN address only accepts the
//! datagram when the production external sing-box process has actually
//! forwarded it; the probe also requires the production TUN observer aggregate
//! in state.json to show the expected UDP class and L3 counter increase.
//!
//! Two modes are supported:
//! - `direct`: the datagram must arrive at the host LAN listener. With the
//!   default ephemeral listener port this proves the `ipv4_udp_other` class;
//!   `--listen-port 53` proves the `ipv4_udp_53` (DNS metadata) class.
//! - `blocked-quic`: requires a production Gateway started with `--block-quic`.
//!   A UDP/443 datagram must NOT reach the host LAN listener, while the
//!   `ipv4_udp_443` class and L3 counters still increase after entering the TUN.
//!
//! The probe owns only its temporary source utun and temporary pf anchor. It
//! never modifies the production anchor, forwarding sysctl, handoff key or
//! gateway state. Raw payload bytes are never emitted as evidence.

use anyhow::{bail, Context, Result};
use proxybot_engine::gateway::tun_addresses::TUN_IPV4_PEER;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io::Write;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const ANCHOR: &str = "com.apple/proxybot-forward-smoke";
const PAYLOAD_MARKER: &str = "PROXYBOT_FORWARD_SMOKE_PAYLOAD_MARKER";
const PACKET_LEN: usize = 1400;
const IPV4_HEADER_LEN: usize = 20;
const UDP_HEADER_LEN: usize = 8;
const INJECT_SOURCE_PORT: u16 = 49_152;
const DEFAULT_STATE_FILE: &str = "/tmp/proxybot-gateway/state.json";

#[derive(clap::Args)]
pub struct TunForwardSmokeArgs {
    /// Maximum wait for the forwarded datagram and observer state increase.
    #[arg(long, default_value_t = 8000)]
    pub timeout_ms: u64,
    /// Probe mode: `direct` expects the forwarded datagram at the host
    /// listener; `blocked-quic` expects a `--block-quic` Gateway to drop
    /// UDP/443 (requires `--listen-port 443`).
    #[arg(long, default_value = "direct")]
    pub mode: String,
    /// Fixed local UDP listen/destination port (0 = ephemeral). Use 53 to
    /// exercise the `ipv4_udp_53` class and 443 with `blocked-quic`.
    #[arg(long, default_value_t = 0)]
    pub listen_port: u16,
    /// Already-running production Gateway utun to inject into.
    #[arg(long)]
    pub target_tun: String,
    /// Next-hop peer for the route-to target.
    #[arg(long, default_value = TUN_IPV4_PEER)]
    pub target_peer: String,
    /// Host LAN IPv4 address for the local UDP listener (default: detected
    /// from the default route interface).
    #[arg(long)]
    pub listen_ip: Option<String>,
    /// Gateway state file whose TUN observer aggregate must increase.
    #[arg(long, default_value = DEFAULT_STATE_FILE)]
    pub state_file: PathBuf,
    /// Synthetic IPv4 source CIDR used by the temporary source TUN and pf rule.
    #[arg(long, default_value = "198.19.0.0/24")]
    pub source_cidr: String,
    /// Local IPv4 address assigned to the synthetic source TUN.
    #[arg(long, default_value = "198.19.0.1")]
    pub source_address: String,
    /// Point-to-point IPv4 peer address of the synthetic source TUN. It must
    /// differ from the injected client source address.
    #[arg(long, default_value = "198.19.0.254")]
    pub source_peer: String,
    /// Client-side IPv4 source used in the injected packet. It must be inside
    /// `--source-cidr` but must not be assigned to the source TUN interface:
    /// a packet whose source is the receiving interface's own local address is
    /// not representative of real LAN traffic.
    #[arg(long, default_value = "198.19.0.2")]
    pub inject_source: String,
}

pub fn run(args: TunForwardSmokeArgs) -> Result<()> {
    match run_inner(args) {
        Ok(()) => {
            println!("TUN_FORWARD_SMOKE: PASS");
            println!("TUN_FORWARD_SMOKE_RESULT: PASS");
            Ok(())
        }
        Err(error) => {
            println!("TUN_FORWARD_SMOKE_RESULT: FAIL: {error:#}");
            Err(error)
        }
    }
}

struct CleanupToken {
    conf: PathBuf,
    source_name: String,
}

struct ForwardSmokeCleanup {
    token: Option<CleanupToken>,
}

impl ForwardSmokeCleanup {
    fn new(conf: PathBuf, source_name: String) -> Self {
        Self {
            token: Some(CleanupToken { conf, source_name }),
        }
    }

    fn cleanup(&mut self) {
        self.cleanup_with(run_cleanup_commands);
    }

    fn cleanup_with<F: FnMut(&CleanupToken)>(&mut self, mut runner: F) {
        let Some(token) = self.token.take() else {
            return;
        };
        runner(&token);
    }
}

impl Drop for ForwardSmokeCleanup {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn run_cleanup_commands(token: &CleanupToken) {
    let _ = Command::new("pfctl")
        .args(["-a", ANCHOR, "-F", "all"])
        .status();
    let _ = std::fs::remove_file(&token.conf);
    println!(
        "TUN_FORWARD_SMOKE: cleanup anchor={ANCHOR} source={}",
        token.source_name
    );
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct ForwardState {
    #[serde(default)]
    state: String,
    #[serde(default)]
    tun: String,
    #[serde(default)]
    peer: String,
    #[serde(default)]
    block_quic: bool,
    #[serde(default)]
    flow_evidence: ForwardFlowEvidence,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct ForwardFlowEvidence {
    #[serde(default)]
    counters: ForwardCounters,
    #[serde(default)]
    freshness: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct ForwardCounters {
    #[serde(default)]
    l3_packets: Option<u64>,
    #[serde(default)]
    l3_bytes: Option<u64>,
    #[serde(default)]
    per_class: BTreeMap<String, ForwardClassCounter>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
struct ForwardClassCounter {
    #[serde(default)]
    packets: Option<u64>,
    #[serde(default)]
    bytes: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Observation {
    l3_packets: Option<u64>,
    l3_bytes: Option<u64>,
    class_packets: Option<u64>,
    class_bytes: Option<u64>,
}

impl ForwardState {
    fn observation(&self, target_class: &str) -> Observation {
        let counters = &self.flow_evidence.counters;
        let class = counters.per_class.get(target_class);
        Observation {
            l3_packets: counters.l3_packets,
            l3_bytes: counters.l3_bytes,
            class_packets: class.and_then(|counter| counter.packets),
            class_bytes: class.and_then(|counter| counter.bytes),
        }
    }
}

/// A counter that was absent before the first valid packet is treated as a
/// zero baseline, matching the root validation script's existing IPv6 check;
/// the after value must always be present and strictly greater.
fn observation_increased(before: &Observation, after: &Observation) -> bool {
    fn increased(before: Option<u64>, after: Option<u64>) -> bool {
        match (before, after) {
            (Some(before), Some(after)) => after > before,
            (None, Some(after)) => after > 0,
            _ => false,
        }
    }
    increased(before.l3_packets, after.l3_packets)
        && increased(before.l3_bytes, after.l3_bytes)
        && increased(before.class_packets, after.class_packets)
        && increased(before.class_bytes, after.class_bytes)
}

fn count_text(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into())
}

fn describe_observation(observation: &Observation, target_class: &str) -> String {
    format!(
        "l3_packets={} l3_bytes={} class={} class_packets={} class_bytes={}",
        count_text(observation.l3_packets),
        count_text(observation.l3_bytes),
        target_class,
        count_text(observation.class_packets),
        count_text(observation.class_bytes)
    )
}

fn parse_forward_mode(mode: &str) -> Result<bool> {
    match mode {
        "direct" => Ok(false),
        "blocked-quic" => Ok(true),
        other => bail!("--mode must be `direct` or `blocked-quic`, got {other:?}"),
    }
}

fn udp_class_for_port(port: u16) -> &'static str {
    match port {
        53 => "ipv4_udp_53",
        443 => "ipv4_udp_443",
        _ => "ipv4_udp_other",
    }
}

fn read_forward_state(path: &std::path::Path) -> Result<ForwardState> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("read gateway state {}", path.display()))?;
    serde_json::from_str(&text).with_context(|| format!("parse gateway state {}", path.display()))
}

fn run_inner(args: TunForwardSmokeArgs) -> Result<()> {
    ensure_root()?;
    let expect_drop = parse_forward_mode(&args.mode)?;
    if expect_drop && args.listen_port != 443 {
        bail!("--mode blocked-quic requires --listen-port 443");
    }
    let target_class = udp_class_for_port(args.listen_port);
    let source_address: Ipv4Addr = args
        .source_address
        .parse()
        .context("parse --source-address")?;
    let source_peer: Ipv4Addr = args.source_peer.parse().context("parse --source-peer")?;
    let inject_source: Ipv4Addr = args
        .inject_source
        .parse()
        .context("parse --inject-source")?;
    let target_peer: Ipv4Addr = args.target_peer.parse().context("parse --target-peer")?;
    let (source_network, source_prefix) = parse_ipv4_cidr(&args.source_cidr)?;
    let source_cidr = format!("{source_network}/{source_prefix}");
    if !ipv4_in_cidr(source_address, source_network, source_prefix) {
        bail!("--source-address is outside --source-cidr");
    }
    if !ipv4_in_cidr(source_peer, source_network, source_prefix) {
        bail!("--source-peer is outside --source-cidr");
    }
    if !ipv4_in_cidr(inject_source, source_network, source_prefix) {
        bail!("--inject-source is outside --source-cidr");
    }
    if source_address == inject_source {
        bail!("--inject-source must differ from the source TUN local address");
    }
    if source_peer == inject_source {
        bail!("--inject-source must differ from the source TUN peer address");
    }
    if source_peer == source_address {
        bail!("--source-peer must differ from --source-address");
    }
    let listen_ip: Ipv4Addr = match args.listen_ip.as_deref() {
        Some(value) => value.parse().context("parse --listen-ip")?,
        None => detect_listen_ip()?,
    };
    if listen_ip == Ipv4Addr::UNSPECIFIED || listen_ip == Ipv4Addr::BROADCAST {
        bail!("--listen-ip must be a concrete host IPv4 address");
    }
    if ipv4_in_cidr(listen_ip, source_network, source_prefix) {
        bail!("--listen-ip must be outside --source-cidr so the route-to rule matches");
    }

    if !Command::new("ifconfig")
        .arg(&args.target_tun)
        .output()
        .context("check target TUN")?
        .status
        .success()
    {
        bail!(
            "target TUN {} is not present; run inside a healthy production Gateway",
            args.target_tun
        );
    }
    let pf_info = command_output("pfctl", &["-s", "info"])?;
    if !pf_info.contains("Status: Enabled") {
        bail!("pf is not enabled; the production Gateway must own the active PF reference");
    }
    let forwarding = command_output("sysctl", &["-n", "net.inet.ip.forwarding"])?;
    if forwarding.trim() != "1" {
        bail!(
            "net.inet.ip.forwarding={}; the production Gateway must have IPv4 forwarding enabled",
            forwarding.trim()
        );
    }

    let before_state = read_forward_state(&args.state_file)?;
    if before_state.state != "running" {
        bail!(
            "gateway state is {:?}, expected running",
            before_state.state
        );
    }
    if before_state.tun != args.target_tun {
        bail!(
            "gateway state tun {:?} does not match --target-tun {:?}",
            before_state.tun,
            args.target_tun
        );
    }
    if before_state.peer != target_peer.to_string() {
        bail!(
            "gateway state peer {:?} does not match --target-peer {}",
            before_state.peer,
            target_peer
        );
    }
    if before_state.flow_evidence.freshness != "live" {
        bail!(
            "production TUN observer freshness is {:?}, expected live",
            before_state.flow_evidence.freshness
        );
    }
    if expect_drop && !before_state.block_quic {
        bail!(
            "--mode blocked-quic requires a production Gateway started with --block-quic \
             (state.block_quic=false)"
        );
    }
    if !expect_drop && before_state.block_quic && target_class == "ipv4_udp_443" {
        bail!("direct UDP/443 requires a production Gateway without --block-quic");
    }
    let before = before_state.observation(target_class);
    println!(
        "TUN_FORWARD_SMOKE: mode={} state_before {}",
        args.mode,
        describe_observation(&before, target_class)
    );

    let source_config = smoke_tun_config(source_address, source_peer)?;
    let mut source_device =
        tun::create(&source_config).context("create source forward-smoke utun")?;
    use tun::Device as _;
    let source_name = source_device.name().to_string();
    println!(
        "TUN_FORWARD_SMOKE: source_tun interface={source_name} local={source_address} peer={source_peer} cidr={source_cidr}"
    );

    let listener_addr = SocketAddrV4::new(listen_ip, args.listen_port);
    let listener = UdpSocket::bind(listener_addr)
        .with_context(|| format!("bind UDP listener on {listen_ip}:{}", args.listen_port))?;
    let listen_port = listener
        .local_addr()
        .context("read listener address")?
        .port();
    listener
        .set_read_timeout(Some(Duration::from_millis(50)))
        .context("set listener read timeout")?;
    println!(
        "TUN_FORWARD_SMOKE: listener_bound scope=host_lan port={listen_port} class={target_class} expect_drop={expect_drop}"
    );

    let conf = std::env::temp_dir().join(format!(
        "proxybot-forward-smoke-{}.conf",
        std::process::id()
    ));
    let rules = forward_pf_rules(&source_name, &source_cidr, &args.target_tun, target_peer);
    std::fs::write(&conf, &rules).context("write temporary pf forward rules")?;
    let mut cleanup = ForwardSmokeCleanup::new(conf.clone(), source_name.clone());

    let pf_check = Command::new("pfctl")
        .args(["-n", "-f", conf.to_str().unwrap_or_default()])
        .output()
        .context("validate temporary pf forward rules")?;
    if !pf_check.status.success() {
        bail!(
            "pfctl -n rejected IPv4 route-to rules: {}",
            String::from_utf8_lossy(&pf_check.stderr)
        );
    }
    let load = Command::new("pfctl")
        .args(["-a", ANCHOR, "-f", conf.to_str().unwrap_or_default()])
        .output()
        .context("load temporary pf forward anchor")?;
    if !load.status.success() {
        bail!(
            "pfctl load forward anchor failed: {}",
            String::from_utf8_lossy(&load.stderr)
        );
    }
    let loaded = command_output("pfctl", &["-a", ANCHOR, "-sr"])?;
    if !loaded.contains("route-to")
        || !loaded.contains(&args.target_tun)
        || !loaded.contains(&source_cidr)
    {
        bail!("loaded forward anchor missing route-to scope: {loaded}");
    }
    for line in loaded.lines() {
        println!("TUN_FORWARD_SMOKE: pf_rule {line}");
    }
    println!(
        "TUN_FORWARD_SMOKE: pf_anchor_loaded rule_has_route_to=true source={source_name} target={} peer={target_peer}",
        args.target_tun
    );

    let packet = build_ipv4_udp_packet(inject_source, listen_ip, INJECT_SOURCE_PORT, listen_port);
    let mut frame = 2u32.to_be_bytes().to_vec();
    frame.extend_from_slice(&packet);
    let write = source_device.write_all(&frame);
    println!(
        "TUN_FORWARD_SMOKE: inject direct_write={} source={inject_source} destination=host_lan:{listen_port} packet_bytes={PACKET_LEN}",
        if write.is_ok() { "ok" } else { "error" }
    );
    if let Err(error) = write {
        bail!("write injected packet to source utun {source_name} failed: {error}");
    }

    let deadline = Instant::now() + Duration::from_millis(args.timeout_ms);
    let mut after_state = before_state.clone();
    let mut last_state_error = String::new();
    let mut listener_packets = 0u64;
    let mut listener_marker_packets = 0u64;
    let mut listener_bytes = 0usize;
    let mut listener_ok = false;
    let mut listener_bypass = false;
    let mut source_is_synthetic = false;
    let mut source_is_host_local = false;
    let mut drop_ready_at: Option<Instant> = None;
    let mut buffer = [0u8; 65_536];

    loop {
        loop {
            match listener.recv_from(&mut buffer) {
                Ok((length, from)) => {
                    listener_packets = listener_packets.saturating_add(1);
                    listener_bytes = length;
                    let source = match from {
                        SocketAddr::V4(address) => *address.ip(),
                        SocketAddr::V6(_) => Ipv4Addr::UNSPECIFIED,
                    };
                    source_is_synthetic = is_synthetic_source(source, inject_source);
                    source_is_host_local = source == listen_ip || source.is_loopback();
                    if source_is_synthetic {
                        // A locally delivered copy means pf did not steer the
                        // packet into the target TUN at all.
                        listener_bypass = true;
                        break;
                    }
                    if received_payload_matches_marker(&buffer[..length]) {
                        listener_ok = true;
                        listener_marker_packets = listener_marker_packets.saturating_add(1);
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    break;
                }
                Err(error) => {
                    println!("TUN_FORWARD_SMOKE: listener_error={error}");
                    break;
                }
            }
        }
        if listener_bypass {
            break;
        }
        match read_forward_state(&args.state_file) {
            Ok(state) => {
                after_state = state;
                last_state_error.clear();
            }
            Err(error) => {
                last_state_error = format!("{error:#}");
            }
        }
        let after = after_state.observation(target_class);
        let counters_ready = observation_increased(&before, &after)
            && after_state.state == "running"
            && after_state.flow_evidence.freshness == "live";
        if expect_drop {
            // Keep listening for a quiet grace period after the observer
            // counters prove ingress, so a wrongly forwarded packet would
            // still be caught before we call this a drop.
            if counters_ready {
                let ready_at = *drop_ready_at.get_or_insert_with(Instant::now);
                if ready_at.elapsed() >= Duration::from_millis(500) {
                    break;
                }
            }
        } else if listener_ok && counters_ready {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }

    let after = after_state.observation(target_class);
    println!(
        "TUN_FORWARD_SMOKE: mode={} state_after {}",
        args.mode,
        describe_observation(&after, target_class)
    );
    println!(
        "TUN_FORWARD_SMOKE: listener_received={} marker_packets={} packets={} bytes={} source_is_synthetic={source_is_synthetic} source_is_host_local={source_is_host_local}",
        listener_ok || listener_bypass,
        listener_marker_packets,
        listener_packets,
        listener_bytes
    );
    if !last_state_error.is_empty() {
        println!("TUN_FORWARD_SMOKE: state_read_error={last_state_error}");
    }
    print_pf_rule_counters();

    if listener_bypass {
        bail!(
            "injected packet was delivered locally from the synthetic source; route-to did not steer it into target TUN {}",
            args.target_tun
        );
    }
    if after_state.state != "running" {
        bail!(
            "gateway state after injection is {:?}, expected running",
            after_state.state
        );
    }
    if after_state.flow_evidence.freshness != "live" {
        bail!(
            "production TUN observer freshness after injection is {:?}, expected live",
            after_state.flow_evidence.freshness
        );
    }
    if !observation_increased(&before, &after) {
        bail!(
            "production TUN observer did not increase l3_packets/l3_bytes/{target_class} after injection (before={} after={})",
            describe_observation(&before, target_class),
            describe_observation(&after, target_class)
        );
    }
    if expect_drop {
        if listener_ok || listener_marker_packets > 0 || listener_bypass {
            bail!(
                "expected blocked-quic drop for UDP/443 but the host listener received the marker payload (packets={listener_packets} marker_packets={listener_marker_packets})"
            );
        }
        if !after_state.block_quic {
            bail!("production Gateway state.block_quic is false; cannot claim a blocked-quic drop");
        }
        println!(
            "TUN_FORWARD_SMOKE: blocked target_tun={} target_peer={target_peer} class={target_class} listener_marker_packets=0",
            args.target_tun
        );
    } else {
        if !listener_ok {
            bail!(
                "local listener on host_lan:{listen_port} did not receive the forwarded marker payload (packets={listener_packets} bytes={listener_bytes})"
            );
        }
        println!(
            "TUN_FORWARD_SMOKE: forwarded target_tun={} target_peer={target_peer} class={target_class} listener_marker_packets={listener_marker_packets}",
            args.target_tun
        );
    }

    // Explicit cleanup before the guard drops so success evidence is printed
    // before the final cleanup marker; Drop remains the failure fallback.
    cleanup.cleanup();
    drop(source_device);
    Ok(())
}

fn smoke_tun_config(address: Ipv4Addr, peer: Ipv4Addr) -> Result<tun::Configuration> {
    let mut config = tun::Configuration::default();
    config
        .address(address)
        .destination(peer)
        .netmask((255, 255, 255, 0))
        .mtu(1500)
        .up();
    Ok(config)
}

fn forward_pf_rules(
    source_iface: &str,
    source_cidr: &str,
    target_tun: &str,
    target_peer: Ipv4Addr,
) -> String {
    format!(
        "pass in quick on {source_iface} inet from {source_cidr} to 224.0.0.0/4 keep state\n\
         pass in quick on {source_iface} inet from {source_cidr} to 255.255.255.255/32 keep state\n\
         pass in quick on {source_iface} route-to ({target_tun} {target_peer}) inet from {source_cidr} to ! {source_cidr} keep state\n"
    )
}

fn parse_ipv4_cidr(value: &str) -> Result<(Ipv4Addr, u8)> {
    let (address, prefix) = value
        .split_once('/')
        .with_context(|| format!("source CIDR must be IPv4/prefix: {value}"))?;
    let address: Ipv4Addr = address.parse().context("parse source IPv4 prefix")?;
    let prefix: u8 = prefix.parse().context("parse source IPv4 prefixlen")?;
    if prefix > 32 {
        bail!("source IPv4 prefix out of range");
    }
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    Ok((Ipv4Addr::from(u32::from(address) & mask), prefix))
}

fn ipv4_in_cidr(address: Ipv4Addr, network: Ipv4Addr, prefix: u8) -> bool {
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    (u32::from(address) & mask) == (u32::from(network) & mask)
}

fn add_checksum_bytes(sum: &mut u32, bytes: &[u8]) {
    let (chunks, remainder) = bytes.as_chunks::<2>();
    for chunk in chunks {
        *sum += u32::from(u16::from_be_bytes(*chunk));
    }
    if let [last] = remainder {
        *sum += u32::from(*last) << 8;
    }
}

fn fold_checksum(mut sum: u32) -> u16 {
    while (sum >> 16) != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn ipv4_header_checksum(header: &[u8]) -> u16 {
    let mut sum = 0u32;
    add_checksum_bytes(&mut sum, header);
    fold_checksum(sum)
}

fn ipv4_udp_checksum(source: Ipv4Addr, destination: Ipv4Addr, udp: &[u8]) -> u16 {
    let mut sum = 0u32;
    add_checksum_bytes(&mut sum, &source.octets());
    add_checksum_bytes(&mut sum, &destination.octets());
    sum += 17;
    sum += udp.len() as u32;
    add_checksum_bytes(&mut sum, udp);
    let result = fold_checksum(sum);
    if result == 0 {
        0xffff
    } else {
        result
    }
}

fn build_ipv4_udp_packet(
    source: Ipv4Addr,
    destination: Ipv4Addr,
    source_port: u16,
    destination_port: u16,
) -> Vec<u8> {
    let udp_len = PACKET_LEN - IPV4_HEADER_LEN;
    let payload_len = udp_len - UDP_HEADER_LEN;
    let mut payload = vec![0u8; payload_len];
    payload[..PAYLOAD_MARKER.len()].copy_from_slice(PAYLOAD_MARKER.as_bytes());
    for (index, byte) in payload.iter_mut().enumerate().skip(PAYLOAD_MARKER.len()) {
        *byte = b'A' + (index % 26) as u8;
    }
    let mut packet = vec![0u8; PACKET_LEN];
    packet[0] = 0x45;
    packet[2..4].copy_from_slice(&(PACKET_LEN as u16).to_be_bytes());
    packet[4..6].copy_from_slice(&0x5a5au16.to_be_bytes());
    packet[8] = 64;
    packet[9] = 17;
    packet[12..16].copy_from_slice(&source.octets());
    packet[16..20].copy_from_slice(&destination.octets());
    packet[20..22].copy_from_slice(&source_port.to_be_bytes());
    packet[22..24].copy_from_slice(&destination_port.to_be_bytes());
    packet[24..26].copy_from_slice(&(udp_len as u16).to_be_bytes());
    packet[28..].copy_from_slice(&payload);
    let udp_checksum = ipv4_udp_checksum(source, destination, &packet[20..]);
    packet[26..28].copy_from_slice(&udp_checksum.to_be_bytes());
    let header_checksum = ipv4_header_checksum(&packet[..IPV4_HEADER_LEN]);
    packet[10..12].copy_from_slice(&header_checksum.to_be_bytes());
    packet
}

fn received_payload_matches_marker(payload: &[u8]) -> bool {
    payload.starts_with(PAYLOAD_MARKER.as_bytes())
}

fn is_synthetic_source(source: Ipv4Addr, inject_source: Ipv4Addr) -> bool {
    source == inject_source
}

fn print_pf_rule_counters() {
    match command_output("pfctl", &["-a", ANCHOR, "-vs", "rules"]) {
        Ok(text) => {
            println!("TUN_FORWARD_SMOKE: pf_rule_counters anchor={ANCHOR}");
            for line in text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.contains("ALTQ"))
                .take(12)
            {
                println!("TUN_FORWARD_SMOKE: pf_rule: {line}");
            }
        }
        Err(error) => println!("TUN_FORWARD_SMOKE: pf_rule_counters unavailable: {error}"),
    }
}

fn detect_listen_ip() -> Result<Ipv4Addr> {
    let route = command_output("route", &["-n", "get", "default"])?;
    let interface = route
        .lines()
        .find_map(|line| line.trim().strip_prefix("interface:").map(str::trim))
        .filter(|interface| !interface.is_empty())
        .context("could not determine default network interface; pass --listen-ip")?
        .to_string();
    let address = command_output("ipconfig", &["getifaddr", &interface])?;
    let address = address.trim();
    if address.is_empty() {
        bail!("default interface {interface} has no IPv4 address; pass --listen-ip");
    }
    address
        .parse::<Ipv4Addr>()
        .with_context(|| format!("parse default interface IPv4 address: {address}"))
}

fn command_output(command: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(command)
        .args(args)
        .output()
        .with_context(|| format!("run {command}"))?;
    if !output.status.success() {
        bail!("{command} {} failed", args.join(" "));
    }
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn ensure_root() -> Result<()> {
    let output = Command::new("id").arg("-u").output().context("run id -u")?;
    if String::from_utf8_lossy(&output.stdout).trim() != "0" {
        bail!("tun-forward-smoke requires root: sudo proxybot tun-forward-smoke ...");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    fn state_with(
        l3_packets: Option<u64>,
        l3_bytes: Option<u64>,
        class_packets: Option<u64>,
        class_bytes: Option<u64>,
    ) -> ForwardState {
        let mut per_class = BTreeMap::new();
        if class_packets.is_some() || class_bytes.is_some() {
            per_class.insert(
                "ipv4_udp_other".to_string(),
                ForwardClassCounter {
                    packets: class_packets,
                    bytes: class_bytes,
                },
            );
        }
        ForwardState {
            state: "running".into(),
            tun: "utun6".into(),
            peer: TUN_IPV4_PEER.into(),
            block_quic: false,
            flow_evidence: ForwardFlowEvidence {
                counters: ForwardCounters {
                    l3_packets,
                    l3_bytes,
                    per_class,
                },
                freshness: "live".into(),
            },
        }
    }

    fn folded_sum(bytes: &[u8]) -> u16 {
        let mut sum = 0u32;
        add_checksum_bytes(&mut sum, bytes);
        while (sum >> 16) != 0 {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        sum as u16
    }

    #[test]
    fn observation_increase_requires_l3_and_class_packets_and_bytes() {
        let class = "ipv4_udp_other";
        let absent = state_with(None, None, None, None).observation(class);
        let first = state_with(Some(1), Some(1400), Some(1), Some(1400)).observation(class);
        assert!(observation_increased(&absent, &first));

        let baseline = state_with(Some(4), Some(5600), Some(1), Some(1400)).observation(class);
        assert!(!observation_increased(&baseline, &baseline));
        assert!(!observation_increased(
            &baseline,
            &state_with(Some(5), Some(7000), Some(1), Some(1400)).observation(class)
        ));
        assert!(!observation_increased(
            &baseline,
            &state_with(Some(4), Some(5600), Some(2), Some(2800)).observation(class)
        ));
        assert!(observation_increased(
            &baseline,
            &state_with(Some(5), Some(7000), Some(2), Some(2800)).observation(class)
        ));
        assert!(!observation_increased(
            &baseline,
            &state_with(Some(5), Some(7000), None, None).observation(class)
        ));
        assert!(!observation_increased(
            &baseline,
            &state_with(None, None, None, None).observation(class)
        ));
    }

    #[test]
    fn forward_mode_and_udp_class_selection_cover_dns_quic_and_other() {
        assert!(!parse_forward_mode("direct").unwrap());
        assert!(parse_forward_mode("blocked-quic").unwrap());
        assert!(parse_forward_mode("unknown-mode").is_err());
        assert_eq!(udp_class_for_port(53), "ipv4_udp_53");
        assert_eq!(udp_class_for_port(443), "ipv4_udp_443");
        assert_eq!(udp_class_for_port(0), "ipv4_udp_other");
        assert_eq!(udp_class_for_port(40_000), "ipv4_udp_other");
    }

    #[test]
    fn ipv4_udp_packet_layout_and_checksums_verify() {
        let source = Ipv4Addr::new(198, 19, 0, 2);
        let destination = Ipv4Addr::new(192, 0, 2, 10);
        let packet = build_ipv4_udp_packet(source, destination, 49_152, 40_000);
        assert_eq!(packet.len(), PACKET_LEN);
        assert_eq!(packet[0], 0x45);
        assert_eq!(
            u16::from_be_bytes([packet[2], packet[3]]),
            PACKET_LEN as u16
        );
        assert_eq!(packet[8], 64);
        assert_eq!(packet[9], 17);
        assert_eq!(&packet[12..16], &source.octets());
        assert_eq!(&packet[16..20], &destination.octets());
        assert_eq!(u16::from_be_bytes([packet[20], packet[21]]), 49_152);
        assert_eq!(u16::from_be_bytes([packet[22], packet[23]]), 40_000);
        assert_eq!(
            u16::from_be_bytes([packet[24], packet[25]]),
            (PACKET_LEN - IPV4_HEADER_LEN) as u16
        );
        assert!(packet[28..].starts_with(PAYLOAD_MARKER.as_bytes()));
        assert_ne!(u16::from_be_bytes([packet[10], packet[11]]), 0);
        assert_ne!(u16::from_be_bytes([packet[26], packet[27]]), 0);
        assert_eq!(folded_sum(&packet[..IPV4_HEADER_LEN]), 0xffff);

        let mut pseudo = Vec::new();
        pseudo.extend_from_slice(&source.octets());
        pseudo.extend_from_slice(&destination.octets());
        pseudo.push(0);
        pseudo.push(17);
        pseudo.extend_from_slice(&((PACKET_LEN - IPV4_HEADER_LEN) as u16).to_be_bytes());
        pseudo.extend_from_slice(&packet[IPV4_HEADER_LEN..]);
        assert_eq!(folded_sum(&pseudo), 0xffff);
    }

    #[test]
    fn listener_accepts_marker_only_from_non_synthetic_source() {
        let inject_source = Ipv4Addr::new(198, 19, 0, 2);
        let forwarded_source = Ipv4Addr::new(192, 0, 2, 10);
        let payload = [PAYLOAD_MARKER.as_bytes(), b"-tail"].concat();
        assert!(received_payload_matches_marker(&payload));
        assert!(!received_payload_matches_marker(b"not-the-marker"));
        assert!(!received_payload_matches_marker(&[]));
        assert!(is_synthetic_source(inject_source, inject_source));
        assert!(!is_synthetic_source(forwarded_source, inject_source));
    }

    #[test]
    fn forward_pf_rules_scope_synthetic_source_and_route_to_target() {
        let rules = forward_pf_rules(
            "utun9",
            "198.19.0.0/24",
            "utun6",
            Ipv4Addr::new(10, 255, 0, 2),
        );
        let lines: Vec<&str> = rules.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0]
            .contains("pass in quick on utun9 inet from 198.19.0.0/24 to 224.0.0.0/4 keep state"));
        assert!(lines[1].contains(
            "pass in quick on utun9 inet from 198.19.0.0/24 to 255.255.255.255/32 keep state"
        ));
        assert!(lines[2].contains(
            "pass in quick on utun9 route-to (utun6 10.255.0.2) inet from 198.19.0.0/24 to ! 198.19.0.0/24 keep state"
        ));
        assert!(!lines[2].contains("from any"));
        assert!(!lines[2].contains("to any"));
    }

    #[test]
    fn source_cidr_canonicalization_and_membership() {
        assert_eq!(
            parse_ipv4_cidr("198.19.0.7/24").unwrap(),
            (Ipv4Addr::new(198, 19, 0, 0), 24)
        );
        assert!(parse_ipv4_cidr("198.19.0.0/33").is_err());
        assert!(parse_ipv4_cidr("198.19.0.0").is_err());
        let (network, prefix) = parse_ipv4_cidr("198.19.0.0/24").unwrap();
        assert!(ipv4_in_cidr(Ipv4Addr::new(198, 19, 0, 2), network, prefix));
        assert!(!ipv4_in_cidr(Ipv4Addr::new(192, 0, 2, 10), network, prefix));
        let (zero, zero_prefix) = parse_ipv4_cidr("0.0.0.0/0").unwrap();
        assert_eq!(zero, Ipv4Addr::UNSPECIFIED);
        assert_eq!(zero_prefix, 0);
        assert!(ipv4_in_cidr(
            Ipv4Addr::new(192, 0, 2, 10),
            zero,
            zero_prefix
        ));
    }

    #[test]
    fn cleanup_token_is_released_exactly_once() {
        let mut cleanup =
            ForwardSmokeCleanup::new(PathBuf::from("/nonexistent"), "utun-test".into());
        let mut calls = 0;
        cleanup.cleanup_with(|token| {
            assert_eq!(token.source_name, "utun-test");
            calls += 1;
        });
        cleanup.cleanup_with(|_| {
            calls += 1;
        });
        assert_eq!(calls, 1);
        // The guard's Drop sees no token and must not invoke any cleanup
        // command after the explicit release above.
    }
}
