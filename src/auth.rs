//! Admin authentication, built on the standard axum ecosystem crates:
//!
//! - **Sessions**: `tower-sessions` middleware with a SQLite-backed
//!   store (`tower-sessions-rusqlite-store`, same database file), so
//!   logins survive restarts. The cookie (`admin_session`) carries
//!   only an opaque session ID — never the PIN. HttpOnly, SameSite=Lax,
//!   30-day inactivity expiry, and `Secure` when issued over HTTPS.
//!
//! Login rate limiting is deliberately absent: this is a LAN app,
//! and a public-internet deployment would want multi-tenant auth
//! (and rate limiting) as a separate, larger change.
//!
//! `axum-login` was considered and skipped: it models named users
//! with credentials and per-user session hashes, which is contortion
//! for a single shared PIN. A session flag is the standard-tooling
//! answer at this scale.
//!
//! A session records a random *epoch* rather than anything derived
//! from the PIN, so a leaked database reveals neither the PIN nor a
//! fast offline oracle for it. Detecting a PIN change across restarts
//! uses an HMAC of the PIN under a server secret kept in a separate
//! owner-only file next to the database (`<db>.secret`); when the
//! verifier changes, the epoch rotates and every stored session is
//! deleted, so rotating the PIN signs every device out — and
//! rotating it back does not revive old sessions.
//!
//! Two middleware guards sit in front of the admin surface:
//! `csrf_guard` rejects cross-origin mutations (Origin/Referer host
//! must match Host; `Sec-Fetch-Site: cross-site`/`same-site` is
//! refused), and `http_public_only_guard` makes the plain-HTTP TV
//! listener read-only when TLS is on, so the PIN and session cookie
//! never cross the LAN in cleartext unless `--http-admin` opts in.

use crate::state::AppState;
use axum::extract::{Request, State};
use axum::http::{header, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Redirect, Response};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tower_sessions::{Expiry, Session, SessionManagerLayer};
use tower_sessions_rusqlite_store::RusqliteStore;

pub const SESSION_COOKIE_NAME: &str = "admin_session";
const SESSION_KEY: &str = "admin_epoch";
/// Sessions expire after 30 days without use.
const SESSION_INACTIVITY_DAYS: i64 = 30;

pub struct AdminAuth {
    pin: Option<String>,
    /// Random epoch stamped into sessions at login. Rotates whenever
    /// the configured PIN changes; carries no information about it.
    epoch: String,
}

impl AdminAuth {
    /// No-PIN auth (everyone is admin), for tests and the AppState
    /// default. Real startup goes through `load`.
    pub fn open() -> Self {
        AdminAuth {
            pin: None,
            epoch: String::new(),
        }
    }

    /// Load (or initialize) the PIN epoch from the database.
    ///
    /// `secret` keys the stored PIN verifier and must live outside
    /// the database (see `server_secret`): with only a database copy,
    /// an attacker cannot test PIN guesses offline, and sessions hold
    /// just the random epoch. A verifier mismatch means the PIN (or
    /// the secret) changed since last run: rotate the epoch and
    /// delete all stored sessions.
    pub fn load(conn: &Connection, pin: Option<String>, secret: &[u8]) -> anyhow::Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS auth_state (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                pin_verifier TEXT NOT NULL,
                epoch TEXT NOT NULL
            );",
        )?;
        let verifier = hex(&hmac_sha256(
            secret,
            format!("poker-clock admin pin\0{}", pin.as_deref().unwrap_or("")).as_bytes(),
        ));
        let stored: Option<(String, String)> = conn
            .query_row(
                "SELECT pin_verifier, epoch FROM auth_state WHERE id = 1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        let epoch = match stored {
            Some((stored_verifier, epoch)) if stored_verifier == verifier => epoch,
            _ => {
                let epoch = hex(&random_bytes(32));
                conn.execute(
                    "INSERT INTO auth_state (id, pin_verifier, epoch) VALUES (1, ?1, ?2)
                     ON CONFLICT(id) DO UPDATE SET pin_verifier = ?1, epoch = ?2",
                    params![verifier, epoch],
                )?;
                // PIN changed (or first run / secret replaced): no
                // previously issued session survives. The table may
                // not exist yet on a brand-new database.
                let _ = conn.execute("DELETE FROM tower_sessions", []);
                epoch
            }
        };
        Ok(AdminAuth { pin, epoch })
    }

    pub fn pin_required(&self) -> bool {
        self.pin.is_some()
    }

    /// Constant-time PIN check (fixed-size digests, XOR-fold, no
    /// early exit and no length leak).
    pub fn check_pin(&self, candidate: &str) -> bool {
        match &self.pin {
            None => true,
            Some(pin) => {
                let a = Sha256::digest(pin.as_bytes());
                let b = Sha256::digest(candidate.as_bytes());
                let mut diff = 0u8;
                for i in 0..a.len() {
                    diff |= a[i] ^ b[i];
                }
                std::hint::black_box(diff) == 0
            }
        }
    }

    /// Whether this session was issued under the current PIN epoch.
    /// With no PIN configured everyone is admin, session or not.
    pub async fn session_is_admin(&self, session: &Session) -> bool {
        if self.pin.is_none() {
            return true;
        }
        matches!(
            session.get::<String>(SESSION_KEY).await,
            Ok(Some(epoch)) if epoch == self.epoch
        )
    }
}

/// The server secret that keys the PIN verifier. Stored hex-encoded
/// in `<database>.secret` with owner-only permissions — deliberately
/// *not* in the database, so a copied/backup database alone cannot
/// be used to recover the PIN offline. Deleting the file is safe: it
/// is recreated and all sessions are signed out. In-memory databases
/// get a per-process secret.
pub fn server_secret(database_path: &str) -> anyhow::Result<Vec<u8>> {
    if database_path == ":memory:" {
        return Ok(random_bytes(32));
    }
    let path = format!("{database_path}.secret");
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let secret = unhex(text.trim())
                .filter(|s| s.len() >= 16)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "{path} is not a valid server secret; delete it to regenerate \
                     (this signs every device out)"
                    )
                })?;
            tighten_file(&path);
            Ok(secret)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let secret = random_bytes(32);
            write_secret_file(&path, &hex(&secret))?;
            // Lost a creation race: use whoever won.
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Some(existing) = unhex(text.trim()).filter(|s| s.len() >= 16) {
                    return Ok(existing);
                }
            }
            Ok(secret)
        }
        Err(err) => Err(err.into()),
    }
}

fn write_secret_file(path: &str, contents: &str) -> anyhow::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    let options = {
        use std::os::unix::fs::OpenOptionsExt;
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true).mode(0o600);
        options
    };
    #[cfg(not(unix))]
    let options = {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        options
    };
    match options.open(path) {
        Ok(mut file) => {
            file.write_all(contents.as_bytes())?;
            file.write_all(b"\n")?;
            Ok(())
        }
        // Already exists (race): the caller re-reads it.
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(err) => Err(err.into()),
    }
}

fn tighten_file(path: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn random_bytes(n: usize) -> Vec<u8> {
    (0..n).map(|_| rand::random::<u8>()).collect()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// HMAC-SHA-256 (RFC 2104) over the sha2 crate — small enough to
/// hand-roll rather than add a crate for one verifier.
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; 64];
    if key.len() > 64 {
        key_block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(key_block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(key_block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Session middleware for one listener. `secure` mirrors the
/// listener: HTTPS logins get a `Secure` cookie (never sent over the
/// plain-HTTP TV port); HTTP logins (only possible without TLS, or
/// with `--http-admin`) get a plain one.
pub fn session_layer(store: RusqliteStore, secure: bool) -> SessionManagerLayer<RusqliteStore> {
    SessionManagerLayer::new(store)
        .with_name(SESSION_COOKIE_NAME)
        .with_secure(secure)
        .with_http_only(true)
        .with_same_site(tower_sessions::cookie::SameSite::Lax)
        .with_expiry(Expiry::OnInactivity(time::Duration::days(
            SESSION_INACTIVITY_DAYS,
        )))
}

/// Middleware for protected API routes: 401 JSON without a session.
pub async fn require_admin(
    State(state): State<AppState>,
    session: Session,
    request: Request,
    next: Next,
) -> Response {
    if state.auth.session_is_admin(&session).await {
        next.run(request).await
    } else {
        (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "admin login required"})),
        )
            .into_response()
    }
}

/// Middleware for admin pages: redirect to the login page.
pub async fn require_admin_page(
    State(state): State<AppState>,
    session: Session,
    request: Request,
    next: Next,
) -> Response {
    if state.auth.session_is_admin(&session).await {
        next.run(request).await
    } else {
        Redirect::to("/admin/login").into_response()
    }
}

/// CSRF guard for mutating routes. SameSite=Lax alone leaves two
/// gaps: Chrome sends Lax cookies on cross-site POSTs for ~2 minutes
/// after login, and same-*site* attackers (another service on the
/// same host, any port; a sibling subdomain) always get the cookie.
/// Browsers always send `Origin` on POST/PUT/DELETE fetches and form
/// posts, and simple requests cannot forge it, so: when `Origin` (or
/// `Referer` as fallback) is present its authority must match the request,
/// and `Sec-Fetch-Site: cross-site`/`same-site` is refused outright.
/// Requests with neither header (curl, scripts) are unaffected.
pub async fn csrf_guard(request: Request, next: Next) -> Response {
    if matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        return next.run(request).await;
    }
    let headers = request.headers();
    let fetch_site = headers
        .get("sec-fetch-site")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let origin = headers
        .get(header::ORIGIN)
        .or_else(|| headers.get(header::REFERER))
        .and_then(|v| v.to_str().ok());
    // Header-less API clients are allowed. A browser-supplied origin
    // must be verifiable against the destination the server received.
    let cross_origin = matches!(fetch_site, "cross-site" | "same-site")
        || origin.is_some_and(|origin| !request_origin_matches(&request, origin));
    if cross_origin {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"error": "cross-origin request refused"})),
        )
            .into_response();
    }
    next.run(request).await
}

fn request_origin_matches(request: &Request, origin: &str) -> bool {
    // HTTP/2 carries :scheme and :authority in the URI. Browsers normally
    // omit Host, and a separate Host header must not override :authority.
    if request.version() == axum::http::Version::HTTP_2 {
        let Ok(source) = origin.parse::<axum::http::Uri>() else {
            return false;
        };
        let target = request.uri();
        let default_port = match target.scheme_str() {
            Some("https") => 443,
            Some("http") => 80,
            _ => return false,
        };
        return source.scheme() == target.scheme()
            && source
                .host()
                .zip(target.host())
                .is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
            && source.port_u16().unwrap_or(default_port)
                == target.port_u16().unwrap_or(default_port);
    }
    request
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|host| origin_matches_host(origin, host))
}

/// Does an `Origin`/`Referer` value (`scheme://authority[/path]`)
/// name the same authority as the `Host` header? Ports must match
/// when both sides state one (default ports normalized); a Host
/// without a port (the usual browser form for 80/443, and what some
/// proxies send) is compared on hostname alone.
fn origin_matches_host(origin: &str, host: &str) -> bool {
    let Some((scheme, rest)) = origin.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or("");
    // Strip any userinfo; our pages never send it.
    let authority = authority.rsplit('@').next().unwrap_or("");
    let (origin_host, origin_port) = split_authority(authority);
    let (host_name, host_port) = split_authority(host);
    if origin_host.is_empty() || !origin_host.eq_ignore_ascii_case(host_name) {
        return false;
    }
    match (origin_port, host_port) {
        (Some(origin_port), Some(host_port)) => origin_port == host_port,
        (None, Some(host_port)) => {
            let default = if scheme.eq_ignore_ascii_case("https") {
                443
            } else {
                80
            };
            host_port == default
        }
        _ => true,
    }
}

/// Split `host[:port]`, handling bracketed IPv6 literals.
fn split_authority(authority: &str) -> (&str, Option<u16>) {
    if let Some(rest) = authority.strip_prefix('[') {
        if let Some((host, tail)) = rest.split_once(']') {
            let port = tail.strip_prefix(':').and_then(|p| p.parse().ok());
            return (host, port);
        }
    }
    match authority.rsplit_once(':') {
        Some((host, port)) => match port.parse() {
            Ok(port) => (host, Some(port)),
            Err(_) => (authority, None),
        },
        None => (authority, None),
    }
}

/// Marker the plain-HTTP listener guard stamps on every request
/// it serves (see `http_public_only_guard`). The admin routers
/// carry `block_on_http_public_only`, which refuses any request
/// bearing it — so admin routes are blocked on the TV port *by
/// construction* (whichever router a route is mounted on), not
/// by a path denylist that silently goes stale when a new admin
/// GET is added. Public routes never see the check.
#[derive(Clone, Copy)]
struct HttpPublicOnly {
    https_port: u16,
}

fn https_only_response(https_port: u16) -> Response {
    (
        StatusCode::FORBIDDEN,
        [("content-type", "text/plain; charset=utf-8")],
        format!(
            "Admin is HTTPS-only on this server, so the PIN and session \
             never cross the network in cleartext. Use \
             https://<this-machine>:{https_port}/admin — this plain-HTTP \
             port serves the public clock/dashboard for TV displays. \
             (Operators can re-enable HTTP admin with --http-admin.)\n"
        ),
    )
        .into_response()
}

/// Route-layer middleware for the admin routers (admin pages,
/// admin API, login/logout): refuse requests that arrived on
/// the public-only plain-HTTP listener, whatever the path or
/// method. Layer it outermost so the answer is the HTTPS-only
/// 403, not a module 404, a CSRF refusal or a 401 — and so no
/// admin handler (or its data, e.g. cash ledgers and settle-up
/// payment handles in no-PIN mode) is ever served in cleartext.
pub async fn block_on_http_public_only(request: Request, next: Next) -> Response {
    if let Some(marker) = request.extensions().get::<HttpPublicOnly>() {
        return https_only_response(marker.https_port);
    }
    next.run(request).await
}

/// Guard for the plain-HTTP listener when TLS is on (the TV
/// port): public/read-only only. It strips cookies so a session
/// can neither be used nor leaked over cleartext (conditional-
/// admin payloads on public routes therefore render as public),
/// and stamps the request so the admin routers refuse it (see
/// `block_on_http_public_only`). TVs only need the
/// clock/dashboard/standings; phones administer over HTTPS.
/// `--http-admin` opts out of this guard (documented cleartext
/// risk).
pub async fn http_public_only_guard(
    State((https_port, enabled)): State<(u16, bool)>,
    mut request: Request,
    next: Next,
) -> Response {
    if !enabled {
        // --http-admin: full app over HTTP, at the operator's risk.
        return next.run(request).await;
    }
    request.headers_mut().remove(header::COOKIE);
    request
        .extensions_mut()
        .insert(HttpPublicOnly { https_port });
    next.run(request).await
}

#[derive(Deserialize)]
pub struct LoginBody {
    pin: String,
}

/// POST /admin/login.
pub async fn login(
    State(state): State<AppState>,
    session: Session,
    Json(body): Json<LoginBody>,
) -> Response {
    if !state.auth.pin_required() {
        return Json(json!({"ok": true, "pin_required": false})).into_response();
    }
    if !state.auth.check_pin(&body.pin) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "wrong PIN"})),
        )
            .into_response();
    }
    // Fresh session ID on privilege change (fixation protection),
    // then mark the session as admin under the current PIN epoch.
    if session.cycle_id().await.is_err()
        || session
            .insert(SESSION_KEY, state.auth.epoch.clone())
            .await
            .is_err()
    {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error": "could not create session"})),
        )
            .into_response();
    }
    Json(json!({"ok": true})).into_response()
}

/// POST /admin/logout: flush the session server-side and clear the
/// cookie. A copied cookie is useless afterwards.
pub async fn logout(session: Session) -> Response {
    let _ = session.flush().await;
    Json(json!({"ok": true})).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(pin: Option<&str>) -> (Connection, AdminAuth) {
        let conn = Connection::open_in_memory().unwrap();
        let auth = AdminAuth::load(&conn, pin.map(str::to_string), b"test-secret").unwrap();
        (conn, auth)
    }

    #[test]
    fn pin_check() {
        let (_conn, a) = load(Some("4242"));
        assert!(a.pin_required());
        assert!(a.check_pin("4242"));
        assert!(!a.check_pin("4243"));
        assert!(!a.check_pin("424"));
        assert!(!a.check_pin("42420"));
        assert!(!a.check_pin(""));
        let open = AdminAuth::open();
        assert!(!open.pin_required());
        assert!(open.check_pin("anything"));
    }

    #[test]
    fn epoch_is_stable_until_pin_changes_and_sessions_are_flushed() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE tower_sessions (id TEXT PRIMARY KEY, data BLOB, expiry_date TEXT);
             INSERT INTO tower_sessions VALUES ('live-session', x'00', '2999-01-01');",
        )
        .unwrap();
        let first = AdminAuth::load(&conn, Some("4242".into()), b"secret-a").unwrap();
        // First run initializes auth_state and flushes pre-existing
        // sessions (they predate epochs).
        let sessions: i64 = conn
            .query_row("SELECT COUNT(*) FROM tower_sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sessions, 0);
        // Restart with the same PIN + secret: same epoch, logins
        // survive.
        let again = AdminAuth::load(&conn, Some("4242".into()), b"secret-a").unwrap();
        assert_eq!(first.epoch, again.epoch);
        assert!(!first.epoch.contains("4242"));
        // The stored verifier is an HMAC under the outside-DB secret,
        // not a bare hash a database reader could brute-force.
        let verifier: String = conn
            .query_row("SELECT pin_verifier FROM auth_state", [], |r| r.get(0))
            .unwrap();
        let bare = hex(&Sha256::digest(b"poker-clock admin pin\x004242"));
        assert_ne!(verifier, bare);
        assert_ne!(verifier, hex(&Sha256::digest(b"4242")));
        // Rotating the PIN rotates the epoch...
        conn.execute(
            "INSERT INTO tower_sessions VALUES ('live-session', x'00', '2999-01-01')",
            [],
        )
        .unwrap();
        let rotated = AdminAuth::load(&conn, Some("1357".into()), b"secret-a").unwrap();
        assert_ne!(rotated.epoch, first.epoch);
        let sessions: i64 = conn
            .query_row("SELECT COUNT(*) FROM tower_sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sessions, 0, "rotation deletes stored sessions");
        // ...and rotating back does not revive the old epoch.
        let back = AdminAuth::load(&conn, Some("4242".into()), b"secret-a").unwrap();
        assert_ne!(back.epoch, first.epoch);
        // A replaced secret (deleted .secret file) also rotates.
        let new_secret = AdminAuth::load(&conn, Some("4242".into()), b"secret-b").unwrap();
        assert_ne!(new_secret.epoch, back.epoch);
    }

    #[test]
    fn hmac_sha256_rfc4231_vector() {
        // RFC 4231 test case 1.
        let mac = hmac_sha256(&[0x0b; 20], b"Hi There");
        assert_eq!(
            hex(&mac),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn http2_credit_save_uses_uri_authority_without_host() {
        let mut request = Request::builder()
            .method(Method::PUT)
            .version(axum::http::Version::HTTP_2)
            .uri("https://clock.local:3000/api/credit/settings")
            .body(axum::body::Body::empty())
            .unwrap();
        assert!(request_origin_matches(&request, "https://CLOCK.local:3000"));
        assert!(request_origin_matches(
            &request,
            "https://clock.local:3000/admin/credit"
        ));
        for other in [
            "http://clock.local:3000",
            "https://clock.local",
            "https://clock.local:3001",
            "null",
        ] {
            assert!(!request_origin_matches(&request, other));
        }
        request
            .headers_mut()
            .insert(header::HOST, "other.local".parse().unwrap());
        assert!(!request_origin_matches(&request, "https://other.local"));
        *request.uri_mut() = "https://clock.local/".parse().unwrap();
        assert!(request_origin_matches(&request, "https://clock.local:443"));
        assert!(!request_origin_matches(
            &request,
            "https://clock.local:3000"
        ));
    }

    #[test]
    fn origin_must_match_host() {
        assert!(origin_matches_host(
            "http://192.168.1.5:3001",
            "192.168.1.5:3001"
        ));
        assert!(origin_matches_host(
            "https://clock.local:3000",
            "clock.local:3000"
        ));
        assert!(origin_matches_host("https://clock.local", "clock.local"));
        assert!(origin_matches_host(
            "https://clock.local",
            "clock.local:443"
        ));
        assert!(origin_matches_host("http://[::1]:3000", "[::1]:3000"));
        // Cross-site, same-site-other-port, and sibling subdomain.
        assert!(!origin_matches_host(
            "https://evil.example",
            "192.168.1.5:3000"
        ));
        assert!(!origin_matches_host(
            "http://192.168.1.5:9999",
            "192.168.1.5:3000"
        ));
        assert!(!origin_matches_host(
            "https://evil.clock.local:3000",
            "clock.local:3000"
        ));
        assert!(!origin_matches_host("null", "clock.local:3000"));
        assert!(!origin_matches_host(
            "https://clock.local@evil.example",
            "clock.local"
        ));
    }
}
