//! HTML pages (embedded at compile time) and the clock WebSocket.

use crate::state::AppState;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{header, StatusCode};
use axum::response::{Html, IntoResponse, Response};

macro_rules! page {
    ($name:ident, $file:literal) => {
        pub async fn $name() -> Html<&'static str> {
            Html(include_str!(concat!("../static/", $file)))
        }
    };
}

page!(index, "index.html");
page!(tv, "tv.html");
page!(clock, "clock.html");
page!(seat, "seat.html");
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

/// Admin pages. Access is gated by the require_admin_page middleware
/// in main (redirect to /admin/login without a session).
macro_rules! admin_page {
    ($name:ident, $file:literal) => {
        pub async fn $name() -> Response {
            Html(include_str!(concat!("../static/", $file))).into_response()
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
admin_page!(admin_sounds, "admin_sounds.html");
admin_page!(admin_credit, "admin_credit.html");
admin_page!(admin_cash, "admin_cash.html");

/// Live clock feed for concurrent screens. Sends full state on connect,
/// then every broadcast update.
///
/// Robustness: the tournament must exist before subscribing (bogus
/// IDs used to leak a broadcast channel each, forever), connection
/// budgets cap total/per-IP/per-tournament sockets, incoming frames
/// are size-limited (clients never send commands), and a ping/idle
/// cycle reaps dead connections.
pub async fn tournament_ws(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    ConnectInfo(addr): ConnectInfo<std::net::SocketAddr>,
    ws: WebSocketUpgrade,
) -> Response {
    let exists = {
        let conn = state.lock_db();
        crate::db::get_tournament(&conn, id)
            .map(|t| t.is_some())
            .unwrap_or(false)
    };
    let ws = ws.max_message_size(16 * 1024).max_frame_size(16 * 1024);
    if !exists {
        // Preserve the old client-visible behaviour (error frame,
        // then close) without creating a hub channel.
        return ws.on_upgrade(move |mut socket| async move {
            let _ = socket
                .send(Message::Text("{\"error\":\"tournament not found\"}".into()))
                .await;
            let _ = socket.send(Message::Close(None)).await;
        });
    }
    match state.hub.try_subscribe(id, addr.ip()) {
        Some((rx, guard)) => ws.on_upgrade(move |socket| handle_ws(socket, state, id, rx, guard)),
        None => (
            StatusCode::SERVICE_UNAVAILABLE,
            "too many clock connections; try again shortly",
        )
            .into_response(),
    }
}

async fn handle_ws(
    mut socket: WebSocket,
    state: AppState,
    tournament_id: i64,
    mut rx: tokio::sync::broadcast::Receiver<String>,
    _guard: crate::state::WsGuard,
) {
    // Initial full state (subscribed first, so no update is missed
    // between the snapshot and the subscription). The snapshot is
    // stamped with the current broadcast revision so a broadcast
    // queued before it was read cannot regress the screen when it
    // is delivered after it (see AppState::snapshot).
    let initial = state.snapshot(tournament_id).map(|s| s.to_string());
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

    // Browsers answer pings automatically; a client that has not
    // produced any frame (pong included) for 90 s is dead.
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(30));
    ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_seen = tokio::time::Instant::now();
    loop {
        tokio::select! {
            _ = ping.tick() => {
                if last_seen.elapsed() > std::time::Duration::from_secs(90) {
                    break;
                }
                if socket.send(Message::Ping(Vec::new().into())).await.is_err() {
                    break;
                }
            }
            update = rx.recv() => {
                match update {
                    Ok(msg) => {
                        if socket.send(Message::Text(msg.into())).await.is_err() {
                            break;
                        }
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                        // Fell behind: resync with a fresh full state,
                        // revision-stamped like the initial snapshot so
                        // frames queued behind it cannot regress it.
                        let fresh = state.snapshot(tournament_id).map(|s| s.to_string());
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
                last_seen = tokio::time::Instant::now();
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
