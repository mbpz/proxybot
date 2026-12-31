//! MIN-39 / MIN-92 single-writer profile lease and secure instance discovery.
//!
//! A profile is a Lite/engine data directory. Only one live runtime may own a
//! profile at a time. Ownership is enforced with an OS advisory exclusive file
//! lock (`profile.lock`) held by [`ProfileLease`] for the entire lifetime of
//! the SQLite store, CA, capture listeners and Gateway integration. The kernel
//! releases the lock when the holder exits, crashes or is killed; the lock file
//! is intentionally never unlinked while locked (unlinking would introduce an
//! inode race). Volatile PID/PID-like discovery data is never treated as
//! ownership authority.
//!
//! `profile.json` is a strictly validated, non-sensitive, atomically published
//! discovery document. It contains version, owning client (Lite or Desktop),
//! PID + process-start hint, a unique startup instance id, profile hash, an
//! optional public CA SHA-256 fingerprint, capabilities, negotiated schema
//! generation and listener/loopback UI ports. It never contains API tokens, CA
//! private keys, WireGuard peer configuration or other secrets. Discovery is
//! replaced on a clean start and removed when the owning lease drops; a crash
//! may leave a stale document, which the next lock holder recovers safely.
//!
//! Untrusted discovery input is never followed through symlinks, must be a
//! regular file owned by the current user with mode `0600` on Unix, is size
//! bounded, rejects unknown fields (including forged secret fields) and is
//! validated against the expected profile hash and loopback-only UI URL.

use crate::store::{SchemaError, SchemaGeneration};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

pub const PROFILE_LOCK_FILE: &str = "profile.lock";
pub const PROFILE_DISCOVERY_FILE: &str = "profile.json";
/// Version written by this binary. Version 1 metadata from older Lite owners
/// is still accepted for busy-owner diagnostics (never as ownership proof).
pub const PROFILE_DISCOVERY_VERSION: u32 = 2;
const PROFILE_DISCOVERY_VERSION_V1: u32 = 1;
/// Maximum accepted/published discovery JSON size.
pub const MAX_DISCOVERY_BYTES: usize = 16 * 1024;

const SECURE_FILE_MODE: u32 = 0o600;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn process_started_at_ms() -> i64 {
    static STARTED: OnceLock<i64> = OnceLock::new();
    *STARTED.get_or_init(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(1)
            .max(1)
    })
}

/// Typed failures from profile locking, discovery validation and schema
/// negotiation. Callers can branch on [`ProfileError::Busy`] without parsing
/// display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileError {
    /// Another live process owns the OS profile lock. `occupant` is present
    /// only when the published discovery document passed strict validation.
    Busy {
        profile_dir: PathBuf,
        profile_hash: String,
        occupant: Option<Box<ProfileMetadata>>,
        occupant_problem: Option<String>,
    },
    UnsafeProfileDir {
        path: PathBuf,
        reason: String,
    },
    UnsafeLockFile {
        path: PathBuf,
        reason: String,
    },
    UnsafeDiscovery {
        path: PathBuf,
        reason: String,
    },
    InvalidDiscovery {
        path: PathBuf,
        reason: String,
    },
    ProfileReleased,
    WrongProfileDir {
        expected: PathBuf,
        actual: PathBuf,
    },
    Schema(SchemaError),
    Io {
        path: Option<PathBuf>,
        operation: &'static str,
        message: String,
    },
}

impl ProfileError {
    pub(crate) fn io(
        path: Option<&Path>,
        operation: &'static str,
        error: impl fmt::Display,
    ) -> Self {
        Self::Io {
            path: path.map(Path::to_path_buf),
            operation,
            message: error.to_string(),
        }
    }

    fn is_profile_busy(&self) -> bool {
        matches!(self, Self::Busy { .. })
    }
}

impl fmt::Display for ProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Busy {
                profile_dir,
                occupant,
                occupant_problem,
                ..
            } => {
                write!(f, "profile {} is already in use", profile_dir.display())?;
                if let Some(meta) = occupant {
                    write!(
                        f,
                        " by {} {} (pid {}, instance {})",
                        meta.client.display_name(),
                        meta.app_version,
                        meta.pid,
                        meta.instance_id
                    )?;
                    if meta.client == ProfileClient::Lite && !meta.ui_url.is_empty() {
                        write!(f, "\n  Existing Lite UI: {}", meta.ui_url)?;
                    }
                } else {
                    f.write_str(" by another ProxyBot process")?;
                }
                if let Some(problem) = occupant_problem {
                    write!(f, "\n  Discovery metadata: {problem}")?;
                }
                write!(
                    f,
                    "\n  Lite and Desktop share one profile but only one client may own it at a time. Stop the running owner or start with an isolated profile directory (Lite: --data-dir/PROXYBOT_DATA_DIR; Desktop: PB2_DATA_DIR/PROXYBOT_DATA_DIR). Current profile: {}.",
                    profile_dir.display()
                )
            }
            Self::UnsafeProfileDir { path, reason } => {
                write!(f, "unsafe profile directory {}: {reason}", path.display())
            }
            Self::UnsafeLockFile { path, reason } => {
                write!(f, "unsafe profile lock file {}: {reason}", path.display())
            }
            Self::UnsafeDiscovery { path, reason } => {
                write!(
                    f,
                    "unsafe profile discovery file {}: {reason}",
                    path.display()
                )
            }
            Self::InvalidDiscovery { path, reason } => {
                write!(
                    f,
                    "invalid profile discovery file {}: {reason}",
                    path.display()
                )
            }
            Self::ProfileReleased => f.write_str("profile lease is no longer active"),
            Self::WrongProfileDir { expected, actual } => write!(
                f,
                "path {} is outside the leased profile directory {}",
                actual.display(),
                expected.display()
            ),
            Self::Schema(error) => write!(f, "{error}"),
            Self::Io {
                path,
                operation,
                message,
            } => match path {
                Some(path) => write!(f, "{operation} {}: {message}", path.display()),
                None => write!(f, "{operation}: {message}"),
            },
        }
    }
}

impl std::error::Error for ProfileError {}

impl From<SchemaError> for ProfileError {
    fn from(error: SchemaError) -> Self {
        Self::Schema(error)
    }
}

/// Non-sensitive capability flags advertised in discovery metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileCapability {
    Proxy,
    Transparent,
    TlsMitm,
    WebUi,
    DeviceCaPage,
    GatewayLegacy,
    GatewayBeta,
}

/// Which product front-end owns the profile. Both clients use the same
/// profile directory and CA; only one may hold the OS lease at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileClient {
    #[default]
    Lite,
    Desktop,
}

impl ProfileClient {
    pub fn label(self) -> &'static str {
        match self {
            Self::Lite => "lite",
            Self::Desktop => "desktop",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Lite => "ProxyBot Lite",
            Self::Desktop => "ProxyBot Desktop",
        }
    }
}

/// Public listener ports advertised for the existing instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfilePorts {
    pub proxy: u16,
    pub transparent: u16,
    pub web: u16,
    pub ca: u16,
}

/// Atomically published, strictly bounded discovery metadata.
///
/// New fields require a discovery-version bump; unknown fields are rejected
/// so forged documents cannot smuggle tokens, keys or peer configuration into
/// readers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileMetadata {
    pub discovery_version: u32,
    pub app_version: String,
    pub pid: u32,
    /// Process-start identity hint (milliseconds since Unix epoch, captured
    /// once per process). Ownership authority remains the OS file lock.
    pub process_started_at_ms: i64,
    /// Unique startup instance id (32 lowercase hex characters).
    pub instance_id: String,
    pub profile_hash: String,
    pub schema: SchemaGeneration,
    pub capabilities: Vec<ProfileCapability>,
    pub ui_url: String,
    pub ports: ProfilePorts,
    /// Owning client. Version 1 metadata omitted this field and was always
    /// published by Lite, so it defaults to `lite` for old-reader fallback.
    #[serde(default)]
    pub client: ProfileClient,
    /// Lowercase SHA-256 of the DER-encoded public `ca.pem` certificate. This
    /// is public material only (never the private key) and lets Lite/Desktop
    /// prove they use the same CA without copying or exposing `ca.key`.
    #[serde(default)]
    pub ca_fingerprint_sha256: Option<String>,
}

impl ProfileMetadata {
    /// Build metadata owned by `lease`, filling pid/start/instance/hash.
    pub fn for_lease(
        lease: &ProfileLease,
        app_version: impl Into<String>,
        schema: SchemaGeneration,
        capabilities: impl IntoIterator<Item = ProfileCapability>,
        ports: ProfilePorts,
        ui_url: impl Into<String>,
    ) -> Self {
        let mut capabilities: Vec<ProfileCapability> = capabilities.into_iter().collect();
        capabilities.sort_by_key(|capability| capability.sort_key());
        capabilities.dedup();
        Self {
            discovery_version: PROFILE_DISCOVERY_VERSION,
            app_version: app_version.into(),
            pid: lease.pid,
            process_started_at_ms: lease.process_started_at_ms,
            instance_id: lease.instance_id.clone(),
            profile_hash: lease.profile_hash.clone(),
            schema,
            capabilities,
            ui_url: ui_url.into(),
            ports,
            client: ProfileClient::Lite,
            ca_fingerprint_sha256: None,
        }
    }

    pub fn with_client(mut self, client: ProfileClient) -> Self {
        self.client = client;
        self
    }

    pub fn with_ca_fingerprint(mut self, fingerprint_sha256: impl Into<String>) -> Self {
        self.ca_fingerprint_sha256 = Some(fingerprint_sha256.into());
        self
    }

    /// Strict untrusted-input validation against the expected profile hash.
    pub fn validate(&self, expected_profile_hash: &str) -> Result<(), String> {
        if self.discovery_version != PROFILE_DISCOVERY_VERSION
            && self.discovery_version != PROFILE_DISCOVERY_VERSION_V1
        {
            return Err(format!(
                "unsupported discovery_version {} (supported: {}, {})",
                self.discovery_version, PROFILE_DISCOVERY_VERSION_V1, PROFILE_DISCOVERY_VERSION
            ));
        }
        if !is_lower_hex(&self.profile_hash, 64) || self.profile_hash != expected_profile_hash {
            return Err("profile_hash does not match this profile".into());
        }
        if !is_safe_token(&self.app_version, 1, 64) {
            return Err("app_version is empty or contains unsupported characters".into());
        }
        if self.pid == 0 {
            return Err("pid must be non-zero".into());
        }
        if self.process_started_at_ms <= 0 {
            return Err("process_started_at_ms must be positive".into());
        }
        if !is_lower_hex(&self.instance_id, 32) {
            return Err("instance_id must be 32 lowercase hex characters".into());
        }
        self.schema
            .validate()
            .map_err(|reason| format!("schema: {reason}"))?;
        if self.capabilities.is_empty() {
            return Err("capabilities must not be empty".into());
        }
        let mut seen = Vec::with_capacity(self.capabilities.len());
        for capability in &self.capabilities {
            if seen.contains(capability) {
                return Err("capabilities contain duplicates".into());
            }
            seen.push(*capability);
        }
        if self.ports.proxy == 0 || self.ports.transparent == 0 {
            return Err("proxy and transparent ports must be non-zero".into());
        }
        if self.discovery_version == PROFILE_DISCOVERY_VERSION_V1 {
            if self.ports.web == 0 || self.ports.ca == 0 {
                return Err("v1 discovery requires non-zero web and ca ports".into());
            }
            if self.client != ProfileClient::Lite || self.ca_fingerprint_sha256.is_some() {
                return Err(
                    "v1 discovery only supports Lite owners without a CA fingerprint".into(),
                );
            }
            validate_ui_url(&self.ui_url, self.ports.web)?;
        } else {
            if self.ports.web == 0 {
                if !self.ui_url.is_empty() {
                    return Err("ui_url must be empty when ports.web is 0".into());
                }
            } else {
                validate_ui_url(&self.ui_url, self.ports.web)?;
            }
            if let Some(fingerprint) = &self.ca_fingerprint_sha256 {
                if !is_lower_hex(fingerprint, 64) {
                    return Err("ca_fingerprint_sha256 must be 64 lowercase hex characters".into());
                }
            }
        }
        Ok(())
    }
}

impl ProfileCapability {
    fn sort_key(self) -> u8 {
        match self {
            Self::Proxy => 0,
            Self::Transparent => 1,
            Self::TlsMitm => 2,
            Self::WebUi => 3,
            Self::DeviceCaPage => 4,
            Self::GatewayLegacy => 5,
            Self::GatewayBeta => 6,
        }
    }
}

fn is_safe_token(value: &str, min_len: usize, max_len: usize) -> bool {
    let len = value.len();
    if len < min_len || len > max_len {
        return false;
    }
    value
        .bytes()
        .all(|byte| byte.is_ascii_graphic() && !matches!(byte, b'/' | b'\\' | b'@' | b':' | b'"'))
}

fn is_lower_hex(value: &str, exact_len: usize) -> bool {
    value.len() == exact_len
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate_ui_url(url: &str, web_port: u16) -> Result<(), String> {
    if url.is_empty() || url.len() > 128 {
        return Err("ui_url is empty or too long".into());
    }
    if url
        .chars()
        .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err("ui_url contains control or whitespace characters".into());
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| "ui_url must use http:// on loopback".to_string())?;
    let rest = if let Some(rest) = rest.strip_prefix("127.0.0.1:") {
        rest
    } else if let Some(rest) = rest.strip_prefix("localhost:") {
        rest
    } else if let Some(rest) = rest.strip_prefix("[::1]:") {
        rest
    } else {
        return Err("ui_url must target 127.0.0.1, localhost or [::1]".into());
    };
    let (port_text, suffix) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if !suffix.is_empty() && suffix != "/" {
        return Err("ui_url must not contain a path or query".into());
    }
    if port_text.is_empty() || !port_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("ui_url port is invalid".into());
    }
    let port: u16 = port_text
        .parse()
        .map_err(|_| "ui_url port is invalid".to_string())?;
    if port == 0 || port != web_port {
        return Err("ui_url port does not match ports.web".into());
    }
    Ok(())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, bytes);
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn random_instance_id() -> Result<String, ProfileError> {
    let mut bytes = [0u8; 16];
    aws_lc_rs::rand::fill(&mut bytes)
        .map_err(|_| ProfileError::io(None, "generate profile instance id", "OS RNG failed"))?;
    let mut out = String::with_capacity(32);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

fn apply_no_follow(options: &mut OpenOptions) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: do not traverse a symlink/reparse point.
        options.custom_flags(0x0020_0000);
    }
}

fn check_secure_regular(meta: &Metadata, path: &Path) -> Result<(), ProfileError> {
    let file_type = meta.file_type();
    if file_type.is_symlink() {
        return Err(ProfileError::UnsafeDiscovery {
            path: path.to_path_buf(),
            reason: "symbolic links are not followed".into(),
        });
    }
    if !file_type.is_file() {
        return Err(ProfileError::UnsafeDiscovery {
            path: path.to_path_buf(),
            reason: "path is not a regular file".into(),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let expected_uid = unsafe { libc::geteuid() };
        if meta.uid() != expected_uid {
            return Err(ProfileError::UnsafeDiscovery {
                path: path.to_path_buf(),
                reason: format!(
                    "file owner uid {} does not match current user uid {}",
                    meta.uid(),
                    expected_uid
                ),
            });
        }
        let mode = meta.permissions().mode() & 0o777;
        if mode != SECURE_FILE_MODE {
            return Err(ProfileError::UnsafeDiscovery {
                path: path.to_path_buf(),
                reason: format!(
                    "insecure file permissions {mode:04o} (expected {SECURE_FILE_MODE:04o})"
                ),
            });
        }
    }
    Ok(())
}

fn check_lock_regular(meta: &Metadata, path: &Path) -> Result<(), ProfileError> {
    match check_secure_regular(meta, path) {
        Ok(()) => Ok(()),
        Err(ProfileError::UnsafeDiscovery { reason, .. }) => Err(ProfileError::UnsafeLockFile {
            path: path.to_path_buf(),
            reason,
        }),
        Err(other) => Err(other),
    }
}

enum DiscoveryInspection {
    Missing,
    Valid(ProfileMetadata),
    Unsafe(String),
    Invalid(String),
}

fn inspect_discovery(path: &Path, expected_profile_hash: &str) -> DiscoveryInspection {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return DiscoveryInspection::Missing;
        }
        Err(error) => return DiscoveryInspection::Invalid(format!("inspect: {error}")),
    };
    if let Err(error) = check_secure_regular(&meta, path) {
        return DiscoveryInspection::Unsafe(match error {
            ProfileError::UnsafeDiscovery { reason, .. } => reason,
            other => other.to_string(),
        });
    }
    if meta.len() > MAX_DISCOVERY_BYTES as u64 {
        return DiscoveryInspection::Invalid(format!(
            "size {} exceeds {MAX_DISCOVERY_BYTES} bytes",
            meta.len()
        ));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    apply_no_follow(&mut options);
    let mut file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return DiscoveryInspection::Missing;
        }
        Err(error) => {
            return DiscoveryInspection::Invalid(format!("open without following links: {error}"))
        }
    };
    let meta = match file.metadata() {
        Ok(meta) => meta,
        Err(error) => return DiscoveryInspection::Invalid(format!("stat: {error}")),
    };
    if let Err(error) = check_secure_regular(&meta, path) {
        return DiscoveryInspection::Unsafe(match error {
            ProfileError::UnsafeDiscovery { reason, .. } => reason,
            other => other.to_string(),
        });
    }
    let mut bytes = Vec::new();
    if let Err(error) = std::io::Read::by_ref(&mut file)
        .take((MAX_DISCOVERY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
    {
        return DiscoveryInspection::Invalid(format!("read: {error}"));
    }
    if bytes.len() > MAX_DISCOVERY_BYTES {
        return DiscoveryInspection::Invalid(format!("size exceeds {MAX_DISCOVERY_BYTES} bytes"));
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => return DiscoveryInspection::Invalid("content is not valid UTF-8".into()),
    };
    let parsed: ProfileMetadata = match serde_json::from_str(&text) {
        Ok(parsed) => parsed,
        Err(error) => return DiscoveryInspection::Invalid(format!("JSON/schema: {error}")),
    };
    if let Err(reason) = parsed.validate(expected_profile_hash) {
        return DiscoveryInspection::Invalid(reason);
    }
    DiscoveryInspection::Valid(parsed)
}

/// Compute the stable non-sensitive hash of a profile directory (SHA-256 of
/// the canonical path, lowercase hex).
pub fn profile_hash_for_dir(profile_dir: &Path) -> Result<String, ProfileError> {
    let canonical = fs::canonicalize(profile_dir).map_err(|error| {
        ProfileError::io(Some(profile_dir), "canonicalize profile directory", error)
    })?;
    Ok(sha256_hex(canonical.to_string_lossy().as_bytes()))
}

/// Read and strictly validate discovery metadata from `profile_dir`.
/// Returns `Ok(None)` only when `profile.json` is absent.
pub fn read_profile_discovery(profile_dir: &Path) -> Result<Option<ProfileMetadata>, ProfileError> {
    let hash = profile_hash_for_dir(profile_dir)?;
    let path = fs::canonicalize(profile_dir)
        .map_err(|error| {
            ProfileError::io(Some(profile_dir), "canonicalize profile directory", error)
        })?
        .join(PROFILE_DISCOVERY_FILE);
    match inspect_discovery(&path, &hash) {
        DiscoveryInspection::Missing => Ok(None),
        DiscoveryInspection::Valid(meta) => Ok(Some(meta)),
        DiscoveryInspection::Unsafe(reason) => Err(ProfileError::UnsafeDiscovery { path, reason }),
        DiscoveryInspection::Invalid(reason) => {
            Err(ProfileError::InvalidDiscovery { path, reason })
        }
    }
}

/// RAII OS-backed single-writer lease for one profile directory.
///
/// Dropping the lease removes its own discovery document (if still published)
/// and releases the advisory lock. Keep the lease alive until the capture
/// runtime and engine worker have stopped; [`ProfileLease::clear_discovery`]
/// may be called after a graceful shutdown and before the lease drops.
pub struct ProfileLease {
    canonical_dir: PathBuf,
    lock_path: PathBuf,
    discovery_path: PathBuf,
    profile_hash: String,
    instance_id: String,
    pid: u32,
    process_started_at_ms: i64,
    lock_file: File,
    active: AtomicBool,
    published: AtomicBool,
}

impl fmt::Debug for ProfileLease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProfileLease")
            .field("profile_dir", &self.canonical_dir)
            .field("profile_hash", &self.profile_hash)
            .field("instance_id", &self.instance_id)
            .field("pid", &self.pid)
            .field("active", &self.active.load(Ordering::SeqCst))
            .finish()
    }
}

impl ProfileLease {
    /// Acquire the exclusive OS lock for `profile_dir`. The profile directory
    /// (and lock file) may be created, but no SQLite/CA/listener work happens
    /// here. A valid stale discovery file is discarded only after the lock is
    /// held; unsafe (symlink/non-regular/foreign/insecure) files fail closed.
    pub fn acquire(profile_dir: impl AsRef<Path>) -> Result<Self, ProfileError> {
        let input = profile_dir.as_ref();
        if input.as_os_str().is_empty() {
            return Err(ProfileError::UnsafeProfileDir {
                path: input.to_path_buf(),
                reason: "profile directory path is empty".into(),
            });
        }
        match fs::symlink_metadata(input) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(ProfileError::UnsafeProfileDir {
                        path: input.to_path_buf(),
                        reason: "profile directory must not be a symbolic link".into(),
                    });
                }
                if !meta.is_dir() {
                    return Err(ProfileError::UnsafeProfileDir {
                        path: input.to_path_buf(),
                        reason: "profile path exists and is not a directory".into(),
                    });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(input).map_err(|error| {
                    ProfileError::io(Some(input), "create profile directory", error)
                })?;
            }
            Err(error) => {
                return Err(ProfileError::io(
                    Some(input),
                    "inspect profile directory",
                    error,
                ))
            }
        }
        let canonical_dir = fs::canonicalize(input).map_err(|error| {
            ProfileError::io(Some(input), "canonicalize profile directory", error)
        })?;
        let meta = fs::symlink_metadata(&canonical_dir).map_err(|error| {
            ProfileError::io(Some(&canonical_dir), "inspect profile directory", error)
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(ProfileError::UnsafeProfileDir {
                path: canonical_dir,
                reason: "canonical profile path is not a real directory".into(),
            });
        }
        let profile_hash = sha256_hex(canonical_dir.to_string_lossy().as_bytes());
        let lock_path = canonical_dir.join(PROFILE_LOCK_FILE);
        let discovery_path = canonical_dir.join(PROFILE_DISCOVERY_FILE);

        match fs::symlink_metadata(&lock_path) {
            Ok(meta) => check_lock_regular(&meta, &lock_path)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(ProfileError::io(
                    Some(&lock_path),
                    "inspect profile lock file",
                    error,
                ))
            }
        }

        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true);
        apply_no_follow(&mut options);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(SECURE_FILE_MODE);
        }
        let lock_file = match options.open(&lock_path) {
            Ok(file) => file,
            Err(error) => {
                #[cfg(unix)]
                if error.raw_os_error() == Some(libc::ELOOP) {
                    return Err(ProfileError::UnsafeLockFile {
                        path: lock_path,
                        reason: "symbolic links are not followed".into(),
                    });
                }
                return Err(ProfileError::io(
                    Some(&lock_path),
                    "open profile lock file",
                    error,
                ));
            }
        };
        let lock_meta = lock_file
            .metadata()
            .map_err(|error| ProfileError::io(Some(&lock_path), "stat profile lock file", error))?;
        check_lock_regular(&lock_meta, &lock_path)?;

        match lock_file.try_lock() {
            Ok(()) => {}
            Err(std::fs::TryLockError::WouldBlock) => {
                let (occupant, occupant_problem) =
                    match inspect_discovery(&discovery_path, &profile_hash) {
                        DiscoveryInspection::Valid(meta) => (Some(Box::new(meta)), None),
                        DiscoveryInspection::Missing => {
                            (None, Some("not published yet for the running owner".into()))
                        }
                        DiscoveryInspection::Unsafe(reason) => {
                            (None, Some(format!("rejected unsafe metadata: {reason}")))
                        }
                        DiscoveryInspection::Invalid(reason) => {
                            (None, Some(format!("rejected invalid metadata: {reason}")))
                        }
                    };
                return Err(ProfileError::Busy {
                    profile_dir: canonical_dir,
                    profile_hash,
                    occupant,
                    occupant_problem,
                });
            }
            Err(std::fs::TryLockError::Error(error)) => {
                return Err(ProfileError::io(
                    Some(&lock_path),
                    "acquire profile OS lock",
                    error,
                ))
            }
        }

        // The lock is now held. Any previous discovery document belongs to a
        // dead/stale owner: validate its path safety and discard it so a new
        // owner never advertises stale or forged details while starting.
        match fs::symlink_metadata(&discovery_path) {
            Ok(meta) => match check_secure_regular(&meta, &discovery_path) {
                Ok(()) => {
                    fs::remove_file(&discovery_path).map_err(|error| {
                        ProfileError::io(
                            Some(&discovery_path),
                            "remove stale profile discovery file",
                            error,
                        )
                    })?;
                }
                Err(ProfileError::UnsafeDiscovery { reason, .. }) => {
                    return Err(ProfileError::UnsafeDiscovery {
                        path: discovery_path,
                        reason,
                    });
                }
                Err(error) => return Err(error),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(ProfileError::io(
                    Some(&discovery_path),
                    "inspect profile discovery file",
                    error,
                ))
            }
        }

        let instance_id = random_instance_id()?;
        Ok(Self {
            canonical_dir,
            lock_path,
            discovery_path,
            profile_hash,
            instance_id,
            pid: std::process::id(),
            process_started_at_ms: process_started_at_ms(),
            lock_file,
            active: AtomicBool::new(true),
            published: AtomicBool::new(false),
        })
    }

    pub fn profile_dir(&self) -> &Path {
        &self.canonical_dir
    }

    pub fn lock_path(&self) -> &Path {
        &self.lock_path
    }

    pub fn discovery_path(&self) -> &Path {
        &self.discovery_path
    }

    pub fn profile_hash(&self) -> &str {
        &self.profile_hash
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn process_started_at_ms(&self) -> i64 {
        self.process_started_at_ms
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }

    pub fn ensure_active(&self) -> Result<(), ProfileError> {
        if self.is_active() {
            Ok(())
        } else {
            Err(ProfileError::ProfileReleased)
        }
    }

    /// Require the lease to be active and cover `path`'s directory (for
    /// example the SQLite database file or CA directory inside the profile).
    pub fn ensure_covers_dir(&self, dir: &Path) -> Result<(), ProfileError> {
        self.ensure_active()?;
        let actual = fs::canonicalize(dir)
            .map_err(|error| ProfileError::io(Some(dir), "canonicalize profile path", error))?;
        if actual != self.canonical_dir {
            return Err(ProfileError::WrongProfileDir {
                expected: self.canonical_dir.clone(),
                actual,
            });
        }
        Ok(())
    }

    pub fn ensure_covers_file(&self, path: &Path) -> Result<(), ProfileError> {
        self.ensure_active()?;
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty());
        let actual = match parent {
            Some(parent) => fs::canonicalize(parent),
            None => fs::canonicalize(Path::new(".")),
        }
        .map_err(|error| ProfileError::io(Some(path), "canonicalize profile file parent", error))?;
        if actual != self.canonical_dir {
            return Err(ProfileError::WrongProfileDir {
                expected: self.canonical_dir.clone(),
                actual,
            });
        }
        Ok(())
    }

    /// Atomically replace `profile.json` with validated, non-sensitive metadata.
    pub fn publish(&self, metadata: ProfileMetadata) -> Result<(), ProfileError> {
        self.ensure_active()?;
        metadata
            .validate(&self.profile_hash)
            .map_err(|reason| ProfileError::InvalidDiscovery {
                path: self.discovery_path.clone(),
                reason,
            })?;
        if metadata.pid != self.pid
            || metadata.process_started_at_ms != self.process_started_at_ms
            || metadata.instance_id != self.instance_id
        {
            return Err(ProfileError::InvalidDiscovery {
                path: self.discovery_path.clone(),
                reason: "pid/process_started_at_ms/instance_id must match this lease".into(),
            });
        }
        match fs::symlink_metadata(&self.discovery_path) {
            Ok(meta) => match check_secure_regular(&meta, &self.discovery_path) {
                Ok(()) => {}
                Err(ProfileError::UnsafeDiscovery { reason, .. }) => {
                    return Err(ProfileError::UnsafeDiscovery {
                        path: self.discovery_path.clone(),
                        reason,
                    });
                }
                Err(error) => return Err(error),
            },
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(ProfileError::io(
                    Some(&self.discovery_path),
                    "inspect profile discovery file",
                    error,
                ))
            }
        }
        let mut bytes =
            serde_json::to_vec(&metadata).map_err(|error| ProfileError::InvalidDiscovery {
                path: self.discovery_path.clone(),
                reason: format!("serialize: {error}"),
            })?;
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }
        if bytes.len() > MAX_DISCOVERY_BYTES {
            return Err(ProfileError::InvalidDiscovery {
                path: self.discovery_path.clone(),
                reason: format!("serialized size {} exceeds limit", bytes.len()),
            });
        }

        let temp_path = loop {
            let candidate = self.canonical_dir.join(format!(
                ".{PROFILE_DISCOVERY_FILE}.tmp.{}.{}",
                self.pid,
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            apply_no_follow(&mut options);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(SECURE_FILE_MODE);
            }
            match options.open(&candidate) {
                Ok(file) => break (candidate, file),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    return Err(ProfileError::io(
                        Some(&candidate),
                        "create profile discovery temp file",
                        error,
                    ))
                }
            }
        };
        let (temp_path, mut temp_file) = temp_path;
        let write_result = (|| -> io::Result<()> {
            temp_file.write_all(&bytes)?;
            temp_file.sync_all()?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&temp_path, fs::Permissions::from_mode(SECURE_FILE_MODE))?;
            }
            Ok(())
        })();
        drop(temp_file);
        if let Err(error) = write_result {
            let _ = fs::remove_file(&temp_path);
            return Err(ProfileError::io(
                Some(&temp_path),
                "write profile discovery temp file",
                error,
            ));
        }
        if let Err(error) = fs::rename(&temp_path, &self.discovery_path) {
            let _ = fs::remove_file(&temp_path);
            return Err(ProfileError::io(
                Some(&self.discovery_path),
                "atomically publish profile discovery file",
                error,
            ));
        }
        #[cfg(unix)]
        {
            if let Ok(dir) = File::open(&self.canonical_dir) {
                let _ = dir.sync_all();
            }
        }
        self.published.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn remove_published_discovery(&self) -> Result<(), ProfileError> {
        if !self.published.swap(false, Ordering::SeqCst) {
            return Ok(());
        }
        match fs::symlink_metadata(&self.discovery_path) {
            Ok(meta) => {
                if let Err(ProfileError::UnsafeDiscovery { reason, .. }) =
                    check_secure_regular(&meta, &self.discovery_path)
                {
                    return Err(ProfileError::UnsafeDiscovery {
                        path: self.discovery_path.clone(),
                        reason,
                    });
                }
                match fs::remove_file(&self.discovery_path) {
                    Ok(()) => Ok(()),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
                    Err(error) => Err(ProfileError::io(
                        Some(&self.discovery_path),
                        "remove profile discovery file",
                        error,
                    )),
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(ProfileError::io(
                Some(&self.discovery_path),
                "inspect profile discovery file",
                error,
            )),
        }
    }

    /// Remove this lease's discovery document (if it was published) while the
    /// lock is still held. Safe to call after runtime shutdown.
    pub fn clear_discovery(&self) -> Result<(), ProfileError> {
        self.ensure_active()?;
        self.remove_published_discovery()
    }
}

impl Drop for ProfileLease {
    fn drop(&mut self) {
        self.active.store(false, Ordering::SeqCst);
        let _ = self.remove_published_discovery();
        let _ = self.lock_file.unlock();
    }
}

impl ProfileError {
    /// True only for a validated/unvalidated live-lock contention failure.
    pub fn is_busy(&self) -> bool {
        self.is_profile_busy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempProfile {
        dir: PathBuf,
    }

    impl TempProfile {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "proxybot-engine-profile-{label}-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            Self { dir }
        }
    }

    impl Drop for TempProfile {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn metadata_for(lease: &ProfileLease) -> ProfileMetadata {
        ProfileMetadata::for_lease(
            lease,
            "2.1.1",
            crate::store::CURRENT_SCHEMA,
            [
                ProfileCapability::Proxy,
                ProfileCapability::Transparent,
                ProfileCapability::TlsMitm,
                ProfileCapability::WebUi,
                ProfileCapability::DeviceCaPage,
            ],
            ProfilePorts {
                proxy: 8088,
                transparent: 8089,
                web: 8899,
                ca: 8090,
            },
            "http://127.0.0.1:8899",
        )
    }

    fn write_secure(path: &Path, bytes: &[u8]) {
        fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    #[test]
    fn exclusive_lock_busy_reports_validated_occupant_and_releases_on_drop() {
        let temp = TempProfile::new("busy");
        let first = ProfileLease::acquire(&temp.dir).unwrap();
        let metadata = metadata_for(&first);
        first.publish(metadata.clone()).unwrap();

        let second = ProfileLease::acquire(&temp.dir).unwrap_err();
        match second {
            ProfileError::Busy {
                occupant,
                occupant_problem,
                ..
            } => {
                assert_eq!(occupant.as_deref(), Some(&metadata));
                assert!(occupant_problem.is_none());
            }
            other => panic!("expected Busy, got {other:?}"),
        }
        // Display includes occupant/version/UI and actionable hints but no secrets.
        let text = ProfileLease::acquire(&temp.dir).unwrap_err().to_string();
        assert!(text.contains("ProxyBot Lite 2.1.1"), "{text}");
        assert!(text.contains("http://127.0.0.1:8899"), "{text}");
        assert!(text.contains("--data-dir"), "{text}");
        assert!(!text.contains("PRIVATE KEY"));

        drop(first);
        let third = ProfileLease::acquire(&temp.dir).unwrap();
        // Clean drop removed the discovery file; stale lock file remains unlocked.
        assert!(fs::metadata(third.discovery_path()).is_err());
        third.publish(metadata_for(&third)).unwrap();
    }

    #[test]
    fn lock_contention_between_two_handles_is_exclusive() {
        let temp = TempProfile::new("handles");
        let first = ProfileLease::acquire(&temp.dir).unwrap();
        let err = ProfileLease::acquire(&temp.dir).unwrap_err();
        assert!(err.is_busy());
        drop(first);
        let second = ProfileLease::acquire(&temp.dir).unwrap();
        assert!(second.is_active());
    }

    #[test]
    fn stale_and_corrupt_discovery_is_recovered_but_unsafe_is_rejected() {
        let temp = TempProfile::new("stale");
        fs::create_dir_all(&temp.dir).unwrap();
        let canonical = fs::canonicalize(&temp.dir).unwrap();
        let path = canonical.join(PROFILE_DISCOVERY_FILE);
        write_secure(&path, b"{not valid json");
        let lease = ProfileLease::acquire(&temp.dir).unwrap();
        assert!(!path.exists(), "stale corrupt discovery must be discarded");
        lease.publish(metadata_for(&lease)).unwrap();
        assert!(path.exists());
        drop(lease);

        // Symlink is never followed even when the lock is free.
        let target = temp.dir.join("target.json");
        fs::write(&target, b"secret").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            symlink(&target, &path).unwrap();
            let err = ProfileLease::acquire(&temp.dir).unwrap_err();
            assert!(
                matches!(err, ProfileError::UnsafeDiscovery { .. }),
                "{err:?}"
            );
            assert_eq!(fs::read(&target).unwrap(), b"secret");
            fs::remove_file(&path).unwrap();
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            write_secure(&path, b"{}");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            let err = ProfileLease::acquire(&temp.dir).unwrap_err();
            assert!(
                matches!(err, ProfileError::UnsafeDiscovery { .. }),
                "{err:?}"
            );
        }
    }

    #[test]
    fn publish_is_atomic_private_and_contains_no_secrets() {
        let temp = TempProfile::new("publish");
        let lease = ProfileLease::acquire(&temp.dir).unwrap();
        let metadata = metadata_for(&lease);
        lease.publish(metadata.clone()).unwrap();
        let raw = fs::read_to_string(lease.discovery_path()).unwrap();
        assert!(raw.ends_with('\n'));
        let value: serde_json::Value = serde_json::from_str(&raw).unwrap();
        let object = value.as_object().unwrap();
        let keys: Vec<&str> = object.keys().map(String::as_str).collect();
        for key in [
            "app_version",
            "pid",
            "profile_hash",
            "schema",
            "capabilities",
            "ui_url",
        ] {
            assert!(keys.contains(&key), "missing {key}: {keys:?}");
        }
        for forbidden in [
            "token",
            "key",
            "private_key",
            "peer_config",
            "ca_key",
            "secret",
        ] {
            assert!(!keys.contains(&forbidden), "forbidden field {forbidden}");
        }
        assert!(!raw.contains("PRIVATE KEY"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(lease.discovery_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let leftovers: Vec<_> = fs::read_dir(lease.profile_dir())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains(".tmp."))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temporary files left behind: {leftovers:?}"
        );
        assert_eq!(read_profile_discovery(&temp.dir).unwrap(), Some(metadata));

        // Republish remains atomic/valid.
        let mut updated = metadata_for(&lease);
        updated.app_version = "2.1.2".into();
        lease.publish(updated.clone()).unwrap();
        assert_eq!(read_profile_discovery(&temp.dir).unwrap(), Some(updated));
    }

    #[test]
    fn discovery_validation_rejects_forged_unknown_secret_and_bad_url_fields() {
        let temp = TempProfile::new("validate");
        let lease = ProfileLease::acquire(&temp.dir).unwrap();
        let base = metadata_for(&lease);
        let hash = lease.profile_hash().to_string();
        assert!(base.validate(&hash).is_ok());

        let mut wrong_hash = base.clone();
        wrong_hash.profile_hash = "0".repeat(64);
        assert!(wrong_hash.validate(&hash).is_err());

        let mut newer_version = base.clone();
        newer_version.discovery_version = 3;
        assert!(newer_version.validate(&hash).is_err());

        let mut external_url = base.clone();
        external_url.ui_url = "http://example.com:8899".into();
        assert!(external_url.validate(&hash).is_err());

        let mut bad_url_port = base.clone();
        bad_url_port.ui_url = "http://127.0.0.1:1234".into();
        assert!(bad_url_port.validate(&hash).is_err());

        let mut bad_instance = base.clone();
        bad_instance.instance_id = "not-hex".into();
        assert!(bad_instance.validate(&hash).is_err());

        let mut bad_schema = base.clone();
        bad_schema.schema.min_reader = 99;
        assert!(bad_schema.validate(&hash).is_err());

        let value = serde_json::to_value(&base).unwrap();
        let mut with_token = value.clone();
        with_token
            .as_object_mut()
            .unwrap()
            .insert("token".into(), serde_json::json!("secret"));
        write_secure(
            lease.discovery_path(),
            serde_json::to_string(&with_token).unwrap().as_bytes(),
        );
        let err = read_profile_discovery(&temp.dir).unwrap_err();
        assert!(
            matches!(err, ProfileError::InvalidDiscovery { .. }),
            "{err:?}"
        );

        // A forged mismatched hash is untrusted when lock is busy.
        let mut forged = base.clone();
        forged.profile_hash = "f".repeat(64);
        write_secure(
            lease.discovery_path(),
            serde_json::to_string(&forged).unwrap().as_bytes(),
        );
        let busy = ProfileLease::acquire(&temp.dir).unwrap_err();
        match busy {
            ProfileError::Busy { occupant, .. } => assert!(occupant.is_none()),
            other => panic!("expected Busy, got {other:?}"),
        }
    }

    #[test]
    fn discovery_v2_supports_desktop_owner_and_ca_fingerprint() {
        let temp = TempProfile::new("v2-desktop");
        let lease = ProfileLease::acquire(&temp.dir).unwrap();
        let hash = lease.profile_hash().to_string();
        let fingerprint = "ab".repeat(32);
        let mut desktop = metadata_for(&lease)
            .with_client(ProfileClient::Desktop)
            .with_ca_fingerprint(fingerprint.clone());
        desktop.ports.web = 0;
        desktop.ports.ca = 0;
        desktop.ui_url.clear();
        assert_eq!(desktop.discovery_version, PROFILE_DISCOVERY_VERSION);
        assert_eq!(desktop.discovery_version, 2);
        assert!(desktop.validate(&hash).is_ok());
        lease.publish(desktop.clone()).unwrap();
        assert_eq!(
            read_profile_discovery(&temp.dir).unwrap(),
            Some(desktop.clone())
        );

        let mut bad_fingerprint = desktop.clone();
        bad_fingerprint
            .ca_fingerprint_sha256
            .replace("NOT-HEX".into());
        assert!(bad_fingerprint.validate(&hash).is_err());

        let mut bad_ui_url = desktop.clone();
        bad_ui_url.ui_url = "http://127.0.0.1:8899".into();
        assert!(bad_ui_url.validate(&hash).is_err());

        // Legacy v1 metadata (no client/fingerprint fields, all ports set) is
        // still accepted for busy-owner diagnostics.
        let mut v1 = metadata_for(&lease);
        v1.discovery_version = 1;
        assert!(v1.validate(&hash).is_ok());
        v1.client = ProfileClient::Desktop;
        assert!(v1.validate(&hash).is_err());
        let _ = fs::remove_file(lease.discovery_path());
        lease.clear_discovery().ok();
    }

    #[test]
    fn busy_display_names_the_owning_client_and_guidance() {
        let temp = TempProfile::new("busy-display");
        let lease = ProfileLease::acquire(&temp.dir).unwrap();
        let desktop = metadata_for(&lease)
            .with_client(ProfileClient::Desktop)
            .with_ca_fingerprint("cd".repeat(32));
        lease.publish(desktop).unwrap();
        let busy = ProfileLease::acquire(&temp.dir).unwrap_err();
        let text = busy.to_string();
        assert!(text.contains("ProxyBot Desktop"), "{text}");
        assert!(!text.contains("Existing Lite UI"), "{text}");
        assert!(text.contains("PROXYBOT_DATA_DIR"), "{text}");
        assert!(text.contains("PB2_DATA_DIR"), "{text}");
        drop(lease);

        let lease = ProfileLease::acquire(&temp.dir).unwrap();
        let lite = metadata_for(&lease);
        lease.publish(lite).unwrap();
        let busy = ProfileLease::acquire(&temp.dir).unwrap_err();
        let text = busy.to_string();
        assert!(text.contains("ProxyBot Lite"), "{text}");
        assert!(
            text.contains("Existing Lite UI: http://127.0.0.1:8899"),
            "{text}"
        );
    }

    #[test]
    fn publish_rejects_metadata_for_another_profile_and_inactive_lease() {
        let one = TempProfile::new("one");
        let two = TempProfile::new("two");
        let lease_one = ProfileLease::acquire(&one.dir).unwrap();
        let lease_two = ProfileLease::acquire(&two.dir).unwrap();
        let bad = metadata_for(&lease_one);
        let err = lease_two.publish(bad).unwrap_err();
        assert!(
            matches!(err, ProfileError::InvalidDiscovery { .. }),
            "{err:?}"
        );
        let mut wrong_identity = metadata_for(&lease_two);
        wrong_identity.instance_id = "a".repeat(32);
        let err = lease_two.publish(wrong_identity).unwrap_err();
        assert!(
            matches!(err, ProfileError::InvalidDiscovery { .. }),
            "{err:?}"
        );
        drop(lease_one);
        // Reacquiring after drop proves the OS lock was released.
        let _reacquired = ProfileLease::acquire(&one.dir).unwrap();
    }

    #[test]
    fn lease_checks_profile_coverage() {
        let one = TempProfile::new("cover-one");
        let two = TempProfile::new("cover-two");
        fs::create_dir_all(&two.dir).unwrap();
        let lease = ProfileLease::acquire(&one.dir).unwrap();
        assert!(lease.ensure_covers_dir(lease.profile_dir()).is_ok());
        let err = lease.ensure_covers_dir(&two.dir).unwrap_err();
        assert!(
            matches!(err, ProfileError::WrongProfileDir { .. }),
            "{err:?}"
        );
    }
}
