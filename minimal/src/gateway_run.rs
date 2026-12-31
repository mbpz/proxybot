//! Lite CLI wrapper over the engine-owned Gateway supervisor/lifecycle runtime.

use anyhow::Result;
use proxybot_engine::gateway::run as engine;

#[allow(unused_imports)]
pub use proxybot_engine::gateway::run::{
    preflight_singbox, singbox_active, supervisor_command, transport_snapshot, transport_status,
    web_status, GatewayStartOutcome, GatewayStatusDetails, GatewayStatusReport, GatewayStopOutcome,
    SingBoxWebStatus, StartOptions, SuperviseOptions,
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

pub fn supervise(args: SuperviseArgs) -> Result<()> {
    engine::supervise(SuperviseOptions {
        instance: args.instance,
        block_quic: args.block_quic,
        singbox: args.singbox,
        tun: args.tun,
        client_ip: args.client_ip,
        devices: args.devices,
    })
}

/// Print the human-readable result of an engine `start` outcome.
pub fn print_start_outcome(outcome: &GatewayStartOutcome) {
    for warning in outcome.warnings() {
        eprintln!("{warning}");
    }
    match outcome {
        GatewayStartOutcome::Started {
            instance_id,
            supervisor_pid,
            singbox_pid,
            interface,
            lan_cidr,
            tun,
            block_quic,
            log_dir,
            ..
        } => {
            println!("gateway started");
            println!("  backend SingBox (Beta compatibility; legacy default until MIN-26)");
            println!(
                "  instance {}  supervisor {}  sing-box {}",
                instance_id,
                supervisor_pid,
                singbox_pid.unwrap_or(0)
            );
            println!("  interface {}  LAN {}  TUN {}", interface, lan_cidr, tun);
            println!(
                "  QUIC/UDP 443: {}",
                if *block_quic { "blocked" } else { "direct" }
            );
            println!("  logs {}", log_dir.display());
        }
        GatewayStartOutcome::DelegatedToLaunchd { instance_id, .. } => {
            println!(
                "gateway started via launchd ({})",
                proxybot_engine::gateway::launchd::LABEL
            );
            println!("  backend SingBox (Beta compatibility; legacy default until MIN-26)");
            println!("  instance {}", instance_id.as_deref().unwrap_or("?"));
        }
    }
}

fn print_stop_outcome(outcome: &GatewayStopOutcome) {
    match outcome {
        GatewayStopOutcome::NotRunning => println!("gateway is not running"),
        GatewayStopOutcome::AlreadyStopped => println!("gateway is already stopped"),
        GatewayStopOutcome::Stopped { stale_recovery } => {
            if *stale_recovery {
                println!("gateway supervisor is not running; recovering stale state");
            }
            println!("gateway stopped (recovery: success)");
        }
    }
}

/// CLI stop wrapper: delegates to the engine and prints the typed outcome.
pub fn stop() -> Result<()> {
    let outcome = engine::stop()?;
    print_stop_outcome(&outcome);
    Ok(())
}

fn format_status_report(report: &GatewayStatusReport) -> Vec<String> {
    let mut lines = Vec::new();
    let details = match report {
        GatewayStatusReport::Stopped => {
            lines.push("gateway: stopped".into());
            return lines;
        }
        GatewayStatusReport::Present(details) => details,
    };
    lines.push(format!("gateway: {}", details.display));
    lines.push("  backend SingBox (Beta compatibility; legacy default until MIN-26)".into());
    lines.push(format!(
        "  instance {}  supervisor {}  sing-box {:?}",
        details.instance_id, details.supervisor_pid, details.singbox_pid
    ));
    lines.push(format!(
        "  heartbeat {}s ago  recovery {}",
        details.heartbeat_age_secs, details.recovery_status
    ));
    lines.push(format!("  policy {}", details.policy_summary));
    lines.push(format!("  traffic {}", details.counters_summary));
    lines.push(format!("  flow {}", details.flow_evidence.summary()));
    lines.push("  flow scope l3_l4_metadata_only (not application plaintext; no payload)".into());
    if let Some(error) = &details.flow_capture_error {
        lines.push(format!("  flow capture error: {error}"));
    }
    for error in &details.recovery_errors {
        lines.push(format!("  recovery error: {error}"));
    }
    if details.state == "recovery_failed" {
        lines.push("  retry: sudo proxybot gateway stop".into());
    }
    lines.push(format!(
        "  health tun={} ({}) child={} pf={} proxy={}",
        if details.tun_present { "up" } else { "absent" },
        details.tun_addr.as_deref().unwrap_or("no-ipv4"),
        if details.child_alive {
            "alive"
        } else {
            "missing"
        },
        if details.pf_active {
            "active"
        } else {
            "inactive"
        },
        if details.proxy_open { "ok" } else { "down" }
    ));
    match &details.current_network {
        Some(net) => {
            lines.push(format!(
                "  network {} {} {} (state expected {} {} {})",
                net.interface,
                net.lan_ip,
                net.lan_cidr,
                details.expected_interface,
                details.expected_lan_ip,
                details.expected_cidr
            ));
            if net.interface != details.expected_interface {
                lines.push("  stale state: network interface changed".into());
            } else if net.lan_cidr != details.expected_cidr {
                lines.push("  stale state: LAN CIDR changed".into());
            } else if !details.expected_lan_ip.is_empty() && net.lan_ip != details.expected_lan_ip {
                lines.push("  stale state: LAN IP changed".into());
            }
        }
        None => lines.push("  network unknown (Wi-Fi down or default route missing)".into()),
    }
    if let Some(code) = details.exit_code {
        lines.push(format!("  exit code {code}"));
    }
    if let Some(signal) = details.exit_signal {
        lines.push(format!("  exit signal {signal}"));
    }
    if let Some(reason) = &details.exit_reason {
        lines.push(format!("  exit reason {reason}"));
    }
    if !details.supervisor_alive && details.state == "running" {
        lines.push("  stale state: supervisor is not running".into());
    } else if details.supervisor_alive && !details.child_alive && details.state == "running" {
        lines.push("  stale state: sing-box is not running".into());
    } else if details.supervisor_alive && !details.tun_present && details.state == "running" {
        lines.push("  stale state: TUN interface is missing".into());
    } else if details.state == "running" && !details.pf_active {
        lines.push("  stale state: PF routing is not active".into());
    } else if details.network_changed && details.state == "running" {
        lines.push("  stale state: default network/CIDR changed or unavailable".into());
    } else if details.supervisor_alive && details.heartbeat_age_secs > 10 {
        lines.push("  stale state: heartbeat is old".into());
    }
    if details.launchd_service_installed {
        lines.push(format!(
            "  launchd service installed ({})",
            proxybot_engine::gateway::launchd::LABEL
        ));
    }
    lines.push(format!("  logs {}", details.log_dir));
    lines
}

/// CLI status wrapper: sets SIGPIPE behavior and prints the typed report.
pub fn status() -> Result<()> {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let report = engine::status()?;
    for line in format_status_report(&report) {
        println!("{line}");
    }
    Ok(())
}
