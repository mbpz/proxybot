//! Transport-neutral Gateway traffic policy and truthful counter DTOs.
//!
//! `None` in [`TrafficCounters`] means unknown/unavailable, never zero.
//! SingBox reports all `None` (it cannot read truthful per-class counters from
//! the external process); WireGuard fills every field from its runtime sample.

use serde::{Deserialize, Serialize};

use crate::gateway::GatewayHealth;

/// Transport-neutral traffic policy. Parity with Lite's R1 contract: only the
/// block-QUIC switch is configurable today.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficPolicy {
    #[serde(default)]
    pub block_quic: bool,
}

impl TrafficPolicy {
    pub const fn new(block_quic: bool) -> Self {
        Self { block_quic }
    }
}

/// Effective traffic handling exposed by a transport. Descriptive claim about
/// the running backend, not a promise of protocol decryption.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficHandling {
    Captured,
    Direct,
    Relay,
    Blocked,
    Unsupported,
    Unknown,
}

impl TrafficHandling {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Captured => "captured",
            Self::Direct => "direct",
            Self::Relay => "relay",
            Self::Blocked => "blocked",
            Self::Unsupported => "unsupported",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficInspection {
    Inspected,
    Uninspected,
    Unknown,
}

impl TrafficInspection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inspected => "inspected",
            Self::Uninspected => "uninspected",
            Self::Unknown => "unknown",
        }
    }
}

/// Handling plus inspection for one traffic class. QUIC and DNS are always
/// uninspected in the current contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficPathPolicy {
    pub handling: TrafficHandling,
    pub inspection: TrafficInspection,
}

impl Default for TrafficPathPolicy {
    fn default() -> Self {
        Self::unknown()
    }
}

impl TrafficPathPolicy {
    pub const fn captured() -> Self {
        Self {
            handling: TrafficHandling::Captured,
            inspection: TrafficInspection::Inspected,
        }
    }

    pub const fn direct() -> Self {
        Self {
            handling: TrafficHandling::Direct,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn relay() -> Self {
        Self {
            handling: TrafficHandling::Relay,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn blocked() -> Self {
        Self {
            handling: TrafficHandling::Blocked,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn unsupported() -> Self {
        Self {
            handling: TrafficHandling::Unsupported,
            inspection: TrafficInspection::Uninspected,
        }
    }

    pub const fn unknown() -> Self {
        Self {
            handling: TrafficHandling::Unknown,
            inspection: TrafficInspection::Unknown,
        }
    }

    pub fn summary(&self) -> String {
        format!("{}/{}", self.handling.as_str(), self.inspection.as_str())
    }
}

/// Explicit effective policy for the HTTP and non-HTTP traffic classes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransportTrafficPolicy {
    #[serde(default)]
    pub http: TrafficPathPolicy,
    #[serde(default)]
    pub https: TrafficPathPolicy,
    /// IPv4 TCP ports other than 80/443. This is not HTTP or HTTPS capture:
    /// the current sing-box backend forwards these directly and WireGuard
    /// drops them. A later capture implementation must change this explicitly.
    #[serde(default)]
    pub tcp_other: TrafficPathPolicy,
    #[serde(default)]
    pub dns: TrafficPathPolicy,
    #[serde(default)]
    pub udp: TrafficPathPolicy,
    #[serde(default)]
    pub quic: TrafficPathPolicy,
    /// IPv4 protocols other than TCP and UDP (for example ICMP). No current
    /// backend exposes a supported inspection path for these packets.
    #[serde(default)]
    pub ipv4_other: TrafficPathPolicy,
    #[serde(default)]
    pub ipv6: TrafficPathPolicy,
}

impl Default for TransportTrafficPolicy {
    fn default() -> Self {
        Self::unknown()
    }
}

impl TransportTrafficPolicy {
    pub fn unknown() -> Self {
        Self {
            http: TrafficPathPolicy::unknown(),
            https: TrafficPathPolicy::unknown(),
            tcp_other: TrafficPathPolicy::unknown(),
            dns: TrafficPathPolicy::unknown(),
            udp: TrafficPathPolicy::unknown(),
            quic: TrafficPathPolicy::unknown(),
            ipv4_other: TrafficPathPolicy::unknown(),
            ipv6: TrafficPathPolicy::unknown(),
        }
    }

    /// Sing-box compatibility policy: HTTP/HTTPS captured; other IPv4 TCP,
    /// DNS and other UDP forwarded directly+uninspected; QUIC direct unless
    /// blocked (never reported direct when blocked); IPv4 protocols outside
    /// TCP/UDP unknown. IPv6 is routed into the TUN when a LAN IPv6 prefix is
    /// available, but phone-level IPv6 gateway/RA reachability and complete
    /// bypass coverage are not yet proven, so IPv6 is reported unknown rather
    /// than unsupported, direct or captured.
    pub fn singbox(block_quic: bool) -> Self {
        Self {
            http: TrafficPathPolicy::captured(),
            https: TrafficPathPolicy::captured(),
            tcp_other: TrafficPathPolicy::direct(),
            dns: TrafficPathPolicy::direct(),
            udp: TrafficPathPolicy::direct(),
            quic: if block_quic {
                TrafficPathPolicy::blocked()
            } else {
                TrafficPathPolicy::direct()
            },
            ipv4_other: TrafficPathPolicy::unknown(),
            ipv6: TrafficPathPolicy::unknown(),
        }
    }

    /// Native WireGuard policy: IPv4 TCP/80+443 captured; DNS relayed to the
    /// configured upstream; other IPv4 TCP, all other UDP (incl. QUIC),
    /// non-TCP/UDP IPv4 and IPv6 fail-closed blocked; never inspected.
    pub fn wireguard() -> Self {
        Self {
            http: TrafficPathPolicy::captured(),
            https: TrafficPathPolicy::captured(),
            tcp_other: TrafficPathPolicy::blocked(),
            dns: TrafficPathPolicy::relay(),
            udp: TrafficPathPolicy::blocked(),
            quic: TrafficPathPolicy::blocked(),
            ipv4_other: TrafficPathPolicy::blocked(),
            ipv6: TrafficPathPolicy::blocked(),
        }
    }

    pub fn summary(&self) -> String {
        format!(
            "http={} https={} tcp_other={} dns={} udp={} quic={} ipv4_other={} ipv6={}",
            self.http.summary(),
            self.https.summary(),
            self.tcp_other.summary(),
            self.dns.summary(),
            self.udp.summary(),
            self.quic.summary(),
            self.ipv4_other.summary(),
            self.ipv6.summary()
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrafficCountersStatus {
    Live,
    Stale,
    Unknown,
    Unavailable,
}

impl TrafficCountersStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Stale => "stale",
            Self::Unknown => "unknown",
            Self::Unavailable => "unavailable",
        }
    }
}

/// Truthful per-class counters. `None` means unknown/unavailable, never zero.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficCounters {
    #[serde(default)]
    pub http_captured: Option<u64>,
    #[serde(default)]
    pub https_captured: Option<u64>,
    #[serde(default)]
    pub dns_queries: Option<u64>,
    #[serde(default)]
    pub dns_relayed: Option<u64>,
    #[serde(default)]
    pub dns_direct: Option<u64>,
    #[serde(default)]
    pub dns_failures: Option<u64>,
    #[serde(default)]
    pub udp_direct: Option<u64>,
    #[serde(default)]
    pub udp_blocked: Option<u64>,
    #[serde(default)]
    pub quic_direct: Option<u64>,
    #[serde(default)]
    pub quic_blocked: Option<u64>,
    #[serde(default)]
    pub ipv6_dropped: Option<u64>,
    #[serde(default)]
    pub other_dropped: Option<u64>,
    #[serde(default)]
    pub rejected_packets: Option<u64>,
}

fn count_text(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "unknown".into())
}

impl TrafficCounters {
    pub fn summary(&self) -> String {
        format!(
            "http_captured={} https_captured={} dns_queries={} dns_relayed={} dns_direct={} dns_failures={} udp_direct={} udp_blocked={} quic_direct={} quic_blocked={} ipv6_dropped={} other_dropped={} rejected_packets={}",
            count_text(self.http_captured),
            count_text(self.https_captured),
            count_text(self.dns_queries),
            count_text(self.dns_relayed),
            count_text(self.dns_direct),
            count_text(self.dns_failures),
            count_text(self.udp_direct),
            count_text(self.udp_blocked),
            count_text(self.quic_direct),
            count_text(self.quic_blocked),
            count_text(self.ipv6_dropped),
            count_text(self.other_dropped),
            count_text(self.rejected_packets)
        )
    }
}

/// Unified policy + counters + freshness view used by both transports.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrafficObservability {
    #[serde(default)]
    pub policy: TransportTrafficPolicy,
    #[serde(default)]
    pub counters: TrafficCounters,
    #[serde(default = "default_counters_status")]
    pub counters_status: TrafficCountersStatus,
    #[serde(default)]
    pub updated_at_ms: Option<i64>,
}

fn default_counters_status() -> TrafficCountersStatus {
    TrafficCountersStatus::Unknown
}

impl Default for TrafficObservability {
    fn default() -> Self {
        Self {
            policy: TransportTrafficPolicy::default(),
            counters: TrafficCounters::default(),
            counters_status: TrafficCountersStatus::Unknown,
            updated_at_ms: None,
        }
    }
}

impl TrafficObservability {
    /// SingBox cannot obtain truthful per-class counters: every field stays
    /// `None` and the status is `unknown`; its policy is still explicit.
    pub fn singbox(block_quic: bool) -> Self {
        Self {
            policy: TransportTrafficPolicy::singbox(block_quic),
            counters: TrafficCounters::default(),
            counters_status: TrafficCountersStatus::Unknown,
            updated_at_ms: None,
        }
    }

    /// Pure projection of a WireGuard runtime sample. The caller fills the
    /// counters from its snapshot; this maps the health to the counter status
    /// exactly as Lite's `TrafficObservability::wireguard` does.
    pub fn wireguard(
        counters: TrafficCounters,
        health: GatewayHealth,
        traffic_updated_at_ms: i64,
    ) -> Self {
        let counters_status = match health {
            GatewayHealth::Running => TrafficCountersStatus::Live,
            GatewayHealth::Stopped | GatewayHealth::Exited | GatewayHealth::Stale => {
                TrafficCountersStatus::Stale
            }
            GatewayHealth::Starting
            | GatewayHealth::Stopping
            | GatewayHealth::RecoveryFailed
            | GatewayHealth::Unsupported
            | GatewayHealth::Unknown => TrafficCountersStatus::Unavailable,
        };
        Self {
            policy: TransportTrafficPolicy::wireguard(),
            counters,
            counters_status,
            updated_at_ms: (traffic_updated_at_ms > 0).then_some(traffic_updated_at_ms),
        }
    }

    /// A live WireGuard snapshot becomes stale when the runtime is no longer
    /// alive or healthy; other statuses are left untouched.
    pub fn mark_stale_if_not_running(&mut self, alive: bool, health: GatewayHealth) {
        if self.counters_status == TrafficCountersStatus::Live
            && (!alive || health != GatewayHealth::Running)
        {
            self.counters_status = TrafficCountersStatus::Stale;
        }
    }

    pub fn policy_summary(&self) -> String {
        self.policy.summary()
    }

    pub fn counters_summary(&self) -> String {
        format!(
            "status={} updated_at_ms={} {}",
            self.counters_status.as_str(),
            self.updated_at_ms
                .map(|value| value.to_string())
                .unwrap_or_else(|| "unknown".into()),
            self.counters.summary()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn singbox_reports_other_ipv4_classes_without_claiming_capture() {
        let policy = TransportTrafficPolicy::singbox(false);
        assert_eq!(policy.http, TrafficPathPolicy::captured());
        assert_eq!(policy.https, TrafficPathPolicy::captured());
        assert_eq!(policy.tcp_other, TrafficPathPolicy::direct());
        assert_eq!(policy.ipv4_other, TrafficPathPolicy::unknown());
        assert_ne!(policy.tcp_other.handling, TrafficHandling::Captured);
        assert_ne!(policy.ipv4_other.inspection, TrafficInspection::Inspected);
    }

    #[test]
    fn wireguard_reports_other_ipv4_classes_blocked() {
        let policy = TransportTrafficPolicy::wireguard();
        assert_eq!(policy.tcp_other, TrafficPathPolicy::blocked());
        assert_eq!(policy.ipv4_other, TrafficPathPolicy::blocked());
        assert_eq!(policy.tcp_other.inspection, TrafficInspection::Uninspected);
        assert_eq!(policy.ipv4_other.inspection, TrafficInspection::Uninspected);
    }

    #[test]
    fn legacy_policy_json_defaults_new_classes_to_unknown() {
        let legacy = r#"{
            "http": {"handling": "captured", "inspection": "inspected"}
        }"#;
        let policy: TransportTrafficPolicy = serde_json::from_str(legacy).unwrap();
        assert_eq!(policy.http, TrafficPathPolicy::captured());
        assert_eq!(policy.tcp_other, TrafficPathPolicy::unknown());
        assert_eq!(policy.ipv4_other, TrafficPathPolicy::unknown());
        assert_eq!(policy.https, TrafficPathPolicy::unknown());
    }

    #[test]
    fn policy_summary_names_the_other_ipv4_classes() {
        let singbox = TransportTrafficPolicy::singbox(false).summary();
        assert!(singbox.contains("tcp_other=direct/uninspected"));
        assert!(singbox.contains("ipv4_other=unknown/unknown"));

        let wireguard = TransportTrafficPolicy::wireguard().summary();
        assert!(wireguard.contains("tcp_other=blocked/uninspected"));
        assert!(wireguard.contains("ipv4_other=blocked/uninspected"));
        assert!(!wireguard.contains("tcp_other=captured"));
    }
}
