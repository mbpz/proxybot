//! ProxyBot native desktop shell (PB2-D3) using the pinned Rune revision.
//!
//! The crate stays isolated from `minimal/`; Rune types are confined to the desktop UI modules
//! behind the `RuneUi` adapter. Core capture/persistence/gateway logic must not depend on Rune.

mod app;
mod bridge;
mod components;
mod diagnostics;
mod dialogs;
mod engine_backend;
mod lifecycle;
mod navigation;
mod redaction;
mod rune_ui;
mod theme;
mod traffic;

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
