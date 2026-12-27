//! Lite rendering of the engine-owned, non-printing Gateway compatibility
//! doctor. All checks and typed statuses come from
//! `proxybot_engine::gateway::doctor`; this module only parses CLI arguments
//! and formats the report for humans.

use anyhow::{bail, Result};
use proxybot_engine::gateway::doctor::{
    compatibility_doctor, CompatibilityCheck, CompatibilityDoctorReport, CompatibilityDoctorRequest,
};
use proxybot_engine::gateway::transport::TransportId;

#[derive(clap::Args, Debug, Clone)]
pub struct DoctorArgs {
    /// Explicit backend to inspect: `singbox` (Beta compatibility) or `wireguard` (Release Candidate, opt-in). Omit to inspect the unchanged legacy default.
    #[arg(long)]
    pub transport: Option<String>,
    /// sing-box binary to stat (never executed by the doctor).
    #[arg(long)]
    pub singbox: Option<std::path::PathBuf>,
    /// TUN interface name the SingBox Beta compatibility start would use.
    #[arg(long, default_value = "utun6")]
    pub tun: String,
    /// WireGuard peer state file for the Release Candidate opt-in preflight.
    #[arg(long)]
    pub wg_state: Option<std::path::PathBuf>,
    /// Inspect the `--block-quic` toggle that would be passed to `gateway start`.
    #[arg(long)]
    pub block_quic: bool,
}

fn parse_transport(value: Option<&str>) -> Result<Option<TransportId>> {
    match value {
        None => Ok(None),
        Some("singbox") => Ok(Some(TransportId::SingBox)),
        Some("wireguard") => Ok(Some(TransportId::WireGuard)),
        Some(other) => {
            bail!("unknown gateway transport {other:?}; expected `singbox` or `wireguard`")
        }
    }
}

fn render_check(check: &CompatibilityCheck) -> Vec<String> {
    let mut lines = vec![
        format!(
            "  [{}] {} ({})",
            check.status.label(),
            check.title,
            check.id
        ),
        format!("    {}", check.detail),
    ];
    if let Some(hint) = &check.hint {
        lines.push(format!("    hint: {hint}"));
    }
    lines
}

/// Render the typed report as plain text. No printing happens in the engine.
pub fn render_report(report: &CompatibilityDoctorReport) -> String {
    let mut lines = vec![
        format!(
            "Gateway compatibility doctor (schema v{})",
            report.schema_version
        ),
        format!("  platform: {}", report.platform),
        format!(
            "  default backend: {}",
            report.default_transport.display_label()
        ),
        format!(
            "  effective backend: {} ({})",
            report.effective_transport.display_label(),
            report.selection_source.as_str()
        ),
        format!("  block_quic requested: {}", report.block_quic),
        format!("  overall: {}", report.overall.label()),
    ];
    for check in &report.checks {
        lines.extend(render_check(check));
    }
    lines.push(format!(
        "  fully verified: {} (UNKNOWN checks are not success)",
        report.fully_verified()
    ));
    lines.join("\n") + "\n"
}

pub fn run(args: DoctorArgs) -> Result<()> {
    let transport = parse_transport(args.transport.as_deref())?;
    let request = CompatibilityDoctorRequest {
        transport,
        singbox: args.singbox,
        tun: args.tun,
        wireguard_state: args.wg_state,
        block_quic: args.block_quic,
    };
    let report = compatibility_doctor(&request);
    print!("{}", render_report(&report));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proxybot_engine::gateway::doctor::{DoctorSelectionSource, DoctorStatus};

    fn sample_report(overall: DoctorStatus) -> CompatibilityDoctorReport {
        CompatibilityDoctorReport {
            schema_version: 1,
            platform: "macos".into(),
            default_transport: TransportId::SingBox,
            effective_transport: TransportId::SingBox,
            selection_source: DoctorSelectionSource::LegacyDefault,
            block_quic: false,
            checks: vec![
                CompatibilityCheck {
                    id: "backend_selection".into(),
                    title: "backend selection".into(),
                    status: DoctorStatus::Info,
                    detail: "SingBox (Beta compatibility); legacy default".into(),
                    hint: None,
                },
                CompatibilityCheck {
                    id: "singbox_version_compatibility".into(),
                    title: "sing-box version compatibility".into(),
                    status: DoctorStatus::Unknown,
                    detail: "not verified".into(),
                    hint: Some("check manually".into()),
                },
            ],
            overall,
        }
    }

    #[test]
    fn renders_typed_statuses_and_never_renders_unknown_as_ok() {
        let rendered = render_report(&sample_report(DoctorStatus::Unknown));
        assert!(rendered.contains("[UNKNOWN] sing-box version compatibility"));
        assert!(rendered.contains("not verified"));
        assert!(rendered.contains("hint: check manually"));
        assert!(rendered.contains("SingBox (Beta compatibility)"));
        assert!(rendered.contains("overall: UNKNOWN"));
        assert!(rendered.contains("fully verified: false"));
        assert!(!rendered.contains("[OK] sing-box version compatibility"));
        assert!(!rendered.contains("overall: OK"));
    }

    #[test]
    fn transport_argument_is_explicit_or_legacy_default() {
        assert_eq!(parse_transport(None).unwrap(), None);
        assert_eq!(
            parse_transport(Some("singbox")).unwrap(),
            Some(TransportId::SingBox)
        );
        assert_eq!(
            parse_transport(Some("wireguard")).unwrap(),
            Some(TransportId::WireGuard)
        );
        let error = parse_transport(Some("bogus")).unwrap_err();
        assert!(error.to_string().contains("unknown gateway transport"));
        assert!(error.to_string().contains("singbox"));
        assert!(error.to_string().contains("wireguard"));
    }
}
