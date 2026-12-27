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
}

impl Deref for Store {
    type Target = Engine;

    fn deref(&self) -> &Engine {
        &self.0
    }
}
