//! Authenticated gateway-to-capture handoff and typed peer metadata.
//!
//! The legacy `X-ProxyBot-*` metadata headers were unauthenticated: any local
//! process able to connect to the loopback proxy could claim `gateway`,
//! `inferred`, or even `confirmed` identity. This module replaces that
//! prototype with a per-instance HMAC-authenticated handoff:
//!
//! * The gateway supervisor generates a random 256-bit key from the OS RNG and
//!   stores it in a `0600` key file. The sing-box adapter receives only
//!   precomputed tokens for the configured peers; it never receives the key and
//!   cannot derive arbitrary metadata.
//! * Tokens carry normalized metadata (source, transport, peer kind, client or
//!   tunnel address, transport peer id, identity source, confidence, network,
//!   instance id/generation and optional validity window) and are verified with
//!   `aws-lc-rs` HMAC-SHA256 using constant-time verification.
//! * Production credentials are instance-lifetime: a token remains valid while
//!   its instance key file is present and matching. It is invalidated by a
//!   successful gateway stop, restart/key rotation, or key-file removal, not by
//!   a fixed wall-clock TTL. Explicit-TTL constructors
//!   ([`HandoffSigner::generate_with_ttl`]) exist for ephemeral/unit-test use
//!   and still reject expired tokens.
//! * [`VerifiedHandoff`] and [`PeerContext`] are typed: only legal peer
//!   combinations can be constructed or accepted:
//!   - `TunSourceIp` (sing-box TUN gateway): inferred source IP only.
//!   - `WireGuardPeer`: transport-confirmed public key + tunnel address.
//!   - `Unknown`: gateway provenance without any peer identity.
//!     No field represents an application user or account identity.
//! * [`HandoffRuntime`] verifies tokens for the loopback capture path and also
//!   provides an in-memory handoff registry for the future native WireGuard
//!   transport (R2): trusted transport code can deliver a typed
//!   [`VerifiedHandoff`] keyed by its loopback client address without HTTP
//!   headers. See the interface notes in README/status docs for R2 integration.
//!
//! Residual threat boundary: a process running as the same OS user can read a
//! `0600` key file owned by that user (and can inspect process memory); this
//! module does not defend against same-UID compromise. The host gateway also
//! relies on macOS file permissions and on the authenticating proxy being the
//! same user that reads the key file. Instance-lifetime tokens are bearer
//! credentials until the key file is removed or replaced (stop/restart/rotation);
//! restarting the gateway generates a new key and invalidates previous tokens.
//!
//! WireGuard/R2 interface assumption: the native transport runs in-process (or
//! over a trusted IPC channel) and calls
//! [`HandoffRuntime::register_in_memory`] with a [`VerifiedHandoff`] produced by
//! [`HandoffSigner::issue_verified`] for the loopback client address it uses to
//! reach the capture proxy. Capture consumes that entry once for the connection
//! and never accepts unauthenticated legacy headers.

use base64::engine::general_purpose::{STANDARD as BASE64, URL_SAFE_NO_PAD};
use base64::Engine as _;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use zeroize::{Zeroize, Zeroizing};

pub const HANDOFF_HEADER: &str = "x-proxybot-handoff";
pub const HANDOFF_HEADER_CANONICAL: &str = "X-ProxyBot-Handoff";
const DEFAULT_HANDOFF_KEY_FILE_NAME: &str = "gateway-handoff.json";
pub const HANDOFF_KEY_FILE_VERSION: u32 = 1;
pub const TOKEN_VERSION: &str = "v1";
pub const CLOCK_SKEW_MS: i64 = 60_000;
const X25519_KEY_LEN: usize = 32;
const HMAC_TAG_LEN: usize = 32;
const MAX_TOKEN_LEN: usize = 4096;
const MAX_KEY_FILE_BYTES: usize = 8192;
const MAX_IN_MEMORY_HANDOFFS: usize = 1024;
const MAX_HANDOFF_ID_CHARS: usize = 256;
const MAX_DISPLAY_NAME_CHARS: usize = 64;

static KEY_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Handoff errors never contain key material, raw tokens, or device payloads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandoffError {
    Io {
        context: &'static str,
        message: String,
    },
    Random(&'static str),
    InvalidKeyMaterial(&'static str),
    InvalidKeyFile(String),
    InsecureKeyFile {
        path: PathBuf,
        mode: u32,
    },
    MissingKeyFile(PathBuf),
    MalformedToken(&'static str),
    InvalidSignature,
    InvalidClaims(&'static str),
    Expired,
    NotYetValid,
    InstanceMismatch,
    GenerationMismatch,
    NetworkMismatch,
    #[allow(dead_code)]
    InMemoryFull,
}

impl fmt::Display for HandoffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { context, message } => write!(f, "{context}: {message}"),
            Self::Random(message) => write!(f, "OS random generation failed: {message}"),
            Self::InvalidKeyMaterial(message) => {
                write!(f, "invalid handoff key material: {message}")
            }
            Self::InvalidKeyFile(message) => write!(f, "invalid handoff key file: {message}"),
            Self::InsecureKeyFile { path, mode } => write!(
                f,
                "insecure permissions 0o{mode:o} on handoff key file {} (expected 0600)",
                path.display()
            ),
            Self::MissingKeyFile(path) => {
                write!(f, "handoff key file not found: {}", path.display())
            }
            Self::MalformedToken(message) => write!(f, "malformed handoff token: {message}"),
            Self::InvalidSignature => f.write_str("handoff token signature verification failed"),
            Self::InvalidClaims(message) => write!(f, "invalid handoff claims: {message}"),
            Self::Expired => f.write_str("handoff token or key file has expired"),
            Self::NotYetValid => f.write_str("handoff token is not valid yet"),
            Self::InstanceMismatch => {
                f.write_str("handoff token belongs to a different gateway instance")
            }
            Self::GenerationMismatch => {
                f.write_str("handoff token generation does not match the key file")
            }
            Self::NetworkMismatch => {
                f.write_str("handoff token network does not match the key file")
            }
            Self::InMemoryFull => f.write_str("in-memory handoff registry is full"),
        }
    }
}

impl std::error::Error for HandoffError {}

fn io_error(context: &'static str, error: impl fmt::Display) -> HandoffError {
    HandoffError::Io {
        context,
        message: error.to_string(),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

pub fn default_handoff_file_path() -> PathBuf {
    if let Some(path) = std::env::var_os("PROXYBOT_HANDOFF_KEY_FILE") {
        return PathBuf::from(path);
    }
    // Keep the HMAC key inside the user-private application data directory
    // rather than a predictable path under world-writable /tmp.
    handoff_file_path(crate::platform::data_dir())
}

/// Canonical handoff key path for an explicit ProxyBot data directory. Lite's
/// `start --data-dir` and the root Gateway supervisor must resolve the same
/// file even when `PROXYBOT_DATA_DIR` is not exported in the unprivileged
/// process.
pub fn handoff_file_path(data_dir: impl AsRef<Path>) -> PathBuf {
    data_dir.as_ref().join(DEFAULT_HANDOFF_KEY_FILE_NAME)
}

/// Transport family for a handoff. `SingBox` is the current TUN gateway;
/// `WireGuard` is reserved for the native R2 transport.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffTransport {
    SingBox,
    WireGuard,
}

impl HandoffTransport {
    fn from_peer(peer: &HandoffPeer) -> Self {
        match peer {
            HandoffPeer::TunSourceIp { .. } | HandoffPeer::Unknown => Self::SingBox,
            HandoffPeer::WireGuardPeer { .. } => Self::WireGuard,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffSource {
    Gateway,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffIdentitySource {
    Unknown,
    TunSourceIp,
    WireGuardPeer,
}

impl HandoffIdentitySource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::TunSourceIp => "tun_source_ip",
            Self::WireGuardPeer => "wireguard_peer",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HandoffConfidence {
    Unknown,
    Inferred,
    TransportConfirmed,
}

impl HandoffConfidence {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unknown => "unknown",
            Self::Inferred => "inferred",
            Self::TransportConfirmed => "confirmed",
        }
    }
}

/// Typed peer metadata. The tagged enum makes illegal combinations
/// unrepresentable (for example a confirmed TUN peer or a WireGuard peer
/// without a public key); [`validate_claims`] additionally rejects mismatched
/// redundant fields and malformed labels.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HandoffPeer {
    Unknown,
    TunSourceIp {
        client_ip: IpAddr,
        #[serde(default)]
        display_name: Option<String>,
    },
    WireGuardPeer {
        transport_peer_id: String,
        tunnel_addr: IpAddr,
        #[serde(default)]
        display_name: Option<String>,
    },
}

impl HandoffPeer {
    pub fn tun_source_ip(client_ip: IpAddr, display_name: Option<String>) -> Self {
        Self::TunSourceIp {
            client_ip,
            display_name,
        }
    }

    /// Reserved for the native WireGuard transport (R2); exercised by tests
    /// until that adapter calls the in-memory/trusted handoff interface.
    #[allow(dead_code)]
    pub fn wireguard_peer(
        transport_peer_id: impl Into<String>,
        tunnel_addr: IpAddr,
        display_name: Option<String>,
    ) -> Self {
        Self::WireGuardPeer {
            transport_peer_id: transport_peer_id.into(),
            tunnel_addr,
            display_name,
        }
    }

    fn identity_source(&self) -> HandoffIdentitySource {
        match self {
            Self::Unknown => HandoffIdentitySource::Unknown,
            Self::TunSourceIp { .. } => HandoffIdentitySource::TunSourceIp,
            Self::WireGuardPeer { .. } => HandoffIdentitySource::WireGuardPeer,
        }
    }

    fn confidence(&self) -> HandoffConfidence {
        match self {
            Self::Unknown => HandoffConfidence::Unknown,
            Self::TunSourceIp { .. } => HandoffConfidence::Inferred,
            Self::WireGuardPeer { .. } => HandoffConfidence::TransportConfirmed,
        }
    }

    fn display_name(&self) -> Option<&str> {
        match self {
            Self::Unknown => None,
            Self::TunSourceIp { display_name, .. } | Self::WireGuardPeer { display_name, .. } => {
                display_name.as_deref()
            }
        }
    }
}

/// Identity confidence carried by a verified handoff; shared core type.
#[allow(unused_imports)]
pub use proxybot_core::PeerIdentity;

/// Typed peer context produced by a verified handoff. `gateway_transport`
/// converts this into its transport-neutral `PeerContext`.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PeerContext {
    pub transport: HandoffTransport,
    pub transport_peer_id: Option<String>,
    pub tunnel_addr: Option<IpAddr>,
    pub source_ip: Option<IpAddr>,
    pub identity: PeerIdentity,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HandoffClaims {
    v: u8,
    source: HandoffSource,
    transport: HandoffTransport,
    peer: HandoffPeer,
    identity_source: HandoffIdentitySource,
    confidence: HandoffConfidence,
    network: String,
    instance_id: String,
    generation: u64,
    issued_at_ms: i64,
    #[serde(default)]
    not_after_ms: Option<i64>,
}

/// Verified, typed handoff metadata. Instances can only be produced by the
/// signer/verifier after validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedHandoff {
    claims: HandoffClaims,
}

impl VerifiedHandoff {
    pub fn source_type(&self) -> &'static str {
        "gateway"
    }

    pub fn transport(&self) -> HandoffTransport {
        self.claims.transport
    }

    pub fn peer(&self) -> &HandoffPeer {
        &self.claims.peer
    }

    pub fn identity_source(&self) -> HandoffIdentitySource {
        self.claims.identity_source
    }

    pub fn confidence(&self) -> HandoffConfidence {
        self.claims.confidence
    }

    /// Stable gateway instance that issued this handoff.
    pub fn instance_id(&self) -> &str {
        &self.claims.instance_id
    }

    /// Monotonic gateway generation within the instance.
    pub fn generation(&self) -> u64 {
        self.claims.generation
    }

    /// Gateway network/interface generation label (not a device identity).
    pub fn network(&self) -> &str {
        &self.claims.network
    }

    #[allow(dead_code)]
    pub fn display_name(&self) -> Option<&str> {
        self.claims.peer.display_name()
    }

    pub fn client_ip(&self) -> Option<IpAddr> {
        match &self.claims.peer {
            HandoffPeer::TunSourceIp { client_ip, .. } => Some(*client_ip),
            _ => None,
        }
    }

    pub fn tunnel_addr(&self) -> Option<IpAddr> {
        match &self.claims.peer {
            HandoffPeer::WireGuardPeer { tunnel_addr, .. } => Some(*tunnel_addr),
            _ => None,
        }
    }

    /// Convert to the canonical typed PeerContext. The mapping preserves
    /// Unknown vs InferredSourceIp vs TransportConfirmed and never invents an
    /// application user or account identity.
    #[allow(dead_code)]
    pub fn peer_context(&self) -> PeerContext {
        match self.peer() {
            HandoffPeer::Unknown => PeerContext {
                transport: self.transport(),
                transport_peer_id: None,
                tunnel_addr: None,
                source_ip: None,
                identity: PeerIdentity::Unknown,
                display_name: None,
            },
            HandoffPeer::TunSourceIp {
                client_ip,
                display_name,
            } => PeerContext {
                transport: HandoffTransport::SingBox,
                transport_peer_id: None,
                tunnel_addr: None,
                source_ip: Some(*client_ip),
                identity: PeerIdentity::InferredSourceIp,
                display_name: display_name.clone(),
            },
            HandoffPeer::WireGuardPeer {
                transport_peer_id,
                tunnel_addr,
                display_name,
            } => PeerContext {
                transport: self.transport(),
                transport_peer_id: Some(transport_peer_id.clone()),
                tunnel_addr: Some(*tunnel_addr),
                source_ip: None,
                identity: PeerIdentity::TransportConfirmed,
                display_name: display_name.clone(),
            },
        }
    }
}

impl From<VerifiedHandoff> for PeerContext {
    fn from(handoff: VerifiedHandoff) -> Self {
        handoff.peer_context()
    }
}

fn validate_label(value: &str, max_chars: usize, field: &'static str) -> Result<(), HandoffError> {
    if value.is_empty()
        || value.trim() != value
        || value.chars().count() > max_chars
        || value.chars().any(|c| c.is_control())
    {
        return Err(HandoffError::InvalidClaims(field));
    }
    Ok(())
}

fn validate_display_name(value: Option<&str>) -> Result<(), HandoffError> {
    if let Some(name) = value {
        validate_label(name, MAX_DISPLAY_NAME_CHARS, "display_name")?;
    }
    Ok(())
}

fn validate_claims(claims: &HandoffClaims, at_ms: i64) -> Result<(), HandoffError> {
    if claims.v != 1 {
        return Err(HandoffError::InvalidClaims("unsupported version"));
    }
    if claims.source != HandoffSource::Gateway {
        return Err(HandoffError::InvalidClaims("unsupported source"));
    }
    validate_label(&claims.network, 256, "network")?;
    validate_label(&claims.instance_id, 128, "instance_id")?;
    if claims.generation == 0 {
        return Err(HandoffError::InvalidClaims("generation must be non-zero"));
    }
    if claims.issued_at_ms <= 0 {
        return Err(HandoffError::InvalidClaims("invalid issue time"));
    }
    // `None` means an instance-lifetime credential: it does not expire by wall
    // clock and is invalidated only by key-file removal/rotation (stop or
    // restart). Explicit-TTL tokens keep the original expiry/future checks.
    if let Some(not_after_ms) = claims.not_after_ms {
        if not_after_ms <= claims.issued_at_ms {
            return Err(HandoffError::InvalidClaims("invalid validity window"));
        }
        if at_ms > not_after_ms {
            return Err(HandoffError::Expired);
        }
        if claims.issued_at_ms > at_ms.saturating_add(CLOCK_SKEW_MS) {
            return Err(HandoffError::NotYetValid);
        }
    }
    if claims.transport != HandoffTransport::from_peer(&claims.peer)
        || claims.identity_source != claims.peer.identity_source()
        || claims.confidence != claims.peer.confidence()
    {
        return Err(HandoffError::InvalidClaims(
            "peer/transport/identity/confidence combination is invalid",
        ));
    }
    validate_display_name(claims.peer.display_name())?;
    match &claims.peer {
        HandoffPeer::Unknown => {}
        HandoffPeer::TunSourceIp { client_ip, .. } => {
            if client_ip.is_unspecified() {
                return Err(HandoffError::InvalidClaims("unspecified client_ip"));
            }
        }
        HandoffPeer::WireGuardPeer {
            transport_peer_id,
            tunnel_addr,
            ..
        } => {
            validate_label(transport_peer_id, MAX_HANDOFF_ID_CHARS, "transport_peer_id")?;
            if transport_peer_id.chars().any(|c| c.is_whitespace()) {
                return Err(HandoffError::InvalidClaims("transport_peer_id"));
            }
            if tunnel_addr.is_unspecified() {
                return Err(HandoffError::InvalidClaims("unspecified tunnel_addr"));
            }
        }
    }
    Ok(())
}

struct HandoffSecretKey([u8; X25519_KEY_LEN]);

impl HandoffSecretKey {
    fn generate() -> Result<Self, HandoffError> {
        let mut bytes = Zeroizing::new([0u8; X25519_KEY_LEN]);
        aws_lc_rs::rand::fill(&mut bytes[..])
            .map_err(|_| HandoffError::Random("OS RNG unavailable"))?;
        Ok(Self(*bytes))
    }

    fn from_bytes(bytes: [u8; X25519_KEY_LEN]) -> Result<Self, HandoffError> {
        if bytes.iter().all(|byte| *byte == 0) {
            return Err(HandoffError::InvalidKeyMaterial(
                "all-zero key is not allowed",
            ));
        }
        Ok(Self(bytes))
    }
}

impl Drop for HandoffSecretKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for HandoffSecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HandoffSecretKey(<redacted>)")
    }
}

impl Serialize for HandoffSecretKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut buffer = Zeroizing::new([0u8; 44]);
        let len = BASE64
            .encode_slice(self.0, &mut buffer[..])
            .map_err(serde::ser::Error::custom)?;
        let text = std::str::from_utf8(&buffer[..len]).map_err(serde::ser::Error::custom)?;
        serializer.serialize_str(text)
    }
}

struct HandoffSecretKeyVisitor;

impl<'de> Visitor<'de> for HandoffSecretKeyVisitor {
    type Value = HandoffSecretKey;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a base64-encoded 32-byte handoff key")
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        if value.len() != 44 || value.chars().any(|c| c.is_whitespace()) {
            return Err(E::custom("invalid handoff key encoding"));
        }
        let mut decoded = Zeroizing::new(
            BASE64
                .decode(value.as_bytes())
                .map_err(|_| E::custom("invalid handoff key encoding"))?,
        );
        if decoded.len() != X25519_KEY_LEN {
            return Err(E::custom("handoff key must be 32 bytes"));
        }
        let mut bytes = [0u8; X25519_KEY_LEN];
        bytes.copy_from_slice(&decoded);
        decoded.zeroize();
        HandoffSecretKey::from_bytes(bytes).map_err(E::custom)
    }
}

impl<'de> Deserialize<'de> for HandoffSecretKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_str(HandoffSecretKeyVisitor)
    }
}

#[derive(Serialize)]
struct HandoffKeyFileRef<'a> {
    version: u32,
    instance_id: &'a str,
    generation: u64,
    network: &'a str,
    issued_at_ms: i64,
    not_after_ms: Option<i64>,
    key: &'a HandoffSecretKey,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HandoffKeyFile {
    version: u32,
    instance_id: String,
    generation: u64,
    network: String,
    issued_at_ms: i64,
    #[serde(default)]
    not_after_ms: Option<i64>,
    key: HandoffSecretKey,
}

impl HandoffKeyFile {
    fn validate_structure(&self) -> Result<(), HandoffError> {
        if self.version != HANDOFF_KEY_FILE_VERSION {
            return Err(HandoffError::InvalidKeyFile(format!(
                "unsupported version {}",
                self.version
            )));
        }
        validate_label(&self.instance_id, 128, "instance_id")
            .map_err(|_| HandoffError::InvalidKeyFile("invalid instance_id".into()))?;
        validate_label(&self.network, 256, "network")
            .map_err(|_| HandoffError::InvalidKeyFile("invalid network".into()))?;
        if self.generation == 0 {
            return Err(HandoffError::InvalidKeyFile(
                "generation must be non-zero".into(),
            ));
        }
        if self.issued_at_ms <= 0 {
            return Err(HandoffError::InvalidKeyFile("invalid issue time".into()));
        }
        if let Some(not_after_ms) = self.not_after_ms {
            if not_after_ms <= self.issued_at_ms {
                return Err(HandoffError::InvalidKeyFile(
                    "invalid validity window".into(),
                ));
            }
        }
        Ok(())
    }
}

fn read_key_file(path: &Path) -> Result<HandoffKeyFile, HandoffError> {
    let metadata = fs::metadata(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            HandoffError::MissingKeyFile(path.to_path_buf())
        } else {
            io_error("stat handoff key file", error)
        }
    })?;
    if !metadata.is_file() {
        return Err(HandoffError::InvalidKeyFile(
            "key file path is not a regular file".into(),
        ));
    }
    if metadata.len() > MAX_KEY_FILE_BYTES as u64 {
        return Err(HandoffError::InvalidKeyFile(
            "key file exceeds size limit".into(),
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(HandoffError::InsecureKeyFile {
                path: path.to_path_buf(),
                mode,
            });
        }
    }
    #[cfg(not(unix))]
    let _ = &metadata;
    let bytes =
        Zeroizing::new(fs::read(path).map_err(|error| io_error("read handoff key file", error))?);
    if bytes.is_empty() {
        return Err(HandoffError::InvalidKeyFile("key file is empty".into()));
    }
    let parsed: HandoffKeyFile = serde_json::from_slice(&bytes)
        .map_err(|error| HandoffError::InvalidKeyFile(format!("invalid JSON: {error}")))?;
    parsed.validate_structure()?;
    Ok(parsed)
}

fn open_key_file_new(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(target_os = "macos")]
fn chown_if_root(path: &Path, owner_uid: Option<u32>) -> Result<(), HandoffError> {
    let Some(owner_uid) = owner_uid else {
        return Ok(());
    };
    let euid = unsafe { libc::geteuid() };
    if euid != 0 {
        return Ok(());
    }
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| HandoffError::Io {
        context: "chown handoff key file",
        message: "path contains NUL".into(),
    })?;
    let rc = unsafe { libc::chown(c_path.as_ptr(), owner_uid, u32::MAX) };
    if rc != 0 {
        return Err(HandoffError::Io {
            context: "chown handoff key file",
            message: io::Error::last_os_error().to_string(),
        });
    }
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn chown_if_root(_path: &Path, _owner_uid: Option<u32>) -> Result<(), HandoffError> {
    Ok(())
}

/// Per-instance handoff signer. Holds the random key in zeroizing memory and is
/// redacted in Debug output.
pub struct HandoffSigner {
    instance_id: String,
    generation: u64,
    network: String,
    issued_at_ms: i64,
    not_after_ms: Option<i64>,
    key: HandoffSecretKey,
}

impl fmt::Debug for HandoffSigner {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandoffSigner")
            .field("instance_id", &self.instance_id)
            .field("generation", &self.generation)
            .field("network", &self.network)
            .field("issued_at_ms", &self.issued_at_ms)
            .field("not_after_ms", &self.not_after_ms)
            .field("key", &"<redacted>")
            .finish()
    }
}

impl HandoffSigner {
    /// Production default: an instance-lifetime credential with no wall-clock
    /// expiry. It stays valid while the key file is present and matches, and is
    /// invalidated by successful gateway stop, restart/key rotation, or file
    /// removal. This avoids silent metadata downgrade after a long-running
    /// gateway crosses an arbitrary TTL.
    pub fn generate_instance_lifetime(
        instance_id: impl Into<String>,
        generation: u64,
        network: impl Into<String>,
    ) -> Result<Self, HandoffError> {
        let issued = now_ms().max(1);
        Self::new(instance_id, generation, network, issued, None)
    }

    /// Explicit-TTL credential for ephemeral/unit-test use. Production callers
    /// must use [`Self::generate_instance_lifetime`]; tokens from this API are
    /// rejected after `ttl_ms` milliseconds by the verifier.
    #[allow(dead_code)]
    pub fn generate_with_ttl(
        instance_id: impl Into<String>,
        generation: u64,
        network: impl Into<String>,
        ttl_ms: i64,
    ) -> Result<Self, HandoffError> {
        if ttl_ms <= 0 {
            return Err(HandoffError::InvalidClaims("ttl must be positive"));
        }
        let issued = now_ms().max(1);
        let not_after = issued
            .checked_add(ttl_ms)
            .ok_or(HandoffError::InvalidClaims("validity window overflow"))?;
        Self::new(instance_id, generation, network, issued, Some(not_after))
    }

    /// Test helper for explicit-TTL windows (including already-expired/future
    /// windows). Production code must use `generate_instance_lifetime`.
    #[cfg(test)]
    fn generate_with_window(
        instance_id: impl Into<String>,
        generation: u64,
        network: impl Into<String>,
        issued_at_ms: i64,
        not_after_ms: i64,
    ) -> Result<Self, HandoffError> {
        Self::new(
            instance_id,
            generation,
            network,
            issued_at_ms,
            Some(not_after_ms),
        )
    }

    fn new(
        instance_id: impl Into<String>,
        generation: u64,
        network: impl Into<String>,
        issued_at_ms: i64,
        not_after_ms: Option<i64>,
    ) -> Result<Self, HandoffError> {
        let instance_id = instance_id.into();
        let network = network.into();
        validate_label(&instance_id, 128, "instance_id")?;
        validate_label(&network, 256, "network")?;
        if generation == 0 {
            return Err(HandoffError::InvalidClaims("generation must be non-zero"));
        }
        if issued_at_ms <= 0 {
            return Err(HandoffError::InvalidClaims("invalid issue time"));
        }
        if let Some(not_after_ms) = not_after_ms {
            if not_after_ms <= issued_at_ms {
                return Err(HandoffError::InvalidClaims("invalid validity window"));
            }
        }
        Ok(Self {
            instance_id,
            generation,
            network,
            issued_at_ms,
            not_after_ms,
            key: HandoffSecretKey::generate()?,
        })
    }

    pub fn from_file(path: &Path) -> Result<Self, HandoffError> {
        let file = read_key_file(path)?;
        Ok(Self {
            instance_id: file.instance_id,
            generation: file.generation,
            network: file.network,
            issued_at_ms: file.issued_at_ms,
            not_after_ms: file.not_after_ms,
            key: file.key,
        })
    }

    /// Persist the key atomically with mode 0600. When running as root,
    /// `owner_uid` (normally SUDO_UID or the proxy listener's uid) receives
    /// ownership so the unprivileged capture process can read the key file.
    pub fn write_key_file(&self, path: &Path, owner_uid: Option<u32>) -> Result<(), HandoffError> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)
            .map_err(|error| io_error("create handoff key directory", error))?;
        let key_file = HandoffKeyFileRef {
            version: HANDOFF_KEY_FILE_VERSION,
            instance_id: &self.instance_id,
            generation: self.generation,
            network: &self.network,
            issued_at_ms: self.issued_at_ms,
            not_after_ms: self.not_after_ms,
            key: &self.key,
        };
        let bytes = Zeroizing::new(
            serde_json::to_vec_pretty(&key_file)
                .map_err(|error| io_error("serialize handoff key file", error))?,
        );
        let file_name = path
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| HandoffError::InvalidKeyFile("invalid key file path".into()))?;
        let mut temp_path = None;
        let mut last_error = None;
        for _ in 0..8 {
            let nonce = KEY_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate =
                parent.join(format!(".{file_name}.tmp-{}-{}", std::process::id(), nonce));
            match open_key_file_new(&candidate) {
                Ok(mut file) => {
                    let write_result = (|| -> io::Result<()> {
                        file.write_all(&bytes)?;
                        file.sync_all()?;
                        Ok(())
                    })();
                    drop(file);
                    if let Err(error) = write_result {
                        let _ = fs::remove_file(&candidate);
                        return Err(io_error("write handoff key file", error));
                    }
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        if let Err(error) =
                            fs::set_permissions(&candidate, fs::Permissions::from_mode(0o600))
                        {
                            let _ = fs::remove_file(&candidate);
                            return Err(io_error("set handoff key permissions", error));
                        }
                    }
                    if let Err(error) = chown_if_root(&candidate, owner_uid) {
                        let _ = fs::remove_file(&candidate);
                        return Err(error);
                    }
                    temp_path = Some(candidate);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    last_error = Some(error.to_string());
                }
                Err(error) => return Err(io_error("create handoff key temp file", error)),
            }
        }
        let temp_path = temp_path.ok_or_else(|| HandoffError::Io {
            context: "create unique handoff key temp file",
            message: last_error.unwrap_or_else(|| "exhausted temp names".into()),
        })?;
        if let Err(error) = fs::rename(&temp_path, path) {
            let _ = fs::remove_file(&temp_path);
            return Err(io_error("replace handoff key file atomically", error));
        }
        if let Ok(directory) = File::open(parent) {
            let _ = directory.sync_all();
        }
        Ok(())
    }

    fn claims_for(&self, peer: HandoffPeer) -> HandoffClaims {
        let transport = HandoffTransport::from_peer(&peer);
        let identity_source = peer.identity_source();
        let confidence = peer.confidence();
        HandoffClaims {
            v: 1,
            source: HandoffSource::Gateway,
            transport,
            peer,
            identity_source,
            confidence,
            network: self.network.clone(),
            instance_id: self.instance_id.clone(),
            generation: self.generation,
            issued_at_ms: self.issued_at_ms,
            not_after_ms: self.not_after_ms,
        }
    }

    fn encode_claims(&self, claims: &HandoffClaims) -> Result<String, HandoffError> {
        let payload = serde_json::to_vec(claims)
            .map_err(|error| io_error("serialize handoff claims", error))?;
        let payload_b64 = URL_SAFE_NO_PAD.encode(payload);
        let signing_input = format!("{TOKEN_VERSION}.{payload_b64}");
        let hmac_key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &self.key.0);
        let tag = aws_lc_rs::hmac::sign(&hmac_key, signing_input.as_bytes());
        let tag_b64 = URL_SAFE_NO_PAD.encode(tag.as_ref());
        Ok(format!("{signing_input}.{tag_b64}"))
    }

    fn sign_at(&self, peer: HandoffPeer, at_ms: i64) -> Result<String, HandoffError> {
        let claims = self.claims_for(peer);
        validate_claims(&claims, at_ms)?;
        self.encode_claims(&claims)
    }

    /// Sign a token for the given peer. The token contains normalized metadata
    /// and an HMAC-SHA256 tag; the key never leaves the signer/key file.
    pub fn sign(&self, peer: HandoffPeer) -> Result<String, HandoffError> {
        self.sign_at(peer, now_ms())
    }

    /// Produce a typed VerifiedHandoff for trusted in-memory handoff (R2
    /// WireGuard transport) without serializing an HTTP token.
    #[allow(dead_code)]
    pub fn issue_verified(
        &self,
        peer: HandoffPeer,
        at_ms: i64,
    ) -> Result<VerifiedHandoff, HandoffError> {
        let claims = self.claims_for(peer);
        validate_claims(&claims, at_ms)?;
        Ok(VerifiedHandoff { claims })
    }
}

pub fn remove_handoff_file_if_instance(path: &Path, instance_id: &str) -> Result<(), HandoffError> {
    if path.as_os_str().is_empty() || !path.exists() {
        return Ok(());
    }
    let file = read_key_file(path)?;
    if file.instance_id == instance_id {
        fs::remove_file(path).map_err(|error| io_error("remove handoff key file", error))?;
    }
    Ok(())
}

fn is_handoff_token_char(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'
}

fn redact_tokens_in_text(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index..].starts_with(b"v1.") {
            let mut payload_end = index + 3;
            while payload_end < bytes.len() && is_handoff_token_char(bytes[payload_end]) {
                payload_end += 1;
            }
            if payload_end > index + 3 && payload_end < bytes.len() && bytes[payload_end] == b'.' {
                let mut tag_end = payload_end + 1;
                while tag_end < bytes.len() && is_handoff_token_char(bytes[tag_end]) {
                    tag_end += 1;
                }
                if tag_end > payload_end + 1
                    && (tag_end == bytes.len() || !is_handoff_token_char(bytes[tag_end]))
                {
                    out.push_str("[redacted-handoff-token]");
                    index = tag_end;
                    continue;
                }
            }
        }
        let Some(ch) = input[index..].chars().next() else {
            break;
        };
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

/// Redact handoff tokens from logs before showing them to the user/UI. Normal
/// gateway logs never contain tokens; this is defense in depth for external
/// binary output or error paths.
pub fn redact_handoff_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let newline_len = if line.ends_with("\r\n") {
            2
        } else if line.ends_with('\n') {
            1
        } else {
            0
        };
        let (body, ending) = line.split_at(line.len() - newline_len);
        let lower = body.to_ascii_lowercase();
        if let Some(header_start) = lower.find("x-proxybot-handoff") {
            let after_header = header_start + "x-proxybot-handoff".len();
            let rest = &body[after_header..];
            let trimmed = rest.trim_start_matches([' ', '\t']);
            if trimmed.starts_with(':') {
                let spaces = rest.len() - trimmed.len();
                let colon_index = after_header + spaces;
                out.push_str(&body[..=colon_index]);
                out.push_str(" [redacted]");
                out.push_str(ending);
                continue;
            }
        }
        out.push_str(&redact_tokens_in_text(body));
        out.push_str(ending);
    }
    out
}

pub fn sign_gateway_unknown_token_from_file(
    path: &Path,
    at_ms: i64,
) -> Result<String, HandoffError> {
    let signer = HandoffSigner::from_file(path)?;
    signer.sign_at(HandoffPeer::Unknown, at_ms)
}

/// Verifies HMAC handoff tokens against the current instance key file.
#[derive(Debug, Clone)]
pub struct HandoffVerifier {
    path: PathBuf,
}

impl HandoffVerifier {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    pub fn verify_token(&self, token: &str, at_ms: i64) -> Result<VerifiedHandoff, HandoffError> {
        if token.is_empty()
            || token.len() > MAX_TOKEN_LEN
            || token.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(HandoffError::MalformedToken(
                "invalid token length or characters",
            ));
        }
        let file = read_key_file(&self.path)?;
        if let Some(not_after_ms) = file.not_after_ms {
            if at_ms > not_after_ms {
                return Err(HandoffError::Expired);
            }
            if file.issued_at_ms > at_ms.saturating_add(CLOCK_SKEW_MS) {
                return Err(HandoffError::NotYetValid);
            }
        }
        let mut parts = token.split('.');
        let version = parts
            .next()
            .ok_or(HandoffError::MalformedToken("missing version"))?;
        let payload_b64 = parts
            .next()
            .ok_or(HandoffError::MalformedToken("missing payload"))?;
        let tag_b64 = parts
            .next()
            .ok_or(HandoffError::MalformedToken("missing tag"))?;
        if parts.next().is_some() {
            return Err(HandoffError::MalformedToken("unexpected token segments"));
        }
        if version != TOKEN_VERSION {
            return Err(HandoffError::MalformedToken("unsupported token version"));
        }
        if payload_b64.is_empty() || tag_b64.is_empty() {
            return Err(HandoffError::MalformedToken("empty payload or tag"));
        }
        let payload = URL_SAFE_NO_PAD
            .decode(payload_b64.as_bytes())
            .map_err(|_| HandoffError::MalformedToken("invalid payload base64"))?;
        let tag = URL_SAFE_NO_PAD
            .decode(tag_b64.as_bytes())
            .map_err(|_| HandoffError::MalformedToken("invalid tag base64"))?;
        if tag.len() != HMAC_TAG_LEN {
            return Err(HandoffError::MalformedToken("invalid tag length"));
        }
        let signing_input = format!("{version}.{payload_b64}");
        let hmac_key = aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &file.key.0);
        aws_lc_rs::hmac::verify(&hmac_key, signing_input.as_bytes(), &tag)
            .map_err(|_| HandoffError::InvalidSignature)?;
        let claims: HandoffClaims = serde_json::from_slice(&payload)
            .map_err(|_| HandoffError::InvalidClaims("payload JSON is invalid"))?;
        if claims.instance_id != file.instance_id {
            return Err(HandoffError::InstanceMismatch);
        }
        if claims.generation != file.generation {
            return Err(HandoffError::GenerationMismatch);
        }
        if claims.network != file.network {
            return Err(HandoffError::NetworkMismatch);
        }
        if claims.issued_at_ms != file.issued_at_ms || claims.not_after_ms != file.not_after_ms {
            return Err(HandoffError::InvalidClaims(
                "token validity does not match key file window",
            ));
        }
        validate_claims(&claims, at_ms)?;
        Ok(VerifiedHandoff { claims })
    }
}

/// Bounded one-shot in-memory handoffs for trusted transports (R2 WireGuard).
#[derive(Default)]
pub struct InMemoryHandoffRegistry {
    entries: Mutex<HashMap<String, VerifiedHandoff>>,
}

impl InMemoryHandoffRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    #[allow(dead_code)]
    pub fn insert(
        &self,
        connection_key: impl Into<String>,
        handoff: VerifiedHandoff,
    ) -> Result<(), HandoffError> {
        let key = connection_key.into();
        if key.is_empty()
            || key.len() > MAX_HANDOFF_ID_CHARS
            || key.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(HandoffError::InvalidClaims(
                "invalid in-memory connection key",
            ));
        }
        let mut entries = self.entries.lock().map_err(|_| HandoffError::Io {
            context: "lock in-memory handoff registry",
            message: "mutex poisoned".into(),
        })?;
        if !entries.contains_key(&key) && entries.len() >= MAX_IN_MEMORY_HANDOFFS {
            return Err(HandoffError::InMemoryFull);
        }
        entries.insert(key, handoff);
        Ok(())
    }

    fn take(&self, connection_key: &str) -> Option<VerifiedHandoff> {
        self.entries
            .lock()
            .ok()
            .and_then(|mut entries| entries.remove(connection_key))
    }

    pub fn len(&self) -> usize {
        self.entries
            .lock()
            .map(|entries| entries.len())
            .unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Capture-side runtime for handoff verification and in-memory delivery.
#[derive(Clone)]
pub struct HandoffRuntime {
    key_file: Option<PathBuf>,
    in_memory: Arc<InMemoryHandoffRegistry>,
}

impl Default for HandoffRuntime {
    fn default() -> Self {
        Self::ephemeral()
    }
}

impl fmt::Debug for HandoffRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandoffRuntime")
            .field("key_file", &self.key_file)
            .field("in_memory_entries", &self.in_memory_len())
            .finish()
    }
}

impl HandoffRuntime {
    pub fn ephemeral() -> Self {
        Self {
            key_file: None,
            in_memory: Arc::new(InMemoryHandoffRegistry::new()),
        }
    }

    pub fn with_key_file(path: impl Into<PathBuf>) -> Self {
        Self {
            key_file: Some(path.into()),
            in_memory: Arc::new(InMemoryHandoffRegistry::new()),
        }
    }

    pub fn verify_token(&self, token: &str, at_ms: i64) -> Result<VerifiedHandoff, HandoffError> {
        let path = self
            .key_file
            .as_deref()
            .ok_or_else(|| HandoffError::MissingKeyFile(PathBuf::new()))?;
        HandoffVerifier::new(path).verify_token(token, at_ms)
    }

    pub fn sign_gateway_unknown_token(&self, at_ms: i64) -> Result<String, HandoffError> {
        let path = self
            .key_file
            .as_deref()
            .ok_or_else(|| HandoffError::MissingKeyFile(PathBuf::new()))?;
        sign_gateway_unknown_token_from_file(path, at_ms)
    }

    /// R2 WireGuard interface: deliver a typed VerifiedHandoff keyed by the
    /// loopback client address (no HTTP header involved).
    #[allow(dead_code)]
    pub fn register_in_memory(
        &self,
        connection_key: impl Into<String>,
        handoff: VerifiedHandoff,
    ) -> Result<(), HandoffError> {
        self.in_memory.insert(connection_key, handoff)
    }

    /// Consume a one-shot in-memory handoff, rejecting expired contexts.
    pub fn take_in_memory(&self, connection_key: &str, at_ms: i64) -> Option<VerifiedHandoff> {
        let handoff = self.in_memory.take(connection_key)?;
        validate_claims(&handoff.claims, at_ms)
            .ok()
            .map(|_| handoff)
    }

    pub fn in_memory_len(&self) -> usize {
        self.in_memory.len()
    }
}

impl crate::device_registry::VerifiedPeer for VerifiedHandoff {
    fn observation(&self) -> crate::device_registry::PeerObservation {
        use crate::device_registry::{ObservedPeer, PeerObservation};
        let transport = match self.transport() {
            HandoffTransport::SingBox => proxybot_core::DeviceTransport::SingBox,
            HandoffTransport::WireGuard => proxybot_core::DeviceTransport::WireGuard,
        };
        let identity_source = proxybot_core::IdentitySource::parse(self.identity_source().as_str())
            .expect("handoff identity source maps to core");
        let confidence = proxybot_core::Confidence::parse(self.confidence().as_str())
            .expect("handoff confidence maps to core");
        let peer = match self.peer() {
            HandoffPeer::Unknown => ObservedPeer::Unknown,
            HandoffPeer::TunSourceIp {
                client_ip,
                display_name,
            } => ObservedPeer::TunSourceIp {
                client_ip: *client_ip,
                display_name: display_name.clone(),
            },
            HandoffPeer::WireGuardPeer {
                transport_peer_id,
                tunnel_addr,
                display_name,
            } => ObservedPeer::WireGuardPeer {
                transport_peer_id: transport_peer_id.clone(),
                tunnel_addr: *tunnel_addr,
                display_name: display_name.clone(),
            },
        };
        PeerObservation {
            transport,
            identity_source,
            confidence,
            peer,
            network: self.network().to_string(),
            generation: self.generation(),
            instance_id: self.instance_id().to_string(),
        }
    }
}

impl crate::runtime::handoff::HandoffProvider for HandoffRuntime {
    type Verified = VerifiedHandoff;

    fn verify_provider_token(&self, token: &str, at_ms: i64) -> Result<Self::Verified, String> {
        verify_handoff_runtime_token(self, token, at_ms)
    }

    fn take_provider_in_memory(&self, connection_key: &str, at_ms: i64) -> Option<Self::Verified> {
        take_handoff_runtime_in_memory(self, connection_key, at_ms)
    }

    fn sign_unknown_provider_token(&self, at_ms: i64) -> Result<String, String> {
        sign_handoff_runtime_unknown(self, at_ms)
    }
}

fn verify_handoff_runtime_token(
    runtime: &HandoffRuntime,
    token: &str,
    at_ms: i64,
) -> Result<VerifiedHandoff, String> {
    runtime
        .verify_token(token, at_ms)
        .map_err(|error| error.to_string())
}

fn take_handoff_runtime_in_memory(
    runtime: &HandoffRuntime,
    connection_key: &str,
    at_ms: i64,
) -> Option<VerifiedHandoff> {
    runtime.take_in_memory(connection_key, at_ms)
}

fn sign_handoff_runtime_unknown(runtime: &HandoffRuntime, at_ms: i64) -> Result<String, String> {
    runtime
        .sign_gateway_unknown_token(at_ms)
        .map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-handoff-{label}-{}-{}",
                std::process::id(),
                TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn key_file(&self) -> PathBuf {
            self.0.join("handoff.json")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write_signer(dir: &TestDir, signer: &HandoffSigner) -> PathBuf {
        let path = dir.key_file();
        signer.write_key_file(&path, None).unwrap();
        path
    }

    fn now() -> i64 {
        now_ms()
    }

    fn valid_signer(dir: &TestDir) -> (HandoffSigner, PathBuf) {
        let signer = HandoffSigner::generate_with_window(
            "instance-test",
            7,
            "en0/192.0.2.10/192.0.2.0/24",
            now() - 1_000,
            now() + 60_000,
        )
        .unwrap();
        let path = write_signer(dir, &signer);
        (signer, path)
    }

    #[test]
    fn valid_signed_tun_and_wireguard_handoffs_verify_to_typed_contexts() {
        let dir = TestDir::new("valid");
        let (signer, path) = valid_signer(&dir);
        let verifier = HandoffVerifier::new(&path);
        let at = now();

        let tun_peer =
            HandoffPeer::tun_source_ip("192.168.3.190".parse().unwrap(), Some("Pixel".into()));
        let tun_token = signer.sign(tun_peer.clone()).unwrap();
        let verified = verifier.verify_token(&tun_token, at).unwrap();
        assert_eq!(verified.source_type(), "gateway");
        assert_eq!(verified.transport(), HandoffTransport::SingBox);
        assert_eq!(
            verified.identity_source(),
            HandoffIdentitySource::TunSourceIp
        );
        assert_eq!(verified.confidence(), HandoffConfidence::Inferred);
        assert_eq!(verified.client_ip(), Some("192.168.3.190".parse().unwrap()));
        assert_eq!(verified.tunnel_addr(), None);
        assert!(matches!(verified.peer(), HandoffPeer::TunSourceIp { .. }));
        assert!(matches!(
            verified.peer(),
            HandoffPeer::TunSourceIp {
                display_name: Some(name),
                ..
            } if name == "Pixel"
        ));
        let context = verified.peer_context();
        assert_eq!(context.identity, PeerIdentity::InferredSourceIp);
        assert_eq!(context.source_ip, Some("192.168.3.190".parse().unwrap()));
        assert_eq!(context.display_name.as_deref(), Some("Pixel"));
        assert_eq!(context.transport, HandoffTransport::SingBox);

        let wg_peer = HandoffPeer::wireguard_peer(
            "peer-public-key-base64",
            "fd00::2".parse().unwrap(),
            Some("Phone WG".into()),
        );
        let wg_token = signer.sign(wg_peer).unwrap();
        let verified = verifier.verify_token(&wg_token, at).unwrap();
        assert_eq!(verified.transport(), HandoffTransport::WireGuard);
        assert_eq!(
            verified.identity_source(),
            HandoffIdentitySource::WireGuardPeer
        );
        assert_eq!(verified.confidence(), HandoffConfidence::TransportConfirmed);
        assert_eq!(verified.tunnel_addr(), Some("fd00::2".parse().unwrap()));
        assert_eq!(verified.client_ip(), None);
        let context = verified.peer_context();
        assert_eq!(context.transport, HandoffTransport::WireGuard);
        assert_eq!(context.identity, PeerIdentity::TransportConfirmed);
        assert_eq!(
            context.transport_peer_id.as_deref(),
            Some("peer-public-key-base64")
        );
        assert_eq!(context.tunnel_addr, Some("fd00::2".parse().unwrap()));

        let unknown_token = signer.sign(HandoffPeer::Unknown).unwrap();
        let verified = verifier.verify_token(&unknown_token, at).unwrap();
        assert_eq!(verified.source_type(), "gateway");
        assert_eq!(verified.identity_source(), HandoffIdentitySource::Unknown);
        assert_eq!(verified.confidence(), HandoffConfidence::Unknown);
        assert_eq!(verified.peer_context().identity, PeerIdentity::Unknown);
        assert_eq!(verified.client_ip(), None);
    }

    #[test]
    fn missing_forged_tampered_and_wrong_key_tokens_are_rejected() {
        let dir = TestDir::new("reject");
        let (signer, path) = valid_signer(&dir);
        let verifier = HandoffVerifier::new(&path);
        let at = now();
        let token = signer
            .sign(HandoffPeer::tun_source_ip(
                "192.168.3.190".parse().unwrap(),
                None,
            ))
            .unwrap();

        for malformed in [
            "",
            "v1",
            "v1.onlytwo",
            "v2.bad.version",
            "v1.not-base64!.tag",
            "v1.AAAA.AAAA",
            &"x".repeat(MAX_TOKEN_LEN + 1),
        ] {
            assert!(verifier.verify_token(malformed, at).is_err());
        }

        // Flip a character in the middle of the HMAC tag so the base64 tag
        // remains canonical and the verifier reaches signature comparison.
        let (prefix, tag) = token.rsplit_once('.').unwrap();
        let mut tag_bytes = tag.as_bytes().to_vec();
        tag_bytes[5] = if tag_bytes[5] == b'A' { b'B' } else { b'A' };
        let tampered_tag = format!("{prefix}.{}", String::from_utf8(tag_bytes).unwrap());
        assert_eq!(
            verifier.verify_token(&tampered_tag, at).unwrap_err(),
            HandoffError::InvalidSignature
        );

        // Modify a metadata field in the payload without re-signing.
        let parts: Vec<&str> = token.split('.').collect();
        let mut payload = URL_SAFE_NO_PAD.decode(parts[1]).unwrap();
        let payload_text = String::from_utf8(payload.clone()).unwrap();
        assert!(payload_text.contains("192.168.3.190"));
        let replaced = payload_text.replace("192.168.3.190", "192.168.3.191");
        payload = replaced.into_bytes();
        let forged_payload = URL_SAFE_NO_PAD.encode(&payload);
        let forged = format!("v1.{forged_payload}.{}", parts[2]);
        assert_eq!(
            verifier.verify_token(&forged, at).unwrap_err(),
            HandoffError::InvalidSignature
        );

        // A valid token from a different instance key is rejected.
        let dir_other = TestDir::new("other");
        let (other_signer, _) = valid_signer(&dir_other);
        let other_token = other_signer
            .sign(HandoffPeer::tun_source_ip(
                "192.168.3.190".parse().unwrap(),
                None,
            ))
            .unwrap();
        assert_eq!(
            verifier.verify_token(&other_token, at).unwrap_err(),
            HandoffError::InvalidSignature
        );
    }

    #[test]
    fn instance_generation_network_and_scope_mismatches_are_rejected() {
        let dir = TestDir::new("scope");
        let (signer, path) = valid_signer(&dir);
        let verifier = HandoffVerifier::new(&path);
        let at = now();
        let token = signer
            .sign(HandoffPeer::tun_source_ip(
                "192.168.3.190".parse().unwrap(),
                None,
            ))
            .unwrap();

        let mut claims = signer.claims_for(HandoffPeer::tun_source_ip(
            "192.168.3.190".parse().unwrap(),
            None,
        ));
        claims.instance_id = "other-instance".into();
        let bad_instance = signer.encode_claims(&claims).unwrap();
        assert_eq!(
            verifier.verify_token(&bad_instance, at).unwrap_err(),
            HandoffError::InstanceMismatch
        );

        let mut claims = signer.claims_for(HandoffPeer::Unknown);
        claims.generation = 8;
        let bad_generation = signer.encode_claims(&claims).unwrap();
        assert_eq!(
            verifier.verify_token(&bad_generation, at).unwrap_err(),
            HandoffError::GenerationMismatch
        );

        let mut claims = signer.claims_for(HandoffPeer::Unknown);
        claims.network = "other-network".into();
        let bad_network = signer.encode_claims(&claims).unwrap();
        assert_eq!(
            verifier.verify_token(&bad_network, at).unwrap_err(),
            HandoffError::NetworkMismatch
        );

        // A new instance key file (same metadata, different key) rejects old tokens.
        let new_signer = HandoffSigner::generate_with_window(
            "instance-test",
            7,
            "en0/192.0.2.10/192.0.2.0/24",
            now() - 1_000,
            now() + 60_000,
        )
        .unwrap();
        new_signer.write_key_file(&path, None).unwrap();
        assert_eq!(
            verifier.verify_token(&token, at).unwrap_err(),
            HandoffError::InvalidSignature
        );
    }

    #[test]
    fn expired_and_future_tokens_and_invalid_claim_combinations_are_rejected() {
        let dir = TestDir::new("time");
        let issued = now() - 10_000;
        let expired_at = now() - 1_000;
        let signer =
            HandoffSigner::generate_with_window("expired-instance", 1, "net", issued, expired_at)
                .unwrap();
        let path = write_signer(&dir, &signer);
        let verifier = HandoffVerifier::new(&path);
        let token = signer
            .encode_claims(&signer.claims_for(HandoffPeer::Unknown))
            .unwrap();
        assert_eq!(
            verifier.verify_token(&token, now()).unwrap_err(),
            HandoffError::Expired
        );

        let dir_future = TestDir::new("future");
        let future_issued = now() + 10 * 60_000;
        let future_signer = HandoffSigner::generate_with_window(
            "future-instance",
            1,
            "net",
            future_issued,
            future_issued + 60_000,
        )
        .unwrap();
        let future_path = write_signer(&dir_future, &future_signer);
        let future_verifier = HandoffVerifier::new(&future_path);
        let future_token = future_signer
            .encode_claims(&future_signer.claims_for(HandoffPeer::Unknown))
            .unwrap();
        assert_eq!(
            future_verifier
                .verify_token(&future_token, now())
                .unwrap_err(),
            HandoffError::NotYetValid
        );

        // Legal-looking token signature but illegal metadata combinations.
        let dir_combo = TestDir::new("combo");
        let (combo_signer, combo_path) = valid_signer(&dir_combo);
        let combo_verifier = HandoffVerifier::new(&combo_path);
        let mut claims = combo_signer.claims_for(HandoffPeer::tun_source_ip(
            "192.168.3.190".parse().unwrap(),
            None,
        ));
        claims.confidence = HandoffConfidence::TransportConfirmed;
        let bad = combo_signer.encode_claims(&claims).unwrap();
        assert!(matches!(
            combo_verifier.verify_token(&bad, now()),
            Err(HandoffError::InvalidClaims(_))
        ));

        let mut claims = combo_signer.claims_for(HandoffPeer::wireguard_peer(
            "key",
            "fd00::2".parse().unwrap(),
            None,
        ));
        claims.transport = HandoffTransport::SingBox;
        let bad = combo_signer.encode_claims(&claims).unwrap();
        assert!(matches!(
            combo_verifier.verify_token(&bad, now()),
            Err(HandoffError::InvalidClaims(_))
        ));

        let mut claims = combo_signer.claims_for(HandoffPeer::Unknown);
        claims.identity_source = HandoffIdentitySource::WireGuardPeer;
        let bad = combo_signer.encode_claims(&claims).unwrap();
        assert!(matches!(
            combo_verifier.verify_token(&bad, now()),
            Err(HandoffError::InvalidClaims(_))
        ));

        let mut claims = combo_signer.claims_for(HandoffPeer::Unknown);
        claims.peer = HandoffPeer::TunSourceIp {
            client_ip: "192.168.3.190".parse().unwrap(),
            display_name: Some("bad\nname".into()),
        };
        let bad = combo_signer.encode_claims(&claims).unwrap();
        assert!(matches!(
            combo_verifier.verify_token(&bad, now()),
            Err(HandoffError::InvalidClaims(_))
        ));
    }

    #[test]
    fn key_file_permissions_and_corruption_are_rejected() {
        let dir = TestDir::new("perms");
        let (signer, path) = valid_signer(&dir);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(matches!(
                HandoffVerifier::new(&path).verify_token("v1.a.b", now()),
                Err(HandoffError::InsecureKeyFile { .. })
            ));
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        // No temporary key files are left behind.
        let names: Vec<String> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().any(|name| name == "handoff.json"));
        assert!(!names.iter().any(|name| name.contains(".tmp-")));

        let token = signer.sign(HandoffPeer::Unknown).unwrap();
        fs::write(&path, b"{not-json").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert!(matches!(
            HandoffVerifier::new(&path).verify_token(&token, now()),
            Err(HandoffError::InvalidKeyFile(_))
        ));
        fs::remove_file(&path).unwrap();
        assert!(matches!(
            HandoffVerifier::new(&path).verify_token(&token, now()),
            Err(HandoffError::MissingKeyFile(_))
        ));
    }

    #[test]
    fn debug_errors_and_tokens_do_not_expose_the_handoff_key() {
        let dir = TestDir::new("secret");
        let (signer, path) = valid_signer(&dir);
        let key_text = BASE64.encode(signer.key.0);
        let token = signer.sign(HandoffPeer::Unknown).unwrap();
        assert!(!token.contains(&key_text));
        assert!(!format!("{signer:?}").contains(&key_text));
        assert!(!format!("{:?}", signer.key).contains(&key_text));
        let error = HandoffVerifier::new(path)
            .verify_token("v1.bad.bad", now())
            .unwrap_err();
        assert!(!error.to_string().contains(&key_text));
        assert!(!format!("{error:?}").contains(&key_text));
        let key_file = fs::read_to_string(dir.key_file()).unwrap();
        assert!(key_file.contains(&key_text), "test fixture sanity");
        assert!(!token.contains("Gateway"));
    }

    #[test]
    fn in_memory_registry_delivers_typed_handoff_without_headers_and_is_one_shot() {
        let dir = TestDir::new("memory");
        let (signer, _) = valid_signer(&dir);
        let runtime = HandoffRuntime::ephemeral();
        assert!(runtime.in_memory_len() == 0);
        let verified = signer
            .issue_verified(
                HandoffPeer::wireguard_peer(
                    "wg-public-key",
                    "10.7.0.2".parse().unwrap(),
                    Some("WG Peer".into()),
                ),
                now(),
            )
            .unwrap();
        runtime
            .register_in_memory("127.0.0.1:40000", verified.clone())
            .unwrap();
        assert_eq!(runtime.in_memory_len(), 1);
        let taken = runtime.take_in_memory("127.0.0.1:40000", now()).unwrap();
        assert_eq!(taken, verified);
        assert_eq!(
            taken.identity_source(),
            HandoffIdentitySource::WireGuardPeer
        );
        assert_eq!(taken.confidence(), HandoffConfidence::TransportConfirmed);
        assert!(runtime.take_in_memory("127.0.0.1:40000", now()).is_none());
        assert!(runtime
            .register_in_memory(
                "bad key",
                signer.issue_verified(HandoffPeer::Unknown, now()).unwrap()
            )
            .is_err());

        // Expired in-memory handoffs are discarded.
        let expired = HandoffSigner::generate_with_window(
            "expired-mem",
            1,
            "net",
            now() - 10_000,
            now() - 1_000,
        )
        .unwrap();
        let verified = expired
            .issue_verified(HandoffPeer::Unknown, now() - 10_000)
            .unwrap();
        runtime
            .register_in_memory("127.0.0.1:40001", verified)
            .unwrap();
        assert!(runtime.take_in_memory("127.0.0.1:40001", now()).is_none());
        assert_eq!(runtime.in_memory_len(), 0);
    }

    #[test]
    fn runtime_key_file_can_sign_unknown_source_and_verify_tokens() {
        let dir = TestDir::new("runtime");
        let (_signer, path) = valid_signer(&dir);
        let runtime = HandoffRuntime::with_key_file(&path);
        let token = runtime.sign_gateway_unknown_token(now()).unwrap();
        let verified = runtime.verify_token(&token, now()).unwrap();
        assert_eq!(verified.source_type(), "gateway");
        assert_eq!(verified.identity_source(), HandoffIdentitySource::Unknown);
        assert!(runtime.verify_token(&format!("{token}x"), now()).is_err());
    }

    #[test]
    fn instance_lifetime_tokens_survive_24h_until_stop_or_rotation() {
        let dir = TestDir::new("lifetime");
        let signer =
            HandoffSigner::generate_instance_lifetime("lifetime-instance", 1, "net").unwrap();
        let path = write_signer(&dir, &signer);
        let verifier = HandoffVerifier::new(&path);
        let token = signer
            .sign(HandoffPeer::tun_source_ip(
                "192.168.3.190".parse().unwrap(),
                None,
            ))
            .unwrap();
        let at = now();
        assert!(verifier.verify_token(&token, at).is_ok());
        let after_24h = at + 25 * 60 * 60 * 1000;
        let after_30d = at + 30 * 24 * 60 * 60 * 1000;
        let verified = verifier.verify_token(&token, after_24h).unwrap();
        assert_eq!(verified.client_ip(), Some("192.168.3.190".parse().unwrap()));
        assert!(verifier.verify_token(&token, after_30d).is_ok());

        // Successful stop/cleanup removes the key file; the old token is rejected.
        remove_handoff_file_if_instance(&path, "lifetime-instance").unwrap();
        assert!(!path.exists());
        assert!(matches!(
            verifier.verify_token(&token, after_24h),
            Err(HandoffError::MissingKeyFile(_))
        ));

        // Restart/rotation writes a new instance key; the old token is rejected.
        let restarted =
            HandoffSigner::generate_instance_lifetime("lifetime-instance", 2, "net").unwrap();
        restarted.write_key_file(&path, None).unwrap();
        assert_eq!(
            verifier.verify_token(&token, after_24h).unwrap_err(),
            HandoffError::InvalidSignature
        );
        let new_token = restarted.sign(HandoffPeer::Unknown).unwrap();
        assert!(verifier.verify_token(&new_token, after_24h).is_ok());
    }

    #[test]
    fn explicit_ttl_api_still_rejects_expired_tokens() {
        let dir = TestDir::new("ttl-api");
        let signer = HandoffSigner::generate_with_ttl("ttl-instance", 1, "net", 60_000).unwrap();
        let path = write_signer(&dir, &signer);
        let verifier = HandoffVerifier::new(&path);
        let token = signer.sign(HandoffPeer::Unknown).unwrap();
        let at = now();
        assert!(verifier.verify_token(&token, at).is_ok());
        assert_eq!(
            verifier.verify_token(&token, at + 61_000).unwrap_err(),
            HandoffError::Expired
        );
        // A signed token cannot alter the key-file validity window.
        let mut claims = signer.claims_for(HandoffPeer::Unknown);
        claims.not_after_ms = None;
        let tampered_window = signer.encode_claims(&claims).unwrap();
        assert!(matches!(
            verifier.verify_token(&tampered_window, at),
            Err(HandoffError::InvalidClaims(_))
        ));
    }

    #[test]
    fn redaction_hides_tokens_and_handoff_headers_from_log_output() {
        let dir = TestDir::new("redact");
        let (signer, _) = valid_signer(&dir);
        let token = signer
            .sign(HandoffPeer::tun_source_ip(
                "192.168.3.190".parse().unwrap(),
                None,
            ))
            .unwrap();
        let input = format!(
            "normal supervisor line\nX-ProxyBot-Handoff: {token}\nroutine error {token} end\nx-proxybot-handoff: raw-value\nv1.bad.bad\n"
        );
        let redacted = redact_handoff_tokens(&input);
        assert!(!redacted.contains(&token));
        assert!(!redacted.contains("raw-value"));
        assert!(redacted.contains("normal supervisor line"));
        assert!(redacted.contains("X-ProxyBot-Handoff: [redacted]"));
        assert!(redacted.contains("routine error [redacted-handoff-token] end"));
        assert!(redacted.contains("x-proxybot-handoff: [redacted]"));
        assert!(!redacted.contains("v1.bad.bad"));
        assert!(redacted.contains("[redacted-handoff-token]"));
    }

    #[test]
    fn explicit_handoff_path_is_bound_to_the_supplied_data_directory() {
        let root = Path::new("/tmp/proxybot-explicit-profile");
        assert_eq!(handoff_file_path(root), root.join("gateway-handoff.json"));
    }

    #[test]
    #[ignore = "R10 manual benchmark: run with --release --ignored --nocapture"]
    fn r10_handoff_sign_verify_microbenchmark() {
        let dir = TestDir::new("r10-bench");
        let signer =
            HandoffSigner::generate_instance_lifetime("r10-bench-instance", 1, "r10-bench-net")
                .unwrap();
        let path = write_signer(&dir, &signer);
        let verifier = HandoffVerifier::new(&path);
        let peer = HandoffPeer::wireguard_peer(
            "wg-r10-bench-public-key",
            "10.7.0.33".parse().unwrap(),
            Some("R10 bench".into()),
        );
        for _ in 0..50 {
            let token = signer.sign(peer.clone()).unwrap();
            assert!(verifier.verify_token(&token, now()).is_ok());
        }
        let count = 2_000usize;
        let started = std::time::Instant::now();
        for _ in 0..count {
            let token = signer.sign(peer.clone()).unwrap();
            let verified = verifier.verify_token(&token, now()).unwrap();
            assert!(matches!(
                verified.peer(),
                HandoffPeer::WireGuardPeer { transport_peer_id, .. }
                    if transport_peer_id == "wg-r10-bench-public-key"
            ));
        }
        let elapsed = started.elapsed();
        let micros = elapsed.as_secs_f64() * 1_000_000.0 / count as f64;
        let per_second = count as f64 / elapsed.as_secs_f64();
        eprintln!(
            "R10 handoff microbenchmark: count={count} total_ms={:.2} avg_sign_verify_us={micros:.1} ops_per_sec={per_second:.0} (includes key-file read per verify)",
            elapsed.as_secs_f64() * 1000.0
        );
        assert!(
            micros < 1_000_000.0,
            "sign+verify unexpectedly pathological"
        );
    }
}
