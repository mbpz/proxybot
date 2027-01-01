//! Root-only IPv6 TUN/pf/observer smoke for MIN-86 WP5.
//!
//! Self-contained mode creates a source and target utun, assigns the isolated
//! ProxyBot IPv6 TUN pair to the target, installs a temporary `inet6 route-to`
//! pf anchor from the source TUN, injects a payload-marked IPv6/UDP packet and
//! verifies the production `PcapTunSource`/`TunFlowCollector` observes L3/L4
//! metadata without payload or per-flow records in the aggregate.
//!
//! `--target-tun` mode injects through the same pf rule into an already-running
//! Gateway utun (used by the root validation script to prove the production
//! utun6 IPv6 ingress reaches the supervisor's collector state).

use anyhow::{bail, Context, Result};
use proxybot_engine::gateway::tun_addresses::{
    ifconfig_ipv6_args, ipv6_pf_rules, TUN_IPV6_LOCAL, TUN_IPV6_PEER,
};
use proxybot_engine::gateway::tun_capture::{TunContextResolver, TunFlowHandle};
use std::io::{Read, Write};
use std::net::{Ipv6Addr, UdpSocket};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const ANCHOR: &str = "com.apple/proxybot-ipv6-smoke";
const PAYLOAD_MARKER: &str = "PROXYBOT_IPV6_SMOKE_PAYLOAD_MARKER";
const PACKET_LEN: usize = 1400;

#[derive(clap::Args)]
pub struct TunIpv6SmokeArgs {
    /// Maximum wait for the target collector to observe the injected packet.
    #[arg(long, default_value_t = 5000)]
    pub timeout_ms: u64,
    /// Inject into an already-running TUN instead of creating/opening one.
    #[arg(long)]
    pub target_tun: Option<String>,
    /// Next-hop peer for the route-to target.
    #[arg(long, default_value = TUN_IPV6_PEER)]
    pub target_peer: String,
    /// Synthetic IPv6 source prefix used by the temporary source TUN.
    #[arg(long, default_value = "fd51:726f:7879::/64")]
    pub source_cidr6: String,
    /// Synthetic IPv6 source address inside `--source-cidr6`.
    #[arg(long, default_value = "fd51:726f:7879::1")]
    pub source_address6: String,
    /// Client-side IPv6 source used in the injected packet. It must be inside
    /// `--source-cidr6` but must not be assigned to the source TUN interface:
    /// a packet whose source is the receiving interface's own local address is
    /// not representative of real LAN traffic.
    #[arg(long, default_value = "fd51:726f:7879::2")]
    pub inject_source6: String,
    /// Destination IPv6 address outside the source prefix.
    #[arg(long, default_value = "2001:db8:6::1")]
    pub destination6: String,
    /// With `--target-tun`: prove the production sing-box forwards the
    /// injected IPv6/UDP packet to a local IPv6 listener (for example `::1`)
    /// and the production observer increases `ipv6_udp_other` plus L3 counts.
    #[arg(long)]
    pub forward_check: bool,
    /// Local IPv6 listener address for `--forward-check`.
    #[arg(long, default_value = "::1")]
    pub listen_address6: String,
    /// Gateway state file whose IPv6 class counters must increase.
    #[arg(long, default_value = "/tmp/proxybot-gateway/state.json")]
    pub state_file: PathBuf,
}

pub fn run(args: TunIpv6SmokeArgs) -> Result<()> {
    match run_inner(args) {
        Ok(()) => {
            println!("TUN_IPV6_SMOKE_RESULT: PASS");
            Ok(())
        }
        Err(error) => {
            println!("TUN_IPV6_SMOKE_RESULT: FAIL: {error:#}");
            Err(error)
        }
    }
}

struct SmokeCleanup {
    token: Option<String>,
    conf: PathBuf,
    previous_forwarding6: Option<String>,
    source_name: String,
    target_name: Option<String>,
    local_alias6: Option<Ipv6Addr>,
}

impl Drop for SmokeCleanup {
    fn drop(&mut self) {
        let _ = Command::new("pfctl")
            .args(["-a", ANCHOR, "-F", "all"])
            .status();
        if let Some(token) = self.token.take() {
            let _ = Command::new("pfctl").args(["-X", &token]).status();
        }
        if let Some(previous) = self.previous_forwarding6.take() {
            let _ = Command::new("sysctl")
                .args(["-w", &format!("net.inet6.ip6.forwarding={previous}")])
                .status();
        }
        if let Some(address) = self.local_alias6.take() {
            let rendered = format!("{address}/128");
            let removed = Command::new("ifconfig")
                .args(["lo0", "inet6", &rendered, "-alias"])
                .status();
            if !removed.map(|status| status.success()).unwrap_or(false) {
                let _ = Command::new("ifconfig")
                    .args(["lo0", "inet6", &rendered, "delete"])
                    .status();
            }
            println!("TUN_IPV6_SMOKE: local_alias_removed lo0 inet6 {rendered}");
        }
        let _ = std::fs::remove_file(&self.conf);
        println!(
            "TUN_IPV6_SMOKE: cleanup source={} target={}",
            self.source_name,
            self.target_name.as_deref().unwrap_or("external")
        );
    }
}

#[derive(Debug, Clone, Default)]
struct ForwardV6Snapshot {
    l3_packets: Option<u64>,
    l3_bytes: Option<u64>,
    class_packets: Option<u64>,
    class_bytes: Option<u64>,
}

impl ForwardV6Snapshot {
    fn describe(&self) -> String {
        fn show(value: Option<u64>) -> String {
            value
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".into())
        }
        format!(
            "l3_packets={} l3_bytes={} class=ipv6_udp_other class_packets={} class_bytes={}",
            show(self.l3_packets),
            show(self.l3_bytes),
            show(self.class_packets),
            show(self.class_bytes)
        )
    }
}

fn read_forward_v6_snapshot(
    path: &std::path::Path,
    tun: &str,
    peer: &str,
) -> Result<ForwardV6Snapshot> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("read gateway state {}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).context("parse gateway state JSON")?;
    if value["state"].as_str() != Some("running") {
        bail!(
            "gateway state is {:?}, expected running",
            value["state"].as_str()
        );
    }
    if value["tun"].as_str() != Some(tun) {
        bail!(
            "gateway state tun {:?} does not match target TUN {tun}",
            value["tun"].as_str()
        );
    }
    if value["peer6"].as_str() != Some(peer) {
        bail!(
            "gateway state peer6 {:?} does not match target IPv6 peer {peer}",
            value["peer6"].as_str()
        );
    }
    if value["flow_evidence"]["freshness"].as_str() != Some("live") {
        bail!(
            "production TUN observer freshness is {:?}, expected live",
            value["flow_evidence"]["freshness"].as_str()
        );
    }
    let counters = &value["flow_evidence"]["counters"];
    let class = &counters["per_class"]["ipv6_udp_other"];
    Ok(ForwardV6Snapshot {
        l3_packets: counters["l3_packets"].as_u64(),
        l3_bytes: counters["l3_bytes"].as_u64(),
        class_packets: class["packets"].as_u64(),
        class_bytes: class["bytes"].as_u64(),
    })
}

fn forward_v6_increased(before: &ForwardV6Snapshot, after: &ForwardV6Snapshot) -> bool {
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

fn run_inner(args: TunIpv6SmokeArgs) -> Result<()> {
    ensure_root()?;
    let source_address: Ipv6Addr = args
        .source_address6
        .parse()
        .context("parse --source-address6")?;
    let source_cidr = parse_source_prefix(&args.source_cidr6, source_address)?;
    let inject_source: Ipv6Addr = args
        .inject_source6
        .parse()
        .context("parse --inject-source6")?;
    let destination: Ipv6Addr = args.destination6.parse().context("parse --destination6")?;
    let target_peer: Ipv6Addr = args.target_peer.parse().context("parse --target-peer")?;
    if args.forward_check && args.target_tun.is_none() {
        bail!("--forward-check requires --target-tun (a running production Gateway)");
    }
    let listen_address: Option<Ipv6Addr> = if args.forward_check {
        let address: Ipv6Addr = args
            .listen_address6
            .parse()
            .context("parse --listen-address6")?;
        if address.is_unspecified() || address.is_multicast() {
            bail!("--listen-address6 must be a concrete local IPv6 address");
        }
        if address.is_loopback() {
            bail!(
                "--listen-address6 must not be ::1 for --forward-check; macOS treats loopback destination specially before the target TUN. Use a dedicated local ULA /128 alias (for example fd52:726f:7879::1)."
            );
        }
        Some(address)
    } else {
        None
    };
    if source_address == destination {
        bail!("source and destination IPv6 addresses must differ");
    }
    if !in_cidr(source_address, source_cidr) {
        bail!("--source-address6 is outside --source-cidr6");
    }
    if in_cidr(destination, source_cidr) {
        bail!("--destination6 must be outside --source-cidr6 for the route-to smoke");
    }
    if listen_address.is_some_and(|address| in_cidr(address, source_cidr)) {
        bail!("--listen-address6 must be outside --source-cidr6");
    }
    if args.forward_check && Some(destination) != listen_address {
        bail!("--forward-check requires --destination6 to equal --listen-address6");
    }
    if !in_cidr(inject_source, source_cidr) {
        bail!("--inject-source6 is outside --source-cidr6");
    }
    if inject_source == source_address {
        bail!("--inject-source6 must differ from the source TUN interface address");
    }

    let source_config = smoke_tun_config("198.19.0.1", "198.19.0.2")?;
    let mut source_device = tun::create(&source_config).context("create source smoke utun")?;
    use tun::Device as _;
    let source_name = source_device.name().to_string();
    println!("TUN_IPV6_SMOKE: created source={source_name} address={source_address}/64");
    let source_ifconfig = Command::new("ifconfig")
        .args([&source_name, "inet6", &format!("{source_address}/64"), "up"])
        .output()
        .context("configure source IPv6 address")?;
    if !source_ifconfig.status.success() {
        bail!(
            "ifconfig source inet6 failed: {}",
            String::from_utf8_lossy(&source_ifconfig.stderr)
        );
    }

    let mut target_device = if args.target_tun.is_none() {
        let target_config = smoke_tun_config("198.20.0.1", "198.20.0.2")?;
        Some(tun::create(&target_config).context("create target smoke utun")?)
    } else {
        None
    };
    let target_name = match args.target_tun.as_deref() {
        Some(name) => name.to_string(),
        None => {
            let device = target_device.as_mut().unwrap();
            let name = device.name().to_string();
            let args6 = ifconfig_ipv6_args(&name);
            let args6_ref: Vec<&str> = args6.iter().map(String::as_str).collect();
            let output = Command::new("ifconfig")
                .args(&args6_ref)
                .output()
                .context("configure target IPv6 TUN pair")?;
            if !output.status.success() {
                bail!(
                    "ifconfig target inet6 {} {} failed: {}",
                    TUN_IPV6_LOCAL,
                    TUN_IPV6_PEER,
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            println!("TUN_IPV6_SMOKE: configured target={name} inet6={TUN_IPV6_LOCAL} peer={TUN_IPV6_PEER}");
            name
        }
    };

    let previous_forwarding6 = command_output("sysctl", &["-n", "net.inet6.ip6.forwarding"])
        .ok()
        .map(|s| s.trim().to_string());
    let enable = Command::new("pfctl")
        .arg("-E")
        .output()
        .context("pfctl -E")?;
    let enable_text = format!(
        "{}{}",
        String::from_utf8_lossy(&enable.stdout),
        String::from_utf8_lossy(&enable.stderr)
    );
    let token = enable_text
        .lines()
        .find_map(|line| line.trim().strip_prefix("Token :"))
        .map(str::trim)
        .filter(|token| !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string);
    let Some(token) = token else {
        bail!(
            "pfctl -E did not return a numeric token: {}",
            enable_text.trim()
        );
    };
    let conf =
        std::env::temp_dir().join(format!("proxybot-ipv6-smoke-{}.conf", std::process::id()));
    let rules = ipv6_pf_rules(
        &source_name,
        &args.source_cidr6,
        &target_name,
        &args.target_peer,
    );
    std::fs::write(&conf, &rules).context("write temporary pf IPv6 rules")?;
    let mut cleanup = SmokeCleanup {
        token: Some(token),
        conf: conf.clone(),
        previous_forwarding6,
        source_name: source_name.clone(),
        target_name: args.target_tun.as_ref().map(|_| target_name.clone()),
        local_alias6: None,
    };
    if let Some(address) = listen_address {
        let rendered = format!("{address}/128");
        let already_present = command_output("ifconfig", &["lo0"])
            .map(|text| text.contains(&address.to_string()))
            .unwrap_or(false);
        if already_present {
            println!("TUN_IPV6_SMOKE: local_alias_present lo0 inet6 {rendered}");
        } else {
            let output = Command::new("ifconfig")
                .args(["lo0", "inet6", &rendered, "alias"])
                .output()
                .context("configure local IPv6 forward listener alias")?;
            if !output.status.success() {
                bail!(
                    "ifconfig lo0 inet6 {rendered} alias failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            cleanup.local_alias6 = Some(address);
            println!("TUN_IPV6_SMOKE: local_alias_added lo0 inet6 {rendered}");
        }
    }
    if let Ok(main_rules) = command_output("pfctl", &["-sr"]) {
        for line in main_rules.lines().take(8) {
            println!("TUN_IPV6_SMOKE: main_pf_rule {line}");
        }
        println!(
            "TUN_IPV6_SMOKE: main_anchor_reference={}",
            if main_rules.contains("anchor \"com.apple/*\"") {
                "present"
            } else {
                "absent"
            }
        );
    }
    let pf_check = Command::new("pfctl")
        .args(["-n", "-f", conf.to_str().unwrap_or_default()])
        .output()
        .context("validate temporary pf IPv6 rules")?;
    if !pf_check.status.success() {
        bail!(
            "pfctl -n rejected IPv6 route-to rules: {}",
            String::from_utf8_lossy(&pf_check.stderr)
        );
    }
    if let Err(error) = Command::new("sysctl")
        .args(["-w", "net.inet6.ip6.forwarding=1"])
        .status()
    {
        bail!("enable IPv6 forwarding for smoke: {error}");
    }
    let load = Command::new("pfctl")
        .args(["-a", ANCHOR, "-f", conf.to_str().unwrap_or_default()])
        .output()
        .context("load temporary pf IPv6 anchor")?;
    if !load.status.success() {
        bail!(
            "pfctl load IPv6 anchor failed: {}",
            String::from_utf8_lossy(&load.stderr)
        );
    }
    let loaded = command_output("pfctl", &["-a", ANCHOR, "-sr"])?;
    if !loaded.contains("inet6") || !loaded.contains("route-to") {
        bail!("loaded IPv6 anchor does not contain an inet6 route-to rule: {loaded}");
    }
    for line in loaded.lines() {
        println!("TUN_IPV6_SMOKE: pf_rule {line}");
    }
    println!("TUN_IPV6_SMOKE: pf_anchor_loaded rule_has_inet6_route_to=true source={source_name} target={target_name} peer={target_peer}");
    print_ifconfig("source", &source_name);
    print_ifconfig("target", &target_name);
    print_ipv6_routes("before_inject");
    print_pf_info("before_inject");
    print_pf_rules("before_inject");

    let mut forward_listener = if let Some(address) = listen_address {
        let socket = UdpSocket::bind((address, 0))
            .with_context(|| format!("bind IPv6 UDP listener on [{address}]:0"))?;
        socket
            .set_read_timeout(Some(Duration::from_millis(50)))
            .context("set IPv6 listener read timeout")?;
        let port = socket
            .local_addr()
            .context("read IPv6 listener address")?
            .port();
        println!(
            "TUN_IPV6_SMOKE: forward_listener address=[{address}]:{port} expect_class=ipv6_udp_other"
        );
        Some((socket, port))
    } else {
        None
    };
    let forward_port = forward_listener.as_ref().map(|(_, port)| *port);
    let forward_before = if args.forward_check {
        let snapshot =
            read_forward_v6_snapshot(&args.state_file, &target_name, &target_peer.to_string())?;
        println!(
            "TUN_IPV6_SMOKE: forward_state_before {}",
            snapshot.describe()
        );
        Some(snapshot)
    } else {
        None
    };

    let resolver = TunContextResolver::new("", Some(&args.inject_source6), None)
        .with_ipv6_lan(&args.source_cidr6);
    let mut source_handle = if args.target_tun.is_none() {
        let handle = TunFlowHandle::open_pcap(&source_name, resolver.clone());
        if let Some(error) = handle.error() {
            bail!("source pcap open failed on {source_name}: {error}");
        }
        Some(handle)
    } else {
        None
    };
    let mut handle = if args.target_tun.is_none() {
        let context =
            resolver.context_for(&build_packet(inject_source, destination, 9_999)?, 1_000);
        let direction_ok = context.direction == proxybot_core::FlowDirection::DeviceToRemote;
        let identity_ok = context.identity_source
            == Some(proxybot_core::IdentitySource::TunSourceIp)
            && context.confidence == Some(proxybot_core::Confidence::Inferred);
        println!(
            "TUN_IPV6_SMOKE: trusted_context direction_ok={direction_ok} identity_ok={identity_ok}"
        );
        if !direction_ok || !identity_ok {
            bail!("IPv6 trusted context did not resolve source LAN/client scope");
        }
        let handle = TunFlowHandle::open_pcap(&target_name, resolver);
        if let Some(error) = handle.error() {
            bail!("real IPv6 pcap open failed on {target_name}: {error}");
        }
        println!(
            "TUN_IPV6_SMOKE: pcap_open interface={target_name} linktype={}",
            handle.linktype_label().unwrap_or("unknown")
        );
        Some(handle)
    } else {
        None
    };

    // Build a 1400-byte IPv6/UDP packet with a recognizable payload marker.
    let packet = build_packet(inject_source, destination, forward_port.unwrap_or(9_999))?;
    let mut frame = 30u32.to_be_bytes().to_vec();
    frame.extend_from_slice(&packet);
    let write = source_device.write_all(&frame);
    println!(
        "TUN_IPV6_SMOKE: inject source_write={}",
        if write.is_ok() { "ok" } else { "error" }
    );
    let mut socket_result = if args.forward_check {
        "skipped_forward_check"
    } else {
        "not_sent"
    };
    let payload = &packet[48..];
    if !args.forward_check {
        if let Ok(socket) = UdpSocket::bind("[::]:0") {
            match socket.send_to(payload, (destination, 9_999)) {
                Ok(bytes) if bytes == payload.len() => socket_result = "ok",
                Ok(_) => socket_result = "short_write",
                Err(_) => socket_result = "error",
            }
        }
    }
    println!("TUN_IPV6_SMOKE: inject udp6_socket={socket_result}");
    if let Some(device) = target_device.as_mut() {
        let _ = device.set_nonblock();
    }

    if let Some(source_handle) = source_handle.as_mut() {
        let deadline = Instant::now() + Duration::from_millis(800);
        let mut source_snapshot = source_handle.aggregate_snapshot();
        while Instant::now() < deadline {
            source_snapshot = source_handle.aggregate_snapshot();
            if source_snapshot.counters.l3_packets.unwrap_or(0) >= 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        println!(
            "TUN_IPV6_SMOKE: source_aggregate l3_packets={} l3_bytes={} l4_flows={}",
            source_snapshot.counters.l3_packets.unwrap_or(0),
            source_snapshot.counters.l3_bytes.unwrap_or(0),
            source_snapshot.counters.l4_flows.unwrap_or(0)
        );
    }

    if let Some(handle) = handle.as_mut() {
        let deadline = Instant::now() + Duration::from_millis(args.timeout_ms);
        let mut live = handle.aggregate_snapshot();
        let mut target_device_packets = 0u64;
        let mut target_device_bytes = 0u64;
        while Instant::now() < deadline {
            live = handle.aggregate_snapshot();
            if let Some(device) = target_device.as_mut() {
                let mut buffer = [0u8; 65_536];
                loop {
                    match device.read(&mut buffer) {
                        Ok(n) if n > 0 => {
                            target_device_packets += 1;
                            target_device_bytes += n as u64;
                        }
                        Ok(_) => break,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => break,
                    }
                }
            }
            if live.counters.l3_packets.unwrap_or(0) >= 1
                && live.counters.l4_flows.unwrap_or(0) >= 1
                && live.counters.l3_bytes.unwrap_or(0) >= PACKET_LEN as u64
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        println!(
            "TUN_IPV6_SMOKE: target_device_reads packets={target_device_packets} bytes={target_device_bytes}"
        );
        if let Some(error) = handle.error() {
            bail!("IPv6 capture worker failed: {error}");
        }
        println!(
            "TUN_IPV6_SMOKE: aggregate freshness={} l3_packets={} l3_bytes={} l4_flows={} l4_packets={} l4_bytes={} records={}",
            live.freshness.as_str(),
            live.counters.l3_packets.unwrap_or(0),
            live.counters.l3_bytes.unwrap_or(0),
            live.counters.l4_flows.unwrap_or(0),
            live.counters.l4_packets.unwrap_or(0),
            live.counters.l4_bytes.unwrap_or(0),
            live.records.len()
        );
        print_pf_rules("after_inject");
        print_pf_states("after_inject");
        print_pf_info("after_inject");
        print_ip6_stats("after_inject");
        print_ipv6_routes("after_inject");
        print_ifconfig("source", &source_name);
        print_ifconfig("target", &target_name);
        if args.target_tun.is_none()
            && (live.freshness != proxybot_core::EvidenceFreshness::Live
                || live.counters.l3_packets.unwrap_or(0) < 1
                || live.counters.l4_flows.unwrap_or(0) < 1
                || live.counters.l3_bytes.unwrap_or(0) < PACKET_LEN as u64
                || !live.records.is_empty())
        {
            bail!("real IPv6 route-to packet was not observed as aggregate L3/L4 metadata");
        }
        let json = serde_json::to_string(&live).context("serialize IPv6 aggregate")?;
        for forbidden in [
            PAYLOAD_MARKER,
            "source_ip",
            "source_port",
            "destination_ip",
            "destination_port",
            "payload",
        ] {
            if json.contains(forbidden) {
                bail!("IPv6 aggregate snapshot leaked forbidden data: {forbidden}");
            }
        }
        let started = Instant::now();
        let stopped = handle.stop();
        let stop_ms = started.elapsed().as_millis();
        println!(
            "TUN_IPV6_SMOKE: stop ms={stop_ms} freshness={} records={}",
            stopped.freshness.as_str(),
            stopped.records.len()
        );
        if stopped.freshness != proxybot_core::EvidenceFreshness::Stale
            || !stopped.records.is_empty()
            || stop_ms > 2_000
        {
            bail!("IPv6 capture stop was not prompt/stale");
        }
    } else if args.forward_check {
        let (socket, _port) = forward_listener
            .as_mut()
            .context("forward-check listener missing")?;
        let before = forward_before
            .as_ref()
            .context("forward-check state-before snapshot missing")?;
        let deadline = Instant::now() + Duration::from_millis(args.timeout_ms);
        let mut buffer = [0u8; 65_536];
        let mut packets = 0u64;
        let mut marker_packets = 0u64;
        let mut synthetic_received = false;
        let mut after = before.clone();
        let mut last_error = String::new();
        loop {
            match socket.recv_from(&mut buffer) {
                Ok((length, from)) => {
                    packets = packets.saturating_add(1);
                    let source = match from {
                        std::net::SocketAddr::V6(address) => *address.ip(),
                        std::net::SocketAddr::V4(_) => Ipv6Addr::UNSPECIFIED,
                    };
                    if source == inject_source {
                        synthetic_received = true;
                    } else if buffer[..length].starts_with(PAYLOAD_MARKER.as_bytes()) {
                        marker_packets = marker_packets.saturating_add(1);
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(error) => {
                    last_error = format!("listener error: {error}");
                }
            }
            match read_forward_v6_snapshot(&args.state_file, &target_name, &target_peer.to_string())
            {
                Ok(snapshot) => after = snapshot,
                Err(error) => last_error = format!("{error:#}"),
            }
            if synthetic_received
                || (marker_packets > 0 && forward_v6_increased(before, &after))
                || Instant::now() >= deadline
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("TUN_IPV6_SMOKE: forward_state_after {}", after.describe());
        println!(
            "TUN_IPV6_SMOKE: forward_listener_received={} marker_packets={marker_packets} packets={packets} source_is_synthetic={synthetic_received}",
            marker_packets > 0 || synthetic_received
        );
        if !last_error.is_empty() {
            println!("TUN_IPV6_SMOKE: forward_state_error={last_error}");
        }
        print_pf_rules("after_inject");
        if synthetic_received {
            bail!(
                "injected IPv6 packet was delivered locally from the synthetic source; route-to did not steer it into target TUN {target_name}"
            );
        }
        if marker_packets == 0 {
            bail!(
                "local IPv6 listener did not receive the forwarded marker payload (packets={packets})"
            );
        }
        if !forward_v6_increased(before, &after) {
            bail!(
                "production TUN observer did not increase l3_packets/l3_bytes/ipv6_udp_other (before={} after={})",
                before.describe(),
                after.describe()
            );
        }
        println!(
            "TUN_IPV6_SMOKE: forward target_tun={target_name} target_peer={target_peer} class=ipv6_udp_other listener_marker_packets={marker_packets}"
        );
    } else {
        std::thread::sleep(Duration::from_millis(500));
        println!(
            "TUN_IPV6_SMOKE: inject PASS target={target_name} peer={target_peer} (production collector owns capture)"
        );
    }

    // Explicit cleanup before the guard drops so state markers are printed for
    // successful runs; Drop remains the failure fallback.
    let _ = Command::new("pfctl")
        .args(["-a", ANCHOR, "-F", "all"])
        .status();
    if let Some(token) = cleanup.token.take() {
        let _ = Command::new("pfctl").args(["-X", &token]).status();
    }
    if let Some(previous) = cleanup.previous_forwarding6.take() {
        let _ = Command::new("sysctl")
            .args(["-w", &format!("net.inet6.ip6.forwarding={previous}")])
            .status();
    }
    let _ = std::fs::remove_file(&cleanup.conf);
    println!(
        "TUN_IPV6_SMOKE: cleanup anchor={ANCHOR} token_released=true forwarding_restored=true"
    );
    drop(handle);
    drop(source_handle);
    drop(target_device.take());
    drop(source_device);
    println!("TUN_IPV6_SMOKE: PASS");
    Ok(())
}

fn smoke_tun_config(address: &str, peer: &str) -> Result<tun::Configuration> {
    let mut config = tun::Configuration::default();
    let address: std::net::Ipv4Addr = address.parse().context("parse IPv4 TUN address")?;
    let peer: std::net::Ipv4Addr = peer.parse().context("parse IPv4 TUN peer")?;
    config
        .address(address)
        .destination(peer)
        .netmask((255, 255, 255, 252))
        .mtu(1500)
        .up();
    Ok(config)
}

fn print_ifconfig(label: &str, interface: &str) {
    match command_output("ifconfig", &["-v", interface]) {
        Ok(text) => {
            println!("TUN_IPV6_SMOKE: ifconfig_{label} interface={interface}");
            for line in text.lines().take(40) {
                println!("TUN_IPV6_SMOKE: ifconfig_{label}: {line}");
            }
        }
        Err(error) => println!("TUN_IPV6_SMOKE: ifconfig_{label} unavailable: {error}"),
    }
}

fn print_ipv6_routes(label: &str) {
    match command_output("netstat", &["-rn", "-f", "inet6"]) {
        Ok(text) => {
            println!("TUN_IPV6_SMOKE: routes_{label} scope=fd50/fd51/2001:db8:6");
            for line in text.lines().filter(|line| {
                line.contains("fd50:") || line.contains("fd51:") || line.contains("2001:db8:6")
            }) {
                println!("TUN_IPV6_SMOKE: routes_{label}: {line}");
            }
        }
        Err(error) => println!("TUN_IPV6_SMOKE: routes_{label} unavailable: {error}"),
    }
}

fn print_pf_rules(label: &str) {
    match command_output("pfctl", &["-a", ANCHOR, "-vs", "rules"]) {
        Ok(text) => {
            println!("TUN_IPV6_SMOKE: pf_rules_{label} anchor={ANCHOR}");
            for line in text.lines().filter(|line| {
                let line = line.trim();
                !line.is_empty() && !line.contains("ALTQ")
            }) {
                println!("TUN_IPV6_SMOKE: pf_rules_{label}: {line}");
            }
        }
        Err(error) => println!("TUN_IPV6_SMOKE: pf_rules_{label} unavailable: {error}"),
    }
}

fn print_pf_states(label: &str) {
    match command_output("pfctl", &["-vs", "states"]) {
        Ok(text) => {
            println!("TUN_IPV6_SMOKE: pf_states_{label} scope=fd50/fd51/2001:db8:6");
            for line in text
                .lines()
                .filter(|line| {
                    line.contains("fd51:") || line.contains("fd50:") || line.contains("2001:db8:6")
                })
                .take(20)
            {
                println!("TUN_IPV6_SMOKE: pf_states_{label}: {line}");
            }
        }
        Err(error) => println!("TUN_IPV6_SMOKE: pf_states_{label} unavailable: {error}"),
    }
}

fn print_pf_info(label: &str) {
    match command_output("pfctl", &["-s", "info"]) {
        Ok(text) => {
            println!("TUN_IPV6_SMOKE: pf_info_{label}");
            for line in text.lines().take(30) {
                println!("TUN_IPV6_SMOKE: pf_info_{label}: {line}");
            }
        }
        Err(error) => println!("TUN_IPV6_SMOKE: pf_info_{label} unavailable: {error}"),
    }
}

fn print_ip6_stats(label: &str) {
    match command_output("netstat", &["-s", "-p", "ip6"]) {
        Ok(text) => {
            println!("TUN_IPV6_SMOKE: ip6_stats_{label}");
            for line in text.lines().take(80) {
                println!("TUN_IPV6_SMOKE: ip6_stats_{label}: {line}");
            }
        }
        Err(error) => println!("TUN_IPV6_SMOKE: ip6_stats_{label} unavailable: {error}"),
    }
}

fn build_packet(source: Ipv6Addr, destination: Ipv6Addr, destination_port: u16) -> Result<Vec<u8>> {
    let udp_len = PACKET_LEN - 40;
    let payload_len = udp_len - 8;
    let mut payload = vec![0u8; payload_len];
    payload[..PAYLOAD_MARKER.len()].copy_from_slice(PAYLOAD_MARKER.as_bytes());
    for (index, byte) in payload.iter_mut().enumerate().skip(PAYLOAD_MARKER.len()) {
        *byte = b'A' + (index % 26) as u8;
    }
    let mut packet = vec![0u8; PACKET_LEN];
    packet[0] = 0x60;
    packet[4..6].copy_from_slice(&(udp_len as u16).to_be_bytes());
    packet[6] = 17;
    packet[7] = 64;
    packet[8..24].copy_from_slice(&source.octets());
    packet[24..40].copy_from_slice(&destination.octets());
    packet[40..42].copy_from_slice(&49_152u16.to_be_bytes());
    packet[42..44].copy_from_slice(&destination_port.to_be_bytes());
    packet[44..46].copy_from_slice(&(udp_len as u16).to_be_bytes());
    packet[48..].copy_from_slice(&payload);
    let checksum = ipv6_udp_checksum(source, destination, &packet[40..]);
    packet[46..48].copy_from_slice(&checksum.to_be_bytes());
    Ok(packet)
}

fn ipv6_udp_checksum(source: Ipv6Addr, destination: Ipv6Addr, udp: &[u8]) -> u16 {
    let mut sum = 0u32;
    let add = |sum: &mut u32, bytes: &[u8]| {
        let mut index = 0usize;
        while index + 1 < bytes.len() {
            *sum += u32::from(u16::from_be_bytes([bytes[index], bytes[index + 1]]));
            index += 2;
        }
        if index < bytes.len() {
            *sum += u32::from(bytes[index]) << 8;
        }
    };
    add(&mut sum, &source.octets());
    add(&mut sum, &destination.octets());
    let length = (udp.len() as u32).to_be_bytes();
    sum += u32::from(u16::from_be_bytes([0, 0]));
    sum += u32::from(u16::from_be_bytes([0, 17]));
    sum += u32::from(u16::from_be_bytes([length[2], length[3]]));
    add(&mut sum, udp);
    while (sum >> 16) != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    let result = !(sum as u16);
    if result == 0 {
        0xffff
    } else {
        result
    }
}

fn parse_source_prefix(value: &str, source_address: Ipv6Addr) -> Result<(Ipv6Addr, u8)> {
    let (address, prefix) = value
        .split_once('/')
        .with_context(|| format!("source CIDR must be IPv6/prefix: {value}"))?;
    let address: Ipv6Addr = address.parse().context("parse source IPv6 prefix")?;
    let prefix: u8 = prefix.parse().context("parse source IPv6 prefixlen")?;
    if prefix > 128 {
        bail!("source IPv6 prefix out of range");
    }
    if !in_cidr(source_address, (address, prefix)) {
        bail!("source address is outside source prefix");
    }
    Ok((address, prefix))
}

fn in_cidr(address: Ipv6Addr, cidr: (Ipv6Addr, u8)) -> bool {
    let mask = if cidr.1 == 0 {
        0
    } else {
        u128::MAX << (128 - cidr.1)
    };
    (u128::from(address) & mask) == (u128::from(cidr.0) & mask)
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
        bail!("tun-ipv6-smoke requires root: sudo proxybot tun-ipv6-smoke ...");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_text(peer6: &str, peer: &str) -> String {
        format!(
            r#"{{"state":"running","tun":"utun6","peer":"{peer}","peer6":"{peer6}",
            "flow_evidence":{{"freshness":"live","counters":{{"l3_packets":4,"l3_bytes":2168,
            "per_class":{{"ipv6_udp_other":{{"packets":1,"bytes":1400}}}}}}}}}}"#
        )
    }

    fn write_state(name: &str, text: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "proxybot-ipv6-forward-{name}-{}.json",
            std::process::id()
        ));
        std::fs::write(&path, text).expect("write temporary state");
        path
    }

    #[test]
    fn forward_v6_snapshot_checks_ipv6_peer6_not_ipv4_peer() {
        let peer6 = TUN_IPV6_PEER;
        let good = write_state("good", &state_text(peer6, "10.255.0.2"));
        let snapshot =
            read_forward_v6_snapshot(&good, "utun6", peer6).expect("matching peer6 accepted");
        assert_eq!(snapshot.l3_packets, Some(4));
        assert_eq!(snapshot.l3_bytes, Some(2168));
        assert_eq!(snapshot.class_packets, Some(1));
        assert_eq!(snapshot.class_bytes, Some(1400));
        let _ = std::fs::remove_file(&good);

        // IPv4 `peer` still matches, but the IPv6 peer is wrong: reject.
        let bad = write_state("bad", &state_text("fd50:726f:7879::9", "10.255.0.2"));
        let error = read_forward_v6_snapshot(&bad, "utun6", peer6).unwrap_err();
        assert!(
            format!("{error:#}").contains("peer6"),
            "unexpected error: {error:#}"
        );
        let _ = std::fs::remove_file(&bad);
    }
}
