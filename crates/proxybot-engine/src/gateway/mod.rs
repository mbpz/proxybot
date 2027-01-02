//! Shared, UI-free Gateway runtime (PB2-D1b3 / MIN-49; MIN-29 compatibility
//! boundary).
//!
//! Portable pieces (authenticated handoff key/signing registry, WireGuard peer
//! state/key lifecycle, sing-box config builder) build on all platforms where
//! they compile. The macOS Gateway platform stack (pf/TUN supervisor, launchd
//! service, WireGuard daemon process, status probes and transport backends) is
//! compiled only on macOS with explicit `cfg(target_os = "macos")` boundaries;
//! Windows never receives a fabricated Gateway implementation.
//!
//! Two explicit backends share the one Gateway instance: `SingBoxTransport` is
//! the **Beta compatibility** path (root, TUN/pf, launchd and a separately
//! installed GPL-3.0 sing-box binary that ProxyBot does not bundle), and
//! `WireGuardTransport` is the Rust-native **Release Candidate opt-in** path
//! (no root/TUN/pf/sing-box). `transport::LEGACY_DEFAULT_TRANSPORT` remains
//! `TransportId::SingBox` until the MIN-26 GA decision; no default switch is
//! made here. `lease` is the engine-owned host-wide exclusivity arbiter and
//! `doctor` is the non-printing typed compatibility/preflight report.

pub mod device_snapshot;
pub mod flow_collector;
pub mod handoff;
pub mod helper_service;
pub mod peer_admin;
pub mod singbox_config;
pub mod tun_addresses;
pub mod ui;
pub mod wireguard_peer;

#[cfg(target_os = "macos")]
pub mod doctor;
#[cfg(target_os = "macos")]
pub mod launchd;
#[cfg(target_os = "macos")]
pub mod lease;
#[cfg(target_os = "macos")]
pub mod pf;
#[cfg(target_os = "macos")]
pub mod run;
#[cfg(target_os = "macos")]
pub mod transport;
#[cfg(target_os = "macos")]
pub mod tun_capture;
#[cfg(target_os = "macos")]
pub mod wireguard_daemon;
#[cfg(target_os = "macos")]
pub mod wireguard_runtime;

/// Serializes unit tests that acquire the host-wide default Gateway lease or
/// transition gate (cargo runs tests in one binary on parallel threads).
#[cfg(all(test, target_os = "macos"))]
pub(crate) mod test_support {
    use std::sync::{Mutex, MutexGuard};

    static GATEWAY_LEASE_TEST_LOCK: Mutex<()> = Mutex::new(());

    pub(crate) fn serial_gateway_lease() -> MutexGuard<'static, ()> {
        GATEWAY_LEASE_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}
