//! Lite adapter for the shared device registry.
//!
//! Identity rules, SQLite persistence and validation live in `proxybot-engine`
//! and use `proxybot-core` domain types. This adapter keeps the existing Lite
//! module path and converts the authenticated gateway handoff into the engine's
//! transport-neutral observation contract once, at the boundary.

use crate::gateway_handoff::{
    HandoffConfidence, HandoffIdentitySource, HandoffPeer, HandoffTransport, VerifiedHandoff,
};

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
        let identity_source = match self.identity_source() {
            HandoffIdentitySource::Unknown => proxybot_core::IdentitySource::Unknown,
            HandoffIdentitySource::TunSourceIp => proxybot_core::IdentitySource::TunSourceIp,
            HandoffIdentitySource::WireGuardPeer => proxybot_core::IdentitySource::WireGuardPeer,
        };
        let confidence = match self.confidence() {
            HandoffConfidence::Unknown => proxybot_core::Confidence::Unknown,
            HandoffConfidence::Inferred => proxybot_core::Confidence::Inferred,
            HandoffConfidence::TransportConfirmed => proxybot_core::Confidence::Confirmed,
        };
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
