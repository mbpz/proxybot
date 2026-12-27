//! Request capture read-model DTOs, filtering and cursor pagination.
//!
//! Filter semantics are the shared contract of `GET /api/requests` and the
//! `/api/stream` SSE filter. Lite implements the SQL twin in `store.rs`; this
//! module keeps the pure predicate and cursor rules in one UI-free place.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct BodyView {
    pub encoding: String,
    pub text: String,
    pub size: usize,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview_hex: Option<String>,
}

/// One row of `GET /api/requests` and the `request` object of the SSE stream.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequestSummary {
    pub id: i64,
    pub ts: i64,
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
    pub content_type: Option<String>,
    pub resp_size: Option<usize>,
}

/// `GET /api/requests/{id}` — summary fields flattened plus bodies/headers.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequestDetail {
    #[serde(flatten)]
    pub summary: RequestSummary,
    pub req_headers: Vec<(String, String)>,
    pub req_body: Option<BodyView>,
    /// none / complete / truncated / unavailable / unknown
    pub req_body_state: String,
    pub resp_headers: Vec<(String, String)>,
    pub resp_body: Option<BodyView>,
    pub error: Option<String>,
}

/// Query parameters of `GET /api/requests`, `GET /api/stream` and HAR export.
#[derive(Debug, Clone, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct ListFilter {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub q: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_ip: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unknown: Option<bool>,
    /// Exact host match (used by "Export host HAR"), distinct from full-text `q`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

impl ListFilter {
    /// Normalized `q` full-text needle, or `None` when blank.
    pub fn q_value(&self) -> Option<&str> {
        self.q
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// Normalized app filter (`None` for blank/`all`).
    pub fn app_value(&self) -> Option<&str> {
        self.app
            .as_deref()
            .filter(|value| !value.is_empty() && *value != "all")
    }

    /// Normalized uppercase method filter (`None` for blank/`all`).
    pub fn method_value(&self) -> Option<String> {
        self.method
            .as_deref()
            .filter(|value| !value.is_empty() && *value != "all")
            .map(str::to_ascii_uppercase)
    }

    /// Parsed status-class filter (`None` for blank/`all`/non-numeric).
    pub fn status_class(&self) -> Option<i64> {
        self.status
            .as_deref()
            .filter(|value| !value.is_empty() && *value != "all")
            .and_then(|value| value.parse::<i64>().ok())
    }

    /// Normalized client IP filter, or `None` when blank.
    pub fn client_ip_value(&self) -> Option<&str> {
        self.client_ip
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// Normalized source-type filter, or `None` when blank.
    pub fn source_type_value(&self) -> Option<&str> {
        self.source_type
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// Normalized exact host filter, or `None` when blank.
    pub fn host_value(&self) -> Option<&str> {
        self.host
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// True only for `unknown: true` (Lite ignores `unknown: false`).
    pub fn unknown_only(&self) -> bool {
        self.unknown == Some(true)
    }

    pub fn is_empty(&self) -> bool {
        self.q_value().is_none()
            && self.app_value().is_none()
            && self.method_value().is_none()
            && self.status_class().is_none()
            && self.client_ip_value().is_none()
            && self.source_type_value().is_none()
            && !self.unknown_only()
            && self.host_value().is_none()
    }

    /// Shared filter semantics used for live SSE events. Must stay equivalent
    /// to the SQL WHERE clause in Lite's `store.rs`.
    pub fn matches(&self, row: &RequestSummary) -> bool {
        if let Some(q) = self.q_value() {
            let needle = q.to_ascii_lowercase();
            let matches = [
                Some(row.host.as_str()),
                Some(row.path.as_str()),
                row.app.as_deref(),
            ]
            .into_iter()
            .flatten()
            .any(|value| value.to_ascii_lowercase().contains(&needle));
            if !matches {
                return false;
            }
        }
        if let Some(app) = self.app_value() {
            if row.app.as_deref() != Some(app) {
                return false;
            }
        }
        if let Some(method) = self.method_value() {
            if row.method != method {
                return false;
            }
        }
        if let Some(class) = self.status_class() {
            if row.status.map(|status| i64::from(status) / 100) != Some(class) {
                return false;
            }
        }
        if let Some(client_ip) = self.client_ip_value() {
            if row.client_ip.as_deref() != Some(client_ip) {
                return false;
            }
        }
        if let Some(source_type) = self.source_type_value() {
            if row.source_type != source_type {
                return false;
            }
        }
        if let Some(host) = self.host_value() {
            if row.host != host {
                return false;
            }
        }
        !(self.unknown_only()
            && !(row.source_type == "gateway"
                && row.client_ip.is_none()
                && row.identity_source == "unknown"
                && row.confidence == "unknown"))
    }
}

/// Keyset cursor of the newest-first request stream: `(ts, id)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageCursor {
    pub ts: i64,
    pub id: i64,
}

impl PageCursor {
    pub fn encode(&self) -> String {
        format!("{}:{}", self.ts, self.id)
    }

    pub fn parse(raw: &str) -> Option<Self> {
        let (ts, id) = raw.trim().split_once(':')?;
        Some(Self {
            ts: ts.parse().ok()?,
            id: id.parse().ok()?,
        })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RequestPage {
    pub items: Vec<RequestSummary>,
    pub next_cursor: Option<String>,
    pub total: i64,
}

impl RequestPage {
    /// Pure reference for Lite's `Store::list_page` cursor order and limits.
    ///
    /// `rows` must be every matching row ordered newest-first by `(ts, id)`
    /// (the order SQL's `ORDER BY ts DESC, id DESC` produces). The total is
    /// the count of all matches, including rows newer than `cursor`; a page
    /// only yields rows strictly older than the cursor. Limits clamp to
    /// `1..=1000`. A `next_cursor` is present only when another page exists.
    pub fn from_newest_first(
        rows: &[RequestSummary],
        limit: usize,
        cursor: Option<PageCursor>,
    ) -> Self {
        let limit = limit.clamp(1, 1000);
        let total = rows.len() as i64;
        let mut selected: Vec<&RequestSummary> = rows
            .iter()
            .filter(|row| match cursor {
                Some(cursor) => row.ts < cursor.ts || (row.ts == cursor.ts && row.id < cursor.id),
                None => true,
            })
            .collect();
        let has_more = selected.len() > limit;
        selected.truncate(limit);
        let next_cursor = if has_more {
            selected.last().map(|row| {
                PageCursor {
                    ts: row.ts,
                    id: row.id,
                }
                .encode()
            })
        } else {
            None
        };
        Self {
            items: selected.into_iter().cloned().collect(),
            next_cursor,
            total,
        }
    }
}

/// Aggregate per `(client_ip, source_type, identity_source, confidence, device_id)`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceSummary {
    pub client_ip: Option<String>,
    pub source_type: String,
    pub identity_source: String,
    pub confidence: String,
    pub device_id: Option<String>,
    pub count: i64,
    pub last_ts: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SourceGroups {
    pub sources: Vec<SourceSummary>,
    pub unknown_count: i64,
}

/// Row cap of the local request retention window.
pub const MAX_ROWS: i64 = 5_000;
/// Bodies larger than this were truncated when stored.
pub const MAX_BODY_BYTES: usize = 1024 * 1024;
/// `/api/requests` default page size (before `list_page` clamps to 1..=1000).
pub const DEFAULT_REQUEST_PAGE_LIMIT: usize = 200;
/// Maximum page size accepted by `list_page` (larger values clamp).
pub const MAX_REQUEST_PAGE_LIMIT: usize = 1000;
