//! HTML pages (embedded at compile time) and the clock WebSocket.

use crate::api;
use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Redirect, Response};

macro_rules! page {
    ($name:ident, $file:literal) => {
        pub async fn $name() -> Html<&'static str> {
            Html(include_str!(concat!("../static/", $file)))
        }
    };
}

page!(index, "index.html");
page!(clock, "clock.html");
page!(structure_sheet, "structure_sheet.html");
page!(player, "player.html");
page!(season, "season.html");
page!(login, "login.html");

pub async fn app_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../static/app.css"),
    )
        .into_response()
}

pub async fn app_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../static/app.js"),
    )
        .into_response()
}

pub async fn structure_js() -> Response {
    (
        [(header::CONTENT_TYPE, "text/javascript; charset=utf-8")],
        include_str!("../static/structure.js"),
    )
        .into_response()
}

// ---------------------------------------------------------------------------
// PWA: manifest, service worker, offline page, icons. The manifest icons
// are a generic spade mark on purpose: install icons are captured by the
// OS at install time, so pointing them at the uploaded club logo would
// give stale or broken icons whenever the logo changes or is absent.
// The in-app surfaces and favicon still follow the uploaded logo.
// ---------------------------------------------------------------------------

pub async fn manifest() -> Response {
    (
        [
            (header::CONTENT_TYPE, "application/manifest+json"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        include_str!("../static/manifest.webmanifest"),
    )
        .into_response()
}

pub async fn service_worker() -> Response {
    (
        [
            (header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            // Never let an HTTP cache pin an old worker: browsers must
            // revalidate so shell updates roll out on the next visit.
            (header::CACHE_CONTROL, "no-cache"),
            // Served from the root, so scope is already "/"; explicit
            // anyway so the intent survives any future move.
            (
                axum::http::HeaderName::from_static("service-worker-allowed"),
                "/",
            ),
        ],
        include_str!("../static/sw.js"),
    )
        .into_response()
}

pub async fn offline() -> Html<&'static str> {
    Html(include_str!("../static/offline.html"))
}

macro_rules! icon {
    ($name:ident, $file:literal) => {
        pub async fn $name() -> Response {
            (
                [
                    (header::CONTENT_TYPE, "image/png"),
                    (header::CACHE_CONTROL, "public, max-age=604800"),
                ],
                include_bytes!(concat!("../static/icons/", $file)).as_slice(),
            )
                .into_response()
        }
    };
}

icon!(icon_192, "icon-192.png");
icon!(icon_512, "icon-512.png");
icon!(icon_maskable_512, "icon-maskable-512.png");
icon!(apple_touch_icon, "apple-touch-icon.png");

/// Admin pages: redirect to the PIN login when a PIN is configured and the
/// cookie is missing/wrong.
macro_rules! admin_page {
    ($name:ident, $file:literal) => {
        pub async fn $name(State(state): State<AppState>, headers: HeaderMap) -> Response {
            if api::is_admin(&state, &headers) {
                Html(include_str!(concat!("../static/", $file))).into_response()
            } else {
                Redirect::to("/admin/login").into_response()
            }
        }
    };
}

admin_page!(admin_data, "admin_data.html");
admin_page!(admin_home, "admin.html");
admin_page!(admin_players, "admin_players.html");
admin_page!(admin_profiles, "admin_profiles.html");
admin_page!(admin_profile_edit, "admin_profile_edit.html");
admin_page!(admin_seasons, "admin_seasons.html");
admin_page!(admin_tournaments, "admin_tournaments.html");
admin_page!(admin_control, "admin_control.html");

/// Live clock feed for concurrent screens. Sends full state on connect,
/// then every broadcast update.
pub async fn tournament_ws(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ws: WebSocketUpgrade,
) -> Response {
    ws.on_upgrade(move |socket| handle_ws(socket, state, id))
}

async fn handle_ws(mut socket: WebSocket, state: AppState, tournament_id: i64) {
    let mut rx = state.hub.subscribe(tournament_id);

    // Initial full state.
    let initial = {
        let conn = state.db.lock().unwrap();
        crate::state::tournament_state(&conn, tournament_id)
            .ok()
            .flatten()
            .map(|s| s.to_string())
    };
    match initial {
        Some(msg) => {
            if socket.send(Message::Text(msg.into())).await.is_err() {
                return;
            }
        }
        None => {
            let _ = socket
                .send(Message::Text("{\"error\":\"tournament not found\"}".into()))
                .await;
            let _ = socket.send(Message::Close(None)).await;
            return;
        }
    }

    loop {
        tokio::select! {
            update = rx.recv() => {
                match update {
                    Ok(msg) => {
                        if socket.send(Message::Text(msg.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Fell behind: resync with a fresh full state.
                        let fresh = {
                            let conn = state.db.lock().unwrap();
                            crate::state::tournament_state(&conn, tournament_id)
                                .ok().flatten().map(|s| s.to_string())
                        };
                        if let Some(msg) = fresh {
                            if socket.send(Message::Text(msg.into())).await.is_err() {
                                break;
                            }
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = socket.recv() => {
                match incoming {
                    Some(Ok(Message::Ping(data))) => {
                        if socket.send(Message::Pong(data)).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => {} // clients don't send commands over WS
                    Some(Err(_)) => break,
                }
            }
        }
    }
}

pub async fn health() -> Response {
    (StatusCode::OK, "ok").into_response()
}
