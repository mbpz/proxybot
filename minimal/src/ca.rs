//! Lite adapter for CA generation/loading owned by `proxybot-engine`.
//!
//! `ca.pem` / `ca.key` lifecycle, validation and permissions live in
//! `proxybot_engine::runtime::ca`; Lite keeps the existing module path for
//! `main.rs` and Gateway/WireGuard test helpers.

pub use proxybot_engine::runtime::ca::{issuer, load_or_create};
