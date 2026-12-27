//! Shared, UI-free Gateway runtime (PB2-D1b3 / MIN-49).
//!
//! Portable pieces (authenticated handoff key/signing registry, WireGuard peer
//! state/key lifecycle, sing-box config builder) build on all platforms where
//! they compile. The macOS Gateway Beta platform stack (pf/TUN supervisor,
//! launchd service, WireGuard daemon process, status probes and transport
//! backends) is compiled only on macOS with explicit `cfg(target_os = "macos")`
//! boundaries; Windows never receives a fabricated Gateway implementation.

pub mod handoff;
pub mod singbox_config;
pub mod ui;
pub mod wireguard_peer;

#[cfg(target_os = "macos")]
pub mod launchd;
#[cfg(target_os = "macos")]
pub mod pf;
#[cfg(target_os = "macos")]
pub mod run;
#[cfg(target_os = "macos")]
pub mod transport;
#[cfg(target_os = "macos")]
pub mod wireguard_daemon;
#[cfg(target_os = "macos")]
pub mod wireguard_runtime;
