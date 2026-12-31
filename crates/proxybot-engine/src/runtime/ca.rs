//! Root CA generation, loading and validation for TLS interception.

use anyhow::{Context, Result};
use base64::Engine as _;
use hudsucker::rcgen::{
    BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose,
};
use std::fmt;
use std::fs;
use std::path::Path;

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
    let der = base64::engine::general_purpose::STANDARD
        .decode(body.as_bytes())
        .context("decode CA certificate PEM")?;
    let digest = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, &der);
    let mut out = String::with_capacity(64);
    for byte in digest.as_ref() {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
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
        // Validate the pair early so a corrupted CA fails here, not in a handshake.
        let key = KeyPair::from_pem(&key_pem).context("parse stored CA private key")?;
        Issuer::from_ca_cert_pem(&cert_pem, key).context("parse stored CA certificate")?;
        return Ok(CaMaterial { cert_pem, key_pem });
    }

    let key_pair = KeyPair::generate().context("generate CA key pair")?;
    // A CA must not carry a DNS SAN (the Common Name is enough); an invalid SAN
    // such as "ProxyBot Local CA" makes OpenSSL reject the chain with
    // "unsupported or invalid name syntax".
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    params
        .distinguished_name
        .push(DnType::CommonName, "ProxyBot Local CA");
    let cert = params
        .self_signed(&key_pair)
        .context("sign CA certificate")?;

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
