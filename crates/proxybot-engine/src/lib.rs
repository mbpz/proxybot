//! `proxybot-engine` — shared UI-free ProxyBot runtime (PB2-D1b / MIN-45).
//!
//! The engine owns the Lite-compatible SQLite store/schema/migrations, the
//! device identity registry, app classification rules, capture events and a
//! typed command/query API with cooperative cancel/shutdown/join lifecycle.
//! It depends on `proxybot-core` for domain DTOs/contracts and on runtime-only
//! libraries (SQLite, Tokio sync primitives, OS randomness, YAML/JSON). It must
//! never depend on Rune, axum/Web UI types, Hudsucker, or the embedded Lite
//! frontend.

pub mod api;
mod clock;
pub mod device_registry;
pub mod rules;
pub mod store;

pub use api::{Engine, EngineConfig};
pub use device_registry::{DeviceRegistry, ObservedPeer, PeerObservation, VerifiedPeer};
pub use rules::{Rules, DEFAULT_RULES_YAML};
pub use store::{
    Captured, HarBodyTruncation, HarContent, HarCreator, HarEntry, HarEntryMeta, HarExport,
    HarHeader, HarLog, HarMetadata, HarPostData, HarRequest, HarResponse, HarTimings, Store,
    WsFrameInput,
};
