//! Lite CLI wrapper over the engine-owned launchd service runtime.

use anyhow::Context;
#[allow(unused_imports)]
pub use proxybot_engine::gateway::launchd::LABEL;
use std::path::PathBuf;

#[derive(clap::Args, Debug, Clone)]
pub struct ServiceArgs {
    #[arg(long)]
    pub block_quic: bool,
    #[arg(long)]
    pub singbox: PathBuf,
    /// TUN interface name (default: auto-select a free utun; prefers utun6).
    #[arg(long)]
    pub tun: Option<String>,
    #[arg(long, conflicts_with = "devices")]
    pub client_ip: Option<String>,
    #[arg(long)]
    pub devices: Option<PathBuf>,
}

#[derive(clap::Args, Debug, Clone)]
pub struct InstallServiceArgs {
    #[arg(long)]
    pub block_quic: bool,
    #[arg(long)]
    pub singbox: Option<PathBuf>,
    /// TUN interface name (default: auto-select a free utun; prefers utun6).
    #[arg(long)]
    pub tun: Option<String>,
    #[arg(long, conflicts_with = "devices")]
    pub client_ip: Option<String>,
    #[arg(long)]
    pub devices: Option<PathBuf>,
}

pub fn service_installed() -> bool {
    proxybot_engine::gateway::launchd::service_installed()
}

pub fn install(args: InstallServiceArgs) -> anyhow::Result<()> {
    let program = std::env::current_exe().context("resolve proxybot executable")?;
    let tun = proxybot_engine::gateway::tun_addresses::resolve_tun(args.tun.as_deref())?;
    let outcome = proxybot_engine::gateway::launchd::install(
        &program,
        proxybot_engine::gateway::launchd::InstallServiceOptions {
            block_quic: args.block_quic,
            singbox: args.singbox,
            tun,
            client_ip: args.client_ip,
            devices: args.devices,
        },
    )?;
    println!("installed LaunchDaemon {}", outcome.label);
    println!("  plist {}", outcome.plist_path);
    println!("  log   {}", outcome.log_file);
    println!("  start with: sudo proxybot gateway start (explicit; does not start at boot)");
    Ok(())
}

pub fn uninstall() -> anyhow::Result<()> {
    let outcome = proxybot_engine::gateway::launchd::uninstall()?;
    if outcome.service_not_loaded {
        println!(
            "LaunchDaemon {} is not loaded; nothing to boot out",
            outcome.label
        );
    }
    if outcome.plist_already_absent {
        println!(
            "LaunchDaemon plist {} is already absent",
            outcome.plist_path
        );
    }
    println!(
        "uninstalled LaunchDaemon {}; gateway network state was stopped",
        outcome.label
    );
    Ok(())
}

pub fn run_service(args: ServiceArgs) -> anyhow::Result<()> {
    let tun = proxybot_engine::gateway::tun_addresses::resolve_tun(args.tun.as_deref())?;
    proxybot_engine::gateway::launchd::run_service(
        proxybot_engine::gateway::launchd::ServiceOptions {
            block_quic: args.block_quic,
            singbox: args.singbox,
            tun,
            client_ip: args.client_ip,
            devices: args.devices,
        },
    )
}
