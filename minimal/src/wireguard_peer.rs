//! Lite CLI adapter over `proxybot-engine`'s WireGuard peer/key/state runtime.

pub use proxybot_engine::gateway::wireguard_peer::*;
use std::io::Write;
use std::path::{Path, PathBuf};

fn io_error(context: &'static str, error: impl std::fmt::Display) -> WireGuardError {
    WireGuardError::Io {
        context,
        message: error.to_string(),
    }
}

/// QR rendering mode for CLI one-time deliveries.

#[derive(Clone, Copy, Debug, PartialEq, Eq, clap::ValueEnum)]
pub enum QrOutputMode {
    Terminal,
    Svg,
    None,
}

/// `proxybot gateway peer` arguments (macOS Gateway CLI).
///
/// New states default to DNS `10.7.0.1` (the ProxyBot server tunnel address)
/// and IPv4-first device AllowedIPs `0.0.0.0/0`; IPv6 no-leak enforcement is
/// owned by MIN-17 / R2+R5 validation, not claimed by this CLI.
#[derive(clap::Args, Debug)]
pub struct PeerCliArgs {
    /// WireGuard state file (default: <data-dir>/wireguard/peers.json)
    #[arg(long, global = true)]
    pub state: Option<PathBuf>,
    /// Endpoint host override persisted when initializing a NEW state file
    /// (IPv4, IPv6, or hostname). Existing states must match or omit this flag.
    #[arg(long, global = true)]
    pub endpoint_host: Option<String>,
    /// Endpoint port override persisted when initializing a NEW state file
    /// (defaults to listen port). Existing states must match or omit this flag.
    #[arg(long, global = true)]
    pub endpoint_port: Option<u16>,
    /// Server WireGuard UDP listen port persisted for a NEW state file.
    #[arg(long, global = true)]
    pub listen_port: Option<u16>,
    /// QR output for add/reissue/rotate-key: terminal, svg, or none.
    #[arg(long, global = true, value_enum, default_value_t = QrOutputMode::Terminal)]
    pub qr: QrOutputMode,
    /// Current LAN IP for automatic endpoint and endpoint-hints (default: detected).
    #[arg(long, global = true)]
    pub lan_ip: Option<String>,
    #[command(subcommand)]
    pub command: PeerCommand,
}

/// Subcommands for peer configuration, key lifecycle, and QR onboarding.
#[derive(clap::Subcommand, Debug, Clone)]
pub enum PeerCommand {
    /// List peers (public metadata only; never prints device secrets).
    List,
    /// Add a peer; prints its one-time device delivery (private key/config/QR).
    Add {
        /// Display name for the peer.
        name: String,
    },
    /// Rename an existing peer.
    Rename {
        /// Peer id.
        id: String,
        /// New display name.
        name: String,
    },
    /// Revoke a peer; its old public key becomes invalid immediately.
    Revoke {
        /// Peer id.
        id: String,
    },
    /// Reissue a peer with a new device keypair and one-time delivery
    /// (old device public key becomes invalid immediately).
    Reissue {
        /// Peer id.
        id: String,
    },
    /// Rotate a peer's device keypair (same lifecycle as reissue).
    RotateKey {
        /// Peer id.
        id: String,
    },
    /// Rotate the server keypair; active peers require reissue.
    RotateServer,
    /// Show host-IP endpoint change hints for active peers.
    EndpointHints,
    /// Print the server WireGuard config (contains the server PRIVATE key!).
    ServerConfig,
}

fn cli_state_path(args: &PeerCliArgs, default_data_dir: &Path) -> PathBuf {
    args.state
        .clone()
        .unwrap_or_else(|| default_data_dir.join("wireguard").join("peers.json"))
}

fn cli_config_from_args(args: &PeerCliArgs) -> Result<WireGuardServerConfig, WireGuardError> {
    let mut config = WireGuardServerConfig::default();
    if let Some(port) = args.listen_port {
        config.listen_port = port;
    }
    config.endpoint = EndpointConfig {
        host: args.endpoint_host.clone(),
        port: args.endpoint_port,
    };
    config.validate()?;
    Ok(config)
}

fn cli_validate_existing_overrides(
    config: &WireGuardServerConfig,
    args: &PeerCliArgs,
) -> Result<(), WireGuardError> {
    if let Some(port) = args.listen_port {
        if config.listen_port != port {
            return Err(WireGuardError::ConfigConflict(format!(
                "persisted listen_port is {}; provided --listen-port {port}",
                config.listen_port
            )));
        }
    }
    if let Some(host) = &args.endpoint_host {
        if config.endpoint.host.as_deref() != Some(host.as_str()) {
            return Err(WireGuardError::ConfigConflict(
                "persisted endpoint host differs from --endpoint-host; endpoint overrides can only be set when initializing a new state file".to_string(),
            ));
        }
    }
    if let Some(port) = args.endpoint_port {
        if config.endpoint.port != Some(port) {
            return Err(WireGuardError::ConfigConflict(
                "persisted endpoint port differs from --endpoint-port; endpoint overrides can only be set when initializing a new state file".to_string(),
            ));
        }
    }
    Ok(())
}

fn cli_open_existing(
    args: &PeerCliArgs,
    state_path: &Path,
) -> Result<WireGuardPeerManager, WireGuardError> {
    let manager = WireGuardPeerManager::open_existing(state_path)?;
    cli_validate_existing_overrides(manager.config(), args)?;
    Ok(manager)
}

fn cli_open_for_add(
    args: &PeerCliArgs,
    state_path: &Path,
) -> Result<WireGuardPeerManager, WireGuardError> {
    if state_path.exists() {
        cli_open_existing(args, state_path)
    } else {
        let config = cli_config_from_args(args)?;
        WireGuardPeerManager::open_or_init(state_path, config)
    }
}

fn cli_write(out: &mut dyn Write, text: &str) -> Result<(), WireGuardError> {
    out.write_all(text.as_bytes())
        .map_err(|error| io_error("write WireGuard CLI output", error))
}

fn cli_writeln(out: &mut dyn Write, text: &str) -> Result<(), WireGuardError> {
    cli_write(out, text)?;
    cli_write(out, "\n")
}

fn peer_status_label(status: PeerStatus) -> &'static str {
    match status {
        PeerStatus::Active => "active",
        PeerStatus::Revoked => "revoked",
    }
}

fn cli_write_peer_line(out: &mut dyn Write, peer: &PeerSummary) -> Result<(), WireGuardError> {
    let public_key = peer.public_key.as_deref().unwrap_or("-");
    let mode = if peer.issued_endpoint_auto {
        "auto"
    } else {
        "override"
    };
    cli_writeln(
        out,
        &format!(
            "- id={} status={} tunnel_ip={} name={} public_key={} generation={} endpoint={} mode={}",
            peer.id,
            peer_status_label(peer.status),
            peer.tunnel_ip,
            peer.name,
            public_key,
            peer.generation,
            peer.issued_endpoint,
            mode
        ),
    )
}

fn cli_write_list(
    out: &mut dyn Write,
    state_path: &Path,
    manager: &WireGuardPeerManager,
) -> Result<(), WireGuardError> {
    let peers = manager.list_peers();
    cli_writeln(out, &format!("State: {}", state_path.display()))?;
    cli_writeln(
        out,
        &format!("Server public key: {}", manager.server_public_key()),
    )?;
    cli_writeln(
        out,
        &format!("Server key generation: {}", manager.server_key_generation()),
    )?;
    cli_writeln(out, &format!("Peers: {}", peers.len()))?;
    for peer in &peers {
        cli_write_peer_line(out, peer)?;
    }
    Ok(())
}

fn cli_write_delivery(
    out: &mut dyn Write,
    err: &mut dyn Write,
    qr_mode: QrOutputMode,
    delivery: &PeerDelivery,
) -> Result<(), WireGuardError> {
    cli_writeln(
        err,
        "WARNING: one-time WireGuard device delivery is written to stdout only; it is not persisted. Do not log or share it.",
    )?;
    cli_writeln(
        out,
        "ONE-TIME WireGuard device delivery (not persisted; copy to the device now)",
    )?;
    cli_writeln(
        out,
        &format!(
            "Peer: {} ({})  status={}",
            delivery.peer().name,
            delivery.peer().id,
            peer_status_label(delivery.peer().status)
        ),
    )?;
    cli_writeln(out, &format!("Tunnel IP: {}/32", delivery.peer().tunnel_ip))?;
    cli_writeln(
        out,
        &format!("Endpoint: {}", delivery.endpoint().host_port()),
    )?;
    cli_writeln(
        out,
        &format!("Server public key: {}", delivery.server_public_key()),
    )?;
    cli_writeln(
        out,
        &format!(
            "Device private key: {}",
            delivery.device_private_key_base64()
        ),
    )?;
    cli_writeln(out, "----- WireGuard device config (one-time) -----")?;
    cli_write(out, delivery.config_text())?;
    cli_writeln(out, "----- end device config -----")?;
    match qr_mode {
        QrOutputMode::Terminal => {
            cli_writeln(out, "----- QR (terminal) -----")?;
            cli_write(out, delivery.qr_terminal())?;
            cli_writeln(out, "")?;
            cli_writeln(out, "----- end QR -----")?;
        }
        QrOutputMode::Svg => {
            cli_writeln(out, "----- QR (SVG) -----")?;
            cli_write(out, delivery.qr_svg())?;
            cli_writeln(out, "")?;
            cli_writeln(out, "----- end QR -----")?;
        }
        QrOutputMode::None => {}
    }
    out.flush()
        .map_err(|error| io_error("flush WireGuard CLI output", error))
}

/// Run one `proxybot gateway peer ...` command. All output goes to the supplied
/// writers; errors never include private keys, configs, or QR payloads.
pub fn run_peer_cli(
    args: PeerCliArgs,
    default_data_dir: &Path,
    detected_lan_ip: &str,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<(), WireGuardError> {
    let state_path = cli_state_path(&args, default_data_dir);
    let current_lan_ip = args
        .lan_ip
        .as_deref()
        .unwrap_or(detected_lan_ip)
        .to_string();
    let command = args.command.clone();
    match command {
        PeerCommand::List => {
            let manager = cli_open_existing(&args, &state_path)?;
            cli_write_list(out, manager.state_path(), &manager)?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::Add { name } => {
            let mut manager = cli_open_for_add(&args, &state_path)?;
            let delivery = manager.add_peer(&name, Some(&current_lan_ip))?;
            if let Some(public_key) = &delivery.peer().public_key {
                if !manager.is_public_key_authorized(public_key) {
                    return Err(WireGuardError::CorruptState(
                        "new peer public key is not authorized after persistence".to_string(),
                    ));
                }
            }
            cli_write_delivery(out, err, args.qr, &delivery)?;
            cli_writeln(
                out,
                &format!("Peer saved in state: {}", manager.state_path().display()),
            )
        }
        PeerCommand::Rename { id, name } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let renamed = manager.rename_peer(&id, &name)?;
            let peer = manager.get_peer(&renamed.id)?;
            cli_writeln(out, &format!("Renamed peer {} -> {}", peer.id, peer.name))?;
            cli_write_peer_line(out, &peer)?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::Revoke { id } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let revoked = manager.revoke_peer(&id)?;
            let peer = manager.get_peer(&revoked.id)?;
            cli_writeln(out, &format!("Revoked peer {} ({})", peer.id, peer.name))?;
            cli_write_peer_line(out, &peer)?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::Reissue { id } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let delivery = manager.reissue_peer(&id, Some(&current_lan_ip))?;
            if let Some(public_key) = &delivery.peer().public_key {
                if !manager.is_public_key_authorized(public_key) {
                    return Err(WireGuardError::CorruptState(
                        "reissued peer public key is not authorized after persistence".to_string(),
                    ));
                }
            }
            cli_write_delivery(out, err, args.qr, &delivery)?;
            Ok(())
        }
        PeerCommand::RotateKey { id } => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let delivery = manager.rotate_peer_key(&id, Some(&current_lan_ip))?;
            if let Some(public_key) = &delivery.peer().public_key {
                if !manager.is_public_key_authorized(public_key) {
                    return Err(WireGuardError::CorruptState(
                        "rotated peer public key is not authorized after persistence".to_string(),
                    ));
                }
            }
            cli_write_delivery(out, err, args.qr, &delivery)?;
            Ok(())
        }
        PeerCommand::RotateServer => {
            let mut manager = cli_open_existing(&args, &state_path)?;
            let rotation = manager.rotate_server_key()?;
            cli_writeln(
                out,
                &format!("Server key generation: {}", rotation.server_key_generation),
            )?;
            cli_writeln(
                out,
                &format!(
                    "Previous server public key: {}",
                    rotation.previous_server_public_key
                ),
            )?;
            cli_writeln(
                out,
                &format!("New server public key: {}", rotation.server_public_key),
            )?;
            cli_writeln(
                out,
                &format!(
                    "Reissue required for {} active peer(s):",
                    rotation.reissue_required_peers.len()
                ),
            )?;
            for peer in &rotation.reissue_required_peers {
                cli_writeln(
                    out,
                    &format!(
                        "- id={} name={} tunnel_ip={}",
                        peer.id, peer.name, peer.tunnel_ip
                    ),
                )?;
            }
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::EndpointHints => {
            let manager = cli_open_existing(&args, &state_path)?;
            let endpoint = manager.config().effective_endpoint(Some(&current_lan_ip))?;
            let hints = manager.endpoint_change_hints(Some(&current_lan_ip))?;
            cli_writeln(out, &format!("LAN IP checked: {current_lan_ip}"))?;
            cli_writeln(
                out,
                &format!(
                    "Current effective endpoint: {} ({})",
                    endpoint.host_port(),
                    if endpoint.automatic {
                        "automatic"
                    } else {
                        "override"
                    }
                ),
            )?;
            if hints.is_empty() {
                cli_writeln(out, "No stale peer endpoints detected.")?;
            } else {
                cli_writeln(out, &format!("Endpoint change hints: {}", hints.len()))?;
                for hint in &hints {
                    cli_writeln(
                        out,
                        &format!(
                            "- peer={} name={} issued={} current={} auto_issued={} auto_current={}",
                            hint.peer_id,
                            hint.peer_name,
                            hint.issued_endpoint,
                            hint.current_endpoint,
                            hint.issued_endpoint_auto,
                            hint.current_endpoint_auto
                        ),
                    )?;
                    cli_writeln(out, &format!("  {}", hint.message))?;
                }
            }
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
        PeerCommand::ServerConfig => {
            let manager = cli_open_existing(&args, &state_path)?;
            let config = manager.server_config_text()?;
            cli_writeln(
                err,
                "WARNING: WireGuard server config contains the server PRIVATE key. Do not log, share, or commit it.",
            )?;
            cli_write(out, config.expose())?;
            out.flush()
                .map_err(|error| io_error("flush WireGuard CLI output", error))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "proxybot-wg-peer-{label}-{}-{}",
                std::process::id(),
                TEST_DIR_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).expect("create test dir");
            Self { path }
        }

        fn state_path(&self) -> PathBuf {
            self.path.join("wireguard").join("peers.json")
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[derive(clap::Parser)]
    struct TestPeerParser {
        #[command(flatten)]
        peer: PeerCliArgs,
    }

    #[allow(clippy::too_many_arguments)]
    fn run_cli(
        state: Option<&Path>,
        default_data_dir: &Path,
        detected_lan_ip: &str,
        qr: QrOutputMode,
        lan_ip: Option<&str>,
        endpoint_host: Option<&str>,
        endpoint_port: Option<u16>,
        command: PeerCommand,
    ) -> Result<(String, String), WireGuardError> {
        let args = PeerCliArgs {
            state: state.map(Path::to_path_buf),
            endpoint_host: endpoint_host.map(str::to_string),
            endpoint_port,
            listen_port: None,
            qr,
            lan_ip: lan_ip.map(str::to_string),
            command,
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        {
            use clap::Parser as _;
            let _ = TestPeerParser::try_parse_from(["peer", "list", "--state", "/tmp/unused"]);
        }
        run_peer_cli(args, default_data_dir, detected_lan_ip, &mut out, &mut err)?;
        Ok((
            String::from_utf8(out).expect("utf8 stdout"),
            String::from_utf8(err).expect("utf8 stderr"),
        ))
    }

    fn field_from_line(line: &str, key: &str) -> Option<String> {
        let prefix = format!("{key}=");
        line.split_whitespace()
            .find_map(|part| part.strip_prefix(&prefix).map(str::to_string))
    }

    fn peer_id_by_name(list_output: &str, name: &str) -> String {
        for line in list_output.lines() {
            if line.starts_with("- id=") && field_from_line(line, "name").as_deref() == Some(name) {
                return field_from_line(line, "id").expect("peer id");
            }
        }
        panic!("peer {name} not found in list output:\n{list_output}");
    }

    fn peer_public_by_id(list_output: &str, id: &str) -> String {
        for line in list_output.lines() {
            if line.starts_with(&format!("- id={id} ")) {
                return field_from_line(line, "public_key").expect("peer public key");
            }
        }
        panic!("peer id {id} not found in list output:\n{list_output}");
    }

    fn value_after(output: &str, prefix: &str) -> String {
        output
            .lines()
            .find_map(|line| line.strip_prefix(prefix).map(str::to_string))
            .unwrap_or_else(|| panic!("line prefix {prefix:?} not found in output:\n{output}"))
    }

    #[test]
    fn cli_parses_global_flags_after_subcommand() {
        use clap::Parser as _;
        let parsed = TestPeerParser::try_parse_from([
            "peer",
            "add",
            "Alice",
            "--state",
            "/tmp/peers.json",
            "--endpoint-host",
            "wg.example.test",
            "--endpoint-port",
            "51821",
            "--listen-port",
            "51822",
            "--qr",
            "svg",
            "--lan-ip",
            "192.168.1.20",
        ])
        .expect("parse peer add");
        assert_eq!(parsed.peer.state, Some(PathBuf::from("/tmp/peers.json")));
        assert_eq!(
            parsed.peer.endpoint_host.as_deref(),
            Some("wg.example.test")
        );
        assert_eq!(parsed.peer.endpoint_port, Some(51821));
        assert_eq!(parsed.peer.listen_port, Some(51822));
        assert_eq!(parsed.peer.qr, QrOutputMode::Svg);
        assert_eq!(parsed.peer.lan_ip.as_deref(), Some("192.168.1.20"));
        match parsed.peer.command {
            PeerCommand::Add { name } => assert_eq!(name, "Alice"),
            other => panic!("unexpected command: {other:?}"),
        }
        let list = TestPeerParser::try_parse_from(["peer", "list", "--qr", "none"]).unwrap();
        assert_eq!(list.peer.qr, QrOutputMode::None);
        assert!(matches!(list.peer.command, PeerCommand::List));
    }

    #[test]
    fn cli_lifecycle_is_persistent_and_never_leaks_device_secrets() {
        let dir = TestDir::new("cli");
        let default_dir = &dir.path;
        let state_path = dir.state_path();

        let (add_out, add_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Add {
                name: "Alice".to_string(),
            },
        )
        .unwrap();
        assert!(state_path.exists());
        assert!(add_out.contains("ONE-TIME WireGuard device delivery"));
        assert!(add_out.contains("Endpoint: 192.168.1.20:51820"));
        assert!(add_out.contains("Device private key: "));
        assert!(add_out.contains("[Interface]"));
        // Default DNS is the ProxyBot tunnel address; AllowedIPs is IPv4-first.
        // IPv6 no-leak safety is not claimed here (MIN-17 / R2+R5 validation).
        assert!(add_out.contains("DNS = 10.7.0.1"));
        assert!(add_out.contains("AllowedIPs = 0.0.0.0/0"));
        assert!(!add_out.contains("QR (terminal)"));
        assert!(!add_out.contains("<svg"));
        let alice_private = value_after(&add_out, "Device private key: ");
        assert!(!add_err.contains(&alice_private));
        assert!(!add_out.contains("----- QR"));

        let (list_out, list_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        assert!(list_out.contains(&format!("State: {}", state_path.display())));
        assert!(list_out.contains("name=Alice"));
        assert!(list_out.contains("status=active"));
        assert!(list_out.contains("tunnel_ip=10.7.0.2"));
        assert!(!list_out.contains(&alice_private));
        assert!(!list_out.contains("Device private key"));
        assert!(!list_out.contains("[Interface]"));
        assert!(list_err.is_empty());
        let alice_id = peer_id_by_name(&list_out, "Alice");
        let alice_public = peer_public_by_id(&list_out, &alice_id);
        assert!(!alice_public.is_empty() && alice_public != "-");

        // Reissue with SVG QR: one-time delivery only on stdout, new key.
        let (reissue_out, reissue_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::Svg,
            None,
            None,
            None,
            PeerCommand::Reissue {
                id: alice_id.clone(),
            },
        )
        .unwrap();
        let alice_private_2 = value_after(&reissue_out, "Device private key: ");
        assert_ne!(alice_private_2, alice_private);
        assert!(!reissue_out.contains(&alice_private));
        assert!(reissue_out.contains("DNS = 10.7.0.1"));
        assert!(reissue_out.contains("<?xml"));
        assert!(reissue_out.contains("<svg"));
        assert!(!reissue_err.contains(&alice_private));
        assert!(!reissue_err.contains(&alice_private_2));
        let (list_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        let alice_public_2 = peer_public_by_id(&list_out, &alice_id);
        assert_ne!(alice_public, alice_public_2);

        // Revoke: public key removed and old key no longer in list.
        let (revoke_out, revoke_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Revoke {
                id: alice_id.clone(),
            },
        )
        .unwrap();
        assert!(revoke_out.contains("status=revoked"));
        assert!(revoke_out.contains("public_key=-"));
        assert!(!revoke_out.contains(&alice_private_2));
        assert!(!revoke_out.contains("[Interface]"));
        assert!(!revoke_err.contains(&alice_private_2));
        let error = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Reissue {
                id: alice_id.clone(),
            },
        )
        .unwrap_err();
        assert!(matches!(error, WireGuardError::PeerRevoked(_)));
        assert!(!error.to_string().contains(&alice_private_2));

        // Add Bob after restart (fresh CLI invocation), terminal QR on request.
        let (bob_out, bob_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::Terminal,
            None,
            None,
            None,
            PeerCommand::Add {
                name: "Bob".to_string(),
            },
        )
        .unwrap();
        let bob_private = value_after(&bob_out, "Device private key: ");
        assert_ne!(bob_private, alice_private_2);
        assert!(bob_out.contains("QR (terminal)"));
        assert!(bob_out.chars().any(|c| c == '█' || c == '▀' || c == '▄'));
        assert!(!bob_out.contains("tunnel_ip"));
        assert!(bob_out.contains("Tunnel IP: 10.7.0.2/32"));
        assert!(!bob_err.contains(&bob_private));
        assert!(!bob_err.contains(&alice_private_2));

        let (list_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        let bob_id = peer_id_by_name(&list_out, "Bob");
        assert_eq!(peer_public_by_id(&list_out, &alice_id), "-");
        assert!(peer_public_by_id(&list_out, &bob_id) != "-");
        assert!(!list_out.contains(&bob_private));
        assert!(!list_out.contains(&alice_private_2));

        // Rename must not emit secrets.
        let (rename_out, rename_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::Rename {
                id: bob_id.clone(),
                name: "Bob Renamed".to_string(),
            },
        )
        .unwrap();
        assert!(rename_out.contains("Renamed peer"));
        assert!(rename_out.contains("name=Bob Renamed"));
        assert!(!rename_out.contains(&bob_private));
        assert!(!rename_out.contains("[Interface]"));
        assert!(!rename_err.contains(&bob_private));

        // Rotate-key with no QR, then endpoint-hints after host IP change.
        let (rotate_out, rotate_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::RotateKey { id: bob_id.clone() },
        )
        .unwrap();
        let bob_private_2 = value_after(&rotate_out, "Device private key: ");
        assert_ne!(bob_private, bob_private_2);
        assert!(rotate_out.contains("DNS = 10.7.0.1"));
        assert!(!rotate_err.contains(&bob_private_2));
        let (hint_out, hint_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            Some("192.168.1.30"),
            None,
            None,
            PeerCommand::EndpointHints,
        )
        .unwrap();
        assert!(hint_out.contains("issued=192.168.1.20:51820"));
        assert!(hint_out.contains("current=192.168.1.30:51820"));
        assert!(hint_out.contains("reissue"));
        assert!(!hint_out.contains(&bob_private_2));
        assert!(!hint_err.contains(&bob_private_2));

        // Server config explicitly prints the server private key with a warning.
        let (server_out, server_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::ServerConfig,
        )
        .unwrap();
        let stored: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        let server_private = stored["server_private_key"].as_str().unwrap();
        assert!(server_out.contains(&format!("PrivateKey = {server_private}")));
        assert!(server_err.contains("WARNING"));
        assert!(server_err.contains("PRIVATE key"));
        assert!(!server_err.contains(server_private));
        assert!(!server_out.contains(&bob_private_2));
        assert!(!server_out.contains(&alice_private_2));

        // Rotate-server output has no private keys and lists active reissue peers.
        let (rotation_out, rotation_err) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::RotateServer,
        )
        .unwrap();
        assert!(rotation_out.contains("New server public key:"));
        assert!(rotation_out.contains("Reissue required for 1 active peer(s)"));
        assert!(!rotation_out.contains(server_private));
        assert!(!rotation_out.contains(&bob_private_2));
        assert!(!rotation_err.contains(&bob_private_2));
        let stored_after: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&state_path).unwrap()).unwrap();
        let new_server_private = stored_after["server_private_key"]
            .as_str()
            .unwrap()
            .to_string();
        assert_ne!(new_server_private, server_private);

        // On-disk state never contains device private keys, configs, or QR data.
        let state_text = fs::read_to_string(&state_path).unwrap();
        assert!(!state_text.contains(&alice_private));
        assert!(!state_text.contains(&alice_private_2));
        assert!(!state_text.contains(&bob_private));
        assert!(!state_text.contains(&bob_private_2));
        assert!(!state_text.contains("[Interface]"));
        assert!(!state_text.contains("<svg"));
    }

    #[test]
    fn cli_endpoint_override_persists_and_rejects_conflict() {
        let dir = TestDir::new("cli-override");
        let default_dir = &dir.path;
        let (add_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            Some("wg.example.test"),
            Some(51999),
            PeerCommand::Add {
                name: "Override".to_string(),
            },
        )
        .unwrap();
        assert!(add_out.contains("Endpoint: wg.example.test:51999"));
        let (list_out, _) = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap();
        assert!(list_out.contains("mode=override"));
        let error = run_cli(
            None,
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            Some("other.example.test"),
            None,
            PeerCommand::List,
        )
        .unwrap_err();
        assert!(matches!(error, WireGuardError::ConfigConflict(_)));
        let missing_path = dir.path.join("missing.json");
        let missing = run_cli(
            Some(&missing_path),
            default_dir,
            "192.168.1.20",
            QrOutputMode::None,
            None,
            None,
            None,
            PeerCommand::List,
        )
        .unwrap_err();
        assert!(matches!(missing, WireGuardError::Io { .. }));
    }
}
