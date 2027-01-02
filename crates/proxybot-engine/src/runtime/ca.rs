//! Root CA generation, loading and validation for TLS interception.

use anyhow::{Context, Result};
use base64::Engine as _;
use hudsucker::rcgen::{
    date_time_ymd, BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use std::fmt;
use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const CA_VALIDITY_YEARS: i32 = 10;
const MIN_REASONABLE_CA_NOT_BEFORE: i64 = 946_684_800; // 2000-01-01T00:00:00Z
const MAX_CA_VALIDITY_SECONDS: i64 = 50 * 365 * 24 * 60 * 60;

pub struct CaMaterial {
    /// CA certificate PEM (public material; safe to log/serve).
    pub cert_pem: String,
    /// CA private key PEM. Kept private so callers cannot serialize/log it
    /// accidentally; only the CA issuer construction inside this module reads it.
    key_pem: String,
}

impl fmt::Debug for CaMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CaMaterial")
            .field("cert_pem", &self.cert_pem)
            .field("key_pem", &"<redacted>")
            .finish()
    }
}

/// Compute the lowercase SHA-256 fingerprint of the DER-encoded public
/// certificate carried in `cert_pem`. Only public material is hashed; the
/// private key is never parsed or exposed.
pub fn certificate_fingerprint_sha256(cert_pem: &str) -> Result<String> {
    let der = certificate_der_from_pem(cert_pem)?;
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &der);
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

fn certificate_der_from_pem(cert_pem: &str) -> Result<Vec<u8>> {
    let mut body = String::new();
    let mut inside = false;
    for line in cert_pem.lines() {
        let trimmed = line.trim();
        if trimmed == "-----BEGIN CERTIFICATE-----" {
            inside = true;
            continue;
        }
        if trimmed == "-----END CERTIFICATE-----" {
            if !inside {
                anyhow::bail!("malformed CA certificate PEM");
            }
            break;
        }
        if inside {
            body.push_str(trimmed);
        }
    }
    if body.is_empty() {
        anyhow::bail!("CA certificate PEM body is empty");
    }
    base64::engine::general_purpose::STANDARD
        .decode(body.as_bytes())
        .context("decode CA certificate PEM")
}

fn civil_year_from_days(days_since_epoch: i64) -> i32 {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (if month <= 2 { year + 1 } else { year }) as i32
}

fn current_utc_year() -> i32 {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0);
    civil_year_from_days(seconds.div_euclid(86_400))
}

fn build_ca_certificate(key_pair: &KeyPair, year: i32) -> Result<hudsucker::rcgen::Certificate> {
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.not_before = date_time_ymd(year.saturating_sub(1), 1, 1);
    params.not_after = date_time_ymd(year.saturating_add(CA_VALIDITY_YEARS), 1, 1);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    params
        .distinguished_name
        .push(DnType::CommonName, "ProxyBot Local CA");
    params.self_signed(key_pair).context("sign CA certificate")
}

fn ca_validity_needs_rotation(cert_pem: &str) -> Result<bool> {
    let der = certificate_der_from_pem(cert_pem)?;
    let (_, certificate) = x509_parser::parse_x509_certificate(&der)
        .map_err(|_| anyhow::anyhow!("parse stored CA certificate for validity"))?;
    let validity = certificate.validity();
    let not_before = validity.not_before.timestamp();
    let not_after = validity.not_after.timestamp();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs().min(i64::MAX as u64) as i64)
        .unwrap_or(0);
    Ok(not_before < MIN_REASONABLE_CA_NOT_BEFORE
        || not_before > now
        || not_after <= now
        || not_after > now.saturating_add(MAX_CA_VALIDITY_SECONDS))
}

impl CaMaterial {
    /// SHA-256 fingerprint (lowercase hex) of the public CA certificate.
    pub fn fingerprint_sha256(&self) -> Result<String> {
        certificate_fingerprint_sha256(&self.cert_pem)
    }
}

/// Load the local CA from `dir`, generating and persisting it on first run.
///
/// Existing pairs are validated before use so a corrupted CA fails at startup,
/// not during a TLS handshake. On Unix the generated private key is written
/// with mode `0600`.
pub fn load_or_create(dir: &Path) -> Result<CaMaterial> {
    fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let cert_path = dir.join("ca.pem");
    let key_path = dir.join("ca.key");

    if cert_path.exists() && key_path.exists() {
        let cert_pem = fs::read_to_string(&cert_path)?;
        let key_pem = fs::read_to_string(&key_path)?;
        let key = KeyPair::from_pem(&key_pem).context("parse stored CA private key")?;
        let cert_pem = if ca_validity_needs_rotation(&cert_pem)? {
            // Older builds left rcgen's 1975..4096 placeholder validity in place.
            // Re-sign with the existing private key so upgrading does not rotate
            // the trust identity unnecessarily, while new leaves gain a valid
            // RFC 5280 trust chain for strict clients such as iOS Safari.
            let renewed = build_ca_certificate(&key, current_utc_year())?.pem();
            fs::write(&cert_path, &renewed)?;
            renewed
        } else {
            cert_pem
        };
        // Validate the pair early so a corrupted CA fails here, not in a handshake.
        Issuer::from_ca_cert_pem(&cert_pem, key).context("parse stored CA certificate")?;
        return Ok(CaMaterial { cert_pem, key_pem });
    }

    let key_pair = KeyPair::generate().context("generate CA key pair")?;
    // A CA must not carry a DNS SAN (the Common Name is enough); an invalid SAN
    // such as "ProxyBot Local CA" makes OpenSSL reject the chain with
    // "unsupported or invalid name syntax".
    let cert = build_ca_certificate(&key_pair, current_utc_year())?;

    let cert_pem = cert.pem();
    let key_pem = key_pair.serialize_pem();
    fs::write(&cert_path, &cert_pem)?;
    fs::write(&key_path, &key_pem)?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&key_path, fs::Permissions::from_mode(0o600));
    }

    Ok(CaMaterial { cert_pem, key_pem })
}

/// Build the CA issuer used by Hudsucker to mint per-host leaf certificates.
pub fn issuer(material: &CaMaterial) -> Result<Issuer<'static, KeyPair>> {
    let key = KeyPair::from_pem(&material.key_pem).context("parse CA private key")?;
    Issuer::from_ca_cert_pem(&material.cert_pem, key).context("parse CA certificate")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn certificate_validity(cert_pem: &str) -> (i64, i64) {
        let der = certificate_der_from_pem(cert_pem).unwrap();
        let (_, certificate) = x509_parser::parse_x509_certificate(&der).unwrap();
        let validity = certificate.validity();
        (
            validity.not_before.timestamp(),
            validity.not_after.timestamp(),
        )
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "proxybot-engine-ca-{name}-{}-{nanos}",
            std::process::id()
        ))
    }

    #[test]
    fn creates_validates_and_reloads_a_persistent_ca() {
        let dir = temp_dir("persist");
        let first = load_or_create(&dir).unwrap();
        assert!(first.cert_pem.contains("BEGIN CERTIFICATE"));
        assert!(first.key_pem.contains("PRIVATE KEY"));
        assert!(issuer(&first).is_ok());
        let (not_before, not_after) = certificate_validity(&first.cert_pem);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64;
        assert!(not_before >= MIN_REASONABLE_CA_NOT_BEFORE);
        assert!(not_before <= now);
        assert!(not_after > now);
        assert!(not_after - now <= MAX_CA_VALIDITY_SECONDS);

        let second = load_or_create(&dir).unwrap();
        assert_eq!(first.cert_pem, second.cert_pem);
        assert_eq!(first.key_pem, second.key_pem);
        let fingerprint = first.fingerprint_sha256().unwrap();
        assert_eq!(fingerprint.len(), 64);
        assert!(fingerprint
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')));
        assert_eq!(second.fingerprint_sha256().unwrap(), fingerprint);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("ca.key"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_unbounded_ca_is_renewed_without_changing_the_key() {
        let dir = temp_dir("legacy-renew");
        fs::create_dir_all(&dir).unwrap();
        let legacy_key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, "ProxyBot Local CA");
        let legacy_cert = params.self_signed(&legacy_key).unwrap().pem();
        let legacy_key_pem = legacy_key.serialize_pem();
        fs::write(dir.join("ca.pem"), &legacy_cert).unwrap();
        fs::write(dir.join("ca.key"), &legacy_key_pem).unwrap();
        assert!(ca_validity_needs_rotation(&legacy_cert).unwrap());

        let renewed = load_or_create(&dir).unwrap();

        assert_ne!(renewed.cert_pem, legacy_cert);
        assert_eq!(renewed.key_pem, legacy_key_pem);
        assert!(!ca_validity_needs_rotation(&renewed.cert_pem).unwrap());
        assert!(issuer(&renewed).is_ok());
        assert_eq!(
            fs::read_to_string(dir.join("ca.pem")).unwrap(),
            renewed.cert_pem
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_stored_pair_fails_validation() {
        let dir = temp_dir("corrupt");
        let _ = load_or_create(&dir).unwrap();
        fs::write(dir.join("ca.key"), "not a private key").unwrap();
        let error = load_or_create(&dir).unwrap_err();
        assert!(
            format!("{error:#}").contains("parse stored CA private key"),
            "unexpected error: {error:#}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn certificate_fingerprint_rejects_malformed_pem() {
        assert!(certificate_fingerprint_sha256("not a certificate").is_err());
        assert!(certificate_fingerprint_sha256(
            "-----BEGIN CERTIFICATE-----\nnot-base64!!\n-----END CERTIFICATE-----\n"
        )
        .is_err());
    }
}
