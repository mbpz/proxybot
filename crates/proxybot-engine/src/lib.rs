//! `proxybot-engine` — shared UI-free ProxyBot runtime (PB2-D1b / MIN-45, MIN-48).
//!
//! The engine owns the Lite-compatible SQLite store/schema/migrations, the
//! device identity registry, app classification rules, capture events, a typed
//! command/query API with bounded admission and cooperative cancel/shutdown/join
//! lifecycle, plus the CA lifecycle, Hudsucker capture proxy and transparent
//! adapter runtime. It depends on `proxybot-core` for domain DTOs/contracts and
//! on UI-free runtime libraries (SQLite, Tokio, Hudsucker/TLS, YAML/JSON). It
//! must never depend on Rune, axum/Web UI types, or the embedded Lite frontend.

pub mod api;
mod clock;
pub mod device_registry;
pub mod gateway;
pub mod platform;
pub mod rules;
pub mod runtime;
pub mod store;

pub use api::{
    Engine, EngineConfig, EngineMetrics, EngineMetricsSnapshot, DEFAULT_REQUEST_CAPACITY,
};
pub use device_registry::{DeviceRegistry, ObservedPeer, PeerObservation, VerifiedPeer};
pub use rules::{Rules, DEFAULT_RULES_YAML};
pub use runtime::capture::{CaptureHandler, CaptureSink, CaptureState};
pub use runtime::handoff::{HandoffProvider, NoHandoff};
pub use runtime::server::{CaptureRuntime, EngineControl, RuntimeConfig};
pub use store::{
    Captured, HarBodyTruncation, HarContent, HarCreator, HarEntry, HarEntryMeta, HarExport,
    HarHeader, HarLog, HarMetadata, HarPostData, HarRequest, HarResponse, HarTimings, Store,
    WsFrameInput,
};
