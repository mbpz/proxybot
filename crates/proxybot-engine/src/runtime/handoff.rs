//! Transport-neutral handoff contract for the capture/transparent runtime.
//!
//! Gateway provenance is signed and verified by platform/Gateway code outside
//! this crate (MIN-49 owns the WireGuard/Gateway runtime). The engine runtime
//! only depends on this typed admission boundary: an adapter implements
//! [`HandoffProvider`] for its authenticated handoff type and converts the
//! verified claims into [`PeerObservation`] through [`VerifiedPeer`].
//!
//! The default [`NoHandoff`] provider rejects every token and cannot sign one,
//! so an engine-only runtime captures local proxy traffic with unknown identity
//! and never accepts spoofed headers.

use crate::device_registry::{ObservedPeer, PeerObservation, VerifiedPeer};
use proxybot_core::{Confidence, DeviceTransport, IdentitySource};

pub const HANDOFF_HEADER: &str = "x-proxybot-handoff";
pub const HANDOFF_HEADER_CANONICAL: &str = "X-ProxyBot-Handoff";

/// Adapter-supplied authenticated gateway handoff operations.
///
/// Methods use explicit `provider` names to avoid colliding with inherent
/// methods on adapter types (for example Lite's `HandoffRuntime`).
pub trait HandoffProvider: Clone + Send + Sync + 'static {
    /// Authenticated handoff type produced by the adapter.
    type Verified: VerifiedPeer + Clone + Send + Sync + 'static;

    /// Verify the loopback `X-ProxyBot-Handoff` token for this connection.
    fn verify_provider_token(&self, token: &str, at_ms: i64) -> Result<Self::Verified, String>;

    /// Consume a one-shot typed handoff registered for a loopback connection
    /// key (trusted in-memory delivery, no HTTP header).
    fn take_provider_in_memory(&self, connection_key: &str, at_ms: i64) -> Option<Self::Verified>;

    /// Sign a gateway/unknown handoff token for plain HTTP forwarded by the
    /// transparent adapter, so the explicit proxy records gateway provenance.
    fn sign_unknown_provider_token(&self, at_ms: i64) -> Result<String, String>;

    /// Persisted source type for verified handoff traffic. Always `"gateway"`
    /// for authenticated handoffs.
    fn source_type(&self) -> &'static str {
        "gateway"
    }
}

/// No gateway handoff verifier is configured (engine-only / Lite startup
/// without gateway handoff material).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHandoff;

/// Placeholder verified value for [`NoHandoff`]. It can never be constructed
/// by the provider because verification always fails; its observation stays
/// unknown for completeness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoVerified;

impl VerifiedPeer for NoVerified {
    fn observation(&self) -> PeerObservation {
        PeerObservation {
            transport: DeviceTransport::SingBox,
            identity_source: IdentitySource::Unknown,
            confidence: Confidence::Unknown,
            peer: ObservedPeer::Unknown,
            network: String::new(),
            generation: 0,
            instance_id: String::new(),
        }
    }
}

impl HandoffProvider for NoHandoff {
    type Verified = NoVerified;

    fn verify_provider_token(&self, _token: &str, _at_ms: i64) -> Result<Self::Verified, String> {
        Err("gateway handoff is not configured".into())
    }

    fn take_provider_in_memory(
        &self,
        _connection_key: &str,
        _at_ms: i64,
    ) -> Option<Self::Verified> {
        None
    }

    fn sign_unknown_provider_token(&self, _at_ms: i64) -> Result<String, String> {
        Err("gateway handoff is not configured".into())
    }
}
