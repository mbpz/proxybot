//! Lite CLI wrapper over the engine-owned WireGuard daemon process runtime.

use anyhow::{Context, Result};
#[allow(unused_imports)]
pub use proxybot_engine::gateway::wireguard_daemon::{
    is_running, DaemonState, WireGuardDaemonStatus, WireGuardStartOutcome, WireGuardStopOutcome,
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

pub fn run_daemon(args: DaemonArgs) -> Result<()> {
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

pub fn start_detached(
    options: proxybot_engine::gateway::transport::WireGuardOptions,
    policy: &proxybot_engine::gateway::transport::TrafficPolicy,
) -> Result<()> {
    let program = std::env::current_exe().context("resolve proxybot executable")?;
    let outcome =
        proxybot_engine::gateway::wireguard_daemon::start_detached(&program, options, policy)?;
    println!("gateway started (WireGuard)");
    println!("  backend WireGuard (Release Candidate, opt-in)");
    println!("  instance {}  pid {}", outcome.instance_id, outcome.pid);
    if let Some(addr) = outcome.listen_addr {
        println!("  UDP {addr}");
    }
    println!("  peers {}", outcome.peers);
    Ok(())
}

pub fn stop_detached() -> Result<bool> {
    match proxybot_engine::gateway::wireguard_daemon::stop_detached()? {
        WireGuardStopOutcome::NotRunning => Ok(false),
        WireGuardStopOutcome::StaleOrUnowned => {
            println!("gateway state stale or unowned; no process signalled");
            Ok(true)
        }
        WireGuardStopOutcome::Stopped => {
            println!("gateway stopped (WireGuard)");
            Ok(true)
        }
    }
}

fn status_lines(record: &DaemonState, alive: bool) -> Vec<String> {
    let mut lines = vec![
        format!(
            "gateway: {}",
            if alive {
                record.health.as_str()
            } else {
                "stale"
            }
        ),
        format!(
            "  transport wireguard  instance {}  pid {}  UDP {:?}",
            record.instance_id, record.pid, record.listen_addr
        ),
        "  backend WireGuard (Release Candidate, opt-in)".to_string(),
        format!(
            "  policy block_quic={} {}",
            record.policy.block_quic,
            record.traffic.policy_summary()
        ),
        format!("  traffic {}", record.traffic.counters_summary()),
        format!(
            "  peers {}  tcp active {} accepted {} completed {} dropped {}",
            record.peers.len(),
            record.tcp_active,
            record.tcp_accepted,
            record.tcp_completed,
            record.tcp_dropped
        ),
        format!(
            "  dns queries {} failures {}  rejected packets {}  ipv6 dropped {}",
            record.dns_queries, record.dns_failures, record.rejected_packets, record.ipv6_dropped
        ),
    ];
    if !alive {
        lines.push("  stale state: WireGuard daemon is not running or ownership changed".into());
    }
    if let Some(error) = &record.last_error {
        lines.push(format!("  error: {error}"));
    }
    lines
}

/// Print sanitized WireGuard status when a daemon state file exists.
pub fn print_status_if_present() -> Result<bool> {
    let Some(status) = proxybot_engine::gateway::wireguard_daemon::status_if_present() else {
        return Ok(false);
    };
    for line in status_lines(&status.state, status.alive) {
        println!("{line}");
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway_transport::{
        TrafficCounters, TrafficCountersStatus, TrafficObservability, TrafficPolicy,
        TransportTrafficPolicy,
    };

    fn dummy_state() -> DaemonState {
        DaemonState {
            pid: 12345,
            pid_command: "proxybot gateway wireguard-daemon".into(),
            pid_started: "Thu Jan 1 00:00:00 2026".into(),
            instance_id: "test".into(),
            started_at_ms: 0,
            transport: "wireguard".into(),
            listen_addr: None,
            health: "running".into(),
            server_public_key: String::new(),
            peers: Vec::new(),
            policy: TrafficPolicy::default(),
            traffic: TrafficObservability::default(),
            flow_evidence: proxybot_core::FlowEvidenceSnapshot::unavailable(),
            tcp_active: 0,
            tcp_accepted: 0,
            tcp_completed: 0,
            tcp_dropped: 0,
            http_captured: 0,
            https_captured: 0,
            dns_queries: 0,
            dns_relayed: 0,
            dns_failures: 0,
            rejected_packets: 0,
            ipv6_dropped: 0,
            udp_blocked: 0,
            quic_blocked: 0,
            other_dropped: 0,
            unsupported_protocol_dropped: 0,
            last_error: None,
            updated_at_ms: 0,
        }
    }

    fn explicit_traffic_state() -> DaemonState {
        let mut state = dummy_state();
        state.policy = TrafficPolicy::new(false);
        state.traffic = TrafficObservability {
            policy: TransportTrafficPolicy::wireguard(),
            counters: TrafficCounters {
                http_captured: Some(2),
                https_captured: Some(1),
                dns_queries: Some(3),
                dns_relayed: Some(2),
                dns_direct: Some(0),
                dns_failures: Some(1),
                udp_direct: Some(0),
                udp_blocked: Some(4),
                quic_direct: Some(0),
                quic_blocked: Some(2),
                ipv6_dropped: Some(1),
                other_dropped: Some(0),
                rejected_packets: Some(0),
            },
            counters_status: TrafficCountersStatus::Live,
            updated_at_ms: Some(1234),
        };
        state.http_captured = 2;
        state.https_captured = 1;
        state
    }

    #[test]
    fn status_lines_report_explicit_blocked_policy_and_no_fake_direct() {
        let state = explicit_traffic_state();
        let lines = status_lines(&state, true).join("\n");
        assert!(lines.contains("transport wireguard"));
        assert!(lines.contains(
            "policy block_quic=false http=captured/inspected https=captured/inspected tcp_other=blocked/uninspected dns=relay/uninspected udp=blocked/uninspected quic=blocked/uninspected ipv4_other=blocked/uninspected ipv6=blocked/uninspected"
        ));
        assert!(lines.contains("traffic status=live updated_at_ms=1234"));
        assert!(lines.contains("http_captured=2"));
        assert!(lines.contains("https_captured=1"));
        assert!(lines.contains("dns_relayed=2"));
        assert!(lines.contains("quic_blocked=2"));
        assert!(lines.contains("quic_direct=0"));
        assert!(!lines.contains("quic=direct"));
        assert!(!lines.contains("udp=direct"));

        let mut changed = state.clone();
        changed.policy = TrafficPolicy::new(true);
        let changed_lines = status_lines(&changed, true).join("\n");
        assert!(changed_lines.contains("policy block_quic=true"));
        assert!(changed_lines.contains("quic=blocked/uninspected"));
        assert!(!changed_lines.contains("quic=direct"));
    }

    #[test]
    fn legacy_status_lines_stay_unknown_and_not_direct() {
        let mut legacy = dummy_state();
        legacy.health = "running".into();
        let lines = status_lines(&legacy, false).join("\n");
        assert!(lines.contains("gateway: stale"));
        assert!(lines.contains("status=unknown updated_at_ms=unknown"));
        assert!(lines.contains("quic_blocked=unknown"));
        assert!(lines.contains("quic=unknown/unknown"));
        assert!(!lines.contains("quic=direct"));
        assert_eq!(
            legacy.policy,
            proxybot_engine::gateway::transport::TrafficPolicy::default()
        );
        assert_eq!(
            legacy.traffic,
            proxybot_engine::gateway::transport::TrafficObservability::default()
        );
    }
}
