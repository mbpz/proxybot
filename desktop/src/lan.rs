//! Shared LAN display helpers for the Desktop UI.
//!
//! Engine SetupInfo is the source of truth, but older snapshots/events may
//! contain loopback, link-local, TUN/VPN benchmark addresses (for example
//! 198.18.0.0/15) or malformed CA URLs when the host has no selectable LAN.
//! Setup, Traffic getting-started and the in-app guide use these helpers so
//! every surface shows the same reachable private address or an honest
//! no-LAN hint.

use std::net::Ipv4Addr;

pub const NO_LAN_HINT: &str = "未检测到可用局域网地址：请连接 Wi-Fi/以太网（TUN/VPN/回环地址不会作为手机地址），或设置 PROXYBOT_LAN_IP=<本机局域网 IP> 后重启应用。";

fn is_benchmark_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
}

/// Return a normalized usable phone-facing IPv4 address, rejecting loopback,
/// link-local, unspecified, multicast, broadcast and 198.18.0.0/15 TUN range.
pub fn usable_lan_ip(raw: &str) -> Option<String> {
    let ip = raw.trim().parse::<Ipv4Addr>().ok()?;
    if ip.is_unspecified()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip == Ipv4Addr::BROADCAST
        || is_benchmark_ipv4(ip)
    {
        return None;
    }
    Some(ip.to_string())
}

/// Canonical CA URLs derived from the same validated LAN IP and ca_port.
/// Empty when there is no usable LAN address or CA port is not listening.
pub fn canonical_ca_urls(lan_raw: &str, ca_port: u16) -> (String, String) {
    let Some(lan) = usable_lan_ip(lan_raw) else {
        return (String::new(), String::new());
    };
    if ca_port == 0 {
        return (String::new(), String::new());
    }
    (
        format!("http://{lan}:{ca_port}/ca.crt"),
        format!("http://{lan}:{ca_port}/"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usable_lan_accepts_private_and_fixture_addresses_and_rejects_non_phone_ranges() {
        assert_eq!(
            usable_lan_ip(" 192.168.3.207 ").as_deref(),
            Some("192.168.3.207")
        );
        assert_eq!(usable_lan_ip("10.0.0.5").as_deref(), Some("10.0.0.5"));
        assert_eq!(usable_lan_ip("172.16.4.2").as_deref(), Some("172.16.4.2"));
        assert_eq!(usable_lan_ip("192.0.2.10").as_deref(), Some("192.0.2.10"));
        for bad in [
            "",
            "not-an-ip",
            "127.0.0.1",
            "169.254.10.2",
            "0.0.0.0",
            "224.0.0.1",
            "255.255.255.255",
            "198.18.0.1",
            "198.19.255.254",
        ] {
            assert_eq!(
                usable_lan_ip(bad),
                None,
                "{bad} must not be a phone LAN address"
            );
        }
    }

    #[test]
    fn ca_urls_are_derived_from_the_same_lan_and_port_or_empty() {
        let (ca, page) = canonical_ca_urls("192.168.3.207", 18090);
        assert_eq!(ca, "http://192.168.3.207:18090/ca.crt");
        assert_eq!(page, "http://192.168.3.207:18090/");
        assert_eq!(
            canonical_ca_urls("192.168.3.207", 0),
            (String::new(), String::new())
        );
        assert_eq!(
            canonical_ca_urls("198.18.0.1", 18090),
            (String::new(), String::new())
        );
        assert_eq!(
            canonical_ca_urls("127.0.0.1", 18090),
            (String::new(), String::new())
        );
        assert_eq!(canonical_ca_urls("", 18090), (String::new(), String::new()));
    }
}
