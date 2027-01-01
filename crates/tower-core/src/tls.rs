//! Self-signed host TLS certificate for direct LAN HTTPS.
//!
//! Each host generates and persists a self-signed certificate (owner-only permissions).
//! Its SHA-256 leaf fingerprint (`fp`) is embedded in the QR pairing URI so phones pin
//! the exact certificate out-of-band — no CA, no cloud, no blind trust.

use std::io::Cursor;
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use sha2::{Digest, Sha256};

use crate::devices::write_private;
use crate::pairing::normalize_fp;

pub const CERT_FILE: &str = "lan-cert.pem";
pub const KEY_FILE: &str = "lan-key.pem";
const SANS_FILE: &str = "lan-cert-sans.txt";

#[derive(Clone)]
pub struct HostCert {
    pub cert_pem: String,
    pub key_pem: String,
    pub cert_der: Vec<u8>,
    /// Lowercase 64-char hex SHA-256 of the leaf DER certificate.
    pub fingerprint: String,
    pub sans: Vec<String>,
}

impl HostCert {
    /// Generate a fresh self-signed certificate covering `sans` (IPs and DNS names).
    pub fn generate(sans: &[String]) -> Result<Self> {
        let mut names = normalize_sans(sans);
        if names.is_empty() {
            names.push("localhost".into());
            names.push("127.0.0.1".into());
        }
        let certified = rcgen::generate_simple_self_signed(names.clone())
            .context("generating self-signed TLS certificate")?;
        let cert_pem = certified.cert.pem();
        let key_pem = certified.signing_key.serialize_pem();
        let cert_der = certified.cert.der().to_vec();
        let fingerprint = fingerprint_sha256(&cert_der);
        Ok(Self { cert_pem, key_pem, cert_der, fingerprint, sans: names })
    }

    /// Load the persisted host certificate from `dir` if it still covers `sans`,
    /// otherwise generate and save a new one with owner-only (`0o600`) permissions.
    pub fn load_or_generate(dir: &Path, sans: &[String]) -> Result<Self> {
        let wanted = normalize_sans(sans);
        let cert_path = dir.join(CERT_FILE);
        let key_path = dir.join(KEY_FILE);
        let sans_path = dir.join(SANS_FILE);

        if let (Ok(cert_pem), Ok(key_pem), Ok(saved_sans)) = (
            std::fs::read_to_string(&cert_path),
            std::fs::read_to_string(&key_path),
            std::fs::read_to_string(&sans_path),
        ) {
            let existing: Vec<String> = saved_sans.lines().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
            let covers_all = wanted.iter().all(|w| existing.contains(w));
            if covers_all {
                if let Ok(cert_der) = first_cert_der(&cert_pem) {
                    let fingerprint = fingerprint_sha256(&cert_der);
                    return Ok(Self { cert_pem, key_pem, cert_der, fingerprint, sans: existing });
                }
            }
        }

        let cert = Self::generate(&wanted)?;
        write_private(&cert_path, cert.cert_pem.as_bytes())?;
        write_private(&key_path, cert.key_pem.as_bytes())?;
        write_private(&sans_path, cert.sans.join("\n").as_bytes())?;
        Ok(cert)
    }

    /// Build a `rustls::ServerConfig` using this certificate.
    pub fn server_config(&self) -> Result<Arc<rustls::ServerConfig>> {
        // Keep `ring` over `aws-lc-rs`: pinned self-signed LAN certs don't need PQ yet, and
        // `ring` avoids CMake/NASM build requirements across macOS and Linux x86_64/arm64 releases.
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let certs: Vec<CertificateDer<'static>> =
            rustls_pemfile::certs(&mut Cursor::new(self.cert_pem.as_bytes()))
                .collect::<std::result::Result<Vec<_>, _>>()
                .context("parsing server cert PEM")?;
        let key: PrivateKeyDer<'static> =
            rustls_pemfile::private_key(&mut Cursor::new(self.key_pem.as_bytes()))
                .context("parsing server key PEM")?
                .context("no private key found in PEM")?;
        let cfg = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .context("configuring TLS protocol versions")?
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .context("building rustls ServerConfig")?;
        Ok(Arc::new(cfg))
    }
}

/// Compute lowercase hex SHA-256 fingerprint of a DER-encoded certificate.
pub fn fingerprint_sha256(cert_der: &[u8]) -> String {
    Sha256::digest(cert_der).iter().map(|b| format!("{b:02x}")).collect()
}

/// Constant-time check comparing a DER certificate's SHA-256 against an expected hex string.
pub fn verify_fingerprint(cert_der: &[u8], expected_hex: &str) -> bool {
    let actual = fingerprint_sha256(cert_der);
    let expected = normalize_fp(expected_hex);
    if actual.len() != expected.len() || actual.len() != 64 {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in actual.bytes().zip(expected.bytes()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn first_cert_der(cert_pem: &str) -> Result<Vec<u8>> {
    let cert = rustls_pemfile::certs(&mut Cursor::new(cert_pem.as_bytes()))
        .next()
        .context("empty certificate PEM")?
        .context("invalid certificate PEM")?;
    Ok(cert.to_vec())
}

fn normalize_sans(sans: &[String]) -> Vec<String> {
    let mut out: Vec<String> = sans
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn generates_persists_and_verifies_fingerprint() {
        let dir = std::env::temp_dir().join(format!("wt-tls-{}", Uuid::new_v4()));
        let sans = vec!["127.0.0.1".into(), "192.168.1.42".into(), "my-mac.local".into()];

        let cert = HostCert::load_or_generate(&dir, &sans).unwrap();
        assert_eq!(cert.fingerprint.len(), 64);
        assert!(verify_fingerprint(&cert.cert_der, &cert.fingerprint));
        assert!(verify_fingerprint(&cert.cert_der, &cert.fingerprint.to_uppercase()));
        assert!(!verify_fingerprint(&cert.cert_der, &"0".repeat(64)));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for f in [CERT_FILE, KEY_FILE] {
                let mode = std::fs::metadata(dir.join(f)).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{f}");
            }
        }

        // Reloading with same SANs returns the exact same cert & fingerprint.
        let reloaded = HostCert::load_or_generate(&dir, &sans).unwrap();
        assert_eq!(reloaded.fingerprint, cert.fingerprint);

        // Adding a new IP SAN regenerates the cert.
        let new_sans = vec!["127.0.0.1".into(), "192.168.1.99".into(), "my-mac.local".into()];
        let regen = HostCert::load_or_generate(&dir, &new_sans).unwrap();
        assert_ne!(regen.fingerprint, cert.fingerprint);

        // rustls ServerConfig builds cleanly.
        assert!(regen.server_config().is_ok());

        std::fs::remove_dir_all(dir).ok();
    }
}
