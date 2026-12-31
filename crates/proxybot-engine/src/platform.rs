use std::ffi::OsStr;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Explicit LAN IPv4 override for hosts with multiple routes/adapters or no
/// auto-selectable physical LAN candidate. Ignored when empty/invalid.
pub const LAN_IP_OVERRIDE_ENV: &str = "PROXYBOT_LAN_IP";

/// `ps` formats start timestamps using the caller's locale and timezone. Use
/// one canonical environment for both process identity capture and checks.
pub fn configure_ps_command(command: &mut std::process::Command) {
    command
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .env("LC_TIME", "C")
        .env("TZ", "UTC");
}

pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("PROXYBOT_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let local_app_data = std::env::var_os("LOCALAPPDATA");
    let user_profile = std::env::var_os("USERPROFILE");
    let home = std::env::var_os("HOME");
    data_dir_for(
        std::env::consts::OS,
        local_app_data.as_deref(),
        user_profile.as_deref(),
        home.as_deref(),
    )
}

fn legacy_profile_dirs_for(
    platform: &str,
    home: Option<&OsStr>,
    app_data: Option<&OsStr>,
) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(home) = home {
        dirs.push(PathBuf::from(home).join(".proxybot"));
    }
    match platform {
        "macos" => {
            if let Some(home) = home {
                dirs.push(PathBuf::from(home).join("Library/Application Support/com.proxybot.app"));
            }
        }
        "windows" => {
            if let Some(app_data) = app_data {
                dirs.push(PathBuf::from(app_data).join("com.proxybot.app"));
            }
        }
        _ => {}
    }
    dirs
}

/// Historical/retired ProxyBot profile locations. They are never imported,
/// merged or trusted automatically by the shared Lite/Desktop profile; they
/// are only inspected to emit an honest warning when they still contain data.
pub fn legacy_profile_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let app_data = std::env::var_os("APPDATA");
    legacy_profile_dirs_for(std::env::consts::OS, home.as_deref(), app_data.as_deref())
}

fn profile_dir_has_data(dir: &Path) -> bool {
    ["ca.pem", "ca.key", "history.sqlite", "rules"]
        .iter()
        .any(|entry| dir.join(entry).exists())
}

/// Non-destructive warnings for retired/legacy profiles that still contain
/// ProxyBot data. The active shared profile is never overwritten and old CA
/// private keys are never copied or trusted silently.
pub fn legacy_profile_warnings(current_profile: &Path) -> Vec<String> {
    legacy_profile_warnings_for(current_profile, &legacy_profile_dirs())
}

fn legacy_profile_warnings_for(current_profile: &Path, legacy_dirs: &[PathBuf]) -> Vec<String> {
    let active = std::fs::canonicalize(current_profile).unwrap_or_else(|_| current_profile.into());
    let mut warnings = Vec::new();
    for legacy in legacy_dirs {
        let legacy_canonical = std::fs::canonicalize(legacy).unwrap_or_else(|_| legacy.clone());
        if legacy_canonical == active || !profile_dir_has_data(legacy) {
            continue;
        }
        warnings.push(format!(
            "legacy ProxyBot profile data found at {}; it is not imported, merged or trusted automatically (CA private keys are never copied). Active profile remains {}. To use the old data explicitly, start with an isolated profile directory (Lite: --data-dir/PROXYBOT_DATA_DIR; Desktop: PB2_DATA_DIR/PROXYBOT_DATA_DIR); see docs/profile-sharing.md.",
            legacy.display(),
            active.display()
        ));
    }
    warnings
}

fn data_dir_for(
    platform: &str,
    local_app_data: Option<&OsStr>,
    user_profile: Option<&OsStr>,
    home: Option<&OsStr>,
) -> PathBuf {
    match platform {
        "windows" => local_app_data
            .map(PathBuf::from)
            .or_else(|| user_profile.map(|profile| PathBuf::from(profile).join("AppData/Local")))
            .unwrap_or_else(|| PathBuf::from("."))
            .join("ProxyBot"),
        "macos" => home
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join("Library/Application Support/ProxyBot"),
        _ => PathBuf::from("."),
    }
}

pub fn passthrough_path(data_dir: &Path) -> PathBuf {
    data_dir.join("rules").join("passthrough.txt")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InterfaceKind {
    Wireless,
    Wired,
    OtherPhysical,
    Virtual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LanCandidate {
    interface: String,
    ip: Ipv4Addr,
    kind: InterfaceKind,
    default_route: bool,
}

fn is_benchmark_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 198 && (octets[1] == 18 || octets[1] == 19)
}

/// Valid unicast IPv4 for an explicit override/display. Exclude loopback,
/// link-local, unspecified, multicast, broadcast and the RFC 2544 benchmark
/// range commonly used by local TUN proxies (for example 198.18.0.0/15).
fn is_usable_unicast_ipv4(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified()
        && !ip.is_loopback()
        && !ip.is_link_local()
        && !ip.is_multicast()
        && ip != Ipv4Addr::BROADCAST
        && !is_benchmark_ipv4(ip)
}

/// Physical LAN candidates are private RFC 1918 IPv4 only; virtual/TUN and
/// unrelated public addresses are never selected as the phone-facing LAN IP.
fn is_private_lan_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    (octets[0] == 10)
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 168)
}

fn resolve_lan_ip(override_value: Option<&str>, candidates: &[LanCandidate]) -> String {
    if let Some(ip) = override_value
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .and_then(|value| value.parse::<Ipv4Addr>().ok())
        .filter(|ip| is_usable_unicast_ipv4(*ip))
    {
        return ip.to_string();
    }
    let mut eligible: Vec<&LanCandidate> = candidates
        .iter()
        .filter(|candidate| {
            candidate.kind != InterfaceKind::Virtual
                && is_usable_unicast_ipv4(candidate.ip)
                && is_private_lan_ipv4(candidate.ip)
        })
        .collect();
    eligible.sort_by(|left, right| {
        // Deterministic preference: reachable default-route physical adapter
        // first, then Wi-Fi/wired/other physical, then stable name/IP tie-break.
        let left_key = (
            !left.default_route,
            match left.kind {
                InterfaceKind::Wireless => 0u8,
                InterfaceKind::Wired => 1,
                InterfaceKind::OtherPhysical => 2,
                InterfaceKind::Virtual => 3,
            },
            left.interface.as_str(),
            u32::from(left.ip),
        );
        let right_key = (
            !right.default_route,
            match right.kind {
                InterfaceKind::Wireless => 0u8,
                InterfaceKind::Wired => 1,
                InterfaceKind::OtherPhysical => 2,
                InterfaceKind::Virtual => 3,
            },
            right.interface.as_str(),
            u32::from(right.ip),
        );
        left_key.cmp(&right_key)
    });
    eligible
        .first()
        .map(|candidate| candidate.ip.to_string())
        .unwrap_or_default()
}

/// Return the phone/LAN-facing IPv4 address, or an empty string when no
/// physical private LAN candidate exists (callers/UI must show an honest
/// no-LAN hint and may support `PROXYBOT_LAN_IP` override).
pub fn lan_ip() -> String {
    let override_value = std::env::var(LAN_IP_OVERRIDE_ENV).ok();
    let candidates = collect_lan_candidates();
    resolve_lan_ip(override_value.as_deref(), &candidates)
}

fn command_output(program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program).args(args).output().ok()?;
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn command_output_with_fallback(programs: &[&str], args: &[&str]) -> Option<String> {
    for program in programs {
        if let Some(output) = command_output(program, args) {
            return Some(output);
        }
    }
    None
}

#[cfg(target_os = "macos")]
mod macos {
    use super::*;
    use std::collections::HashMap;

    #[derive(Debug, Default)]
    struct ParsedIfconfig {
        name: String,
        ipv4: Option<Ipv4Addr>,
        up: bool,
        running: bool,
        loopback: bool,
        point_to_point: bool,
        broadcast: bool,
        active: Option<bool>,
    }

    fn parse_ifconfig(text: &str) -> Vec<ParsedIfconfig> {
        let mut parsed = Vec::new();
        let mut current: Option<ParsedIfconfig> = None;
        let finish = |current: &mut Option<ParsedIfconfig>, parsed: &mut Vec<ParsedIfconfig>| {
            if let Some(interface) = current.take() {
                if interface.ipv4.is_some() {
                    parsed.push(interface);
                }
            }
        };
        for line in text.lines() {
            let trimmed = line.trim();
            if !line.starts_with(char::is_whitespace) && line.contains(':') {
                finish(&mut current, &mut parsed);
                let (name, header) = line.split_once(':').unwrap_or((line, ""));
                let mut interface = ParsedIfconfig {
                    name: name.trim().to_string(),
                    ..ParsedIfconfig::default()
                };
                if let Some((_, rest)) = header.split_once('<') {
                    let flags = rest.split_once('>').map_or(rest, |(flags, _)| flags);
                    for flag in flags.split(',') {
                        match flag.trim() {
                            "UP" => interface.up = true,
                            "RUNNING" => interface.running = true,
                            "LOOPBACK" => interface.loopback = true,
                            "POINTOPOINT" => interface.point_to_point = true,
                            "BROADCAST" => interface.broadcast = true,
                            _ => {}
                        }
                    }
                }
                current = Some(interface);
                continue;
            }
            let Some(interface) = current.as_mut() else {
                continue;
            };
            if let Some(rest) = trimmed.strip_prefix("inet ") {
                if let Some(ip) = rest.split_whitespace().next() {
                    if let Ok(ip) = ip.parse::<Ipv4Addr>() {
                        interface.ipv4 = Some(ip);
                    }
                }
            } else if let Some(status) = trimmed.strip_prefix("status:") {
                interface.active = Some(status.trim() == "active");
            }
        }
        finish(&mut current, &mut parsed);
        parsed
    }

    fn parse_hardware_ports(text: &str) -> HashMap<String, InterfaceKind> {
        let mut ports = HashMap::new();
        let mut port_name: Option<String> = None;
        for line in text.lines() {
            let trimmed = line.trim();
            if let Some(port) = trimmed.strip_prefix("Hardware Port:") {
                port_name = Some(port.trim().to_string());
            } else if let Some(device) = trimmed.strip_prefix("Device:") {
                let device = device.trim();
                if let Some(port) = port_name.take() {
                    let lower = port.to_ascii_lowercase();
                    let kind = if lower.contains("wi-fi")
                        || lower.contains("wifi")
                        || lower.contains("airport")
                    {
                        Some(InterfaceKind::Wireless)
                    } else if lower.contains("ethernet")
                        || lower.contains("usb")
                        || lower.contains(" lan")
                        || lower.starts_with("lan")
                    {
                        Some(InterfaceKind::Wired)
                    } else {
                        None
                    };
                    if let Some(kind) = kind {
                        ports.insert(device.to_string(), kind);
                    }
                }
            }
        }
        ports
    }

    fn fallback_kind(interface: &ParsedIfconfig) -> Option<InterfaceKind> {
        // With no hardware-port map, only accept active, broadcast-capable
        // unicast interfaces and reject generic virtual/TUN names.
        let lower = interface.name.to_ascii_lowercase();
        if [
            "lo", "utun", "tun", "tap", "gif", "stf", "awdl", "llw", "anpi", "bridge", "ap", "nan",
            "vlan", "p2p",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        {
            return None;
        }
        (interface.broadcast && interface.active != Some(false))
            .then_some(InterfaceKind::OtherPhysical)
    }

    pub fn collect_lan_candidates() -> Vec<LanCandidate> {
        let Some(ifconfig) = command_output_with_fallback(&["/sbin/ifconfig", "ifconfig"], &["-a"])
        else {
            return Vec::new();
        };
        let hardware_ports = command_output_with_fallback(
            &["/usr/sbin/networksetup", "networksetup"],
            &["-listallhardwareports"],
        )
        .map(|text| parse_hardware_ports(&text))
        .unwrap_or_default();
        let default_interface =
            command_output_with_fallback(&["/sbin/route", "route"], &["-n", "get", "default"])
                .and_then(|text| {
                    text.lines().find_map(|line| {
                        line.trim()
                            .strip_prefix("interface:")
                            .map(|value| value.trim().to_string())
                    })
                });
        parse_ifconfig(&ifconfig)
            .into_iter()
            .filter(|interface| {
                interface.up
                    && interface.running
                    && !interface.loopback
                    && !interface.point_to_point
                    && interface.active != Some(false)
            })
            .filter_map(|interface| {
                let ip = interface.ipv4?;
                let kind = hardware_ports
                    .get(&interface.name)
                    .copied()
                    .or_else(|| fallback_kind(&interface))?;
                if kind == InterfaceKind::Virtual {
                    return None;
                }
                Some(LanCandidate {
                    interface: interface.name.clone(),
                    ip,
                    kind,
                    default_route: default_interface.as_deref() == Some(interface.name.as_str()),
                })
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const MIXED: &str = r#"lo0: flags=8049<UP,LOOPBACK,RUNNING,MULTICAST> mtu 16384
	inet 127.0.0.1 netmask 0xff000000
en0: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
	inet 192.168.3.50 netmask 0xffffff00 broadcast 192.168.3.255
	status: inactive
en1: flags=8863<UP,BROADCAST,SMART,RUNNING,SIMPLEX,MULTICAST> mtu 1500
	inet 192.168.3.207 netmask 0xffffff00 broadcast 192.168.3.255
	status: active
utun5: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1500
	inet 198.18.0.1 --> 198.18.0.1 netmask 0xfffffffc
"#;

        const HARDWARE: &str = r#"Hardware Port: Wi-Fi
Device: en1
Ethernet Address: d0:11:e5:8f:27:d2

Hardware Port: Ethernet
Device: en0
Ethernet Address: d0:11:e5:8e:12:72

Hardware Port: Thunderbolt Bridge
Device: bridge0
"#;

        #[test]
        fn parses_mixed_tun_and_wifi_and_selects_wifi_private_address() {
            let parsed = parse_ifconfig(MIXED);
            assert!(parsed.iter().any(|i| i.name == "utun5" && i.point_to_point));
            assert!(parsed
                .iter()
                .any(|i| i.name == "en1" && i.active == Some(true)));
            assert!(parsed
                .iter()
                .any(|i| i.name == "en0" && i.active == Some(false)));
            let hardware = parse_hardware_ports(HARDWARE);
            assert_eq!(hardware.get("en1"), Some(&InterfaceKind::Wireless));
            assert_eq!(hardware.get("en0"), Some(&InterfaceKind::Wired));
            assert!(!hardware.contains_key("bridge0"));

            let candidates: Vec<LanCandidate> = parsed
                .into_iter()
                .filter(|i| {
                    i.up && i.running && !i.loopback && !i.point_to_point && i.active != Some(false)
                })
                .filter_map(|i| {
                    let ip = i.ipv4?;
                    let kind = hardware
                        .get(&i.name)
                        .copied()
                        .or_else(|| fallback_kind(&i))?;
                    Some(LanCandidate {
                        interface: i.name,
                        ip,
                        kind,
                        default_route: false,
                    })
                })
                .collect();
            assert_eq!(candidates.len(), 1);
            assert_eq!(candidates[0].interface, "en1");
            assert_eq!(
                candidates[0].ip,
                "192.168.3.207".parse::<Ipv4Addr>().unwrap()
            );
            assert_eq!(resolve_lan_ip(None, &candidates), "192.168.3.207");
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use std::fs;

    fn parse_ip_addr(text: &str) -> Vec<(String, Ipv4Addr)> {
        let mut out = Vec::new();
        for line in text.lines() {
            let mut parts = line.split_whitespace();
            let Some(index) = parts.next() else {
                continue;
            };
            if !index.ends_with(':') {
                continue;
            }
            let Some(name) = parts.next() else {
                continue;
            };
            let name = name.trim_end_matches(':').to_string();
            let mut rest = parts;
            let Some(token) = rest.find(|part| *part == "inet") else {
                continue;
            };
            let _ = token;
            let Some(address) = rest.next() else {
                continue;
            };
            let Some(ip) = address
                .split('/')
                .next()
                .and_then(|value| value.parse::<Ipv4Addr>().ok())
            else {
                continue;
            };
            out.push((name, ip));
        }
        out
    }

    fn default_interface() -> Option<String> {
        if let Ok(route) = fs::read_to_string("/proc/net/route") {
            let mut defaults: Vec<(String, u32)> = route
                .lines()
                .skip(1)
                .filter_map(|line| {
                    let columns: Vec<&str> = line.split_whitespace().collect();
                    if columns.len() < 8 || columns[1] != "00000000" {
                        return None;
                    }
                    let flags = u32::from_str_radix(columns[3], 16).ok()?;
                    if flags & 0x1 == 0 {
                        return None;
                    }
                    let metric = columns
                        .get(6)
                        .and_then(|value| value.parse::<u32>().ok())
                        .unwrap_or(u32::MAX);
                    Some((columns[0].to_string(), metric))
                })
                .collect();
            defaults.sort();
            if let Some((name, _)) = defaults.into_iter().next() {
                return Some(name);
            }
        }
        command_output_with_fallback(
            &["ip", "/sbin/ip", "/usr/sbin/ip"],
            &["route", "show", "default"],
        )
        .and_then(|text| {
            text.lines().find_map(|line| {
                line.split_whitespace()
                    .position(|part| part == "dev")
                    .and_then(|index| line.split_whitespace().nth(index + 1))
                    .map(str::to_string)
            })
        })
    }

    pub fn collect_lan_candidates() -> Vec<LanCandidate> {
        let Some(addresses) = command_output_with_fallback(
            &["ip", "/sbin/ip", "/usr/sbin/ip"],
            &["-4", "-o", "addr", "show"],
        ) else {
            return Vec::new();
        };
        let default_interface = default_interface();
        parse_ip_addr(&addresses)
            .into_iter()
            .filter_map(|(name, ip)| {
                let base = Path::new("/sys/class/net").join(&name);
                let flags = fs::read_to_string(base.join("flags")).ok()?;
                let flags = u32::from_str_radix(flags.trim().trim_start_matches("0x"), 16).ok()?;
                if flags & 0x1 == 0 || flags & 0x8 != 0 || flags & 0x10 != 0 {
                    return None;
                }
                let is_wireless = base.join("wireless").exists() || base.join("phy80211").exists();
                let is_physical = base.join("device").exists();
                let kind = if is_wireless {
                    InterfaceKind::Wireless
                } else if is_physical {
                    InterfaceKind::Wired
                } else {
                    InterfaceKind::Virtual
                };
                Some(LanCandidate {
                    interface: name.clone(),
                    ip,
                    kind,
                    default_route: default_interface.as_deref() == Some(name.as_str()),
                })
            })
            .collect()
    }
}

#[cfg(target_os = "windows")]
mod windows {
    use super::*;

    fn parse_windows_output(text: &str) -> (Option<String>, Vec<LanCandidate>) {
        let mut default_interface: Option<String> = None;
        let mut candidates = Vec::new();
        let mut rows = Vec::new();
        for line in text.lines() {
            if let Some(alias) = line.strip_prefix("DEFAULT|") {
                let alias = alias.trim();
                if !alias.is_empty() {
                    default_interface = Some(alias.to_string());
                }
            } else if let Some(row) = line.strip_prefix("IFACE|") {
                rows.push(row.to_string());
            }
        }
        for row in rows {
            let fields: Vec<&str> = row.split('|').collect();
            if fields.len() < 7 {
                continue;
            }
            let name = fields[0].trim();
            let Some(ip) = fields[1].trim().parse::<Ipv4Addr>().ok() else {
                continue;
            };
            let if_type = fields[3].trim();
            let status = fields[4].trim();
            let hardware = fields[5].trim();
            let description = fields[6..].join("|").to_ascii_lowercase();
            if !status.eq_ignore_ascii_case("Up") || !hardware.eq_ignore_ascii_case("True") {
                continue;
            }
            if [
                "tun",
                "tap",
                "wintun",
                "wireguard",
                "vpn",
                "virtual",
                "vmware",
                "virtualbox",
                "hyper-v",
                "loopback",
            ]
            .iter()
            .any(|needle| description.contains(needle))
            {
                continue;
            }
            let kind = match if_type {
                "71" => InterfaceKind::Wireless,
                "6" => InterfaceKind::Wired,
                _ => continue,
            };
            candidates.push(LanCandidate {
                interface: name.to_string(),
                ip,
                kind,
                default_route: default_interface.as_deref() == Some(name),
            });
        }
        (default_interface, candidates)
    }

    pub fn collect_lan_candidates() -> Vec<LanCandidate> {
        let script = "$d=(Get-NetRoute -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue | Sort-Object RouteMetric,InterfaceMetric | Select-Object -First 1).InterfaceAlias; if($d){\"DEFAULT|$d\"}; Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | Where-Object {$_.AddressState -eq 'Preferred'} | ForEach-Object { $a=$_; $n=Get-NetAdapter -InterfaceIndex $a.InterfaceIndex -ErrorAction SilentlyContinue; if($n){\"IFACE|$($n.Name)|$($a.IPAddress)|$($a.PrefixLength)|$($n.ifType)|$($n.Status)|$($n.HardwareInterface)|$($n.InterfaceDescription)\"} }";
        let Some(output) = command_output(
            "powershell",
            &["-NoProfile", "-NonInteractive", "-Command", script],
        ) else {
            return Vec::new();
        };
        parse_windows_output(&output).1
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn ignores_tunnel_and_picks_active_physical_wifi() {
            let text = "DEFAULT|Ethernet 2\nIFACE|WireGuard Tunnel|10.0.0.2|32|131|Up|False|WireGuard Tunnel\nIFACE|Ethernet 2|192.168.3.10|24|6|Up|True|Realtek USB GbE\nIFACE|Wi-Fi|192.168.3.207|24|71|Up|True|Intel Wi-Fi 6\n";
            let (default, candidates) = parse_windows_output(text);
            assert_eq!(default.as_deref(), Some("Ethernet 2"));
            assert!(!candidates.iter().any(|c| c.interface.contains("WireGuard")));
            assert_eq!(resolve_lan_ip(None, &candidates), "192.168.3.10");
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
fn collect_lan_candidates() -> Vec<LanCandidate> {
    Vec::new()
}

#[cfg(target_os = "macos")]
fn collect_lan_candidates() -> Vec<LanCandidate> {
    macos::collect_lan_candidates()
}

#[cfg(target_os = "linux")]
fn collect_lan_candidates() -> Vec<LanCandidate> {
    linux::collect_lan_candidates()
}

#[cfg(target_os = "windows")]
fn collect_lan_candidates() -> Vec<LanCandidate> {
    windows::collect_lan_candidates()
}

pub fn open_browser(url: &str) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("open").arg(url).status();
    #[cfg(target_os = "windows")]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", url])
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn candidate(
        interface: &str,
        ip: &str,
        kind: InterfaceKind,
        default_route: bool,
    ) -> LanCandidate {
        LanCandidate {
            interface: interface.into(),
            ip: ip.parse().unwrap(),
            kind,
            default_route,
        }
    }

    #[test]
    fn lan_ip_is_ipv4_or_honest_empty() {
        let ip = super::lan_ip();
        if std::env::var_os("PB2_LAN_IP_TEST_PRINT").is_some() {
            eprintln!("platform_lan_ip={ip}");
        }
        if !ip.is_empty() {
            let parsed = ip.parse::<Ipv4Addr>().expect("LAN IP must be IPv4");
            assert!(super::is_usable_unicast_ipv4(parsed));
            assert!(!super::is_benchmark_ipv4(parsed));
            assert!(!parsed.is_loopback());
            assert!(!parsed.is_link_local());
        }
    }

    #[test]
    fn excludes_virtual_tun_loopback_linklocal_public_and_benchmark_candidates() {
        let candidates = vec![
            candidate("lo0", "127.0.0.1", InterfaceKind::Wireless, true),
            candidate("utun5", "198.18.0.1", InterfaceKind::Virtual, true),
            candidate("en7", "169.254.10.2", InterfaceKind::Wired, true),
            candidate("en8", "203.0.113.9", InterfaceKind::Wired, true),
            candidate("en9", "0.0.0.0", InterfaceKind::Wired, true),
        ];
        assert_eq!(resolve_lan_ip(None, &candidates), "");
        assert_eq!(resolve_lan_ip(None, &[]), "");
    }

    #[test]
    fn mixed_tun_and_wifi_prefers_reachable_private_wifi_not_tun() {
        let candidates = vec![
            candidate("utun5", "198.18.0.1", InterfaceKind::Virtual, true),
            candidate("en1", "192.168.3.207", InterfaceKind::Wireless, false),
            candidate("en0", "192.168.3.50", InterfaceKind::Wired, false),
        ];
        assert_eq!(resolve_lan_ip(None, &candidates), "192.168.3.207");
    }

    #[test]
    fn multiple_candidates_are_deterministic_independent_of_input_order() {
        let a = candidate("en1", "192.168.3.207", InterfaceKind::Wireless, false);
        let b = candidate("en2", "192.168.3.208", InterfaceKind::Wireless, false);
        let c = candidate("eth0", "10.0.0.5", InterfaceKind::Wired, false);
        let order_1 = vec![c.clone(), b.clone(), a.clone()];
        let order_2 = vec![a.clone(), c.clone(), b.clone()];
        assert_eq!(resolve_lan_ip(None, &order_1), "192.168.3.207");
        assert_eq!(resolve_lan_ip(None, &order_2), "192.168.3.207");
        // Default-route physical interface wins over non-default physical.
        let default_wired = candidate("eth0", "10.0.0.5", InterfaceKind::Wired, true);
        assert_eq!(resolve_lan_ip(None, &[a, default_wired]), "10.0.0.5");
    }

    #[test]
    fn explicit_override_wins_but_invalid_or_unsafe_override_falls_back() {
        let candidates = vec![candidate(
            "en1",
            "192.168.3.207",
            InterfaceKind::Wireless,
            true,
        )];
        assert_eq!(
            resolve_lan_ip(Some(" 10.0.0.22 "), &candidates),
            "10.0.0.22"
        );
        assert_eq!(resolve_lan_ip(Some("192.168.3.207"), &[]), "192.168.3.207");
        // Invalid/empty/loopback/link-local/TUN-benchmark overrides are ignored.
        assert_eq!(resolve_lan_ip(Some(""), &candidates), "192.168.3.207");
        assert_eq!(
            resolve_lan_ip(Some("not-an-ip"), &candidates),
            "192.168.3.207"
        );
        assert_eq!(
            resolve_lan_ip(Some("127.0.0.1"), &candidates),
            "192.168.3.207"
        );
        assert_eq!(
            resolve_lan_ip(Some("169.254.1.2"), &candidates),
            "192.168.3.207"
        );
        assert_eq!(
            resolve_lan_ip(Some("198.18.0.1"), &candidates),
            "192.168.3.207"
        );
    }

    #[test]
    fn runtime_data_dirs_and_passthrough_paths_are_platform_specific() {
        let home = std::ffi::OsStr::new("/Users/tester");
        let mac = super::data_dir_for("macos", None, None, Some(home));
        assert_eq!(
            mac,
            std::path::PathBuf::from("/Users/tester/Library/Application Support/ProxyBot")
        );
        assert_eq!(
            super::passthrough_path(&mac),
            std::path::PathBuf::from(
                "/Users/tester/Library/Application Support/ProxyBot/rules/passthrough.txt"
            )
        );

        let local = std::ffi::OsStr::new(r"C:\Users\tester\AppData\Local");
        let windows = super::data_dir_for("windows", Some(local), None, Some(home));
        let windows_text = windows.to_string_lossy();
        assert!(windows_text.contains("AppData"));
        assert!(windows_text.ends_with("ProxyBot"));
        let windows_passthrough = super::passthrough_path(&windows);
        let windows_passthrough_text = windows_passthrough.to_string_lossy();
        assert!(windows_passthrough_text.contains("rules"));
        assert!(windows_passthrough_text.ends_with("passthrough.txt"));
        assert!(!windows_passthrough_text.contains("Library/Application Support"));

        let custom = Path::new("/custom/data");
        assert_eq!(
            super::passthrough_path(custom),
            std::path::PathBuf::from("/custom/data/rules/passthrough.txt")
        );
    }

    #[test]
    fn legacy_profile_detection_is_non_destructive_and_platform_specific() {
        let home = std::ffi::OsStr::new("/Users/tester");
        let mac = super::legacy_profile_dirs_for("macos", Some(home), None);
        assert_eq!(
            mac,
            vec![
                std::path::PathBuf::from("/Users/tester/.proxybot"),
                std::path::PathBuf::from(
                    "/Users/tester/Library/Application Support/com.proxybot.app"
                ),
            ]
        );
        let app_data = std::ffi::OsStr::new(r"C:\Users\tester\AppData\Roaming");
        let windows = super::legacy_profile_dirs_for("windows", Some(home), Some(app_data));
        assert!(windows
            .iter()
            .any(|path| path.ends_with("com.proxybot.app")));
        assert!(windows.iter().any(|path| path.ends_with(".proxybot")));

        let root = std::env::temp_dir().join(format!(
            "proxybot-engine-legacy-warning-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let active = root.join("active");
        std::fs::create_dir_all(&active).unwrap();
        // The active profile itself is never reported even when it contains data.
        std::fs::write(active.join("ca.pem"), "active-ca").unwrap();
        assert!(super::profile_dir_has_data(&active));
        assert!(
            super::legacy_profile_warnings_for(&active, std::slice::from_ref(&active)).is_empty()
        );
        let legacy = root.join("legacy");
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("ca.key"), "legacy-key").unwrap();
        let warnings =
            super::legacy_profile_warnings_for(&active, &[active.clone(), legacy.clone()]);
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains(&legacy.display().to_string()));
        assert!(warnings[0].contains("not imported"));
        // Detection never modifies either directory.
        assert_eq!(
            std::fs::read_to_string(legacy.join("ca.key")).unwrap(),
            "legacy-key"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
