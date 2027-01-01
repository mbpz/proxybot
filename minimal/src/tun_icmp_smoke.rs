//! Root-only IPv4 ICMP forwarding smoke for MIN-86 WP3.
//!
//! Injects a payload-marked ICMP echo request from a synthetic source utun
//! through a temporary pf `route-to` anchor into the running production
//! Gateway TUN. The host LAN address replies with an echo reply only if the
//! production external sing-box process forwarded the request; the reply must
//! be observed back on the source utun with the matching id/sequence/payload.
//! The production TUN observer must also increase `l3_packets`, `l3_bytes` and
//! `per_class.ipv4_other`. Raw payload bytes are never printed.

use anyhow::{bail, Context, Result};
use proxybot_engine::gateway::tun_addresses::TUN_IPV4_PEER;
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, Instant};

const ANCHOR: &str = "com.apple/proxybot-icmp-smoke";
const PAYLOAD_MARKER: &str = "PROXYBOT_ICMP_SMOKE_PAYLOAD_MARKER";
const ICMP_ID: u16 = 0x4d49;
const ICMP_SEQ: u16 = 1;
const TARGET_CLASS: &str = "ipv4_other";

#[derive(clap::Args)]
pub struct TunIcmpSmokeArgs {
    /// Maximum wait for the echo reply and production observer increase.
    #[arg(long, default_value_t = 8000)]
    pub timeout_ms: u64,
    /// Already-running production Gateway utun to inject into.
    #[arg(long)]
    pub target_tun: String,
    /// Next-hop peer for the route-to target.
    #[arg(long, default_value = TUN_IPV4_PEER)]
    pub target_peer: String,
    /// Gateway state file whose observer aggregate must increase.
    #[arg(long, default_value = "/tmp/proxybot-gateway/state.json")]
    pub state_file: PathBuf,
    /// Synthetic IPv4 source CIDR used by the temporary source TUN and pf rule.
    #[arg(long, default_value = "198.19.0.0/24")]
    pub source_cidr: String,
    /// Local IPv4 address assigned to the synthetic source TUN.
    #[arg(long, default_value = "198.19.0.1")]
    pub source_address: String,
    /// Point-to-point IPv4 peer address of the synthetic source TUN.
    #[arg(long, default_value = "198.19.0.254")]
    pub source_peer: String,
    /// Client-side IPv4 source used in the injected packet.
    #[arg(long, default_value = "198.19.0.2")]
    pub inject_source: String,
    /// ICMP echo destination (default: production Gateway state `lan_ip`).
    #[arg(long)]
    pub destination: Option<String>,
}

pub fn run(args: TunIcmpSmokeArgs) -> Result<()> {
    match run_inner(args) {
        Ok(()) => {
            println!("TUN_ICMP_SMOKE: PASS");
            println!("TUN_ICMP_SMOKE_RESULT: PASS");
            Ok(())
        }
        Err(error) => {
            println!("TUN_ICMP_SMOKE_RESULT: FAIL: {error:#}");
            Err(error)
        }
    }
}

struct Cleanup {
    token: Option<PathBuf>,
    route: Option<(String, String)>,
}

impl Cleanup {
    fn cleanup_route(&mut self) -> Result<()> {
        let Some((address, interface)) = self.route.clone() else {
            return Ok(());
        };
        let delete = Command::new("route")
            .args(route_delete_args(&address, &interface))
            .output()
            .context("delete temporary route for injected source")?;
        if !delete.status.success() {
            bail!(
                "route delete -host {address} {interface} failed: {}",
                String::from_utf8_lossy(&delete.stderr).trim()
            );
        }
        let get = Command::new("route")
            .args(["-n", "get", &address])
            .output()
            .context("verify temporary route removal")?;
        let route_text = format!(
            "{}{}",
            String::from_utf8_lossy(&get.stdout),
            String::from_utf8_lossy(&get.stderr)
        );
        if get.status.success() && route_points_to_interface(&route_text, &interface) {
            bail!(
                "temporary route for {address} still points to {interface} after delete: {}",
                route_text.trim()
            );
        }
        self.route.take();
        println!("TUN_ICMP_SMOKE: cleanup_route host={address} interface={interface} removed=true");
        Ok(())
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let _ = Command::new("pfctl")
            .args(["-a", ANCHOR, "-F", "all"])
            .status();
        if let Some(conf) = self.token.take() {
            let _ = std::fs::remove_file(conf);
        }
        if let Err(error) = self.cleanup_route() {
            println!("TUN_ICMP_SMOKE: cleanup_route_failed={error:#}");
        }
        println!("TUN_ICMP_SMOKE: cleanup anchor={ANCHOR}");
    }
}

fn route_delete_args<'a>(address: &'a str, interface: &'a str) -> [&'a str; 5] {
    ["-n", "delete", "-host", address, interface]
}

fn route_points_to_interface(route_text: &str, interface: &str) -> bool {
    route_text
        .lines()
        .any(|line| line.trim() == format!("interface: {interface}"))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Observation {
    l3_packets: Option<u64>,
    l3_bytes: Option<u64>,
    class_packets: Option<u64>,
    class_bytes: Option<u64>,
}

impl Observation {
    fn describe(&self) -> String {
        fn show(value: Option<u64>) -> String {
            value
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".into())
        }
        format!(
            "l3_packets={} l3_bytes={} class={TARGET_CLASS} class_packets={} class_bytes={}",
            show(self.l3_packets),
            show(self.l3_bytes),
            show(self.class_packets),
            show(self.class_bytes)
        )
    }
}

fn read_state(
    path: &std::path::Path,
    target_tun: &str,
    target_peer: &str,
) -> Result<(Observation, Ipv4Addr)> {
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
    if value["tun"].as_str() != Some(target_tun) {
        bail!(
            "gateway state tun {:?} does not match --target-tun {target_tun}",
            value["tun"].as_str()
        );
    }
    if value["peer"].as_str() != Some(target_peer) {
        bail!(
            "gateway state peer {:?} does not match --target-peer {target_peer}",
            value["peer"].as_str()
        );
    }
    if value["flow_evidence"]["freshness"].as_str() != Some("live") {
        bail!(
            "production TUN observer freshness is {:?}, expected live",
            value["flow_evidence"]["freshness"].as_str()
        );
    }
    let lan_ip = value["lan_ip"]
        .as_str()
        .context("gateway state has no lan_ip")?
        .parse::<Ipv4Addr>()
        .context("parse gateway state lan_ip")?;
    let counters = &value["flow_evidence"]["counters"];
    let class = &counters["per_class"][TARGET_CLASS];
    Ok((
        Observation {
            l3_packets: counters["l3_packets"].as_u64(),
            l3_bytes: counters["l3_bytes"].as_u64(),
            class_packets: class["packets"].as_u64(),
            class_bytes: class["bytes"].as_u64(),
        },
        lan_ip,
    ))
}

fn increased(before: &Observation, after: &Observation) -> bool {
    fn one(before: Option<u64>, after: Option<u64>) -> bool {
        match (before, after) {
            (Some(before), Some(after)) => after > before,
            (None, Some(after)) => after > 0,
            _ => false,
        }
    }
    one(before.l3_packets, after.l3_packets)
        && one(before.l3_bytes, after.l3_bytes)
        && one(before.class_packets, after.class_packets)
        && one(before.class_bytes, after.class_bytes)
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

fn checksum(bytes: &[u8]) -> u16 {
    let mut sum = 0u32;
    let (chunks, remainder) = bytes.as_chunks::<2>();
    for chunk in chunks {
        sum += u32::from(u16::from_be_bytes([chunk[0], chunk[1]]));
    }
    if let [last] = remainder {
        sum += u32::from(*last) << 8;
    }
    while (sum >> 16) != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn build_icmp_echo_request(source: Ipv4Addr, destination: Ipv4Addr) -> Vec<u8> {
    let payload = PAYLOAD_MARKER.as_bytes();
    let icmp_len = 8 + payload.len();
    let total_len = 20 + icmp_len;
    let mut packet = vec![0u8; total_len];
    packet[0] = 0x45;
    packet[2..4].copy_from_slice(&(total_len as u16).to_be_bytes());
    packet[4..6].copy_from_slice(&0x5a5au16.to_be_bytes());
    packet[8] = 64;
    packet[9] = 1; // ICMP
    packet[12..16].copy_from_slice(&source.octets());
    packet[16..20].copy_from_slice(&destination.octets());
    let ip_checksum = checksum(&packet[..20]);
    packet[10..12].copy_from_slice(&ip_checksum.to_be_bytes());
    packet[20] = 8; // echo request
    packet[21] = 0;
    packet[24..26].copy_from_slice(&ICMP_ID.to_be_bytes());
    packet[26..28].copy_from_slice(&ICMP_SEQ.to_be_bytes());
    packet[28..].copy_from_slice(payload);
    let icmp_checksum = checksum(&packet[20..]);
    packet[22..24].copy_from_slice(&icmp_checksum.to_be_bytes());
    packet
}

fn parse_icmp_echo_reply(
    buffer: &[u8],
    expected_source: Ipv4Addr,
    expected_destination: Ipv4Addr,
) -> bool {
    let offset = if buffer.first().is_some_and(|byte| byte >> 4 == 4) {
        0
    } else if buffer.get(4).is_some_and(|byte| byte >> 4 == 4) {
        4
    } else {
        return false;
    };
    let packet = &buffer[offset..];
    if packet.len() < 28 || packet[9] != 1 || packet[0] >> 4 != 4 {
        return false;
    }
    let source = Ipv4Addr::new(packet[12], packet[13], packet[14], packet[15]);
    let destination = Ipv4Addr::new(packet[16], packet[17], packet[18], packet[19]);
    if source != expected_source || destination != expected_destination {
        return false;
    }
    let header_len = usize::from(packet[0] & 0x0f) * 4;
    if header_len < 20 || packet.len() < header_len + 8 {
        return false;
    }
    let icmp = &packet[header_len..];
    let payload = PAYLOAD_MARKER.as_bytes();
    icmp[0] == 0
        && icmp[1] == 0
        && u16::from_be_bytes([icmp[4], icmp[5]]) == ICMP_ID
        && u16::from_be_bytes([icmp[6], icmp[7]]) == ICMP_SEQ
        && icmp[8..].starts_with(payload)
}

fn check_root() -> Result<()> {
    let output = Command::new("id").arg("-u").output().context("run id -u")?;
    if String::from_utf8_lossy(&output.stdout).trim() != "0" {
        bail!("tun-icmp-smoke requires root: sudo proxybot tun-icmp-smoke ...");
    }
    Ok(())
}

fn command_output(command: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(command)
        .args(args)
        .output()
        .with_context(|| format!("run {command}"))?;
    if !output.status.success() {
        bail!(
            "{command} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    ))
}

fn forward_rules(
    source: &str,
    source_cidr: &str,
    target_tun: &str,
    target_peer: Ipv4Addr,
) -> String {
    format!(
        "pass in quick on {source} inet from {source_cidr} to 224.0.0.0/4 keep state\n\
         pass in quick on {source} inet from {source_cidr} to 255.255.255.255/32 keep state\n\
         pass in quick on {source} route-to ({target_tun} {target_peer}) inet from {source_cidr} to ! {source_cidr} no state\n"
    )
}

fn run_inner(args: TunIcmpSmokeArgs) -> Result<()> {
    check_root()?;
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
    if !ipv4_in_cidr(source_address, source_network, source_prefix)
        || !ipv4_in_cidr(source_peer, source_network, source_prefix)
        || !ipv4_in_cidr(inject_source, source_network, source_prefix)
    {
        bail!("source address/peer/inject source must be inside --source-cidr");
    }
    if source_address == inject_source || source_peer == inject_source {
        bail!("--inject-source must differ from the source TUN local/peer addresses");
    }
    if source_address == source_peer {
        bail!("--source-peer must differ from --source-address");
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
    let (before, lan_ip) = read_state(&args.state_file, &args.target_tun, &args.target_peer)?;
    let destination = match args.destination.as_deref() {
        Some(value) => value.parse().context("parse --destination")?,
        None => lan_ip,
    };
    if ipv4_in_cidr(destination, source_network, source_prefix) {
        bail!("--destination must be outside --source-cidr");
    }
    println!("TUN_ICMP_SMOKE: state_before {}", before.describe());

    let mut config = tun::Configuration::default();
    config
        .address(source_address)
        .destination(source_peer)
        .netmask((255, 255, 255, 0))
        .mtu(1500)
        .up();
    let mut source_device = tun::create(&config).context("create source ICMP-smoke utun")?;
    use tun::Device as _;
    let source_name = source_device.name().to_string();
    println!(
        "TUN_ICMP_SMOKE: source_tun interface={source_name} local={source_address} peer={source_peer} cidr={source_cidr} destination={destination}"
    );
    let route_get = Command::new("route")
        .args(["-n", "get", &inject_source.to_string()])
        .output()
        .context("query route for injected source")?;
    let route_text = format!(
        "{}{}",
        String::from_utf8_lossy(&route_get.stdout),
        String::from_utf8_lossy(&route_get.stderr)
    );
    let route_points_to_source = route_points_to_interface(&route_text, &source_name);
    println!(
        "TUN_ICMP_SMOKE: route_before get_inject_source status={} points_to_source={route_points_to_source}",
        if route_get.status.success() { "ok" } else { "error" }
    );
    let mut cleanup = Cleanup {
        token: None,
        route: None,
    };
    if !route_points_to_source {
        let add = Command::new("route")
            .args([
                "-n",
                "add",
                "-host",
                &inject_source.to_string(),
                "-interface",
                &source_name,
            ])
            .output()
            .context("add route for injected source")?;
        if !add.status.success() {
            bail!(
                "route add -host {inject_source} -interface {source_name} failed: {}",
                String::from_utf8_lossy(&add.stderr)
            );
        }
        cleanup.route = Some((inject_source.to_string(), source_name.clone()));
        println!("TUN_ICMP_SMOKE: route_added host={inject_source} interface={source_name}");
    }

    let conf =
        std::env::temp_dir().join(format!("proxybot-icmp-smoke-{}.conf", std::process::id()));
    let rules = forward_rules(&source_name, &source_cidr, &args.target_tun, target_peer);
    std::fs::write(&conf, &rules).context("write temporary pf ICMP rules")?;
    cleanup.token = Some(conf.clone());
    let check = Command::new("pfctl")
        .args(["-n", "-f", conf.to_str().unwrap_or_default()])
        .output()
        .context("validate temporary pf ICMP rules")?;
    if !check.status.success() {
        bail!(
            "pfctl -n rejected ICMP route-to rules: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    let load = Command::new("pfctl")
        .args(["-a", ANCHOR, "-f", conf.to_str().unwrap_or_default()])
        .output()
        .context("load temporary pf ICMP anchor")?;
    if !load.status.success() {
        bail!(
            "pfctl load ICMP anchor failed: {}",
            String::from_utf8_lossy(&load.stderr)
        );
    }
    let loaded = command_output("pfctl", &["-a", ANCHOR, "-sr"])?;
    if !loaded.contains("route-to") || !loaded.contains(&args.target_tun) {
        bail!("loaded ICMP anchor missing route-to scope: {loaded}");
    }
    for line in loaded.lines() {
        println!("TUN_ICMP_SMOKE: pf_rule {line}");
    }
    println!(
        "TUN_ICMP_SMOKE: pf_anchor_loaded rule_has_route_to=true source={source_name} target={} peer={target_peer}",
        args.target_tun
    );

    let packet = build_icmp_echo_request(inject_source, destination);
    let mut frame = 2u32.to_be_bytes().to_vec();
    frame.extend_from_slice(&packet);
    let write = source_device.write_all(&frame);
    println!(
        "TUN_ICMP_SMOKE: inject source_write={} id={ICMP_ID} seq={ICMP_SEQ} packet_bytes={}",
        if write.is_ok() { "ok" } else { "error" },
        packet.len()
    );
    if let Err(error) = write {
        bail!("write ICMP echo request to source utun {source_name} failed: {error}");
    }
    let _ = source_device.set_nonblock();

    let deadline = Instant::now() + Duration::from_millis(args.timeout_ms);
    let mut after = before.clone();
    let mut reply_received = false;
    let mut reply_parse_errors = 0u64;
    let mut buffer = [0u8; 65_536];
    let mut last_state_error = String::new();
    loop {
        loop {
            match source_device.read(&mut buffer) {
                Ok(length) if length > 0 => {
                    if parse_icmp_echo_reply(&buffer[..length], destination, inject_source) {
                        reply_received = true;
                    } else {
                        reply_parse_errors = reply_parse_errors.saturating_add(1);
                    }
                }
                Ok(_) => break,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(error) => {
                    last_state_error = format!("source utun read error: {error}");
                    break;
                }
            }
        }
        match read_state(&args.state_file, &args.target_tun, &args.target_peer) {
            Ok((observation, _)) => {
                after = observation;
                last_state_error.clear();
            }
            Err(error) => last_state_error = format!("{error:#}"),
        }
        if reply_received && increased(&before, &after) {
            break;
        }
        if Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    println!("TUN_ICMP_SMOKE: state_after {}", after.describe());
    println!(
        "TUN_ICMP_SMOKE: reply_received={reply_received} unparsed_packets={reply_parse_errors}"
    );
    if !last_state_error.is_empty() {
        println!("TUN_ICMP_SMOKE: state_read_error={last_state_error}");
    }
    match command_output("pfctl", &["-a", ANCHOR, "-vs", "rules"]) {
        Ok(text) => {
            for line in text.lines() {
                if line.trim_start().starts_with("pass ") || line.contains("Packets:") {
                    println!("TUN_ICMP_SMOKE: pf_rule {line}");
                }
            }
        }
        Err(error) => println!("TUN_ICMP_SMOKE: pf_counters_error={error}"),
    }
    if !reply_received {
        bail!(
            "source utun did not observe the ICMP echo reply from {destination} (production sing-box did not forward the ICMP request or the reply did not return)"
        );
    }
    if !increased(&before, &after) {
        bail!(
            "production TUN observer did not increase l3_packets/l3_bytes/{TARGET_CLASS} after ICMP injection (before={} after={})",
            before.describe(),
            after.describe()
        );
    }
    println!(
        "TUN_ICMP_SMOKE: forwarded target_tun={} target_peer={target_peer} class={TARGET_CLASS} reply_received=true",
        args.target_tun
    );
    cleanup.token.take();
    let _ = Command::new("pfctl")
        .args(["-a", ANCHOR, "-F", "all"])
        .status();
    let _ = std::fs::remove_file(&conf);
    cleanup.cleanup_route()?;
    drop(source_device);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply_packet(request: &[u8], source: Ipv4Addr, destination: Ipv4Addr) -> Vec<u8> {
        let mut reply = request.to_vec();
        reply[12..16].copy_from_slice(&destination.octets());
        reply[16..20].copy_from_slice(&source.octets());
        reply[20] = 0; // echo reply
        reply[10..12].fill(0);
        let ip = checksum(&reply[..20]);
        reply[10..12].copy_from_slice(&ip.to_be_bytes());
        reply[22..24].fill(0);
        let icmp = checksum(&reply[20..]);
        reply[22..24].copy_from_slice(&icmp.to_be_bytes());
        reply
    }

    #[test]
    fn icmp_request_checksums_and_reply_parser_are_strict() {
        let source = Ipv4Addr::new(198, 19, 0, 2);
        let destination = Ipv4Addr::new(192, 0, 2, 10);
        let request = build_icmp_echo_request(source, destination);
        assert_eq!(checksum(&request[..20]), 0);
        assert_eq!(checksum(&request[20..]), 0);
        assert_eq!(request[20], 8);
        assert!(request[28..].starts_with(PAYLOAD_MARKER.as_bytes()));
        let reply = reply_packet(&request, source, destination);
        assert!(parse_icmp_echo_reply(&reply, destination, source));
        // A reply from an unexpected source is rejected.
        assert!(!parse_icmp_echo_reply(
            &reply,
            Ipv4Addr::new(192, 0, 2, 11),
            source
        ));
        // A corrupted marker is rejected.
        let mut bad = reply.clone();
        bad[28] ^= 0x01;
        assert!(!parse_icmp_echo_reply(&bad, destination, source));
        // A request (type 8) is not accepted as an echo reply.
        assert!(!parse_icmp_echo_reply(&request, destination, source));
    }

    #[test]
    fn icmp_route_to_is_stateless_so_reverse_reply_is_not_redirected() {
        let rules = forward_rules(
            "utun9",
            "198.19.0.0/24",
            "utun6",
            Ipv4Addr::new(10, 255, 0, 2),
        );
        let route = rules
            .lines()
            .find(|line| line.contains("route-to"))
            .expect("route-to rule");
        assert!(route.contains("pass in quick on utun9"));
        assert!(route.contains("route-to (utun6 10.255.0.2)"));
        assert!(route.contains("inet from 198.19.0.0/24 to ! 198.19.0.0/24"));
        // Stateful route-to made PF reuse the request state and direct the
        // reverse echo reply back into the production TUN. The rule must stay
        // stateless so the reply is delivered to the source utun.
        assert!(!route.contains("keep state"));
        assert!(route.ends_with(" no state"));
    }

    #[test]
    fn temporary_host_route_delete_uses_interface_as_gateway() {
        assert_eq!(
            route_delete_args("198.19.0.2", "utun4"),
            ["-n", "delete", "-host", "198.19.0.2", "utun4"]
        );
        assert!(route_points_to_interface(
            "route to: 198.19.0.2\ninterface: utun4\n",
            "utun4"
        ));
        assert!(!route_points_to_interface(
            "route to: default\ninterface: en0\n",
            "utun4"
        ));
    }
}
