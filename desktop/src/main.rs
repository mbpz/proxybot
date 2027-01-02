//! ProxyBot native desktop shell (PB2-D3) using the pinned Rune revision.
//!
//! The crate stays isolated from `minimal/`; Rune types are confined to the desktop UI modules
//! behind the `RuneUi` adapter. Core capture/persistence/gateway logic must not depend on Rune.

mod app;
mod bridge;
mod bundled_runtime;
mod ca_qr;
mod components;
mod d5_bridge;
mod d5_models;
mod d5_render_fixture;
mod diagnostics;
mod dialogs;
mod doctor;
mod engine_backend;
mod guide;
mod host_service;
mod lan;
mod lifecycle;
mod macos_events;
mod navigation;
mod product;
mod redaction;
mod rules_presets;
mod rune_ui;
mod theme;
mod traffic;
mod wizard;

#[cfg(test)]
mod d5_runtime_tests;
#[cfg(test)]
mod tests;

pub const RUNE_REV: &str = "fe9b5cfd5409a32d66958d3ecad4645197ae2c75";

fn main() {
    lifecycle::mark_process_start();
    if let Err(error) = rune_ui::RuneUi::run_native() {
        eprintln!("proxybot-desktop: {error}");
        std::process::exit(1);
    }
}
