//! ProxyBot minimal: CLI entry point.
//!
//! One process owns the explicit proxy, the transparent adapter used by the pf
//! gateway redirect, and the local web UI.

#[cfg(test)]
mod ca;
#[cfg(test)]
mod capture;
mod clock;
mod device_registry;
mod gateway_ui;
// MIN-49 owns the Gateway handoff runtime. A few compatibility accessors in
// this module are only exercised by tests after MIN-48 moved capture/transparent
// into proxybot-engine; keep this narrow allow instead of editing MIN-49 code.
#[allow(dead_code)]
mod gateway_handoff;
#[cfg(target_os = "macos")]
mod gateway;
#[cfg(target_os = "macos")]
mod launchd;
#[cfg(target_os = "macos")]
mod maintenance;
#[cfg(target_os = "macos")]
mod gateway_doctor;
#[cfg(target_os = "macos")]
mod gateway_run;
#[cfg(target_os = "macos")]
mod gateway_transport;
mod platform;
mod rules;
mod store;
#[cfg(any(target_os = "macos", test))]
mod transparent;
#[cfg(target_os = "macos")]
mod sniff;
#[cfg(target_os = "macos")]
mod singbox_config;
#[cfg(target_os = "macos")]
mod tun_probe;
#[cfg(target_os = "macos")]
mod tun_ipv6_smoke;
#[cfg(target_os = "macos")]
mod tun_forward_smoke;
#[cfg(target_os = "macos")]
mod tun_icmp_smoke;
#[cfg(target_os = "macos")]
mod tun_pcap_smoke;
mod web;
#[cfg(test)]
mod core_parity_tests;
// WireGuard peer CLI is exposed under `gateway peer` on macOS (Gateway Beta);
// keep the module compiled for tests on other targets without dead-code allows.
#[cfg(any(target_os = "macos", test))]
mod wireguard_peer;
#[cfg(target_os = "macos")]
mod wireguard_runtime;
#[cfg(target_os = "macos")]
mod wireguard_daemon;

use anyhow::{Context, Result};
use proxybot_core::SetupInfo;
use clap::{Args, Parser, Subcommand};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::RwLock;

#[derive(Parser)]
#[command(
    name = "proxybot",
    version,
    about = "Traffic debugger for mobile apps (macOS and Windows)"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Start the HTTP proxy and local web UI.
    Start(StartArgs),
    /// Manage the Wi-Fi-only transparent Gateway (macOS Beta; SingBox/TUN/pf). WireGuard is an explicit advanced/developer opt-in.
    #[cfg(target_os = "macos")]
    Gateway(GatewayArgs),
    /// Show or reset app rules.
    #[command(hide = true)]
    Rules(RulesArgs),
    /// Print version information.
    Version,
    /// Remove this binary and installed files.
    #[cfg(target_os = "macos")]
    Uninstall(maintenance::UninstallArgs),
    /// Download and install a release.
    #[cfg(target_os = "macos")]
    Update(maintenance::UpdateArgs),
    /// Print the core command reference.
    List,
    /// Experimental passive capture (root).
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    Sniff(sniff::SniffArgs),
    /// Generate the Gateway sing-box config.
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    SingboxConfig(singbox_config::SingboxConfigArgs),
    /// Experimental TUN ingress probe (root).
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    TunProbe(tun_probe::TunProbeArgs),
    /// Experimental TUN pcap source smoke (root).
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    TunPcapSmoke(tun_pcap_smoke::TunPcapSmokeArgs),
    /// Experimental IPv6 TUN/pf/observer smoke (root).
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    TunIpv6Smoke(tun_ipv6_smoke::TunIpv6SmokeArgs),
    /// Experimental IPv4 UDP forwarding smoke through the production Gateway (root).
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    TunForwardSmoke(tun_forward_smoke::TunForwardSmokeArgs),
    /// Experimental IPv4 ICMP forwarding smoke through the production Gateway (root).
    #[cfg(target_os = "macos")]
    #[command(hide = true)]
    TunIcmpSmoke(tun_icmp_smoke::TunIcmpSmokeArgs),
}

#[derive(Args)]
struct StartArgs {
    /// HTTP proxy port.
    #[arg(long, default_value_t = 8088)]
    proxy_port: u16,
    /// Plain-HTTP adapter port.
    #[arg(long, default_value_t = 8089)]
    transparent_port: u16,
    /// Local web UI port.
    #[arg(long, default_value_t = 8899)]
    web_port: u16,
    /// LAN CA page port.
    #[arg(long, default_value_t = 8090)]
    ca_port: u16,
    /// LAN IPv4 address shown to the test device (use when automatic selection picks a VPN).
    #[arg(long)]
    lan_ip: Option<std::net::Ipv4Addr>,
    /// Do not open a browser.
    #[arg(long)]
    no_open: bool,
    /// Legacy pf gateway (unsupported).
    #[arg(long)]
    gateway: bool,
    /// Legacy QUIC block (with --gateway only).
    #[arg(long)]
    block_quic: bool,
    /// Data directory.
    #[arg(long, env = "PROXYBOT_DATA_DIR")]
    data_dir: Option<PathBuf>,
}

impl Default for StartArgs {
    fn default() -> Self {
        Self {
            proxy_port: 8088,
            transparent_port: 8089,
            web_port: 8899,
            ca_port: 8090,
            lan_ip: None,
            no_open: false,
            gateway: false,
            block_quic: false,
            data_dir: None,
        }
    }
}

#[derive(Args)]
#[cfg(target_os = "macos")]
struct GatewayArgs {
    #[command(subcommand)]
    command: GatewayCommand,
}

#[derive(Subcommand)]
#[cfg(target_os = "macos")]
enum GatewayCommand {
    /// Start Gateway (macOS; Wi-Fi-only transparent SingBox/TUN/pf Beta; root + external sing-box). Advanced/developer WireGuard VPN opt-in: `--transport wireguard` (requires a WireGuard client/config/VPN on the phone; not Wi-Fi-only).
    Start {
        /// Reject UDP/443 (QUIC fallback test).
        #[arg(long)]
        block_quic: bool,
        /// sing-box binary.
        #[arg(long)]
        singbox: Option<std::path::PathBuf>,
        /// TUN interface name (default: auto-select a free utun; prefers utun6).
        #[arg(long)]
        tun: Option<String>,
        /// Single-device metadata IP.
        #[arg(long, conflicts_with = "devices")]
        client_ip: Option<String>,
        /// Per-device source-IP routing file.
        #[arg(long)]
        devices: Option<std::path::PathBuf>,
        /// Explicit backend: `singbox` (Wi-Fi-only transparent gateway, default) or `wireguard` (advanced/developer VPN opt-in; requires a WireGuard client/config/VPN on the phone and is not Wi-Fi-only).
        #[arg(long, default_value = "singbox")]
        transport: String,
        /// WireGuard peer state (default: <data-dir>/wireguard/peers.json).
        #[arg(long)]
        wg_state: Option<std::path::PathBuf>,
        /// Local transparent/MITM handoff endpoint for WireGuard TCP streams.
        #[arg(long, default_value = "127.0.0.1:8089")]
        wg_handoff: std::net::SocketAddr,
        /// Upstream DNS server for the minimal WireGuard UDP/53 relay.
        #[arg(long, default_value = "1.1.1.1:53")]
        wg_dns_upstream: std::net::SocketAddr,
        /// Bind IPv4 address for the WireGuard UDP listener.
        #[arg(long, default_value = "0.0.0.0")]
        wg_bind: std::net::IpAddr,
    },
    /// Stop Gateway and restore networking.
    Stop,
    /// Install Gateway service (root).
    InstallService(launchd::InstallServiceArgs),
    /// Remove Gateway service and clean up (root).
    UninstallService,
    /// Internal foreground supervisor entry point used by launchd.
    #[command(hide = true)]
    Service(launchd::ServiceArgs),
    /// Internal: detached supervisor owning sing-box and network recovery.
    #[command(hide = true)]
    Supervise(gateway_run::SuperviseArgs),
    /// Internal: foreground Rust WireGuard daemon.
    #[command(name = "wireguard-daemon", hide = true)]
    WireGuardDaemon(wireguard_daemon::DaemonArgs),
    /// LEGACY: old pf redirect/NAT anchor; use `gateway start` instead.
    #[command(hide = true)]
    Install {
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value_t = 8089)]
        transparent_port: u16,
        #[arg(long)]
        interface: Option<String>,
        #[arg(long)]
        lan_cidr: Option<String>,
        /// Drop QUIC (UDP 80/443) so apps fall back to TCP/TLS capture.
        #[arg(long)]
        block_quic: bool,
    },
    /// LEGACY: remove the old pf anchor and restore forwarding state.
    #[command(hide = true)]
    Uninstall {
        #[arg(long)]
        dry_run: bool,
    },
    /// Advanced/developer WireGuard peers, keys, configs and QR onboarding (requires a WireGuard client/VPN on the phone; not Wi-Fi-only).
    Peer(wireguard_peer::PeerCliArgs),
    /// Inspect backend selection, exclusivity, platform prerequisites and migration hints without printing secrets (does not execute user paths).
    Doctor(gateway_doctor::DoctorArgs),
    /// Show Gateway state and health.
    Status,
}

#[derive(Args)]
struct RulesArgs {
    #[command(subcommand)]
    command: RulesCommand,
}

#[derive(Subcommand)]
enum RulesCommand {
    /// Print the active rules file path.
    Path,
    /// Print the active rules YAML.
    Show,
    /// Restore the built-in rules file.
    Reset,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "proxybot=info,warn".into()),
        )
        .init();

    let cli = Cli::parse();
    match cli.command.unwrap_or(Command::Start(StartArgs::default())) {
        Command::Start(args) => run_start(args).await,
        #[cfg(target_os = "macos")]
        Command::Gateway(args) => run_gateway(args),
        Command::Rules(args) => run_rules(args),
        #[cfg(target_os = "macos")]
        Command::Uninstall(args) => maintenance::uninstall(args),
        #[cfg(target_os = "macos")]
        Command::Update(args) => maintenance::update(args),
        Command::Version => {
            println!("proxybot {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Command::List => {
            print_command_list();
            Ok(())
        }
        #[cfg(target_os = "macos")]
        Command::Sniff(args) => sniff::run(args),
        #[cfg(target_os = "macos")]
        Command::SingboxConfig(args) => singbox_config::run(args),
        #[cfg(target_os = "macos")]
        Command::TunProbe(args) => tun_probe::run(args),
        #[cfg(target_os = "macos")]
        Command::TunPcapSmoke(args) => tun_pcap_smoke::run(args),
        #[cfg(target_os = "macos")]
        Command::TunIpv6Smoke(args) => tun_ipv6_smoke::run(args),
        #[cfg(target_os = "macos")]
        Command::TunForwardSmoke(args) => tun_forward_smoke::run(args),
        #[cfg(target_os = "macos")]
        Command::TunIcmpSmoke(args) => tun_icmp_smoke::run(args),
    }
}

fn print_command_list() {
    #[cfg(target_os = "windows")]
    {
        println!("ProxyBot {} — Windows command reference", env!("CARGO_PKG_VERSION"));
        println!("  proxybot start [--proxy-port PORT] [--web-port PORT] [--ca-port PORT] [--lan-ip IPV4] [--no-open]");
        println!("  proxybot rules path | show | reset");
        println!("  proxybot version | list");
        println!("  data: {}", default_data_dir().display());
        return;
    }
    #[cfg(target_os = "macos")]
    {
    println!("ProxyBot {} — command reference", env!("CARGO_PKG_VERSION"));
    println!();
    println!("USAGE");
    println!("  proxybot [COMMAND] [OPTIONS]");
    println!("  proxybot                      same as `proxybot start`");
    println!();
    println!("HTTP PROXY (supported, no admin)");
    println!("  start");
    println!("      Start the HTTP proxy and local web UI.");
    println!("      --proxy-port <PORT>        device proxy port (default 8088)");
    println!("      --transparent-port <PORT>  plain-HTTP adapter port (default 8089)");
    println!("      --web-port <PORT>          loopback UI port (default 8899)");
    println!("      --ca-port <PORT>           LAN CA page port (default 8090)");
    println!("      --lan-ip <IPV4>           LAN address shown to the test device");
    println!("      --data-dir <DIR>           CA/database/rules directory");
    println!("      --no-open                  do not open a browser");
    println!("      Examples:");
    println!("        proxybot start");
    println!("        proxybot start --no-open --proxy-port 9090");
    println!();
    println!("WI-FI-ONLY GATEWAY (macOS Beta; transparent SingBox/TUN/pf; root + external sing-box, not bundled)");
    println!("  Phone (Xiaomi/MIUI Android 13 tested): Wi-Fi details -> IP settings -> Static;");
    println!("         same-subnet phone IP, Router/Gateway = Mac LAN IP, DNS = router/DHCP value,");
    println!("         HTTP proxy = Off, VPN = Off; no phone root/ADB or router changes needed.");
    println!("         After testing restore IP settings to DHCP/Automatic and confirm networking.");
    println!("  Prerequisites: macOS root/TUN/pf and a separately installed GPL-3.0 sing-box");
    println!("  built with -tags with_gvisor; ProxyBot does not bundle it or self-elevate.");
    println!("  gateway start [--transport singbox] [--block-quic] [--singbox <PATH>] [--tun <NAME>]");
    println!("                [--client-ip <IP> | --devices <FILE>]");
    println!("      Default selects the Wi-Fi-only transparent SingBox/TUN/pf gateway.");
    println!("  gateway stop        stop the gateway and restore networking");
    println!("  gateway status      show lifecycle state and network health");
    println!("  gateway doctor [--transport singbox|wireguard] [--singbox <PATH>]");
    println!("                 [--wg-state <FILE>] [--tun <NAME>] [--block-quic]");
    println!("      Typed read-only preflight: selection, exclusivity lease, root/TUN/pf,");
    println!("      external sing-box availability/version hint, and WireGuard prerequisites.");
    println!("      Blocked/warning/unknown checks are never reported as ready; no paths executed.");
    println!("  gateway install-service [--singbox <PATH>] [--block-quic]");
    println!("                      install a LaunchDaemon (no autostart)");
    println!("  gateway uninstall-service");
    println!("                      remove the LaunchDaemon and clean up");
    println!("  Examples:");
    println!("    sudo proxybot gateway start --transport singbox");
    println!("    sudo proxybot gateway start --block-quic");
    println!("    sudo proxybot gateway start --devices minimal/examples/devices.json");
    println!("    proxybot gateway status");
    println!();
    println!("ADVANCED / DEVELOPER — WIREGUARD VPN OPT-IN (NOT Wi-Fi-only)");
    println!("  WireGuard requires a WireGuard client, imported peer config/QR and an active VPN");
    println!("  tunnel on the phone; phone Wi-Fi gateway/HTTP-proxy fields alone cannot establish it.");
    println!("  gateway start --transport wireguard [--wg-state FILE] [--wg-handoff ADDR]");
    println!("      Explicit opt-in; no root/TUN/pf/sing-box required.");
    println!("      IPv4 TCP/80 and TCP/443 to the local MITM adapter, plus UDP/53 DNS relay.");
    println!("      Policy: DNS=relay(uninspected); UDP/QUIC=blocked(uninspected); IPv6=blocked;");
    println!("      no direct UDP NAT or QUIC/DNS decryption is claimed.");
    println!();
    println!("ADVANCED WIREGUARD PEERS (VPN client configuration / keys / QR; not Wi-Fi-only)");
    println!("  gateway peer list");
    println!("  gateway peer add <NAME> [--endpoint-host HOST] [--endpoint-port PORT]");
    println!("      [--qr terminal|svg|none] [--lan-ip IP] [--state FILE]");
    println!("  gateway peer rename <ID> <NEW_NAME> | revoke <ID>");
    println!("  gateway peer reissue <ID> | rotate-key <ID> | rotate-server");
    println!("  gateway peer endpoint-hints [--lan-ip IP]");
    println!("  gateway peer server-config   (prints server PRIVATE key; sensitive)");
    println!("      Default state: <data-dir>/wireguard/peers.json");
    println!("      add/reissue/rotate-key print one-time device private key/config/QR");
    println!("      to stdout only; it is not persisted by ProxyBot.");
    println!("      Default device config: DNS = 10.7.0.1 (server tunnel address),");
    println!("      AllowedIPs = 0.0.0.0/0 (IPv4-first; IPv6 no-leak is MIN-17/R2+R5).");
    println!();
    println!("GATEWAY CONFIG");
    println!("  singbox-config [--block-quic] [--client-ip <IP> | --devices <FILE>]");
    println!("                 [--output <FILE>] [--tun <NAME>]");
    println!("      Generate the TUN/sniff config without starting it.");
    println!("      Examples:");
    println!("        proxybot singbox-config --block-quic");
    println!("        proxybot singbox-config --devices minimal/examples/devices.json");
    println!();
    println!("MAINTENANCE");
    println!("  uninstall [--purge] [--yes]");
    println!("      Remove the binary/share; prompt for data and matched CA removal.");
    println!("      --purge  also remove database/rules/CA files");
    println!("      --yes    remove data and verified CA without prompting");
    println!("      Examples:");
    println!("        proxybot uninstall");
    println!("        proxybot uninstall --purge --yes");
    println!("  update [--version <VERSION>]");
    println!("      Download a release archive, verify SHA-256 and replace this binary.");
    println!("      Examples:");
    println!("        proxybot update");
    println!("        proxybot update --version {}", env!("CARGO_PKG_VERSION"));
    println!("  version");
    println!("      Print the CLI version.");
    println!("  list");
    println!("      Print this command reference.");
    println!();
    println!("RULES");
    println!("  rules path | show | reset");
    println!("      Print/edit the app classification YAML.");
    println!("      Examples:");
    println!("        proxybot rules path");
    println!("        proxybot rules show");
    println!("        proxybot rules reset");
    println!();
    println!("EXPERIMENTAL (root)");
    println!("  sniff [--device <IP>] [--interface <NAME>] [--duration <SECONDS>] [--log <FILE>]");
    println!("      Passive flow/DNS/SNI metadata; does not decrypt.");
    println!("      Examples:");
    println!("        sudo proxybot sniff --device 192.168.3.20 --duration 30");
    println!("  tun-probe [--duration <SECONDS>] [--address <IP>] [--peer <IP>]");
    println!("      Create a utun and print packets routed into it.");
    println!("      Examples:");
    println!("        sudo proxybot tun-probe --duration 60");
    println!();
    println!("LEGACY PF");
    println!("  `start --gateway` and `gateway install|uninstall` are unsupported");
    println!("  historical paths; use `gateway start` instead.");
    println!();
    println!("DEFAULTS");
    println!("  data     {}", default_data_dir().display());
    println!("  web UI   http://127.0.0.1:8899");
    println!("  CA page  http://<Mac LAN IP>:8090/");
    }
}
#[cfg(target_os = "macos")]
fn run_gateway(args: GatewayArgs) -> Result<()> {
    let data_dir = default_data_dir();
    match args.command {
        GatewayCommand::Start {
            block_quic,
            singbox,
            tun,
            client_ip,
            devices,
            transport,
            wg_state,
            wg_handoff,
            wg_dns_upstream,
            wg_bind,
        } => {
            match transport.as_str() {
                "singbox" => {
                    let host_program = std::env::current_exe()
                        .context("resolve proxybot executable")?;
                    let transport = gateway_transport::SingBoxTransport::new(
                        gateway_transport::SingBoxOptions {
                            singbox,
                            tun,
                            client_ip,
                            devices,
                            host_program,
                        },
                    );
                    use gateway_transport::GatewayTransport as _;
                    let policy = gateway_transport::TrafficPolicy::new(block_quic);
                    let report = transport.preflight(&policy)?;
                    if report.transport != transport.id() {
                        anyhow::bail!("gateway transport preflight reported an unexpected source");
                    }
                    let (event, outcome) = transport.start_with_outcome(&policy)?;
                    if event.transport() != transport.id() {
                        anyhow::bail!("gateway transport reported an unexpected event source");
                    }
                    gateway_run::print_start_outcome(&outcome);
                    Ok(())
                }
                "wireguard" => {
                    let options = gateway_transport::WireGuardOptions {
                        state_path: wg_state.unwrap_or_else(|| {
                            default_data_dir()
                                .join("wireguard")
                                .join("peers.json")
                        }),
                        bind_ip: wg_bind,
                        listen_port: None,
                        handoff_addr: wg_handoff,
                        dns_upstream: Some(wg_dns_upstream),
                        max_peers: 128,
                        max_tcp_connections: 64,
                    };
                    wireguard_daemon::start_detached(
                        options,
                        &gateway_transport::TrafficPolicy::new(block_quic),
                    )
                }
                other => anyhow::bail!(
                    "unknown gateway transport {other:?}; expected `singbox` or `wireguard`"
                ),
            }
        }
        GatewayCommand::Stop => {
            if wireguard_daemon::stop_detached()? {
                return Ok(());
            }
            gateway_run::stop()
        }
        GatewayCommand::Doctor(args) => gateway_doctor::run(args),
        GatewayCommand::InstallService(args) => launchd::install(args),
        GatewayCommand::UninstallService => launchd::uninstall(),
        GatewayCommand::Service(args) => launchd::run_service(args),
        GatewayCommand::Supervise(args) => gateway_run::supervise(args),
        GatewayCommand::WireGuardDaemon(args) => wireguard_daemon::run_daemon(args),
        GatewayCommand::Install {
            dry_run,
            transparent_port,
            interface,
            lan_cidr,
            block_quic,
        } => {
            eprintln!(
                "WARNING: this pf redirect/NAT gateway is LEGACY and unsupported.\n\
                 Use `proxybot gateway start` for the current TUN gateway."
            );
            let mut config = gateway::detect(transparent_port)?;
            if let Some(interface) = interface {
                config.interface = interface;
            }
            if let Some(lan_cidr) = lan_cidr {
                config.lan_cidr = lan_cidr;
            }
            config.block_quic = block_quic;
            gateway::install(&config, &data_dir, dry_run)
        }
        GatewayCommand::Uninstall { dry_run } => gateway::uninstall(&data_dir, dry_run),
        GatewayCommand::Peer(args) => {
            let detected_lan_ip = platform::lan_ip();
            let mut out = std::io::stdout().lock();
            let mut err = std::io::stderr().lock();
            wireguard_peer::run_peer_cli(args, &data_dir, &detected_lan_ip, &mut out, &mut err)?;
            Ok(())
        }
        GatewayCommand::Status => {
            if wireguard_daemon::print_status_if_present()? {
                Ok(())
            } else {
                gateway_run::status()
            }
        }
    }
}

fn run_rules(args: RulesArgs) -> Result<()> {
    let path = rules_path(&default_data_dir());
    match args.command {
        RulesCommand::Path => {
            println!("{}", path.display());
            Ok(())
        }
        RulesCommand::Show => {
            rules::Rules::ensure_file(&path)?;
            println!("{}", std::fs::read_to_string(&path)?);
            Ok(())
        }
        RulesCommand::Reset => {
            std::fs::create_dir_all(path.parent().unwrap_or(std::path::Path::new(".")))?;
            std::fs::write(&path, rules::DEFAULT_RULES_YAML)
                .with_context(|| format!("write {}", path.display()))?;
            println!("rules reset at {}", path.display());
            Ok(())
        }
    }
}

async fn run_start(args: StartArgs) -> Result<()> {
    #[cfg(target_os = "windows")]
    if args.gateway || args.block_quic {
        anyhow::bail!("gateway mode requires macOS; Windows supports the explicit HTTP proxy");
    }
    let data_dir = args.data_dir.clone().unwrap_or_else(default_data_dir);
    if args.data_dir.is_none() {
        for warning in platform::legacy_profile_warnings(&data_dir) {
            eprintln!("warning: {warning}");
        }
    }

    // Single-writer ownership is acquired before ANY port probe/bind, rules/CA
    // file work or SQLite open/migration. A second instance on the same profile
    // fails here with a typed Busy error and leaves no partial initialization.
    let profile_lease = Arc::new(proxybot_engine::ProfileLease::acquire(&data_dir)?);

    // pf redirects LAN traffic to the Mac's LAN IP (not loopback), so the
    // transparent adapter must listen on all interfaces in gateway mode.
    // PROXYBOT_TRANSPARENT_BIND=all is an explicit override for tests/dev.
    let transparent_bind_all = args.gateway
        || std::env::var("PROXYBOT_TRANSPARENT_BIND")
            .map(|value| value == "all")
            .unwrap_or(false);
    let transparent_bind: SocketAddr = if transparent_bind_all {
        ([0, 0, 0, 0], args.transparent_port).into()
    } else {
        ([127, 0, 0, 1], args.transparent_port).into()
    };

    ensure_port_available(
        ([0, 0, 0, 0], args.proxy_port).into(),
        "explicit proxy",
    )?;
    ensure_port_available(transparent_bind, "transparent adapter")?;
    ensure_port_available(([127, 0, 0, 1], args.web_port).into(), "web UI")?;
    ensure_port_available(([0, 0, 0, 0], args.ca_port).into(), "device CA page")?;

    let passthrough_path = platform::passthrough_path(&data_dir);

    let lan_ip = args
        .lan_ip
        .map(|ip| ip.to_string())
        .unwrap_or_else(platform::lan_ip);
    let quic_policy = std::fs::read_to_string(data_dir.join("quic-policy"))
        .map(|value| value.trim().to_string())
        .unwrap_or_else(|_| "direct".to_string());
    let setup = SetupInfo {
        platform: std::env::consts::OS.into(),
        data_dir: data_dir.display().to_string(),
        passthrough_path: passthrough_path.display().to_string(),
        gateway_supported: cfg!(target_os = "macos"),
        quic_policy,
        ca_url: format!("http://{lan_ip}:{}/ca.crt", args.ca_port),
        ca_page_url: format!("http://{lan_ip}:{}/", args.ca_port),
        lan_ip: lan_ip.clone(),
        proxy_port: args.proxy_port,
        transparent_port: args.transparent_port,
        web_port: args.web_port,
        ca_port: args.ca_port,
        gateway_active: args.gateway,
    };
    let status_dir = data_dir.clone();
    let config = proxybot_engine::EngineConfig::new(env!("CARGO_PKG_VERSION"))
        .with_setup(setup.clone())
        .with_gateway_status(Arc::new(move || {
            gateway_ui::current_status(&status_dir)
        }))
        .with_event_capacity(512)
        .with_profile_lease(profile_lease.clone());
    // Schema negotiation/open happens before creating rules/passthrough files,
    // CA material, listeners or discovery metadata. An incompatible schema is
    // rejected with no runtime/profile side effects and zero database writes.
    let store = Arc::new(store::Store::open_with_profile(
        &data_dir.join("history.sqlite"),
        config,
        profile_lease.clone(),
    )?);

    let (rules_path, rules_migration) = proxybot_engine::rules::ensure_profile_rules(&data_dir)?;
    if rules_migration.migrated_from_legacy {
        eprintln!(
            "notice: migrated legacy Desktop rules to {}",
            rules_path.display()
        );
    }
    if rules_migration.ignored_legacy {
        eprintln!(
            "warning: legacy Desktop rules file {} was ignored; canonical shared rules remain {} (merge/remove the legacy file manually)",
            data_dir.join("rules").join(proxybot_engine::rules::LEGACY_DESKTOP_RULES_FILE).display(),
            rules_path.display()
        );
    }
    let rules = Arc::new(RwLock::new(rules::Rules::load_or_default(&rules_path)));
    let passthrough = Arc::new(RwLock::new(load_passthrough(&passthrough_path)));

    // `--data-dir` must bind the handoff verifier to the same private profile
    // that the root supervisor writes. Falling back to the environment-derived
    // default here makes isolated/custom profiles silently reject every signed
    // header and downgrade Gateway captures to local_proxy/unknown.
    let handoff_file = if std::env::var_os("PROXYBOT_HANDOFF_KEY_FILE").is_some() {
        gateway_handoff::default_handoff_file_path()
    } else {
        gateway_handoff::handoff_file_path(&data_dir)
    };
    let handoff_runtime = gateway_handoff::HandoffRuntime::with_key_file(handoff_file);

    // Engine runtime owns CA lifecycle, the explicit MITM proxy/capture
    // handler, the transparent adapter and their shutdown/join/port cleanup.
    let proxy_addr: SocketAddr = ([0, 0, 0, 0], args.proxy_port).into();
    let explicit_addr: SocketAddr = ([127, 0, 0, 1], args.proxy_port).into();
    let capture_sink: Arc<dyn proxybot_engine::CaptureSink> = store.clone();
    let engine_control: Arc<dyn proxybot_engine::EngineControl> = store.clone();
    let runtime_config = proxybot_engine::RuntimeConfig::new(
        proxy_addr,
        transparent_bind,
        explicit_addr,
        &data_dir,
        capture_sink,
        engine_control,
        rules.clone(),
        passthrough.clone(),
        handoff_runtime,
    )
    .with_profile_lease(profile_lease.clone());
    let mut runtime = proxybot_engine::CaptureRuntime::start(runtime_config).await?;
    let ca_pem = Arc::new(runtime.ca_cert_pem().to_string());
    let ca_fingerprint = proxybot_engine::runtime::ca::certificate_fingerprint_sha256(&ca_pem)
        .context("compute local CA SHA-256 fingerprint")?;

    let web_url = format!("http://127.0.0.1:{}", args.web_port);
    let mut capabilities = vec![
        proxybot_engine::ProfileCapability::Proxy,
        proxybot_engine::ProfileCapability::Transparent,
        proxybot_engine::ProfileCapability::TlsMitm,
        proxybot_engine::ProfileCapability::WebUi,
        proxybot_engine::ProfileCapability::DeviceCaPage,
    ];
    if args.gateway {
        capabilities.push(proxybot_engine::ProfileCapability::GatewayLegacy);
    }
    #[cfg(target_os = "macos")]
    capabilities.push(proxybot_engine::ProfileCapability::GatewayBeta);
    let metadata = proxybot_engine::ProfileMetadata::for_lease(
        &profile_lease,
        env!("CARGO_PKG_VERSION"),
        store.schema_generation(),
        capabilities,
        proxybot_engine::ProfilePorts {
            proxy: args.proxy_port,
            transparent: args.transparent_port,
            web: args.web_port,
            ca: args.ca_port,
        },
        web_url.clone(),
    )
    .with_ca_fingerprint(ca_fingerprint.clone());
    profile_lease.publish(metadata)?;

    let web_state = web::WebState {
        store: store.clone(),
        rules: rules.clone(),
        rules_path: rules_path.clone(),
        ca_pem,
        setup: Arc::new(setup),
    };

    let web_addr: SocketAddr = ([127, 0, 0, 1], args.web_port).into();
    let web_task = tokio::spawn(web::serve(web_state.clone(), web_addr));
    let ca_state = web_state.clone();
    let ca_addr: SocketAddr = ([0, 0, 0, 0], args.ca_port).into();
    let ca_task = tokio::spawn(web::serve_ca_page(ca_state, ca_addr));

    #[cfg(target_os = "macos")]
    let mut gateway_installed = false;
    #[cfg(target_os = "macos")]
    if args.gateway {
        eprintln!(
            "WARNING: --gateway is experimental on macOS. pf redirect delivery is unreliable\n\
             and a stopped/failed gateway can leave the test device without internet.\n\
             Prefer plain `proxybot start` with the device Wi-Fi HTTP proxy."
        );
        let mut config = gateway::detect(args.transparent_port)?;
        config.block_quic = args.block_quic;
        gateway::install(&config, &data_dir, false)?;
        gateway_installed = true;
    }

    println!();
    println!("ProxyBot is running");
    println!("  Web UI          {web_url}");
    println!(
        "  Explicit proxy  {lan_ip}:{}  (device Wi-Fi HTTP proxy)",
        args.proxy_port
    );
    if args.gateway {
        println!("  Gateway         LEGACY pf side-router enabled (unsupported)");
    } else {
        #[cfg(target_os = "macos")]
        println!("  Gateway Beta    sudo proxybot gateway start --transport singbox  (Wi-Fi-only transparent gateway; root + external sing-box)");
    }
    if args.gateway && args.block_quic {
        println!("  QUIC            blocked for the device subnet (forces TCP fallback)");
    }
    println!(
        "  CA page         http://{lan_ip}:{}/  (open on the test device)",
        args.ca_port
    );
    println!("  Data            {}", data_dir.display());
    println!("  CA SHA-256      {ca_fingerprint}");
    println!("  Passthrough     {}", passthrough_path.display());
    println!("Press Ctrl+C to stop.");
    println!();

    if !args.no_open {
        platform::open_browser(&web_url);
    }

    tokio::signal::ctrl_c().await?;
    println!("stopping...");
    #[cfg(target_os = "macos")]
    if gateway_installed {
        if let Err(error) = gateway::uninstall(&data_dir, false) {
            eprintln!("warning: failed to remove gateway rules: {error}");
        }
    }
    web_task.abort();
    ca_task.abort();
    let _ = web_task.await;
    let _ = ca_task.await;
    let shutdown_result = runtime.shutdown().await;
    if let Err(error) = profile_lease.clear_discovery() {
        eprintln!("warning: failed to clear profile discovery metadata: {error}");
    }
    // Stop the capture runtime and engine worker before releasing the OS
    // profile lease; Arc clones in runtime/engine make RAII cover all paths,
    // and this explicit ordering guarantees graceful shutdown releases last.
    drop(runtime);
    drop(store);
    drop(profile_lease);
    shutdown_result?;
    Ok(())
}

fn ensure_port_available(addr: SocketAddr, label: &str) -> Result<()> {
    std::net::TcpListener::bind(addr).map(drop).with_context(|| {
        format!(
            "{label} port {addr} is already in use; stop the previous ProxyBot process and retry"
        )
    })
}

pub(crate) fn default_data_dir() -> PathBuf {
    platform::data_dir()
}

fn rules_path(data_dir: &std::path::Path) -> PathBuf {
    proxybot_engine::rules::profile_rules_path(data_dir)
}

/// Domain suffixes that are forwarded without TLS interception. Hosts that
/// appear to reject the ProxyBot CA can be routed around with this list; their
/// traffic is visible as a TLS attempt but cannot be decrypted.
fn load_passthrough(path: &std::path::Path) -> Vec<String> {
    if !path.exists() {
        let _ = std::fs::write(
            path,
            "# Host suffixes to pass through WITHOUT TLS interception.\n             # Use this for certificate-pinned apps (e.g. douyin.com) so they keep\n             # working; traffic is still recorded as a TLS attempt, but not decrypted.\n             # One suffix per line; subdomains match automatically.\n             # douyin.com\n",
        );
    }
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_string)
        .collect()
}
