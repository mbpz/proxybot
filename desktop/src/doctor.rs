//! Pure Desktop DTOs/model for the read-only engine Gateway compatibility doctor.
//!
//! The backend maps `proxybot_engine::gateway::doctor::CompatibilityDoctorReport`
//! into these types after redaction. No Rune, bridge, filesystem, process or
//! socket dependency lives here; the UI renders the same `overall` and per-check
//! status labels (`INFO/OK/WARN/UNKNOWN/BLOCKED`) without inventing readiness.

use proxybot_core::TransportId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GatewayDoctorStatus {
    Info,
    Ok,
    Warning,
    Unknown,
    Blocked,
}

impl GatewayDoctorStatus {
    #[allow(dead_code)]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Ok => "ok",
            Self::Warning => "warning",
            Self::Unknown => "unknown",
            Self::Blocked => "blocked",
        }
    }

    /// Same labels as the engine CLI/doctor contract.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Ok => "OK",
            Self::Warning => "WARN",
            Self::Unknown => "UNKNOWN",
            Self::Blocked => "BLOCKED",
        }
    }

    pub const fn is_problem(self) -> bool {
        matches!(self, Self::Warning | Self::Unknown | Self::Blocked)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayDoctorCheck {
    pub id: String,
    pub title: String,
    pub status: GatewayDoctorStatus,
    pub detail: String,
    pub hint: Option<String>,
}

impl GatewayDoctorCheck {
    pub fn render_line(&self) -> String {
        let mut line = format!(
            "[{}] {} ({}) — {}",
            self.status.label(),
            self.title,
            self.id,
            self.detail
        );
        if let Some(hint) = self.hint.as_deref() {
            line.push_str(&format!(" · hint: {hint}"));
        }
        line
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayDoctorReport {
    pub schema_version: u32,
    pub platform: String,
    pub default_transport: TransportId,
    pub effective_transport: TransportId,
    pub selection_source: String,
    pub block_quic: bool,
    pub checks: Vec<GatewayDoctorCheck>,
    pub overall: GatewayDoctorStatus,
}

impl GatewayDoctorReport {
    pub fn overall_label(&self) -> &'static str {
        self.overall.label()
    }

    #[allow(dead_code)]
    pub fn check(&self, id: &str) -> Option<&GatewayDoctorCheck> {
        self.checks.iter().find(|check| check.id == id)
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let mut blocked = 0;
        let mut warning = 0;
        let mut unknown = 0;
        for check in &self.checks {
            match check.status {
                GatewayDoctorStatus::Blocked => blocked += 1,
                GatewayDoctorStatus::Warning => warning += 1,
                GatewayDoctorStatus::Unknown => unknown += 1,
                GatewayDoctorStatus::Info | GatewayDoctorStatus::Ok => {}
            }
        }
        (blocked, warning, unknown)
    }

    /// Ready/OK only when the engine report says OK and no check is
    /// blocked/warning/unknown. `INFO` alone is informational, not ready.
    pub fn is_ready(&self) -> bool {
        self.overall == GatewayDoctorStatus::Ok
            && self.checks.iter().all(|check| !check.status.is_problem())
    }

    pub fn summary(&self) -> String {
        let (blocked, warning, unknown) = self.counts();
        format!(
            "doctor overall={} · effective={} · {} blocked · {} warning · {} unknown · {} checks",
            self.overall_label(),
            self.effective_transport.as_str(),
            blocked,
            warning,
            unknown,
            self.checks.len()
        )
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = vec![self.summary()];
        for check in &self.checks {
            lines.push(check.render_line());
        }
        lines
    }
}

/// Honest availability sentence for a Gateway card. Non-ready states never use
/// the ASCII words `ready`/`OK`; blocked/warning/unknown remain explicitly not
/// ready and point to the HTTP-proxy fallback.
pub fn availability_text(report: Option<&GatewayDoctorReport>, error: Option<&str>) -> String {
    match (report, error) {
        (Some(report), _) if report.is_ready() => {
            "可用性：doctor overall=OK（只读检查通过；启动仍受真实 root/TUN/pf 与外部 sing-box 条件约束）"
                .to_string()
        }
        (Some(report), _) => format!(
            "可用性：未就绪（{}）；blocked/warning/unknown 项必须修复或回退 HTTP 代理。",
            report.summary()
        ),
        (None, Some(error)) => format!(
            "可用性：doctor 查询失败/不可用（已脱敏）：{error}；不可视为就绪，请修复或回退 HTTP 代理。"
        ),
        (None, None) => {
            "可用性：UNKNOWN（尚未获取只读 doctor 报告）；不可视为就绪，请刷新或回退 HTTP 代理。"
                .to_string()
        }
    }
}

pub fn overall_text(report: Option<&GatewayDoctorReport>, error: Option<&str>) -> String {
    match (report, error) {
        (Some(report), _) => report.summary(),
        (None, Some(error)) => format!("doctor 查询失败（已脱敏）：{error}"),
        (None, None) => "doctor UNKNOWN（尚未获取）".to_string(),
    }
}

#[cfg(test)]
pub(crate) fn test_report(
    transport: TransportId,
    overall: GatewayDoctorStatus,
    checks: &[(&str, GatewayDoctorStatus)],
) -> GatewayDoctorReport {
    GatewayDoctorReport {
        schema_version: 1,
        platform: "macos".into(),
        default_transport: TransportId::SingBox,
        effective_transport: transport,
        selection_source: "explicit".into(),
        block_quic: false,
        checks: checks
            .iter()
            .map(|(id, status)| GatewayDoctorCheck {
                id: (*id).into(),
                title: format!("title {id}"),
                status: *status,
                detail: format!("detail {id}"),
                hint: Some(format!("hint {id}")),
            })
            .collect(),
        overall,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(id: &str, status: GatewayDoctorStatus) -> GatewayDoctorCheck {
        GatewayDoctorCheck {
            id: id.into(),
            title: format!("title {id}"),
            status,
            detail: format!("detail {id}"),
            hint: Some(format!("hint {id}")),
        }
    }

    fn report(
        overall: GatewayDoctorStatus,
        checks: Vec<GatewayDoctorCheck>,
    ) -> GatewayDoctorReport {
        GatewayDoctorReport {
            schema_version: 1,
            platform: "macos".into(),
            default_transport: TransportId::SingBox,
            effective_transport: TransportId::SingBox,
            selection_source: "explicit".into(),
            block_quic: false,
            checks,
            overall,
        }
    }

    #[test]
    fn status_labels_match_engine_contract() {
        assert_eq!(GatewayDoctorStatus::Info.label(), "INFO");
        assert_eq!(GatewayDoctorStatus::Ok.label(), "OK");
        assert_eq!(GatewayDoctorStatus::Warning.label(), "WARN");
        assert_eq!(GatewayDoctorStatus::Unknown.label(), "UNKNOWN");
        assert_eq!(GatewayDoctorStatus::Blocked.label(), "BLOCKED");
        assert_eq!(GatewayDoctorStatus::Blocked.as_str(), "blocked");
    }

    #[test]
    fn blocked_warning_unknown_are_never_ready_or_ok() {
        for (status, checks) in [
            (
                GatewayDoctorStatus::Blocked,
                vec![
                    check("privileges", GatewayDoctorStatus::Blocked),
                    check("tun_interface", GatewayDoctorStatus::Unknown),
                    check("launchd_service", GatewayDoctorStatus::Warning),
                    check("backend_selection", GatewayDoctorStatus::Info),
                ],
            ),
            (
                GatewayDoctorStatus::Warning,
                vec![check("launchd_service", GatewayDoctorStatus::Warning)],
            ),
            (
                GatewayDoctorStatus::Unknown,
                vec![check(
                    "singbox_version_compatibility",
                    GatewayDoctorStatus::Unknown,
                )],
            ),
            (
                GatewayDoctorStatus::Info,
                vec![check("backend_selection", GatewayDoctorStatus::Info)],
            ),
        ] {
            let report = report(status, checks);
            assert!(!report.is_ready(), "unexpected ready for {status:?}");
            let availability = availability_text(Some(&report), None);
            assert!(!availability.to_ascii_uppercase().contains("READY"));
            assert!(!availability.contains("OK"));
            assert!(availability.contains("未就绪") || availability.contains("UNKNOWN"));
            assert!(availability.contains("HTTP 代理"));
        }
    }

    #[test]
    fn ok_with_only_ok_or_info_checks_is_ready_and_renders_each_check() {
        let report = report(
            GatewayDoctorStatus::Ok,
            vec![
                check("backend_selection", GatewayDoctorStatus::Info),
                check("privileges", GatewayDoctorStatus::Ok),
            ],
        );
        assert!(report.is_ready());
        assert_eq!(report.counts(), (0, 0, 0));
        let availability = availability_text(Some(&report), None);
        assert!(availability.contains("doctor overall=OK"));
        let lines = report.render_lines();
        assert!(lines[0].contains("overall=OK"));
        assert!(lines[1].contains("[INFO] title backend_selection"));
        assert!(lines[2].contains("[OK] title privileges"));
        assert!(lines[2].contains("hint: hint privileges"));
    }

    #[test]
    fn failure_and_missing_report_are_honest_and_avoid_ready_or_ok() {
        let failed = availability_text(None, Some("backend worker stopped"));
        assert!(failed.contains("查询失败"));
        assert!(failed.contains("backend worker stopped"));
        assert!(failed.contains("HTTP 代理"));
        assert!(!failed.to_ascii_uppercase().contains("READY"));
        assert!(!failed.contains("OK"));
        let missing = availability_text(None, None);
        assert!(missing.contains("UNKNOWN"));
        assert!(missing.contains("HTTP 代理"));
        assert!(!missing.to_ascii_uppercase().contains("READY"));
        assert!(!missing.contains("OK"));
        assert_eq!(
            overall_text(None, Some("boom")),
            "doctor 查询失败（已脱敏）：boom"
        );
    }
}
