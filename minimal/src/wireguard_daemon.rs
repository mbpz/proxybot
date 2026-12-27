//! Lite CLI wrapper over the engine-owned WireGuard daemon process runtime.

#[allow(unused_imports)]
pub use proxybot_engine::gateway::wireguard_daemon::{
    is_running, print_status_if_present, start_detached, stop_detached, DaemonState,
};

#[derive(clap::Args, Debug)]
pub struct DaemonArgs {
    #[arg(long)]
    pub state: std::path::PathBuf,
    #[arg(long, default_value = "127.0.0.1:8089")]
    pub handoff: std::net::SocketAddr,
    #[arg(long, default_value = "1.1.1.1:53")]
    pub dns_upstream: std::net::SocketAddr,
    #[arg(long, default_value = "0.0.0.0")]
    pub bind: std::net::IpAddr,
    #[arg(long)]
    pub block_quic: bool,
}

pub fn run_daemon(args: DaemonArgs) -> anyhow::Result<()> {
    proxybot_engine::gateway::wireguard_daemon::run_daemon(
        proxybot_engine::gateway::wireguard_daemon::DaemonOptions {
            state: args.state,
            handoff: args.handoff,
            dns_upstream: args.dns_upstream,
            bind: args.bind,
            block_quic: args.block_quic,
        },
    )
}
