//! Lite CLI wrapper over the engine-owned launchd service runtime.

#[allow(unused_imports)]
pub use proxybot_engine::gateway::launchd::LABEL;
use std::path::PathBuf;

#[derive(clap::Args, Debug, Clone)]
pub struct ServiceArgs {
    #[arg(long)]
    pub block_quic: bool,
    #[arg(long)]
    pub singbox: PathBuf,
    #[arg(long, default_value = "utun6")]
    pub tun: String,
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
    #[arg(long, default_value = "utun6")]
    pub tun: String,
    #[arg(long, conflicts_with = "devices")]
    pub client_ip: Option<String>,
    #[arg(long)]
    pub devices: Option<PathBuf>,
}

impl From<ServiceArgs> for proxybot_engine::gateway::launchd::ServiceOptions {
    fn from(args: ServiceArgs) -> Self {
        Self {
            block_quic: args.block_quic,
            singbox: args.singbox,
            tun: args.tun,
            client_ip: args.client_ip,
            devices: args.devices,
        }
    }
}

impl From<InstallServiceArgs> for proxybot_engine::gateway::launchd::InstallServiceOptions {
    fn from(args: InstallServiceArgs) -> Self {
        Self {
            block_quic: args.block_quic,
            singbox: args.singbox,
            tun: args.tun,
            client_ip: args.client_ip,
            devices: args.devices,
        }
    }
}

pub fn service_installed() -> bool {
    proxybot_engine::gateway::launchd::service_installed()
}

pub fn install(args: InstallServiceArgs) -> anyhow::Result<()> {
    proxybot_engine::gateway::launchd::install(args.into())
}

pub fn uninstall() -> anyhow::Result<()> {
    proxybot_engine::gateway::launchd::uninstall()
}

pub fn run_service(args: ServiceArgs) -> anyhow::Result<()> {
    proxybot_engine::gateway::launchd::run_service(args.into())
}
