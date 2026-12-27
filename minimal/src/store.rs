//! Lite adapter over `proxybot-engine`'s SQLite runtime.
//!
//! All schema/migrations, request DTOs, filtering/cursor pagination, HAR
//! projection, observability tables and device registry storage now live in
//! `proxybot-engine` and use `proxybot-core` types directly. This module keeps
//! the existing Lite import surface and package-version HAR metadata wired to
//! the engine.

use std::ops::Deref;
use std::path::Path;

#[allow(unused_imports)]
pub use proxybot_core::observability::{TlsHost, WsFrameRecord, WsHost};
use proxybot_core::CoreError;
#[allow(unused_imports)]
pub use proxybot_core::{
    BodyView, ListFilter, PageCursor, RequestDetail, RequestPage, RequestSummary, SourceGroups,
    SourceSummary, MAX_BODY_BYTES, MAX_ROWS,
};
#[allow(unused_imports)]
pub use proxybot_engine::{
    Captured, Engine, EngineConfig, HarBodyTruncation, HarContent, HarCreator, HarEntry,
    HarEntryMeta, HarExport, HarHeader, HarLog, HarMetadata, HarPostData, HarRequest, HarResponse,
    HarTimings, WsFrameInput,
};

/// Lite-facing store handle wrapping the shared engine with the Lite binary's
/// package version for HAR exports.
pub struct Store(Engine);

impl Store {
    #[allow(dead_code)]
    pub fn open(path: &Path) -> Result<Self, CoreError> {
        Self::open_with_config(path, EngineConfig::new(env!("CARGO_PKG_VERSION")))
    }

    pub fn open_with_config(path: &Path, config: EngineConfig) -> Result<Self, CoreError> {
        Engine::open_with_config(path, config).map(Self)
    }

    pub fn open_with_profile(
        path: &Path,
        config: EngineConfig,
        profile_lease: std::sync::Arc<proxybot_engine::ProfileLease>,
    ) -> Result<Self, proxybot_engine::ProfileError> {
        Engine::open_with_profile(path, config, profile_lease).map(Self)
    }
}

impl Deref for Store {
    type Target = Engine;

    fn deref(&self) -> &Engine {
        &self.0
    }
}

impl proxybot_engine::CaptureSink for Store {
    fn record_request(
        &self,
        captured: &proxybot_engine::Captured,
    ) -> Result<proxybot_core::RequestSummary, CoreError> {
        proxybot_engine::Engine::record_request(&self.0, captured)
    }

    fn record_ws_frame(&self, frame: &proxybot_engine::WsFrameInput) -> Result<(), CoreError> {
        proxybot_engine::Engine::record_ws_frame(&self.0, frame)
    }

    fn record_tls_attempt(
        &self,
        ts_ms: i64,
        host: &str,
        client_ip: Option<&str>,
        passthrough: bool,
    ) -> Result<(), CoreError> {
        proxybot_engine::Engine::record_tls_attempt(&self.0, ts_ms, host, client_ip, passthrough)
    }

    fn update_response_body(
        &self,
        id: i64,
        bytes: &[u8],
        truncated: bool,
        headers: &[(String, String)],
    ) -> Result<(), CoreError> {
        proxybot_engine::Engine::update_response_body(&self.0, id, bytes, truncated, headers)
    }

    fn observe_observation(
        &self,
        observation: &proxybot_engine::PeerObservation,
        now_ms: i64,
    ) -> Result<proxybot_core::DeviceResolution, CoreError> {
        proxybot_engine::Engine::observe_verified(&self.0, observation, now_ms)
    }
}

impl proxybot_engine::EngineControl for Store {
    fn shutdown_engine(&self) -> Result<(), CoreError> {
        proxybot_engine::Engine::shutdown(&self.0)
    }

    fn join_engine(&self) -> Result<(), CoreError> {
        proxybot_engine::Engine::join(&self.0)
    }
}
