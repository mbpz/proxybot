//! Lite CLI wrapper over the engine-owned Gateway supervisor/lifecycle runtime.

#[allow(unused_imports)]
pub use proxybot_engine::gateway::run::{
    preflight_singbox, singbox_active, start, status, stop, transport_snapshot, transport_status,
    web_status, SingBoxWebStatus,
};

#[derive(clap::Args, Debug, Clone)]
pub struct SuperviseArgs {
    #[arg(long)]
    pub instance: String,
    #[arg(long)]
    pub block_quic: bool,
    #[arg(long)]
    pub singbox: std::path::PathBuf,
    #[arg(long, default_value = "utun6")]
    pub tun: String,
    #[arg(long)]
    pub client_ip: Option<String>,
    #[arg(long)]
    pub devices: Option<std::path::PathBuf>,
}

pub fn supervise(args: SuperviseArgs) -> anyhow::Result<()> {
    proxybot_engine::gateway::run::supervise(proxybot_engine::gateway::run::SuperviseOptions {
        instance: args.instance,
        block_quic: args.block_quic,
        singbox: args.singbox,
        tun: args.tun,
        client_ip: args.client_ip,
        devices: args.devices,
    })
}
