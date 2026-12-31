//! `proxybot-core` — UI-free ProxyBot domain contracts (PB2-D1a / MIN-44).
//!
//! This crate is the shared vocabulary for the Lite CLI/embedded Web app and
//! future Rune desktop / engine consumers. It intentionally has no dependency
//! on Rune, axum, Web types, SQLite/connection types, sockets, the filesystem,
//! or Tokio: only `serde` (and `serde_json` in tests).
//!
//! PB2-D1a (this change) adds the domain types, command/query/event contracts,
//! and behavior fixtures. PB2-D1b will add `proxybot-engine` and migrate
//! `minimal/` to it; PB2-D1a does not modify `minimal/` or its dependency graph.

pub mod api;
pub mod contract;
pub mod error;
pub mod flow;
pub mod gateway;
pub mod identity;
pub mod observability;
pub mod request;
pub mod schema;
pub mod traffic;

pub use api::{
    AppRule, CaCertificate, DeleteDeviceResponse, RenameDeviceRequest, RulesDocument, SetupInfo,
    CA_CERT_CONTENT_DISPOSITION, CA_CERT_CONTENT_TYPE, CLEAR_CAPTURES_STATUS, RULES_UPDATED_BODY,
};
pub use contract::{Command, CommandResult, EventEnvelope, Query, QueryResponse};
pub use error::{CoreError, CoreErrorKind};
pub use flow::{
    EvidenceFreshness, EvidenceLayer, FlowClass, FlowClassCounter, FlowDirection,
    FlowEvidenceBuffer, FlowEvidenceCounters, FlowEvidenceSnapshot, FlowEvidenceSummary,
    FlowOutcome, FlowRecord, FlowTuple, IpProtocol, IpVersion, TupleKind,
};
pub use gateway::{
    empty_gateway_status, gateway_counters_view, gateway_flow_evidence_view,
    gateway_path_policy_view, gateway_traffic_policy_view, gateway_traffic_view,
    normalize_snapshot_freshness, peer_is_online, unsupported_gateway_status,
    wireguard_health_for_view, Capability, GatewayControlAction, GatewayControlOutcome,
    GatewayControlRequest, GatewayCountersView, GatewayFlowCountersView, GatewayFlowEvidenceView,
    GatewayHealth, GatewayLifecycleSnapshot, GatewayLifecycleView, GatewayPathPolicyView,
    GatewayPeerView, GatewayRecoverySnapshot, GatewayRecoveryView, GatewayRequestedPolicyView,
    GatewaySnapshot, GatewayStatus, GatewayTimelineEntry, GatewayTrafficPolicyView,
    GatewayTrafficView, GatewayUiStatus, PeerContext, PreflightReport, TransportCapabilities,
    TransportId, TransportMaturity, FLOW_EVIDENCE_SCOPE, PEER_ONLINE_WINDOW_MS,
};
pub use identity::{
    normalize_display_name, tun_identity_key, validate_notes, wireguard_identity_key, Confidence,
    DeviceRecord, DeviceResolution, DeviceStatus, DeviceTransport, IdentitySource, PeerIdentity,
    MAX_DISPLAY_NAME_CHARS, MAX_NOTES_CHARS,
};
pub use observability::{
    ws_frame_limit, TlsHost, WsFrameRecord, WsHost, DEFAULT_WS_FRAME_LIMIT, MAX_OBSERVABILITY_ROWS,
    MAX_WS_FRAME_LIMIT, MIN_WS_FRAME_LIMIT, TLS_HOSTS_LIMIT,
};
pub use request::{
    BodyView, ListFilter, PageCursor, RequestDetail, RequestPage, RequestSummary, SourceGroups,
    SourceSummary, DEFAULT_REQUEST_PAGE_LIMIT, MAX_BODY_BYTES, MAX_REQUEST_PAGE_LIMIT, MAX_ROWS,
};
pub use schema::{
    is_known_lite_table, lite_table_columns, ContractVersion, CONTRACT_VERSION,
    CORE_SCHEMA_VERSION, LITE_SCHEMA_TABLES, LITE_SQLITE_USER_VERSION, REQ_BODY_STATES,
};
pub use traffic::{
    TrafficCounters, TrafficCountersStatus, TrafficHandling, TrafficInspection,
    TrafficObservability, TrafficPathPolicy, TrafficPolicy, TransportTrafficPolicy,
};
