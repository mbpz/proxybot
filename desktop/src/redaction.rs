//! Redaction boundary for diagnostics, toasts, logs, status snapshots and crash text.
//!
//! The desktop shell must never echo API tokens, CA/device private keys, WireGuard peer
//! configuration, authorization/cookie headers or request/response body secrets into any
//! user-visible or persisted diagnostic channel. This module is the single redaction
//! choke point; `RedactedText` can only be constructed from already-redacted content.

use std::fmt;

/// A string that has passed through [`redact_text`]. Display/Debug expose only redacted text.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct RedactedText(String);

impl RedactedText {
    pub fn new(raw: impl AsRef<str>) -> Self {
        Self(redact_text(raw.as_ref()))
    }

    pub fn from_trusted_safe(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RedactedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for RedactedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("RedactedText").field(&self.0).finish()
    }
}

/// Sensitive field markers, checked longest-first so `access_token` wins over `token`.
const SENSITIVE_MARKERS: &[&str] = &[
    "proxy-authorization",
    "authorization",
    "private_key",
    "privatekey",
    "preshared_key",
    "presharedkey",
    "public_key",
    "publickey",
    "client_secret",
    "client secret",
    "access_token",
    "refresh_token",
    "x-api-key",
    "peer_config",
    "peer config",
    "peerconfig",
    "set-cookie",
    "allowedips",
    "passphrase",
    "api_key",
    "apikey",
    "password",
    "passwd",
    "endpoint",
    "cookie",
    "secret",
    "token",
    "body",
];

fn is_boundary(byte: u8) -> bool {
    !(byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn contains_field_marker(lower: &str, marker: &str) -> Option<usize> {
    let bytes = lower.as_bytes();
    let mut from = 0;
    while let Some(rel) = lower[from..].find(marker) {
        let idx = from + rel;
        let end = idx + marker.len();
        let left_ok = idx == 0 || is_boundary(bytes[idx - 1]);
        let right_ok = end == bytes.len() || is_boundary(bytes[end]);
        if left_ok && right_ok {
            return Some(idx);
        }
        from = end;
    }
    None
}

fn redact_after_separator(line: &str, marker_start: usize, marker_len: usize) -> String {
    let tail = &line[marker_start + marker_len..];
    let separator = tail.find([':', '=']).or_else(|| tail.find(']'));
    match separator {
        Some(sep) => {
            let prefix_end = marker_start + marker_len + sep + 1;
            let prefix = &line[..prefix_end.min(line.len())];
            format!("{} [REDACTED]", prefix.trim_end())
        }
        None => "[REDACTED]".to_string(),
    }
}

fn redact_line(line: &str) -> String {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return line.to_string();
    }
    let lower = line.to_ascii_lowercase();
    if trimmed.starts_with('[')
        && (trimmed.to_ascii_lowercase().starts_with("[interface]")
            || trimmed.to_ascii_lowercase().starts_with("[peer]"))
    {
        return "[REDACTED_PEER_CONFIG]".to_string();
    }

    // PEM headers not already consumed as a block.
    if let Some(idx) = line.find("-----BEGIN ") {
        let rest = &line[idx..];
        if rest.contains("PRIVATE KEY-----") {
            let prefix = &line[..idx];
            return format!("{}[REDACTED_PRIVATE_KEY]", prefix);
        }
    }

    // Look for the earliest field-shaped sensitive marker; break ties by longest marker.
    let matched = SENSITIVE_MARKERS
        .iter()
        .filter_map(|marker| contains_field_marker(&lower, marker).map(|idx| (idx, *marker)))
        .min_by_key(|(idx, marker)| (*idx, std::cmp::Reverse(marker.len())));
    if let Some((idx, marker)) = matched {
        return redact_after_separator(line, idx, marker.len());
    }

    // Bearer tokens without a field prefix.
    if let Some(idx) = lower.find("bearer ") {
        let prefix = &line[..idx];
        return format!("{}Bearer [REDACTED]", prefix);
    }

    // Common credential prefixes anywhere in free text.
    for prefix in ["sk-", "ghp_", "github_pat_", "xoxb-", "xoxp-", "AKIA"] {
        if let Some(idx) = line.find(prefix) {
            let prefix_text = &line[..idx];
            return format!("{}[REDACTED_TOKEN]", prefix_text);
        }
    }

    line.to_string()
}

/// Redact secrets from arbitrary diagnostic text while preserving benign prose/newlines.
pub fn redact_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_pem = false;
    for raw in input.split_inclusive('\n') {
        let (line, ending) = match raw.strip_suffix('\n') {
            Some(line) => (line, "\n"),
            None => (raw, ""),
        };
        let trimmed = line.trim();
        if in_pem {
            if trimmed.starts_with("-----END ") {
                in_pem = false;
            }
            continue;
        }
        if trimmed.contains("-----BEGIN ") && trimmed.contains("PRIVATE KEY-----") {
            let marker = line.find("-----BEGIN ").unwrap_or(0);
            out.push_str(&line[..marker]);
            out.push_str("[REDACTED_PRIVATE_KEY]");
            out.push_str(ending);
            in_pem = true;
            continue;
        }
        out.push_str(&redact_line(line));
        out.push_str(ending);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_tokens_keys_peer_config_headers_and_body_secrets() {
        let raw = concat!(
            "normal diagnostic line 中文\n",
            "Authorization: Bearer TOP-SECRET-BEARER-123\n",
            "cookie: session=COOKIE-SECRET-456\n",
            "api_key=API-KEY-SECRET-789\n",
            "{\"password\":\"PASSWORD-SECRET\",\"token\":\"TOKEN-SECRET\"}\n",
            "body=RESPONSE-BODY-SECRET\n",
            "-----BEGIN PRIVATE KEY-----\n",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC\n",
            "-----END PRIVATE KEY-----\n",
            "[Peer]\n",
            "PrivateKey = PEER-PRIVATE-SECRET\n",
            "PresharedKey = PEER-PSK-SECRET\n",
            "PublicKey = PEER-PUBLIC-SECRET\n",
            "Endpoint = peer.example.invalid:51820\n",
            "AllowedIPs = 0.0.0.0/0\n",
            "error without secrets\n",
        );
        let redacted = redact_text(raw);
        for secret in [
            "TOP-SECRET-BEARER-123",
            "COOKIE-SECRET-456",
            "API-KEY-SECRET-789",
            "PASSWORD-SECRET",
            "TOKEN-SECRET",
            "RESPONSE-BODY-SECRET",
            "MIIEvQIBADANBgkqhkiG9w0BAQEFAASC",
            "PEER-PRIVATE-SECRET",
            "PEER-PSK-SECRET",
            "PEER-PUBLIC-SECRET",
            "peer.example.invalid:51820",
            "0.0.0.0/0",
        ] {
            assert!(
                !redacted.contains(secret),
                "secret leaked: {secret}\n{redacted}"
            );
        }
        assert!(redacted.contains("normal diagnostic line 中文"));
        assert!(redacted.contains("error without secrets"));
        assert!(redacted.contains("[REDACTED"));
    }

    #[test]
    fn redacts_credential_prefixes_and_preserves_benign_text() {
        let raw = "failed to refresh: sk-live-1234567890 and ghp_0123456789";
        let redacted = redact_text(raw);
        assert!(!redacted.contains("sk-live"));
        assert!(!redacted.contains("ghp_"));
        assert!(redacted.contains("failed to refresh"));

        let redacted = RedactedText::new("token=SECRET");
        assert_eq!(
            format!("{redacted:?}"),
            "RedactedText(\"token= [REDACTED]\")"
        );
        assert_eq!(redacted.to_string(), "token= [REDACTED]");
    }
}
