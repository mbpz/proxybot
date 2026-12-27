//! Lite adapter for the shared device registry.
//!
//! Identity rules, SQLite persistence and validation live in `proxybot-engine`
//! and use `proxybot-core` domain types. This adapter keeps the existing Lite
//! module path and converts the authenticated gateway handoff into the engine's
//! transport-neutral observation contract once, at the boundary.

use crate::gateway_handoff::{HandoffPeer, HandoffRuntime, HandoffTransport, VerifiedHandoff};

#[allow(unused_imports)]
pub use proxybot_core::{
    DeviceRecord, DeviceResolution, DeviceStatus, DeviceTransport, MAX_DISPLAY_NAME_CHARS,
    MAX_NOTES_CHARS,
};
#[allow(unused_imports)]
pub use proxybot_engine::device_registry::{
    DeviceRegistry, ObservedPeer, PeerObservation, VerifiedPeer,
};

impl VerifiedPeer for VerifiedHandoff {
    fn observation(&self) -> PeerObservation {
        let transport = match self.transport() {
            HandoffTransport::SingBox => DeviceTransport::SingBox,
            HandoffTransport::WireGuard => DeviceTransport::WireGuard,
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

impl proxybot_engine::HandoffProvider for HandoffRuntime {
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
