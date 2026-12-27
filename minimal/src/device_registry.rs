//! Lite adapter for the shared device registry.
//!
//! Identity rules, SQLite persistence and validation live in `proxybot-engine`
//! and use `proxybot-core` domain types. The authenticated handoff conversion
//! also lives in the engine handoff module.

#[allow(unused_imports)]
pub use proxybot_core::{
    DeviceRecord, DeviceResolution, DeviceStatus, DeviceTransport, MAX_DISPLAY_NAME_CHARS,
    MAX_NOTES_CHARS,
};
#[allow(unused_imports)]
pub use proxybot_engine::device_registry::{
    DeviceRegistry, ObservedPeer, PeerObservation, VerifiedPeer,
};
