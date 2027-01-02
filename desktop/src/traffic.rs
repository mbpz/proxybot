//! PB2-D4 traffic domain: typed filters, bounded pagination/window state,
//! on-demand detail cache, explicit export safety and D4 gap rules.
//!
//! This module is UI-thread-pure: it never opens SQLite, sockets, CA files or
//! other engine resources. The real `EngineBackend` executes the typed
//! requests on the D3 backend worker thread and returns bounded owned DTOs.

use crate::bridge::{BackendErrorKind, BridgeBackendError};
use crate::redaction::{RedactedText, redact_text};
use proxybot_core::{
    BodyView, ListFilter, PageCursor, RequestDetail, RequestSummary, TlsHost, WsFrameRecord, WsHost,
};
use std::collections::{HashSet, VecDeque};

pub const DEFAULT_TRAFFIC_PAGE_LIMIT: usize = 200;
pub const MAX_TRAFFIC_ENGINE_PAGE: usize = 1_000;
pub const MAX_TRAFFIC_SCAN_ROWS: usize = 4_096;
pub const MAX_TRAFFIC_LIVE_BATCH_ROWS: usize = 256;
pub const DETAIL_CACHE_MAX_ENTRIES: usize = 4;
pub const DETAIL_CACHE_MAX_BYTES: usize = 512 * 1024;
pub const DETAIL_BODY_MAX_BYTES: usize = 16 * 1024;
pub const DETAIL_HEADER_MAX_ENTRIES: usize = 128;
pub const DETAIL_HEADER_VALUE_MAX_BYTES: usize = 4 * 1024;
pub const DETAIL_WS_FRAME_LIMIT: usize = 100;
pub const DETAIL_WS_PAYLOAD_MAX_BYTES: usize = 8 * 1024;
pub const HAR_EXPORT_MAX_BYTES: usize = 2 * 1024 * 1024;
pub const EXPORT_PREVIEW_MAX_BYTES: usize = 512;
pub const MAX_TRAFFIC_ROWS_DEFAULT: usize = 10_000;

fn opt_trimmed(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("all") {
        None
    } else {
        Some(trimmed.to_string())
    }
}

/// UI filter fields mapped onto `proxybot_core::ListFilter` semantics.
/// `q` is the shared Lite/Engine full-text over host/path/app; `host` is exact
/// matching (`ListFilter.host`); `path` is a D4 path-only narrowing extension
/// implemented by bounded engine-query post-filtering (recorded core gap:
/// `ListFilter` has no path-only field); `app`, `method`, `status` class and
/// `source` (source_type) use the shared Engine/Lite predicates.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TrafficFilter {
    pub q: String,
    pub host: String,
    pub path: String,
    pub app: String,
    pub method: String,
    pub status: String,
    pub source: String,
}

impl TrafficFilter {
    pub fn active(&self) -> bool {
        !self.q.trim().is_empty()
            || !self.host.trim().is_empty()
            || !self.path.trim().is_empty()
            || !self.app.trim().is_empty()
            || !self.method.trim().is_empty()
            || !self.status.trim().is_empty()
            || !self.source.trim().is_empty()
    }

    pub fn summary_label(&self) -> String {
        let mut parts = Vec::new();
        for (name, value) in [
            ("q", &self.q),
            ("host", &self.host),
            ("path", &self.path),
            ("app", &self.app),
            ("method", &self.method),
            ("status", &self.status),
            ("source", &self.source),
        ] {
            if let Some(value) = opt_trimmed(value) {
                parts.push(format!("{name}={}", redact_text(&value)));
            }
        }
        if parts.is_empty() {
            "all".into()
        } else {
            parts.join(" · ")
        }
    }

    /// Exact shared Engine/Lite filter. When a path post-filter is present the
    /// engine is asked with `q=path` (a superset that every path-matching row
    /// necessarily satisfies) and the backend applies the path/q check before
    /// returning rows, so pagination never omits matching rows.
    pub fn core_list_filter(&self) -> ListFilter {
        let path = opt_trimmed(&self.path);
        let q = opt_trimmed(&self.q);
        let engine_q = path.or(q);
        let status = opt_trimmed(&self.status).map(|value| {
            let normalized = value.to_ascii_lowercase();
            if let Some(first) = normalized.chars().next()
                && ('2'..='5').contains(&first)
            {
                first.to_string()
            } else {
                normalized
            }
        });
        ListFilter {
            q: engine_q,
            app: opt_trimmed(&self.app),
            method: opt_trimmed(&self.method).map(|value| value.to_ascii_uppercase()),
            status,
            client_ip: None,
            source_type: opt_trimmed(&self.source),
            unknown: None,
            host: opt_trimmed(&self.host),
        }
    }

    pub fn needs_post_filter(&self) -> bool {
        opt_trimmed(&self.path).is_some()
    }

    pub fn matches_row(&self, row: &TrafficRow) -> bool {
        let core = self.core_list_filter();
        let summary = row.to_filter_summary();
        if !core.matches(&summary) {
            return false;
        }
        if let Some(path) = opt_trimmed(&self.path) {
            let needle = path.to_ascii_lowercase();
            if !row.path.to_ascii_lowercase().contains(&needle) {
                return false;
            }
            if let Some(q) = opt_trimmed(&self.q) {
                // With both q and path set, engine q is path; enforce q here.
                let needle = q.to_ascii_lowercase();
                let hit = [row.host.as_str(), row.path.as_str(), row.app.as_str()]
                    .iter()
                    .any(|value| value.to_ascii_lowercase().contains(&needle));
                if !hit {
                    return false;
                }
            }
        }
        true
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficRow {
    pub id: u64,
    pub ts_ms: i64,
    pub time_label: String,
    pub method: String,
    pub status: Option<u16>,
    pub host: String,
    pub path: String,
    pub source: String,
    pub protocol: String,
    pub duration_ms: Option<u32>,
    pub error: Option<String>,
    pub app: String,
    pub client_ip: String,
    pub identity_source: String,
    pub confidence: String,
}

impl TrafficRow {
    pub fn from_summary(summary: &RequestSummary) -> Self {
        Self {
            id: summary.id.max(0) as u64,
            ts_ms: summary.ts,
            time_label: format_time_ms(summary.ts),
            method: summary.method.clone(),
            status: summary.status,
            host: summary.host.clone(),
            path: summary.path.clone(),
            source: summary.source_type.clone(),
            protocol: summary.scheme.clone(),
            duration_ms: summary
                .duration_ms
                .map(|value| value.min(u64::from(u32::MAX)) as u32),
            error: None,
            app: summary.app.clone().unwrap_or_default(),
            client_ip: summary.client_ip.clone().unwrap_or_default(),
            identity_source: summary.identity_source.clone(),
            confidence: summary.confidence.clone(),
        }
    }

    pub fn to_filter_summary(&self) -> RequestSummary {
        RequestSummary {
            id: self.id.min(i64::MAX as u64) as i64,
            ts: self.ts_ms,
            client_ip: if self.client_ip.is_empty() {
                None
            } else {
                Some(self.client_ip.clone())
            },
            source_type: self.source.clone(),
            peer_ip: None,
            device_id: None,
            connection_id: None,
            identity_source: self.identity_source.clone(),
            confidence: self.confidence.clone(),
            scheme: self.protocol.clone(),
            method: self.method.clone(),
            host: self.host.clone(),
            path: self.path.clone(),
            status: self.status,
            duration_ms: self.duration_ms.map(u64::from),
            app: if self.app.is_empty() {
                None
            } else {
                Some(self.app.clone())
            },
            app_source: None,
            content_type: None,
            resp_size: None,
        }
    }

    pub fn is_newer_than(&self, other: &Self) -> bool {
        self.ts_ms > other.ts_ms || (self.ts_ms == other.ts_ms && self.id > other.id)
    }

    pub fn display_label(&self) -> String {
        let status = self
            .status
            .map(|value| value.to_string())
            .unwrap_or_else(|| "–".into());
        let duration = self
            .duration_ms
            .map(|value| format!("{value}ms"))
            .unwrap_or_else(|| "–".into());
        let error = self
            .error
            .as_deref()
            .map(redact_text)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| "–".into());
        format!(
            "{} · {} #{} · status={} · {} · {} · source={} · protocol={} · duration={} · app={} · error={}",
            self.time_label,
            redact_text(&self.method),
            self.id,
            status,
            redact_text(&self.host),
            redact_text(&self.path),
            redact_text(&self.source),
            redact_text(&self.protocol),
            duration,
            redact_text(&self.app),
            error
        )
    }
}

fn format_time_ms(ts_ms: i64) -> String {
    if ts_ms <= 0 {
        return "–".into();
    }
    format_time_ms_with(ts_ms, local_time_components)
}

fn format_time_ms_with(
    ts_ms: i64,
    local_time: impl FnOnce(i64) -> Option<(i32, i32, i32)>,
) -> String {
    let seconds_since_epoch = ts_ms.div_euclid(1_000);
    let millis = ts_ms.rem_euclid(1_000);
    let (hours, minutes, seconds) = local_time(seconds_since_epoch).unwrap_or_else(|| {
        let seconds_of_day = seconds_since_epoch.rem_euclid(86_400);
        (
            (seconds_of_day / 3_600) as i32,
            ((seconds_of_day % 3_600) / 60) as i32,
            (seconds_of_day % 60) as i32,
        )
    });
    format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}")
}

#[cfg(unix)]
fn local_time_components(seconds_since_epoch: i64) -> Option<(i32, i32, i32)> {
    let timestamp = seconds_since_epoch as libc::time_t;
    let mut local = unsafe { std::mem::zeroed::<libc::tm>() };
    if unsafe { libc::localtime_r(&timestamp, &mut local) }.is_null() {
        return None;
    }
    Some((local.tm_hour, local.tm_min, local.tm_sec))
}

#[cfg(not(unix))]
fn local_time_components(_seconds_since_epoch: i64) -> Option<(i32, i32, i32)> {
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrafficQueryKind {
    Initial,
    Filter,
    ManualRefresh,
    Older,
}

impl TrafficQueryKind {
    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            Self::Initial => "initial",
            Self::Filter => "filter",
            Self::ManualRefresh => "manual_refresh",
            Self::Older => "older",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficQueryRequest {
    pub request_id: u64,
    pub generation: u64,
    pub kind: TrafficQueryKind,
    pub filter: TrafficFilter,
    pub limit: usize,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficQueryData {
    pub rows: Vec<TrafficRow>,
    pub next_cursor: Option<String>,
    pub total: u64,
    pub total_exact: bool,
    pub scan_limited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficFailure {
    pub kind: BackendErrorKind,
    pub message: RedactedText,
}

impl TrafficFailure {
    pub fn from_backend(error: BridgeBackendError) -> Self {
        Self {
            kind: error.kind,
            message: RedactedText::new(format!(
                "{}: {}",
                error.kind.label(),
                redact_text(&error.message)
            )),
        }
    }

    pub fn from_message(kind: BackendErrorKind, message: impl AsRef<str>) -> Self {
        Self {
            kind,
            message: RedactedText::new(format!(
                "{}: {}",
                kind.label(),
                redact_text(message.as_ref())
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficQueryResponse {
    pub request_id: u64,
    pub generation: u64,
    pub kind: TrafficQueryKind,
    pub filter: TrafficFilter,
    pub data: Option<TrafficQueryData>,
    pub error: Option<TrafficFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrafficLiveBatch {
    pub rows: Vec<TrafficRow>,
    pub lagged: u64,
    pub overflow: u64,
}

impl TrafficLiveBatch {
    pub fn single(row: TrafficRow) -> Self {
        Self {
            rows: vec![row],
            lagged: 0,
            overflow: 0,
        }
    }

    pub fn lagged(skipped: u64) -> Self {
        Self {
            rows: Vec::new(),
            lagged: skipped,
            overflow: 0,
        }
    }

    pub fn merge_from(&mut self, mut other: Self) {
        self.lagged = self.lagged.saturating_add(other.lagged);
        self.overflow = self.overflow.saturating_add(other.overflow);
        self.rows.append(&mut other.rows);
        if self.rows.len() > MAX_TRAFFIC_LIVE_BATCH_ROWS {
            let excess = self.rows.len() - MAX_TRAFFIC_LIVE_BATCH_ROWS;
            self.rows.drain(0..excess);
            self.overflow = self.overflow.saturating_add(excess as u64);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrafficLiveOutcome {
    pub inserted: u64,
    pub duplicates: u64,
    pub filtered: u64,
    pub overflow: u64,
    pub pending_while_paused: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficDetailRequest {
    pub request_id: u64,
    pub generation: u64,
    pub id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyPreview {
    pub encoding: String,
    pub text: String,
    pub size: usize,
    pub truncated: bool,
    pub ui_truncated: bool,
    pub note: Option<String>,
}

impl BodyPreview {
    fn from_view(view: &BodyView) -> (Self, bool) {
        let (text, cut) = truncate_utf8(&view.text, DETAIL_BODY_MAX_BYTES);
        let ui_truncated = cut || view.truncated;
        (
            Self {
                encoding: view.encoding.clone(),
                text,
                size: view.size,
                truncated: view.truncated,
                ui_truncated,
                note: view.note.clone(),
            },
            cut,
        )
    }

    pub fn approx_bytes(&self) -> usize {
        self.encoding.len() + self.text.len() + self.note.as_ref().map_or(0, String::len) + 64
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TlsHostView {
    pub host: String,
    pub attempts: i64,
    pub last_ts_ms: i64,
    pub passthrough: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsHostView {
    pub host: String,
    pub frames: i64,
    pub last_ts_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WsFrameView {
    pub id: i64,
    pub ts_ms: i64,
    pub host: String,
    pub client_ip: Option<String>,
    pub direction: String,
    pub opcode: u8,
    pub size: usize,
    pub encoding: String,
    pub payload: String,
    pub payload_ui_truncated: bool,
    pub truncated: bool,
}

impl WsFrameView {
    fn approx_bytes(&self) -> usize {
        self.host.len()
            + self.client_ip.as_ref().map_or(0, String::len)
            + self.direction.len()
            + self.encoding.len()
            + self.payload.len()
            + 96
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficDetailView {
    pub id: u64,
    pub ts_ms: i64,
    pub time_label: String,
    pub method: String,
    pub scheme: String,
    pub host: String,
    pub path: String,
    pub status: Option<u16>,
    pub duration_ms: Option<u64>,
    pub app: Option<String>,
    pub app_source: Option<String>,
    pub client_ip: Option<String>,
    pub peer_ip: Option<String>,
    pub device_id: Option<String>,
    pub identity_source: String,
    pub confidence: String,
    pub connection_id: Option<String>,
    pub error: Option<String>,
    pub sni: String,
    pub req_headers: Vec<(String, String)>,
    pub resp_headers: Vec<(String, String)>,
    pub req_body: Option<BodyPreview>,
    pub resp_body: Option<BodyPreview>,
    pub req_body_state: String,
    pub tls_hosts: Vec<TlsHostView>,
    pub ws_host: Option<WsHostView>,
    pub ws_frames: Vec<WsFrameView>,
    pub truncated_by_ui: bool,
    pub approx_bytes: usize,
}

impl TrafficDetailView {
    pub fn from_engine(
        detail: &RequestDetail,
        tls_hosts: &[TlsHost],
        ws_hosts: &[WsHost],
        ws_frames: &[WsFrameRecord],
    ) -> Self {
        let summary = &detail.summary;
        let (req_headers, req_headers_cut) = cap_headers(&detail.req_headers);
        let (resp_headers, resp_headers_cut) = cap_headers(&detail.resp_headers);
        let mut truncated_by_ui = req_headers_cut || resp_headers_cut;
        let req_body = detail.req_body.as_ref().map(|body| {
            let (preview, cut) = BodyPreview::from_view(body);
            truncated_by_ui |= cut;
            preview
        });
        let resp_body = detail.resp_body.as_ref().map(|body| {
            let (preview, cut) = BodyPreview::from_view(body);
            truncated_by_ui |= cut;
            preview
        });
        let matching_tls: Vec<TlsHostView> = tls_hosts
            .iter()
            .filter(|host| host.host.eq_ignore_ascii_case(&summary.host))
            .take(16)
            .map(|host| TlsHostView {
                host: host.host.clone(),
                attempts: host.attempts,
                last_ts_ms: host.last_ts,
                passthrough: host.passthrough,
            })
            .collect();
        let ws_host = ws_hosts
            .iter()
            .find(|host| host.host.eq_ignore_ascii_case(&summary.host))
            .map(|host| WsHostView {
                host: host.host.clone(),
                frames: host.frames,
                last_ts_ms: host.last_ts,
            });
        let ws_frames: Vec<WsFrameView> = ws_frames
            .iter()
            .take(DETAIL_WS_FRAME_LIMIT)
            .map(|frame| {
                let (payload, cut) = truncate_utf8(&frame.payload, DETAIL_WS_PAYLOAD_MAX_BYTES);
                truncated_by_ui |= cut;
                WsFrameView {
                    id: frame.id,
                    ts_ms: frame.ts,
                    host: frame.host.clone(),
                    client_ip: frame.client_ip.clone(),
                    direction: frame.direction.clone(),
                    opcode: frame.opcode,
                    size: frame.size,
                    encoding: frame.encoding.clone(),
                    payload,
                    payload_ui_truncated: cut,
                    truncated: frame.truncated,
                }
            })
            .collect();
        let mut view = Self {
            id: summary.id.max(0) as u64,
            ts_ms: summary.ts,
            time_label: format_time_ms(summary.ts),
            method: summary.method.clone(),
            scheme: summary.scheme.clone(),
            host: summary.host.clone(),
            path: summary.path.clone(),
            status: summary.status,
            duration_ms: summary.duration_ms,
            app: summary.app.clone(),
            app_source: summary.app_source.clone(),
            client_ip: summary.client_ip.clone(),
            peer_ip: summary.peer_ip.clone(),
            device_id: summary.device_id.clone(),
            identity_source: summary.identity_source.clone(),
            confidence: summary.confidence.clone(),
            connection_id: summary.connection_id.clone(),
            error: detail.error.clone(),
            sni: summary.host.clone(),
            req_headers,
            resp_headers,
            req_body,
            resp_body,
            req_body_state: detail.req_body_state.clone(),
            tls_hosts: matching_tls,
            ws_host,
            ws_frames,
            truncated_by_ui,
            approx_bytes: 0,
        };
        view.approx_bytes = view.compute_approx_bytes();
        view.truncated_by_ui |= view.approx_bytes > DETAIL_CACHE_MAX_BYTES;
        view
    }

    pub fn compute_approx_bytes(&self) -> usize {
        let headers: usize = self
            .req_headers
            .iter()
            .chain(self.resp_headers.iter())
            .map(|(name, value)| name.len() + value.len() + 8)
            .sum();
        let bodies = self.req_body.as_ref().map_or(0, BodyPreview::approx_bytes)
            + self.resp_body.as_ref().map_or(0, BodyPreview::approx_bytes);
        let frames: usize = self.ws_frames.iter().map(WsFrameView::approx_bytes).sum();
        let base = self.method.len()
            + self.scheme.len()
            + self.host.len()
            + self.path.len()
            + self.error.as_ref().map_or(0, String::len)
            + self.path.len()
            + 256;
        base + headers + bodies + frames
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficDetailResponse {
    pub request_id: u64,
    pub generation: u64,
    pub id: u64,
    pub detail: Option<TrafficDetailView>,
    pub error: Option<TrafficFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficExportRequest {
    pub request_id: u64,
    pub generation: u64,
    pub filter: TrafficFilter,
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportSummaryView {
    pub scope: String,
    pub host: Option<String>,
    pub total: u64,
    pub exported: u64,
    pub row_limit: Option<u64>,
    pub retention_max_rows: u64,
    pub storage_limit_bytes: u64,
    pub truncated_request_bodies: u64,
    pub truncated_response_bodies: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficExportResult {
    pub format: String,
    pub content: String,
    pub bytes: usize,
    pub summary: ExportSummaryView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficExportResponse {
    pub request_id: u64,
    pub generation: u64,
    pub result: Option<TrafficExportResult>,
    pub error: Option<TrafficFailure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrafficDetailEntry {
    pub id: u64,
    pub bytes: usize,
    pub detail: TrafficDetailView,
}

#[derive(Debug, Default)]
pub struct TrafficDetailCache {
    entries: VecDeque<TrafficDetailEntry>,
    bytes: usize,
    max_entries: usize,
    max_bytes: usize,
    insertions: u64,
    evictions: u64,
}

impl TrafficDetailCache {
    pub fn new() -> Self {
        Self {
            entries: VecDeque::new(),
            bytes: 0,
            max_entries: DETAIL_CACHE_MAX_ENTRIES,
            max_bytes: DETAIL_CACHE_MAX_BYTES,
            insertions: 0,
            evictions: 0,
        }
    }

    pub fn insert(&mut self, id: u64, detail: TrafficDetailView) -> bool {
        let bytes = detail.approx_bytes.max(1);
        if bytes > self.max_bytes {
            self.evictions = self.evictions.saturating_add(1);
            return false;
        }
        if let Some(index) = self.entries.iter().position(|entry| entry.id == id)
            && let Some(old) = self.entries.remove(index)
        {
            self.bytes = self.bytes.saturating_sub(old.bytes);
        }
        while self.entries.len() >= self.max_entries
            || self.bytes.saturating_add(bytes) > self.max_bytes
        {
            if let Some(old) = self.entries.pop_front() {
                self.bytes = self.bytes.saturating_sub(old.bytes);
                self.evictions = self.evictions.saturating_add(1);
            } else {
                break;
            }
        }
        self.entries
            .push_back(TrafficDetailEntry { id, bytes, detail });
        self.bytes = self.bytes.saturating_add(bytes);
        self.insertions = self.insertions.saturating_add(1);
        true
    }

    pub fn get(&self, id: u64) -> Option<&TrafficDetailView> {
        self.entries
            .iter()
            .find(|entry| entry.id == id)
            .map(|entry| &entry.detail)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn insertions(&self) -> u64 {
        self.insertions
    }

    pub fn evictions(&self) -> u64 {
        self.evictions
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.bytes = 0;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrafficCountersSnapshot {
    pub loaded_rows: u64,
    pub total: u64,
    pub live_received: u64,
    pub live_inserted: u64,
    pub live_filtered: u64,
    pub live_duplicates: u64,
    pub live_overflow: u64,
    pub pending_live: u64,
    pub cache_entries: u64,
    pub cache_bytes: u64,
    pub cache_insertions: u64,
    pub cache_evictions: u64,
    pub stale_responses: u64,
}

#[derive(Debug)]
pub struct TrafficUiState {
    pub filter: TrafficFilter,
    pub rows: Vec<TrafficRow>,
    row_ids: HashSet<u64>,
    pub max_rows: usize,
    pub page_limit: usize,
    pub next_cursor: Option<String>,
    pub total: u64,
    pub total_exact: bool,
    pub loaded_once: bool,
    pub loading: bool,
    pub loading_older: bool,
    pub older_loaded: bool,
    pub scan_limited: bool,
    pub error: Option<RedactedText>,
    pub generation: u64,
    request_counter: u64,
    pub active_request: Option<u64>,
    pub older_request: Option<u64>,
    pub detail_request: Option<u64>,
    pub export_request: Option<u64>,
    pub initial_requested: bool,
    pub pending_snapshot_refresh: bool,
    pub paused: bool,
    pub pending_live: u64,
    pub live_received: u64,
    pub live_inserted: u64,
    pub live_filtered: u64,
    pub live_duplicates: u64,
    pub live_overflow: u64,
    pub stream_gap: bool,
    pub last_dropped_full: u64,
    pub selected_id: Option<u64>,
    pub detail_cache: TrafficDetailCache,
    pub detail_loading: bool,
    pub detail_error: Option<RedactedText>,
    pub export_loading: bool,
    pub export: Option<TrafficExportResult>,
    pub export_error: Option<RedactedText>,
    pub live_batches: u64,
    pub query_count: u64,
    pub stale_responses: u64,
    pub last_query_rows: usize,
}

impl Default for TrafficUiState {
    fn default() -> Self {
        Self::new(MAX_TRAFFIC_ROWS_DEFAULT, DEFAULT_TRAFFIC_PAGE_LIMIT)
    }
}

impl TrafficUiState {
    pub fn new(max_rows: usize, page_limit: usize) -> Self {
        Self {
            filter: TrafficFilter::default(),
            rows: Vec::new(),
            row_ids: HashSet::new(),
            max_rows: max_rows.max(1),
            page_limit: page_limit.clamp(1, MAX_TRAFFIC_ENGINE_PAGE),
            next_cursor: None,
            total: 0,
            total_exact: true,
            loaded_once: false,
            loading: false,
            loading_older: false,
            older_loaded: false,
            scan_limited: false,
            error: None,
            generation: 1,
            request_counter: 0,
            active_request: None,
            older_request: None,
            detail_request: None,
            export_request: None,
            initial_requested: false,
            pending_snapshot_refresh: false,
            paused: false,
            pending_live: 0,
            live_received: 0,
            live_inserted: 0,
            live_filtered: 0,
            live_duplicates: 0,
            live_overflow: 0,
            stream_gap: false,
            last_dropped_full: 0,
            selected_id: None,
            detail_cache: TrafficDetailCache::new(),
            detail_loading: false,
            detail_error: None,
            export_loading: false,
            export: None,
            export_error: None,
            live_batches: 0,
            query_count: 0,
            stale_responses: 0,
            last_query_rows: 0,
        }
    }

    pub fn rendered_row_count(&self) -> usize {
        if self.rows.is_empty() && !self.loaded_once {
            10.min(self.page_limit.max(1))
        } else {
            self.rows.len()
        }
    }

    pub fn counters(&self) -> TrafficCountersSnapshot {
        TrafficCountersSnapshot {
            loaded_rows: self.rows.len() as u64,
            total: self.total,
            live_received: self.live_received,
            live_inserted: self.live_inserted,
            live_filtered: self.live_filtered,
            live_duplicates: self.live_duplicates,
            live_overflow: self.live_overflow,
            pending_live: self.pending_live,
            cache_entries: self.detail_cache.len() as u64,
            cache_bytes: self.detail_cache.bytes() as u64,
            cache_insertions: self.detail_cache.insertions(),
            cache_evictions: self.detail_cache.evictions(),
            stale_responses: self.stale_responses,
        }
    }

    pub(crate) fn alloc_request_id(&mut self) -> u64 {
        self.request_counter = self.request_counter.saturating_add(1);
        self.request_counter
    }

    pub fn begin_filter(&mut self, filter: TrafficFilter) {
        self.filter = filter;
        self.generation = self.generation.saturating_add(1);
        self.rows.clear();
        self.row_ids.clear();
        self.next_cursor = None;
        self.total = 0;
        self.total_exact = true;
        self.loaded_once = false;
        self.loading = false;
        self.loading_older = false;
        self.older_loaded = false;
        self.scan_limited = false;
        self.error = None;
        self.active_request = None;
        self.older_request = None;
        self.initial_requested = false;
        self.live_received = 0;
        self.live_inserted = 0;
        self.live_filtered = 0;
        self.live_duplicates = 0;
        self.live_overflow = 0;
        self.pending_live = 0;
        self.stream_gap = false;
        self.live_batches = 0;
        self.clear_sensitive();
    }

    pub fn prepare_query(
        &mut self,
        kind: TrafficQueryKind,
        limit: Option<usize>,
    ) -> Option<TrafficQueryRequest> {
        if kind == TrafficQueryKind::Older {
            if self.loading_older {
                return None;
            }
            let cursor = self.next_cursor.clone()?;
            let request_id = self.alloc_request_id();
            self.older_request = Some(request_id);
            self.loading_older = true;
            self.query_count = self.query_count.saturating_add(1);
            return Some(TrafficQueryRequest {
                request_id,
                generation: self.generation,
                kind,
                filter: self.filter.clone(),
                limit: limit
                    .unwrap_or(self.page_limit)
                    .clamp(1, MAX_TRAFFIC_ENGINE_PAGE),
                cursor: Some(cursor),
            });
        }
        let request_id = self.alloc_request_id();
        self.active_request = Some(request_id);
        self.loading = true;
        self.error = None;
        self.initial_requested = true;
        self.query_count = self.query_count.saturating_add(1);
        Some(TrafficQueryRequest {
            request_id,
            generation: self.generation,
            kind,
            filter: self.filter.clone(),
            limit: limit
                .unwrap_or(self.page_limit)
                .clamp(1, MAX_TRAFFIC_ENGINE_PAGE),
            cursor: None,
        })
    }

    pub fn prepare_detail(&mut self, id: u64) -> TrafficDetailRequest {
        self.clear_sensitive_for_selection();
        self.selected_id = Some(id);
        self.detail_loading = true;
        self.detail_error = None;
        let request_id = self.alloc_request_id();
        self.detail_request = Some(request_id);
        TrafficDetailRequest {
            request_id,
            generation: self.generation,
            id,
        }
    }

    pub fn prepare_export(&mut self, limit: Option<usize>) -> TrafficExportRequest {
        self.export = None;
        self.export_error = None;
        self.export_loading = true;
        let request_id = self.alloc_request_id();
        self.export_request = Some(request_id);
        TrafficExportRequest {
            request_id,
            generation: self.generation,
            filter: self.filter.clone(),
            limit,
        }
    }

    fn clear_sensitive_for_selection(&mut self) {
        self.detail_cache.clear();
        self.detail_loading = false;
        self.detail_error = None;
        self.detail_request = None;
        self.export = None;
        self.export_loading = false;
        self.export_error = None;
        self.export_request = None;
    }

    pub fn clear_sensitive(&mut self) {
        self.selected_id = None;
        self.clear_sensitive_for_selection();
    }

    pub fn close_detail(&mut self) {
        self.selected_id = None;
        self.clear_sensitive_for_selection();
    }

    pub fn detail(&self) -> Option<&TrafficDetailView> {
        let id = self.selected_id?;
        self.detail_cache.get(id)
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if !paused {
            self.pending_live = 0;
            self.pending_snapshot_refresh = true;
        }
    }

    fn clear_rows_for_new_page(&mut self) {
        self.rows.clear();
        self.row_ids.clear();
        self.next_cursor = None;
        self.total = 0;
        self.total_exact = true;
        self.older_loaded = false;
        self.loading_older = false;
        self.older_request = None;
        self.scan_limited = false;
    }

    pub fn apply_query_response(&mut self, response: TrafficQueryResponse) -> bool {
        if response.generation != self.generation {
            self.stale_responses = self.stale_responses.saturating_add(1);
            return false;
        }
        match response.kind {
            TrafficQueryKind::Older => {
                if self.older_request != Some(response.request_id) {
                    self.stale_responses = self.stale_responses.saturating_add(1);
                    return false;
                }
                self.older_request = None;
                self.loading_older = false;
                if let Some(error) = response.error {
                    let text = error.message.clone();
                    self.error = Some(text.clone());
                    self.last_query_rows = 0;
                    return true;
                }
                let Some(data) = response.data else {
                    self.error = Some(RedactedText::from_trusted_safe(
                        "traffic older query returned no data",
                    ));
                    return true;
                };
                self.merge_rows(data.rows, true);
                self.loaded_once = true;
                self.older_loaded = true;
                self.next_cursor = data.next_cursor;
                self.total = data.total.max(self.rows.len() as u64);
                self.total_exact = data.total_exact;
                self.scan_limited = data.scan_limited;
                self.error = None;
                self.last_query_rows = self.rows.len();
                true
            }
            kind => {
                if self.active_request != Some(response.request_id) {
                    self.stale_responses = self.stale_responses.saturating_add(1);
                    return false;
                }
                self.active_request = None;
                self.loading = false;
                if let Some(error) = response.error {
                    if matches!(kind, TrafficQueryKind::Initial | TrafficQueryKind::Filter) {
                        self.clear_rows_for_new_page();
                        self.loaded_once = true;
                    }
                    self.error = Some(error.message);
                    self.last_query_rows = 0;
                    return true;
                }
                let Some(data) = response.data else {
                    self.error = Some(RedactedText::from_trusted_safe(
                        "traffic query returned no data",
                    ));
                    return true;
                };
                let page_rows = data.rows.len();
                if matches!(kind, TrafficQueryKind::Initial | TrafficQueryKind::Filter) {
                    self.clear_rows_for_new_page();
                    self.next_cursor = data.next_cursor;
                    self.total = data.total;
                    self.total_exact = data.total_exact;
                    self.scan_limited = data.scan_limited;
                    self.merge_rows(data.rows, false);
                    self.older_loaded = false;
                    self.loaded_once = true;
                    self.stream_gap = false;
                } else {
                    // Manual refresh merges the newest page; previously loaded
                    // older pages and their cursor are preserved.
                    self.merge_rows(data.rows, false);
                    if !self.older_loaded {
                        self.next_cursor = data.next_cursor;
                    }
                    self.total = data.total.max(self.rows.len() as u64);
                    self.total_exact = data.total_exact;
                    self.scan_limited |= data.scan_limited;
                    self.loaded_once = true;
                    self.stream_gap = false;
                }
                self.error = None;
                self.last_query_rows = page_rows;
                true
            }
        }
    }

    pub fn apply_live_batch(&mut self, batch: TrafficLiveBatch) -> TrafficLiveOutcome {
        let mut outcome = TrafficLiveOutcome::default();
        let total_events = (batch.rows.len() as u64)
            .saturating_add(batch.lagged)
            .saturating_add(batch.overflow);
        if total_events == 0 {
            return outcome;
        }
        self.live_batches = self.live_batches.saturating_add(1);
        self.live_received = self.live_received.saturating_add(total_events);
        if self.paused {
            self.pending_live = self.pending_live.saturating_add(total_events);
            outcome.pending_while_paused = total_events;
            self.live_overflow = self
                .live_overflow
                .saturating_add(batch.lagged + batch.overflow);
            if batch.lagged + batch.overflow > 0 {
                self.stream_gap = true;
            }
            return outcome;
        }
        if batch.lagged + batch.overflow > 0 {
            self.live_overflow = self
                .live_overflow
                .saturating_add(batch.lagged + batch.overflow);
            self.stream_gap = true;
            self.total_exact = false;
            outcome.overflow = batch.lagged + batch.overflow;
        }
        for row in batch.rows {
            if !self.filter.matches_row(&row) {
                self.live_filtered = self.live_filtered.saturating_add(1);
                outcome.filtered = outcome.filtered.saturating_add(1);
                continue;
            }
            match self.insert_row(row) {
                InsertOutcome::Inserted => {
                    self.live_inserted = self.live_inserted.saturating_add(1);
                    outcome.inserted = outcome.inserted.saturating_add(1);
                    if self.total_exact {
                        self.total = self.total.saturating_add(1);
                    }
                }
                InsertOutcome::Duplicate => {
                    self.live_duplicates = self.live_duplicates.saturating_add(1);
                    outcome.duplicates = outcome.duplicates.saturating_add(1);
                }
            }
        }
        if self.stream_gap {
            self.total_exact = false;
        }
        self.total = self.total.max(self.rows.len() as u64);
        outcome
    }

    pub fn apply_detail_response(&mut self, response: TrafficDetailResponse) -> bool {
        if response.generation != self.generation || self.selected_id != Some(response.id) {
            self.stale_responses = self.stale_responses.saturating_add(1);
            return false;
        }
        if self.detail_request != Some(response.request_id) {
            self.stale_responses = self.stale_responses.saturating_add(1);
            return false;
        }
        self.detail_request = None;
        self.detail_loading = false;
        if let Some(error) = response.error {
            self.detail_error = Some(error.message);
            return true;
        }
        let Some(detail) = response.detail else {
            self.detail_error = Some(RedactedText::from_trusted_safe("请求详情不存在"));
            return true;
        };
        if let Some(row) = self.rows.iter_mut().find(|row| row.id == detail.id) {
            row.error = detail.error.clone();
        }
        self.detail_cache.clear();
        self.detail_cache.insert(detail.id, detail);
        self.detail_error = None;
        true
    }

    pub fn apply_export_response(&mut self, response: TrafficExportResponse) -> bool {
        if response.generation != self.generation
            || self.export_request != Some(response.request_id)
        {
            self.stale_responses = self.stale_responses.saturating_add(1);
            return false;
        }
        self.export_request = None;
        self.export_loading = false;
        if let Some(error) = response.error {
            self.export = None;
            self.export_error = Some(error.message);
            return true;
        }
        if let Some(result) = response.result {
            self.export_error = None;
            self.export = Some(result);
        } else {
            self.export = None;
            self.export_error = Some(RedactedText::from_trusted_safe("HAR 导出返回空结果"));
        }
        true
    }

    pub fn clear_after_clear_captures(&mut self) {
        self.rows.clear();
        self.row_ids.clear();
        self.next_cursor = None;
        self.total = 0;
        self.total_exact = true;
        self.loaded_once = true;
        self.loading = false;
        self.loading_older = false;
        self.older_loaded = false;
        self.scan_limited = false;
        self.error = None;
        self.active_request = None;
        self.older_request = None;
        self.stream_gap = false;
        self.pending_live = 0;
        self.clear_sensitive();
    }

    pub fn note_dropped_full(&mut self, dropped_total: u64) -> bool {
        if dropped_total > self.last_dropped_full {
            let delta = dropped_total - self.last_dropped_full;
            self.last_dropped_full = dropped_total;
            self.live_overflow = self.live_overflow.saturating_add(delta);
            self.stream_gap = true;
            self.total_exact = false;
            return true;
        }
        false
    }

    pub fn retention_capped(&self) -> bool {
        self.rows.len() >= self.max_rows && self.next_cursor.is_some()
    }

    fn merge_rows(&mut self, rows: Vec<TrafficRow>, older_page: bool) {
        for row in rows {
            if older_page && self.rows.len() >= self.max_rows {
                self.scan_limited = true;
                break;
            }
            let _ = self.insert_row(row);
        }
    }

    fn insert_row(&mut self, mut row: TrafficRow) -> InsertOutcome {
        if let Some(existing_index) = self.rows.iter().position(|existing| existing.id == row.id) {
            if row.error.is_none() {
                row.error = self.rows[existing_index].error.clone();
            }
            self.rows[existing_index] = row;
            return InsertOutcome::Duplicate;
        }
        let mut lo = 0usize;
        let mut hi = self.rows.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            if row.is_newer_than(&self.rows[mid]) {
                hi = mid;
            } else {
                lo = mid + 1;
            }
        }
        self.rows.insert(lo, row);
        let id = self.rows[lo].id;
        self.row_ids.insert(id);
        if self.rows.len() > self.max_rows
            && let Some(removed) = self.rows.pop()
        {
            self.row_ids.remove(&removed.id);
            self.live_overflow = self.live_overflow.saturating_add(1);
            self.stream_gap = true;
            self.total_exact = false;
        }
        InsertOutcome::Inserted
    }
}

enum InsertOutcome {
    Inserted,
    Duplicate,
}

pub fn cap_headers(headers: &[(String, String)]) -> (Vec<(String, String)>, bool) {
    let mut out = Vec::new();
    let mut truncated = headers.len() > DETAIL_HEADER_MAX_ENTRIES;
    for (name, value) in headers.iter().take(DETAIL_HEADER_MAX_ENTRIES) {
        let (name, cut_name) = truncate_utf8(name, DETAIL_HEADER_VALUE_MAX_BYTES);
        let (value, cut_value) = truncate_utf8(value, DETAIL_HEADER_VALUE_MAX_BYTES);
        if cut_name || cut_value {
            truncated = true;
        }
        out.push((name, value));
    }
    (out, truncated)
}

pub fn truncate_utf8(input: &str, max_bytes: usize) -> (String, bool) {
    if input.len() <= max_bytes {
        return (input.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = input[..end].to_string();
    out.push_str(&format!("\n… [UI truncated at {max_bytes} bytes]"));
    (out, true)
}

/// Bounded writer used for explicit HAR export (Lite/Engine HAR stream writer
/// is reused; the writer fails closed instead of unbounded memory growth).
pub struct BoundedVecWriter {
    pub bytes: Vec<u8>,
    max_bytes: usize,
}

impl BoundedVecWriter {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            bytes: Vec::new(),
            max_bytes,
        }
    }
}

impl std::io::Write for BoundedVecWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.bytes.len().saturating_add(buf.len()) > self.max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!(
                    "HAR export exceeds bounded limit of {} bytes",
                    self.max_bytes
                ),
            ));
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Lite-compatible cURL argv/command builder (POSIX single-quote quoting,
/// Host ambiguity rejection, body-state/truncation fail-closed, no `@file`
/// header ambiguity). Mirrors `minimal/web/curl.js` safety rules without JS.
pub fn build_curl_command(detail: &TrafficDetailView, shell: &str) -> Result<String, String> {
    if shell != "sh" && shell != "zsh" {
        return Err("unsupported target shell; choose sh or zsh".into());
    }
    let argv = build_curl_argv(detail)?;
    let mut parts = Vec::with_capacity(argv.len());
    for value in &argv {
        parts.push(shell_quote(value).ok_or_else(|| {
            "request contains NUL and cannot be shell-quoted unambiguously".to_string()
        })?);
    }
    Ok(parts.join(" "))
}

fn build_curl_argv(detail: &TrafficDetailView) -> Result<Vec<String>, String> {
    if detail.method.is_empty() {
        return Err("request method is missing or not text".into());
    }
    if detail.scheme.is_empty() || detail.host.is_empty() {
        return Err("request URL is incomplete".into());
    }
    if detail.req_headers.len() >= DETAIL_HEADER_MAX_ENTRIES {
        return Err("request headers were truncated by the UI cache limit; refusing to copy an incomplete command".into());
    }
    let host_headers: Vec<&str> = detail
        .req_headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("host"))
        .map(|(_, value)| value.as_str())
        .collect();
    if host_headers.len() > 1 {
        return Err(
            "multiple Host headers cannot be replayed unambiguously; refusing to copy".into(),
        );
    }
    let authority_host = if detail.host.starts_with('[') {
        detail.host.clone()
    } else if detail.host.contains(':') {
        format!("[{}]", detail.host)
    } else {
        detail.host.clone()
    };
    let mut authority = authority_host.clone();
    if let Some(value) = host_headers.first() {
        let (parsed_host, parsed_port) = parse_host_authority(value)?;
        let expected = detail.host.trim_matches(['[', ']']).to_ascii_lowercase();
        let actual = parsed_host.trim_matches(['[', ']']).to_ascii_lowercase();
        if expected != actual {
            return Err(format!(
                "Host header \"{value}\" differs from destination host \"{}\"; destination authority/port is ambiguous, refusing to copy",
                detail.host
            ));
        }
        if let Some(port) = parsed_port {
            authority = format!("{authority_host}:{port}");
        }
    }
    let mut argv = vec![
        "curl".to_string(),
        "--globoff".to_string(),
        "--request".to_string(),
        detail.method.clone(),
        "--url".to_string(),
        format!("{}://{}{}", detail.scheme, authority, detail.path),
    ];
    for (name, value) in &detail.req_headers {
        if name.is_empty() {
            return Err("request header name is empty".into());
        }
        let lower = name.to_ascii_lowercase();
        if lower == "content-length" {
            continue;
        }
        if lower == "x-proxybot-decoded-from" {
            return Err(
                "request body was decoded by ProxyBot; refusing to copy a modified request".into(),
            );
        }
        let line = if value.is_empty() {
            format!("{name};")
        } else {
            format!("{name}: {value}")
        };
        if line.starts_with('@') {
            return Err(
                "request header starts with @ and cannot be passed to curl unambiguously".into(),
            );
        }
        argv.push("--header".into());
        argv.push(line);
    }
    match detail.req_body_state.as_str() {
        "complete" => {
            let body = detail.req_body.as_ref().ok_or_else(|| {
                "request body is marked complete but is missing; refusing to copy".to_string()
            })?;
            if body.ui_truncated || body.truncated {
                return Err("request body capture is truncated or incomplete; refusing to copy an incomplete command".into());
            }
            if body.encoding != "utf8" {
                return Err(
                    "request body is not UTF-8 text; refusing to copy an incomplete command".into(),
                );
            }
            argv.push("--data-raw".into());
            argv.push(body.text.clone());
        }
        "none" => {
            if detail.req_body.is_some() {
                return Err(
                    "request body state is inconsistent with captured body; refusing to copy"
                        .into(),
                );
            }
        }
        "truncated" | "unavailable" => {
            return Err(format!(
                "request body was not captured completely ({}); refusing to copy an incomplete command",
                detail.req_body_state
            ));
        }
        _ => {
            return Err(
                "request body capture state is unknown; refusing to copy an incomplete command"
                    .into(),
            );
        }
    }
    for value in &argv {
        if value.contains('\0') {
            return Err(
                "request contains NUL or invalid Unicode and cannot be shell-quoted unambiguously"
                    .into(),
            );
        }
    }
    Ok(argv)
}

fn parse_host_authority(value: &str) -> Result<(String, Option<u16>), String> {
    if value.is_empty() || value != value.trim() {
        return Err(
            "Host header is empty or padded; refusing to copy an ambiguous destination".into(),
        );
    }
    if value
        .chars()
        .any(|ch| ch.is_whitespace() || matches!(ch, '/' | '?' | '#' | '@'))
    {
        return Err(
            "Host header cannot be parsed as an unambiguous authority; refusing to copy".into(),
        );
    }
    let (host, port_text) = if let Some(rest) = value.strip_prefix('[') {
        let end = rest.find(']').ok_or_else(|| {
            "Host header cannot be parsed as an unambiguous authority; refusing to copy".to_string()
        })?;
        let host = format!("[{}]", &rest[..end]);
        if !host[1..host.len() - 1]
            .chars()
            .all(|ch| ch.is_ascii_hexdigit() || matches!(ch, ':' | '.' | '%'))
        {
            return Err(
                "Host header cannot be parsed as an unambiguous authority; refusing to copy".into(),
            );
        }
        let tail = &rest[end + 1..];
        if tail.is_empty() {
            (host, None)
        } else if let Some(port) = tail.strip_prefix(':') {
            (host, Some(port.to_string()))
        } else {
            return Err(
                "Host header cannot be parsed as an unambiguous authority; refusing to copy".into(),
            );
        }
    } else if let Some((host, port)) = value.split_once(':') {
        if port.contains(':') || host.is_empty() {
            return Err(
                "Host header cannot be parsed as an unambiguous authority; refusing to copy".into(),
            );
        }
        (host.to_string(), Some(port.to_string()))
    } else {
        (value.to_string(), None)
    };
    let port = match port_text {
        Some(text) => {
            if text.is_empty() || text.len() > 5 || !text.chars().all(|ch| ch.is_ascii_digit()) {
                return Err(
                    "Host header cannot be parsed as an unambiguous authority; refusing to copy"
                        .into(),
                );
            }
            let port: u16 = text.parse().map_err(|_| {
                "Host header cannot be parsed as an unambiguous authority; refusing to copy"
                    .to_string()
            })?;
            if port == 0 {
                return Err(
                    "Host header cannot be parsed as an unambiguous authority; refusing to copy"
                        .into(),
                );
            }
            Some(port)
        }
        None => None,
    };
    Ok((host, port))
}

fn shell_quote(value: &str) -> Option<String> {
    if value.contains('\0') {
        return None;
    }
    Some(format!("'{}'", value.replace('\'', "'\\''")))
}

pub fn export_summary_from_metadata(meta: &proxybot_engine::HarMetadata) -> ExportSummaryView {
    ExportSummaryView {
        scope: meta.scope.clone(),
        host: meta.host.clone(),
        total: meta.total.max(0) as u64,
        exported: meta.exported as u64,
        row_limit: meta.row_limit.map(|value| value as u64),
        retention_max_rows: meta.retention_max_rows.max(0) as u64,
        storage_limit_bytes: meta.body_truncation.storage_limit_bytes as u64,
        truncated_request_bodies: meta.body_truncation.truncated_request_bodies.max(0) as u64,
        truncated_response_bodies: meta.body_truncation.truncated_response_bodies.max(0) as u64,
    }
}

pub fn cursor_from_row(row: &TrafficRow) -> Option<PageCursor> {
    if row.ts_ms < 0 || row.id > i64::MAX as u64 {
        return None;
    }
    Some(PageCursor {
        ts: row.ts_ms,
        id: row.id as i64,
    })
}

#[cfg(test)]
mod time_format_tests {
    use super::format_time_ms_with;

    #[test]
    fn traffic_time_uses_local_wall_clock_and_preserves_milliseconds() {
        let label = format_time_ms_with(1_704_067_199_123, |seconds| {
            assert_eq!(seconds, 1_704_067_199);
            Some((7, 59, 59))
        });

        assert_eq!(label, "07:59:59.123");
    }

    #[test]
    fn traffic_time_falls_back_to_utc_when_local_conversion_fails() {
        let label = format_time_ms_with(1_704_067_199_123, |_| None);

        assert_eq!(label, "23:59:59.123");
    }
}
