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
        let _ = std::fs::remove_file(&self.conf);
        println!(
            "TUN_IPV6_SMOKE: cleanup source={} target={}",
            self.source_name,
            self.target_name.as_deref().unwrap_or("external")
        );
    }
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
    if source_address == destination {
        bail!("source and destination IPv6 addresses must differ");
    }
    if !in_cidr(source_address, source_cidr) {
        bail!("--source-address6 is outside --source-cidr6");
    }
    if in_cidr(destination, source_cidr) {
        bail!("--destination6 must be outside --source-cidr6 for the route-to smoke");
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
    };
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
        let context = resolver.context_for(&build_packet(inject_source, destination)?, 1_000);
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
    let packet = build_packet(inject_source, destination)?;
    let mut frame = 30u32.to_be_bytes().to_vec();
    frame.extend_from_slice(&packet);
    let write = source_device.write_all(&frame);
    println!(
        "TUN_IPV6_SMOKE: inject source_write={}",
        if write.is_ok() { "ok" } else { "error" }
    );
    let mut socket_result = "not_sent";
    let payload = &packet[48..];
    if let Ok(socket) = UdpSocket::bind("[::]:0") {
        match socket.send_to(payload, (destination, 9_999)) {
            Ok(bytes) if bytes == payload.len() => socket_result = "ok",
            Ok(_) => socket_result = "short_write",
            Err(_) => socket_result = "error",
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

fn build_packet(source: Ipv6Addr, destination: Ipv6Addr) -> Result<Vec<u8>> {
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
    packet[42..44].copy_from_slice(&9_999u16.to_be_bytes());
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
