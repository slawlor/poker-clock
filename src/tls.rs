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
//! That holds even when a bring-your-own cert file is a combined
//! cert+key PEM bundle: only `CERTIFICATE` blocks are ever served.
//!
//! The generated CA is name-constrained to the names/IPs it is valid
//! for (and path-length 0), so a leaked key cannot mint certificates
//! for unrelated sites on devices that trust it — only for this
//! server's own LAN names.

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

/// Detect plain HTTP before rustls reads the ClientHello. The plaintext
/// connection has a single-purpose service with no access to app routes.
#[derive(Clone, Copy)]
pub struct RedirectHttp;

impl<S: Send + 'static> axum_server::accept::Accept<tokio::net::TcpStream, S> for RedirectHttp {
    type Stream = tokio::net::TcpStream;
    type Service = S;
    type Future = std::pin::Pin<
        Box<dyn std::future::Future<Output = std::io::Result<(Self::Stream, S)>> + Send>,
    >;

    fn accept(&self, stream: Self::Stream, service: S) -> Self::Future {
        Box::pin(async move {
            // Bound the entire plaintext exchange, including slow or incomplete headers.
            tokio::time::timeout(std::time::Duration::from_secs(5), async {
                let mut first = [0];
                if stream.peek(&mut first).await? == 0 || !first[0].is_ascii_uppercase() {
                    return Ok((stream, service));
                }
                let port = stream.local_addr()?.port();
                let redirect = hyper::service::service_fn(move |req| async move {
                    Ok::<_, std::convert::Infallible>(https_redirect(req, port))
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .keep_alive(false)
                    .max_buf_size(16384)
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), redirect)
                    .await;
                // End the accept chain here. Only TLS reaches the application.
                Err(std::io::ErrorKind::ConnectionAborted.into())
            })
            .await?
        })
    }
}

fn https_redirect<B>(req: axum::http::Request<B>, port: u16) -> Response {
    use axum::http::{uri::Authority, Method};
    // Never invite a client to replay a cleartext write.
    if !matches!(*req.method(), Method::GET | Method::HEAD) {
        return (StatusCode::BAD_REQUEST, "Use HTTPS for this request").into_response();
    }
    let mut hosts = req.headers().get_all(header::HOST).iter();
    let Some(host) = hosts
        .next()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<Authority>().ok())
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let name = host.host();
    if hosts.next().is_some()
        || host.as_str().contains('@')
        || name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".-_:[]".contains(&b))
        || req.uri().authority().is_some()
        || !req.uri().path().starts_with('/')
    {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let port = host.port_u16().unwrap_or(port);
    let path = req.uri().path_and_query().map_or("/", |p| p.as_str());
    (
        StatusCode::TEMPORARY_REDIRECT,
        [
            (header::LOCATION, format!("https://{name}:{port}{path}")),
            (header::CACHE_CONTROL, "no-store".to_owned()),
        ],
    )
        .into_response()
}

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
    extra_names: &[String],
) -> Result<TlsSetup> {
    // rustls needs a crypto provider; we ship ring (see Cargo.toml).
    #[allow(deprecated)] // ring provider: no PQ, but cross-builds everywhere
    let _ = rustls::crypto::ring::default_provider().install_default();

    let (cert_path, key_path, generated) = match (cert_path, key_path) {
        (Some(cert), Some(key)) => (cert, key, false),
        _ => (dir.join("cert.pem"), dir.join("key.pem"), true),
    };

    if generated && (regenerate || !cert_path.exists() || !key_path.exists()) {
        generate(dir, &cert_path, &key_path, bind, extra_names)?;
    }

    let config = match RustlsConfig::from_pem_file(&cert_path, &key_path).await {
        Ok(config) => config,
        Err(err) if generated && !regenerate => {
            // Persisted pair is corrupt/mismatched: replace it once
            // rather than refusing to start. (Devices must re-trust.)
            tracing::warn!(
                "stored TLS certificate unusable ({err}); regenerating in {}",
                dir.display()
            );
            generate(dir, &cert_path, &key_path, bind, extra_names)?;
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
    let raw_pem = std::fs::read_to_string(&cert_path)
        .with_context(|| format!("reading TLS certificate {}", cert_path.display()))?;
    if raw_pem.contains("PRIVATE KEY") {
        // A combined cert+key bundle is a common provider shape and
        // rustls accepts it, but the key half must never reach the
        // public /cert.pem download (see certificates_only_pem).
        tracing::warn!(
            "TLS certificate file {} also contains a private key; \
             only the certificate will be served for device trust, but \
             consider splitting the bundle so the key lives in one place",
            cert_path.display()
        );
    }
    let cert_pem = certificates_only_pem(&raw_pem)
        .ok_or_else(|| anyhow::anyhow!("no CERTIFICATE block found in {}", cert_path.display()))?;
    if generated && !cert_has_name_constraints(&cert_pem) {
        // Certificates generated before name constraints were added
        // are unconstrained CAs on every device that trusts them.
        tracing::warn!(
            "the stored self-signed certificate predates name \
             constraints, so devices that trust it trust it for every \
             site. Run once with --tls-regenerate to replace it with a \
             constrained certificate (devices must re-trust it)."
        );
    }

    Ok(TlsSetup {
        config,
        info: TlsInfo {
            fingerprint: fingerprint(&cert_pem).unwrap_or_default(),
            cert_pem,
            sans: subject_alt_names(bind, extra_names),
            generated,
        },
        cert_path,
    })
}

/// Names/IPs the generated certificate is valid for.
pub fn subject_alt_names(bind: IpAddr, extra_names: &[String]) -> Vec<String> {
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
    // The mDNS name (pokerclock.local by default), so the friendly
    // name validates once the certificate is trusted. A certificate
    // generated before the name was configured lacks it; the fix is
    // one run with --tls-regenerate (documented in the README).
    sans.extend(extra_names.iter().cloned());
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

fn generate(
    dir: &Path,
    cert_path: &Path,
    key_path: &Path,
    bind: IpAddr,
    extra_names: &[String],
) -> Result<()> {
    std::fs::create_dir_all(dir)
        .with_context(|| format!("creating TLS directory {}", dir.display()))?;

    let sans = subject_alt_names(bind, extra_names);
    let mut params = rcgen::CertificateParams::new(sans.clone())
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
    //
    // Constrained, though: path-length 0 (it cannot create sub-CAs)
    // and X.509 name constraints permitting only its own SANs, so if
    // the key ever leaks it can only mint certificates for this
    // server's LAN names — not for banking/email/everything on the
    // phones that trust it.
    params.is_ca = rcgen::IsCa::Ca(rcgen::BasicConstraints::Constrained(0));
    params.name_constraints = Some(rcgen::NameConstraints {
        permitted_subtrees: sans.iter().map(|san| permitted_subtree(san)).collect(),
        excluded_subtrees: Vec::new(),
    });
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

/// One permitted name-constraint subtree for a SAN: DNS names as-is
/// (a constraint also covers subdomains, e.g. `hostname.local` covers
/// `*.hostname.local`), IPs as single-address subnets.
fn permitted_subtree(san: &str) -> rcgen::GeneralSubtree {
    match san.parse::<IpAddr>() {
        Ok(IpAddr::V4(addr)) => {
            rcgen::GeneralSubtree::IpAddress(rcgen::CidrSubnet::V4(addr.octets(), [0xff; 4]))
        }
        Ok(IpAddr::V6(addr)) => {
            rcgen::GeneralSubtree::IpAddress(rcgen::CidrSubnet::V6(addr.octets(), [0xff; 16]))
        }
        Err(_) => rcgen::GeneralSubtree::DnsName(san.to_string()),
    }
}

/// Whether the first certificate carries a name-constraints
/// extension (OID 2.5.29.30). Used only to warn about certificates
/// generated before constraints existed, so a byte search of the DER
/// is proportionate; a false positive merely skips the warning.
fn cert_has_name_constraints(cert_pem: &str) -> bool {
    pem_first_block_der(cert_pem)
        .map(|der| der.windows(3).any(|w| w == [0x55, 0x1d, 0x1e]))
        .unwrap_or(false)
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

/// Re-encode only the `CERTIFICATE` blocks of a PEM file, dropping
/// everything else — above all any `PRIVATE KEY` block in a combined
/// cert+key bundle. This is the only form ever served at /cert.pem.
/// Returns `None` when the file holds no decodable certificate.
pub fn certificates_only_pem(pem: &str) -> Option<String> {
    const BEGIN: &str = "-----BEGIN CERTIFICATE-----";
    const END: &str = "-----END CERTIFICATE-----";
    let mut out = String::new();
    let mut rest = pem;
    while let Some(start) = rest.find(BEGIN) {
        let after = &rest[start + BEGIN.len()..];
        let end = after.find(END)?;
        let body: String = after[..end]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let der = crate::api::branding::base64_decode(&body)?;
        out.push_str(BEGIN);
        out.push('\n');
        let encoded = crate::api::branding::base64_encode(&der);
        for chunk in encoded.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(chunk).expect("base64 is ASCII"));
            out.push('\n');
        }
        out.push_str(END);
        out.push('\n');
        rest = &after[end + END.len()..];
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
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
        let sans = subject_alt_names(
            IpAddr::from([0, 0, 0, 0]),
            &["pokerclock.local".to_string()],
        );
        assert!(sans.contains(&"pokerclock.local".to_string()));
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

    #[test]
    fn certificates_only_pem_strips_private_keys() {
        // "AQID" is base64 for [1, 2, 3]; the content need not be a
        // real certificate for the stripping logic.
        let bundle = "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n\
                      -----BEGIN PRIVATE KEY-----\nBAUG\n-----END PRIVATE KEY-----\n\
                      -----BEGIN CERTIFICATE-----\nBwgJ\n-----END CERTIFICATE-----\n";
        let stripped = certificates_only_pem(bundle).unwrap();
        assert!(!stripped.contains("PRIVATE KEY"), "{stripped}");
        assert_eq!(stripped.matches("BEGIN CERTIFICATE").count(), 2);
        assert!(certificates_only_pem("no pem here").is_none());
        assert!(certificates_only_pem(
            "-----BEGIN PRIVATE KEY-----\nBAUG\n-----END PRIVATE KEY-----\n"
        )
        .is_none());
    }

    #[test]
    fn generated_cert_is_name_constrained_pathlen_zero_ca() {
        let dir = std::env::temp_dir().join(format!(
            "poker-clock-tls-unit-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let cert_path = dir.join("cert.pem");
        let key_path = dir.join("key.pem");
        generate(
            &dir,
            &cert_path,
            &key_path,
            IpAddr::from([127, 0, 0, 1]),
            &["pokerclock.local".to_string()],
        )
        .unwrap();
        let pem = std::fs::read_to_string(&cert_path).unwrap();
        let der = pem_first_block_der(&pem).unwrap();
        let contains = |needle: &[u8]| der.windows(needle.len()).any(|w| w == needle);
        // Name-constraints extension present (OID 2.5.29.30)...
        assert!(cert_has_name_constraints(&pem));
        // ...permitting this server's own names...
        assert!(contains(b"localhost"));
        // ...and basic constraints CA:TRUE with path length 0:
        // SEQUENCE { BOOLEAN TRUE, INTEGER 0 }.
        assert!(
            contains(&[0x30, 0x06, 0x01, 0x01, 0xff, 0x02, 0x01, 0x00]),
            "basic constraints must be CA:TRUE, pathlen 0"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
