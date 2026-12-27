//! UI-free capture/CA/transparent runtime owned by `proxybot-engine` (MIN-48).
//!
//! Assets in this module:
//! * [`ca`]: root CA generation/loading/validation (`ca.pem`/`ca.key`).
//! * [`ca_page`]: optional public LAN CA download page owned by the runtime
//!   (only `GET /` and `GET /ca.crt`; never `ca.key` or peer/handoff secrets).
//! * [`handoff`]: transport-neutral authenticated gateway handoff boundary.
//! * [`capture`]: Hudsucker HTTP/WS/TLS capture handler and engine sink.
//! * [`transparent`]: transparent HTTP/TLS/adapter listener with bounded
//!   connection/timeout accounting.
//! * [`server`]: start/stop/shutdown/join lifecycle for explicit proxy +
//!   transparent listeners and CA, with port release.
//!
//! The Web UI / static frontend (axum) and the platform Gateway/WireGuard
//! runtime stay outside this crate; Lite injects host configuration and
//! implements [`handoff::HandoffProvider`] for its gateway handoff type.

pub mod ca;
pub mod ca_page;
pub mod capture;
pub mod handoff;
pub mod server;
pub mod transparent;
