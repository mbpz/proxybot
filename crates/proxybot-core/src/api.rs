//! Small Web/CLI-facing request and response DTOs that are not tied to a
//! particular HTTP framework. Field names/JSON spellings mirror the existing
//! Lite endpoints.

use serde::{Deserialize, Serialize};

/// `GET /api/setup`, also used to render the CA page placeholders.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetupInfo {
    pub platform: String,
    pub data_dir: String,
    pub passthrough_path: String,
    pub gateway_supported: bool,
    pub lan_ip: String,
    pub quic_policy: String,
    pub proxy_port: u16,
    pub transparent_port: u16,
    pub web_port: u16,
    pub ca_port: u16,
    pub ca_url: String,
    pub ca_page_url: String,
    pub gateway_active: bool,
}

/// `GET /ca.crt` payload. The private key is never part of any DTO.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaCertificate {
    pub pem: String,
}

/// Existing `/ca.crt` response headers.
pub const CA_CERT_CONTENT_TYPE: &str = "application/x-x509-ca-cert; charset=utf-8";
pub const CA_CERT_CONTENT_DISPOSITION: &str = "attachment; filename=\"proxybot-ca.crt\"";

/// Body of `POST /api/registry/devices/{id}/rename`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenameDeviceRequest {
    pub display_name: String,
    #[serde(default)]
    pub notes: Option<String>,
}

/// Body of `POST /api/registry/devices/{id}/delete`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeleteDeviceResponse {
    pub deleted: bool,
    pub device_id: String,
}

/// One `apps:` entry of the rules YAML (`GET/PUT /api/rules`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppRule {
    pub app: String,
    #[serde(default)]
    pub domains: Vec<String>,
}

/// Parsed form of the rules document. `GET /api/rules` renders YAML; field
/// names/content are the same contract.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RulesDocument {
    #[serde(default)]
    pub apps: Vec<AppRule>,
}

impl RulesDocument {
    /// Longest domain suffix wins; returns `(app, source)` exactly like Lite's
    /// `rules::Rules::classify`. Hosts are matched case-insensitively after
    /// trimming trailing dots; a `*.` rule prefix is ignored on both sides.
    pub fn classify(&self, host: &str) -> Option<(String, &'static str)> {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let mut best: Option<(usize, &str)> = None;
        for rule in &self.apps {
            for domain in &rule.domains {
                let domain = domain.trim_start_matches("*.").to_ascii_lowercase();
                let matches = host == domain || host.ends_with(&format!(".{domain}"));
                if matches {
                    let score = domain.len();
                    if best.map(|(len, _)| score > len).unwrap_or(true) {
                        best = Some((score, rule.app.as_str()));
                    }
                }
            }
        }
        best.map(|(_, app)| (app.to_string(), "rule"))
    }
}

/// `POST /api/clear` succeeds with an empty body (HTTP 204).
pub const CLEAR_CAPTURES_STATUS: u16 = 204;
/// `PUT /api/rules` succeeds with this plain-text body.
pub const RULES_UPDATED_BODY: &str = "rules updated";
