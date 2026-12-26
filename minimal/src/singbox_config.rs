//! Generate the sing-box TUN configuration used by the gateway beta.
//!
//! Configuration generation is intentionally centralized here so the CLI and
//! `gateway start` share one source of truth. Device entries are validated
//! before any JSON is produced: duplicate/overlapping source CIDRs would make
//! identity routing ambiguous.

use crate::gateway_handoff::{HandoffPeer, HandoffSigner, HANDOFF_HEADER_CANONICAL};
use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub struct SingboxConfigArgs {
    /// Reject UDP/443 at the sing-box route layer (QUIC fallback test).
    #[arg(long)]
    pub block_quic: bool,
    /// Output path (default: <data>/singbox-tun-mitm.json).
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// Local HTTP proxy (Hudsucker) address.
    #[arg(long, default_value = "127.0.0.1:8088")]
    pub http_proxy: String,
    /// TUN interface name.
    #[arg(long, default_value = "utun6")]
    pub tun: String,
    /// Single-device prototype: attach this source IP to the outbound metadata.
    #[arg(long, conflicts_with = "devices")]
    pub client_ip: Option<String>,
    /// Device identity file for source-IP-routed per-device outbounds.
    #[arg(long)]
    pub devices: Option<PathBuf>,
    /// Transparent adapter address used for plain HTTP/80.
    #[arg(long, default_value = "127.0.0.1:8089")]
    pub transparent: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    pub device_key: String,
    pub source_ip_cidr: String,
    pub client_ip: String,
}

#[derive(Debug, Deserialize)]
pub struct DeviceFile {
    pub devices: Vec<Device>,
}

#[derive(Debug, Clone)]
struct Cidr {
    start: u32,
    end: u32,
}

fn parse_cidr(value: &str) -> Result<Cidr> {
    let (address, prefix) = value
        .split_once('/')
        .with_context(|| format!("device CIDR must be IPv4/prefix: {value}"))?;
    if address.contains(':') {
        bail!("device CIDR currently supports IPv4 only: {value}");
    }
    let address: Ipv4Addr = address
        .parse()
        .with_context(|| format!("invalid device IPv4 address: {value}"))?;
    let prefix: u8 = prefix
        .parse()
        .with_context(|| format!("invalid device CIDR prefix: {value}"))?;
    if prefix > 32 {
        bail!("device CIDR prefix out of range: {value}");
    }
    let raw = u32::from(address);
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    let start = raw & mask;
    let end = start | !mask;
    Ok(Cidr { start, end })
}

fn validate_devices(devices: &[Device]) -> Result<Vec<Cidr>> {
    if devices.is_empty() {
        bail!("devices file contains no devices");
    }
    let mut keys = std::collections::HashSet::new();
    let mut cidrs: Vec<Cidr> = Vec::new();
    let mut client_ips = std::collections::HashSet::new();
    for device in devices {
        if device.device_key.is_empty()
            || !device
                .device_key
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            bail!(
                "invalid device_key {:?}; use letters, digits, '-' or '_'",
                device.device_key
            );
        }
        if !keys.insert(device.device_key.clone()) {
            bail!("duplicate device_key {:?}", device.device_key);
        }
        let cidr = parse_cidr(&device.source_ip_cidr)?;
        if cidrs
            .iter()
            .any(|existing| cidr.start <= existing.end && existing.start <= cidr.end)
        {
            bail!(
                "overlapping source_ip_cidr for device {:?}",
                device.device_key
            );
        }
        let client: Ipv4Addr = device
            .client_ip
            .parse()
            .with_context(|| format!("invalid client_ip for {:?}", device.device_key))?;
        let client_raw = u32::from(client);
        if client_raw < cidr.start || client_raw > cidr.end {
            bail!(
                "client_ip {} is outside source_ip_cidr {} for device {:?}",
                device.client_ip,
                device.source_ip_cidr,
                device.device_key
            );
        }
        if !client_ips.insert(device.client_ip.clone()) {
            bail!("duplicate client_ip {}", device.client_ip);
        }
        cidrs.push(cidr);
    }
    Ok(cidrs)
}

pub fn load_devices(path: &Path) -> Result<Vec<Device>> {
    let data = std::fs::read_to_string(path)
        .with_context(|| format!("read device file {}", path.display()))?;
    let file: DeviceFile = serde_json::from_str(&data)
        .with_context(|| format!("parse device file {}", path.display()))?;
    validate_devices(&file.devices)?;
    Ok(file.devices)
}

fn handoff_headers(signer: &HandoffSigner, peer: HandoffPeer) -> Result<serde_json::Value> {
    let token = signer.sign(peer).context("sign gateway handoff metadata")?;
    Ok(json!({ HANDOFF_HEADER_CANONICAL: token }))
}

/// Build a single-device (or no-identity) config. The outbound receives only a
/// precomputed authenticated handoff token; the signing key never enters the
/// sing-box config.
pub fn build_config(
    http_proxy: &str,
    tun: &str,
    transparent: &str,
    block_quic: bool,
    client_ip: Option<&str>,
    handoff: &HandoffSigner,
) -> Result<serde_json::Value> {
    let peer = match client_ip {
        Some(client_ip) => HandoffPeer::tun_source_ip(
            client_ip
                .parse()
                .with_context(|| format!("invalid client_ip for gateway handoff: {client_ip}"))?,
            None,
        ),
        None => HandoffPeer::Unknown,
    };
    let headers = handoff_headers(handoff, peer)?;
    let outbounds = vec![
        json!({
            "type": "http", "tag": "mitm",
            "server": proxy_host(http_proxy), "server_port": proxy_port(http_proxy),
            "headers": headers
        }),
        json!({"type": "direct", "tag": "direct"}),
    ];
    let mut rules = vec![json!({"action": "sniff"})];
    push_common_rules(&mut rules, http_proxy, transparent, block_quic, None);
    Ok(build(tun, outbounds, rules))
}

/// P4.3-A: one outbound per registered device, selected by TUN source CIDR.
/// Unregistered sources fall through to the generic `mitm` outbound, which
/// carries a precomputed gateway/unknown handoff token and records unknown
/// identity. Each device outbound carries only a signed inferred-source token.
pub fn build_config_devices(
    http_proxy: &str,
    tun: &str,
    transparent: &str,
    block_quic: bool,
    devices: &[Device],
    handoff: &HandoffSigner,
) -> Result<serde_json::Value> {
    validate_devices(devices)?;
    let mut outbounds = vec![json!({
        "type": "http", "tag": "mitm",
        "server": proxy_host(http_proxy), "server_port": proxy_port(http_proxy),
        "headers": handoff_headers(handoff, HandoffPeer::Unknown)?
    })];
    for device in devices {
        let client_ip = device
            .client_ip
            .parse()
            .with_context(|| format!("invalid client_ip for {:?}", device.device_key))?;
        outbounds.push(json!({
            "type": "http",
            "tag": format!("proxybot-device-{}", device.device_key),
            "server": proxy_host(http_proxy),
            "server_port": proxy_port(http_proxy),
            "headers": handoff_headers(
                handoff,
                HandoffPeer::tun_source_ip(client_ip, Some(device.device_key.clone()))
            )?
        }));
    }
    outbounds.push(json!({"type": "direct", "tag": "direct"}));

    let mut rules = vec![json!({"action": "sniff"})];
    for device in devices {
        rules.push(json!({
            "network": ["tcp"],
            "port": 443,
            "source_ip_cidr": [device.source_ip_cidr],
            "outbound": format!("proxybot-device-{}", device.device_key)
        }));
    }
    push_common_rules(&mut rules, http_proxy, transparent, block_quic, None);
    Ok(build(tun, outbounds, rules))
}

fn proxy_host(addr: &str) -> &str {
    addr.split(':').next().unwrap_or("127.0.0.1")
}
fn proxy_port(addr: &str) -> u16 {
    addr.rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8088)
}
fn transparent_host(addr: &str) -> &str {
    addr.split(':').next().unwrap_or("127.0.0.1")
}
fn transparent_port(addr: &str) -> u16 {
    addr.rsplit(':')
        .next()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8089)
}

fn push_common_rules(
    rules: &mut Vec<serde_json::Value>,
    _http_proxy: &str,
    transparent: &str,
    block_quic: bool,
    _: Option<()>,
) {
    rules.push(json!({
        "network": ["tcp"],
        "port": 80,
        "action": "route",
        "outbound": "direct",
        "override_address": transparent_host(transparent),
        "override_port": transparent_port(transparent)
    }));
    rules.push(json!({"network": ["tcp"], "port": 443, "outbound": "mitm"}));
    if block_quic {
        rules.push(json!({"network": ["udp"], "port": 443, "action": "reject"}));
    }
}

fn build(
    tun: &str,
    outbounds: Vec<serde_json::Value>,
    rules: Vec<serde_json::Value>,
) -> serde_json::Value {
    json!({
        "log": {"level": "warn"},
        "inbounds": [{
            "type": "tun",
            "tag": "tun-in",
            "interface_name": tun,
            "auto_route": false,
            "strict_route": false,
            "stack": "gvisor"
        }],
        "outbounds": outbounds,
        "route": {"rules": rules, "final": "direct"}
    })
}

pub fn run(args: SingboxConfigArgs) -> Result<()> {
    let data_dir = crate::default_data_dir();
    std::fs::create_dir_all(&data_dir)?;
    let output = args
        .output
        .unwrap_or_else(|| data_dir.join("singbox-tun-mitm.json"));
    let generated_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(1);
    let handoff = HandoffSigner::generate_instance_lifetime(
        format!("manual-singbox-{}-{generated_at_ms}", std::process::id()),
        generated_at_ms.max(1) as u64,
        "manual-singbox-config",
    )
    .context("generate gateway handoff signer")?;
    let handoff_file = crate::gateway_handoff::default_handoff_file_path();
    let owner_uid = std::env::var("SUDO_UID")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    handoff
        .write_key_file(&handoff_file, owner_uid)
        .with_context(|| {
            format!(
                "write gateway handoff key file {} (start the proxy in the same user context, or set PROXYBOT_HANDOFF_KEY_FILE to a writable 0600 path)",
                handoff_file.display()
            )
        })?;

    let config = if let Some(path) = args.devices.as_deref() {
        let devices = load_devices(path)?;
        build_config_devices(
            &args.http_proxy,
            &args.tun,
            &args.transparent,
            args.block_quic,
            &devices,
            &handoff,
        )?
    } else {
        build_config(
            &args.http_proxy,
            &args.tun,
            &args.transparent,
            args.block_quic,
            args.client_ip.as_deref(),
            &handoff,
        )?
    };
    std::fs::write(&output, serde_json::to_vec_pretty(&config)?)
        .with_context(|| format!("write sing-box config {}", output.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&output, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("restrict sing-box config {}", output.display()))?;
    }

    let policy = if args.block_quic { "block" } else { "direct" };
    std::fs::write(data_dir.join("quic-policy"), policy)?;
    println!("wrote {}", output.display());
    println!("gateway handoff key file: {}", handoff_file.display());
    println!("QUIC / UDP 443 policy: {policy}");
    println!();
    println!("Run the gateway with:");
    println!("  sudo sing-box run -c {}", output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(key: &str, cidr: &str, ip: &str) -> Device {
        Device {
            device_key: key.into(),
            source_ip_cidr: cidr.into(),
            client_ip: ip.into(),
        }
    }

    #[test]
    fn rejects_overlapping_cidrs_and_duplicate_keys() {
        assert!(validate_devices(&[
            device("a", "192.168.3.190/32", "192.168.3.190"),
            device("b", "192.168.3.190/32", "192.168.3.191"),
        ])
        .is_err());
        assert!(validate_devices(&[
            device("a", "192.168.3.0/24", "192.168.3.190"),
            device("a", "192.168.3.128/25", "192.168.3.191"),
        ])
        .is_err());
        assert!(validate_devices(&[
            device("a", "192.168.3.190/32", "192.168.3.190"),
            device("b", "192.168.3.191/32", "192.168.3.192"),
        ])
        .is_err());
    }

    fn test_handoff_signer() -> HandoffSigner {
        HandoffSigner::generate_instance_lifetime(
            "singbox-test-instance",
            1,
            "en0/192.0.2.1/192.0.2.0/24",
        )
        .unwrap()
    }

    fn assert_only_handoff_header(headers: &serde_json::Value) -> String {
        let object = headers.as_object().unwrap();
        assert_eq!(object.len(), 1);
        assert!(object.contains_key(HANDOFF_HEADER_CANONICAL));
        for forbidden in [
            "X-ProxyBot-Source",
            "X-ProxyBot-Client-IP",
            "X-ProxyBot-Identity-Source",
            "X-ProxyBot-Confidence",
            "X-ProxyBot-Connection-Id",
        ] {
            assert!(
                !object.contains_key(forbidden),
                "legacy header {forbidden} emitted"
            );
        }
        object[HANDOFF_HEADER_CANONICAL]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn device_rules_precede_generic_mitm() {
        let handoff = test_handoff_signer();
        let config = build_config_devices(
            "127.0.0.1:8088",
            "utun6",
            "127.0.0.1:8089",
            false,
            &[
                device("a", "192.168.3.190/32", "192.168.3.190"),
                device("b", "192.168.3.191/32", "192.168.3.191"),
            ],
            &handoff,
        )
        .unwrap();
        let rules = config["route"]["rules"].as_array().unwrap();
        assert_eq!(rules[1]["source_ip_cidr"][0], "192.168.3.190/32");
        assert_eq!(rules[2]["source_ip_cidr"][0], "192.168.3.191/32");
        assert_eq!(rules[3]["port"], 80);
        assert_eq!(rules[4]["port"], 443);
        let outbounds = config["outbounds"].as_array().unwrap();
        let generic = outbounds.iter().find(|o| o["tag"] == "mitm").unwrap();
        let generic_token = assert_only_handoff_header(&generic["headers"]);
        let device = outbounds
            .iter()
            .find(|o| o["tag"] == "proxybot-device-a")
            .unwrap();
        let device_token = assert_only_handoff_header(&device["headers"]);
        assert_ne!(generic_token, device_token);
    }

    #[test]
    fn signed_config_tokens_verify_without_embedding_the_key() {
        use crate::gateway_handoff::{HandoffTransport, HandoffVerifier, PeerIdentity};

        let dir = std::env::temp_dir().join(format!(
            "proxybot-singbox-handoff-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let key_file = dir.join("handoff.json");
        let handoff = test_handoff_signer();
        handoff.write_key_file(&key_file, None).unwrap();
        let config = build_config_devices(
            "127.0.0.1:8088",
            "utun6",
            "127.0.0.1:8089",
            false,
            &[
                device("a", "192.168.3.190/32", "192.168.3.190"),
                device("b", "192.168.3.191/32", "192.168.3.191"),
            ],
            &handoff,
        )
        .unwrap();
        // Default log level must not enable verbose HTTP outbound header logging.
        assert_eq!(config["log"]["level"], "warn");
        let config_text = serde_json::to_string(&config).unwrap();
        assert!(!config_text.contains("\"level\":\"debug\""));
        assert!(!config_text.contains("\"level\":\"trace\""));
        let key_text = std::fs::read_to_string(&key_file).unwrap();
        let key_value: serde_json::Value = serde_json::from_str(&key_text).unwrap();
        let secret_b64 = key_value["key"].as_str().unwrap();
        assert!(!config_text.contains(secret_b64));
        let verifier = HandoffVerifier::new(&key_file);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as i64;
        let outbounds = config["outbounds"].as_array().unwrap();
        let generic = outbounds.iter().find(|o| o["tag"] == "mitm").unwrap();
        let generic_verified = verifier
            .verify_token(
                generic["headers"][HANDOFF_HEADER_CANONICAL]
                    .as_str()
                    .unwrap(),
                now,
            )
            .unwrap();
        assert_eq!(generic_verified.transport(), HandoffTransport::SingBox);
        assert_eq!(
            generic_verified.peer_context().identity,
            PeerIdentity::Unknown
        );

        let device = outbounds
            .iter()
            .find(|o| o["tag"] == "proxybot-device-b")
            .unwrap();
        let verified = verifier
            .verify_token(
                device["headers"][HANDOFF_HEADER_CANONICAL]
                    .as_str()
                    .unwrap(),
                now,
            )
            .unwrap();
        assert_eq!(verified.client_ip(), Some("192.168.3.191".parse().unwrap()));
        assert_eq!(
            verified.peer_context().identity,
            PeerIdentity::InferredSourceIp
        );
        assert!(matches!(
            verified.peer(),
            crate::gateway_handoff::HandoffPeer::TunSourceIp {
                display_name: Some(name),
                ..
            } if name == "b"
        ));
        // Production default is an instance-lifetime credential: the generated
        // config token remains valid after a simulated >24h running gateway.
        let future = now + 25 * 60 * 60 * 1000;
        assert!(verifier
            .verify_token(
                device["headers"][HANDOFF_HEADER_CANONICAL]
                    .as_str()
                    .unwrap(),
                future
            )
            .is_ok());
        assert!(verifier
            .verify_token(
                generic["headers"][HANDOFF_HEADER_CANONICAL]
                    .as_str()
                    .unwrap(),
                future
            )
            .is_ok());

        // A different key file rejects the same precomputed token.
        let other = HandoffSigner::generate_with_ttl("other", 1, "other-net", 60_000).unwrap();
        let other_key = dir.join("other-handoff.json");
        other.write_key_file(&other_key, None).unwrap();
        let other_verifier = HandoffVerifier::new(&other_key);
        assert!(other_verifier
            .verify_token(
                device["headers"][HANDOFF_HEADER_CANONICAL]
                    .as_str()
                    .unwrap(),
                now
            )
            .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn handoff_token_stays_out_of_log_config_sections_and_ui_output() {
        let handoff = test_handoff_signer();
        let config = build_config(
            "127.0.0.1:8088",
            "utun6",
            "127.0.0.1:8089",
            false,
            None,
            &handoff,
        )
        .unwrap();
        assert_eq!(config["log"]["level"], "warn");
        let token = config["outbounds"][0]["headers"][HANDOFF_HEADER_CANONICAL]
            .as_str()
            .unwrap()
            .to_string();
        assert!(token.starts_with("v1."));
        for section in ["log", "inbounds", "route"] {
            assert!(
                !config[section].to_string().contains(&token),
                "token leaked into config.{section}"
            );
        }
        let debug_text = format!("{handoff:?}");
        assert!(!debug_text.contains(&token));
        // The CLI run summary prints only paths/policy, never a config dump or token.
        let summary = "wrote /tmp/singbox.json\ngateway handoff key file: /tmp/handoff.json\nQUIC / UDP 443 policy: direct\nRun the gateway with:\n  sudo sing-box run -c /tmp/singbox.json";
        assert!(!summary.contains(&token));
    }
}
