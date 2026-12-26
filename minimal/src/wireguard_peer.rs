//! Self-contained WireGuard peer configuration, key lifecycle, and QR onboarding.
//!
//! This module is the MIN-18 / GW-R3 foundation for the Rust-native WireGuard
//! Gateway path. It intentionally has no runtime dependency on `wg`, `wg-quick`,
//! `wireguard-go`, Python, Node, or any external binary:
//!
//! * X25519 keys are derived with `aws-lc-rs` (RFC 7748) and encoded in the
//!   standard 32-byte WireGuard base64 format; no curve arithmetic is invented
//!   here.
//! * The server persists only its own private key plus peer public keys and the
//!   metadata needed for configuration, IP allocation, and endpoint-change hints.
//! * Device private keys, rendered device configs, and device QR payloads exist
//!   only in the one-time [`PeerDelivery`] returned by `add_peer` / `reissue_peer`
//!   / `rotate_peer_key`. They are never persisted and are redacted from Debug
//!   output; secret containers zeroize on drop.
//! * Persistence is a single atomically replaced JSON state file with mode 0600
//!   (parent directory 0700 when created) on Unix. On load, unsafe permissions,
//!   malformed JSON, unknown schema versions, invalid keys, or duplicate active
//!   identities are rejected with explicit errors.
//! * Windows persistence note: Windows ACL enforcement is **not** implemented
//!   here; this module relies on the per-user `%LOCALAPPDATA%` directory ACL and
//!   the Unix 0600/0700 checks are not a cross-platform security guarantee. The
//!   CLI is exposed under `proxybot gateway peer` on macOS (Gateway Beta); do
//!   not overstate Windows file-permission security.
//! * DNS and IPv4-first defaults: a new state defaults `dns` to the server
//!   tunnel address (`DEFAULT_SERVER_TUNNEL_IP` = `10.7.0.1`), so generated
//!   device configs contain `DNS = 10.7.0.1` and device DNS does not bypass the
//!   ProxyBot DNS policy. Explicit custom `dns` values in the server config are
//!   preserved. `DEFAULT_DEVICE_ALLOWED_IP` remains IPv4-first (`0.0.0.0/0`);
//!   this module does **not** claim IPv6 no-leak safety. IPv6 routing/DNS/no-leak
//!   closure belongs to MIN-17 / R2+R5 netstack and no-leak validation.
//!
//! ## Integration assumptions for MIN-16 / R2
//!
//! * R2 / MIN-16 owns the WireGuard transport/socket/TUN side and supplies the
//!   data directory. Recommended state path: `<data-dir>/wireguard/peers.json`.
//!   This module does not read `PROXYBOT_DATA_DIR` itself so it stays testable
//!   and mergeable in isolation.
//! * [`WireGuardPeerManager::runtime_material`] returns the server private key,
//!   server tunnel address/listen port, active peer public keys, tunnel IPs and
//!   per-peer AllowedIPs for the transport implementation.
//! * The transport must reject any handshake whose peer public key is not in
//!   the active peer list; [`WireGuardPeerManager::is_public_key_authorized`] is
//!   the authoritative helper. A revoked/reissued peer removes the old public
//!   key from the persisted active set immediately.
//! * The caller supplies the current LAN IPv4/IPv6 address (for example from
//!   `platform::lan_ip`) when automatic endpoint mode is used; an explicit
//!   endpoint host in [`WireGuardServerConfig::endpoint`] overrides it.
//! * `rotate_server_key` rotates the server keypair in place. Existing peer
//!   public keys stay in the server state, but existing device configs embed the
//!   old server public key and therefore must be reissued (the rotation result
//!   lists the active peers that need reissue).
//!
//! ## CLI surface (macOS Gateway Beta)
//!
//! `proxybot gateway peer` exposes `list`, `add`, `rename`, `revoke`, `reissue`,
//! `rotate-key`, `rotate-server`, `endpoint-hints`, and `server-config`. State
//! defaults to `<data-dir>/wireguard/peers.json` and can be overridden with
//! `--state`. `add`/`reissue`/`rotate-key` write the one-time device private
//! key, config, and optional QR (`--qr terminal|svg|none`) to stdout only and
//! write no log file; `list`/`rename`/`revoke`/`rotate-server` print public
//! metadata only; `server-config` prints the server private key to stdout with
//! an explicit stderr warning. `--endpoint-host`/`--endpoint-port`/`--listen-port`
//! are persisted when initializing a new state file and must match an existing
//! state file when supplied.
//!
//! Real device onboarding (scanning the QR on an actual phone and completing a
//! handshake) belongs to MIN-24; this module only generates and verifies the
//! configuration/key/QR artifacts and unit-tests their properties.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use qrcode::render::svg;
use qrcode::render::unicode::Dense1x2;
use qrcode::{EcLevel, QrCode};
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashSet;
use std::fmt::{self, Write as _};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize, Zeroizing};

pub const WIREGUARD_SCHEMA_VERSION: u32 = 1;
pub const DEFAULT_LISTEN_PORT: u16 = 51820;
pub const DEFAULT_SERVER_TUNNEL_IP: Ipv4Addr = Ipv4Addr::new(10, 7, 0, 1);
pub const DEFAULT_TUNNEL_PREFIX: u8 = 24;
/// IPv4-first device AllowedIPs default. This is NOT an IPv6 no-leak claim:
/// IPv6 routing/DNS/no-leak enforcement belongs to MIN-17 / R2+R5 validation.
pub const DEFAULT_DEVICE_ALLOWED_IP: &str = "0.0.0.0/0";
pub const DEFAULT_PERSISTENT_KEEPALIVE: u16 = 25;

const X25519_KEY_LEN: usize = 32;
const X25519_B64_LEN: usize = 44;
const MAX_STATE_BYTES: usize = 4 * 1024 * 1024;
const MAX_PEER_NAME_CHARS: usize = 64;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Errors returned by the WireGuard peer manager. Messages never include private
/// key material or device config/QR payloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireGuardError {
    Io {
        context: &'static str,
        message: String,
    },
    Crypto(&'static str),
    InvalidKey(&'static str),
    InvalidName(&'static str),
    DuplicateName(String),
    InvalidConfig(String),
    ConfigConflict(String),
    PeerNotFound(String),
    PeerRevoked(String),
    AddressPoolExhausted,
    CorruptState(String),
    UnsupportedSchema(u32),
    InsecurePermissions {
        path: PathBuf,
        mode: u32,
    },
    MissingEndpointHost,
    Qr(String),
}

impl fmt::Display for WireGuardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { context, message } => write!(f, "{context}: {message}"),
            Self::Crypto(message) => write!(f, "cryptographic operation failed: {message}"),
            Self::InvalidKey(message) => write!(f, "invalid WireGuard key: {message}"),
            Self::InvalidName(message) => write!(f, "invalid peer name: {message}"),
            Self::DuplicateName(name) => write!(f, "peer name already exists: {name}"),
            Self::InvalidConfig(message) => write!(f, "invalid WireGuard configuration: {message}"),
            Self::ConfigConflict(message) => {
                write!(f, "stored WireGuard configuration conflict: {message}")
            }
            Self::PeerNotFound(id) => write!(f, "WireGuard peer not found: {id}"),
            Self::PeerRevoked(id) => write!(f, "WireGuard peer is revoked: {id}"),
            Self::AddressPoolExhausted => f.write_str("WireGuard tunnel address pool is exhausted"),
            Self::CorruptState(message) => write!(f, "corrupt WireGuard state: {message}"),
            Self::UnsupportedSchema(version) => {
                write!(f, "unsupported WireGuard state schema version {version}")
            }
            Self::InsecurePermissions { path, mode } => write!(
                f,
                "insecure permissions 0o{mode:o} on {} (expected no group/other access)",
                path.display()
            ),
            Self::MissingEndpointHost => {
                f.write_str("automatic WireGuard endpoint requires the current LAN IP")
            }
            Self::Qr(message) => write!(f, "could not generate WireGuard QR code: {message}"),
        }
    }
}

impl std::error::Error for WireGuardError {}

fn io_error(context: &'static str, error: impl fmt::Display) -> WireGuardError {
    WireGuardError::Io {
        context,
        message: error.to_string(),
    }
}

/// Redacted holder for sensitive text (private keys, device configs, QR payloads).
pub struct SecretString {
    inner: Zeroizing<String>,
}

impl SecretString {
    fn new(value: String) -> Self {
        Self {
            inner: Zeroizing::new(value),
        }
    }

    /// Explicitly expose the secret for one-time delivery or config rendering.
    pub fn expose(&self) -> &str {
        self.inner.as_str()
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretString(<redacted>)")
    }
}

fn clamp_x25519_scalar(bytes: &mut [u8; X25519_KEY_LEN]) {
    // Standard Curve25519 clamping used by WireGuard key generation (RFC 7748
    // also clamps internally; storing clamped bits matches `wg genkey`).
    bytes[0] &= 0b1111_1000;
    bytes[31] &= 0b0111_1111;
    bytes[31] |= 0b0100_0000;
}

fn encode_key_stack(
    bytes: &[u8; X25519_KEY_LEN],
) -> Result<Zeroizing<[u8; X25519_B64_LEN]>, String> {
    let mut buffer = Zeroizing::new([0u8; X25519_B64_LEN]);
    let len = BASE64
        .encode_slice(bytes, &mut buffer[..])
        .map_err(|error| error.to_string())?;
    if len != X25519_B64_LEN {
        return Err("unexpected base64 key length".to_string());
    }
    Ok(buffer)
}

fn decode_key_base64(encoded: &str) -> Result<[u8; X25519_KEY_LEN], WireGuardError> {
    if encoded.len() != X25519_B64_LEN || encoded.chars().any(|c| c.is_whitespace()) {
        return Err(WireGuardError::InvalidKey(
            "expected 44-character base64 X25519 key",
        ));
    }
    let mut decoded = Zeroizing::new(
        BASE64
            .decode(encoded.as_bytes())
            .map_err(|_| WireGuardError::InvalidKey("invalid base64 key encoding"))?,
    );
    if decoded.len() != X25519_KEY_LEN {
        return Err(WireGuardError::InvalidKey(
            "decoded key must be exactly 32 bytes",
        ));
    }
    let mut bytes = [0u8; X25519_KEY_LEN];
    bytes.copy_from_slice(&decoded);
    decoded.zeroize();
    if bytes.iter().all(|byte| *byte == 0) {
        bytes.zeroize();
        return Err(WireGuardError::InvalidKey("all-zero key is not valid"));
    }
    Ok(bytes)
}

/// A 32-byte X25519 private key. Zeroized on drop and redacted in Debug output.
pub struct WireGuardKey {
    bytes: [u8; X25519_KEY_LEN],
}

impl WireGuardKey {
    /// Generate a fresh X25519 private key using the OS-backed `aws-lc-rs` RNG,
    /// then clamp the stored bits as WireGuard key generation does.
    pub fn generate() -> Result<Self, WireGuardError> {
        let mut bytes = Zeroizing::new([0u8; X25519_KEY_LEN]);
        aws_lc_rs::rand::fill(&mut bytes[..])
            .map_err(|_| WireGuardError::Crypto("OS random generation failed"))?;
        clamp_x25519_scalar(&mut bytes);
        Ok(Self { bytes: *bytes })
    }

    /// Construct a private key from exactly 32 raw bytes.
    pub fn from_bytes(bytes: [u8; X25519_KEY_LEN]) -> Result<Self, WireGuardError> {
        if bytes.iter().all(|byte| *byte == 0) {
            return Err(WireGuardError::InvalidKey("all-zero key is not valid"));
        }
        Ok(Self { bytes })
    }

    /// Decode a WireGuard private key from standard padded base64.
    pub fn from_base64(encoded: &str) -> Result<Self, WireGuardError> {
        let bytes = decode_key_base64(encoded)?;
        Self::from_bytes(bytes)
    }

    /// Encode the private key as base64 in a redacted, zeroizing container.
    pub fn to_base64(&self) -> SecretString {
        SecretString::new(BASE64.encode(self.bytes))
    }

    /// Derive the WireGuard public key using `aws-lc-rs` X25519.
    pub fn public_key(&self) -> Result<WireGuardPublicKey, WireGuardError> {
        let private = aws_lc_rs::agreement::PrivateKey::from_private_key(
            &aws_lc_rs::agreement::X25519,
            &self.bytes,
        )
        .map_err(|_| WireGuardError::Crypto("X25519 private key import failed"))?;
        let public = private
            .compute_public_key()
            .map_err(|_| WireGuardError::Crypto("X25519 public key derivation failed"))?;
        let raw = public.as_ref();
        let bytes: [u8; X25519_KEY_LEN] = raw
            .try_into()
            .map_err(|_| WireGuardError::Crypto("unexpected X25519 public key length"))?;
        WireGuardPublicKey::from_bytes(bytes)
    }
}

impl Drop for WireGuardKey {
    fn drop(&mut self) {
        self.bytes.zeroize();
    }
}

impl fmt::Debug for WireGuardKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("WireGuardKey(<redacted>)")
    }
}

impl Serialize for WireGuardKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let buffer = encode_key_stack(&self.bytes).map_err(serde::ser::Error::custom)?;
        let text = std::str::from_utf8(&buffer[..]).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(text)
    }
}

struct WireGuardKeyVisitor;

impl<'de> Visitor<'de> for WireGuardKeyVisitor {
    type Value = WireGuardKey;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a base64-encoded 32-byte X25519 private key")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        WireGuardKey::from_base64(value).map_err(E::custom)
    }
}

impl<'de> Deserialize<'de> for WireGuardKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_str(WireGuardKeyVisitor)
    }
}

/// A 32-byte X25519 public key in WireGuard base64 format.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WireGuardPublicKey {
    bytes: [u8; X25519_KEY_LEN],
}

impl WireGuardPublicKey {
    fn from_bytes(bytes: [u8; X25519_KEY_LEN]) -> Result<Self, WireGuardError> {
        if bytes.iter().all(|byte| *byte == 0) {
            return Err(WireGuardError::InvalidKey(
                "all-zero public key is not valid",
            ));
        }
        Ok(Self { bytes })
    }

    /// Decode a WireGuard public key from standard padded base64.
    pub fn from_base64(encoded: &str) -> Result<Self, WireGuardError> {
        let bytes = decode_key_base64(encoded)?;
        Self::from_bytes(bytes)
    }

    /// Encode as standard padded base64.
    pub fn to_base64(&self) -> String {
        BASE64.encode(self.as_bytes())
    }

    pub fn as_bytes(&self) -> &[u8; X25519_KEY_LEN] {
        &self.bytes
    }
}

impl fmt::Debug for WireGuardPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "WireGuardPublicKey({})", self.to_base64())
    }
}

impl fmt::Display for WireGuardPublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_base64())
    }
}

impl Serialize for WireGuardPublicKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_base64())
    }
}

struct WireGuardPublicKeyVisitor;

impl<'de> Visitor<'de> for WireGuardPublicKeyVisitor {
    type Value = WireGuardPublicKey;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a base64-encoded 32-byte X25519 public key")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        WireGuardPublicKey::from_base64(value).map_err(E::custom)
    }
}

impl<'de> Deserialize<'de> for WireGuardPublicKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_str(WireGuardPublicKeyVisitor)
    }
}

/// Endpoint override configuration for device configs.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct EndpointConfig {
    /// Explicit host override (IPv4, IPv6, or hostname). `None` means auto LAN IP.
    #[serde(default)]
    pub host: Option<String>,
    /// Override UDP port; defaults to `listen_port` when absent.
    #[serde(default)]
    pub port: Option<u16>,
}

/// Persisted/configured server settings shared by peer management and transport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireGuardServerConfig {
    pub listen_port: u16,
    pub server_tunnel_ip: Ipv4Addr,
    pub tunnel_prefix: u8,
    #[serde(default)]
    pub dns: Vec<IpAddr>,
    #[serde(default = "default_device_allowed_ips")]
    pub device_allowed_ips: Vec<String>,
    #[serde(default)]
    pub endpoint: EndpointConfig,
    #[serde(default = "default_persistent_keepalive")]
    pub persistent_keepalive: Option<u16>,
}

fn default_device_allowed_ips() -> Vec<String> {
    vec![DEFAULT_DEVICE_ALLOWED_IP.to_string()]
}

fn default_persistent_keepalive() -> Option<u16> {
    Some(DEFAULT_PERSISTENT_KEEPALIVE)
}

impl Default for WireGuardServerConfig {
    fn default() -> Self {
        Self {
            listen_port: DEFAULT_LISTEN_PORT,
            server_tunnel_ip: DEFAULT_SERVER_TUNNEL_IP,
            tunnel_prefix: DEFAULT_TUNNEL_PREFIX,
            // Default device DNS points at the ProxyBot server tunnel address so
            // DNS is routed through the tunnel and does not bypass DNS policy.
            // Explicit custom `dns` values remain respected.
            dns: vec![IpAddr::V4(DEFAULT_SERVER_TUNNEL_IP)],
            device_allowed_ips: default_device_allowed_ips(),
            endpoint: EndpointConfig::default(),
            persistent_keepalive: Some(DEFAULT_PERSISTENT_KEEPALIVE),
        }
    }
}

impl WireGuardServerConfig {
    /// Validate all settings, returning an explicit configuration error.
    pub fn validate(&self) -> Result<(), WireGuardError> {
        if self.listen_port == 0 {
            return Err(WireGuardError::InvalidConfig(
                "listen_port must be non-zero".to_string(),
            ));
        }
        if self.endpoint.port == Some(0) {
            return Err(WireGuardError::InvalidConfig(
                "endpoint.port must be non-zero".to_string(),
            ));
        }
        if !(8..=30).contains(&self.tunnel_prefix) {
            return Err(WireGuardError::InvalidConfig(
                "tunnel_prefix must be between 8 and 30".to_string(),
            ));
        }
        let mask = tunnel_mask(self.tunnel_prefix);
        let server = u32::from(self.server_tunnel_ip);
        let network = server & mask;
        let broadcast = network | !mask;
        if server == network || server == broadcast {
            return Err(WireGuardError::InvalidConfig(
                "server_tunnel_ip must be a usable host address in the tunnel subnet".to_string(),
            ));
        }

        let mut seen_dns = HashSet::new();
        for ip in &self.dns {
            if !seen_dns.insert(*ip) {
                return Err(WireGuardError::InvalidConfig(
                    "duplicate DNS server address".to_string(),
                ));
            }
        }

        if self.device_allowed_ips.is_empty() {
            return Err(WireGuardError::InvalidConfig(
                "device_allowed_ips must not be empty".to_string(),
            ));
        }
        let mut seen_allowed = HashSet::new();
        for allowed in &self.device_allowed_ips {
            validate_allowed_ip_cidr(allowed)?;
            if !seen_allowed.insert(allowed.as_str()) {
                return Err(WireGuardError::InvalidConfig(
                    "duplicate device_allowed_ips entry".to_string(),
                ));
            }
        }

        if let Some(host) = &self.endpoint.host {
            validate_endpoint_host(host)?;
        }
        Ok(())
    }

    /// Resolve the device-facing endpoint, using the explicit override or the
    /// caller-supplied current LAN address.
    pub fn effective_endpoint(
        &self,
        current_lan_ip: Option<&str>,
    ) -> Result<ResolvedEndpoint, WireGuardError> {
        self.validate()?;
        let port = self.endpoint.port.unwrap_or(self.listen_port);
        if let Some(host) = self.endpoint.host.as_deref() {
            validate_endpoint_host(host)?;
            return Ok(ResolvedEndpoint {
                host: host.to_string(),
                port,
                automatic: false,
            });
        }
        let raw = current_lan_ip.ok_or(WireGuardError::MissingEndpointHost)?;
        if raw.trim() != raw {
            return Err(WireGuardError::InvalidConfig(
                "current LAN IP must not contain surrounding whitespace".to_string(),
            ));
        }
        let parsed: IpAddr = raw.parse().map_err(|_| {
            WireGuardError::InvalidConfig(
                "current LAN IP must be a valid IPv4 or IPv6 address".to_string(),
            )
        })?;
        Ok(ResolvedEndpoint {
            host: parsed.to_string(),
            port,
            automatic: true,
        })
    }

    fn server_address_cidr(&self) -> String {
        format!("{}/{}", self.server_tunnel_ip, self.tunnel_prefix)
    }
}

/// Resolved device-facing endpoint and whether it came from automatic LAN IP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedEndpoint {
    pub host: String,
    pub port: u16,
    pub automatic: bool,
}

impl ResolvedEndpoint {
    /// Render `host:port`, bracketing IPv6 literals.
    pub fn host_port(&self) -> String {
        format_host_port(&self.host, self.port)
    }
}

fn format_host_port(host: &str, port: u16) -> String {
    if let Ok(ipv6) = host.parse::<Ipv6Addr>() {
        format!("[{ipv6}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn tunnel_mask(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        !0u32 << (32 - u32::from(prefix))
    }
}

fn validate_allowed_ip_cidr(value: &str) -> Result<(), WireGuardError> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(WireGuardError::InvalidConfig(
            "AllowedIPs entries must be non-empty CIDRs without whitespace".to_string(),
        ));
    }
    let (ip_part, prefix_part) = value.split_once('/').ok_or_else(|| {
        WireGuardError::InvalidConfig("AllowedIPs entry is missing /prefix".to_string())
    })?;
    let ip: IpAddr = ip_part.parse().map_err(|_| {
        WireGuardError::InvalidConfig("AllowedIPs entry has an invalid IP address".to_string())
    })?;
    let prefix: u8 = prefix_part.parse().map_err(|_| {
        WireGuardError::InvalidConfig("AllowedIPs entry has an invalid prefix length".to_string())
    })?;
    let max_prefix = if ip.is_ipv4() { 32 } else { 128 };
    if prefix > max_prefix {
        return Err(WireGuardError::InvalidConfig(format!(
            "AllowedIPs prefix exceeds {max_prefix}"
        )));
    }
    Ok(())
}

fn validate_endpoint_host(host: &str) -> Result<(), WireGuardError> {
    if host.is_empty()
        || host.trim() != host
        || host.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(WireGuardError::InvalidConfig(
            "endpoint host must be non-empty without whitespace".to_string(),
        ));
    }
    if host.parse::<IpAddr>().is_ok() {
        return Ok(());
    }
    if host.len() > 253
        || host.contains(':')
        || host.contains('/')
        || host.contains('[')
        || host.contains(']')
        || host.contains('@')
    {
        return Err(WireGuardError::InvalidConfig(
            "endpoint host is not a valid IP or hostname".to_string(),
        ));
    }
    for label in host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(WireGuardError::InvalidConfig(
                "endpoint host contains an invalid hostname label".to_string(),
            ));
        }
    }
    Ok(())
}

fn validate_peer_name(name: &str) -> Result<String, WireGuardError> {
    if name.trim() != name || name.is_empty() {
        return Err(WireGuardError::InvalidName(
            "name must be non-empty without leading/trailing whitespace",
        ));
    }
    if name.chars().count() > MAX_PEER_NAME_CHARS {
        return Err(WireGuardError::InvalidName("name exceeds 64 characters"));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err(WireGuardError::InvalidName(
            "name must not contain control characters or newlines",
        ));
    }
    Ok(name.to_string())
}

/// Peer lifecycle status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeerStatus {
    Active,
    Revoked,
}

/// Public (non-secret) summary of a peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PeerSummary {
    pub id: String,
    pub name: String,
    pub status: PeerStatus,
    pub tunnel_ip: Ipv4Addr,
    pub public_key: Option<String>,
    pub generation: u32,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
    pub issued_endpoint: String,
    pub issued_endpoint_auto: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PeerRecord {
    id: String,
    name: String,
    status: PeerStatus,
    public_key: Option<WireGuardPublicKey>,
    tunnel_ip: Ipv4Addr,
    created_at_ms: i64,
    updated_at_ms: i64,
    generation: u32,
    issued_endpoint_host: String,
    issued_endpoint_port: u16,
    issued_endpoint_auto: bool,
}

impl PeerRecord {
    fn summary(&self) -> PeerSummary {
        PeerSummary {
            id: self.id.clone(),
            name: self.name.clone(),
            status: self.status,
            tunnel_ip: self.tunnel_ip,
            public_key: self.public_key.as_ref().map(WireGuardPublicKey::to_base64),
            generation: self.generation,
            created_at_ms: self.created_at_ms,
            updated_at_ms: self.updated_at_ms,
            issued_endpoint: format_host_port(
                &self.issued_endpoint_host,
                self.issued_endpoint_port,
            ),
            issued_endpoint_auto: self.issued_endpoint_auto,
        }
    }
}

/// One-time device delivery: private key, standard WireGuard config, and QR data.
///
/// This value is intentionally not persisted and not serializable. Its Debug
/// output redacts the private key/config/QR fields; the caller must display or
/// transfer it once. Dropping it zeroizes the secret containers. Calling
/// `reissue_peer` or `rotate_peer_key` creates a new device keypair and removes
/// the old public key from the server's active set immediately.
#[must_use = "one-time WireGuard device delivery must be shown to the user once; it is not persisted"]
pub struct PeerDelivery {
    peer: PeerSummary,
    private_key: SecretString,
    config_text: SecretString,
    qr_svg: SecretString,
    qr_terminal: SecretString,
    server_public_key: String,
    endpoint: ResolvedEndpoint,
}

impl PeerDelivery {
    pub fn peer(&self) -> &PeerSummary {
        &self.peer
    }

    /// One-time device private key (standard WireGuard base64).
    pub fn device_private_key_base64(&self) -> &str {
        self.private_key.expose()
    }

    /// Standard WireGuard `[Interface]`/`[Peer]` device configuration text.
    pub fn config_text(&self) -> &str {
        self.config_text.expose()
    }

    /// SVG QR code encoding `config_text` (contains the device private key).
    pub fn qr_svg(&self) -> &str {
        self.qr_svg.expose()
    }

    /// UTF-8 terminal QR code encoding `config_text` (contains the private key).
    pub fn qr_terminal(&self) -> &str {
        self.qr_terminal.expose()
    }

    pub fn server_public_key(&self) -> &str {
        &self.server_public_key
    }

    pub fn endpoint(&self) -> &ResolvedEndpoint {
        &self.endpoint
    }
}

impl fmt::Debug for PeerDelivery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PeerDelivery")
            .field("peer", &self.peer)
            .field("endpoint", &self.endpoint)
            .field("server_public_key", &self.server_public_key)
            .field("device_private_key", &"<redacted>")
            .field("config_text", &"<redacted>")
            .field("qr_svg", &"<redacted>")
            .field("qr_terminal", &"<redacted>")
            .finish()
    }
}

/// Result of rotating the server keypair.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ServerRotation {
    pub previous_server_public_key: String,
    pub server_public_key: String,
    pub server_key_generation: u32,
    /// Active peers whose device configs still embed the previous server key.
    pub reissue_required_peers: Vec<PeerSummary>,
}

/// Information needed to warn a user that a device config's endpoint is stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EndpointChangeHint {
    pub peer_id: String,
    pub peer_name: String,
    pub issued_endpoint: String,
    pub current_endpoint: String,
    pub issued_endpoint_auto: bool,
    pub current_endpoint_auto: bool,
    pub message: String,
}

/// Runtime material for the transport layer (MIN-16 / R2). Debug redacts the
/// server private key.
pub struct WireGuardRuntimeMaterial {
    pub listen_port: u16,
    pub server_address: String,
    pub server_public_key: String,
    pub peers: Vec<WireGuardRuntimePeer>,
    server_private_key: SecretString,
}

impl WireGuardRuntimeMaterial {
    /// Server private key in WireGuard base64 (only for the local transport).
    pub fn server_private_key_base64(&self) -> &str {
        self.server_private_key.expose()
    }
}

impl fmt::Debug for WireGuardRuntimeMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuardRuntimeMaterial")
            .field("listen_port", &self.listen_port)
            .field("server_address", &self.server_address)
            .field("server_public_key", &self.server_public_key)
            .field("peers", &self.peers)
            .field("server_private_key", &"<redacted>")
            .finish()
    }
}

/// Active peer view for transport setup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WireGuardRuntimePeer {
    pub id: String,
    pub name: String,
    pub public_key: String,
    pub tunnel_ip: Ipv4Addr,
    pub allowed_ips: Vec<String>,
}

#[derive(Serialize)]
struct StoredStateRef<'a> {
    schema_version: u32,
    server_key_generation: u32,
    config: &'a WireGuardServerConfig,
    server_private_key: &'a WireGuardKey,
    peers: &'a [PeerRecord],
}

#[derive(Deserialize)]
struct StoredState {
    schema_version: u32,
    #[serde(default = "default_server_key_generation")]
    server_key_generation: u32,
    config: WireGuardServerConfig,
    server_private_key: WireGuardKey,
    #[serde(default)]
    peers: Vec<PeerRecord>,
}

fn default_server_key_generation() -> u32 {
    1
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

fn random_bytes<const N: usize>() -> Result<[u8; N], WireGuardError> {
    let mut bytes = Zeroizing::new([0u8; N]);
    aws_lc_rs::rand::fill(&mut bytes[..])
        .map_err(|_| WireGuardError::Crypto("OS random generation failed"))?;
    Ok(*bytes)
}

fn random_peer_id() -> Result<String, WireGuardError> {
    let bytes = random_bytes::<8>()?;
    let mut out = String::with_capacity(16);
    for byte in bytes {
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

/// Manages server key, peer public keys/metadata, config rendering, and QR
/// generation for the Rust-native WireGuard gateway path.
pub struct WireGuardPeerManager {
    path: PathBuf,
    schema_version: u32,
    config: WireGuardServerConfig,
    server_key: WireGuardKey,
    server_public_key: WireGuardPublicKey,
    server_key_generation: u32,
    peers: Vec<PeerRecord>,
}

impl fmt::Debug for WireGuardPeerManager {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WireGuardPeerManager")
            .field("path", &self.path)
            .field("schema_version", &self.schema_version)
            .field("config", &self.config)
            .field("server_public_key", &self.server_public_key.to_base64())
            .field("server_key_generation", &self.server_key_generation)
            .field("peer_count", &self.peers.len())
            .field("server_private_key", &"<redacted>")
            .finish()
    }
}

impl WireGuardPeerManager {
    /// Open an existing state file (validating permissions/schema/config), or
    /// initialize a new server key and state file when the path does not exist.
    pub fn open_or_init(
        path: impl AsRef<Path>,
        config: WireGuardServerConfig,
    ) -> Result<Self, WireGuardError> {
        config.validate()?;
        let path = path.as_ref().to_path_buf();
        if path.exists() {
            return Self::load_existing(path, Some(config));
        }
        let server_key = WireGuardKey::generate()?;
        let server_public_key = server_key.public_key()?;
        let peers = Vec::new();
        let schema_version = WIREGUARD_SCHEMA_VERSION;
        let server_key_generation = 1;
        write_state_atomic(
            &path,
            &StoredStateRef {
                schema_version,
                server_key_generation,
                config: &config,
                server_private_key: &server_key,
                peers: &peers,
            },
        )?;
        Ok(Self {
            path,
            schema_version,
            config,
            server_key,
            server_public_key,
            server_key_generation,
            peers,
        })
    }

    /// Open an existing state file without overriding its persisted config.
    /// Useful for read/management commands and CLI operations that must keep
    /// the stored endpoint/listen settings.
    pub fn open_existing(path: impl AsRef<Path>) -> Result<Self, WireGuardError> {
        let path = path.as_ref().to_path_buf();
        if !path.exists() {
            return Err(WireGuardError::Io {
                context: "open WireGuard state",
                message: format!("state file not found: {}", path.display()),
            });
        }
        Self::load_existing(path, None)
    }

    fn load_existing(
        path: PathBuf,
        requested_config: Option<WireGuardServerConfig>,
    ) -> Result<Self, WireGuardError> {
        let metadata =
            fs::metadata(&path).map_err(|error| io_error("stat WireGuard state", error))?;
        if !metadata.is_file() {
            return Err(WireGuardError::CorruptState(
                "state path is not a regular file".to_string(),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = metadata.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                return Err(WireGuardError::InsecurePermissions { path, mode });
            }
        }
        #[cfg(not(unix))]
        let _ = metadata;

        let bytes = Zeroizing::new(
            fs::read(&path).map_err(|error| io_error("read WireGuard state", error))?,
        );
        if bytes.is_empty() {
            return Err(WireGuardError::CorruptState(
                "state file is empty".to_string(),
            ));
        }
        if bytes.len() > MAX_STATE_BYTES {
            return Err(WireGuardError::CorruptState(
                "state file exceeds size limit".to_string(),
            ));
        }
        let stored: StoredState = serde_json::from_slice(&bytes).map_err(|error| {
            WireGuardError::CorruptState(format!("invalid state JSON: {error}"))
        })?;
        if stored.schema_version != WIREGUARD_SCHEMA_VERSION {
            return Err(WireGuardError::UnsupportedSchema(stored.schema_version));
        }
        if stored.server_key_generation == 0 {
            return Err(WireGuardError::CorruptState(
                "server_key_generation must be non-zero".to_string(),
            ));
        }
        if let Err(error) = stored.config.validate() {
            return Err(WireGuardError::CorruptState(format!(
                "stored configuration is invalid: {error}"
            )));
        }
        if let Some(requested_config) = requested_config {
            if stored.config != requested_config {
                return Err(WireGuardError::ConfigConflict(
                    "persisted settings differ from the requested server configuration".to_string(),
                ));
            }
        }
        let server_public_key = stored.server_private_key.public_key().map_err(|_| {
            WireGuardError::CorruptState("stored server private key is invalid".to_string())
        })?;
        validate_persisted_peers(&stored.peers, &stored.config, &server_public_key)?;
        Ok(Self {
            path,
            schema_version: stored.schema_version,
            config: stored.config,
            server_key: stored.server_private_key,
            server_public_key,
            server_key_generation: stored.server_key_generation,
            peers: stored.peers,
        })
    }

    pub fn config(&self) -> &WireGuardServerConfig {
        &self.config
    }

    pub fn state_path(&self) -> &Path {
        &self.path
    }

    pub fn server_key_generation(&self) -> u32 {
        self.server_key_generation
    }

    pub fn server_public_key(&self) -> String {
        self.server_public_key.to_base64()
    }

    /// List all peers (active and revoked) with public metadata only.
    pub fn list_peers(&self) -> Vec<PeerSummary> {
        self.peers.iter().map(PeerRecord::summary).collect()
    }

    pub fn get_peer(&self, id: &str) -> Result<PeerSummary, WireGuardError> {
        self.peer_index(id).map(|index| self.peers[index].summary())
    }

    fn peer_index(&self, id: &str) -> Result<usize, WireGuardError> {
        self.peers
            .iter()
            .position(|peer| peer.id == id)
            .ok_or_else(|| WireGuardError::PeerNotFound(id.to_string()))
    }

    fn ensure_unique_name(
        &self,
        name: &str,
        exclude_index: Option<usize>,
    ) -> Result<(), WireGuardError> {
        let needle = name.to_lowercase();
        for (index, peer) in self.peers.iter().enumerate() {
            if Some(index) == exclude_index {
                continue;
            }
            if peer.name.to_lowercase() == needle {
                return Err(WireGuardError::DuplicateName(name.to_string()));
            }
        }
        Ok(())
    }

    fn allocate_tunnel_ip(&self) -> Result<Ipv4Addr, WireGuardError> {
        let mask = tunnel_mask(self.config.tunnel_prefix);
        let server = u32::from(self.config.server_tunnel_ip);
        let network = server & mask;
        let broadcast = network | !mask;
        let active: HashSet<Ipv4Addr> = self
            .peers
            .iter()
            .filter(|peer| peer.status == PeerStatus::Active)
            .map(|peer| peer.tunnel_ip)
            .collect();
        let mut candidate = network.wrapping_add(1);
        while candidate < broadcast {
            let ip = Ipv4Addr::from(candidate);
            if ip != self.config.server_tunnel_ip && !active.contains(&ip) {
                return Ok(ip);
            }
            candidate = candidate
                .checked_add(1)
                .ok_or(WireGuardError::AddressPoolExhausted)?;
        }
        Err(WireGuardError::AddressPoolExhausted)
    }

    fn persist_candidate(
        &self,
        server_key_generation: u32,
        server_key: &WireGuardKey,
        peers: &[PeerRecord],
    ) -> Result<(), WireGuardError> {
        write_state_atomic(
            &self.path,
            &StoredStateRef {
                schema_version: self.schema_version,
                server_key_generation,
                config: &self.config,
                server_private_key: server_key,
                peers,
            },
        )
    }

    /// Add a peer and return its one-time device delivery.
    pub fn add_peer(
        &mut self,
        name: &str,
        current_lan_ip: Option<&str>,
    ) -> Result<PeerDelivery, WireGuardError> {
        let name = validate_peer_name(name)?;
        self.ensure_unique_name(&name, None)?;
        let endpoint = self.config.effective_endpoint(current_lan_ip)?;
        let tunnel_ip = self.allocate_tunnel_ip()?;
        let device_key = WireGuardKey::generate()?;
        let public_key = device_key.public_key()?;
        let id = loop {
            let candidate = random_peer_id()?;
            if !self.peers.iter().any(|peer| peer.id == candidate) {
                break candidate;
            }
        };
        let now = now_ms();
        let record = PeerRecord {
            id,
            name,
            status: PeerStatus::Active,
            public_key: Some(public_key),
            tunnel_ip,
            created_at_ms: now,
            updated_at_ms: now,
            generation: 1,
            issued_endpoint_host: endpoint.host.clone(),
            issued_endpoint_port: endpoint.port,
            issued_endpoint_auto: endpoint.automatic,
        };
        let summary = record.summary();
        let delivery = self.build_delivery(summary, &device_key, endpoint)?;
        let mut candidate_peers = self.peers.clone();
        candidate_peers.push(record);
        self.persist_candidate(
            self.server_key_generation,
            &self.server_key,
            &candidate_peers,
        )?;
        self.peers = candidate_peers;
        Ok(delivery)
    }

    /// Rename an existing peer (active or revoked); names are unique ignoring case.
    pub fn rename_peer(&mut self, id: &str, new_name: &str) -> Result<PeerSummary, WireGuardError> {
        let new_name = validate_peer_name(new_name)?;
        let index = self.peer_index(id)?;
        self.ensure_unique_name(&new_name, Some(index))?;
        let mut candidate_peers = self.peers.clone();
        candidate_peers[index].name = new_name;
        candidate_peers[index].updated_at_ms = now_ms();
        self.persist_candidate(
            self.server_key_generation,
            &self.server_key,
            &candidate_peers,
        )?;
        self.peers = candidate_peers;
        Ok(self.peers[index].summary())
    }

    /// Revoke a peer: remove its public key immediately and free its tunnel IP.
    /// Revoking an already revoked peer is idempotent.
    pub fn revoke_peer(&mut self, id: &str) -> Result<PeerSummary, WireGuardError> {
        let index = self.peer_index(id)?;
        if self.peers[index].status == PeerStatus::Revoked {
            return Ok(self.peers[index].summary());
        }
        let mut candidate_peers = self.peers.clone();
        candidate_peers[index].status = PeerStatus::Revoked;
        candidate_peers[index].public_key = None;
        candidate_peers[index].updated_at_ms = now_ms();
        self.persist_candidate(
            self.server_key_generation,
            &self.server_key,
            &candidate_peers,
        )?;
        self.peers = candidate_peers;
        Ok(self.peers[index].summary())
    }

    /// Reissue an active peer's device configuration by generating a new device
    /// keypair. The old public key is removed from the active set before return.
    pub fn reissue_peer(
        &mut self,
        id: &str,
        current_lan_ip: Option<&str>,
    ) -> Result<PeerDelivery, WireGuardError> {
        self.replace_peer_key(id, current_lan_ip)
    }

    /// Rotate an active peer's device keypair (same semantics as `reissue_peer`).
    pub fn rotate_peer_key(
        &mut self,
        id: &str,
        current_lan_ip: Option<&str>,
    ) -> Result<PeerDelivery, WireGuardError> {
        self.replace_peer_key(id, current_lan_ip)
    }

    fn replace_peer_key(
        &mut self,
        id: &str,
        current_lan_ip: Option<&str>,
    ) -> Result<PeerDelivery, WireGuardError> {
        let index = self.peer_index(id)?;
        if self.peers[index].status == PeerStatus::Revoked {
            return Err(WireGuardError::PeerRevoked(id.to_string()));
        }
        let endpoint = self.config.effective_endpoint(current_lan_ip)?;
        let device_key = WireGuardKey::generate()?;
        let public_key = device_key.public_key()?;
        let mut candidate_peers = self.peers.clone();
        let record = &mut candidate_peers[index];
        record.public_key = Some(public_key);
        record.generation =
            record
                .generation
                .checked_add(1)
                .ok_or(WireGuardError::InvalidConfig(
                    "peer key generation overflow".to_string(),
                ))?;
        record.updated_at_ms = now_ms();
        record.issued_endpoint_host = endpoint.host.clone();
        record.issued_endpoint_port = endpoint.port;
        record.issued_endpoint_auto = endpoint.automatic;
        let summary = record.summary();
        let delivery = self.build_delivery(summary, &device_key, endpoint)?;
        self.persist_candidate(
            self.server_key_generation,
            &self.server_key,
            &candidate_peers,
        )?;
        self.peers = candidate_peers;
        Ok(delivery)
    }

    /// Rotate the server X25519 keypair in place. Active peer public keys remain
    /// in server state, but existing device configs embed the old server public
    /// key; callers must reissue active peers before devices can reconnect.
    pub fn rotate_server_key(&mut self) -> Result<ServerRotation, WireGuardError> {
        let new_key = WireGuardKey::generate()?;
        let new_public = new_key.public_key()?;
        let new_generation =
            self.server_key_generation
                .checked_add(1)
                .ok_or(WireGuardError::InvalidConfig(
                    "server key generation overflow".to_string(),
                ))?;
        let candidate_peers = self.peers.clone();
        self.persist_candidate(new_generation, &new_key, &candidate_peers)?;
        let previous_public = self.server_public_key.to_base64();
        self.server_key = new_key;
        self.server_public_key = new_public;
        self.server_key_generation = new_generation;
        let mut reissue_required_peers: Vec<PeerSummary> = self
            .peers
            .iter()
            .filter(|peer| peer.status == PeerStatus::Active)
            .map(PeerRecord::summary)
            .collect();
        reissue_required_peers.sort_by_key(|peer| u32::from(peer.tunnel_ip));
        Ok(ServerRotation {
            previous_server_public_key: previous_public,
            server_public_key: self.server_public_key.to_base64(),
            server_key_generation: self.server_key_generation,
            reissue_required_peers,
        })
    }

    /// Whether a WireGuard public key (base64) belongs to an active peer.
    /// Revoked or replaced keys return false; invalid base64 returns false.
    pub fn is_public_key_authorized(&self, public_key_base64: &str) -> bool {
        self.active_peer_for_public_key(public_key_base64).is_some()
    }

    /// Active peer lookup for a base64 public key (for handshake admission).
    pub fn active_peer_for_public_key(&self, public_key_base64: &str) -> Option<PeerSummary> {
        let public_key = WireGuardPublicKey::from_base64(public_key_base64).ok()?;
        self.peers
            .iter()
            .find(|peer| {
                peer.status == PeerStatus::Active
                    && peer
                        .public_key
                        .as_ref()
                        .is_some_and(|key| key == &public_key)
            })
            .map(PeerRecord::summary)
    }

    /// Return an endpoint-change warning for a peer whose issued device config
    /// no longer matches the effective LAN endpoint. Returns `None` when stale
    /// detection is not applicable (matching endpoint or revoked peer).
    pub fn endpoint_change_hint(
        &self,
        peer_id: &str,
        current_lan_ip: Option<&str>,
    ) -> Result<Option<EndpointChangeHint>, WireGuardError> {
        let index = self.peer_index(peer_id)?;
        let peer = &self.peers[index];
        if peer.status != PeerStatus::Active {
            return Ok(None);
        }
        let current = self.config.effective_endpoint(current_lan_ip)?;
        let issued = format_host_port(&peer.issued_endpoint_host, peer.issued_endpoint_port);
        let current_endpoint = current.host_port();
        if peer.issued_endpoint_host == current.host
            && peer.issued_endpoint_port == current.port
            && peer.issued_endpoint_auto == current.automatic
        {
            return Ok(None);
        }
        let message = format!(
            "WireGuard endpoint for peer '{}' changed from {} to {}; reissue this peer's configuration to update the device (the issued config still points to {}).",
            peer.name, issued, current_endpoint, issued
        );
        Ok(Some(EndpointChangeHint {
            peer_id: peer.id.clone(),
            peer_name: peer.name.clone(),
            issued_endpoint: issued,
            current_endpoint,
            issued_endpoint_auto: peer.issued_endpoint_auto,
            current_endpoint_auto: current.automatic,
            message,
        }))
    }

    /// Stale endpoint hints for all active peers.
    pub fn endpoint_change_hints(
        &self,
        current_lan_ip: Option<&str>,
    ) -> Result<Vec<EndpointChangeHint>, WireGuardError> {
        let mut hints = Vec::new();
        let active_ids: Vec<String> = self
            .peers
            .iter()
            .filter(|peer| peer.status == PeerStatus::Active)
            .map(|peer| peer.id.clone())
            .collect();
        for id in active_ids {
            if let Some(hint) = self.endpoint_change_hint(&id, current_lan_ip)? {
                hints.push(hint);
            }
        }
        Ok(hints)
    }

    /// Standard WireGuard server configuration text (contains server private key).
    pub fn server_config_text(&self) -> Result<SecretString, WireGuardError> {
        let material = self.runtime_material()?;
        let mut text = String::new();
        let _ = writeln!(&mut text, "[Interface]");
        let _ = writeln!(
            &mut text,
            "PrivateKey = {}",
            material.server_private_key_base64()
        );
        let _ = writeln!(&mut text, "Address = {}", material.server_address);
        let _ = writeln!(&mut text, "ListenPort = {}", material.listen_port);
        for peer in &material.peers {
            let _ = writeln!(&mut text);
            let _ = writeln!(&mut text, "# {}", peer.name);
            let _ = writeln!(&mut text, "[Peer]");
            let _ = writeln!(&mut text, "PublicKey = {}", peer.public_key);
            let _ = writeln!(&mut text, "AllowedIPs = {}", peer.allowed_ips.join(", "));
        }
        Ok(SecretString::new(text))
    }

    /// Runtime material for MIN-16 / R2 transport integration.
    pub fn runtime_material(&self) -> Result<WireGuardRuntimeMaterial, WireGuardError> {
        let server_private = self.server_key.to_base64();
        let mut active: Vec<&PeerRecord> = self
            .peers
            .iter()
            .filter(|peer| peer.status == PeerStatus::Active)
            .collect();
        active.sort_by_key(|peer| u32::from(peer.tunnel_ip));
        let mut peers = Vec::with_capacity(active.len());
        for peer in active {
            let public_key = peer.public_key.as_ref().ok_or_else(|| {
                WireGuardError::CorruptState("active peer missing public key".to_string())
            })?;
            peers.push(WireGuardRuntimePeer {
                id: peer.id.clone(),
                name: peer.name.clone(),
                public_key: public_key.to_base64(),
                tunnel_ip: peer.tunnel_ip,
                allowed_ips: vec![format!("{}/32", peer.tunnel_ip)],
            });
        }
        Ok(WireGuardRuntimeMaterial {
            listen_port: self.config.listen_port,
            server_address: self.config.server_address_cidr(),
            server_public_key: self.server_public_key.to_base64(),
            peers,
            server_private_key: server_private,
        })
    }

    fn build_delivery(
        &self,
        peer: PeerSummary,
        device_key: &WireGuardKey,
        endpoint: ResolvedEndpoint,
    ) -> Result<PeerDelivery, WireGuardError> {
        // Defensive: only active records with a tunnel IP can receive delivery.
        if peer.status != PeerStatus::Active || peer.public_key.is_none() {
            return Err(WireGuardError::CorruptState(
                "cannot build delivery for inactive peer".to_string(),
            ));
        }
        let private_key = device_key.to_base64();
        let config_text = render_device_config(
            private_key.expose(),
            peer.tunnel_ip,
            &self.config,
            &self.server_public_key,
            &endpoint,
        );
        let (qr_svg, qr_terminal) = render_qr_pair(config_text.expose())?;
        Ok(PeerDelivery {
            peer,
            private_key,
            config_text,
            qr_svg,
            qr_terminal,
            server_public_key: self.server_public_key.to_base64(),
            endpoint,
        })
    }
}

fn render_device_config(
    private_key_base64: &str,
    tunnel_ip: Ipv4Addr,
    config: &WireGuardServerConfig,
    server_public_key: &WireGuardPublicKey,
    endpoint: &ResolvedEndpoint,
) -> SecretString {
    let mut text = String::new();
    let _ = writeln!(&mut text, "[Interface]");
    let _ = writeln!(&mut text, "PrivateKey = {private_key_base64}");
    let _ = writeln!(&mut text, "Address = {tunnel_ip}/32");
    if !config.dns.is_empty() {
        let dns = config
            .dns
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(&mut text, "DNS = {dns}");
    }
    let _ = writeln!(&mut text);
    let _ = writeln!(&mut text, "[Peer]");
    let _ = writeln!(&mut text, "PublicKey = {}", server_public_key.to_base64());
    let _ = writeln!(&mut text, "Endpoint = {}", endpoint.host_port());
    let _ = writeln!(
        &mut text,
        "AllowedIPs = {}",
        config.device_allowed_ips.join(", ")
    );
    if let Some(keepalive) = config.persistent_keepalive {
        let _ = writeln!(&mut text, "PersistentKeepalive = {keepalive}");
    }
    SecretString::new(text)
}

fn render_qr_pair(config_text: &str) -> Result<(SecretString, SecretString), WireGuardError> {
    let code = QrCode::with_error_correction_level(config_text.as_bytes(), EcLevel::M)
        .map_err(|error| WireGuardError::Qr(error.to_string()))?;
    let svg = code.render::<svg::Color>().min_dimensions(256, 256).build();
    let terminal = code
        .render::<Dense1x2>()
        .quiet_zone(true)
        .module_dimensions(1, 1)
        .build();
    Ok((SecretString::new(svg), SecretString::new(terminal)))
}

fn validate_persisted_peers(
    peers: &[PeerRecord],
    config: &WireGuardServerConfig,
    server_public_key: &WireGuardPublicKey,
) -> Result<(), WireGuardError> {
    let mask = tunnel_mask(config.tunnel_prefix);
    let server = u32::from(config.server_tunnel_ip);
    let network = server & mask;
    let broadcast = network | !mask;
    let mut ids = HashSet::new();
    let mut names = HashSet::new();
    let mut active_public_keys = HashSet::new();
    let mut active_tunnel_ips = HashSet::new();

    for peer in peers {
        if peer.id.is_empty()
            || peer.id.len() > 64
            || peer.id.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(WireGuardError::CorruptState(
                "peer id is empty or contains invalid characters".to_string(),
            ));
        }
        if !ids.insert(peer.id.as_str()) {
            return Err(WireGuardError::CorruptState(
                "duplicate peer id in state".to_string(),
            ));
        }
        if validate_peer_name(&peer.name).is_err() {
            return Err(WireGuardError::CorruptState(
                "invalid persisted peer name".to_string(),
            ));
        }
        if !names.insert(peer.name.to_lowercase()) {
            return Err(WireGuardError::CorruptState(
                "duplicate peer name in state".to_string(),
            ));
        }
        if peer.generation == 0 {
            return Err(WireGuardError::CorruptState(
                "peer generation must be non-zero".to_string(),
            ));
        }
        let ip = u32::from(peer.tunnel_ip);
        if ip <= network || ip >= broadcast || peer.tunnel_ip == config.server_tunnel_ip {
            return Err(WireGuardError::CorruptState(
                "peer tunnel IP is outside the usable tunnel pool".to_string(),
            ));
        }
        validate_endpoint_host(&peer.issued_endpoint_host).map_err(|_| {
            WireGuardError::CorruptState("invalid issued endpoint host in state".to_string())
        })?;
        if peer.issued_endpoint_port == 0 {
            return Err(WireGuardError::CorruptState(
                "issued endpoint port must be non-zero".to_string(),
            ));
        }
        match peer.status {
            PeerStatus::Active => {
                let Some(public_key) = &peer.public_key else {
                    return Err(WireGuardError::CorruptState(
                        "active peer is missing its public key".to_string(),
                    ));
                };
                if public_key == server_public_key {
                    return Err(WireGuardError::CorruptState(
                        "peer public key conflicts with server public key".to_string(),
                    ));
                }
                if !active_public_keys.insert(public_key.clone()) {
                    return Err(WireGuardError::CorruptState(
                        "duplicate active peer public key in state".to_string(),
                    ));
                }
                if !active_tunnel_ips.insert(peer.tunnel_ip) {
                    return Err(WireGuardError::CorruptState(
                        "duplicate active peer tunnel IP in state".to_string(),
                    ));
                }
            }
            PeerStatus::Revoked => {
                if peer.public_key.is_some() {
                    return Err(WireGuardError::CorruptState(
                        "revoked peer must not retain a public key".to_string(),
                    ));
                }
            }
        }
    }
    Ok(())
}

fn open_secure_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn write_state_atomic(path: &Path, state: &StoredStateRef<'_>) -> Result<(), WireGuardError> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent_existed = parent.exists();
    fs::create_dir_all(parent)
        .map_err(|error| io_error("create WireGuard state directory", error))?;
    #[cfg(unix)]
    if !parent_existed {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))
            .map_err(|error| io_error("set WireGuard state directory permissions", error))?;
    }
    #[cfg(not(unix))]
    let _ = parent_existed;

    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| WireGuardError::InvalidConfig("invalid state file name".to_string()))?;
    let bytes = Zeroizing::new(
        serde_json::to_vec_pretty(state)
            .map_err(|error| io_error("serialize WireGuard state", error))?,
    );

    let mut temp_path = None;
    let mut last_error = None;
    for _ in 0..8 {
        let nonce = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.tmp-{}-{}", std::process::id(), nonce));
        match open_secure_new(&candidate) {
            Ok(mut file) => {
                let write_result = (|| -> io::Result<()> {
                    file.write_all(&bytes)?;
                    file.sync_all()?;
                    Ok(())
                })();
                drop(file);
                if let Err(error) = write_result {
                    let _ = fs::remove_file(&candidate);
                    return Err(io_error("write WireGuard state", error));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Err(error) =
                        fs::set_permissions(&candidate, fs::Permissions::from_mode(0o600))
                    {
                        let _ = fs::remove_file(&candidate);
                        return Err(io_error("set WireGuard state permissions", error));
                    }
                }
                temp_path = Some(candidate);
                break;
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                last_error = Some(error.to_string());
            }
            Err(error) => return Err(io_error("create WireGuard temp state", error)),
        }
    }
    let temp_path = temp_path.ok_or_else(|| WireGuardError::Io {
        context: "create unique WireGuard temp state",
        message: last_error.unwrap_or_else(|| "exhausted temp names".to_string()),
    })?;

    if let Err(error) = fs::rename(&temp_path, path) {
        let _ = fs::remove_file(&temp_path);
        return Err(io_error("replace WireGuard state atomically", error));
    }
    #[cfg(unix)]
    if let Ok(directory) = File::open(parent) {
        let _ = directory.sync_all();
    }
    Ok(())
}

/// QR rendering mode for CLI one-time deliveries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum QrOutputMode {
    Terminal,
    Svg,
    None,
}

/// `proxybot gateway peer` arguments (macOS Gateway CLI).
///
/// New states default to DNS `10.7.0.1` (the ProxyBot server tunnel address)
/// and IPv4-first device AllowedIPs `0.0.0.0/0`; IPv6 no-leak enforcement is
/// owned by MIN-17 / R2+R5 validation, not claimed by this CLI.
#[derive(clap::Args, Debug)]
pub struct PeerCliArgs {
    /// WireGuard state file (default: <data-dir>/wireguard/peers.json)
    #[arg(long, global = true)]
    pub state: Option<PathBuf>,
    /// Endpoint host override persisted when initializing a NEW state file
    /// (IPv4, IPv6, or hostname). Existing states must match or omit this flag.
    #[arg(long, global = true)]
    pub endpoint_host: Option<String>,
    /// Endpoint port override persisted when initializing a NEW state file
    /// (defaults to listen port). Existing states must match or omit this flag.
    #[arg(long, global = true)]
    pub endpoint_port: Option<u16>,
    /// Server WireGuard UDP listen port persisted for a NEW state file.
    #[arg(long, global = true)]
    pub listen_port: Option<u16>,
    /// QR output for add/reissue/rotate-key: terminal, svg, or none.
    #[arg(long, global = true, value_enum, default_value_t = QrOutputMode::Terminal)]
    pub qr: QrOutputMode,
    /// Current LAN IP for automatic endpoint and endpoint-hints (default: detected).
    #[arg(long, global = true)]
    pub lan_ip: Option<String>,
    #[command(subcommand)]
    pub command: PeerCommand,
}

/// Subcommands for peer configuration, key lifecycle, and QR onboarding.
#[derive(clap::Subcommand, Debug, Clone)]
pub enum PeerCommand {
    /// List peers (public metadata only; never prints device secrets).
    List,
    /// Add a peer; prints its one-time device delivery (private key/config/QR).
    Add {
        /// Display name for the peer.
        name: String,
    },
    /// Rename an existing peer.
    Rename {
        /// Peer id.
        id: String,
        /// New display name.
        name: String,
    },
    /// Revoke a peer; its old public key becomes invalid immediately.
    Revoke {
        /// Peer id.
        id: String,
    },
    /// Reissue a peer with a new device keypair and one-time delivery
    /// (old device public key becomes invalid immediately).
    Reissue {
        /// Peer id.
        id: String,
    },
    /// Rotate a peer's device keypair (same lifecycle as reissue).
    RotateKey {
        /// Peer id.
        id: String,
    },
    /// Rotate the server keypair; active peers require reissue.
    RotateServer,
    /// Show host-IP endpoint change hints for active peers.
    EndpointHints,
    /// Print the server WireGuard config (contains the server PRIVATE key!).
    ServerConfig,
}

fn cli_state_path(args: &PeerCliArgs, default_data_dir: &Path) -> PathBuf {
    args.state
        .clone()
        .unwrap_or_else(|| default_data_dir.join("wireguard").join("peers.json"))
}

fn cli_config_from_args(args: &PeerCliArgs) -> Result<WireGuardServerConfig, WireGuardError> {
    let mut config = WireGuardServerConfig::default();
    if let Some(port) = args.listen_port {
        config.listen_port = port;
    }
    config.endpoint = EndpointConfig {
        host: args.endpoint_host.clone(),
        port: args.endpoint_port,
    };
    config.validate()?;
    Ok(config)
}

fn cli_validate_existing_overrides(
    config: &WireGuardServerConfig,
    args: &PeerCliArgs,
) -> Result<(), WireGuardError> {
    if let Some(port) = args.listen_port {
        if config.listen_port != port {
            return Err(WireGuardError::ConfigConflict(format!(
                "persisted listen_port is {}; provided --listen-port {port}",
                config.listen_port
            )));
        }
    }
    if let Some(host) = &args.endpoint_host {
        if config.endpoint.host.as_deref() != Some(host.as_str()) {
            return Err(WireGuardError::ConfigConflict(
                "persisted endpoint host differs from --endpoint-host; endpoint overrides can only be set when initializing a new state file".to_string(),
            ));
        }
    }
    if let Some(port) = args.endpoint_port {
        if config.endpoint.port != Some(port) {
            return Err(WireGuardError::ConfigConflict(
                "persisted endpoint port differs from --endpoint-port; endpoint overrides can only be set when initializing a new state file".to_string(),
            ));
        }
    }
    Ok(())
}

fn cli_open_existing(
    args: &PeerCliArgs,
    state_path: &Path,
) -> Result<WireGuardPeerManager, WireGuardError> {
    let manager = WireGuardPeerManager::open_existing(state_path)?;
    cli_validate_existing_overrides(manager.config(), args)?;
    Ok(manager)
}

fn cli_open_for_add(
    args: &PeerCliArgs,
    state_path: &Path,
) -> Result<WireGuardPeerManager, WireGuardError> {
    if state_path.exists() {
        cli_open_existing(args, state_path)
    } else {
        let config = cli_config_from_args(args)?;
        WireGuardPeerManager::open_or_init(state_path, config)
    }
}

fn cli_write(out: &mut dyn Write, text: &str) -> Result<(), WireGuardError> {
    out.write_all(text.as_bytes())
        .map_err(|error| io_error("write WireGuard CLI output", error))
}

fn cli_writeln(out: &mut dyn Write, text: &str) -> Result<(), WireGuardError> {
    cli_write(out, text)?;
    cli_write(out, "\n")
}

fn peer_status_label(status: PeerStatus) -> &'static str {
    match status {
        PeerStatus::Active => "active",
        PeerStatus::Revoked => "revoked",
    }
}

fn cli_write_peer_line(out: &mut dyn Write, peer: &PeerSummary) -> Result<(), WireGuardError> {
    let public_key = peer.public_key.as_deref().unwrap_or("-");
    let mode = if peer.issued_endpoint_auto {
        "auto"
    } else {
        "override"
    };
    cli_writeln(
        out,
        &format!(
            "- id={} status={} tunnel_ip={} name={} public_key={} generation={} endpoint={} mode={}",
            peer.id,
            peer_status_label(peer.status),
            peer.tunnel_ip,
            peer.name,
            public_key,
            peer.generation,
            peer.issued_endpoint,
            mode
        ),
    )
}

fn cli_write_list(
    out: &mut dyn Write,
    state_path: &Path,
    manager: &WireGuardPeerManager,
) -> Result<(), WireGuardError> {
    let peers = manager.list_peers();
    cli_writeln(out, &format!("State: {}", state_path.display()))?;
    cli_writeln(
        out,
        &format!("Server public key: {}", manager.server_public_key()),
    )?;
    cli_writeln(
        out,
        &format!("Server key generation: {}", manager.server_key_generation()),
    )?;
    cli_writeln(out, &format!("Peers: {}", peers.len()))?;
    for peer in &peers {
        cli_write_peer_line(out, peer)?;
    }
    Ok(())
}

fn cli_write_delivery(
    out: &mut dyn Write,
    err: &mut dyn Write,
    qr_mode: QrOutputMode,
    delivery: &PeerDelivery,
) -> Result<(), WireGuardError> {
    cli_writeln(
        err,
        "WARNING: one-time WireGuard device delivery is written to stdout only; it is not persisted. Do not log or share it.",
    )?;
    cli_writeln(
        out,
        "ONE-TIME WireGuard device delivery (not persisted; copy to the device now)",
    )?;
    cli_writeln(
        out,
        &format!(
            "Peer: {} ({})  status={}",
            delivery.peer().name,
            delivery.peer().id,
            peer_status_label(delivery.peer().status)
        ),
    )?;
    cli_writeln(out, &format!("Tunnel IP: {}/32", delivery.peer().tunnel_ip))?;
    cli_writeln(
        out,
        &format!("Endpoint: {}", delivery.endpoint().host_port()),
    )?;
    cli_writeln(
        out,
        &format!("Server public key: {}", delivery.server_public_key()),
    )?;
    cli_writeln(
        out,
        &format!(
            "Device private key: {}",
            delivery.device_private_key_base64()
        ),
    )?;
    cli_writeln(out, "----- WireGuard device config (one-time) -----")?;
    cli_write(out, delivery.config_text())?;
    cli_writeln(out, "----- end device config -----")?;
    match qr_mode {
        QrOutputMode::Terminal => {
            cli_writeln(out, "----- QR (terminal) -----")?;
            cli_write(out, delivery.qr_terminal())?;
            cli_writeln(out, "")?;
            cli_writeln(out, "----- end QR -----")?;
        }
        QrOutputMode::Svg => {
            cli_writeln(out, "----- QR (SVG) -----")?;
            cli_write(out, delivery.qr_svg())?;
            cli_writeln(out, "")?;
            cli_writeln(out, "----- end QR -----")?;
        }
        QrOutputMode::None => {}
    }
    out.flush()
        .map_err(|error| io_error("flush WireGuard CLI output", error))
}

/// Run one `proxybot gateway peer ...` command. All output goes to the supplied
/// writers; errors never include private keys, configs, or QR payloads.
pub fn run_peer_cli(
    args: PeerCliArgs,
    default_data_dir: &Path,
    detected_lan_ip: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), WireGuardError> {
    let state_path = cli_state_path(&args, default_data_dir);
    let current_lan_ip = args
        .lan_ip
        .as_deref()
        .unwrap_or(detected_lan_ip)
        .to_string();
    let command = args.command.clone();
    match command {
        PeerCommand::List => {
            let manager = cli_open_existing(&args, &state_path)?;
            cli_write_list(out, manager.state_path(), &manager)?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::Add { name } => {
            let mut manager = cli_open_for_add(&args, &state_path)?;
            let delivery = manager.add_peer(&name, Some(&current_lan_ip))?;
            if let Some(public_key) = &delivery.peer().public_key {
                if !manager.is_public_key_authorized(public_key) {
                    return Err(WireGuardError::CorruptState(
                        "new peer public key is not authorized after persistence".to_string(),
                    ));
                }
            }
            cli_write_delivery(out, err, args.qr, &delivery)?;
            cli_writeln(
                out,
                &format!("Peer saved in state: {}", manager.state_path().display()),
            )
        }
        PeerCommand::Rename { id, name } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let renamed = manager.rename_peer(&id, &name)?;
            let peer = manager.get_peer(&renamed.id)?;
            cli_writeln(out, &format!("Renamed peer {} -> {}", peer.id, peer.name))?;
            cli_write_peer_line(out, &peer)?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::Revoke { id } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let revoked = manager.revoke_peer(&id)?;
            let peer = manager.get_peer(&revoked.id)?;
            cli_writeln(out, &format!("Revoked peer {} ({})", peer.id, peer.name))?;
            cli_write_peer_line(out, &peer)?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::Reissue { id } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let delivery = manager.reissue_peer(&id, Some(&current_lan_ip))?;
            if let Some(public_key) = &delivery.peer().public_key {
                if !manager.is_public_key_authorized(public_key) {
                    return Err(WireGuardError::CorruptState(
                        "reissued peer public key is not authorized after persistence".to_string(),
                    ));
                }
            }
            cli_write_delivery(out, err, args.qr, &delivery)?;
            Ok(())
        }
        PeerCommand::RotateKey { id } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let delivery = manager.rotate_peer_key(&id, Some(&current_lan_ip))?;
            if let Some(public_key) = &delivery.peer().public_key {
                if !manager.is_public_key_authorized(public_key) {
                    return Err(WireGuardError::CorruptState(
                        "rotated peer public key is not authorized after persistence".to_string(),
                    ));
                }
            }
            cli_write_delivery(out, err, args.qr, &delivery)?;
            Ok(())
        }
        PeerCommand::RotateServer => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let rotation = manager.rotate_server_key()?;
            cli_writeln(
                out,
                &format!("Server key generation: {}", rotation.server_key_generation),
            )?;
            cli_writeln(
                out,
                &format!(
                    "Previous server public key: {}",
                    rotation.previous_server_public_key
                ),
            )?;
            cli_writeln(
                out,
                &format!("New server public key: {}", rotation.server_public_key),
            )?;
            cli_writeln(
                out,
                &format!(
                    "Reissue required for {} active peer(s):",
                    rotation.reissue_required_peers.len()
                ),
            )?;
            for peer in &rotation.reissue_required_peers {
                cli_writeln(
                    out,
                    &format!(
                        "- id={} name={} tunnel_ip={}",
                        peer.id, peer.name, peer.tunnel_ip
                    ),
                )?;
            }
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::EndpointHints => {
            let manager = cli_open_existing(&args, &state_path)?;
            let endpoint = manager.config().effective_endpoint(Some(&current_lan_ip))?;
            let hints = manager.endpoint_change_hints(Some(&current_lan_ip))?;
            cli_writeln(out, &format!("LAN IP checked: {current_lan_ip}"))?;
            cli_writeln(
                out,
                &format!(
                    "Current effective endpoint: {} ({})",
                    endpoint.host_port(),
                    if endpoint.automatic {
                        "automatic"
                    } else {
                        "override"
                    }
                ),
            )?;
            if hints.is_empty() {
                cli_writeln(out, "No stale peer endpoints detected.")?;
            } else {
                cli_writeln(out, &format!("Endpoint change hints: {}", hints.len()))?;
                for hint in &hints {
                    cli_writeln(
                        out,
                        &format!(
                            "- peer={} name={} issued={} current={} auto_issued={} auto_current={}",
                            hint.peer_id,
                            hint.peer_name,
                            hint.issued_endpoint,
                            hint.current_endpoint,
                            hint.issued_endpoint_auto,
                            hint.current_endpoint_auto
                        ),
                    )?;
                    cli_writeln(out, &format!("  {}", hint.message))?;
                }
            }
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::ServerConfig => {
            let manager = cli_open_existing(&args, &state_path)?;
            let config = manager.server_config_text()?;
            cli_writeln(
                err,
                "WARNING: WireGuard server config contains the server PRIVATE key. Do not log, share, or commit it.",
            )?;
            cli_write(out, config.expose())?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-wg-peer-{label}-{}-{}",
                std::process::id(),
                TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create test dir");
            Self { path }
        }

        fn state_path(&self) -> PathBuf {
            self.path.join("wireguard").join("peers.json")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn test_config() -> WireGuardServerConfig {
        WireGuardServerConfig {
            dns: vec!["1.1.1.1".parse().unwrap(), "1.0.0.1".parse().unwrap()],
            ..WireGuardServerConfig::default()
        }
    }

    fn config_with_endpoint(host: Option<&str>, port: Option<u16>) -> WireGuardServerConfig {
        WireGuardServerConfig {
            endpoint: EndpointConfig {
                host: host.map(str::to_string),
                port,
            },
            ..test_config()
        }
    }

    fn open_manager(dir: &TestDir, config: WireGuardServerConfig) -> WireGuardPeerManager {
        WireGuardPeerManager::open_or_init(dir.state_path(), config).expect("open manager")
    }

    fn add_peer(manager: &mut WireGuardPeerManager, name: &str) -> PeerDelivery {
        manager
            .add_peer(name, Some("192.168.1.20"))
            .expect("add peer")
    }

    fn decode_b64(value: &str) -> Vec<u8> {
        BASE64.decode(value).expect("decode base64")
    }

    fn hex_bytes(hex: &str) -> Vec<u8> {
        assert_eq!(hex.len() % 2, 0);
        (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex byte"))
            .collect()
    }

    fn peer_public_key(delivery: &PeerDelivery) -> String {
        delivery.peer().public_key.clone().expect("peer public key")
    }

    #[test]
    fn x25519_public_key_matches_rfc7748_vector() {
        // RFC 7748 section 6.1 Alice private/public test vector.
        let private_bytes: [u8; 32] =
            hex_bytes("77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")
                .try_into()
                .unwrap();
        let expected_public =
            hex_bytes("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a");
        let key = WireGuardKey::from_bytes(private_bytes).expect("valid RFC key");
        let public = key.public_key().expect("derive public key");
        assert_eq!(public.as_bytes().as_slice(), expected_public.as_slice());
    }

    #[test]
    fn generated_keys_are_distinct_clamped_and_base64_roundtrip() {
        let first = WireGuardKey::generate().expect("key 1");
        let second = WireGuardKey::generate().expect("key 2");
        assert_ne!(first.public_key().unwrap(), second.public_key().unwrap());
        assert_eq!(first.public_key().unwrap().to_base64().len(), 44);
        let encoded = first.to_base64();
        assert_eq!(encoded.expose().len(), 44);
        let decoded = decode_b64(encoded.expose());
        assert_eq!(decoded.len(), 32);
        assert_eq!(decoded[0] & 0b0000_0111, 0);
        assert_eq!(decoded[31] & 0b1000_0000, 0);
        assert_eq!(decoded[31] & 0b0100_0000, 0b0100_0000);
        let restored = WireGuardKey::from_base64(encoded.expose()).expect("decode key");
        assert_eq!(restored.public_key().unwrap(), first.public_key().unwrap());
    }

    #[test]
    fn invalid_keys_are_rejected_without_echoing_input() {
        let secret_looking = "SUPER_SECRET_INVALID_KEY_MATERIAL";
        for bad in [
            "",
            "not-base64!!!",
            secret_looking,
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
            "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        ] {
            let error = WireGuardKey::from_base64(bad).expect_err("invalid key must fail");
            let rendered = error.to_string();
            assert!(!rendered.contains(secret_looking));
            if !bad.is_empty() {
                assert!(!rendered.contains(bad));
            }
        }
        let error = WireGuardKey::from_bytes([0u8; 32]).expect_err("all-zero private key");
        assert!(matches!(error, WireGuardError::InvalidKey(_)));
        let error = WireGuardPublicKey::from_bytes([0u8; 32]).expect_err("all-zero public key");
        assert!(matches!(error, WireGuardError::InvalidKey(_)));
        let short = BASE64.encode([1u8; 31]);
        assert!(matches!(
            WireGuardKey::from_base64(&short),
            Err(WireGuardError::InvalidKey(_))
        ));
    }

    #[test]
    fn key_debug_is_redacted() {
        let key = WireGuardKey::generate().unwrap();
        let encoded = key.to_base64();
        let debug = format!("{key:?}");
        assert!(!debug.contains(encoded.expose()));
        assert!(debug.contains("<redacted>"));
        let secret = SecretString::new("private-material".to_string());
        let debug = format!("{secret:?}");
        assert_eq!(debug, "SecretString(<redacted>)");
    }

    #[test]
    fn config_validation_rejects_bad_settings() {
        let bad_configs = [
            WireGuardServerConfig {
                listen_port: 0,
                ..test_config()
            },
            WireGuardServerConfig {
                tunnel_prefix: 7,
                ..test_config()
            },
            WireGuardServerConfig {
                tunnel_prefix: 31,
                ..test_config()
            },
            WireGuardServerConfig {
                server_tunnel_ip: Ipv4Addr::new(10, 7, 0, 0),
                ..test_config()
            },
            WireGuardServerConfig {
                server_tunnel_ip: Ipv4Addr::new(10, 7, 0, 255),
                ..test_config()
            },
            WireGuardServerConfig {
                device_allowed_ips: vec![],
                ..test_config()
            },
            WireGuardServerConfig {
                device_allowed_ips: vec!["not-a-cidr".to_string()],
                ..test_config()
            },
            WireGuardServerConfig {
                device_allowed_ips: vec!["10.0.0.0/33".to_string()],
                ..test_config()
            },
            WireGuardServerConfig {
                device_allowed_ips: vec!["0.0.0.0/0".to_string(), "0.0.0.0/0".to_string()],
                ..test_config()
            },
            WireGuardServerConfig {
                dns: vec!["1.1.1.1".parse().unwrap(), "1.1.1.1".parse().unwrap()],
                ..test_config()
            },
            config_with_endpoint(Some(""), None),
            config_with_endpoint(Some("http://example.test"), None),
            config_with_endpoint(Some("bad host"), None),
            config_with_endpoint(None, Some(0)),
        ];
        for config in bad_configs {
            assert!(
                matches!(config.validate(), Err(WireGuardError::InvalidConfig(_))),
                "expected config error for {config:?}"
            );
        }
    }

    #[test]
    fn add_peer_generates_standard_config_and_persists_only_server_secret() {
        let dir = TestDir::new("add");
        let config = test_config();
        let mut manager = open_manager(&dir, config.clone());
        let server_public = manager.server_public_key();
        let delivery = add_peer(&mut manager, "Alice Phone");

        assert_eq!(delivery.peer().tunnel_ip, Ipv4Addr::new(10, 7, 0, 2));
        assert_eq!(delivery.peer().name, "Alice Phone");
        assert_eq!(delivery.peer().status, PeerStatus::Active);
        assert_eq!(delivery.server_public_key(), server_public);
        assert_eq!(delivery.endpoint().host_port(), "192.168.1.20:51820");
        assert!(delivery.endpoint().automatic);

        let private_key = delivery.device_private_key_base64();
        assert_eq!(decode_b64(private_key).len(), 32);
        let config_text = delivery.config_text();
        assert!(config_text.contains("[Interface]"));
        assert!(config_text.contains(&format!("PrivateKey = {private_key}")));
        assert!(config_text.contains("Address = 10.7.0.2/32"));
        assert!(config_text.contains("DNS = 1.1.1.1, 1.0.0.1"));
        assert!(config_text.contains("[Peer]"));
        assert!(config_text.contains(&format!("PublicKey = {server_public}")));
        assert!(config_text.contains("Endpoint = 192.168.1.20:51820"));
        assert!(config_text.contains("AllowedIPs = 0.0.0.0/0"));
        assert!(config_text.contains("PersistentKeepalive = 25"));

        let server_config = manager.server_config_text().unwrap();
        let server_text = server_config.expose();
        assert!(server_text.contains("Address = 10.7.0.1/24"));
        assert!(server_text.contains("ListenPort = 51820"));
        assert!(server_text.contains(&format!("PublicKey = {}", peer_public_key(&delivery))));
        assert!(server_text.contains("AllowedIPs = 10.7.0.2/32"));
        assert!(!server_text.contains(private_key));
        assert!(!server_text.contains(&server_public));

        let stored = fs::read_to_string(dir.state_path()).unwrap();
        let value: serde_json::Value = serde_json::from_str(&stored).unwrap();
        assert_eq!(value["schema_version"], 1);
        assert_eq!(value["server_key_generation"], 1);
        assert_eq!(value["server_private_key"].as_str().unwrap().len(), 44);
        assert!(!stored.contains(private_key));
        assert!(!stored.contains("PrivateKey ="));
        let server_private = value["server_private_key"].as_str().unwrap();
        assert!(!config_text.contains(server_private));
        let restored_server_key = WireGuardKey::from_base64(server_private).unwrap();
        assert_eq!(
            restored_server_key.public_key().unwrap().to_base64(),
            server_public
        );
        assert_eq!(delivery.peer().issued_endpoint, "192.168.1.20:51820");
        assert!(delivery.peer().issued_endpoint_auto);
        assert!(manager.is_public_key_authorized(&peer_public_key(&delivery)));
        assert!(manager
            .active_peer_for_public_key(&peer_public_key(&delivery))
            .is_some());
    }

    #[test]
    fn peer_debug_and_state_do_not_leak_device_secrets() {
        let dir = TestDir::new("leak");
        let mut manager = open_manager(&dir, test_config());
        let delivery = add_peer(&mut manager, "Secret Phone");
        let private_key = delivery.device_private_key_base64().to_string();
        let config_text = delivery.config_text().to_string();
        let qr_svg = delivery.qr_svg().to_string();
        let qr_terminal = delivery.qr_terminal().to_string();

        let debug = format!("{delivery:?}");
        assert!(!debug.contains(&private_key));
        assert!(!debug.contains(&config_text));
        assert!(!debug.contains(&qr_svg));
        assert!(debug.contains("<redacted>"));

        let manager_debug = format!("{manager:?}");
        let stored = fs::read_to_string(dir.state_path()).unwrap();
        let server_private = serde_json::from_str::<serde_json::Value>(&stored).unwrap()
            ["server_private_key"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(!manager_debug.contains(&server_private));
        assert!(!stored.contains(&private_key));
        assert!(!stored.contains(&config_text));
        assert!(!stored.contains(&qr_terminal));
        assert!(!stored.contains("proxybot-ca"));
    }

    #[test]
    fn qr_svg_and_terminal_are_rendered_for_device_config() {
        let dir = TestDir::new("qr");
        let mut manager = open_manager(&dir, test_config());
        let first = add_peer(&mut manager, "QR One");
        let second = add_peer(&mut manager, "QR Two");
        assert!(first.qr_svg().starts_with("<?xml"));
        assert!(first.qr_svg().contains("<svg"));
        assert!(first.qr_svg().contains("</svg>"));
        assert!(first.qr_svg().contains("<path"));
        assert_ne!(first.qr_svg(), second.qr_svg());
        let terminal = first.qr_terminal();
        assert!(terminal.lines().count() >= 10);
        assert!(terminal.contains('█') || terminal.contains('▀') || terminal.contains('▄'));
        assert_ne!(first.qr_terminal(), second.qr_terminal());
        assert!(!first.qr_svg().contains(first.device_private_key_base64()));
        assert!(!terminal.contains(first.device_private_key_base64()));
    }

    #[test]
    fn permissions_are_0600_file_and_0700_new_parent_on_unix() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir = TestDir::new("perm");
            let path = dir.state_path();
            let manager = WireGuardPeerManager::open_or_init(&path, test_config()).unwrap();
            drop(manager);
            let file_mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(file_mode, 0o600);
            let parent_mode = fs::metadata(path.parent().unwrap())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(parent_mode, 0o700);

            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            let error = WireGuardPeerManager::open_or_init(&path, test_config()).unwrap_err();
            assert!(matches!(error, WireGuardError::InsecurePermissions { .. }));
        }
    }

    #[test]
    fn restart_preserves_state_and_removes_revoked_keys() {
        let dir = TestDir::new("restart");
        let config = test_config();
        let mut manager = open_manager(&dir, config.clone());
        let server_public = manager.server_public_key();

        let alice = add_peer(&mut manager, "Alice");
        let alice_id = alice.peer().id.clone();
        let old_alice_key = peer_public_key(&alice);
        let bob = add_peer(&mut manager, "Bob");
        let bob_id = bob.peer().id.clone();
        let bob_key = peer_public_key(&bob);
        assert_eq!(alice.peer().tunnel_ip, Ipv4Addr::new(10, 7, 0, 2));
        assert_eq!(bob.peer().tunnel_ip, Ipv4Addr::new(10, 7, 0, 3));

        let renamed = manager.rename_peer(&bob_id, "Bob Renamed").unwrap();
        assert_eq!(renamed.name, "Bob Renamed");
        let revoked = manager.revoke_peer(&bob_id).unwrap();
        assert_eq!(revoked.status, PeerStatus::Revoked);
        assert!(revoked.public_key.is_none());
        assert!(!manager.is_public_key_authorized(&bob_key));
        assert_eq!(
            manager.revoke_peer(&bob_id).unwrap().status,
            PeerStatus::Revoked
        );

        let server_config_before = manager.server_config_text().unwrap().expose().to_string();
        drop(manager);

        let mut reopened = WireGuardPeerManager::open_or_init(dir.state_path(), config).unwrap();
        assert_eq!(reopened.server_public_key(), server_public);
        assert_eq!(reopened.list_peers().len(), 2);
        assert!(reopened.is_public_key_authorized(&old_alice_key));
        assert!(!reopened.is_public_key_authorized(&bob_key));
        assert_eq!(
            reopened.get_peer(&alice_id).unwrap().tunnel_ip,
            Ipv4Addr::new(10, 7, 0, 2)
        );
        assert_eq!(
            reopened.get_peer(&bob_id).unwrap().status,
            PeerStatus::Revoked
        );
        assert_eq!(
            reopened.server_config_text().unwrap().expose(),
            server_config_before
        );
        assert!(!reopened
            .server_config_text()
            .unwrap()
            .expose()
            .contains(&bob_key));
        // Revoked peer's IP is reusable by a fresh peer.
        let charlie = add_peer(&mut reopened, "Charlie");
        assert_eq!(charlie.peer().tunnel_ip, Ipv4Addr::new(10, 7, 0, 3));
        let charlie_key = peer_public_key(&charlie);
        assert!(reopened.is_public_key_authorized(&charlie_key));
        assert!(!reopened.is_public_key_authorized(&bob_key));
    }

    #[test]
    fn reissue_and_rotate_peer_key_invalidate_old_public_key() {
        let dir = TestDir::new("reissue");
        let config = test_config();
        let mut manager = open_manager(&dir, config.clone());
        let first = add_peer(&mut manager, "Reissue Phone");
        let id = first.peer().id.clone();
        let old_public = peer_public_key(&first);
        let old_tunnel_ip = first.peer().tunnel_ip;

        let reissued = manager
            .reissue_peer(&id, Some("192.168.1.30"))
            .expect("reissue");
        let new_public = peer_public_key(&reissued);
        assert_ne!(old_public, new_public);
        assert_eq!(reissued.peer().tunnel_ip, old_tunnel_ip);
        assert_eq!(reissued.peer().name, "Reissue Phone");
        assert_eq!(reissued.peer().generation, 2);
        assert_eq!(reissued.endpoint().host_port(), "192.168.1.30:51820");
        assert!(!manager.is_public_key_authorized(&old_public));
        assert!(manager.is_public_key_authorized(&new_public));
        assert!(reissued
            .config_text()
            .contains("Endpoint = 192.168.1.30:51820"));
        assert!(!reissued.config_text().contains(&old_public));

        let rotated = manager
            .rotate_peer_key(&id, Some("192.168.1.40"))
            .expect("rotate peer key");
        let rotated_public = peer_public_key(&rotated);
        assert_ne!(new_public, rotated_public);
        assert_eq!(rotated.peer().generation, 3);
        assert!(!manager.is_public_key_authorized(&new_public));
        assert!(manager.is_public_key_authorized(&rotated_public));
        assert_eq!(rotated.peer().tunnel_ip, old_tunnel_ip);

        drop(manager);
        let reopened = WireGuardPeerManager::open_or_init(dir.state_path(), config).unwrap();
        assert!(!reopened.is_public_key_authorized(&new_public));
        assert!(reopened.is_public_key_authorized(&rotated_public));
        let stored = fs::read_to_string(dir.state_path()).unwrap();
        assert!(!stored.contains(rotated.device_private_key_base64()));
        assert!(!stored.contains(reissued.device_private_key_base64()));
    }

    #[test]
    fn rotate_server_key_changes_server_material_and_requires_peer_reissue() {
        let dir = TestDir::new("rotate-server");
        let config = test_config();
        let mut manager = open_manager(&dir, config.clone());
        let first = add_peer(&mut manager, "Peer A");
        let id = first.peer().id.clone();
        let old_device_key = peer_public_key(&first);
        let old_server_public = manager.server_public_key();
        assert!(first.config_text().contains(&old_server_public));
        let old_server_secret = serde_json::from_str::<serde_json::Value>(
            &fs::read_to_string(dir.state_path()).unwrap(),
        )
        .unwrap()["server_private_key"]
            .as_str()
            .unwrap()
            .to_string();

        let rotation = manager.rotate_server_key().expect("rotate server key");
        assert_ne!(
            rotation.previous_server_public_key,
            rotation.server_public_key
        );
        assert_eq!(rotation.server_public_key, manager.server_public_key());
        assert_eq!(rotation.server_key_generation, 2);
        assert_eq!(rotation.reissue_required_peers.len(), 1);
        assert_eq!(rotation.reissue_required_peers[0].id, id);
        let new_server_public = manager.server_public_key();
        assert!(manager.is_public_key_authorized(&old_device_key));

        let stored = fs::read_to_string(dir.state_path()).unwrap();
        let new_server_secret = serde_json::from_str::<serde_json::Value>(&stored).unwrap()
            ["server_private_key"]
            .as_str()
            .unwrap()
            .to_string();
        let new_config = manager.server_config_text().unwrap();
        assert!(new_config.expose().contains(&new_server_secret));
        assert!(!new_config.expose().contains(&old_server_public));
        // Server state keeps the active peer's public key until the peer is reissued.
        assert!(new_config.expose().contains(&old_device_key));
        assert_ne!(new_server_secret, old_server_secret);
        assert!(!stored.contains(first.device_private_key_base64()));

        let reissued = manager.reissue_peer(&id, Some("192.168.1.20")).unwrap();
        assert!(reissued.config_text().contains(&new_server_public));
        assert!(!reissued.config_text().contains(&old_server_public));
        assert!(!manager.is_public_key_authorized(&old_device_key));
        assert!(manager.is_public_key_authorized(&peer_public_key(&reissued)));

        drop(manager);
        let reopened = WireGuardPeerManager::open_or_init(dir.state_path(), config).unwrap();
        assert_eq!(reopened.server_public_key(), new_server_public);
        assert_eq!(reopened.server_key_generation(), 2);
        assert!(reopened.is_public_key_authorized(&peer_public_key(&reissued)));
    }

    #[test]
    fn endpoint_auto_override_ipv6_and_host_change_hints() {
        let dir = TestDir::new("endpoint");
        let mut manager = open_manager(
            &dir,
            config_with_endpoint(Some("wg.example.test"), Some(51999)),
        );
        let delivery = manager.add_peer("Override Peer", None).unwrap();
        assert!(delivery
            .config_text()
            .contains("Endpoint = wg.example.test:51999"));
        assert!(!delivery.endpoint().automatic);
        assert!(manager
            .endpoint_change_hints(Some("10.0.0.99"))
            .unwrap()
            .is_empty());
        let dir6 = TestDir::new("endpoint-ipv6");
        let mut manager6 = open_manager(&dir6, config_with_endpoint(Some("2001:db8::1"), None));
        let delivery6 = manager6.add_peer("IPv6 Peer", None).unwrap();
        assert!(delivery6
            .config_text()
            .contains("Endpoint = [2001:db8::1]:51820"));

        let dir_auto = TestDir::new("endpoint-auto");
        let mut auto_manager = open_manager(&dir_auto, test_config());
        assert!(matches!(
            auto_manager.add_peer("No Host", None),
            Err(WireGuardError::MissingEndpointHost)
        ));
        assert!(matches!(
            auto_manager.add_peer("Bad Host", Some("not-an-ip")),
            Err(WireGuardError::InvalidConfig(_))
        ));
        let issued = auto_manager
            .add_peer("Auto Peer", Some("192.168.1.20"))
            .unwrap();
        let id = issued.peer().id.clone();
        assert_eq!(issued.endpoint().host_port(), "192.168.1.20:51820");
        assert!(issued.endpoint().automatic);
        assert!(auto_manager
            .endpoint_change_hint(&id, Some("192.168.1.20"))
            .unwrap()
            .is_none());
        let hint = auto_manager
            .endpoint_change_hint(&id, Some("192.168.1.30"))
            .unwrap()
            .expect("endpoint hint");
        assert_eq!(hint.issued_endpoint, "192.168.1.20:51820");
        assert_eq!(hint.current_endpoint, "192.168.1.30:51820");
        assert!(hint.issued_endpoint_auto && hint.current_endpoint_auto);
        assert!(hint.message.contains("reissue"));
        let hints = auto_manager
            .endpoint_change_hints(Some("192.168.1.30"))
            .unwrap();
        assert_eq!(hints.len(), 1);
        assert_eq!(hints[0].peer_id, id);

        let reissued = auto_manager
            .reissue_peer(&id, Some("192.168.1.30"))
            .unwrap();
        assert!(reissued
            .config_text()
            .contains("Endpoint = 192.168.1.30:51820"));
        assert!(auto_manager
            .endpoint_change_hint(&id, Some("192.168.1.30"))
            .unwrap()
            .is_none());
        assert!(matches!(
            auto_manager.endpoint_change_hint(&id, None),
            Err(WireGuardError::MissingEndpointHost)
        ));
    }

    #[test]
    fn duplicate_and_invalid_names_and_missing_peers_are_rejected() {
        let dir = TestDir::new("names");
        let mut manager = open_manager(&dir, test_config());
        let first = add_peer(&mut manager, "Phone");
        let second = add_peer(&mut manager, "Tablet");
        assert!(matches!(
            manager.add_peer("phone", Some("192.168.1.20")),
            Err(WireGuardError::DuplicateName(_))
        ));
        assert!(matches!(
            manager.rename_peer(&second.peer().id, "PHONE"),
            Err(WireGuardError::DuplicateName(_))
        ));
        for bad in ["", "  padded", "padded ", "line\nbreak", "tab\tname"] {
            assert!(matches!(
                manager.add_peer(bad, Some("192.168.1.20")),
                Err(WireGuardError::InvalidName(_))
            ));
        }
        assert!(matches!(
            manager.rename_peer(&first.peer().id, "bad\nname"),
            Err(WireGuardError::InvalidName(_))
        ));
        assert!(matches!(
            manager.get_peer("missing-id"),
            Err(WireGuardError::PeerNotFound(_))
        ));
        assert!(matches!(
            manager.revoke_peer("missing-id"),
            Err(WireGuardError::PeerNotFound(_))
        ));
        let revoke = manager.revoke_peer(&first.peer().id).unwrap();
        assert_eq!(revoke.status, PeerStatus::Revoked);
        assert!(matches!(
            manager.reissue_peer(&first.peer().id, Some("192.168.1.20")),
            Err(WireGuardError::PeerRevoked(_))
        ));
        assert!(matches!(
            manager.rotate_peer_key(&first.peer().id, Some("192.168.1.20")),
            Err(WireGuardError::PeerRevoked(_))
        ));
    }

    #[test]
    fn address_pool_allocation_and_exhaustion() {
        let dir = TestDir::new("pool");
        let config = WireGuardServerConfig {
            server_tunnel_ip: Ipv4Addr::new(10, 9, 0, 1),
            tunnel_prefix: 30,
            ..WireGuardServerConfig::default()
        };
        let mut manager = open_manager(&dir, config);
        let first = add_peer(&mut manager, "Only One");
        assert_eq!(first.peer().tunnel_ip, Ipv4Addr::new(10, 9, 0, 2));
        assert!(matches!(
            manager.add_peer("Too Many", Some("192.168.1.20")),
            Err(WireGuardError::AddressPoolExhausted)
        ));
        manager.revoke_peer(&first.peer().id).unwrap();
        let reuse = manager
            .add_peer("Reuse", Some("192.168.1.20"))
            .expect("reuse freed address");
        assert_eq!(reuse.peer().tunnel_ip, Ipv4Addr::new(10, 9, 0, 2));
    }

    #[test]
    fn config_conflict_on_load_is_rejected() {
        let dir = TestDir::new("conflict");
        let config = test_config();
        let manager = open_manager(&dir, config.clone());
        drop(manager);
        let mut changed = config;
        changed.listen_port = 51821;
        assert!(matches!(
            WireGuardPeerManager::open_or_init(dir.state_path(), changed),
            Err(WireGuardError::ConfigConflict(_))
        ));
    }

    #[test]
    fn malformed_or_conflicting_state_is_rejected() {
        let dir = TestDir::new("corrupt");
        let config = test_config();
        let mut manager = open_manager(&dir, config.clone());
        let first = add_peer(&mut manager, "One");
        let second = add_peer(&mut manager, "Two");
        drop(manager);
        let original = fs::read_to_string(dir.state_path()).unwrap();

        type Mutation = Box<dyn Fn(&mut serde_json::Value)>;
        let cases: Vec<(&str, Mutation)> = vec![
            (
                "unsupported schema",
                Box::new(|value| value["schema_version"] = serde_json::json!(99)),
            ),
            (
                "invalid server key",
                Box::new(|value| value["server_private_key"] = serde_json::json!("not-a-key")),
            ),
            (
                "duplicate peer id",
                Box::new(|value| {
                    value["peers"][1]["id"] = value["peers"][0]["id"].clone();
                }),
            ),
            (
                "duplicate peer name",
                Box::new(|value| {
                    value["peers"][1]["name"] = value["peers"][0]["name"].clone();
                }),
            ),
            (
                "duplicate public key",
                Box::new(|value| {
                    value["peers"][1]["public_key"] = value["peers"][0]["public_key"].clone();
                }),
            ),
            (
                "duplicate active tunnel ip",
                Box::new(|value| {
                    value["peers"][1]["tunnel_ip"] = value["peers"][0]["tunnel_ip"].clone();
                }),
            ),
            (
                "revoked peer retains public key",
                Box::new(|value| {
                    value["peers"][1]["status"] = serde_json::json!("revoked");
                }),
            ),
            (
                "invalid issued endpoint",
                Box::new(|value| {
                    value["peers"][0]["issued_endpoint_host"] = serde_json::json!("bad host");
                }),
            ),
        ];
        for (label, mutate) in cases {
            let mut value: serde_json::Value = serde_json::from_str(&original).unwrap();
            mutate(&mut value);
            fs::write(dir.state_path(), serde_json::to_vec_pretty(&value).unwrap()).unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(dir.state_path(), fs::Permissions::from_mode(0o600)).unwrap();
            }
            let error = match WireGuardPeerManager::open_or_init(dir.state_path(), config.clone()) {
                Ok(_) => panic!("case {label} unexpectedly loaded"),
                Err(error) => error,
            };
            assert!(
                matches!(
                    error,
                    WireGuardError::CorruptState(_) | WireGuardError::UnsupportedSchema(_)
                ),
                "unexpected error for {label}: {error:?}"
            );
        }

        fs::write(dir.state_path(), b"{not-json").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir.state_path(), fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(matches!(
            WireGuardPeerManager::open_or_init(dir.state_path(), config.clone()),
            Err(WireGuardError::CorruptState(_))
        ));

        // Ensure the fixture variables are used so the test documents the
        // expected identities even though the mutated files drive the cases.
        assert_ne!(first.peer().id, second.peer().id);
        assert_ne!(peer_public_key(&first), peer_public_key(&second));
    }

    #[test]
    fn runtime_material_lists_active_peers_and_redacts_server_secret() {
        let dir = TestDir::new("runtime");
        let mut manager = open_manager(&dir, test_config());
        let active = add_peer(&mut manager, "Active");
        let revoked = add_peer(&mut manager, "Revoked");
        manager.revoke_peer(&revoked.peer().id).unwrap();
        let material = manager.runtime_material().unwrap();
        assert_eq!(material.listen_port, 51820);
        assert_eq!(material.server_address, "10.7.0.1/24");
        assert_eq!(material.server_public_key, manager.server_public_key());
        assert_eq!(material.peers.len(), 1);
        assert_eq!(material.peers[0].public_key, peer_public_key(&active));
        assert_eq!(
            material.peers[0].allowed_ips,
            vec!["10.7.0.2/32".to_string()]
        );
        assert_eq!(material.server_private_key_base64().len(), 44);
        let debug = format!("{material:?}");
        assert!(!debug.contains(material.server_private_key_base64()));
        assert!(debug.contains("<redacted>"));
        let restored = WireGuardKey::from_base64(material.server_private_key_base64()).unwrap();
        assert_eq!(
            restored.public_key().unwrap().to_base64(),
            manager.server_public_key()
        );
    }

    #[test]
    fn persistence_is_atomic_and_leaves_no_temp_files() {
        let dir = TestDir::new("atomic");
        let mut manager = open_manager(&dir, test_config());
        let _delivery_one = add_peer(&mut manager, "One");
        let _delivery_two = add_peer(&mut manager, "Two");
        let parent = dir.state_path().parent().unwrap().to_path_buf();
        let names: Vec<String> = fs::read_dir(&parent)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().any(|name| name == "peers.json"));
        assert!(!names.iter().any(|name| name.contains(".tmp-")));
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir.state_path()).unwrap()).unwrap();
        assert_eq!(stored["peers"].as_array().unwrap().len(), 2);
    }

    #[derive(clap::Parser)]
    struct TestPeerParser {
        #[command(flatten)]
        peer: PeerCliArgs,
    }

    #[allow(clippy::too_many_arguments)]
    fn run_cli(
        state: Option<&Path>,
        default_data_dir: &Path,
        detected_lan_ip: &str,
        qr: QrOutputMode,
        lan_ip: Option<&str>,
        endpoint_host: Option<&str>,
        endpoint_port: Option<u16>,
        command: PeerCommand,
    ) -> Result<(String, String), WireGuardError> {
        let args = PeerCliArgs {
            state: state.map(Path::to_path_buf),
            endpoint_host: endpoint_host.map(str::to_string),
            endpoint_port,
            listen_port: None,
            qr,
            lan_ip: lan_ip.map(str::to_string),
            command,
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        {
            use clap::Parser as _;
            let _ = TestPeerParser::try_parse_from(["peer", "list", "--state", "/tmp/unused"]);
        }
        run_peer_cli(args, default_data_dir, detected_lan_ip, &mut out, &mut err)?;
        Ok((
            String::from_utf8(out).expect("utf8 stdout"),
            String::from_utf8(err).expect("utf8 stderr"),
        ))
    }

    fn field_from_line(line: &str, key: &str) -> Option<String> {
        let prefix = format!("{key}=");
        line.split_whitespace()
            .find_map(|part| part.strip_prefix(&prefix).map(str::to_string))
    }

    fn peer_id_by_name(list_output: &str, name: &str) -> String {
        for line in list_output.lines() {
            if line.starts_with("- id=") && field_from_line(line, "name").as_deref() == Some(name) {
                return field_from_line(line, "id").expect("peer id");
            }
        }
        panic!("peer {name} not found in list output:\n{list_output}");
    }

    fn peer_public_by_id(list_output: &str, id: &str) -> String {
        for line in list_output.lines() {
            if line.starts_with(&format!("- id={id} ")) {
                return field_from_line(line, "public_key").expect("peer public key");
            }
        }
        panic!("peer id {id} not found in list output:\n{list_output}");
    }

    fn value_after(output: &str, prefix: &str) -> String {
        output
            .lines()
            .find_map(|line| line.strip_prefix(prefix).map(str::to_string))
            .unwrap_or_else(|| panic!("line prefix {prefix:?} not found in output:\n{output}"))
    }

    #[test]
    fn cli_parses_global_flags_after_subcommand() {
        use clap::Parser as _;
        let parsed = TestPeerParser::try_parse_from([
            "peer",
            "add",
            "Alice",
            "--state",
            "/tmp/peers.json",
            "--endpoint-host",
            "wg.example.test",
            "--endpoint-port",
            "51821",
            "--listen-port",
            "51822",
            "--qr",
            "svg",
            "--lan-ip",
            "192.168.1.20",
        ])
        .expect("parse peer add");
        assert_eq!(parsed.peer.state, Some(PathBuf::from("/tmp/peers.json")));
        assert_eq!(
            parsed.peer.endpoint_host.as_deref(),
            Some("wg.example.test")
        );
        assert_eq!(parsed.peer.endpoint_port, Some(51821));
        assert_eq!(parsed.peer.listen_port, Some(51822));
        assert_eq!(parsed.peer.qr, QrOutputMode::Svg);
        assert_eq!(parsed.peer.lan_ip.as_deref(), Some("192.168.1.20"));
        match parsed.peer.command {
            PeerCommand::Add { name } => assert_eq!(name, "Alice"),
            other => panic!("unexpected command: {other:?}"),
        }
        let list = TestPeerParser::try_parse_from(["peer", "list", "--qr", "none"]).unwrap();
        assert_eq!(list.peer.qr, QrOutputMode::None);
        assert!(matches!(list.peer.command, PeerCommand::List));
    }

    #[test]
    fn cli_lifecycle_is_persistent_and_never_leaks_device_secrets() {
        let dir = TestDir::new("cli");
        let default_dir = &dir.path;
        let state_path = dir.state_path();

        let (add_out, add_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Add {
                name: "Alice".to_string(),
            },
        )
        .unwrap();
        assert!(state_path.exists());
        assert!(add_out.contains("ONE-TIME WireGuard device delivery"));
        assert!(add_out.contains("Endpoint: 192.168.1.20:51820"));
        assert!(add_out.contains("Device private key: "));
        assert!(add_out.contains("[Interface]"));
        // Default DNS is the ProxyBot tunnel address; AllowedIPs is IPv4-first.
        // IPv6 no-leak safety is not claimed here (MIN-17 / R2+R5 validation).
        assert!(add_out.contains("DNS = 10.7.0.1"));
        assert!(add_out.contains("AllowedIPs = 0.0.0.0/0"));
        assert!(!add_out.contains("QR (terminal)"));
        assert!(!add_out.contains("<svg"));
        let alice_private = value_after(&add_out, "Device private key: ");
        assert!(!add_err.contains(&alice_private));
        assert!(!add_out.contains("----- QR"));

        let (list_out, list_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        assert!(list_out.contains(&format!("State: {}", state_path.display())));
        assert!(list_out.contains("name=Alice"));
        assert!(list_out.contains("status=active"));
        assert!(list_out.contains("tunnel_ip=10.7.0.2"));
        assert!(!list_out.contains(&alice_private));
        assert!(!list_out.contains("Device private key"));
        assert!(!list_out.contains("[Interface]"));
        assert!(list_err.is_empty());
        let alice_id = peer_id_by_name(&list_out, "Alice");
        let alice_public = peer_public_by_id(&list_out, &alice_id);
        assert!(!alice_public.is_empty() && alice_public != "-");

        // Reissue with SVG QR: one-time delivery only on stdout, new key.
        let (reissue_out, reissue_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::Svg,
            None,
            None,
            None,
            PeerCommand::Reissue {
                id: alice_id.clone(),
            },
        )
        .unwrap();
        let alice_private_2 = value_after(&reissue_out, "Device private key: ");
        assert_ne!(alice_private_2, alice_private);
        assert!(!reissue_out.contains(&alice_private));
        assert!(reissue_out.contains("DNS = 10.7.0.1"));
        assert!(reissue_out.contains("<?xml"));
        assert!(reissue_out.contains("<svg"));
        assert!(!reissue_err.contains(&alice_private));
        assert!(!reissue_err.contains(&alice_private_2));
        let (list_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        let alice_public_2 = peer_public_by_id(&list_out, &alice_id);
        assert_ne!(alice_public, alice_public_2);

        // Revoke: public key removed and old key no longer in list.
        let (revoke_out, revoke_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Revoke {
                id: alice_id.clone(),
            },
        )
        .unwrap();
        assert!(revoke_out.contains("status=revoked"));
        assert!(revoke_out.contains("public_key=-"));
        assert!(!revoke_out.contains(&alice_private_2));
        assert!(!revoke_out.contains("[Interface]"));
        assert!(!revoke_err.contains(&alice_private_2));
        let error = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Reissue {
                id: alice_id.clone(),
            },
        )
        .unwrap_err();
        assert!(matches!(error, WireGuardError::PeerRevoked(_)));
        assert!(!error.to_string().contains(&alice_private_2));

        // Add Bob after restart (fresh CLI invocation), terminal QR on request.
        let (bob_out, bob_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::Terminal,
            None,
            None,
            None,
            PeerCommand::Add {
                name: "Bob".to_string(),
            },
        )
        .unwrap();
        let bob_private = value_after(&bob_out, "Device private key: ");
        assert_ne!(bob_private, alice_private_2);
        assert!(bob_out.contains("QR (terminal)"));
        assert!(bob_out.chars().any(|c| c == '█' || c == '▀' || c == '▄'));
        assert!(!bob_out.contains("tunnel_ip"));
        assert!(bob_out.contains("Tunnel IP: 10.7.0.2/32"));
        assert!(!bob_err.contains(&bob_private));
        assert!(!bob_err.contains(&alice_private_2));

        let (list_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        let bob_id = peer_id_by_name(&list_out, "Bob");
        assert_eq!(peer_public_by_id(&list_out, &alice_id), "-");
        assert!(peer_public_by_id(&list_out, &bob_id) != "-");
        assert!(!list_out.contains(&bob_private));
        assert!(!list_out.contains(&alice_private_2));

        // Rename must not emit secrets.
        let (rename_out, rename_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Rename {
                id: bob_id.clone(),
                name: "Bob Renamed".to_string(),
            },
        )
        .unwrap();
        assert!(rename_out.contains("Renamed peer"));
        assert!(rename_out.contains("name=Bob Renamed"));
        assert!(!rename_out.contains(&bob_private));
        assert!(!rename_out.contains("[Interface]"));
        assert!(!rename_err.contains(&bob_private));

        // Rotate-key with no QR, then endpoint-hints after host IP change.
        let (rotate_out, rotate_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::RotateKey { id: bob_id.clone() },
        )
        .unwrap();
        let bob_private_2 = value_after(&rotate_out, "Device private key: ");
        assert_ne!(bob_private, bob_private_2);
        assert!(rotate_out.contains("DNS = 10.7.0.1"));
        assert!(!rotate_err.contains(&bob_private_2));
        let (hint_out, hint_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            Some("192.168.1.30"),
            None,
            None,
            PeerCommand::EndpointHints,
        )
        .unwrap();
        assert!(hint_out.contains("issued=192.168.1.20:51820"));
        assert!(hint_out.contains("current=192.168.1.30:51820"));
        assert!(hint_out.contains("reissue"));
        assert!(!hint_out.contains(&bob_private_2));
        assert!(!hint_err.contains(&bob_private_2));

        // Server config explicitly prints the server private key with a warning.
        let (server_out, server_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::ServerConfig,
        )
        .unwrap();
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        let server_private = stored["server_private_key"].as_str().unwrap();
        assert!(server_out.contains(&format!("PrivateKey = {server_private}")));
        assert!(server_err.contains("WARNING"));
        assert!(server_err.contains("PRIVATE key"));
        assert!(!server_err.contains(server_private));
        assert!(!server_out.contains(&bob_private_2));
        assert!(!server_out.contains(&alice_private_2));

        // Rotate-server output has no private keys and lists active reissue peers.
        let (rotation_out, rotation_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::RotateServer,
        )
        .unwrap();
        assert!(rotation_out.contains("New server public key:"));
        assert!(rotation_out.contains("Reissue required for 1 active peer(s)"));
        assert!(!rotation_out.contains(server_private));
        assert!(!rotation_out.contains(&bob_private_2));
        assert!(!rotation_err.contains(&bob_private_2));
        let stored_after: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        let new_server_private = stored_after["server_private_key"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(new_server_private, server_private);

        // On-disk state never contains device private keys, configs, or QR data.
        let state_text = fs::read_to_string(&state_path).unwrap();
        assert!(!state_text.contains(&alice_private));
        assert!(!state_text.contains(&alice_private_2));
        assert!(!state_text.contains(&bob_private));
        assert!(!state_text.contains(&bob_private_2));
        assert!(!state_text.contains("[Interface]"));
        assert!(!state_text.contains("<svg"));
    }

    #[test]
    fn cli_endpoint_override_persists_and_rejects_conflict() {
        let dir = TestDir::new("cli-override");
        let default_dir = &dir.path;
        let (add_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            Some("wg.example.test"),
            Some(51999),
            PeerCommand::Add {
                name: "Override".to_string(),
            },
        )
        .unwrap();
        assert!(add_out.contains("Endpoint: wg.example.test:51999"));
        let (list_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        assert!(list_out.contains("mode=override"));
        let error = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            Some("other.example.test"),
            None,
            PeerCommand::List,
        )
        .unwrap_err();
        assert!(matches!(error, WireGuardError::ConfigConflict(_)));
        let missing_path = dir.path.join("missing.json");
        let missing = run_cli(
            Some(&missing_path),
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap_err();
        assert!(matches!(missing, WireGuardError::Io { .. }));
    }

    #[test]
    fn default_dns_is_server_tunnel_ip_and_custom_dns_is_respected() {
        let default_config = WireGuardServerConfig::default();
        assert_eq!(
            default_config.dns,
            vec![IpAddr::V4(DEFAULT_SERVER_TUNNEL_IP)]
        );
        assert_eq!(DEFAULT_SERVER_TUNNEL_IP, Ipv4Addr::new(10, 7, 0, 1));
        default_config.validate().expect("default config valid");
        let dir_default = TestDir::new("default-dns");
        let mut manager = open_manager(&dir_default, default_config);
        let delivery = add_peer(&mut manager, "DNS Default");
        assert!(delivery.config_text().contains("DNS = 10.7.0.1"));
        let state: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir_default.state_path()).unwrap()).unwrap();
        assert_eq!(state["config"]["dns"], serde_json::json!(["10.7.0.1"]));

        // Explicit custom DNS config continues to be respected and persisted.
        let dir_custom = TestDir::new("custom-dns");
        let custom_config = test_config();
        assert_eq!(
            custom_config.dns,
            vec![
                "1.1.1.1".parse::<IpAddr>().unwrap(),
                "1.0.0.1".parse::<IpAddr>().unwrap()
            ]
        );
        let mut custom_manager = open_manager(&dir_custom, custom_config);
        let custom_delivery = add_peer(&mut custom_manager, "DNS Custom");
        assert!(custom_delivery
            .config_text()
            .contains("DNS = 1.1.1.1, 1.0.0.1"));
        assert!(!custom_delivery.config_text().contains("DNS = 10.7.0.1"));
        let custom_state: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(dir_custom.state_path()).unwrap()).unwrap();
        assert_eq!(
            custom_state["config"]["dns"],
            serde_json::json!(["1.1.1.1", "1.0.0.1"])
        );
        // Reopen existing state; custom DNS stays active for reissued peers.
        let mut reopened = WireGuardPeerManager::open_existing(dir_custom.state_path()).unwrap();
        let reissued = reopened
            .reissue_peer(&custom_delivery.peer().id, Some("192.168.1.20"))
            .unwrap();
        assert!(reissued.config_text().contains("DNS = 1.1.1.1, 1.0.0.1"));
    }
}
