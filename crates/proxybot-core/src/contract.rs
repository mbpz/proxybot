//! Typed command/query/event contract for the future shared engine.
//!
//! These enums are an in-process vocabulary for PB2-D1b's `proxybot-engine`.
//! They intentionally carry no transport/runtime types. `Query::web_route`
//! documents the Lite Web API or CLI read each variant mirrors today.

use serde::{Deserialize, Serialize};

use crate::api::{DeleteDeviceResponse, SetupInfo};
use crate::gateway::{GatewayControlOutcome, GatewayControlRequest, GatewayUiStatus};
use crate::identity::DeviceRecord;
use crate::observability::{TlsHost, WsFrameRecord, WsHost};
use crate::request::{ListFilter, PageCursor, RequestDetail, RequestPage, SourceGroups};
use crate::request::{DEFAULT_REQUEST_PAGE_LIMIT, MAX_REQUEST_PAGE_LIMIT};

/// Read-side requests. Returning DTOs (not store/runtime handles) is the
/// boundary that keeps both Lite and Rune adapters independent of SQLite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    Setup,
    ListRequests {
        filter: ListFilter,
        limit: usize,
        cursor: Option<PageCursor>,
    },
    RequestDetail {
        id: i64,
    },
    Sources,
    ListDevices,
    Device {
        device_id: String,
    },
    GatewayStatus,
    WsHosts,
    WsFrames {
        host: String,
        limit: usize,
    },
    TlsHosts,
}

impl Query {
    /// `GET /api/requests` with its default page size.
    pub fn list_requests(filter: ListFilter) -> Self {
        Self::ListRequests {
            filter,
            limit: DEFAULT_REQUEST_PAGE_LIMIT,
            cursor: None,
        }
    }

    /// The legacy HTTP endpoint (or CLI read) this query mirrors.
    pub fn web_route(&self) -> &'static str {
        match self {
            Self::Setup => "GET /api/setup",
            Self::ListRequests { .. } => "GET /api/requests",
            Self::RequestDetail { .. } => "GET /api/requests/{id}",
            Self::Sources => "GET /api/devices",
            Self::ListDevices => "GET /api/registry/devices",
            Self::Device { .. } => "GET /api/registry/devices/{id}",
            Self::GatewayStatus => "GET /api/gateway/status",
            Self::WsHosts => "GET /api/ws/hosts",
            Self::WsFrames { .. } => "GET /api/ws",
            Self::TlsHosts => "GET /api/tls/hosts",
        }
    }

    /// Clamp rule for a page query; `None` for queries that take no page size.
    /// Lite clamps request limits to 1..=1000 and defaults them to 200.
    pub fn page_limit(&self) -> Option<usize> {
        match self {
            Self::ListRequests { limit, .. } => Some((*limit).clamp(1, MAX_REQUEST_PAGE_LIMIT)),
            Self::WsFrames { limit, .. } => {
                Some(crate::observability::ws_frame_limit(Some(*limit)))
            }
            _ => None,
        }
    }
}

/// Write-side commands that already exist in Lite. Runtime lifecycle commands
/// (gateway start/stop, proxy listeners, CA mutation) are deliberately not in
/// PB2-D1a's core contract; they belong to the engine phase.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    ClearCaptures,
    RenameDevice {
        device_id: String,
        display_name: String,
        notes: Option<String>,
    },
    RevokeDevice {
        device_id: String,
    },
    DeleteDevice {
        device_id: String,
    },
    /// Typed Gateway start/stop. Engine adapters inject the host control
    /// provider; this command cannot spawn an arbitrary process by itself.
    GatewayControl {
        request: GatewayControlRequest,
    },
}

impl Command {
    /// The legacy HTTP endpoint this command mirrors.
    pub fn web_route(&self) -> &'static str {
        match self {
            Self::ClearCaptures => "POST /api/clear",
            Self::RenameDevice { .. } => "POST /api/registry/devices/{id}/rename",
            Self::RevokeDevice { .. } => "POST /api/registry/devices/{id}/revoke",
            Self::DeleteDevice { .. } => "POST /api/registry/devices/{id}/delete",
            Self::GatewayControl { .. } => "ENGINE /gateway/control",
        }
    }
}

/// Results for the commands above. Cleared returns Lite's 204/empty body;
/// rename/revoke return the updated device row; delete returns its JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandResult {
    CapturesCleared,
    Device(Box<DeviceRecord>),
    DeviceDeleted(DeleteDeviceResponse),
    GatewayControl(GatewayControlOutcome),
}

/// Query responses, keyed by the query shape the adapter sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryResponse {
    Setup(SetupInfo),
    Requests(RequestPage),
    Request(Option<RequestDetail>),
    Sources(SourceGroups),
    Devices(Vec<DeviceRecord>),
    Device(Option<DeviceRecord>),
    GatewayStatus(GatewayUiStatus),
    WsHosts(Vec<WsHost>),
    WsFrames(Vec<WsFrameRecord>),
    TlsHosts(Vec<TlsHost>),
}

/// The two JSON envelopes Lite broadcasts on its SSE channel (`/api/stream`).
/// WebSocket notifications pass every filter; request rows obey `ListFilter`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum EventEnvelope {
    Request {
        request: Box<crate::request::RequestSummary>,
    },
    Ws {
        host: String,
    },
}

impl EventEnvelope {
    /// `GET /api/stream?<ListFilter>` filter contract: request envelopes use
    /// the same predicate as `/api/requests`; non-request notifications always
    /// pass through.
    pub fn passes_filter(&self, filter: &ListFilter) -> bool {
        match self {
            Self::Request { request } => filter.matches(request),
            Self::Ws { .. } => true,
        }
    }
}
