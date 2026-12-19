//! Admin authentication, built on the standard axum ecosystem crates:
//!
//! - **Sessions**: `tower-sessions` middleware with a SQLite-backed
//!   store (`tower-sessions-rusqlite-store`, same database file), so
//!   logins survive restarts. The cookie (`admin_session`) carries
//!   only an opaque session ID — never the PIN. HttpOnly, SameSite=Lax,
//!   30-day inactivity expiry, and `Secure` when issued over HTTPS
//!   (the plain-HTTP TV listener issues its own non-Secure cookie;
//!   each side logs in separately).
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
//! The session records a fingerprint of the PIN it was issued under,
//! so rotating the PIN signs every device out. Logout flushes the
//! session server-side, so a copied cookie dies with it.

use crate::state::AppState;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Json, Redirect, Response};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tower_sessions::{Expiry, Session, SessionManagerLayer};
use tower_sessions_rusqlite_store::RusqliteStore;

pub const SESSION_COOKIE_NAME: &str = "admin_session";
const SESSION_KEY: &str = "admin_pin_fingerprint";
/// Sessions expire after 30 days without use.
const SESSION_INACTIVITY_DAYS: i64 = 30;

pub struct AdminAuth {
    pin: Option<String>,
    /// Hash of the current PIN, stored in sessions at login. Comparing
    /// it on each request is what makes PIN rotation sign everyone out.
    pin_fingerprint: String,
}

impl AdminAuth {
    pub fn new(pin: Option<String>) -> Self {
        let pin_fingerprint = fingerprint(pin.as_deref().unwrap_or(""));
        AdminAuth {
            pin,
            pin_fingerprint,
        }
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

    /// Whether this session was issued under the current PIN.
    async fn session_is_admin(&self, session: &Session) -> bool {
        if self.pin.is_none() {
            return true;
        }
        matches!(
            session.get::<String>(SESSION_KEY).await,
            Ok(Some(fp)) if fp == self.pin_fingerprint
        )
    }
}

fn fingerprint(pin: &str) -> String {
    let digest = Sha256::digest(format!("poker-clock admin pin\0{pin}").as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Session middleware for one listener. `secure` mirrors the
/// listener: HTTPS logins get a `Secure` cookie (never sent over the
/// plain-HTTP TV port); HTTP logins get a plain one.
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
    // then mark the session as admin under the current PIN.
    if session.cycle_id().await.is_err()
        || session
            .insert(SESSION_KEY, state.auth.pin_fingerprint.clone())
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

    #[test]
    fn pin_check() {
        let a = AdminAuth::new(Some("4242".into()));
        assert!(a.pin_required());
        assert!(a.check_pin("4242"));
        assert!(!a.check_pin("4243"));
        assert!(!a.check_pin("424"));
        assert!(!a.check_pin("42420"));
        assert!(!a.check_pin(""));
        let open = AdminAuth::new(None);
        assert!(!open.pin_required());
        assert!(open.check_pin("anything"));
    }

    #[test]
    fn fingerprint_rotates_with_pin() {
        assert_eq!(
            AdminAuth::new(Some("4242".into())).pin_fingerprint,
            AdminAuth::new(Some("4242".into())).pin_fingerprint
        );
        assert_ne!(
            AdminAuth::new(Some("4242".into())).pin_fingerprint,
            AdminAuth::new(Some("1357".into())).pin_fingerprint
        );
        assert!(!AdminAuth::new(Some("4242".into()))
            .pin_fingerprint
            .contains("4242"));
    }
}
