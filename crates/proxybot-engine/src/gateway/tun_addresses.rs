//! Isolated TUN addresses and pf rules shared by the Wi-Fi-only SingBox
//! Gateway supervisor, status/recovery and root validation smoke (MIN-86 WP5).
//!
//! The IPv6 TUN pair uses a dedicated ULA `/126` that is not expected to
//! collide with a LAN's RA/global prefix. It is only a local point-to-point
//! transport address for packets routed into the TUN; it is not advertised to
//! the phone and does not claim phone-level IPv6 gateway reachability.

pub const TUN_IPV4_LOCAL: &str = "10.255.0.1";
pub const TUN_IPV4_PEER: &str = "10.255.0.2";

/// Dedicated ULA pair for the ProxyBot TUN (fd50:726f:7879::/126).
pub const TUN_IPV6_LOCAL: &str = "fd50:726f:7879::1";
pub const TUN_IPV6_PEER: &str = "fd50:726f:7879::2";
pub const TUN_IPV6_PREFIX_LEN: u8 = 126;
pub const TUN_IPV6_LOCAL_CIDR: &str = "fd50:726f:7879::1/126";

/// `ifconfig <tun> inet6 <local>/126 up` arguments for the isolated TUN IPv6
/// prefix. macOS utun rejects the IPv4-style `inet6 <local> <peer>` peer form
/// with `SIOCAIFADDR: Invalid argument`; the `/126` prefix makes the peer
/// address on-link for pf route-to instead.
pub fn ifconfig_ipv6_args(tun: &str) -> Vec<String> {
    vec![
        tun.to_string(),
        "inet6".to_string(),
        TUN_IPV6_LOCAL_CIDR.to_string(),
        "up".to_string(),
    ]
}

/// pf rules for IPv6 arriving on the LAN interface. They mirror the IPv4
/// route-to scope: multicast/link-local destinations are passed normally
/// first, and only traffic sourced from the detected LAN IPv6 prefix is
/// steered into the TUN. No rule is generated when the LAN has no usable
/// IPv6 prefix; callers must treat IPv6 routing as inactive in that case.
pub fn ipv6_pf_rules(iface: &str, cidr6: &str, tun: &str, peer6: &str) -> String {
    format!(
        "pass in quick on {iface} inet6 from {cidr6} to ff00::/8 keep state\n\
         pass in quick on {iface} inet6 from {cidr6} to fe80::/10 keep state\n\
         pass in quick on {iface} route-to ({tun} {peer6}) inet6 from {cidr6} to ! {cidr6} keep state\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv6Addr;

    #[test]
    fn tunnel_ipv6_pair_is_isolated_ula_and_in_same_slash_126() {
        let local: Ipv6Addr = TUN_IPV6_LOCAL.parse().unwrap();
        let peer: Ipv6Addr = TUN_IPV6_PEER.parse().unwrap();
        assert_ne!(local, peer);
        assert_eq!(local.segments()[0] & 0xfe00, 0xfc00, "ULA prefix");
        assert!(!local.is_multicast());
        assert!(!local.is_loopback());
        assert!(!local.is_unspecified());
        let local_u = u128::from(local);
        let peer_u = u128::from(peer);
        let mask = u128::MAX << (128 - TUN_IPV6_PREFIX_LEN);
        assert_eq!(local_u & mask, peer_u & mask);
        assert_eq!(
            TUN_IPV6_LOCAL_CIDR,
            format!("{TUN_IPV6_LOCAL}/{TUN_IPV6_PREFIX_LEN}")
        );
        assert_eq!(
            ifconfig_ipv6_args("utun6"),
            vec!["utun6", "inet6", TUN_IPV6_LOCAL_CIDR, "up"]
        );
    }

    #[test]
    fn ipv6_pf_rules_scope_lan_source_and_keep_link_local_multicast_out_of_tun() {
        let rules = ipv6_pf_rules("en0", "2001:db8:1::/64", "utun6", TUN_IPV6_PEER);
        let lines: Vec<&str> = rules.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].contains("inet6 from 2001:db8:1::/64 to ff00::/8"));
        assert!(lines[1].contains("inet6 from 2001:db8:1::/64 to fe80::/10"));
        let route = lines[2];
        assert!(route.contains("pass in quick on en0"));
        assert!(route.contains(&format!("route-to (utun6 {TUN_IPV6_PEER})")));
        assert!(route.contains("inet6 from 2001:db8:1::/64 to ! 2001:db8:1::/64"));
        assert!(!route.contains("from any"));
        assert!(!route.contains("to any"));
    }
}
