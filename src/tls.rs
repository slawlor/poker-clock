//! Built-in HTTPS with a self-signed certificate.
//!
//! Browsers only offer the PWA install prompt and service worker in a
//! *secure context* (HTTPS or localhost), so plain `http://192.168.…`
//! on a LAN can't install the app. `--tls` makes the binary serve HTTPS
//! directly: on first run it generates a self-signed certificate (a
//! small local CA, so phones can trust it once and stop warning),
//! persists it next to the database, and reuses it on restart so the
//! fingerprint stays stable. Bring-your-own certificates (mkcert, a
//! real CA, …) work via `--tls-cert` / `--tls-key`.
//!
//! The private key is only ever read from disk by the TLS stack: it is
//! never served over HTTP or the API. Only the public certificate is
//! downloadable (Admin → HTTPS), which is what devices need to trust.

use anyhow::{Context, Result};
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use axum_server::tls_rustls::RustlsConfig;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::net::{IpAddr, UdpSocket};
use std::path::{Path, PathBuf};

use crate::state::AppState;

/// Public TLS details shared with the admin UI. Contains no key material.
#[derive(Clone, Default)]
pub struct TlsInfo {
    pub fingerprint: String,
    pub cert_pem: String,
    pub sans: Vec<String>,
    pub generated: bool,
}

pub struct TlsSetup {
    pub config: RustlsConfig,
    pub info: TlsInfo,
    pub cert_path: PathBuf,
}

/// Load the configured certificate, or generate + persist a self-signed
/// one in `dir` when no paths are given.
pub async fn setup(
    dir: &Path,
    cert_path: Option<PathBuf>,
    key_path: Option<PathBuf>,
    regenerate: bool,
    bind: IpAddr,
) -> Result<TlsSetup> {
    // rustls needs a crypto provider; we ship ring (see Cargo.toml).
    #[allow(deprecated)] // ring provider: no PQ, but cross-builds everywhere
    let _ = rustls::crypto::ring::default_provider().install_default();

    let (cert_path, key_path, generated) = match (cert_path, key_path) {
        (Some(cert), Some(key)) => (cert, key, false),
        _ => (dir.join("cert.pem"), dir.join("key.pem"), true),
    };

    if generated && (regenerate || !cert_path.exists() || !key_path.exists()) {
        generate(dir, &cert_path, &key_path, bind)?;
    }

    let config = match RustlsConfig::from_pem_file(&cert_path, &key_path).await {
        Ok(config) => config,
        Err(err) if generated && !regenerate => {
            // Persisted pair is corrupt/mismatched: replace it once
            // rather than refusing to start. (Devices must re-trust.)
            eprintln!(
                "warning: stored TLS certificate unusable ({err}); regenerating in {}",
                dir.display()
            );
            generate(dir, &cert_path, &key_path, bind)?;
            RustlsConfig::from_pem_file(&cert_path, &key_path)
                .await
                .context("loading regenerated TLS certificate")?
        }
        Err(err) => {
            return Err(err).with_context(|| {
                format!(
                    "loading TLS certificate {} / key {}",
                    cert_path.display(),
                    key_path.display()
                )
            })
        }
    };
    // Re-read: the corrupt-pair path above may have replaced the file.
    let cert_pem = std::fs::read_to_string(&cert_path)
        .with_context(|| format!("reading TLS certificate {}", cert_path.display()))?;

    Ok(TlsSetup {
        config,
        info: TlsInfo {
            fingerprint: fingerprint(&cert_pem).unwrap_or_default(),
            cert_pem,
            sans: subject_alt_names(bind),
            generated,
        },
        cert_path,
    })
}

/// Names/IPs the generated certificate is valid for.
pub fn subject_alt_names(bind: IpAddr) -> Vec<String> {
    let mut sans = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    if let Some(host) = hostname() {
        let short = host.split('.').next().unwrap_or(&host).to_string();
        sans.push(host);
        sans.push(format!("{short}.local"));
    }
    if !bind.is_unspecified() {
        sans.push(bind.to_string());
    }
    for ip in lan_ips() {
        sans.push(ip.to_string());
    }
    sans.sort();
    sans.dedup();
    sans
}

fn hostname() -> Option<String> {
    for var in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(value) = std::env::var(var) {
            let value = value.trim().to_string();
            if !value.is_empty() {
                return Some(value);
            }
        }
    }
    std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Best-effort LAN addresses (the UDP "connect" trick sends no packets;
/// it just asks the OS which interface would route outward).
pub fn lan_ips() -> Vec<IpAddr> {
    let mut ips = Vec::new();
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        if socket.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = socket.local_addr() {
                if !addr.ip().is_loopback() {
                    ips.push(addr.ip());
                }
            }
        }
    }
    ips
}

fn generate(dir: &Path, cert_path: &Path, key_path: &Path, bind: IpAddr) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("creating TLS directory {}", dir.display()))?;

    let sans = subject_alt_names(bind);
    let mut params = rcgen::CertificateParams::new(sans)
        .context("building self-signed certificate parameters")?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, "Poker Clock");
    params
        .distinguished_name
        .push(rcgen::DnType::OrganizationName, "Poker Clock (self-signed)");
    // A CA certificate: devices install/trust it once and the warning
    // goes away for every name above. Apple caps trusted-cert validity
    // at 825 days, so stay just under that.
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Unconstrained);
    params.key_usages = vec![
        rcgen::KeyUsagePurpose::DigitalSignature,
        rcgen::KeyUsagePurpose::KeyCertSign,
        rcgen::KeyUsagePurpose::CrlSign,
    ];
    params.extended_key_usages = vec![rcgen::ExtendedKeyUsagePurpose::ServerAuth];
    let now = time::OffsetDateTime::now_utc();
    params.not_before = now - time::Duration::days(1);
    params.not_after = now + time::Duration::days(820);

    let key_pair = rcgen::KeyPair::generate().context("generating TLS key pair")?;
    let cert = params
        .self_signed(&key_pair)
        .context("self-signing TLS certificate")?;

    std::fs::write(cert_path, cert.pem())
        .with_context(|| format!("writing {}", cert_path.display()))?;
    write_private_key(key_path, &key_pair.serialize_pem())?;
    Ok(())
}

fn write_private_key(path: &Path, pem: &str) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("writing {}", path.display()))?;
        file.write_all(pem.as_bytes())?;
        // Mode only applies on creation; tighten a pre-existing file too.
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
        Ok(())
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, pem).with_context(|| format!("writing {}", path.display()))
    }
}

/// SHA-256 fingerprint of the first certificate in a PEM bundle,
/// colon-separated hex (the form browsers show).
pub fn fingerprint(cert_pem: &str) -> Option<String> {
    let der = pem_first_block_der(cert_pem)?;
    let digest = Sha256::digest(&der);
    Some(
        digest
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(":"),
    )
}

fn pem_first_block_der(pem: &str) -> Option<Vec<u8>> {
    let start = pem.find("-----BEGIN CERTIFICATE-----")? + "-----BEGIN CERTIFICATE-----".len();
    let end = pem[start..].find("-----END CERTIFICATE-----")? + start;
    let body: String = pem[start..end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    crate::api::branding::base64_decode(&body)
}

/// GET /api/tls — status for the admin HTTPS card. Public details only.
pub async fn status(State(state): State<AppState>) -> Json<Value> {
    match &state.tls {
        Some(info) => Json(json!({
            "enabled": true,
            "fingerprint": info.fingerprint,
            "sans": info.sans,
            "generated": info.generated,
            "cert_url": "/cert.pem",
        })),
        None => Json(json!({ "enabled": false })),
    }
}

/// GET /cert.pem — the public certificate, for installing trust on a
/// phone/tablet. The private key is never served.
pub async fn download_cert(State(state): State<AppState>) -> Response {
    match &state.tls {
        Some(info) => (
            [
                (header::CONTENT_TYPE, "application/x-pem-file"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"poker-clock-cert.pem\"",
                ),
                (header::CACHE_CONTROL, "no-store"),
            ],
            info.cert_pem.clone(),
        )
            .into_response(),
        None => (StatusCode::NOT_FOUND, "TLS is not enabled").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sans_cover_localhost_and_dedup() {
        let sans = subject_alt_names(IpAddr::from([0, 0, 0, 0]));
        assert!(sans.contains(&"localhost".to_string()));
        assert!(sans.contains(&"127.0.0.1".to_string()));
        let mut sorted = sans.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sans, sorted);
    }

    #[test]
    fn fingerprint_of_garbage_is_none() {
        assert!(fingerprint("not a pem").is_none());
    }
}
