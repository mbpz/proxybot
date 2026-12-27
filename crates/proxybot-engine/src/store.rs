//! SQLite persistence: Lite-compatible schema/migrations, requests, HAR
//! export, WebSocket/TLS observability and the device registry connection.

use anyhow::Result;
use base64::Engine as _;
use proxybot_core::observability::{TlsHost, WsFrameRecord, WsHost};
use proxybot_core::{
    BodyView, ListFilter, PageCursor, RequestDetail, RequestPage, RequestSummary, SourceGroups,
    SourceSummary, MAX_BODY_BYTES, MAX_ROWS,
};
use rusqlite::{params, params_from_iter, types::Value, Connection, OptionalExtension};
use serde::Serialize;
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
pub struct Captured {
    pub ts_ms: i64,
    pub client_ip: Option<String>,
    pub source_type: String,
    pub peer_ip: Option<String>,
    pub device_id: Option<String>,
    pub connection_id: Option<String>,
    pub identity_source: String,
    pub confidence: String,
    pub scheme: String,
    pub method: String,
    pub host: String,
    pub path: String,
    pub status: Option<u16>,
    pub duration_ms: Option<u64>,
    pub app: Option<String>,
    pub app_source: Option<String>,
    pub req_headers: Vec<(String, String)>,
    pub req_body: Option<Vec<u8>>,
    pub req_truncated: bool,
    pub req_body_state: String,
    pub resp_headers: Vec<(String, String)>,
    pub resp_body: Option<Vec<u8>>,
    pub resp_truncated: bool,
    pub content_type: Option<String>,
    pub error: Option<String>,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize)]
pub struct HarExport {
    pub log: HarLog,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize)]
pub struct HarLog {
    pub version: String,
    pub creator: HarCreator,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    pub entries: Vec<HarEntry>,
    #[serde(rename = "_proxybot", skip_serializing_if = "Option::is_none")]
    pub proxybot: Option<HarMetadata>,
}

/// Export metadata attached to HAR logs and returned by `/api/har/summary`.
/// Row limits and stored-body truncation are reported separately so callers
/// can tell a capped export from bodies that were already truncated at capture.
#[derive(Debug, Clone, Serialize)]
pub struct HarMetadata {
    /// `all`, `filtered`, or `host` (exact host match).
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Matching retained records at the exported filter snapshot.
    pub total: i64,
    /// Records actually written to this HAR.
    pub exported: usize,
    /// Explicit row cap requested for this export; `None` means all matches.
    pub row_limit: Option<usize>,
    /// Local retention window (`MAX_ROWS`); older rows are no longer in SQLite.
    pub retention_max_rows: i64,
    pub body_truncation: HarBodyTruncation,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarBodyTruncation {
    /// Bodies larger than this were truncated when stored (capture time).
    pub storage_limit_bytes: usize,
    pub truncated_request_bodies: i64,
    pub truncated_response_bodies: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarEntryMeta {
    pub request_body_truncated: bool,
    pub response_body_truncated: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Serialize)]
pub struct HarCreator {
    pub name: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarEntry {
    #[serde(rename = "startedDateTime")]
    pub started_date_time: String,
    pub time: u64,
    pub request: HarRequest,
    pub response: HarResponse,

    #[serde(rename = "cache")]
    pub cache: serde_json::Value,

    #[serde(rename = "timings")]
    pub timings: HarTimings,

    #[serde(rename = "_proxybot")]
    pub proxybot: HarEntryMeta,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarRequest {
    pub method: String,
    pub url: String,

    #[serde(rename = "httpVersion")]
    pub http_version: String,

    pub headers: Vec<HarHeader>,

    #[serde(rename = "queryString")]
    pub query_string: Vec<HarHeader>,

    pub cookies: Vec<serde_json::Value>,

    #[serde(rename = "headersSize")]
    pub headers_size: i64,

    #[serde(rename = "bodySize")]
    pub body_size: i64,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub post_data: Option<HarPostData>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarResponse {
    pub status: i64,

    #[serde(rename = "statusText")]
    pub status_text: String,

    #[serde(rename = "httpVersion")]
    pub http_version: String,

    pub headers: Vec<HarHeader>,
    pub cookies: Vec<serde_json::Value>,
    pub content: HarContent,

    #[serde(rename = "redirectURL")]
    pub redirect_url: String,

    #[serde(rename = "headersSize")]
    pub headers_size: i64,

    #[serde(rename = "bodySize")]
    pub body_size: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarContent {
    pub size: i64,

    #[serde(rename = "mimeType")]
    pub mime_type: String,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,

    #[serde(skip_serializing_if = "Option::is_none")]
    pub encoding: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarPostData {
    #[serde(rename = "mimeType")]
    pub mime_type: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct HarTimings {
    pub send: i64,
    pub wait: u64,
    pub receive: i64,
}

fn escape_like(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// Build the SQLite WHERE clause from the shared core `ListFilter` contract.
/// Normalization comes from `proxybot_core::ListFilter`, keeping SQL and
/// SSE `ListFilter::matches` semantics in one place.
fn where_clause(filter: &ListFilter) -> (String, Vec<Value>) {
    let mut where_clauses = vec!["1 = 1".to_string()];
    let mut params: Vec<Value> = Vec::new();

    if let Some(q) = filter.q_value() {
        where_clauses.push(
            "(host LIKE ? ESCAPE '\\' OR path LIKE ? ESCAPE '\\' OR app LIKE ? ESCAPE '\\')".into(),
        );
        let pattern = format!("%{}%", escape_like(q));
        params.push(Value::Text(pattern.clone()));
        params.push(Value::Text(pattern.clone()));
        params.push(Value::Text(pattern));
    }
    if let Some(app) = filter.app_value() {
        where_clauses.push("app = ?".into());
        params.push(Value::Text(app.to_string()));
    }
    if let Some(method) = filter.method_value() {
        where_clauses.push("method = ?".into());
        params.push(Value::Text(method));
    }
    if let Some(class) = filter.status_class() {
        where_clauses.push("status IS NOT NULL AND status / 100 = ?".into());
        params.push(Value::Integer(class));
    }
    if let Some(client_ip) = filter.client_ip_value() {
        where_clauses.push("client_ip = ?".into());
        params.push(Value::Text(client_ip.to_string()));
    }
    if let Some(source_type) = filter.source_type_value() {
        where_clauses.push("source_type = ?".into());
        params.push(Value::Text(source_type.to_string()));
    }
    if let Some(host) = filter.host_value() {
        where_clauses.push("host = ?".into());
        params.push(Value::Text(host.to_string()));
    }
    if filter.unknown_only() {
        where_clauses.push(
            "source_type = 'gateway' AND client_ip IS NULL AND identity_source = 'unknown' AND confidence = 'unknown'"
                .into(),
        );
    }
    (where_clauses.join(" AND "), params)
}

const SUMMARY_COLUMNS: &str = "id, ts, client_ip, source_type, peer_ip, device_id, connection_id, identity_source, confidence, scheme, method, host, path, status, duration_ms, app, app_source, content_type, length(resp_body)";

/// Engine-owned additive metadata table. It is intentionally kept separate
/// from the four Lite baseline tables in `proxybot_core::LITE_SCHEMA_TABLES`
/// so MIN-46 column parity and `PRAGMA user_version = 0` remain unchanged.
pub const SCHEMA_METADATA_TABLE: &str = "proxybot_schema_meta";
/// Schema generation written/migrated by this engine.
pub const SCHEMA_GENERATION: u32 = 1;
/// Minimum reader generation required for the generated schema.
pub const SCHEMA_MIN_READER: u32 = 1;
/// Maximum writer generation allowed to write this schema generation without
/// first running an explicit forward migration.
pub const SCHEMA_MAX_WRITER: u32 = 1;

/// Negotiated schema identity stored in SQLite and published in discovery.
///
/// Compatibility policy for this engine generation:
/// - `user_version` must stay `0` (Lite's implicit additive baseline); any
///   other value is rejected before any write.
/// - A database `generation` newer than this binary is rejected before writes.
/// - A database `min_reader` newer than this binary is rejected before writes.
/// - `min_reader <= generation <= max_writer` is required; malformed/forged
///   metadata is rejected before writes.
/// - Older/unmarked Lite databases (no metadata table, `user_version = 0`) are
///   migrated forward transactionally to [`CURRENT_SCHEMA`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SchemaGeneration {
    pub generation: u32,
    pub min_reader: u32,
    pub max_writer: u32,
}

impl SchemaGeneration {
    pub fn validate(&self) -> std::result::Result<(), String> {
        if self.generation == 0 {
            return Err("generation must be positive".into());
        }
        if self.min_reader == 0 {
            return Err("min_reader must be positive".into());
        }
        if self.min_reader > self.generation {
            return Err(format!(
                "min_reader {} exceeds generation {}",
                self.min_reader, self.generation
            ));
        }
        if self.max_writer < self.generation {
            return Err(format!(
                "max_writer {} is below generation {}",
                self.max_writer, self.generation
            ));
        }
        Ok(())
    }
}

pub const CURRENT_SCHEMA: SchemaGeneration = SchemaGeneration {
    generation: SCHEMA_GENERATION,
    min_reader: SCHEMA_MIN_READER,
    max_writer: SCHEMA_MAX_WRITER,
};

/// Typed schema negotiation/migration failures. All compatibility checks
/// happen read-only before any DDL/PRAGMA write; migration failures roll back
/// the transaction and preserve existing data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SchemaError {
    UnsupportedUserVersion {
        found: i64,
    },
    NewerSchema {
        found: u32,
        supported: u32,
        min_reader: u32,
    },
    ReaderTooOld {
        required: u32,
        supported: u32,
    },
    WriterNotPermitted {
        db_generation: u32,
        max_writer: u32,
        writer: u32,
    },
    InvalidMetadata {
        reason: String,
    },
    MigrationFailed {
        reason: String,
    },
}

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnsupportedUserVersion { found } => write!(
                f,
                "unsupported SQLite user_version {found} (this Lite engine expects user_version 0 with proxybot_schema_meta negotiation)"
            ),
            Self::NewerSchema {
                found,
                supported,
                min_reader,
            } => write!(
                f,
                "database schema generation {found} (min_reader {min_reader}) is newer than supported generation {supported}; refusing before any write"
            ),
            Self::ReaderTooOld { required, supported } => write!(
                f,
                "database requires schema reader generation {required}, but this binary supports generation {supported}; refusing before any write"
            ),
            Self::WriterNotPermitted {
                db_generation,
                max_writer,
                writer,
            } => write!(
                f,
                "database schema generation {db_generation} permits writers up to max_writer {max_writer}, not writer generation {writer}; refusing before any write"
            ),
            Self::InvalidMetadata { reason } => {
                write!(f, "invalid schema metadata: {reason}")
            }
            Self::MigrationFailed { reason } => {
                write!(
                    f,
                    "schema migration failed and was rolled back; existing data preserved: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for SchemaError {}

const CORE_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS requests (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    ts            INTEGER NOT NULL,
    client_ip     TEXT,
    source_type   TEXT NOT NULL DEFAULT 'local_proxy',
    peer_ip       TEXT,
    device_id     TEXT,
    connection_id TEXT,
    identity_source TEXT NOT NULL DEFAULT 'unknown',
    confidence    TEXT NOT NULL DEFAULT 'unknown',
    scheme        TEXT NOT NULL,
    method        TEXT NOT NULL,
    host          TEXT NOT NULL,
    path          TEXT NOT NULL,
    status        INTEGER,
    duration_ms   INTEGER,
    app           TEXT,
    app_source    TEXT,
    req_headers   TEXT NOT NULL,
    req_body      BLOB,
    req_truncated INTEGER NOT NULL DEFAULT 0,
    req_body_state TEXT NOT NULL DEFAULT 'unknown',
    resp_headers  TEXT NOT NULL,
    resp_body     BLOB,
    resp_truncated INTEGER NOT NULL DEFAULT 0,
    content_type  TEXT,
    error         TEXT
);
CREATE INDEX IF NOT EXISTS idx_requests_ts ON requests(ts DESC);
CREATE INDEX IF NOT EXISTS idx_requests_host ON requests(host);
CREATE INDEX IF NOT EXISTS idx_requests_app ON requests(app);
CREATE INDEX IF NOT EXISTS idx_requests_client_ip ON requests(client_ip);
CREATE TABLE IF NOT EXISTS ws_frames (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    ts          INTEGER NOT NULL,
    host        TEXT NOT NULL,
    client_ip   TEXT,
    direction   TEXT NOT NULL,
    opcode      INTEGER NOT NULL,
    size        INTEGER NOT NULL,
    encoding    TEXT NOT NULL,
    payload     TEXT,
    truncated   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_ws_host_ts ON ws_frames(host, ts DESC);
CREATE TABLE IF NOT EXISTS tls_attempts (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    ts          INTEGER NOT NULL,
    host        TEXT NOT NULL,
    client_ip   TEXT,
    passthrough INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_tls_host_ts ON tls_attempts(host, ts DESC);
"#;

const REQUESTS_ADDITIVE_COLUMNS: &[&str] = &[
    "source_type TEXT NOT NULL DEFAULT 'local_proxy'",
    "peer_ip TEXT",
    "device_id TEXT",
    "connection_id TEXT",
    "identity_source TEXT NOT NULL DEFAULT 'unknown'",
    "confidence TEXT NOT NULL DEFAULT 'unknown'",
    "req_body_state TEXT NOT NULL DEFAULT 'unknown'",
];

const SCHEMA_METADATA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS proxybot_schema_meta (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    generation INTEGER NOT NULL,
    min_reader INTEGER NOT NULL,
    max_writer INTEGER NOT NULL
);
"#;

fn invalid_metadata(reason: impl Into<String>) -> SchemaError {
    SchemaError::InvalidMetadata {
        reason: reason.into(),
    }
}

fn read_schema_metadata(
    conn: &Connection,
) -> std::result::Result<Option<SchemaGeneration>, SchemaError> {
    let exists: i64 = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            params![SCHEMA_METADATA_TABLE],
            |row| row.get(0),
        )
        .map_err(|error| invalid_metadata(format!("inspect schema metadata table: {error}")))?;
    if exists == 0 {
        return Ok(None);
    }
    let mut stmt = conn
        .prepare(&format!("PRAGMA table_info({SCHEMA_METADATA_TABLE})"))
        .map_err(|error| invalid_metadata(format!("read schema metadata columns: {error}")))?;
    let columns: Vec<String> = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|error| invalid_metadata(format!("read schema metadata columns: {error}")))?
        .map(|row| {
            row.map_err(|error| invalid_metadata(format!("read schema metadata columns: {error}")))
        })
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let expected = ["id", "generation", "min_reader", "max_writer"];
    if columns.iter().map(String::as_str).collect::<Vec<_>>() != expected {
        return Err(invalid_metadata(format!(
            "unexpected {SCHEMA_METADATA_TABLE} columns {columns:?}"
        )));
    }
    let rows: Vec<(i64, i64, i64, i64)> = conn
        .prepare(&format!(
            "SELECT id, generation, min_reader, max_writer FROM {SCHEMA_METADATA_TABLE}"
        ))
        .map_err(|error| invalid_metadata(format!("prepare schema metadata query: {error}")))?
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .map_err(|error| invalid_metadata(format!("query schema metadata: {error}")))?
        .map(|row| row.map_err(|error| invalid_metadata(format!("query schema metadata: {error}"))))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if rows.len() != 1 {
        return Err(invalid_metadata(format!(
            "expected exactly one schema metadata row, found {}",
            rows.len()
        )));
    }
    let (id, generation, min_reader, max_writer) = rows[0];
    if id != 1 {
        return Err(invalid_metadata(format!(
            "schema metadata row id must be 1, found {id}"
        )));
    }
    let to_u32 = |value: i64, field: &str| -> std::result::Result<u32, SchemaError> {
        u32::try_from(value)
            .map_err(|_| invalid_metadata(format!("{field} {value} is not a non-negative u32")))
    };
    Ok(Some(SchemaGeneration {
        generation: to_u32(generation, "generation")?,
        min_reader: to_u32(min_reader, "min_reader")?,
        max_writer: to_u32(max_writer, "max_writer")?,
    }))
}

fn check_schema_compatibility(
    metadata: Option<SchemaGeneration>,
    user_version: i64,
) -> std::result::Result<(), SchemaError> {
    if user_version != 0 {
        return Err(SchemaError::UnsupportedUserVersion {
            found: user_version,
        });
    }
    let Some(metadata) = metadata else {
        return Ok(());
    };
    if metadata.generation == SCHEMA_GENERATION && SCHEMA_GENERATION > metadata.max_writer {
        return Err(SchemaError::WriterNotPermitted {
            db_generation: metadata.generation,
            max_writer: metadata.max_writer,
            writer: SCHEMA_GENERATION,
        });
    }
    metadata.validate().map_err(invalid_metadata)?;
    if metadata.min_reader > SCHEMA_GENERATION {
        return Err(SchemaError::ReaderTooOld {
            required: metadata.min_reader,
            supported: SCHEMA_GENERATION,
        });
    }
    if metadata.generation > SCHEMA_MAX_WRITER {
        return Err(SchemaError::NewerSchema {
            found: metadata.generation,
            supported: SCHEMA_MAX_WRITER,
            min_reader: metadata.min_reader,
        });
    }
    Ok(())
}

fn verify_current_schema(conn: &Connection) -> std::result::Result<(), SchemaError> {
    for (table, expected_columns) in proxybot_core::LITE_SCHEMA_TABLES {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .map_err(|error| invalid_metadata(format!("inspect {table}: {error}")))?;
        let columns: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(1))
            .map_err(|error| invalid_metadata(format!("inspect {table}: {error}")))?
            .map(|row| row.map_err(|error| invalid_metadata(format!("inspect {table}: {error}"))))
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let mut actual_sorted = columns.clone();
        actual_sorted.sort();
        let mut expected_sorted: Vec<String> = expected_columns
            .iter()
            .map(|column| (*column).to_string())
            .collect();
        expected_sorted.sort();
        if actual_sorted != expected_sorted {
            return Err(invalid_metadata(format!(
                "schema drift in {table}: found columns {columns:?}"
            )));
        }
    }
    Ok(())
}

fn migrate_schema_transaction(
    conn: &mut Connection,
) -> std::result::Result<SchemaGeneration, SchemaError> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|error| SchemaError::MigrationFailed {
            reason: format!("begin immediate migration transaction: {error}"),
        })?;
    let migration = (|| -> std::result::Result<(), String> {
        tx.execute_batch(CORE_SCHEMA_SQL)
            .map_err(|error| format!("create core tables/indexes: {error}"))?;
        let existing: Vec<String> = {
            let mut stmt = tx
                .prepare("PRAGMA table_info(requests)")
                .map_err(|error| format!("inspect requests columns: {error}"))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|error| format!("inspect requests columns: {error}"))?;
            rows.filter_map(|row| row.ok()).collect()
        };
        for column in REQUESTS_ADDITIVE_COLUMNS {
            let name = column.split_whitespace().next().unwrap_or("");
            if !existing.iter().any(|existing| existing == name) {
                tx.execute(&format!("ALTER TABLE requests ADD COLUMN {column}"), [])
                    .map_err(|error| format!("add requests column {name}: {error}"))?;
            }
        }
        tx.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_requests_source ON requests(source_type);
             CREATE INDEX IF NOT EXISTS idx_requests_identity ON requests(source_type, client_ip, identity_source, confidence);",
        )
        .map_err(|error| format!("create provenance indexes: {error}"))?;
        crate::device_registry::migrate(&tx)
            .map_err(|error| format!("migrate device registry tables: {error:#}"))?;
        tx.execute_batch(SCHEMA_METADATA_SQL)
            .map_err(|error| format!("create schema metadata table: {error}"))?;
        tx.execute(
            &format!(
                "INSERT INTO {SCHEMA_METADATA_TABLE} (id, generation, min_reader, max_writer)
                 VALUES (1, ?1, ?2, ?3)
                 ON CONFLICT(id) DO UPDATE SET
                    generation = excluded.generation,
                    min_reader = excluded.min_reader,
                    max_writer = excluded.max_writer"
            ),
            params![
                i64::from(CURRENT_SCHEMA.generation),
                i64::from(CURRENT_SCHEMA.min_reader),
                i64::from(CURRENT_SCHEMA.max_writer),
            ],
        )
        .map_err(|error| format!("record schema metadata: {error}"))?;
        Ok(())
    })();
    if let Err(reason) = migration {
        let reason = match tx.rollback() {
            Ok(()) => reason,
            Err(error) => format!("{reason}; rollback failed: {error}"),
        };
        return Err(SchemaError::MigrationFailed { reason });
    }
    tx.commit().map_err(|error| SchemaError::MigrationFailed {
        reason: format!("commit migration transaction: {error}"),
    })?;
    Ok(CURRENT_SCHEMA)
}

#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
    app_version: String,
    schema: SchemaGeneration,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        Self::open_with_version(path, env!("CARGO_PKG_VERSION"))
    }

    /// Open (or migrate) the Lite-compatible SQLite database. `app_version` is
    /// used only for HAR creator metadata so the Lite adapter keeps its binary
    /// package version in exports.
    ///
    /// This legacy entry point still enforces schema negotiation (newer or
    /// malformed schemas are rejected before any write) but does not require a
    /// caller-held profile lease. Production profile runtimes use
    /// [`Self::open_with_profile`] after acquiring [`crate::ProfileLease`] and
    /// before CA/listener work.
    pub fn open_with_version(path: &Path, app_version: &str) -> Result<Self> {
        Self::open_with_schema_policy(path, app_version, None).map_err(anyhow::Error::new)
    }

    /// Open/migrate a profile database while proving the caller holds the
    /// active profile lease covering the database directory.
    pub fn open_with_profile(
        path: &Path,
        app_version: &str,
        lease: &crate::ProfileLease,
    ) -> std::result::Result<Self, crate::ProfileError> {
        Self::open_with_schema_policy(path, app_version, Some(lease))
    }

    pub(crate) fn open_with_schema_policy(
        path: &Path,
        app_version: &str,
        lease: Option<&crate::ProfileLease>,
    ) -> std::result::Result<Self, crate::ProfileError> {
        if let Some(lease) = lease {
            lease.ensure_covers_file(path)?;
        }
        if let Some(parent) = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
        {
            std::fs::create_dir_all(parent).map_err(|error| {
                crate::ProfileError::io(Some(parent), "create database directory", error)
            })?;
        }
        let mut conn = Connection::open(path).map_err(|error| {
            crate::ProfileError::io(Some(path), "open SQLite history database", error)
        })?;
        let user_version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(|error| {
                crate::ProfileError::Schema(SchemaError::InvalidMetadata {
                    reason: format!("read PRAGMA user_version: {error}"),
                })
            })?;
        let metadata = read_schema_metadata(&conn)?;
        check_schema_compatibility(metadata, user_version)?;
        let schema = match metadata {
            Some(metadata) if metadata.generation == SCHEMA_GENERATION => {
                verify_current_schema(&conn)?;
                metadata
            }
            _ => migrate_schema_transaction(&mut conn)?,
        };
        conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")
            .map_err(|error| {
                crate::ProfileError::io(Some(path), "configure SQLite journal mode", error)
            })?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            app_version: app_version.to_string(),
            schema,
        })
    }

    /// Negotiated schema generation recorded for this database.
    pub fn schema_generation(&self) -> SchemaGeneration {
        self.schema
    }

    /// Shared SQLite connection view for the MIN-21 device registry.
    pub(crate) fn device_registry(&self) -> crate::device_registry::DeviceRegistry {
        crate::device_registry::DeviceRegistry::new(self.conn.clone())
    }

    pub fn insert(&self, captured: &Captured) -> Result<RequestSummary> {
        let req_headers =
            serde_json::to_string(&captured.req_headers).unwrap_or_else(|_| "[]".into());
        let resp_headers =
            serde_json::to_string(&captured.resp_headers).unwrap_or_else(|_| "[]".into());
        let conn = self.conn.lock().expect("store mutex poisoned");
        conn.execute(
            r#"INSERT INTO requests
               (ts, client_ip, source_type, peer_ip, device_id, connection_id,
                identity_source, confidence,
                scheme, method, host, path, status, duration_ms, app, app_source,
                req_headers, req_body, req_truncated, resp_headers, resp_body, resp_truncated,
                req_body_state, content_type, error)
               VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)"#,
            params![
                captured.ts_ms,
                captured.client_ip,
                captured.source_type,
                captured.peer_ip,
                captured.device_id,
                captured.connection_id,
                captured.identity_source,
                captured.confidence,
                captured.scheme,
                captured.method,
                captured.host,
                captured.path,
                captured.status.map(i64::from),
                captured.duration_ms.map(|value| value as i64),
                captured.app,
                captured.app_source,
                req_headers,
                captured.req_body.as_deref(),
                i64::from(captured.req_truncated),
                resp_headers,
                captured.resp_body.as_deref(),
                i64::from(captured.resp_truncated),
                captured.req_body_state,
                captured.content_type,
                captured.error,
            ],
        )?;
        let id = conn.last_insert_rowid();
        conn.execute(
            "DELETE FROM requests WHERE id NOT IN (SELECT id FROM requests ORDER BY id DESC LIMIT ?1)",
            params![MAX_ROWS],
        )?;
        Ok(RequestSummary {
            id,
            ts: captured.ts_ms,
            client_ip: captured.client_ip.clone(),
            source_type: captured.source_type.clone(),
            peer_ip: captured.peer_ip.clone(),
            device_id: captured.device_id.clone(),
            connection_id: captured.connection_id.clone(),
            identity_source: captured.identity_source.clone(),
            confidence: captured.confidence.clone(),
            scheme: captured.scheme.clone(),
            method: captured.method.clone(),
            host: captured.host.clone(),
            path: captured.path.clone(),
            status: captured.status,
            duration_ms: captured.duration_ms,
            app: captured.app.clone(),
            app_source: captured.app_source.clone(),
            content_type: captured.content_type.clone(),
            resp_size: captured.resp_body.as_ref().map(Vec::len),
        })
    }

    pub fn sources(&self) -> Result<SourceGroups> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        let mut stmt = conn.prepare(
            r#"SELECT client_ip, source_type, identity_source, confidence,
                      COUNT(*), MAX(ts), device_id
               FROM requests
               WHERE client_ip IS NOT NULL
               GROUP BY client_ip, source_type, identity_source, confidence, device_id
               ORDER BY MAX(ts) DESC"#,
        )?;
        let sources = stmt
            .query_map([], |row| {
                Ok(SourceSummary {
                    client_ip: row.get(0)?,
                    source_type: row.get(1)?,
                    identity_source: row.get(2)?,
                    confidence: row.get(3)?,
                    device_id: row.get(6)?,
                    count: row.get(4)?,
                    last_ts: row.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let unknown_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM requests WHERE source_type = 'gateway' AND client_ip IS NULL AND identity_source = 'unknown' AND confidence = 'unknown'",
            [],
            |row| row.get(0),
        )?;
        Ok(SourceGroups {
            sources,
            unknown_count,
        })
    }

    #[allow(dead_code)]
    pub fn list(&self, filter: &ListFilter) -> Result<Vec<RequestSummary>> {
        Ok(self.list_page(filter, 200, None)?.items)
    }

    pub fn list_page(
        &self,
        filter: &ListFilter,
        limit: usize,
        cursor: Option<PageCursor>,
    ) -> Result<RequestPage> {
        let limit = limit.clamp(1, 1000) as i64;
        let conn = self.conn.lock().expect("store mutex poisoned");
        let (where_sql, params) = where_clause(filter);
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM requests WHERE {where_sql}"),
            params_from_iter(params.iter()),
            |row| row.get(0),
        )?;

        let mut page_where = where_sql;
        let mut page_params = params;
        if let Some(cursor) = cursor {
            page_where.push_str(" AND (ts < ? OR (ts = ? AND id < ?))");
            page_params.push(Value::Integer(cursor.ts));
            page_params.push(Value::Integer(cursor.ts));
            page_params.push(Value::Integer(cursor.id));
        }
        page_params.push(Value::Integer(limit + 1));
        let sql = format!(
            "SELECT {SUMMARY_COLUMNS} FROM requests WHERE {page_where} ORDER BY ts DESC, id DESC LIMIT ?"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(page_params.iter()), map_summary)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        let has_more = items.len() as i64 > limit;
        if has_more {
            items.truncate(limit as usize);
        }
        let next_cursor = if has_more {
            items.last().map(|row| {
                PageCursor {
                    ts: row.ts,
                    id: row.id,
                }
                .encode()
            })
        } else {
            None
        };
        Ok(RequestPage {
            items,
            next_cursor,
            total,
        })
    }

    pub fn detail(&self, id: i64) -> Result<Option<RequestDetail>> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        let sql = format!("SELECT {DETAIL_COLUMNS} FROM requests WHERE id = ?1");
        let row = conn.query_row(&sql, params![id], map_detail).optional()?;
        Ok(row)
    }

    pub fn clear(&self) -> Result<()> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        conn.execute("DELETE FROM requests", [])?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn har(&self, filter: &ListFilter) -> Result<HarExport> {
        let stats = self.har_stats(filter)?;
        let mut entries = Vec::new();
        let exported = self.for_each_har_detail(filter, None, |detail| {
            entries.push(entry_from_detail(detail));
            Ok(())
        })?;
        let metadata = har_metadata(filter, stats, None, exported);
        Ok(HarExport {
            log: HarLog {
                version: "1.2".into(),
                creator: HarCreator {
                    name: "ProxyBot".into(),
                    version: self.app_version.clone(),
                },
                comment: Some(har_comment(&metadata)),
                entries,
                proxybot: Some(metadata),
            },
        })
    }

    pub fn har_summary(&self, filter: &ListFilter, limit: Option<usize>) -> Result<HarMetadata> {
        let stats = self.har_stats(filter)?;
        let exported = limit
            .map(|limit| limit.min(stats.total.max(0) as usize))
            .unwrap_or(stats.total.max(0) as usize);
        Ok(har_metadata(filter, stats, limit, exported))
    }

    /// Stream every matching retained record into `writer` in bounded batches.
    /// Entries are serialized directly instead of building one large HAR value
    /// in memory; only one small SQLite batch is held at a time.
    pub fn write_har<W: Write + ?Sized>(
        &self,
        filter: &ListFilter,
        limit: Option<usize>,
        writer: &mut W,
    ) -> Result<HarMetadata> {
        let stats = self.har_stats(filter)?;
        writer.write_all(
            b"{\"log\":{\"version\":\"1.2\",\"creator\":{\"name\":\"ProxyBot\",\"version\":",
        )?;
        serde_json::to_writer(&mut *writer, &self.app_version)?;
        writer.write_all(b"},\"entries\":[")?;
        let mut exported = 0usize;
        self.for_each_har_detail(filter, limit, |detail| {
            if exported > 0 {
                writer.write_all(b",")?;
            }
            serde_json::to_writer(&mut *writer, &entry_from_detail(detail))?;
            exported += 1;
            Ok(())
        })?;
        let metadata = har_metadata(filter, stats, limit, exported);
        writer.write_all(b"],\"comment\":")?;
        serde_json::to_writer(&mut *writer, &har_comment(&metadata))?;
        writer.write_all(b",\"_proxybot\":")?;
        serde_json::to_writer(&mut *writer, &metadata)?;
        writer.write_all(b"}}")?;
        writer.flush()?;
        Ok(metadata)
    }

    fn har_stats(&self, filter: &ListFilter) -> Result<HarStats> {
        let (where_sql, params) = where_clause(filter);
        let sql = format!(
            "SELECT COUNT(*),
                    COALESCE(SUM(CASE WHEN req_truncated != 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN resp_truncated != 0 THEN 1 ELSE 0 END), 0)
             FROM requests WHERE {where_sql}"
        );
        let conn = self.conn.lock().expect("store mutex poisoned");
        conn.query_row(&sql, params_from_iter(params.iter()), |row| {
            Ok(HarStats {
                total: row.get(0)?,
                req_truncated: row.get(1)?,
                resp_truncated: row.get(2)?,
            })
        })
        .map_err(Into::into)
    }

    fn for_each_har_detail<F>(
        &self,
        filter: &ListFilter,
        limit: Option<usize>,
        mut callback: F,
    ) -> Result<usize>
    where
        F: FnMut(&RequestDetail) -> Result<()>,
    {
        let max_entries = limit.unwrap_or(usize::MAX);
        let mut exported = 0usize;
        let mut cursor: Option<PageCursor> = None;
        while exported < max_entries {
            let remaining = max_entries - exported;
            let batch_size = remaining.min(HAR_BATCH_SIZE);
            let batch = self.har_detail_batch(filter, cursor, batch_size)?;
            if batch.is_empty() {
                break;
            }
            let batch_len = batch.len();
            for detail in &batch {
                if exported >= max_entries {
                    break;
                }
                callback(detail)?;
                exported += 1;
                cursor = Some(PageCursor {
                    ts: detail.summary.ts,
                    id: detail.summary.id,
                });
            }
            if batch_len < batch_size {
                break;
            }
        }
        Ok(exported)
    }

    fn har_detail_batch(
        &self,
        filter: &ListFilter,
        cursor: Option<PageCursor>,
        limit: usize,
    ) -> Result<Vec<RequestDetail>> {
        let (mut where_sql, mut params) = where_clause(filter);
        if let Some(cursor) = cursor {
            where_sql.push_str(" AND (ts < ? OR (ts = ? AND id < ?))");
            params.push(Value::Integer(cursor.ts));
            params.push(Value::Integer(cursor.ts));
            params.push(Value::Integer(cursor.id));
        }
        params.push(Value::Integer(limit as i64));
        let sql = format!(
            "SELECT {DETAIL_COLUMNS} FROM requests WHERE {where_sql} ORDER BY ts DESC, id DESC LIMIT ?"
        );
        let conn = self.conn.lock().expect("store mutex poisoned");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(params.iter()), map_detail)?;
        let mut result = Vec::with_capacity(limit);
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }
}

const HAR_BATCH_SIZE: usize = 100;

struct HarStats {
    total: i64,
    req_truncated: i64,
    resp_truncated: i64,
}

fn har_metadata(
    filter: &ListFilter,
    stats: HarStats,
    row_limit: Option<usize>,
    exported: usize,
) -> HarMetadata {
    let host = filter.host_value().map(str::to_string);
    let only_host = if host.is_some() {
        let mut rest = filter.clone();
        rest.host = None;
        rest.is_empty()
    } else {
        false
    };
    let scope = if only_host {
        "host"
    } else if !filter.is_empty() {
        "filtered"
    } else {
        "all"
    };
    HarMetadata {
        scope: scope.into(),
        host,
        total: stats.total,
        exported,
        row_limit,
        retention_max_rows: MAX_ROWS,
        body_truncation: HarBodyTruncation {
            storage_limit_bytes: MAX_BODY_BYTES,
            truncated_request_bodies: stats.req_truncated,
            truncated_response_bodies: stats.resp_truncated,
        },
    }
}

fn har_comment(metadata: &HarMetadata) -> String {
    let scope = match metadata.scope.as_str() {
        "all" => "all retained requests".to_string(),
        "host" => format!(
            "all retained requests for exact host {}",
            metadata.host.as_deref().unwrap_or("")
        ),
        _ => "all retained requests matching the active filters".to_string(),
    };
    let row_limit = metadata
        .row_limit
        .map(|limit| limit.to_string())
        .unwrap_or_else(|| "none".to_string());
    format!(
        "{scope}; exported {} of {} matching retained request(s); row limit: {row_limit}; stored body truncation at capture ({} bytes cap): {} request, {} response bodies",
        metadata.exported,
        metadata.total,
        metadata.body_truncation.storage_limit_bytes,
        metadata.body_truncation.truncated_request_bodies,
        metadata.body_truncation.truncated_response_bodies
    )
}

const DETAIL_COLUMNS: &str = "id, ts, client_ip, source_type, peer_ip, device_id, connection_id, identity_source, confidence, scheme, method, host, path, status, duration_ms, app, app_source, content_type, length(resp_body), req_headers, req_body, req_truncated, resp_headers, resp_body, resp_truncated, error, req_body_state";

fn map_detail(row: &rusqlite::Row<'_>) -> rusqlite::Result<RequestDetail> {
    let summary = RequestSummary {
        id: row.get(0)?,
        ts: row.get(1)?,
        client_ip: row.get(2)?,
        source_type: row.get(3)?,
        peer_ip: row.get(4)?,
        device_id: row.get(5)?,
        connection_id: row.get(6)?,
        identity_source: row.get(7)?,
        confidence: row.get(8)?,
        scheme: row.get(9)?,
        method: row.get(10)?,
        host: row.get(11)?,
        path: row.get(12)?,
        status: row.get::<_, Option<i64>>(13)?.map(|v| v as u16),
        duration_ms: row.get::<_, Option<i64>>(14)?.map(|v| v as u64),
        app: row.get(15)?,
        app_source: row.get(16)?,
        content_type: row.get(17)?,
        resp_size: row.get::<_, Option<i64>>(18)?.map(|v| v as usize),
    };
    let req_headers: String = row.get(19)?;
    let req_body: Option<Vec<u8>> = row.get(20)?;
    let req_truncated: i64 = row.get(21)?;
    let resp_headers: String = row.get(22)?;
    let resp_body: Option<Vec<u8>> = row.get(23)?;
    let resp_truncated: i64 = row.get(24)?;
    let error: Option<String> = row.get(25)?;
    let raw_req_body_state: String = row.get(26)?;
    let req_headers: Vec<(String, String)> = serde_json::from_str(&req_headers).unwrap_or_default();
    let resp_headers: Vec<(String, String)> =
        serde_json::from_str(&resp_headers).unwrap_or_default();
    let mut req_body = req_body.map(|bytes| body_view(&bytes, req_truncated != 0));
    let mut resp_body = resp_body.map(|bytes| body_view(&bytes, resp_truncated != 0));
    if let Some(body) = req_body.as_mut() {
        body.note = body_note(true, &summary.path, &req_headers, &resp_headers, body);
    }
    if let Some(body) = resp_body.as_mut() {
        body.note = body_note(false, &summary.path, &req_headers, &resp_headers, body);
    }
    let req_body_state =
        normalize_req_body_state(&raw_req_body_state, req_body.as_ref(), req_truncated != 0)
            .to_string();
    Ok(RequestDetail {
        summary,
        req_headers,
        req_body,
        req_body_state,
        resp_headers,
        resp_body,
        error,
    })
}

fn map_summary(row: &rusqlite::Row<'_>) -> rusqlite::Result<RequestSummary> {
    Ok(RequestSummary {
        id: row.get(0)?,
        ts: row.get(1)?,
        client_ip: row.get(2)?,
        source_type: row.get(3)?,
        peer_ip: row.get(4)?,
        device_id: row.get(5)?,
        connection_id: row.get(6)?,
        identity_source: row.get(7)?,
        confidence: row.get(8)?,
        scheme: row.get(9)?,
        method: row.get(10)?,
        host: row.get(11)?,
        path: row.get(12)?,
        status: row.get::<_, Option<i64>>(13)?.map(|v| v as u16),
        duration_ms: row.get::<_, Option<i64>>(14)?.map(|v| v as u64),
        app: row.get(15)?,
        app_source: row.get(16)?,
        content_type: row.get(17)?,
        resp_size: row.get::<_, Option<i64>>(18)?.map(|v| v as usize),
    })
}

fn body_view(bytes: &[u8], truncated: bool) -> BodyView {
    match std::str::from_utf8(bytes) {
        Ok(text) if is_mostly_text(text) => BodyView {
            encoding: "utf8".into(),
            text: text.to_string(),
            size: bytes.len(),
            truncated,
            note: None,
            preview_hex: None,
        },
        _ => BodyView {
            encoding: "base64".into(),
            text: base64::engine::general_purpose::STANDARD.encode(bytes),
            size: bytes.len(),
            truncated,
            note: None,
            preview_hex: Some(hex_preview(bytes, 128)),
        },
    }
}

fn normalize_req_body_state(raw: &str, body: Option<&BodyView>, truncated: bool) -> &'static str {
    match raw {
        "none" if body.is_none() => "none",
        "complete" if body.is_some() && !truncated => "complete",
        "truncated" if body.is_some() => "truncated",
        "unavailable" if body.is_none() => "unavailable",
        _ => match (body, truncated) {
            // Older rows predate the explicit state column; captured bytes can
            // still prove completeness, but a missing body stays unknown.
            (Some(_), false) => "complete",
            (Some(_), true) => "truncated",
            _ => "unknown",
        },
    }
}

fn hex_preview(bytes: &[u8], cap: usize) -> String {
    let mut out = String::new();
    for (index, byte) in bytes.iter().take(cap).enumerate() {
        if index % 16 == 0 {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&format!("{index:08x}  "));
        }
        out.push_str(&format!("{byte:02x} "));
    }
    if bytes.len() > cap {
        out.push('…');
    }
    out
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

fn body_note(
    is_request: bool,
    path: &str,
    req_headers: &[(String, String)],
    resp_headers: &[(String, String)],
    body: &BodyView,
) -> Option<String> {
    let upgrade = header_value(req_headers, "upgrade")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if path.to_ascii_lowercase().contains("/mmtls") || upgrade.contains("mmtls") {
        return Some(
            "WeChat MMTLS: application-layer encrypted frame. TLS interception cannot decrypt it \
             (no HTTP body). Use this only as binary/protocol evidence."
                .into(),
        );
    }
    if header_value(req_headers, "x-tt-").is_some()
        || req_headers
            .iter()
            .any(|(key, _)| key.to_ascii_lowercase().starts_with("x-tt-"))
    {
        return Some(
            "ByteDance/TTNet binary frame (application-layer protocol; may be encrypted).".into(),
        );
    }
    if let Some(decoded_from) = header_value(
        if is_request {
            req_headers
        } else {
            resp_headers
        },
        "x-proxybot-decoded-from",
    ) {
        return Some(format!(
            "Body decoded from {} before storage; content above is plaintext.",
            decoded_from
        ));
    }
    let encoding = header_value(
        if is_request {
            req_headers
        } else {
            resp_headers
        },
        "content-encoding",
    )
    .unwrap_or_default()
    .to_ascii_lowercase();
    if !encoding.is_empty() && encoding != "identity" {
        return Some(format!(
            "Body is still {encoding}-encoded (decode failed or unsupported).",
        ));
    }
    if body.encoding == "base64" {
        return Some("Binary body (application/octet-stream or unknown format).".into());
    }
    None
}

fn is_mostly_text(text: &str) -> bool {
    let control = text
        .chars()
        .filter(|c| c.is_control() && *c != '\n' && *c != '\r' && *c != '\t')
        .count();
    control * 20 <= text.chars().count().max(1)
}

fn entry_from_detail(detail: &RequestDetail) -> HarEntry {
    let summary = &detail.summary;
    let url = format!(
        "{}://{}{}",
        summary.scheme,
        summary.host,
        if summary.path.is_empty() {
            "/"
        } else {
            summary.path.as_str()
        }
    );
    let mime_type = summary
        .content_type
        .clone()
        .unwrap_or_else(|| "application/octet-stream".into());

    HarEntry {
        started_date_time: crate::clock::rfc3339_millis_from_ms(summary.ts),
        time: summary.duration_ms.unwrap_or(0),
        request: HarRequest {
            method: summary.method.clone(),
            url,
            http_version: "HTTP/1.1".into(),
            headers: detail
                .req_headers
                .iter()
                .map(|(name, value)| HarHeader {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect(),
            query_string: Vec::new(),
            cookies: Vec::new(),
            headers_size: -1,
            body_size: detail.req_body.as_ref().map(|b| b.size as i64).unwrap_or(0),
            post_data: detail.req_body.as_ref().map(|body| HarPostData {
                mime_type: mime_type.clone(),
                text: body.text.clone(),
            }),
        },
        response: HarResponse {
            status: summary.status.unwrap_or(0) as i64,
            status_text: String::new(),
            http_version: "HTTP/1.1".into(),
            headers: detail
                .resp_headers
                .iter()
                .map(|(name, value)| HarHeader {
                    name: name.clone(),
                    value: value.clone(),
                })
                .collect(),
            cookies: Vec::new(),
            content: HarContent {
                size: detail
                    .resp_body
                    .as_ref()
                    .map(|body| body.size as i64)
                    .unwrap_or(0),
                mime_type,
                text: detail.resp_body.as_ref().map(|body| body.text.clone()),
                encoding: detail
                    .resp_body
                    .as_ref()
                    .filter(|body| body.encoding == "base64")
                    .map(|_| "base64".to_string()),
            },
            redirect_url: String::new(),
            headers_size: -1,
            body_size: detail
                .resp_body
                .as_ref()
                .map(|body| body.size as i64)
                .unwrap_or(0),
        },
        cache: serde_json::json!({}),
        timings: HarTimings {
            send: 0,
            wait: summary.duration_ms.unwrap_or(0),
            receive: 0,
        },
        proxybot: HarEntryMeta {
            request_body_truncated: detail
                .req_body
                .as_ref()
                .map(|body| body.truncated)
                .unwrap_or(false),
            response_body_truncated: detail
                .resp_body
                .as_ref()
                .map(|body| body.truncated)
                .unwrap_or(false),
        },
    }
}

#[derive(Debug, Clone)]
pub struct WsFrameInput {
    pub ts_ms: i64,
    pub host: String,
    pub client_ip: Option<String>,
    pub direction: String,
    pub opcode: u8,
    pub size: usize,
    pub encoding: String,
    pub payload: String,
    pub truncated: bool,
}

impl Store {
    pub fn insert_ws_frame(&self, frame: &WsFrameInput) -> Result<()> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        conn.execute(
            "INSERT INTO ws_frames (ts, host, client_ip, direction, opcode, size, encoding, payload, truncated)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                frame.ts_ms,
                frame.host,
                frame.client_ip,
                frame.direction,
                i64::from(frame.opcode),
                frame.size as i64,
                frame.encoding,
                frame.payload,
                i64::from(frame.truncated),
            ],
        )?;
        conn.execute(
            "DELETE FROM ws_frames WHERE id NOT IN (SELECT id FROM ws_frames ORDER BY id DESC LIMIT 20000)",
            [],
        )?;
        Ok(())
    }

    pub fn ws_hosts(&self) -> Result<Vec<WsHost>> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT host, COUNT(*) AS frames, MAX(ts) AS last_ts FROM ws_frames GROUP BY host ORDER BY last_ts DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(WsHost {
                host: row.get(0)?,
                frames: row.get(1)?,
                last_ts: row.get(2)?,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn ws_frames(&self, host: &str, limit: usize) -> Result<Vec<WsFrameRecord>> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT id, ts, host, client_ip, direction, opcode, size, encoding, payload, truncated
             FROM ws_frames WHERE host = ?1 ORDER BY ts DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![host, limit as i64], |row| {
            Ok(WsFrameRecord {
                id: row.get(0)?,
                ts: row.get(1)?,
                host: row.get(2)?,
                client_ip: row.get(3)?,
                direction: row.get(4)?,
                opcode: row.get::<_, i64>(5)? as u8,
                size: row.get::<_, i64>(6)? as usize,
                encoding: row.get(7)?,
                payload: row.get(8)?,
                truncated: row.get::<_, i64>(9)? != 0,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }

    pub fn update_response_body(
        &self,
        id: i64,
        bytes: &[u8],
        truncated: bool,
        headers: &[(String, String)],
    ) -> Result<()> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        let headers = serde_json::to_string(headers).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "UPDATE requests SET resp_body = ?1, resp_truncated = ?2, resp_headers = ?3 WHERE id = ?4",
            params![bytes, i64::from(truncated), headers, id],
        )?;
        Ok(())
    }
}

impl Store {
    pub fn insert_tls_attempt(
        &self,
        ts: i64,
        host: &str,
        client_ip: Option<&str>,
        passthrough: bool,
    ) -> Result<()> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        conn.execute(
            "INSERT INTO tls_attempts (ts, host, client_ip, passthrough) VALUES (?1, ?2, ?3, ?4)",
            params![ts, host, client_ip, i64::from(passthrough)],
        )?;
        conn.execute(
            "DELETE FROM tls_attempts WHERE id NOT IN (SELECT id FROM tls_attempts ORDER BY id DESC LIMIT 20000)",
            [],
        )?;
        Ok(())
    }

    pub fn tls_hosts(&self) -> Result<Vec<TlsHost>> {
        let conn = self.conn.lock().expect("store mutex poisoned");
        let sql = format!(
            "SELECT host, COUNT(*) AS attempts, MAX(ts) AS last_ts,
                    MAX(passthrough) AS passthrough
             FROM tls_attempts GROUP BY host ORDER BY last_ts DESC LIMIT {}",
            proxybot_core::TLS_HOSTS_LIMIT
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            Ok(TlsHost {
                host: row.get(0)?,
                attempts: row.get(1)?,
                last_ts: row.get(2)?,
                passthrough: row.get::<_, i64>(3)? != 0,
            })
        })?;
        let mut result = Vec::new();
        for row in rows {
            result.push(row?);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn captured(
        client: Option<&str>,
        source: &str,
        identity: &str,
        confidence: &str,
        host: &str,
    ) -> Captured {
        Captured {
            ts_ms: 1000,
            client_ip: client.map(str::to_string),
            source_type: source.into(),
            peer_ip: Some("127.0.0.1".into()),
            device_id: None,
            connection_id: Some("conn".into()),
            identity_source: identity.into(),
            confidence: confidence.into(),
            scheme: "https".into(),
            method: "GET".into(),
            host: host.into(),
            path: "/".into(),
            status: Some(200),
            duration_ms: Some(1),
            app: None,
            app_source: None,
            req_headers: vec![],
            req_body: None,
            req_truncated: false,
            req_body_state: "none".into(),
            resp_headers: vec![],
            resp_body: None,
            resp_truncated: false,
            content_type: None,
            error: None,
        }
    }

    fn temp_store(name: &str) -> (Store, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!(
            "proxybot-store-{name}-{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        (Store::open(&path).unwrap(), path)
    }

    #[allow(clippy::too_many_arguments)]
    fn captured_at(
        ts_ms: i64,
        client: Option<&str>,
        source: &str,
        identity: &str,
        confidence: &str,
        method: &str,
        host: &str,
        path: &str,
        status: Option<u16>,
        app: Option<&str>,
    ) -> Captured {
        let mut value = captured(client, source, identity, confidence, host);
        value.ts_ms = ts_ms;
        value.method = method.into();
        value.path = path.into();
        value.status = status;
        value.app = app.map(str::to_string);
        value
    }

    fn ids_summary(rows: &[RequestSummary]) -> Vec<i64> {
        rows.iter().map(|row| row.id).collect()
    }

    #[test]
    fn filters_by_source_and_unknown_identity() {
        let (store, path) = temp_store("filters");
        store
            .insert(&captured(
                Some("192.168.3.190"),
                "gateway",
                "tun_source_ip",
                "inferred",
                "a.test",
            ))
            .unwrap();
        store
            .insert(&captured(
                Some("192.168.3.191"),
                "gateway",
                "tun_source_ip",
                "inferred",
                "b.test",
            ))
            .unwrap();
        store
            .insert(&captured(None, "gateway", "unknown", "unknown", "c.test"))
            .unwrap();
        store
            .insert(&captured(
                Some("192.168.3.188"),
                "local_proxy",
                "unknown",
                "unknown",
                "d.test",
            ))
            .unwrap();

        let by_ip = store
            .list(&ListFilter {
                client_ip: Some("192.168.3.190".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(by_ip.len(), 1);
        assert_eq!(by_ip[0].host, "a.test");

        let unknown = store
            .list(&ListFilter {
                unknown: Some(true),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(unknown.len(), 1);
        assert_eq!(unknown[0].host, "c.test");

        let groups = store.sources().unwrap();
        assert_eq!(groups.unknown_count, 1);
        assert!(groups
            .sources
            .iter()
            .any(|s| s.client_ip.as_deref() == Some("192.168.3.190")));
        assert!(groups
            .sources
            .iter()
            .any(|s| s.client_ip.as_deref() == Some("192.168.3.191")));
        assert!(groups
            .sources
            .iter()
            .any(|s| s.client_ip.as_deref() == Some("192.168.3.188")));

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn sql_and_live_filter_semantics_agree() {
        let (store, path) = temp_store("filter-contract");
        let fixtures = [
            captured_at(
                100,
                Some("192.168.3.190"),
                "gateway",
                "tun_source_ip",
                "inferred",
                "GET",
                "example.com",
                "/api/users",
                Some(200),
                Some("WeChat"),
            ),
            captured_at(
                200,
                Some("192.168.3.191"),
                "gateway",
                "tun_source_ip",
                "inferred",
                "POST",
                "sub.example.com",
                "/other",
                Some(404),
                Some("Douyin"),
            ),
            captured_at(
                300,
                None,
                "gateway",
                "unknown",
                "unknown",
                "GET",
                "Example.com",
                "/api/secret",
                Some(500),
                None,
            ),
            captured_at(
                400,
                Some("192.168.3.188"),
                "local_proxy",
                "unknown",
                "unknown",
                "DELETE",
                "100%_literal.test",
                "/x",
                Some(302),
                None,
            ),
        ];
        let mut summaries = Vec::new();
        for fixture in &fixtures {
            summaries.push(store.insert(fixture).unwrap());
        }

        let filters = [
            ListFilter {
                q: Some("example".into()),
                ..Default::default()
            },
            ListFilter {
                q: Some("EXAMPLE".into()),
                ..Default::default()
            },
            ListFilter {
                q: Some("api".into()),
                ..Default::default()
            },
            ListFilter {
                q: Some("wechat".into()),
                ..Default::default()
            },
            ListFilter {
                q: Some("%".into()),
                ..Default::default()
            },
            ListFilter {
                q: Some("_".into()),
                ..Default::default()
            },
            ListFilter {
                app: Some("Douyin".into()),
                ..Default::default()
            },
            ListFilter {
                method: Some("post".into()),
                ..Default::default()
            },
            ListFilter {
                status: Some("4".into()),
                ..Default::default()
            },
            ListFilter {
                status: Some("5".into()),
                ..Default::default()
            },
            ListFilter {
                client_ip: Some("192.168.3.190".into()),
                ..Default::default()
            },
            ListFilter {
                source_type: Some("local_proxy".into()),
                ..Default::default()
            },
            ListFilter {
                unknown: Some(true),
                ..Default::default()
            },
            ListFilter {
                host: Some("example.com".into()),
                ..Default::default()
            },
            ListFilter {
                host: Some("Example.com".into()),
                ..Default::default()
            },
            ListFilter {
                q: Some("example".into()),
                method: Some("GET".into()),
                ..Default::default()
            },
        ];

        for filter in filters {
            let page = store.list_page(&filter, 100, None).unwrap();
            let mut expected: Vec<&RequestSummary> =
                summaries.iter().filter(|row| filter.matches(row)).collect();
            expected.sort_by_key(|a| std::cmp::Reverse((a.ts, a.id)));
            let expected_ids: Vec<i64> = expected.iter().map(|row| row.id).collect();
            assert_eq!(
                ids_summary(&page.items),
                expected_ids,
                "filter mismatch for {filter:?}"
            );
            assert_eq!(
                page.total,
                expected_ids.len() as i64,
                "total mismatch for {filter:?}"
            );
        }

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn cursor_pagination_is_stable_under_live_inserts() {
        let (store, path) = temp_store("cursor");
        for index in 0..25_i64 {
            let ts = 1_000 + index / 3;
            store
                .insert(&captured_at(
                    ts,
                    Some("192.168.3.190"),
                    "gateway",
                    "tun_source_ip",
                    "inferred",
                    "GET",
                    "example.com",
                    &format!("/old-{index}"),
                    Some(200),
                    None,
                ))
                .unwrap();
        }

        let filter = ListFilter {
            host: Some("example.com".into()),
            ..Default::default()
        };
        let first = store.list_page(&filter, 10, None).unwrap();
        assert_eq!(first.items.len(), 10);
        assert_eq!(first.total, 25);
        let first_cursor = PageCursor::parse(first.next_cursor.as_deref().unwrap()).unwrap();
        let first_ids = ids_summary(&first.items);

        // Capture new live records after the first page was loaded. They are
        // newer than the cursor and must not shift or duplicate the older page.
        for index in 0..5_i64 {
            store
                .insert(&captured_at(
                    5_000 + index,
                    Some("192.168.3.190"),
                    "gateway",
                    "tun_source_ip",
                    "inferred",
                    "GET",
                    "example.com",
                    &format!("/live-{index}"),
                    Some(200),
                    None,
                ))
                .unwrap();
        }

        let mut loaded = first.items;
        let mut cursor = Some(first_cursor);
        let mut all_ids = first_ids;
        while let Some(next) = cursor {
            let page = store.list_page(&filter, 10, Some(next)).unwrap();
            assert_eq!(page.total, 30);
            let ids = ids_summary(&page.items);
            for id in &ids {
                assert!(!all_ids.contains(id), "duplicate id {id} across pages");
            }
            all_ids.extend(ids);
            loaded.extend(page.items);
            cursor = page
                .next_cursor
                .as_deref()
                .map(|raw| PageCursor::parse(raw).unwrap());
        }
        assert_eq!(loaded.len(), 25);
        assert!(loaded.iter().all(|row| row.path.starts_with("/old-")));
        assert_eq!(
            loaded
                .iter()
                .filter(|row| row.path.starts_with("/live-"))
                .count(),
            0
        );
        let mut unique = all_ids.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), 25);

        store.clear().unwrap();
        let after_clear = store.list_page(&filter, 10, cursor).unwrap();
        assert!(after_clear.items.is_empty());
        assert_eq!(after_clear.total, 0);
        assert!(after_clear.next_cursor.is_none());
        assert!(PageCursor::parse("not-a-cursor").is_none());

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn har_exports_all_matches_past_the_list_page_limit() {
        let (store, path) = temp_store("har-all");
        for index in 0..250_i64 {
            store
                .insert(&captured_at(
                    1_000 + index,
                    Some("192.168.3.190"),
                    "gateway",
                    "tun_source_ip",
                    "inferred",
                    "GET",
                    "example.com",
                    &format!("/item-{index}"),
                    Some(200),
                    None,
                ))
                .unwrap();
        }
        for index in 0..5_i64 {
            store
                .insert(&captured_at(
                    2_000 + index,
                    Some("192.168.3.190"),
                    "gateway",
                    "tun_source_ip",
                    "inferred",
                    "GET",
                    "other.test",
                    &format!("/other-{index}"),
                    Some(200),
                    None,
                ))
                .unwrap();
        }

        let filter = ListFilter {
            host: Some("example.com".into()),
            ..Default::default()
        };
        assert_eq!(store.list(&filter).unwrap().len(), 200);
        let mut output = Vec::new();
        let metadata = store.write_har(&filter, None, &mut output).unwrap();
        assert_eq!(metadata.scope, "host");
        assert_eq!(metadata.host.as_deref(), Some("example.com"));
        assert_eq!(metadata.total, 250);
        assert_eq!(metadata.exported, 250);
        assert_eq!(metadata.row_limit, None);
        assert_eq!(metadata.retention_max_rows, MAX_ROWS);

        let parsed: serde_json::Value = serde_json::from_slice(&output).unwrap();
        let entries = parsed["log"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 250);
        let paths: std::collections::HashSet<&str> = entries
            .iter()
            .map(|entry| entry["request"]["url"].as_str().unwrap())
            .collect();
        assert!(paths.contains("https://example.com/item-0"));
        assert!(paths.contains("https://example.com/item-249"));
        assert!(paths
            .iter()
            .all(|url| url.starts_with("https://example.com/")));
        assert_eq!(parsed["log"]["_proxybot"]["exported"], 250);
        assert_eq!(parsed["log"]["_proxybot"]["total"], 250);
        assert!(parsed["log"]["_proxybot"]["row_limit"].is_null());
        assert!(parsed["log"]["comment"]
            .as_str()
            .unwrap()
            .contains("row limit: none"));
        assert_eq!(store.har_summary(&filter, None).unwrap().total, 250);

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn har_export_covers_the_full_local_retention_window() {
        let (store, path) = temp_store("har-window");
        for index in 0..5_005_i64 {
            store
                .insert(&captured_at(
                    index,
                    Some("192.168.3.190"),
                    "gateway",
                    "tun_source_ip",
                    "inferred",
                    "GET",
                    "example.com",
                    &format!("/row-{index}"),
                    Some(200),
                    None,
                ))
                .unwrap();
        }

        struct CountingWriter {
            total: usize,
            calls: usize,
        }
        impl Write for CountingWriter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.total += buf.len();
                self.calls += 1;
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut writer = CountingWriter { total: 0, calls: 0 };
        let metadata = store
            .write_har(&ListFilter::default(), None, &mut writer)
            .unwrap();
        assert_eq!(metadata.total, MAX_ROWS);
        assert_eq!(metadata.exported, MAX_ROWS as usize);
        assert_eq!(metadata.retention_max_rows, MAX_ROWS);
        assert_eq!(metadata.scope, "all");
        assert!(writer.calls > 1_000, "export should stream in many writes");
        assert!(writer.total > 500_000);

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn har_exact_host_reports_row_limit_and_stored_body_truncation_separately() {
        let (store, path) = temp_store("har-truncation");
        let mut request_truncated = captured_at(
            100,
            Some("192.168.3.190"),
            "gateway",
            "tun_source_ip",
            "inferred",
            "POST",
            "example.com",
            "/upload",
            Some(200),
            None,
        );
        request_truncated.req_body = Some(b"partial request body".to_vec());
        request_truncated.req_truncated = true;
        store.insert(&request_truncated).unwrap();

        let mut response_truncated = captured_at(
            200,
            Some("192.168.3.190"),
            "gateway",
            "tun_source_ip",
            "inferred",
            "GET",
            "example.com",
            "/download",
            Some(200),
            None,
        );
        response_truncated.resp_body = Some(b"partial response body".to_vec());
        response_truncated.resp_truncated = true;
        store.insert(&response_truncated).unwrap();

        for host in ["sub.example.com", "notexample.com"] {
            store
                .insert(&captured_at(
                    300,
                    Some("192.168.3.190"),
                    "gateway",
                    "tun_source_ip",
                    "inferred",
                    "GET",
                    host,
                    "/other",
                    Some(200),
                    None,
                ))
                .unwrap();
        }

        let filter = ListFilter {
            host: Some("example.com".into()),
            ..Default::default()
        };
        let summary = store.har_summary(&filter, None).unwrap();
        assert_eq!(summary.scope, "host");
        assert_eq!(summary.total, 2);
        assert_eq!(summary.exported, 2);
        assert_eq!(summary.row_limit, None);
        assert_eq!(summary.body_truncation.storage_limit_bytes, MAX_BODY_BYTES);
        assert_eq!(summary.body_truncation.truncated_request_bodies, 1);
        assert_eq!(summary.body_truncation.truncated_response_bodies, 1);

        let mut output = Vec::new();
        let metadata = store.write_har(&filter, None, &mut output).unwrap();
        assert_eq!(metadata.total, 2);
        assert_eq!(metadata.exported, 2);
        let parsed: serde_json::Value = serde_json::from_slice(&output).unwrap();
        let entries = parsed["log"]["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|entry| entry["request"]["url"]
            .as_str()
            .unwrap()
            .starts_with("https://example.com/")));
        let upload = entries
            .iter()
            .find(|entry| entry["request"]["url"] == "https://example.com/upload")
            .unwrap();
        assert_eq!(upload["_proxybot"]["request_body_truncated"], true);
        assert_eq!(upload["_proxybot"]["response_body_truncated"], false);
        let download = entries
            .iter()
            .find(|entry| entry["request"]["url"] == "https://example.com/download")
            .unwrap();
        assert_eq!(download["_proxybot"]["request_body_truncated"], false);
        assert_eq!(download["_proxybot"]["response_body_truncated"], true);

        let mut capped = Vec::new();
        let capped_meta = store.write_har(&filter, Some(1), &mut capped).unwrap();
        assert_eq!(capped_meta.total, 2);
        assert_eq!(capped_meta.exported, 1);
        assert_eq!(capped_meta.row_limit, Some(1));
        let capped_json: serde_json::Value = serde_json::from_slice(&capped).unwrap();
        assert_eq!(capped_json["log"]["entries"].as_array().unwrap().len(), 1);
        assert!(capped_json["log"]["comment"]
            .as_str()
            .unwrap()
            .contains("row limit: 1"));

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn har_streaming_stops_writing_when_the_sink_fails() {
        let (store, path) = temp_store("har-stream-abort");
        for index in 0..60_i64 {
            let mut row = captured_at(
                1_000 + index,
                Some("192.168.3.190"),
                "gateway",
                "tun_source_ip",
                "inferred",
                "GET",
                "example.com",
                &format!("/row-{index}"),
                Some(200),
                None,
            );
            row.resp_body = Some(vec![b'x'; 2_000]);
            store.insert(&row).unwrap();
        }

        struct FailAfter {
            written: usize,
            limit: usize,
        }
        impl Write for FailAfter {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                if self.written + buf.len() > self.limit {
                    return Err(std::io::Error::other("sink stopped"));
                }
                self.written += buf.len();
                Ok(buf.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let mut full = Vec::new();
        store
            .write_har(&ListFilter::default(), None, &mut full)
            .unwrap();
        let mut sink = FailAfter {
            written: 0,
            limit: 4_096,
        };
        let error = store
            .write_har(&ListFilter::default(), None, &mut sink)
            .unwrap_err();
        assert!(error.to_string().contains("sink stopped"));
        assert!(sink.written <= 4_096);
        assert!(
            sink.written < full.len() / 4,
            "writer should fail before materializing the whole HAR"
        );

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn detail_reports_request_body_capture_state() {
        let (store, path) = temp_store("body-state");
        let mut complete = captured(None, "local_proxy", "unknown", "unknown", "complete.test");
        complete.method = "POST".into();
        complete.req_body = Some(b"a'.b".to_vec());
        complete.req_body_state = "complete".into();
        let complete = store.insert(&complete).unwrap();
        let detail = store.detail(complete.id).unwrap().unwrap();
        assert_eq!(detail.req_body_state, "complete");
        assert_eq!(detail.req_body.unwrap().text, "a'.b");

        let mut unavailable = captured(None, "local_proxy", "unknown", "unknown", "missing.test");
        unavailable.method = "POST".into();
        unavailable.req_truncated = true;
        unavailable.req_body_state = "unavailable".into();
        let unavailable = store.insert(&unavailable).unwrap();
        let detail = store.detail(unavailable.id).unwrap().unwrap();
        assert_eq!(detail.req_body_state, "unavailable");
        assert!(detail.req_body.is_none());

        let mut none = captured(None, "local_proxy", "unknown", "unknown", "none.test");
        none.req_body_state = "none".into();
        let none = store.insert(&none).unwrap();
        let detail = store.detail(none.id).unwrap().unwrap();
        assert_eq!(detail.req_body_state, "none");
        assert!(detail.req_body.is_none());

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }

    #[test]
    fn migrates_legacy_schema_without_req_body_state() {
        let path = std::env::temp_dir().join(format!(
            "proxybot-store-legacy-{}.sqlite",
            std::process::id()
        ));
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
        let legacy = Connection::open(&path).unwrap();
        legacy
            .execute_batch(
                r#"
                CREATE TABLE requests (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    ts INTEGER NOT NULL,
                    client_ip TEXT,
                    source_type TEXT NOT NULL DEFAULT 'local_proxy',
                    peer_ip TEXT,
                    device_id TEXT,
                    connection_id TEXT,
                    identity_source TEXT NOT NULL DEFAULT 'unknown',
                    confidence TEXT NOT NULL DEFAULT 'unknown',
                    scheme TEXT NOT NULL,
                    method TEXT NOT NULL,
                    host TEXT NOT NULL,
                    path TEXT NOT NULL,
                    status INTEGER,
                    duration_ms INTEGER,
                    app TEXT,
                    app_source TEXT,
                    req_headers TEXT NOT NULL,
                    req_body BLOB,
                    req_truncated INTEGER NOT NULL DEFAULT 0,
                    resp_headers TEXT NOT NULL,
                    resp_body BLOB,
                    resp_truncated INTEGER NOT NULL DEFAULT 0,
                    content_type TEXT,
                    error TEXT
                );
                "#,
            )
            .unwrap();
        legacy
            .execute(
                "INSERT INTO requests (ts, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_truncated)
                 VALUES (100, 'https', 'POST', 'legacy.test', '/complete', 200, 1, '[]', X'616263', 0, '[]', 0)",
                [],
            )
            .unwrap();
        legacy
            .execute(
                "INSERT INTO requests (ts, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_truncated)
                 VALUES (200, 'https', 'POST', 'legacy.test', '/truncated', 200, 1, '[]', X'707172', 1, '[]', 0)",
                [],
            )
            .unwrap();
        legacy
            .execute(
                "INSERT INTO requests (ts, scheme, method, host, path, status, duration_ms, req_headers, req_body, req_truncated, resp_headers, resp_truncated)
                 VALUES (300, 'https', 'GET', 'legacy.test', '/unknown', 200, 1, '[]', NULL, 0, '[]', 0)",
                [],
            )
            .unwrap();
        drop(legacy);

        let store = Store::open(&path).unwrap();
        let columns: Vec<String> = {
            let conn = Connection::open(&path).unwrap();
            let mut stmt = conn.prepare("PRAGMA table_info(requests)").unwrap();
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .unwrap()
                .filter_map(|row| row.ok())
                .collect();
            rows
        };
        assert!(
            columns.iter().any(|column| column == "req_body_state"),
            "migration must add req_body_state"
        );

        let complete = store.detail(1).unwrap().unwrap();
        assert_eq!(complete.req_body_state, "complete");
        assert_eq!(complete.req_body.unwrap().text, "abc");
        let truncated = store.detail(2).unwrap().unwrap();
        assert_eq!(truncated.req_body_state, "truncated");
        assert!(truncated.req_body.unwrap().truncated);
        let unknown = store.detail(3).unwrap().unwrap();
        assert_eq!(unknown.req_body_state, "unknown");
        assert!(unknown.req_body.is_none());

        let mut new_row = captured(None, "local_proxy", "unknown", "unknown", "new.test");
        new_row.req_body_state = "none".into();
        let new_row = store.insert(&new_row).unwrap();
        let detail = store.detail(new_row.id).unwrap().unwrap();
        assert_eq!(detail.req_body_state, "none");
        assert!(detail.req_body.is_none());

        let mut output = Vec::new();
        let metadata = store
            .write_har(&ListFilter::default(), None, &mut output)
            .unwrap();
        assert_eq!(metadata.exported, 4);
        let parsed: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert_eq!(parsed["log"]["entries"].as_array().unwrap().len(), 4);

        drop(store);
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}
