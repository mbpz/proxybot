//! WebSocket and TLS observability DTOs exposed by the local Web API.
//!
//! `GET /api/ws/hosts`, `GET /api/ws?host=&limit=` and `GET /api/tls/hosts`
//! return these plain JSON shapes from Lite's store.

use serde::{Deserialize, Serialize};

pub const DEFAULT_WS_FRAME_LIMIT: usize = 500;
pub const MIN_WS_FRAME_LIMIT: usize = 1;
pub const MAX_WS_FRAME_LIMIT: usize = 2000;
/// The store keeps at most this many rows per observability table.
pub const MAX_OBSERVABILITY_ROWS: usize = 20_000;
/// `Store::tls_hosts` returns at most the 500 most recently active hosts.
pub const TLS_HOSTS_LIMIT: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WsHost {
    pub host: String,
    pub frames: i64,
    pub last_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WsFrameRecord {
    pub id: i64,
    pub ts: i64,
    pub host: String,
    pub client_ip: Option<String>,
    /// `c2s` or `s2c`.
    pub direction: String,
    pub opcode: u8,
    pub size: usize,
    pub encoding: String,
    pub payload: String,
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TlsHost {
    pub host: String,
    pub attempts: i64,
    pub last_ts: i64,
    pub passthrough: bool,
}

/// Lite's `/api/ws` queries: empty/absent host yields an empty array without
/// touching the store; otherwise limit defaults to 500 and clamps to 1..=2000.
pub fn ws_frame_limit(limit: Option<usize>) -> usize {
    limit
        .unwrap_or(DEFAULT_WS_FRAME_LIMIT)
        .clamp(MIN_WS_FRAME_LIMIT, MAX_WS_FRAME_LIMIT)
}
