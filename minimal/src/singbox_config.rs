//! Lite CLI adapter over `proxybot-engine`'s sing-box config builder.

use crate::gateway_handoff::HandoffSigner;
use anyhow::{Context, Result};
#[allow(unused_imports)]
pub use proxybot_engine::gateway::singbox_config::{
    build_config, build_config_devices, load_devices, Device, DeviceFile,
};
use std::path::PathBuf;

#[derive(clap::Args)]
pub struct SingboxConfigArgs {
    /// Reject UDP/443 at the sing-box route layer (QUIC fallback test).
    #[arg(long)]
    pub block_quic: bool,
    /// Output path (default: <data>/singbox-tun-mitm.json).
    #[arg(long)]
    pub output: Option<PathBuf>,
    /// Local HTTP proxy (Hudsucker) address.
    #[arg(long, default_value = "127.0.0.1:8088")]
    pub http_proxy: String,
    /// TUN interface name.
    #[arg(long, default_value = "utun6")]
    pub tun: String,
    /// Single-device prototype: attach this source IP to the outbound metadata.
    #[arg(long, conflicts_with = "devices")]
    pub client_ip: Option<String>,
    /// Device identity file for source-IP-routed per-device outbounds.
    #[arg(long)]
    pub devices: Option<PathBuf>,
    /// Transparent adapter address used for plain HTTP/80.
    #[arg(long, default_value = "127.0.0.1:8089")]
    pub transparent: String,
}

pub fn run(args: SingboxConfigArgs) -> Result<()> {
    let data_dir = crate::platform::data_dir();
    std::fs::create_dir_all(&data_dir)?;
    let output = args
        .output
        .unwrap_or_else(|| data_dir.join("singbox-tun-mitm.json"));
    let generated_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(1);
    let handoff = HandoffSigner::generate_instance_lifetime(
        format!("manual-singbox-{}-{generated_at_ms}", std::process::id()),
        generated_at_ms.max(1) as u64,
        "manual-singbox-config",
    )
    .context("generate gateway handoff signer")?;
    let handoff_file = crate::gateway_handoff::default_handoff_file_path();
    let owner_uid = std::env::var("SUDO_UID")
        .ok()
        .and_then(|value| value.parse::<u32>().ok());
    handoff
        .write_key_file(&handoff_file, owner_uid)
        .with_context(|| {
            format!(
                "write gateway handoff key file {} (start the proxy in the same user context, or set PROXYBOT_HANDOFF_KEY_FILE to a writable 0600 path)",
                handoff_file.display()
            )
        })?;

    let config = if let Some(path) = args.devices.as_deref() {
        let devices = load_devices(path)?;
        build_config_devices(
            &args.http_proxy,
            &args.tun,
            &args.transparent,
            args.block_quic,
            &devices,
            &handoff,
        )?
    } else {
        build_config(
            &args.http_proxy,
            &args.tun,
            &args.transparent,
            args.block_quic,
            args.client_ip.as_deref(),
            &handoff,
        )?
    };
    std::fs::write(&output, serde_json::to_vec_pretty(&config)?)
        .with_context(|| format!("write sing-box config {}", output.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&output, std::fs::Permissions::from_mode(0o600))
            .with_context(|| format!("restrict sing-box config {}", output.display()))?;
    }

    let policy = if args.block_quic { "block" } else { "direct" };
    std::fs::write(data_dir.join("quic-policy"), policy)?;
    println!("wrote {}", output.display());
    println!("gateway handoff key file: {}", handoff_file.display());
    println!("QUIC / UDP 443 policy: {policy}");
    println!();
    println!("Run the gateway with:");
    println!("  sudo sing-box run -c {}", output.display());
    Ok(())
}
