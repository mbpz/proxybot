//! Schema/version boundary for the DTO contract.
//!
//! Lite's SQLite schema has no `PRAGMA user_version` today: migrations are
//! additive (`CREATE TABLE IF NOT EXISTS` + `ALTER TABLE ADD COLUMN`). This
//! module records that baseline without owning any SQL or filesystem access.
//! PB2-D1b's engine remains the only SQLite writer; this crate only declares
//! the table/column names and DTO schema revision it expects.

use serde::{Deserialize, Serialize};

/// Version of the DTO/command/query contract in this crate (not a SQLite
/// `user_version`). Bump only with a deliberate schema evolution.
pub const CORE_SCHEMA_VERSION: u32 = 1;

/// The value `PRAGMA user_version` reported for the Lite baseline database.
/// Lite does not set it; compatibility relies on additive migrations.
pub const LITE_SQLITE_USER_VERSION: i64 = 0;

/// Table/column baseline observed from a Lite `history.sqlite` created by
/// `minimal/target/release/proxybot start` at main `ee6f963` (and `51204db`,
/// whose `minimal/` is identical). Column order is `PRAGMA table_info` order.
pub const LITE_SCHEMA_TABLES: &[(&str, &[&str])] = &[
    (
        "devices",
        &[
            "device_id",
            "identity_key",
            "transport",
            "identity_source",
            "confidence",
            "public_key",
            "tunnel_addr",
            "source_ip",
            "display_name",
            "notes",
            "status",
            "network",
            "generation",
            "instance_id",
            "first_seen_at_ms",
            "last_seen_at_ms",
            "last_session_at_ms",
            "session_count",
            "revoked_at_ms",
            "created_at_ms",
            "updated_at_ms",
        ],
    ),
    (
        "requests",
        &[
            "id",
            "ts",
            "client_ip",
            "source_type",
            "peer_ip",
            "device_id",
            "connection_id",
            "identity_source",
            "confidence",
            "scheme",
            "method",
            "host",
            "path",
            "status",
            "duration_ms",
            "app",
            "app_source",
            "req_headers",
            "req_body",
            "req_truncated",
            "req_body_state",
            "resp_headers",
            "resp_body",
            "resp_truncated",
            "content_type",
            "error",
        ],
    ),
    (
        "tls_attempts",
        &["id", "ts", "host", "client_ip", "passthrough"],
    ),
    (
        "ws_frames",
        &[
            "id",
            "ts",
            "host",
            "client_ip",
            "direction",
            "opcode",
            "size",
            "encoding",
            "payload",
            "truncated",
        ],
    ),
];

/// `request.req_body_state` vocabulary (stored + returned by detail API).
pub const REQ_BODY_STATES: &[&str] = &["none", "complete", "truncated", "unavailable", "unknown"];

/// Exact JSON revision of the DTO field set covered by this crate's fixtures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContractVersion {
    pub core_schema: u32,
    pub lite_sqlite_user_version: i64,
}

pub const CONTRACT_VERSION: ContractVersion = ContractVersion {
    core_schema: CORE_SCHEMA_VERSION,
    lite_sqlite_user_version: LITE_SQLITE_USER_VERSION,
};

/// Look up a baseline table's columns.
pub fn lite_table_columns(table: &str) -> Option<&'static [&'static str]> {
    LITE_SCHEMA_TABLES
        .iter()
        .find(|(name, _)| *name == table)
        .map(|(_, columns)| *columns)
}

/// Table name validation for diagnostics/adapters without touching SQLite.
pub fn is_known_lite_table(table: &str) -> bool {
    lite_table_columns(table).is_some()
}
