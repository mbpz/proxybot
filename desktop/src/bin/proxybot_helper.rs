//! ProxyBot privileged helper executable (MIN-97).
//!
//! This binary is registered as an app-managed macOS LaunchDaemon through
//! `SMAppService` and launched by launchd as root. It accepts no command-line
//! arguments or modes: it only serves the fixed authenticated Unix-socket
//! protocol on `HELPER_SOCKET_PATH`. There is no arbitrary command, shell, file
//! write, path or argument interface.

#![allow(dead_code)]

#[path = "../host_service.rs"]
mod host_service;

#[path = "../rules_presets.rs"]
mod rules_presets;

#[cfg(target_os = "macos")]
#[path = "../helper_snapshot.rs"]
mod helper_snapshot;

#[cfg(target_os = "macos")]
#[path = "../helper_server.rs"]
mod helper_server;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn geteuid() -> u32;
}

fn main() {
    #[cfg(target_os = "macos")]
    {
        if std::env::args_os().len() != 1 {
            eprintln!("ProxyBotHelper: arguments are not accepted");
            std::process::exit(2);
        }
        if unsafe { geteuid() } != 0 {
            eprintln!("ProxyBotHelper: must be launched by launchd as root");
            std::process::exit(1);
        }
        if let Some(log_dir) = std::path::Path::new(host_service::HELPER_LOG_PATH).parent() {
            let _ = std::fs::create_dir_all(log_dir);
        }
        if let Err(error) =
            helper_server::run_helper_server(std::path::Path::new(host_service::HELPER_SOCKET_PATH))
        {
            // The error text contains only fixed/socket diagnostics, never the
            // pairing secret or a request auth token.
            eprintln!("ProxyBotHelper: {error}");
            std::process::exit(1);
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        eprintln!("ProxyBotHelper: only supported on macOS");
        std::process::exit(1);
    }
}
