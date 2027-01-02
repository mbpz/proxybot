//! Authenticated protocol model for ProxyBot's privileged desktop helper
//! (MIN-97).
//!
//! The desktop app never asks the user to run a terminal command or `sudo`.
//! Instead the app talks to an app-managed privileged helper through a small,
//! authenticated request protocol modelled here:
//!
//! * **Authentication**: every request is carried in a [`HelperEnvelope`] whose
//!   `auth` field is `pbh1.<base64url(HMAC-SHA256(secret, canonical request))>`.
//!   Verification is constant-time (`aws_lc_rs::hmac::verify`). The shared
//!   secret is generated from the OS RNG, kept by the desktop/helper pairing,
//!   and never included in a response, log summary or debug output.
//! * **Replay protection**: each request carries a unique `request_id` and an
//!   issue time. The helper keeps a bounded set of recently accepted ids and
//!   rejects duplicates and requests outside a small clock-skew window.
//! * **Version matching**: the helper knows its own protocol version, helper
//!   version and bundled runtime version. A request signed for a different
//!   helper/runtime is rejected; callers map that to "upgrade the background
//!   service" rather than starting an incompatible gateway.
//! * **Least privilege**: the only accepted operations are the typed values in
//!   [`HelperOperation`]. The request has no command, argument, path or
//!   privilege field; unknown JSON fields are rejected and unrecognised
//!   operation strings are refused. Starting/stopping/cleaning is idempotent
//!   and reports `AlreadyRunning` / `AlreadyStopped`.
//! * **No token logging**: [`HelperEnvelope`], [`HelperRuntime`] and
//!   [`HelperError`] never render the auth token or secret in `Debug`/`Display`.
//!   [`HelperEnvelope::log_summary`] is the only supported logging shape.
//!
//! This module is a pure model: it validates and applies request semantics but
//! does not itself run `launchctl`, `pfctl` or any privileged command. The
//! desktop host-service layer performs those steps and verifies their results;
//! `UpgradeAuthorized` / `UninstallAuthorized` mean "authenticated request
//! accepted", never "operation completed".

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fmt;
use zeroize::Zeroize;

/// Protocol revision shared by the desktop app and the helper.
/// Protocol revision shared by the desktop app and the helper.
///
/// Version 2 adds the helper process instance identity (and authenticated
/// uninstall-state cleanup). Legacy protocol-1 helpers can still have their
/// signed status responses verified by the new client (rolling-upgrade
/// diagnostics), but they are rejected as NeedsUpgrade before start/stop/
/// uninstall until the helper is upgraded.
pub const HELPER_PROTOCOL_VERSION: u32 = 2;
/// Prefix of the `auth` field in [`HelperEnvelope`].
pub const HELPER_TOKEN_PREFIX: &str = "pbh1";
/// Maximum accepted clock difference between request issue time and helper time.
pub const HELPER_AUTH_SKEW_MS: i64 = 60_000;

const HELPER_SECRET_LEN: usize = 32;
const HELPER_TAG_LEN: usize = 32;
const MAX_TOKEN_LEN: usize = 8 + 96;
const MAX_FIELD_CHARS: usize = 128;
const MAX_ENVELOPE_BYTES: usize = 4096;
const MAX_SEEN_REQUESTS: usize = 1024;
/// Maximum accepted size of a JSON-encoded helper wire response.
pub const HELPER_WIRE_MAX_BYTES: usize = 4096;

/// Shared secret used to authenticate desktop -> helper requests.
///
/// The bytes are zeroized on drop and never rendered by `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct HelperSecret([u8; HELPER_SECRET_LEN]);

impl HelperSecret {
    /// Generate a fresh 256-bit secret from the OS RNG.
    pub fn generate() -> Result<Self, HelperError> {
        let mut bytes = [0u8; HELPER_SECRET_LEN];
        aws_lc_rs::rand::fill(&mut bytes).map_err(|_| HelperError::RandomUnavailable)?;
        if bytes.iter().all(|byte| *byte == 0) {
            bytes.zeroize();
            return Err(HelperError::InvalidSecret("all-zero secret is not allowed"));
        }
        Ok(Self(bytes))
    }

    /// Construct a secret from an existing key (33.. bytes rejected).
    pub fn from_slice(bytes: &[u8]) -> Result<Self, HelperError> {
        if bytes.len() != HELPER_SECRET_LEN {
            return Err(HelperError::InvalidSecret("secret must be 32 bytes"));
        }
        if bytes.iter().all(|byte| *byte == 0) {
            return Err(HelperError::InvalidSecret("all-zero secret is not allowed"));
        }
        let mut secret = [0u8; HELPER_SECRET_LEN];
        secret.copy_from_slice(bytes);
        Ok(Self(secret))
    }

    /// Copy the raw key bytes for writing the pairing file inside the profile
    /// directory (mode 0600). Callers must never log or send these bytes.
    pub fn to_raw_bytes(&self) -> [u8; HELPER_SECRET_LEN] {
        self.0
    }

    fn key(&self) -> aws_lc_rs::hmac::Key {
        aws_lc_rs::hmac::Key::new(aws_lc_rs::hmac::HMAC_SHA256, &self.0)
    }
}

impl Drop for HelperSecret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for HelperSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HelperSecret(<redacted>)")
    }
}

/// Typed failure of request authentication/validation.
///
/// No variant contains the shared secret, the auth token, or raw request JSON.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperError {
    RandomUnavailable,
    InvalidSecret(&'static str),
    InvalidRequest(&'static str),
    MalformedEnvelope(&'static str),
    /// Token missing, malformed, or signature did not verify. The same error is
    /// returned for all of those to avoid an oracle.
    Unauthenticated,
    UnsupportedProtocol {
        expected: u32,
        got: u32,
    },
    HelperVersionMismatch {
        expected: String,
        got: String,
    },
    RuntimeVersionMismatch {
        expected: String,
        got: String,
    },
    OperationNotAllowed,
    Replayed,
    ClockSkew,
    /// The authenticated operation was accepted but its host effect failed.
    /// The operation name is a closed static value, never request input.
    OperationFailed {
        operation: &'static str,
    },
}

impl HelperError {
    /// Whether the app/helper needs an upgrade before requests can succeed.
    pub fn requires_upgrade(&self) -> bool {
        matches!(
            self,
            Self::UnsupportedProtocol { .. }
                | Self::HelperVersionMismatch { .. }
                | Self::RuntimeVersionMismatch { .. }
        )
    }

    /// Stable machine code for diagnostics (never user-facing copy by itself).
    pub fn code(&self) -> &'static str {
        match self {
            Self::RandomUnavailable => "helper_random_unavailable",
            Self::InvalidSecret(_) => "helper_invalid_secret",
            Self::InvalidRequest(_) => "helper_invalid_request",
            Self::MalformedEnvelope(_) => "helper_malformed_envelope",
            Self::Unauthenticated => "helper_unauthenticated",
            Self::UnsupportedProtocol { .. } => "helper_protocol_mismatch",
            Self::HelperVersionMismatch { .. } => "helper_version_mismatch",
            Self::RuntimeVersionMismatch { .. } => "helper_runtime_version_mismatch",
            Self::OperationNotAllowed => "helper_operation_not_allowed",
            Self::Replayed => "helper_replayed_request",
            Self::ClockSkew => "helper_clock_skew",
            Self::OperationFailed { .. } => "helper_operation_failed",
        }
    }
}

impl fmt::Display for HelperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RandomUnavailable => f.write_str("helper OS random source unavailable"),
            Self::InvalidSecret(reason) => write!(f, "invalid helper secret: {reason}"),
            Self::InvalidRequest(reason) => write!(f, "invalid helper request: {reason}"),
            Self::MalformedEnvelope(reason) => write!(f, "malformed helper envelope: {reason}"),
            Self::Unauthenticated => f.write_str("helper request is not authenticated"),
            Self::UnsupportedProtocol { expected, got } => {
                write!(
                    f,
                    "helper protocol mismatch: expected {expected}, got {got}"
                )
            }
            Self::HelperVersionMismatch { expected, got } => write!(
                f,
                "helper version mismatch: helper {expected}, request expects {got}"
            ),
            Self::RuntimeVersionMismatch { expected, got } => write!(
                f,
                "runtime version mismatch: helper runtime {expected}, request expects {got}"
            ),
            Self::OperationNotAllowed => f.write_str("helper operation is not allowed"),
            Self::Replayed => f.write_str("helper request was already used"),
            Self::ClockSkew => f.write_str("helper request is outside the allowed clock skew"),
            Self::OperationFailed { operation } => {
                write!(f, "helper operation failed: {operation}")
            }
        }
    }
}

impl std::error::Error for HelperError {}

/// Operations the privileged helper is allowed to perform.
///
/// The list is closed: there is no "run command", "write file" or "add
/// argument" operation, and requests cannot supply program/argument/path data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HelperOperation {
    StartTransparentGateway,
    StopTransparentGateway,
    CleanupNetworkState,
    QueryStatus,
    UpgradeService,
    UninstallService,
}

impl HelperOperation {
    pub const ALL: [HelperOperation; 6] = [
        Self::StartTransparentGateway,
        Self::StopTransparentGateway,
        Self::CleanupNetworkState,
        Self::QueryStatus,
        Self::UpgradeService,
        Self::UninstallService,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::StartTransparentGateway => "start_transparent_gateway",
            Self::StopTransparentGateway => "stop_transparent_gateway",
            Self::CleanupNetworkState => "cleanup_network_state",
            Self::QueryStatus => "query_status",
            Self::UpgradeService => "upgrade_service",
            Self::UninstallService => "uninstall_service",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|op| op.as_str() == raw)
    }

    /// Repeated stop/cleanup/query/upgrade/uninstall requests are safe; start
    /// reports `AlreadyRunning` instead of spawning a second gateway.
    pub fn is_idempotent(self) -> bool {
        true
    }
}

/// Mirrors the authentication requirement: no field accepts a command line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperRequest {
    pub protocol_version: u32,
    pub helper_version: String,
    pub runtime_version: String,
    pub app_version: String,
    pub operation: String,
    pub request_id: String,
    pub issued_at_ms: i64,
}

impl HelperRequest {
    pub fn new(
        operation: HelperOperation,
        helper_version: impl Into<String>,
        runtime_version: impl Into<String>,
        app_version: impl Into<String>,
        request_id: impl Into<String>,
        issued_at_ms: i64,
    ) -> Self {
        Self {
            protocol_version: HELPER_PROTOCOL_VERSION,
            helper_version: helper_version.into(),
            runtime_version: runtime_version.into(),
            app_version: app_version.into(),
            operation: operation.as_str().to_string(),
            request_id: request_id.into(),
            issued_at_ms,
        }
    }

    /// Reject control characters/whitespace and oversized fields. The same
    /// validation runs when signing and when the helper verifies, which keeps
    /// the canonical signing input unambiguous (one field per line).
    pub fn validate(&self) -> Result<(), HelperError> {
        if self.protocol_version == 0 {
            return Err(HelperError::InvalidRequest(
                "protocol_version must be non-zero",
            ));
        }
        if self.issued_at_ms <= 0 {
            return Err(HelperError::InvalidRequest("issued_at_ms must be positive"));
        }
        for (name, value) in [
            ("helper_version", &self.helper_version),
            ("runtime_version", &self.runtime_version),
            ("app_version", &self.app_version),
            ("operation", &self.operation),
            ("request_id", &self.request_id),
        ] {
            if value.is_empty() {
                return Err(HelperError::InvalidRequest("required field is empty"));
            }
            if value.chars().count() > MAX_FIELD_CHARS {
                return Err(HelperError::InvalidRequest("field is too long"));
            }
            if !value.chars().all(|ch| ch.is_ascii_graphic()) {
                return Err(HelperError::InvalidRequest(
                    "field contains whitespace or control characters",
                ));
            }
            let _ = name;
        }
        Ok(())
    }
}

fn signing_input(request: &HelperRequest) -> String {
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        HELPER_TOKEN_PREFIX,
        request.protocol_version,
        request.helper_version,
        request.runtime_version,
        request.app_version,
        request.operation,
        request.request_id,
        request.issued_at_ms
    )
}

/// Authenticated request envelope. `Debug` redacts the auth token; use
/// [`HelperEnvelope::log_summary`] for logs.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperEnvelope {
    pub request: HelperRequest,
    pub auth: String,
}

impl HelperEnvelope {
    /// Sign a request with the shared secret. `request` must already carry the
    /// helper/runtime versions the app expects.
    pub fn sign(secret: &HelperSecret, request: HelperRequest) -> Result<Self, HelperError> {
        request.validate()?;
        let key = secret.key();
        let tag = aws_lc_rs::hmac::sign(&key, signing_input(&request).as_bytes());
        let encoded = URL_SAFE_NO_PAD.encode(tag.as_ref());
        Ok(Self {
            request,
            auth: format!("{HELPER_TOKEN_PREFIX}.{encoded}"),
        })
    }

    /// Parse an envelope received over IPC. Unknown JSON fields (for example a
    /// stray `command`, `path` or `args` field) are rejected.
    pub fn decode_json(json: &str) -> Result<Self, HelperError> {
        if json.len() > MAX_ENVELOPE_BYTES {
            return Err(HelperError::MalformedEnvelope("envelope is too large"));
        }
        let envelope: Self = serde_json::from_str(json)
            .map_err(|_| HelperError::MalformedEnvelope("invalid helper request JSON"))?;
        envelope.request.validate()?;
        Ok(envelope)
    }

    /// Encode the envelope for IPC. The auth token is part of the wire request
    /// (never logged); callers must not write this JSON to diagnostics.
    pub fn encode_json(&self) -> Result<String, HelperError> {
        let json = serde_json::to_string(self)
            .map_err(|_| HelperError::MalformedEnvelope("cannot encode helper request"))?;
        if json.len() > MAX_ENVELOPE_BYTES {
            return Err(HelperError::MalformedEnvelope("envelope is too large"));
        }
        Ok(json)
    }

    /// Token-free log summary; safe to write to logs and diagnostics.
    pub fn log_summary(&self) -> String {
        format!(
            "op={} request_id={} issued_at_ms={} auth=<redacted>",
            self.request.operation, self.request.request_id, self.request.issued_at_ms
        )
    }
}

impl fmt::Debug for HelperEnvelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HelperEnvelope")
            .field("request", &self.request)
            .field("auth", &"<redacted>")
            .finish()
    }
}

/// What the helper believes about itself and the bundled runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperIdentity {
    pub protocol_version: u32,
    pub helper_version: String,
    pub runtime_version: String,
}

impl HelperIdentity {
    pub fn new(helper_version: impl Into<String>, runtime_version: impl Into<String>) -> Self {
        Self {
            protocol_version: HELPER_PROTOCOL_VERSION,
            helper_version: helper_version.into(),
            runtime_version: runtime_version.into(),
        }
    }
}

/// Status the helper reports back to the desktop app (also used by the desktop
/// probe layer). Contains no secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperServiceStatus {
    pub protocol_version: u32,
    pub helper_version: String,
    pub runtime_version: String,
    pub gateway_running: bool,
    /// Opaque per-helper-process instance identity (e.g. pid + startup time).
    /// Used by the desktop health monitor to detect a crash/restart even when
    /// launchd brings the helper back between two "reachable" samples.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_instance_id: Option<String>,
}

/// Result of an authenticated operation.
///
/// `UpgradeAuthorized` and `UninstallAuthorized` explicitly mean *the request
/// was accepted*; the caller must perform the system change and verify it with
/// a probe before reporting success.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HelperOutcome {
    Started,
    AlreadyRunning,
    Stopped,
    AlreadyStopped,
    Cleaned,
    Status(HelperServiceStatus),
    UpgradeAuthorized,
    UninstallAuthorized,
}

/// Response bound to the request id. Never echoes the auth token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperResponse {
    pub request_id: String,
    pub outcome: HelperOutcome,
}

/// Result of a typed host operation requested by an authenticated app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperStartOutcome {
    Started,
    AlreadyRunning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperStopOutcome {
    Stopped,
    AlreadyStopped,
}

/// Failure of a host effect. Deliberately carries only the closed operation
/// name: no command, path, secret or raw OS error can reach the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelperBackendError {
    pub operation: &'static str,
}

impl HelperBackendError {
    pub fn new(operation: &'static str) -> Self {
        Self { operation }
    }
}

/// Narrow, typed boundary between the authenticated protocol runtime and the
/// privileged host effects. Implementations may only perform the fixed
/// operations below; there is no command, argument, path or environment
/// parameter anywhere in the interface. Implementations must be idempotent,
/// verify their own cleanup and fail closed with [`HelperBackendError`].
pub trait HelperBackend: Send {
    fn start_gateway(&mut self) -> Result<HelperStartOutcome, HelperBackendError>;
    /// Stop the gateway. Implementations must be idempotent and must not return
    /// success when the gateway could not be stopped.
    fn stop_gateway(&mut self) -> Result<HelperStopOutcome, HelperBackendError>;
    /// Clean up only ProxyBot-owned pf/forwarding/routing/DNS/listener state and
    /// verify the residual report is clean. Must be safe to repeat.
    fn cleanup_network_state(&mut self) -> Result<(), HelperBackendError>;
    fn probe_gateway_running(&mut self) -> Result<bool, HelperBackendError>;
    /// Authorize an app-performed daemon upgrade. The helper process cannot
    /// unregister itself through SMAppService; the app performs and verifies
    /// that system change after this authenticated request.
    fn authorize_upgrade(&mut self) -> Result<(), HelperBackendError> {
        Ok(())
    }
    /// Authorize an app-performed daemon uninstall (see `authorize_upgrade`).
    fn authorize_uninstall(&mut self) -> Result<(), HelperBackendError> {
        Ok(())
    }
}

/// In-memory backend preserved for protocol tests and non-privileged contexts.
/// It never touches the real Mac; production uses the macOS helper backend.
struct ModelBackend {
    gateway_running: bool,
}

impl HelperBackend for ModelBackend {
    fn start_gateway(&mut self) -> Result<HelperStartOutcome, HelperBackendError> {
        if self.gateway_running {
            Ok(HelperStartOutcome::AlreadyRunning)
        } else {
            self.gateway_running = true;
            Ok(HelperStartOutcome::Started)
        }
    }

    fn stop_gateway(&mut self) -> Result<HelperStopOutcome, HelperBackendError> {
        if self.gateway_running {
            self.gateway_running = false;
            Ok(HelperStopOutcome::Stopped)
        } else {
            Ok(HelperStopOutcome::AlreadyStopped)
        }
    }

    fn cleanup_network_state(&mut self) -> Result<(), HelperBackendError> {
        Ok(())
    }

    fn probe_gateway_running(&mut self) -> Result<bool, HelperBackendError> {
        Ok(self.gateway_running)
    }
}

/// Helper-side request processor. Holds the shared secret and the last accepted
/// request ids (bounded replay cache).
pub struct HelperRuntime {
    identity: HelperIdentity,
    secret: HelperSecret,
    gateway_running: bool,
    helper_instance_id: Option<String>,
    seen: VecDeque<String>,
    backend: Box<dyn HelperBackend>,
}

impl HelperRuntime {
    pub fn new(identity: HelperIdentity, secret: HelperSecret) -> Self {
        Self::with_backend(
            identity,
            secret,
            Box::new(ModelBackend {
                gateway_running: false,
            }),
        )
    }

    /// Runtime wired to real host effects. `gateway_running` is probed from the
    /// backend before it is reported; it is never assumed from a prior request.
    pub fn with_backend(
        identity: HelperIdentity,
        secret: HelperSecret,
        backend: Box<dyn HelperBackend>,
    ) -> Self {
        Self {
            identity,
            secret,
            gateway_running: false,
            helper_instance_id: None,
            seen: VecDeque::new(),
            backend,
        }
    }

    pub fn identity(&self) -> &HelperIdentity {
        &self.identity
    }

    pub fn set_helper_instance_id(&mut self, instance_id: Option<String>) {
        self.helper_instance_id = instance_id;
    }

    pub fn status(&self) -> HelperServiceStatus {
        HelperServiceStatus {
            protocol_version: self.identity.protocol_version,
            helper_version: self.identity.helper_version.clone(),
            runtime_version: self.identity.runtime_version.clone(),
            gateway_running: self.gateway_running,
            helper_instance_id: self.helper_instance_id.clone(),
        }
    }

    /// Authenticate, check versions and replay, then apply the typed operation.
    /// `now_ms` is Unix time in milliseconds, injected for deterministic tests.
    pub fn handle(
        &mut self,
        envelope: &HelperEnvelope,
        now_ms: i64,
    ) -> Result<HelperResponse, HelperError> {
        let request = &envelope.request;
        let tag = decode_token(&envelope.auth)?;
        request.validate()?;
        let key = self.secret.key();
        aws_lc_rs::hmac::verify(&key, signing_input(request).as_bytes(), &tag)
            .map_err(|_| HelperError::Unauthenticated)?;

        if self.identity.protocol_version != HELPER_PROTOCOL_VERSION
            || request.protocol_version != self.identity.protocol_version
        {
            return Err(HelperError::UnsupportedProtocol {
                expected: HELPER_PROTOCOL_VERSION,
                got: request.protocol_version,
            });
        }
        if request.helper_version != self.identity.helper_version {
            return Err(HelperError::HelperVersionMismatch {
                expected: self.identity.helper_version.clone(),
                got: request.helper_version.clone(),
            });
        }
        if request.runtime_version != self.identity.runtime_version {
            return Err(HelperError::RuntimeVersionMismatch {
                expected: self.identity.runtime_version.clone(),
                got: request.runtime_version.clone(),
            });
        }
        let operation =
            HelperOperation::parse(&request.operation).ok_or(HelperError::OperationNotAllowed)?;
        let skew = (now_ms as i128 - request.issued_at_ms as i128).abs();
        if skew > HELPER_AUTH_SKEW_MS as i128 {
            return Err(HelperError::ClockSkew);
        }
        if self.seen.iter().any(|seen| seen == &request.request_id) {
            return Err(HelperError::Replayed);
        }
        while self.seen.len() >= MAX_SEEN_REQUESTS {
            self.seen.pop_front();
        }
        self.seen.push_back(request.request_id.clone());

        let operation_name = operation.as_str();
        let outcome = match operation {
            HelperOperation::StartTransparentGateway => match self.backend.start_gateway() {
                Ok(HelperStartOutcome::Started) => {
                    self.gateway_running = true;
                    HelperOutcome::Started
                }
                Ok(HelperStartOutcome::AlreadyRunning) => {
                    self.gateway_running = true;
                    HelperOutcome::AlreadyRunning
                }
                Err(_) => {
                    return Err(HelperError::OperationFailed {
                        operation: operation_name,
                    });
                }
            },
            HelperOperation::StopTransparentGateway => {
                let stop = match self.backend.stop_gateway() {
                    Ok(stop) => stop,
                    Err(_) => {
                        return Err(HelperError::OperationFailed {
                            operation: operation_name,
                        });
                    }
                };
                // The gateway is stopped even if owned-state cleanup fails; the
                // reported error prevents the app from claiming a clean stop.
                self.gateway_running = false;
                if self.backend.cleanup_network_state().is_err() {
                    return Err(HelperError::OperationFailed {
                        operation: "cleanup_network_state",
                    });
                }
                match stop {
                    HelperStopOutcome::Stopped => HelperOutcome::Stopped,
                    HelperStopOutcome::AlreadyStopped => HelperOutcome::AlreadyStopped,
                }
            }
            HelperOperation::CleanupNetworkState => {
                if self.backend.cleanup_network_state().is_err() {
                    return Err(HelperError::OperationFailed {
                        operation: operation_name,
                    });
                }
                HelperOutcome::Cleaned
            }
            HelperOperation::QueryStatus => match self.backend.probe_gateway_running() {
                Ok(running) => {
                    self.gateway_running = running;
                    HelperOutcome::Status(self.status())
                }
                Err(_) => {
                    return Err(HelperError::OperationFailed {
                        operation: operation_name,
                    });
                }
            },
            HelperOperation::UpgradeService => {
                if self.backend.authorize_upgrade().is_err() {
                    return Err(HelperError::OperationFailed {
                        operation: operation_name,
                    });
                }
                HelperOutcome::UpgradeAuthorized
            }
            HelperOperation::UninstallService => {
                if self.backend.authorize_uninstall().is_err() {
                    return Err(HelperError::OperationFailed {
                        operation: operation_name,
                    });
                }
                HelperOutcome::UninstallAuthorized
            }
        };
        Ok(HelperResponse {
            request_id: request.request_id.clone(),
            outcome,
        })
    }
}

fn outcome_wire_name(outcome: &HelperOutcome) -> &'static str {
    match outcome {
        HelperOutcome::Started => "started",
        HelperOutcome::AlreadyRunning => "already_running",
        HelperOutcome::Stopped => "stopped",
        HelperOutcome::AlreadyStopped => "already_stopped",
        HelperOutcome::Cleaned => "cleaned",
        HelperOutcome::Status(_) => "status",
        HelperOutcome::UpgradeAuthorized => "upgrade_authorized",
        HelperOutcome::UninstallAuthorized => "uninstall_authorized",
    }
}

fn outcome_from_wire(
    name: &str,
    status: Option<&HelperServiceStatus>,
) -> Result<HelperOutcome, HelperError> {
    match name {
        "started" => Ok(HelperOutcome::Started),
        "already_running" => Ok(HelperOutcome::AlreadyRunning),
        "stopped" => Ok(HelperOutcome::Stopped),
        "already_stopped" => Ok(HelperOutcome::AlreadyStopped),
        "cleaned" => Ok(HelperOutcome::Cleaned),
        "status" => {
            status
                .cloned()
                .map(HelperOutcome::Status)
                .ok_or(HelperError::MalformedEnvelope(
                    "status outcome is missing its status",
                ))
        }
        "upgrade_authorized" => Ok(HelperOutcome::UpgradeAuthorized),
        "uninstall_authorized" => Ok(HelperOutcome::UninstallAuthorized),
        _ => Err(HelperError::MalformedEnvelope(
            "unknown helper outcome in wire response",
        )),
    }
}

fn response_signing_input_mode(response: &HelperWireResponse, include_instance: bool) -> String {
    let request_id = response.request_id.as_deref().unwrap_or("");
    let outcome = response.outcome.as_deref().unwrap_or("");
    let (code, upgrade) = match &response.error {
        Some(error) => (error.code.as_str(), error.upgrade_required),
        None => ("", false),
    };
    let status = match &response.status {
        Some(status) if include_instance => format!(
            "{}|{}|{}|{}|{}",
            status.protocol_version,
            status.helper_version,
            status.runtime_version,
            status.gateway_running,
            status.helper_instance_id.as_deref().unwrap_or("")
        ),
        Some(status) => format!(
            "{}|{}|{}|{}",
            status.protocol_version,
            status.helper_version,
            status.runtime_version,
            status.gateway_running
        ),
        None => "-".to_string(),
    };
    format!(
        "{}\nresponse\n{}\n{}\n{}\n{}\n{}\n{}",
        HELPER_TOKEN_PREFIX, request_id, response.ok, outcome, code, upgrade, status
    )
}

fn response_signing_input(response: &HelperWireResponse) -> String {
    // Rolling compatibility: helpers with no instance identity (including all
    // old helpers and test fixtures) sign the legacy 4-field status shape. A
    // new helper that reports an instance identity signs the 5th field. The
    // optional serde field is omitted when None, so old and new "no identity"
    // responses are byte-identical on the wire.
    let include_instance = response
        .status
        .as_ref()
        .and_then(|status| status.helper_instance_id.as_ref())
        .is_some();
    response_signing_input_mode(response, include_instance)
}

/// One wire-level error in a helper response. Contains only the stable error
/// code and upgrade hint, never a token or raw OS error.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperWireError {
    pub code: String,
    pub upgrade_required: bool,
}

/// Authenticated JSON response sent over the helper IPC socket. The `auth`
/// field is `pbh1.<base64url(HMAC-SHA256(secret, canonical response))>` using
/// the same pairing secret as requests, so a local impostor cannot spoof the
/// helper's status or a successful operation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperWireResponse {
    #[serde(default)]
    pub request_id: Option<String>,
    pub ok: bool,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub status: Option<HelperServiceStatus>,
    #[serde(default)]
    pub error: Option<HelperWireError>,
    pub auth: String,
}

impl fmt::Debug for HelperWireResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HelperWireResponse")
            .field("request_id", &self.request_id)
            .field("ok", &self.ok)
            .field("outcome", &self.outcome)
            .field("status", &self.status)
            .field("error", &self.error)
            .field("auth", &"<redacted>")
            .finish()
    }
}

impl HelperWireResponse {
    fn sign(mut self, secret: &HelperSecret) -> Result<Self, HelperError> {
        if let Some(request_id) = &self.request_id {
            if request_id.chars().count() > MAX_FIELD_CHARS
                || !request_id.chars().all(|ch| ch.is_ascii_graphic())
            {
                return Err(HelperError::InvalidRequest(
                    "request_id contains invalid characters",
                ));
            }
        }
        let key = secret.key();
        let tag = aws_lc_rs::hmac::sign(&key, response_signing_input(&self).as_bytes());
        let encoded = URL_SAFE_NO_PAD.encode(tag.as_ref());
        self.auth = format!("{HELPER_TOKEN_PREFIX}.{encoded}");
        Ok(self)
    }

    /// Authenticated success response. `Status` outcomes carry the reported
    /// status in the top-level `status` field.
    pub fn success(
        request_id: &str,
        outcome: &HelperOutcome,
        secret: &HelperSecret,
    ) -> Result<Self, HelperError> {
        let status = match outcome {
            HelperOutcome::Status(status) => Some(status.clone()),
            _ => None,
        };
        Self {
            request_id: Some(request_id.to_string()),
            ok: true,
            outcome: Some(outcome_wire_name(outcome).to_string()),
            status,
            error: None,
            auth: String::new(),
        }
        .sign(secret)
    }

    /// Authenticated failure response. `status` is the helper's own identity
    /// snapshot and is included for version-mismatch diagnostics, never for
    /// authentication failures.
    pub fn failure(
        request_id: Option<&str>,
        error: &HelperError,
        status: Option<&HelperServiceStatus>,
        secret: &HelperSecret,
    ) -> Result<Self, HelperError> {
        Self {
            request_id: request_id.map(str::to_string),
            ok: false,
            outcome: None,
            status: status.cloned(),
            error: Some(HelperWireError {
                code: error.code().to_string(),
                upgrade_required: error.requires_upgrade(),
            }),
            auth: String::new(),
        }
        .sign(secret)
    }

    /// Build the wire response for a runtime `handle` result.
    pub fn from_result(
        request_id: Option<&str>,
        result: Result<HelperResponse, HelperError>,
        status_snapshot: Option<&HelperServiceStatus>,
        secret: &HelperSecret,
    ) -> Result<Self, HelperError> {
        match result {
            Ok(response) => {
                let id = request_id.unwrap_or(response.request_id.as_str());
                Self::success(id, &response.outcome, secret)
            }
            Err(error) => {
                let snapshot = if error.requires_upgrade() {
                    status_snapshot
                } else {
                    None
                };
                Self::failure(request_id, &error, snapshot, secret)
            }
        }
    }

    pub fn verify(&self, secret: &HelperSecret) -> Result<(), HelperError> {
        let tag = decode_token(&self.auth)?;
        let key = secret.key();
        if aws_lc_rs::hmac::verify(&key, response_signing_input(self).as_bytes(), &tag).is_ok() {
            return Ok(());
        }
        // A 5-field signed response must not become a 4-field response when a
        // field is stripped: only a response that actually has no instance
        // identity is allowed to verify with the legacy 4-field canonical form.
        if self
            .status
            .as_ref()
            .is_some_and(|status| status.helper_instance_id.is_none())
            && aws_lc_rs::hmac::verify(
                &key,
                response_signing_input_mode(self, false).as_bytes(),
                &tag,
            )
            .is_ok()
        {
            return Ok(());
        }
        Err(HelperError::Unauthenticated)
    }

    /// Verify and decode the typed outcome. Error responses yield their stable
    /// code through [`HelperWireResponse::error_code`] instead of a fabricated
    /// outcome.
    pub fn outcome(&self, secret: &HelperSecret) -> Result<HelperOutcome, HelperError> {
        self.verify(secret)?;
        if !self.ok || self.error.is_some() {
            return Err(HelperError::OperationFailed {
                operation: "wire_error_response",
            });
        }
        let name = self
            .outcome
            .as_deref()
            .ok_or(HelperError::MalformedEnvelope(
                "response is missing an outcome",
            ))?;
        outcome_from_wire(name, self.status.as_ref())
    }

    pub fn error_code(&self) -> Option<&str> {
        self.error.as_ref().map(|error| error.code.as_str())
    }

    pub fn encode_json(&self) -> Result<String, HelperError> {
        let json = serde_json::to_string(self)
            .map_err(|_| HelperError::MalformedEnvelope("cannot encode helper response"))?;
        if json.len() > HELPER_WIRE_MAX_BYTES {
            return Err(HelperError::MalformedEnvelope(
                "helper response is too large",
            ));
        }
        Ok(json)
    }

    pub fn decode_json(json: &str) -> Result<Self, HelperError> {
        if json.len() > HELPER_WIRE_MAX_BYTES {
            return Err(HelperError::MalformedEnvelope(
                "helper response is too large",
            ));
        }
        serde_json::from_str(json)
            .map_err(|_| HelperError::MalformedEnvelope("invalid helper response JSON"))
    }
}

impl fmt::Debug for HelperRuntime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HelperRuntime")
            .field("identity", &self.identity)
            .field("secret", &"<redacted>")
            .field("gateway_running", &self.gateway_running)
            .field("seen_requests", &self.seen.len())
            .finish()
    }
}

fn decode_token(auth: &str) -> Result<[u8; HELPER_TAG_LEN], HelperError> {
    if auth.len() > MAX_TOKEN_LEN {
        return Err(HelperError::Unauthenticated);
    }
    let encoded = auth
        .strip_prefix(HELPER_TOKEN_PREFIX)
        .and_then(|rest| rest.strip_prefix('.'))
        .ok_or(HelperError::Unauthenticated)?;
    if encoded.is_empty() {
        return Err(HelperError::Unauthenticated);
    }
    let decoded = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|_| HelperError::Unauthenticated)?;
    let tag: [u8; HELPER_TAG_LEN] = decoded
        .as_slice()
        .try_into()
        .map_err(|_| HelperError::Unauthenticated)?;
    Ok(tag)
}

/// Typed facts from the gateway supervisor's state file that the helper needs
/// for idempotent network cleanup. Only the fields required to decide whether a
/// change is ours are exposed. The PF enable reference token itself is reduced
/// to a boolean and never rendered.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GatewayCleanupFacts {
    pub tun: String,
    pub previous_forwarding: String,
    pub previous_forwarding6: String,
    pub ipv6_routing_active: bool,
    pub pf_active: bool,
    pub pf_enable_token_present: bool,
    pub handoff_file: String,
}

#[derive(Deserialize)]
struct RawGatewayCleanupState {
    #[serde(default)]
    tun: String,
    #[serde(default)]
    previous_forwarding: String,
    #[serde(default)]
    previous_forwarding6: String,
    #[serde(default)]
    ipv6_routing_active: bool,
    #[serde(default)]
    pf_active: bool,
    #[serde(default)]
    pf_enable_token: Option<String>,
    #[serde(default)]
    handoff_file: String,
}

impl GatewayCleanupFacts {
    /// Parse the gateway state file. Returns a generic error (no raw state,
    /// token or path details) on malformed JSON.
    pub fn parse_state_json(text: &str) -> Result<Self, HelperError> {
        let raw: RawGatewayCleanupState = serde_json::from_str(text)
            .map_err(|_| HelperError::MalformedEnvelope("invalid gateway state JSON"))?;
        Ok(Self {
            tun: raw.tun,
            previous_forwarding: raw.previous_forwarding,
            previous_forwarding6: raw.previous_forwarding6,
            ipv6_routing_active: raw.ipv6_routing_active,
            pf_active: raw.pf_active,
            pf_enable_token_present: raw
                .pf_enable_token
                .as_deref()
                .is_some_and(|token| !token.is_empty()),
            handoff_file: raw.handoff_file,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret() -> HelperSecret {
        HelperSecret::from_slice(&[7u8; 32]).expect("test secret")
    }

    fn identity() -> HelperIdentity {
        HelperIdentity::new("1.2.0", "0.9.0")
    }

    fn request(operation: HelperOperation, id: &str, issued_at_ms: i64) -> HelperRequest {
        HelperRequest::new(operation, "1.2.0", "0.9.0", "0.0.2", id, issued_at_ms)
    }

    fn runtime() -> HelperRuntime {
        HelperRuntime::new(identity(), secret())
    }

    #[test]
    fn authenticated_status_and_start_stop_are_typed() {
        let mut runtime = runtime();
        let now = 1_000_000;
        let query = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::QueryStatus, "req-1", now),
        )
        .expect("sign");
        let response = runtime.handle(&query, now).expect("query");
        assert_eq!(response.request_id, "req-1");
        assert_eq!(
            response.outcome,
            HelperOutcome::Status(HelperServiceStatus {
                protocol_version: HELPER_PROTOCOL_VERSION,
                helper_version: "1.2.0".into(),
                runtime_version: "0.9.0".into(),
                gateway_running: false,
                helper_instance_id: None,
            })
        );

        let start = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StartTransparentGateway, "req-2", now),
        )
        .expect("sign");
        assert_eq!(
            runtime.handle(&start, now).expect("start"),
            HelperResponse {
                request_id: "req-2".into(),
                outcome: HelperOutcome::Started,
            }
        );
        assert!(runtime.status().gateway_running);

        let start_again = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StartTransparentGateway, "req-3", now),
        )
        .expect("sign");
        assert_eq!(
            runtime
                .handle(&start_again, now)
                .expect("start again")
                .outcome,
            HelperOutcome::AlreadyRunning
        );
    }

    #[test]
    fn stop_is_idempotent_and_reports_already_stopped() {
        let mut runtime = runtime();
        let now = 2_000_000;
        let stop = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StopTransparentGateway, "stop-1", now),
        )
        .expect("sign");
        assert_eq!(
            runtime.handle(&stop, now).expect("stop").outcome,
            HelperOutcome::AlreadyStopped
        );
        let start = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StartTransparentGateway, "start-1", now),
        )
        .expect("sign");
        runtime.handle(&start, now).expect("start");
        let stop = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StopTransparentGateway, "stop-2", now),
        )
        .expect("sign");
        assert_eq!(
            runtime.handle(&stop, now).expect("stop").outcome,
            HelperOutcome::Stopped
        );
        let stop_again = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StopTransparentGateway, "stop-3", now),
        )
        .expect("sign");
        assert_eq!(
            runtime
                .handle(&stop_again, now)
                .expect("stop again")
                .outcome,
            HelperOutcome::AlreadyStopped
        );
        assert!(!runtime.status().gateway_running);
    }

    #[test]
    fn rejected_requests_never_mutate_runtime_state() {
        let mut runtime = runtime();
        let now = 3_000_000;
        let mut envelope = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StartTransparentGateway, "start-1", now),
        )
        .expect("sign");
        envelope.request.operation = "run_shell".into();
        assert_eq!(
            runtime.handle(&envelope, now),
            Err(HelperError::Unauthenticated)
        );
        assert!(!runtime.status().gateway_running);
    }

    #[test]
    fn tampered_fields_fail_authentication_without_leaking_token() {
        let now = 4_000_000;
        let envelope = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StartTransparentGateway, "req-1", now),
        )
        .expect("sign");
        let token_fragment = envelope.auth.split('.').nth(1).unwrap().to_string();
        let mut tampered = envelope.clone();
        tampered.request.operation = HelperOperation::StopTransparentGateway.as_str().into();
        assert_eq!(
            runtime().handle(&tampered, now),
            Err(HelperError::Unauthenticated)
        );

        let mut wrong_secret =
            HelperRuntime::new(identity(), HelperSecret::from_slice(&[9u8; 32]).unwrap());
        assert_eq!(
            wrong_secret.handle(&envelope, now),
            Err(HelperError::Unauthenticated)
        );

        let debug = format!("{:?}", envelope);
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains(&token_fragment));
        assert!(!format!("{:?}", runtime()).contains(&token_fragment));
        assert!(!envelope.log_summary().contains(&token_fragment));
        assert!(!format!("{envelope:?}").contains(&format!("{:?}", secret())));
        assert_eq!(format!("{:?}", secret()), "HelperSecret(<redacted>)");
        let error = HelperError::Unauthenticated.to_string();
        assert!(!error.contains(&token_fragment));
    }

    #[test]
    fn malformed_or_wrong_token_is_unauthenticated() {
        let now = 5_000_000;
        let mut envelope = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::QueryStatus, "req-1", now),
        )
        .expect("sign");
        for auth in ["", "pbh1", "pbh1.", "pbh1.!!!!", "pbh2.AAAA", "pbh1.AAAA"] {
            envelope.auth = auth.into();
            assert_eq!(
                runtime().handle(&envelope, now),
                Err(HelperError::Unauthenticated),
                "auth={auth}"
            );
        }
    }

    #[test]
    fn helper_version_mismatch_rejects_start_and_requires_upgrade() {
        let now = 6_000_000;
        let mut runtime = runtime();
        let mismatched = HelperEnvelope::sign(
            &secret(),
            HelperRequest::new(
                HelperOperation::StartTransparentGateway,
                "1.1.0",
                "0.9.0",
                "0.0.2",
                "req-1",
                now,
            ),
        )
        .expect("sign");
        let error = runtime.handle(&mismatched, now).unwrap_err();
        assert_eq!(
            error,
            HelperError::HelperVersionMismatch {
                expected: "1.2.0".into(),
                got: "1.1.0".into(),
            }
        );
        assert!(error.requires_upgrade());
        assert!(!runtime.status().gateway_running);
    }

    #[test]
    fn runtime_version_mismatch_rejects_start() {
        let now = 7_000_000;
        let mut runtime = runtime();
        let mismatched = HelperEnvelope::sign(
            &secret(),
            HelperRequest::new(
                HelperOperation::StartTransparentGateway,
                "1.2.0",
                "0.8.0",
                "0.0.2",
                "req-1",
                now,
            ),
        )
        .expect("sign");
        let error = runtime.handle(&mismatched, now).unwrap_err();
        assert!(matches!(error, HelperError::RuntimeVersionMismatch { .. }));
        assert!(error.requires_upgrade());
        assert!(!runtime.status().gateway_running);
    }

    #[test]
    fn protocol_mismatch_rejected() {
        let now = 8_000_000;
        let mut runtime = runtime();
        let mut request = request(HelperOperation::QueryStatus, "req-1", now);
        request.protocol_version = HELPER_PROTOCOL_VERSION + 1;
        let envelope = HelperEnvelope::sign(&secret(), request).expect("sign");
        assert_eq!(
            runtime.handle(&envelope, now),
            Err(HelperError::UnsupportedProtocol {
                expected: HELPER_PROTOCOL_VERSION,
                got: HELPER_PROTOCOL_VERSION + 1,
            })
        );
    }

    #[test]
    fn illegal_operations_are_rejected() {
        let now = 9_000_000;
        let mut runtime = runtime();
        for (index, operation) in [
            "run_shell",
            "exec",
            "write_file",
            "install_root_shell",
            "start_transparent_gateway--allow-root",
            "/usr/bin/true",
            "START_TRANSPARENT_GATEWAY",
            "start_transparent_gateway;id",
        ]
        .into_iter()
        .enumerate()
        {
            let mut request = request(HelperOperation::QueryStatus, &format!("req-{index}"), now);
            request.operation = operation.into();
            let envelope = HelperEnvelope::sign(&secret(), request).expect("sign");
            assert_eq!(
                runtime.handle(&envelope, now),
                Err(HelperError::OperationNotAllowed),
                "operation={operation}"
            );
        }
        assert!(!runtime.status().gateway_running);
    }

    #[test]
    fn unknown_fields_such_as_command_or_path_are_rejected() {
        let now = 10_000_000;
        let envelope = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StartTransparentGateway, "req-1", now),
        )
        .expect("sign");
        let json = serde_json::to_string(&envelope).expect("json");
        assert!(HelperEnvelope::decode_json(&json).is_ok());

        let injected = json.replacen(
            "{",
            "{\"command\":\"/bin/sh\",\"path\":\"/etc/passwd\",\"args\":[\"-c\",\"id\"],",
            1,
        );
        assert!(matches!(
            HelperEnvelope::decode_json(&injected),
            Err(HelperError::MalformedEnvelope(_))
        ));

        let request_injected = serde_json::to_string(&envelope.request)
            .expect("json")
            .replacen("{", "{\"command\":\"/bin/sh\",", 1);
        let candidate = format!(
            "{{\"request\":{},\"auth\":{}}}",
            request_injected,
            serde_json::to_string(&envelope.auth).unwrap()
        );
        assert!(matches!(
            HelperEnvelope::decode_json(&candidate),
            Err(HelperError::MalformedEnvelope(_))
        ));
    }

    #[test]
    fn replayed_request_is_rejected_even_with_valid_signature() {
        let now = 11_000_000;
        let mut runtime = runtime();
        let envelope = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::StartTransparentGateway, "req-1", now),
        )
        .expect("sign");
        assert!(runtime.handle(&envelope, now).is_ok());
        assert_eq!(runtime.handle(&envelope, now), Err(HelperError::Replayed));
    }

    #[test]
    fn stale_or_future_requests_are_rejected() {
        let now = 12_000_000;
        let mut runtime = runtime();
        let stale = HelperEnvelope::sign(
            &secret(),
            request(
                HelperOperation::QueryStatus,
                "req-1",
                now - HELPER_AUTH_SKEW_MS - 1,
            ),
        )
        .expect("sign");
        assert_eq!(runtime.handle(&stale, now), Err(HelperError::ClockSkew));
        let future = HelperEnvelope::sign(
            &secret(),
            request(
                HelperOperation::QueryStatus,
                "req-2",
                now + HELPER_AUTH_SKEW_MS + 1,
            ),
        )
        .expect("sign");
        assert_eq!(runtime.handle(&future, now), Err(HelperError::ClockSkew));
    }

    #[test]
    fn upgrade_and_uninstall_authorize_but_never_claim_completion() {
        let now = 13_000_000;
        let mut runtime = runtime();
        let upgrade = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::UpgradeService, "req-1", now),
        )
        .expect("sign");
        assert_eq!(
            runtime.handle(&upgrade, now).expect("upgrade").outcome,
            HelperOutcome::UpgradeAuthorized
        );
        let uninstall = HelperEnvelope::sign(
            &secret(),
            request(HelperOperation::UninstallService, "req-2", now),
        )
        .expect("sign");
        assert_eq!(
            runtime.handle(&uninstall, now).expect("uninstall").outcome,
            HelperOutcome::UninstallAuthorized
        );
        assert!(!runtime.status().gateway_running);
    }

    #[test]
    fn generated_secret_is_usable_and_nonzero() {
        let generated = HelperSecret::generate().expect("secret");
        let envelope = HelperEnvelope::sign(
            &generated,
            request(HelperOperation::QueryStatus, "req-1", 14_000_000),
        )
        .expect("sign");
        let mut runtime = HelperRuntime::new(identity(), generated);
        assert!(runtime.handle(&envelope, 14_000_000).is_ok());
        assert!(HelperSecret::from_slice(&[0u8; 32]).is_err());
        assert!(HelperSecret::from_slice(&[1u8; 31]).is_err());
    }

    #[test]
    fn gateway_cleanup_state_parser_exposes_only_owned_changes() {
        let state = serde_json::json!({
            "tun": "utun6",
            "previous_forwarding": "0",
            "previous_forwarding6": "0",
            "ipv6_routing_active": true,
            "pf_active": true,
            "pf_enable_token": "1234567890",
            "handoff_file": "/tmp/proxybot-gateway/handoff.json",
            "unrelated": "ignored"
        });
        let facts = GatewayCleanupFacts::parse_state_json(&state.to_string()).expect("parse");
        assert_eq!(facts.tun, "utun6");
        assert_eq!(facts.previous_forwarding, "0");
        assert_eq!(facts.previous_forwarding6, "0");
        assert!(facts.ipv6_routing_active);
        assert!(facts.pf_active);
        assert!(facts.pf_enable_token_present);
        assert_eq!(facts.handoff_file, "/tmp/proxybot-gateway/handoff.json");
        assert!(!format!("{facts:?}").contains("1234567890"));

        let without_token = serde_json::json!({
            "tun": "utun6",
            "pf_enable_token": null
        });
        let facts =
            GatewayCleanupFacts::parse_state_json(&without_token.to_string()).expect("parse");
        assert!(!facts.pf_enable_token_present);
        assert!(GatewayCleanupFacts::parse_state_json("not json").is_err());
    }

    #[derive(Default)]
    struct RecordingBackend {
        running: bool,
        start_calls: usize,
        stop_calls: usize,
        cleanup_calls: usize,
        probe_calls: usize,
        fail_start: bool,
        fail_stop: bool,
        fail_cleanup: bool,
        fail_probe: bool,
    }

    impl HelperBackend for RecordingBackend {
        fn start_gateway(&mut self) -> Result<HelperStartOutcome, HelperBackendError> {
            self.start_calls += 1;
            if self.fail_start {
                return Err(HelperBackendError::new("start_transparent_gateway"));
            }
            if self.running {
                Ok(HelperStartOutcome::AlreadyRunning)
            } else {
                self.running = true;
                Ok(HelperStartOutcome::Started)
            }
        }

        fn stop_gateway(&mut self) -> Result<HelperStopOutcome, HelperBackendError> {
            self.stop_calls += 1;
            if self.fail_stop {
                return Err(HelperBackendError::new("stop_transparent_gateway"));
            }
            if self.running {
                self.running = false;
                Ok(HelperStopOutcome::Stopped)
            } else {
                Ok(HelperStopOutcome::AlreadyStopped)
            }
        }

        fn cleanup_network_state(&mut self) -> Result<(), HelperBackendError> {
            self.cleanup_calls += 1;
            if self.fail_cleanup {
                Err(HelperBackendError::new("cleanup_network_state"))
            } else {
                Ok(())
            }
        }

        fn probe_gateway_running(&mut self) -> Result<bool, HelperBackendError> {
            self.probe_calls += 1;
            if self.fail_probe {
                Err(HelperBackendError::new("query_status"))
            } else {
                Ok(self.running)
            }
        }
    }

    fn signed_call(
        runtime: &mut HelperRuntime,
        operation: HelperOperation,
        id: &str,
        now: i64,
    ) -> Result<HelperResponse, HelperError> {
        let envelope = HelperEnvelope::sign(&secret(), request(operation, id, now)).expect("sign");
        runtime.handle(&envelope, now)
    }

    #[test]
    fn backend_executor_transitions_are_verified_and_idempotent() {
        let mut runtime = HelperRuntime::with_backend(
            identity(),
            secret(),
            Box::new(RecordingBackend::default()),
        );
        let now = 20_000_000;
        assert_eq!(
            signed_call(
                &mut runtime,
                HelperOperation::StartTransparentGateway,
                "b-1",
                now
            )
            .expect("start")
            .outcome,
            HelperOutcome::Started
        );
        assert_eq!(
            signed_call(
                &mut runtime,
                HelperOperation::StartTransparentGateway,
                "b-2",
                now
            )
            .expect("start again")
            .outcome,
            HelperOutcome::AlreadyRunning
        );
        assert!(runtime.status().gateway_running);

        // Stop runs stop plus owned-state cleanup and verifies cleanup success.
        assert_eq!(
            signed_call(
                &mut runtime,
                HelperOperation::StopTransparentGateway,
                "b-3",
                now
            )
            .expect("stop")
            .outcome,
            HelperOutcome::Stopped
        );
        assert!(!runtime.status().gateway_running);
        assert_eq!(
            signed_call(
                &mut runtime,
                HelperOperation::StopTransparentGateway,
                "b-4",
                now
            )
            .expect("stop again")
            .outcome,
            HelperOutcome::AlreadyStopped
        );
        assert_eq!(
            signed_call(&mut runtime, HelperOperation::QueryStatus, "b-5", now)
                .expect("status")
                .outcome,
            HelperOutcome::Status(HelperServiceStatus {
                protocol_version: HELPER_PROTOCOL_VERSION,
                helper_version: "1.2.0".into(),
                runtime_version: "0.9.0".into(),
                gateway_running: false,
                helper_instance_id: None,
            })
        );
    }

    #[test]
    fn backend_failure_is_reported_and_never_claims_success() {
        let mut runtime = HelperRuntime::with_backend(
            identity(),
            secret(),
            Box::new(RecordingBackend {
                fail_start: true,
                ..Default::default()
            }),
        );
        let now = 21_000_000;
        assert_eq!(
            signed_call(
                &mut runtime,
                HelperOperation::StartTransparentGateway,
                "f-1",
                now
            ),
            Err(HelperError::OperationFailed {
                operation: "start_transparent_gateway"
            })
        );
        assert!(!runtime.status().gateway_running);

        let mut runtime = HelperRuntime::with_backend(
            identity(),
            secret(),
            Box::new(RecordingBackend {
                running: true,
                fail_cleanup: true,
                ..Default::default()
            }),
        );
        // Stop succeeds, cleanup fails: the error is reported and the gateway
        // is no longer reported running (no optimistic clean stop).
        assert_eq!(
            signed_call(
                &mut runtime,
                HelperOperation::StopTransparentGateway,
                "f-2",
                now
            ),
            Err(HelperError::OperationFailed {
                operation: "cleanup_network_state"
            })
        );
        assert!(!runtime.status().gateway_running);
        assert_eq!(
            signed_call(
                &mut runtime,
                HelperOperation::CleanupNetworkState,
                "f-3",
                now
            ),
            Err(HelperError::OperationFailed {
                operation: "cleanup_network_state"
            })
        );

        let mut runtime = HelperRuntime::with_backend(
            identity(),
            secret(),
            Box::new(RecordingBackend {
                fail_probe: true,
                ..Default::default()
            }),
        );
        assert_eq!(
            signed_call(&mut runtime, HelperOperation::QueryStatus, "f-4", now),
            Err(HelperError::OperationFailed {
                operation: "query_status"
            })
        );
    }

    #[test]
    fn wire_response_roundtrip_is_authenticated_and_redacted() {
        let now = 22_000_000;
        let response = HelperResponse {
            request_id: "w-1".into(),
            outcome: HelperOutcome::Status(HelperServiceStatus {
                protocol_version: HELPER_PROTOCOL_VERSION,
                helper_version: "1.2.0".into(),
                runtime_version: "0.9.0".into(),
                gateway_running: true,
                helper_instance_id: None,
            }),
        };
        let wire = HelperWireResponse::from_result(Some("w-1"), Ok(response), None, &secret())
            .expect("wire");
        wire.verify(&secret()).expect("verified");
        let json = wire.encode_json().expect("json");
        let decoded = HelperWireResponse::decode_json(&json).expect("decode");
        assert_eq!(
            decoded.outcome(&secret()).expect("outcome"),
            HelperOutcome::Status(HelperServiceStatus {
                protocol_version: HELPER_PROTOCOL_VERSION,
                helper_version: "1.2.0".into(),
                runtime_version: "0.9.0".into(),
                gateway_running: true,
                helper_instance_id: None,
            })
        );
        assert!(!format!("{decoded:?}").contains(&secret_token_fragment(&decoded)));
        let other = HelperSecret::from_slice(&[9u8; 32]).unwrap();
        assert_eq!(decoded.verify(&other), Err(HelperError::Unauthenticated));

        let mut tampered = decoded.clone();
        tampered.ok = true;
        tampered.outcome = Some("already_running".into());
        assert_eq!(
            tampered.verify(&secret()),
            Err(HelperError::Unauthenticated)
        );

        let error = HelperError::HelperVersionMismatch {
            expected: "1.2.0".into(),
            got: "1.1.0".into(),
        };
        let identity_status = HelperServiceStatus {
            protocol_version: HELPER_PROTOCOL_VERSION,
            helper_version: "1.2.0".into(),
            runtime_version: "0.9.0".into(),
            gateway_running: false,
            helper_instance_id: None,
        };
        let failure =
            HelperWireResponse::failure(Some("w-2"), &error, Some(&identity_status), &secret())
                .expect("failure");
        assert!(failure.verify(&secret()).is_ok());
        assert_eq!(failure.error_code(), Some("helper_version_mismatch"));
        assert!(failure.error.as_ref().is_some_and(|e| e.upgrade_required));
        assert!(failure.outcome(&secret()).is_err());
        let _encoded = failure.encode_json().expect("json");
        assert!(!format!("{failure:?}").contains(&secret_token_fragment(&failure)));
        let _ = now;
    }

    fn secret_token_fragment(response: &HelperWireResponse) -> String {
        response.auth.split('.').nth(1).unwrap_or("").to_string()
    }

    #[test]
    fn legacy_four_field_status_fixture_verifies_and_version_is_not_trusted_before_auth() {
        let secret = secret();
        let status = HelperServiceStatus {
            protocol_version: 1,
            helper_version: "0.9.0".into(),
            runtime_version: "0.5.0".into(),
            gateway_running: false,
            helper_instance_id: None,
        };
        let error = HelperError::UnsupportedProtocol {
            expected: 1,
            got: HELPER_PROTOCOL_VERSION,
        };
        let mut response =
            HelperWireResponse::failure(Some("legacy-req"), &error, Some(&status), &secret)
                .expect("old helper failure response");
        // Independently compute the exact old-helper 4-field canonical HMAC.
        let legacy_input = format!(
            "{}\nresponse\nlegacy-req\nfalse\n\nhelper_protocol_mismatch\ntrue\n1|0.9.0|0.5.0|false",
            HELPER_TOKEN_PREFIX
        );
        let key = secret.key();
        let tag = aws_lc_rs::hmac::sign(&key, legacy_input.as_bytes());
        response.auth = format!(
            "{}.{}",
            HELPER_TOKEN_PREFIX,
            URL_SAFE_NO_PAD.encode(tag.as_ref())
        );
        response
            .verify(&secret)
            .expect("new client must authenticate legacy 4-field helper response");
        assert_eq!(response.error_code(), Some("helper_protocol_mismatch"));
        assert!(response.error.as_ref().unwrap().upgrade_required);
        let parsed = response.status.clone().expect("old helper identity");
        assert_eq!(parsed.helper_version, "0.9.0");
        assert_eq!(parsed.helper_instance_id, None);

        // Changing the claimed version without a valid old/new signature must
        // fail authentication; version fields are never trusted before verify.
        let mut tampered = response.clone();
        tampered.status.as_mut().unwrap().helper_version = "1.0.0".into();
        assert_eq!(tampered.verify(&secret), Err(HelperError::Unauthenticated));
        // Stripping a new helper's instance identity to try legacy canonical
        // verification must also fail.
        let new_status = HelperServiceStatus {
            helper_instance_id: Some("pid-99-start-1".into()),
            ..status
        };
        let new_response =
            HelperWireResponse::failure(Some("new-req"), &error, Some(&new_status), &secret)
                .unwrap();
        let mut stripped = new_response.clone();
        stripped.status.as_mut().unwrap().helper_instance_id = None;
        assert_eq!(stripped.verify(&secret), Err(HelperError::Unauthenticated));
        assert!(new_response.verify(&secret).is_ok());
    }
}
