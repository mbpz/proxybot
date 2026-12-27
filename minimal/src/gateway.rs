//! Lite CLI wrapper over the engine-owned legacy pf gateway platform module.

#[allow(unused_imports)]
pub use proxybot_engine::gateway::pf::{
    detect, render_rules, status, GatewayConfig, PfInstallOutcome, PfUninstallOutcome, ANCHOR,
    ANCHOR_FILE,
};

pub fn install(
    config: &GatewayConfig,
    data_dir: &std::path::Path,
    dry_run: bool,
) -> anyhow::Result<()> {
    let outcome = proxybot_engine::gateway::pf::install(config, data_dir, dry_run)?;
    if outcome.dry_run {
        println!("# {}\n{}", outcome.anchor_file, outcome.rules);
        println!(
            "# would run: sysctl -w net.inet.ip.forwarding=1 && pfctl -a {ANCHOR} -f {ANCHOR_FILE} && pfctl -e (already-enabled is OK)"
        );
    } else {
        println!(
            "gateway installed on {} ({}) with transparent port {}",
            outcome.interface, outcome.lan_ip, outcome.transparent_port
        );
    }
    Ok(())
}

pub fn uninstall(data_dir: &std::path::Path, dry_run: bool) -> anyhow::Result<()> {
    let outcome = proxybot_engine::gateway::pf::uninstall(data_dir, dry_run)?;
    if outcome.dry_run {
        println!(
            "# would run: pfctl -a {ANCHOR} -F all; rm -f {ANCHOR_FILE}; sysctl -w net.inet.ip.forwarding={}",
            outcome.previous_forwarding
        );
    } else {
        println!(
            "gateway removed (ip.forwarding restored to {})",
            outcome.previous_forwarding
        );
    }
    Ok(())
}
