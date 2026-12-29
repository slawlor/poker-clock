//! JSON API. Admin HTML pages drive these endpoints via fetch.
//! Mutating/admin routes are gated by the auth middleware in main
//! (see auth.rs); handlers here assume the caller is authorized.

pub mod bootstrap;
pub mod branding;
pub mod cash;
pub mod cast;
pub mod credit;
mod desk;
pub mod drawer;
pub mod event_credit;
pub mod mixed;
pub mod nights;
pub mod openapi;
pub mod payouts;
pub mod promotions;
pub mod settle;
pub mod sounds;
pub mod transfer;
use crate::db::{self, Settings};
use crate::limits;
use crate::money;
use crate::state::{self, AppState};
use crate::structure;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
pub use desk::{arrivals, desk_action};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

type ApiResult = Result<Json<Value>, ApiError>;

#[derive(Debug)]
pub struct ApiError(StatusCode, String);

impl From<rusqlite::Error> for ApiError {
    fn from(error: rusqlite::Error) -> Self {
        internal(error.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}
fn not_found(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, msg.into())
}
fn conflict(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::CONFLICT, msg.into())
}
fn internal(e: anyhow::Error) -> ApiError {
    // Lock contention with a concurrent writer (a large import
    // apply on its second connection is the realistic case) is not
    // an internal fault: the write waited out busy_timeout and the
    // caller can simply retry once the import finishes. Surface a
    // retryable 409 instead of a raw "database is locked" 500.
    if let Some(sqlite) = e.downcast_ref::<rusqlite::Error>() {
        if matches!(
            sqlite.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        ) {
            tracing::warn!("database busy; asking caller to retry: {e:#}");
            return conflict("database is busy (an import may be running); try again shortly");
        }
    }
    tracing::error!("internal error: {e:#}");
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
}

/// 409 body for a mutation that needs the host's explicit
/// confirmation (credit-limit warnings, cash buy-in range and
/// unbalanced close). The UI shows the warnings and retries with
/// `confirm: true`.
pub(crate) fn warning_response(warnings: Vec<String>) -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({
            "error": warnings.join(" "),
            "warnings": warnings,
            "requires_confirmation": true,
        })),
    )
        .into_response()
}

// A retry must reference the exact same logical operation. Only commit a
// receipt alongside a successful insert, never for a confirmation preview.
struct Receipt {
    key: String,
    digest: Vec<u8>,
    existing: Option<i64>,
}

impl Receipt {
    fn lookup(
        conn: &Connection,
        scope: &str,
        target: i64,
        body: &Value,
    ) -> Result<Option<Self>, ApiError> {
        use sha2::{Digest, Sha256};
        let Some(key) = body.get("operation_id") else {
            return Ok(None);
        };
        let key = key
            .as_str()
            .filter(|k| {
                !k.is_empty()
                    && k.len() <= 128
                    && k.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
            .ok_or_else(|| bad("Invalid operation_id"))?;
        let mut payload = body.clone();
        if let Some(obj) = payload.as_object_mut() {
            obj.remove("confirm");
        }
        let digest = Sha256::digest(
            serde_json::to_vec(&(scope, target, payload)).map_err(|e| internal(e.into()))?,
        )
        .to_vec();
        let saved: Option<(Vec<u8>, i64)> = conn
            .query_row(
                "SELECT digest,row_id FROM money_operations WHERE operation_id=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let existing = match saved {
            Some((old, _)) if old != digest => {
                return Err(conflict(
                    "This operation ID was already used for a different entry.",
                ))
            }
            Some((_, id)) => Some(id),
            None => None,
        };
        Ok(Some(Self {
            key: key.to_owned(),
            digest,
            existing,
        }))
    }
    fn save(self, tx: &rusqlite::Transaction<'_>, row_id: i64) -> Result<(), ApiError> {
        tx.execute(
            "INSERT INTO money_operations(operation_id,digest,row_id) VALUES(?1,?2,?3)",
            params![self.key, self.digest, row_id],
        )?;
        Ok(())
    }
}

fn check_len(value: &str, max: usize, what: &str) -> Result<(), ApiError> {
    if limits::str_ok(value, max) {
        Ok(())
    } else {
        Err(bad(format!("{what} is too long (max {max} characters)")))
    }
}

// ---------------------------------------------------------------------------

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct Features {
    pub tournaments: bool,
    pub cash: bool,
    pub credit: bool,
    pub seasons: bool,
    pub casting: bool,
    pub mixed: bool,
}

/// GET /api/features — module switches for the frontend (same
/// pattern as /api/tls). Public booleans only, no data. Seasons
/// and casting report their effective state (off when tournaments
/// are off), matching what the guard serves.
pub async fn features(State(state): State<AppState>) -> ApiResult {
    let m = state.modules;
    Ok(Json(json!(Features {
        tournaments: m.tournaments,
        cash: m.cash,
        credit: m.credit,
        seasons: m.seasons_effective(),
        casting: m.casting_effective(),
        // Not a module: mixed nights exist while both cash and
        // tournaments are on (see modules.rs).
        mixed: m.mixed_effective(),
    })))
}

/// Module guard, layered outside auth/CSRF in main on every
/// router: a disabled module's pages and API routes return a
/// plain 404 (indistinguishable from a route that does not
/// exist), signed in or not, and no handler ever runs. Core paths
/// and enabled modules pass through untouched. The route-to-module
/// map lives in modules.rs.
pub async fn require_modules_enabled(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    if !state.modules.path_enabled(request.uri().path()) {
        return (StatusCode::NOT_FOUND, Json(json!({"error": "not found"}))).into_response();
    }
    next.run(request).await
}

fn local_today(q: &HashMap<String, String>) -> Result<jiff::civil::Date, ApiError> {
    Ok(match q.get("today") {
        Some(d) => d
            .parse::<jiff::civil::Date>()
            .map_err(|_| bad("Expected today as YYYY-MM-DD"))?,
        None => jiff::tz::TimeZone::UTC
            .to_datetime(jiff::Timestamp::from_second(db::now_secs()).unwrap())
            .date(),
    })
}

fn active_season(seasons: &[db::Season], today: jiff::civil::Date) -> Option<&db::Season> {
    seasons
        .iter()
        .filter(|s| {
            (s.starts_on.is_empty()
                || s.starts_on
                    .parse::<jiff::civil::Date>()
                    .is_ok_and(|d| d <= today))
                && (s.ends_on.is_empty()
                    || s.ends_on
                        .parse::<jiff::civil::Date>()
                        .is_ok_and(|d| d >= today))
        })
        .min_by_key(|s| (s.name.to_lowercase(), s.id))
}

pub async fn dashboard(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let today = local_today(&q)?;
    let conn = state.lock_db();
    // The dashboard itself is core, but its contents belong to the
    // tournaments/seasons modules: a cash-only deployment gets an
    // empty tournament picture, not links into 404s.
    let tournaments = if state.modules.tournaments {
        db::dashboard_tournaments(&conn).map_err(internal)?
    } else {
        Vec::new()
    };
    let mut live = Vec::new();
    let mut upcoming = Vec::new();
    let mut recent = Vec::new();
    for t in &tournaments {
        match t.status.as_str() {
            "running" | "paused" => {
                live.push(state::state_for(&conn, t).map_err(internal)?);
            }
            "scheduled" => upcoming.push(json!({
                "id": t.id, "name": t.name, "game": t.settings.game,
                "scheduled_at": t.scheduled_at, "buyin_cents": t.settings.buyin_cents,
                "status": t.status,
            })),
            "finished" if recent.len() < 8 => {
                let winner: Option<String> = conn
                    .query_row(
                        "SELECT p.name FROM results r JOIN players p ON p.id = r.player_id \
                         WHERE r.tournament_id = ?1 AND r.finish_position = 1",
                        params![t.id],
                        |r| r.get(0),
                    )
                    .ok();
                let agg = state::aggregates(&conn, t.id).map_err(internal)?;
                let pools = money::pools(
                    agg.total_amount_cents,
                    agg.entries(),
                    money::Slices::of(&t.settings),
                    agg.surrendered_bounty_cents,
                    t.settings.options.surrender_bounty,
                );
                recent.push(json!({
                    "id": t.id, "name": t.name, "game": t.settings.game,
                    "scheduled_at": t.scheduled_at, "finished_at": t.finished_at, "winner": winner,
                    "entries": agg.entries(), "prize_pool_cents": pools.prize,
                    "house_fee_pool_cents": pools.house,
                    "event_credit_pool_cents": pools.event_credit,
                }));
            }
            _ => {}
        }
    }

    let seasons = if state.modules.seasons_effective() {
        db::list_seasons(&conn).map_err(internal)?
    } else {
        Vec::new()
    };
    let current = active_season(&seasons, today);
    let (season_json, mut standings) = match current {
        Some(s) => (
            json!({"id": s.id, "name": s.name}),
            season_standings(&conn, s.id).map_err(internal)?,
        ),
        None => (Value::Null, Vec::new()),
    };
    // Movement since the season's most recent finished tournament:
    // positive = climbed that many places, null = first result.
    if let Some(s) = current {
        // This season may have no events in the global recent eight.
        let latest = conn
            .query_row(
                "SELECT id FROM tournaments WHERE season_id=? AND status='finished'
            ORDER BY COALESCE(finished_at,created_at) DESC,id DESC LIMIT 1",
                [s.id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?;
        if let Some(latest_id) = latest {
            let before =
                season_standings_excluding(&conn, s.id, Some(latest_id)).map_err(internal)?;
            let prev_rank: HashMap<i64, i64> = before
                .iter()
                .filter_map(|row| Some((row["player_id"].as_i64()?, row["rank"].as_i64()?)))
                .collect();
            for row in standings.iter_mut() {
                let movement = row["player_id"]
                    .as_i64()
                    .and_then(|pid| prev_rank.get(&pid))
                    .map(|prev| prev - row["rank"].as_i64().unwrap_or(0));
                row["movement"] = json!(movement);
            }
        }
    }

    // Quick-start cards: enough of each profile to show the price split
    // and format at a glance. Full settings stay on /api/profiles.
    let profiles: Vec<Value> = if state.modules.tournaments {
        db::list_profiles(&conn).map_err(internal)?
    } else {
        Vec::new()
    }
    .iter()
    .map(|p| {
        let level_mins = p
            .levels
            .iter()
            .find(|l| !l.is_break)
            .map(|l| l.duration_secs / 60)
            .unwrap_or(0);
        json!({
            "id": p.id, "name": p.name, "game": p.settings.game,
            "buyin_cents": p.settings.buyin_cents,
            "bounty_cents": p.settings.bounty_cents,
            "promo_cents": p.settings.promo_cents,
            "house_fee_cents": p.settings.house_fee_cents,
            "event_credit_cents": p.settings.event_credit_cents,
            "starting_stack": p.settings.starting_stack,
            "level_mins": level_mins,
            "reentry_enabled": p.settings.reentry_enabled,
            "progressive": p.settings.options.progressive,
            "mystery": p.settings.options.mystery,
        })
    })
    .collect();

    Ok(Json(json!({
        "live": live,
        "upcoming": upcoming,
        "recent": recent,
        "season": season_json,
        "standings_top": standings.into_iter().take(10).collect::<Vec<_>>(),
        "profiles": profiles,
    })))
}

// ---------------------------------------------------------------------------
// Players
// ---------------------------------------------------------------------------

/// Player record as served by the public endpoints. Email, notes
/// and the payment handle are admin-only (the export warning already treats them as
/// private); the public dashboard/standings/clock need only identity.
/// With no PIN configured everyone is admin, so nothing is redacted.
fn player_view(player: &db::Player, admin: bool) -> Value {
    if admin {
        json!(player)
    } else {
        json!({
            "id": player.id,
            "name": player.name,
            "nickname": player.nickname,
            "active": player.active,
        })
    }
}

pub async fn list_players(
    State(state): State<AppState>,
    session: tower_sessions::Session,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let admin = state.auth.session_is_admin(&session).await;
    let conn = state.lock_db();
    let include_inactive = q.get("all").map(|v| v == "1").unwrap_or(false);
    let players: Vec<Value> = db::list_players(&conn, include_inactive)
        .map_err(internal)?
        .iter()
        .map(|p| player_view(p, admin))
        .collect();
    Ok(Json(json!({"players": players})))
}

fn player_fields(body: &Value) -> (String, String, String, String, String, String, bool) {
    let s = |k: &str| {
        body.get(k)
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string()
    };
    (
        s("name"),
        s("nickname"),
        s("email"),
        s("notes"),
        s("payment_method").to_ascii_lowercase(),
        s("payment_handle"),
        body.get("active").and_then(|v| v.as_bool()).unwrap_or(true),
    )
}

fn validate_player_fields(
    name: &str,
    nickname: &str,
    email: &str,
    notes: &str,
    payment_method: &str,
    payment_handle: &str,
) -> Result<(), ApiError> {
    if name.is_empty() {
        return Err(bad("name is required"));
    }
    check_len(name, limits::MAX_NAME_CHARS, "Name")?;
    check_len(nickname, limits::MAX_NAME_CHARS, "Nickname")?;
    check_len(email, limits::MAX_EMAIL_CHARS, "Email")?;
    check_len(notes, limits::MAX_NOTES_CHARS, "Notes")?;
    if !crate::settle::PAYMENT_METHODS.contains(&payment_method) {
        return Err(bad(
            "Payment method must be paypal, interac, other or blank",
        ));
    }
    check_len(
        payment_handle,
        limits::MAX_PAYMENT_HANDLE_CHARS,
        "Payment handle",
    )
}

fn insert_player(conn: &Connection, body: &Value) -> Result<i64, ApiError> {
    let (name, nickname, email, notes, method, handle, active) = player_fields(body);
    validate_player_fields(&name, &nickname, &email, &notes, &method, &handle)?;
    conn.execute(
        "INSERT INTO players (name,nickname,email,notes,payment_method,payment_handle,active,created_at,portable_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,lower(hex(randomblob(16))))",
        params![name,nickname,email,notes,method,handle,active,db::now_secs()],
    )?;
    Ok(conn.last_insert_rowid())
}

pub async fn create_player(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.lock_db();
    let id = insert_player(&conn, &body)?;
    let player = db::get_player(&conn, id).map_err(internal)?;
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"player": player})))
}

pub async fn get_player(
    State(state): State<AppState>,
    session: tower_sessions::Session,
    Path(id): Path<i64>,
) -> ApiResult {
    let admin = state.auth.session_is_admin(&session).await;
    let conn = state.lock_db();
    match db::get_player(&conn, id).map_err(internal)? {
        Some(p) => Ok(Json(json!({"player": player_view(&p, admin)}))),
        None => Err(not_found("player not found")),
    }
}

pub async fn update_player(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let (name, nickname, email, notes, payment_method, payment_handle, active) =
        player_fields(&body);
    validate_player_fields(
        &name,
        &nickname,
        &email,
        &notes,
        &payment_method,
        &payment_handle,
    )?;
    let conn = state.lock_db();
    let n = conn
        .execute(
            "UPDATE players SET name=?1, nickname=?2, email=?3, notes=?4, payment_method=?5, payment_handle=?6, active=?7 WHERE id=?8",
            params![name, nickname, email, notes, payment_method, payment_handle, active as i64, id],
        )
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("player not found"));
    }
    let player = db::get_player(&conn, id).map_err(internal)?;
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"player": player})))
}

pub async fn delete_player(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    set_player_active(&state, id, false)
}

pub async fn reactivate_player(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    set_player_active(&state, id, true)
}

fn set_player_active(state: &AppState, id: i64, active: bool) -> ApiResult {
    let conn = state.lock_db();
    let n = conn
        .execute(
            "UPDATE players SET active = ?1 WHERE id = ?2",
            params![active, id],
        )
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("player not found"));
    }
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"ok": true})))
}

pub async fn player_stats(
    State(state): State<AppState>,
    session: tower_sessions::Session,
    Path(id): Path<i64>,
) -> ApiResult {
    let admin = state.auth.session_is_admin(&session).await;
    let conn = state.lock_db();
    let player = db::get_player(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("player not found"))?;

    // Module gating: the roster is core, but tournament history
    // belongs to the tournaments module and points/season links
    // to seasons. With tournaments off (a cash-only deployment
    // with retained data) this endpoint must not publish the
    // retained tournament money history; with seasons off the
    // history stays but points read as zero and season links are
    // not served. The data itself is untouched either way.
    let seasons_on = state.modules.seasons_effective();
    let history: Vec<Value> = if !state.modules.tournaments {
        Vec::new()
    } else {
        let mut stmt = conn
        .prepare(
            "SELECT t.id, t.name, t.game, t.scheduled_at, t.status, t.season_id, \
                    r.finish_position, r.payout_cents, r.bounty_cents, r.points, \
                    (SELECT COALESCE(SUM(MIN(MAX(amount_cents,0),10000000000)),0) FROM entries e \
                     WHERE e.tournament_id = t.id AND e.player_id = ?1) AS spent, \
                    (SELECT COUNT(*) FROM entries e \
                     WHERE e.tournament_id = t.id AND e.player_id = ?1 AND e.kind IN ('buyin','reentry','surrender')) AS entries, t.finished_at \
             FROM results r JOIN tournaments t ON t.id = r.tournament_id \
             WHERE r.player_id = ?1 ORDER BY t.scheduled_at DESC, t.id DESC",
        )
        .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![id], |r| {
                Ok(json!({
                    "tournament_id": r.get::<_, i64>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "game": r.get::<_, String>(2)?,
                    "scheduled_at": r.get::<_, String>(3)?,
                    "status": r.get::<_, String>(4)?,
                    "season_id": if seasons_on { r.get::<_, Option<i64>>(5)? } else { None },
                    "finish_position": r.get::<_, Option<i64>>(6)?,
                    "payout_cents": r.get::<_, i64>(7)?,
                    "bounty_cents": r.get::<_, i64>(8)?,
                    "points": if seasons_on { r.get::<_, f64>(9)? } else { 0.0 },
                    "spent_cents": r.get::<_, i64>(10)?,
                    "entries": r.get::<_, i64>(11)?,
                    "finished_at": r.get::<_, Option<i64>>(12)?,
                }))
            })
            .map_err(|e| internal(e.into()))?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| internal(e.into()))?;
        rows
    };

    let finished: Vec<&Value> = history
        .iter()
        .filter(|h| h["status"] == "finished")
        .collect();
    let events = finished.len() as i64;
    let wins = finished
        .iter()
        .filter(|h| h["finish_position"] == 1)
        .count() as i64;
    let cashes = finished
        .iter()
        .filter(|h| h["payout_cents"].as_i64().unwrap_or(0) > 0)
        .count() as i64;
    let points: f64 = finished
        .iter()
        .map(|h| h["points"].as_f64().unwrap_or(0.0))
        .sum();
    let spent: i64 = finished.iter().fold(0i64, |acc, h| {
        acc.saturating_add(h["spent_cents"].as_i64().unwrap_or(0))
    });
    let won: i64 = finished.iter().fold(0i64, |acc, h| {
        acc.saturating_add(
            h["payout_cents"]
                .as_i64()
                .unwrap_or(0)
                .saturating_add(h["bounty_cents"].as_i64().unwrap_or(0)),
        )
    });
    let bounties: i64 = if state.modules.tournaments {
        conn.query_row(
            "SELECT COUNT(*) FROM bounty_events WHERE hunter_player_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?
    } else {
        0
    };

    // Cash history is admin-only data (cash sessions never show
    // on public pages): served only to an admin caller while the
    // cash module is enabled. With no PIN everyone is admin, the
    // same boundary as email/payment handles above.
    let cash = if admin && state.modules.cash {
        Some(cash::player_cash_view(&conn, id)?)
    } else {
        None
    };

    Ok(Json(json!({
        "player": player_view(&player, admin),
        "summary": {
            "events": events,
            "wins": wins,
            "cashes": cashes,
            "points": points,
            "spent_cents": spent,
            "won_cents": won,
            "net_cents": won.saturating_sub(spent),
            "bounties_won": bounties,
        },
        "history": history,
        "cash": cash,
    })))
}

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

pub async fn list_profiles(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let profiles = db::list_profiles(&conn).map_err(internal)?;
    Ok(Json(json!({"profiles": profiles})))
}

pub async fn get_profile(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    match db::get_profile(&conn, id).map_err(internal)? {
        Some(p) => Ok(Json(json!({"profile": p}))),
        None => Err(not_found("profile not found")),
    }
}

fn validate_appearance(options: &db::Options) -> Result<(), ApiError> {
    if options.brand.chars().count() > 48
        || !matches!(
            options.theme.as_str(),
            "" | "midnight" | "felt" | "plum" | "light"
        )
        || !matches!(options.layout.as_str(), "" | "hero" | "broadcast")
    {
        return Err(bad("Check clock theme and branding"));
    }
    if !matches!(options.time_format.as_str(), "" | "12h" | "24h" | "hidden")
        || options.locale.len() > 48
        || !options
            .locale
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || options.time_zone.len() > 96
        || !options
            .time_zone
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/_+-".contains(&b))
    {
        return Err(bad("Check the regional time settings"));
    }
    for color in [&options.background, &options.accent, &options.countdown] {
        if !color.is_empty()
            && !(color.len() == 7
                && color.starts_with('#')
                && color[1..].bytes().all(|c| c.is_ascii_hexdigit()))
        {
            return Err(bad("Clock colours must use #RRGGBB"));
        }
    }
    Ok(())
}

fn tournament_structure(
    body: &Value,
    defaults: Settings,
    inherited_levels: Vec<db::Level>,
) -> Result<(Settings, Vec<db::Level>), ApiError> {
    // Overlay only supplied settings. All other values inherit the profile.
    let mut settings = json!(defaults);
    for (key, value) in settings
        .as_object_mut()
        .expect("Settings serializes to a JSON object")
    {
        if let Some(v) = body.get(key) {
            *value = v.clone();
        }
    }
    // A partial options overlay inherits the surrender disposition
    // and the seat-QR toggle from the defaults (profile / existing
    // tournament) instead of silently resetting them to defaults.
    // Sound assignments and modes inherit the same way, per event:
    // an omitted event keeps the default, an explicit assignment
    // null clears just that assignment.
    if let Some(options) = body.get("options").and_then(Value::as_object) {
        if let Some(target) = settings.get_mut("options").and_then(Value::as_object_mut) {
            if !options.contains_key("surrender_bounty") {
                target.insert(
                    "surrender_bounty".into(),
                    json!(defaults.options.surrender_bounty),
                );
            }
            if !options.contains_key("seat_qr_enabled") {
                target.insert(
                    "seat_qr_enabled".into(),
                    json!(defaults.options.seat_qr_enabled),
                );
            }
            let supplied_sounds = match options.get("sounds") {
                None => {
                    target.insert("sounds".into(), json!(defaults.options.sounds));
                    None
                }
                Some(Value::Object(assigned)) => {
                    let inherited = json!(defaults.options.sounds);
                    let mut merged = assigned.clone();
                    for event in db::SOUND_EVENTS {
                        if !merged.contains_key(event) {
                            merged.insert(event.into(), inherited[event].clone());
                        }
                    }
                    target.insert("sounds".into(), Value::Object(merged));
                    Some(assigned.clone())
                }
                // Present but not an object: leave it for serde to reject.
                Some(_) => None,
            };
            match options.get("sound_modes") {
                Some(Value::Object(supplied)) => {
                    let inherited = json!(defaults.options.sound_modes);
                    let mut merged = supplied.clone();
                    for event in db::SOUND_EVENTS {
                        if !merged.contains_key(event) {
                            merged.insert(event.into(), inherited[event].clone());
                        }
                    }
                    target.insert("sound_modes".into(), Value::Object(merged));
                    // Explicit per-event modes win over the legacy
                    // global setting if a client sends both.
                    target.remove("sound_voice_mode");
                }
                Some(_) => {
                    // Present but not an object: serde rejects it.
                    target.remove("sound_voice_mode");
                }
                None if options.contains_key("sound_voice_mode") => {
                    // Legacy client/import: leave sound_modes absent
                    // so Options deserialization derives every mode
                    // from the effective assignments + legacy value.
                    target.remove("sound_modes");
                }
                None => {
                    let mut modes = defaults.options.sound_modes;
                    // Assigning/clearing a sound without mentioning
                    // modes keeps the old intuitive behaviour: a
                    // newly assigned event becomes custom+voice
                    // (unless it already had a custom mode), and
                    // clearing a custom event falls back to
                    // tone+voice instead of failing validation.
                    if let Some(assigned) = supplied_sounds {
                        for event in db::SOUND_EVENTS {
                            let Some(value) = assigned.get(event) else {
                                continue;
                            };
                            let inherited = modes.get(event).expect("known event");
                            if value.is_null() && inherited.uses_custom() {
                                modes.set(event, db::EventSoundMode::ToneVoice);
                            } else if !value.is_null() && !inherited.uses_custom() {
                                // Warnings never spoke alongside a
                                // custom sound; keep them custom-only
                                // unless modes are chosen explicitly.
                                modes.set(
                                    event,
                                    if matches!(event, "warning_60" | "warning_10") {
                                        db::EventSoundMode::Custom
                                    } else {
                                        db::EventSoundMode::CustomVoice
                                    },
                                );
                            }
                        }
                    }
                    target.insert("sound_modes".into(), json!(modes));
                }
            }
        }
    }
    let s: Settings = serde_json::from_value(settings).map_err(|e| bad(e.to_string()))?;
    // Magnitude caps, not just signs: unbounded amounts/chips
    // overflowed SQL SUM and permanently 500'd state/list/dashboard,
    // and an extra few zeros typed into a money field must be a 400,
    // not a panic under the DB mutex (debug) or wrapped pools
    // (release). See limits.rs for the ceilings and the math.
    // Comparisons are ordered so no subtraction can overflow before
    // the caps are established (|| short-circuits).
    let amounts = [
        s.buyin_cents,
        s.promo_cents,
        s.house_fee_cents,
        s.event_credit_cents,
        s.bounty_cents,
        s.reentry_cost_cents,
        s.rebuy_cost_cents,
        s.addon_cost_cents,
    ];
    let chip_amounts = [
        s.starting_stack,
        s.reentry_chips,
        s.rebuy_chips,
        s.addon_chips,
    ];
    if amounts
        .iter()
        .any(|&v| !(0..=limits::MAX_AMOUNT_CENTS).contains(&v))
        || chip_amounts
            .iter()
            .any(|&v| !(0..=limits::MAX_CHIPS).contains(&v))
        || !(0..=limits::MAX_ENTRY_CAP).contains(&s.reentry_max)
        || !(0..=limits::MAX_ENTRY_CAP).contains(&s.rebuy_max)
        || !(0..=limits::MAX_LEVELS as i64).contains(&s.reentry_until_level)
        || !(0..=limits::MAX_LEVELS as i64).contains(&s.rebuy_until_level)
        || s.bounty_cents > s.buyin_cents
        || s.promo_cents > s.buyin_cents - s.bounty_cents
        || s.house_fee_cents > s.buyin_cents - s.bounty_cents - s.promo_cents
        || s.event_credit_cents > s.buyin_cents - s.bounty_cents - s.promo_cents - s.house_fee_cents
    {
        return Err(bad(format!(
            "Check amounts, stacks and limits (amounts up to {} cents, stacks up to {} chips). \
             Bounty, promo, house fee and event credit must fit within the buy-in.",
            limits::MAX_AMOUNT_CENTS,
            limits::MAX_CHIPS
        )));
    }
    check_len(&s.game, limits::MAX_GAME_CHARS, "Game")?;
    money::validate_payout_structure(&s.payout_structure).map_err(bad)?;
    money::validate_points_formula(&s.points_formula).map_err(bad)?;
    if s.options.mystery_prizes_cents.len() > limits::MAX_MYSTERY_PRIZES
        || s.options
            .mystery_prizes_cents
            .iter()
            .any(|&v| !(0..=limits::MAX_AMOUNT_CENTS).contains(&v))
    {
        return Err(bad("Mystery prizes are out of range"));
    }
    if s.options.chips.len() > limits::MAX_DENOMINATIONS {
        return Err(bad(format!(
            "At most {} chip denominations",
            limits::MAX_DENOMINATIONS
        )));
    }
    let mut levels = match body.get("levels") {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| bad(format!("Invalid levels: {e}")))?,
        None => inherited_levels,
    };
    if levels.len() > limits::MAX_LEVELS {
        return Err(bad(format!(
            "A structure can have at most {} rows",
            limits::MAX_LEVELS
        )));
    }
    let mut play_count = 0;
    for (i, l) in levels.iter_mut().enumerate() {
        l.level_no = i as i64 + 1;
        if !(1..=limits::MAX_LEVEL_DURATION_SECS).contains(&l.duration_secs) {
            return Err(bad(format!(
                "Row {} needs a duration between 1 second and 7 days",
                l.level_no
            )));
        }
        if l.is_break {
            l.small_blind = 0;
            l.big_blind = 0;
            l.ante = 0;
        } else {
            play_count += 1;
            if l.small_blind < 0
                || l.big_blind <= 0
                || l.big_blind < l.small_blind
                || l.ante < 0
                || l.big_blind > limits::MAX_CHIPS
                || l.ante > limits::MAX_CHIPS
            {
                return Err(bad(format!("Check blinds and ante at level {play_count}")));
            }
        }
    }
    if play_count == 0 {
        return Err(bad("Include at least one play level"));
    }
    if !(-1..=play_count).contains(&s.registration_until_level) {
        return Err(bad("Choose a registration cutoff within the play levels"));
    }
    let options = &s.options;
    if options.mystery {
        if options.progressive {
            return Err(bad("Choose either mystery or progressive bounties"));
        }
        money::mystery_pool(s.bounty_cents, &options.mystery_prizes_cents, 0, &[]).map_err(bad)?;
    }
    if (options.progressive || options.mystery) && s.bounty_cents == 0 {
        return Err(bad("Knockouts need a funded bounty on each entry"));
    }
    // Every funded entry carves out bounty + promo + house fee +
    // event credit, so a
    // re-entry (and surrender, same price) must at least cover that
    // carve-out for every bounty type — a discounted/free re-entry
    // would otherwise drain the prize pool or invent
    // bounty/promo/house money. Rebuys and add-ons need no floor:
    // they contribute in full to the prize pool.
    let carve_out = money::Slices::of(&s).total();
    if s.reentry_enabled && carve_out > 0 && s.reentry_cost_cents < carve_out {
        return Err(bad(format!(
            "Re-entry must cost at least the bounty + promo + house fee + event \
             credit it funds ({carve_out} cents); a cheaper re-entry would \
             create bounty/promo/house/event-credit money"
        )));
    }
    if !matches!(options.seats_per_table, 0 | 2..=12) {
        return Err(bad("Choose 2–12 seats per table or turn seating off"));
    }
    if !(0.5..=2.0).contains(&options.voice_rate) {
        return Err(bad("Voice rate must be between 0.5 and 2.0"));
    }
    // Existence in the library is checked by the save paths that
    // have a connection (sounds::validate_assignments); here just
    // reject nonsense IDs so imports are bounded too.
    if options.sounds.assigned_ids().iter().any(|id| *id <= 0) {
        return Err(bad("Invalid sound assignment"));
    }
    for (event, mode) in options.sound_modes.iter() {
        if mode.uses_custom() && options.sounds.get(event).is_none() {
            return Err(bad(format!(
                "Choose a custom sound for {event}, or change its sound mode"
            )));
        }
    }
    if !(3..=120).contains(&options.panel_interval_secs) {
        return Err(bad("Panel interval must be between 3 and 120 seconds"));
    }
    validate_appearance(options)?;
    let mut values = std::collections::HashSet::new();
    for chip in &options.chips {
        if chip.value <= 0
            || chip.value > limits::MAX_CHIPS
            || !values.insert(chip.value)
            || chip.color.trim().is_empty()
            || chip.color.len() > 40
            || !(0..=play_count).contains(&chip.remove_after)
        {
            return Err(bad(
                "Each chip needs a unique positive value, colour and valid removal level",
            ));
        }
    }
    Ok((s, levels))
}

fn write_profile(conn: &Connection, id: Option<i64>, body: &Value) -> Result<i64, ApiError> {
    let tx = conn.unchecked_transaction()?;
    let profile_id = save_profile(&tx, id, body)?;
    tx.commit()?;
    Ok(profile_id)
}

fn save_profile(conn: &Connection, id: Option<i64>, body: &Value) -> Result<i64, ApiError> {
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return Err(bad("profile name is required"));
    }
    check_len(&name, limits::MAX_NAME_CHARS, "Profile name")?;
    let notes = body
        .get("notes")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    check_len(&notes, limits::MAX_NOTES_CHARS, "Profile notes")?;
    let (s, levels) = tournament_structure(body, Settings::default(), Vec::new())?;
    sounds::validate_assignments(conn, &s.options)?;
    let profile_id = match id {
        Some(pid) => {
            let n = conn
                .execute(
                    "UPDATE profiles SET name=?1, notes=?2, game=?3, buyin_cents=?4, starting_stack=?5, \
                     bounty_cents=?6, promo_cents=?7, rebuy_enabled=?8, rebuy_cost_cents=?9, rebuy_chips=?10, rebuy_max=?11, \
                     rebuy_until_level=?12, reentry_enabled=?13, reentry_cost_cents=?14, reentry_chips=?15, \
                     reentry_max=?16, reentry_until_level=?17, addon_enabled=?18, addon_cost_cents=?19, \
                     addon_chips=?20, payout_structure=?21, points_formula=?22, registration_until_level=?23, options=?24, house_fee_cents=?25, event_credit_cents=?26 WHERE id=?27",
                    params![
                        name, notes, s.game, s.buyin_cents, s.starting_stack, s.bounty_cents,
                        s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents, s.rebuy_chips,
                        s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
                        s.reentry_cost_cents, s.reentry_chips, s.reentry_max,
                        s.reentry_until_level, s.addon_enabled as i64, s.addon_cost_cents,
                        s.addon_chips, s.payout_structure.to_string(),
                        s.points_formula.to_string(), s.registration_until_level, json!(s.options).to_string(), s.house_fee_cents, s.event_credit_cents, pid
                    ],
                )
                .map_err(|e| internal(e.into()))?;
            if n == 0 {
                return Err(not_found("profile not found"));
            }
            conn.execute(
                "DELETE FROM profile_levels WHERE profile_id = ?1",
                params![pid],
            )
            .map_err(|e| internal(e.into()))?;
            pid
        }
        None => {
            conn.execute(
                "INSERT INTO profiles (name, notes, game, buyin_cents, starting_stack, bounty_cents, \
                 promo_cents, rebuy_enabled, rebuy_cost_cents, rebuy_chips, rebuy_max, rebuy_until_level, \
                 reentry_enabled, reentry_cost_cents, reentry_chips, reentry_max, reentry_until_level, \
                 addon_enabled, addon_cost_cents, addon_chips, payout_structure, points_formula, registration_until_level, options, house_fee_cents, event_credit_cents) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26)",
                params![
                    name, notes, s.game, s.buyin_cents, s.starting_stack, s.bounty_cents,
                    s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents, s.rebuy_chips,
                    s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
                    s.reentry_cost_cents, s.reentry_chips, s.reentry_max,
                    s.reentry_until_level, s.addon_enabled as i64, s.addon_cost_cents,
                    s.addon_chips, s.payout_structure.to_string(),
                    s.points_formula.to_string(), s.registration_until_level, json!(s.options).to_string(), s.house_fee_cents, s.event_credit_cents
                ],
            )
            .map_err(|e| internal(e.into()))?;
            conn.last_insert_rowid()
        }
    };

    for l in levels {
        conn.execute(
            "INSERT INTO profile_levels (profile_id, level_no, small_blind, big_blind, ante, duration_secs, is_break) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![profile_id, l.level_no, l.small_blind, l.big_blind, l.ante, l.duration_secs, l.is_break],
        ).map_err(|e| internal(e.into()))?;
    }
    Ok(profile_id)
}

pub async fn create_profile(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.lock_db();
    let id = write_profile(&conn, None, &body)?;
    let profile = db::get_profile(&conn, id).map_err(internal)?;
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"profile": profile})))
}

pub async fn update_profile(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.lock_db();
    write_profile(&conn, Some(id), &body)?;
    let profile = db::get_profile(&conn, id).map_err(internal)?;
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"profile": profile})))
}

/// Name for a duplicated profile/tournament, truncating the base
/// (on a character boundary) so the suffix always fits the name cap.
fn copy_name(name: &str) -> String {
    const SUFFIX: &str = " (copy)";
    let keep = limits::MAX_NAME_CHARS.saturating_sub(SUFFIX.chars().count());
    let base: String = name.chars().take(keep).collect();
    format!("{}{SUFFIX}", base.trim_end())
}

pub async fn duplicate_profile(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let profile = db::get_profile(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("profile not found"))?;
    let mut body = serde_json::to_value(&profile).map_err(|e| internal(e.into()))?;
    body["name"] = json!(copy_name(&profile.name));
    let new_id = write_profile(&conn, None, &body)?;
    let profile = db::get_profile(&conn, new_id).map_err(internal)?;
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"profile": profile})))
}

pub async fn delete_profile(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let n = conn
        .execute("DELETE FROM profiles WHERE id = ?1", params![id])
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("profile not found"));
    }
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Seasons + standings
// ---------------------------------------------------------------------------

pub async fn list_seasons(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let today = local_today(&q)?;
    let conn = state.lock_db();
    let seasons = db::list_seasons(&conn).map_err(internal)?;
    let active_id = active_season(&seasons, today).map(|s| s.id);
    Ok(Json(
        json!({"seasons": seasons,"active_season_id":active_id}),
    ))
}

fn write_season(conn: &Connection, id: Option<i64>, body: &Value) -> Result<i64, ApiError> {
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if name.is_empty() {
        return Err(bad("season name is required"));
    }
    let starts_on = body
        .get("starts_on")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let ends_on = body
        .get("ends_on")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let points_formula = match body.get("points_formula") {
        Some(Value::Null) | None => None,
        Some(v) => {
            money::validate_points_formula(v).map_err(bad)?;
            Some(v.to_string())
        }
    };
    let best_n = match body.get("best_n_results") {
        None | Some(Value::Null) => 0,
        Some(v) => v
            .as_i64()
            .filter(|n| (0..=limits::MAX_BEST_N_RESULTS).contains(n))
            .ok_or_else(|| bad("best_n_results must be between 0 and 10,000"))?,
    };
    check_len(&name, limits::MAX_NAME_CHARS, "Season name")?;
    check_len(&starts_on, limits::MAX_DATE_CHARS, "Season start")?;
    check_len(&ends_on, limits::MAX_DATE_CHARS, "Season end")?;
    match id {
        Some(sid) => {
            let n = conn
                .execute(
                    "UPDATE seasons SET name=?1, starts_on=?2, ends_on=?3, points_formula=?4, best_n_results=?5 WHERE id=?6",
                    params![name, starts_on, ends_on, points_formula, best_n, sid],
                )
                .map_err(|e| internal(e.into()))?;
            if n == 0 {
                return Err(not_found("season not found"));
            }
            Ok(sid)
        }
        None => {
            conn.execute(
                "INSERT INTO seasons (name, starts_on, ends_on, points_formula, best_n_results) VALUES (?1,?2,?3,?4,?5)",
                params![name, starts_on, ends_on, points_formula, best_n],
            )
            .map_err(|e| internal(e.into()))?;
            Ok(conn.last_insert_rowid())
        }
    }
}

pub async fn create_season(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult {
    let conn = state.lock_db();
    let id = write_season(&conn, None, &body)?;
    let season = db::get_season(&conn, id).map_err(internal)?;
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"season": season})))
}

pub async fn update_season(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.lock_db();
    write_season(&conn, Some(id), &body)?;
    let season = db::get_season(&conn, id).map_err(internal)?;
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"season": season})))
}

pub async fn delete_season(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let n = conn
        .execute("DELETE FROM seasons WHERE id = ?1", params![id])
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("season not found"));
    }
    drop(conn);
    state.broadcast_watched();
    Ok(Json(json!({"ok": true})))
}

/// Season standings: points (best-N aware), tie-breakers wins → top-3 →
/// total payouts. Also events, cashes, buy-ins, won, net.
pub fn season_standings(conn: &Connection, season_id: i64) -> anyhow::Result<Vec<Value>> {
    season_standings_excluding(conn, season_id, None)
}

/// Standings as if one finished tournament had not happened yet — used
/// for the dashboard's movement arrows (rank change since last event).
pub fn season_standings_excluding(
    conn: &Connection,
    season_id: i64,
    exclude_tournament_id: Option<i64>,
) -> anyhow::Result<Vec<Value>> {
    let season = db::get_season(conn, season_id)?;
    let best_n = season.map(|s| s.best_n_results).unwrap_or(0);

    let mut stmt = conn.prepare(
        "SELECT r.player_id, p.name, p.nickname, r.finish_position, r.payout_cents, \
                r.bounty_cents, r.points, \
                (SELECT COALESCE(SUM(MIN(MAX(amount_cents,0),10000000000)),0) FROM entries e \
                 WHERE e.tournament_id = r.tournament_id AND e.player_id = r.player_id) AS spent \
         FROM results r \
         JOIN tournaments t ON t.id = r.tournament_id \
         JOIN players p ON p.id = r.player_id \
         WHERE t.season_id = ?1 AND t.status = 'finished' \
           AND (?2 IS NULL OR t.id != ?2)",
    )?;
    let rows = stmt
        .query_map(params![season_id, exclude_tournament_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, i64>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, f64>(6)?,
                r.get::<_, i64>(7)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    #[derive(Default)]
    struct Agg {
        name: String,
        nickname: String,
        points_list: Vec<f64>,
        events: i64,
        wins: i64,
        top3: i64,
        cashes: i64,
        spent: i64,
        won: i64,
    }
    let mut by_player: HashMap<i64, Agg> = HashMap::new();
    for (pid, name, nickname, finish, payout, bounty, points, spent) in rows {
        let a = by_player.entry(pid).or_default();
        a.name = name;
        a.nickname = nickname;
        a.points_list
            .push(if points.is_finite() { points } else { 0.0 });
        a.events += 1;
        if finish == Some(1) {
            a.wins += 1;
        }
        if matches!(finish, Some(1..=3)) {
            a.top3 += 1;
        }
        if payout > 0 {
            a.cashes += 1;
        }
        a.spent = a.spent.saturating_add(spent);
        a.won = a.won.saturating_add(payout.saturating_add(bounty));
    }

    let mut standings: Vec<Value> = by_player
        .into_iter()
        .map(|(pid, mut a)| {
            a.points_list
                .sort_by(|x, y| y.partial_cmp(x).unwrap_or(std::cmp::Ordering::Equal));
            let counting: &[f64] = if best_n > 0 {
                &a.points_list[..(best_n as usize).min(a.points_list.len())]
            } else {
                &a.points_list
            };
            let points: f64 = counting.iter().sum();
            json!({
                "player_id": pid,
                "name": a.name,
                "nickname": a.nickname,
                "points": points,
                "events": a.events,
                "wins": a.wins,
                "top3": a.top3,
                "cashes": a.cashes,
                "spent_cents": a.spent,
                "won_cents": a.won,
                "net_cents": a.won.saturating_sub(a.spent),
            })
        })
        .collect();

    standings.sort_by(|a, b| {
        let cmp_f = |k: &str| {
            b[k].as_f64()
                .unwrap_or(0.0)
                .partial_cmp(&a[k].as_f64().unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        };
        let cmp_i = |k: &str| b[k].as_i64().unwrap_or(0).cmp(&a[k].as_i64().unwrap_or(0));
        cmp_f("points")
            .then_with(|| cmp_i("wins"))
            .then_with(|| cmp_i("top3"))
            .then_with(|| cmp_i("won_cents"))
            .then_with(|| {
                a["name"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["name"].as_str().unwrap_or(""))
            })
    });
    for (i, s) in standings.iter_mut().enumerate() {
        s["rank"] = json!(i + 1);
    }
    Ok(standings)
}

pub async fn get_standings(
    State(state): State<AppState>,
    session: tower_sessions::Session,
    Path(id): Path<i64>,
) -> ApiResult {
    let admin = state.auth.session_is_admin(&session).await;
    let conn = state.lock_db();
    let season = db::get_season(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("season not found"))?;
    let mut standings = season_standings(&conn, id).map_err(internal)?;
    // Cash sessions linked to the season: admin-only data, so the
    // cash net column and session list ride along only for an
    // admin caller while the cash module is enabled. Points and
    // ranks stay tournament-only; a cash-only player appears in
    // the cash list, not as a standings row.
    let cash = if admin && state.modules.cash {
        let view = cash::season_cash_view(&conn, id)?;
        if let Some(net_by_player) = view["net_by_player"].as_object() {
            for row in standings.iter_mut() {
                let net = row["player_id"]
                    .as_i64()
                    .and_then(|pid| net_by_player.get(&pid.to_string()))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                row["cash_net_cents"] = json!(net);
            }
        }
        Some(view)
    } else {
        None
    };
    // Tournaments in the season, for the standings page.
    let tournaments: Vec<Value> = db::list_tournaments(&conn)
        .map_err(internal)?
        .into_iter()
        .filter(|t| t.season_id == Some(id))
        .map(|t| {
            json!({
                "id": t.id, "name": t.name, "game": t.settings.game,
                "scheduled_at": t.scheduled_at, "status": t.status, "finished_at": t.finished_at,
            })
        })
        .collect();
    Ok(Json(json!({
        "season": season,
        "standings": standings,
        "tournaments": tournaments,
        "cash": cash,
    })))
}

// ---------------------------------------------------------------------------
// CSV exports (public, like the standings/results they mirror)
// ---------------------------------------------------------------------------

pub(crate) fn csv_field(value: &str) -> String {
    // Formula injection: a player named "=2+5+cmd|…" or "@SUM(…)" must
    // not become a live formula when the CSV is opened in a
    // spreadsheet. Prefixing a single quote forces text, mirroring
    // the client-side player CSV in admin_data.html. Leading
    // whitespace/tab/CR are stripped by some importers before they
    // check for a formula, so look past them too.
    let trimmed = value.trim_start_matches([' ', '\t', '\r', '\n']);
    let value = if trimmed.starts_with(['=', '+', '-', '@', '|', '%']) {
        format!("'{value}")
    } else {
        value.to_string()
    };
    if value.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value
    }
}

fn money_text(cents: i64) -> String {
    let magnitude = cents.unsigned_abs();
    format!(
        "{}${}.{:02}",
        if cents < 0 { "-" } else { "" },
        magnitude / 100,
        magnitude % 100
    )
}

/// Cents as a plain decimal for spreadsheets: 12345 -> "123.45".
pub(crate) fn csv_money(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    // unsigned_abs: i64::MIN has no positive counterpart.
    let abs = cents.unsigned_abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

pub(crate) fn csv_response(filename: String, body: String) -> Response {
    // UTF-8 BOM, like the client-side player CSV: without it
    // Excel on Windows guesses a legacy codepage and mangles
    // accented player names/notes.
    let body = if body.starts_with('\u{feff}') {
        body
    } else {
        format!("\u{feff}{body}")
    };
    (
        [
            (header::CONTENT_TYPE, "text/csv; charset=utf-8".to_string()),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
        ],
        body,
    )
        .into_response()
}

pub(crate) fn slug(name: &str) -> String {
    let slug: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    slug.trim_matches('-').to_string()
}

/// One row per player: finish, entries, money in/out, points.
/// Alive players (tournament not finished) have a blank finish.
pub fn results_csv(conn: &Connection, tournament_id: i64) -> anyhow::Result<Option<String>> {
    if db::get_tournament(conn, tournament_id)?.is_none() {
        return Ok(None);
    }
    let mut rows = state::player_rows(conn, tournament_id)?;
    rows.sort_by(|a, b| {
        a.finish_position
            .unwrap_or(i64::MAX)
            .cmp(&b.finish_position.unwrap_or(i64::MAX))
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut out =
        String::from("finish,player,entries,spent,prize,bounties_won,bounty_amount,points,net\n");
    for p in rows {
        let spent = p.spent_cents;
        let prize = p.payout_cents;
        let bounty = p.bounty_cents;
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\n",
            p.finish_position.map(|n| n.to_string()).unwrap_or_default(),
            csv_field(&p.name),
            p.entries,
            csv_money(spent),
            csv_money(prize),
            p.bounties_won,
            csv_money(bounty),
            p.points,
            csv_money(prize.saturating_add(bounty).saturating_sub(spent)),
        ));
    }
    Ok(Some(out))
}

pub async fn tournament_results_csv(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    let body = results_csv(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    let base = slug(&t.name);
    let base = if base.is_empty() {
        format!("tournament-{id}")
    } else {
        base
    };
    Ok(csv_response(format!("{base}-results.csv"), body))
}

pub fn standings_csv(conn: &Connection, season_id: i64) -> anyhow::Result<Option<String>> {
    let Some(_season) = db::get_season(conn, season_id)? else {
        return Ok(None);
    };
    let standings = season_standings(conn, season_id)?;
    let mut out = String::from("rank,player,points,events,wins,top3,cashes,spent,won,net\n");
    for s in &standings {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{},{}\n",
            s["rank"].as_i64().unwrap_or(0),
            csv_field(s["name"].as_str().unwrap_or("")),
            s["points"].as_f64().unwrap_or(0.0),
            s["events"].as_i64().unwrap_or(0),
            s["wins"].as_i64().unwrap_or(0),
            s["top3"].as_i64().unwrap_or(0),
            s["cashes"].as_i64().unwrap_or(0),
            csv_money(s["spent_cents"].as_i64().unwrap_or(0)),
            csv_money(s["won_cents"].as_i64().unwrap_or(0)),
            csv_money(s["net_cents"].as_i64().unwrap_or(0)),
        ));
    }
    Ok(Some(out))
}

pub async fn season_standings_csv(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let season = db::get_season(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("season not found"))?;
    let body = standings_csv(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("season not found"))?;
    let base = slug(&season.name);
    let base = if base.is_empty() {
        format!("season-{id}")
    } else {
        base
    };
    Ok(csv_response(format!("{base}-standings.csv"), body))
}

// ---------------------------------------------------------------------------
// Tournaments
// ---------------------------------------------------------------------------

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct TournamentSummary<'a> {
    id: i64,
    name: &'a str,
    game: &'a str,
    scheduled_at: &'a str,
    created_at: i64,
    finished_at: Option<i64>,
    status: &'a str,
    season_id: Option<i64>,
    profile_id: Option<i64>,
    buyin_cents: i64,
    bounty_cents: i64,
    promo_cents: i64,
    house_fee_cents: i64,
    event_credit_cents: i64,
    /// Total event credit accrued by this tournament's entries.
    /// Vested only if the tournament is finished; pending while
    /// scheduled/running/paused, void if cancelled. Lets the
    /// delete confirmation name the credit deletion would erase.
    event_credit_pool_cents: i64,
    entries: i64,
    players_remaining: i64,
}

pub async fn list_tournaments(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let tournaments = db::list_tournaments(&conn).map_err(internal)?;
    // Entry/remaining counts for every tournament in one query
    // (was an aggregates() call per tournament under the lock).
    let mut counts: HashMap<i64, (i64, i64, i64)> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT t.id, \
                        (SELECT COUNT(*) FROM entries e WHERE e.tournament_id = t.id \
                          AND e.kind IN ('buyin','reentry','surrender')), \
                        (SELECT COUNT(*) FROM results r WHERE r.tournament_id = t.id \
                          AND r.alive = 1), \
                        (SELECT COALESCE(SUM(MIN(MAX(e.event_credit_cents,0),?1)),0) \
                           FROM entries e WHERE e.tournament_id = t.id) \
                 FROM tournaments t",
            )
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![limits::MAX_AMOUNT_CENTS], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| internal(e.into()))?;
        for row in rows {
            let (id, entries, remaining, event_credit_pool) =
                row.map_err(|e| internal(e.into()))?;
            counts.insert(id, (entries, remaining, event_credit_pool));
        }
    }
    let out: Vec<_> = tournaments
        .iter()
        .map(|t| {
            let (entries, players_remaining, event_credit_pool_cents) =
                counts.get(&t.id).copied().unwrap_or((0, 0, 0));
            TournamentSummary {
                id: t.id,
                name: &t.name,
                game: &t.settings.game,
                scheduled_at: &t.scheduled_at,
                created_at: t.created_at,
                finished_at: t.finished_at,
                status: &t.status,
                season_id: t.season_id,
                profile_id: t.profile_id,
                buyin_cents: t.settings.buyin_cents,
                bounty_cents: t.settings.bounty_cents,
                promo_cents: t.settings.promo_cents,
                house_fee_cents: t.settings.house_fee_cents,
                event_credit_cents: t.settings.event_credit_cents,
                event_credit_pool_cents,
                entries,
                players_remaining,
            }
        })
        .collect();
    Ok(Json(json!({"tournaments": out})))
}

pub async fn create_tournament(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> ApiResult {
    let profile_id = body
        .get("profile_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("profile_id is required"))?;
    // Season links belong to the seasons module: setting one
    // while seasons are not effectively enabled is a plain 404,
    // the same rule the cash endpoints apply (check_link_allowed
    // in api::cash), so no path can create data for a disabled
    // module that resurfaces on re-enable.
    if !state.modules.seasons_effective()
        && matches!(body.get("season_id"), Some(v) if !v.is_null())
    {
        return Err(not_found("not found"));
    }
    let season_id = body.get("season_id").and_then(|v| v.as_i64());
    let scheduled_at = body
        .get("scheduled_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let conn = state.lock_db();
    let profile = db::get_profile(&conn, profile_id)
        .map_err(internal)?
        .ok_or_else(|| not_found("profile not found"))?;
    if let Some(sid) = season_id {
        if db::get_season(&conn, sid).map_err(internal)?.is_none() {
            return Err(not_found("season not found"));
        }
    }
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| profile.name.clone());
    check_len(&name, limits::MAX_NAME_CHARS, "Tournament name")?;
    check_len(&scheduled_at, limits::MAX_SCHEDULED_CHARS, "Scheduled time")?;
    let (mut s, levels) = tournament_structure(&body, profile.settings, profile.levels)?;
    sounds::validate_assignments(&conn, &s.options)?;
    // Season formula may override the profile's; validate the result.
    let guard = conn;
    let conn = guard
        .unchecked_transaction()
        .map_err(|e| internal(e.into()))?;

    // Season points formula overrides the profile's, snapshotted now.
    s.points_formula = match season_id {
        Some(sid) => db::get_season(&conn, sid)
            .map_err(internal)?
            .and_then(|season| season.points_formula)
            .unwrap_or_else(|| s.points_formula.clone()),
        None => s.points_formula.clone(),
    };
    // A legacy season formula must not snapshot poison into the tournament.
    money::validate_points_formula(&s.points_formula).map_err(bad)?;

    let tid = insert_tournament(&conn)
        .profile_id(profile_id)
        .maybe_season_id(season_id)
        .name(&name)
        .scheduled_at(&scheduled_at)
        .settings(&s)
        .levels(&levels)
        .call()?;
    let t = db::get_tournament(&conn, tid).map_err(internal)?;
    conn.commit().map_err(|e| internal(e.into()))?;
    drop(guard);
    state.broadcast(tid);
    Ok(Json(json!({"tournament": t})))
}

/// Duplicate a tournament's snapshot (settings, structure and
/// options, including sound assignments/modes) into a fresh
/// scheduled tournament. Entries, results, finishes, bounty events
/// and clock state are not copied.
pub async fn duplicate_tournament(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let guard = state.lock_db();
    let source = db::get_tournament(&guard, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    let levels = db::tournament_levels(&guard, id).map_err(internal)?;
    // Re-validate/normalize the snapshot exactly as a save would
    // (this also migrates legacy sound options to per-event modes).
    let mut body = serde_json::to_value(&source.settings).map_err(|e| internal(e.into()))?;
    body["levels"] = serde_json::to_value(&levels).map_err(|e| internal(e.into()))?;
    let (settings, levels) = tournament_structure(&body, source.settings.clone(), levels)?;
    sounds::validate_assignments(&guard, &settings.options)?;
    // Keep profile/season links when they still exist; a dangling
    // legacy link becomes no link rather than failing the copy,
    // since the settings snapshot is self-contained. The season
    // link is also dropped while the seasons module is off:
    // duplicating must not mint a new season link for a disabled
    // module (the copy itself still works).
    let profile_id = match source.profile_id {
        Some(pid) if db::get_profile(&guard, pid).map_err(internal)?.is_some() => Some(pid),
        _ => None,
    };
    let season_id = match source.season_id {
        Some(sid)
            if state.modules.seasons_effective()
                && db::get_season(&guard, sid).map_err(internal)?.is_some() =>
        {
            Some(sid)
        }
        _ => None,
    };
    let name = copy_name(&source.name);
    check_len(&name, limits::MAX_NAME_CHARS, "Tournament name")?;
    check_len(
        &source.scheduled_at,
        limits::MAX_SCHEDULED_CHARS,
        "Scheduled time",
    )?;
    let conn = guard
        .unchecked_transaction()
        .map_err(|e| internal(e.into()))?;
    let tid = insert_tournament(&conn)
        .maybe_profile_id(profile_id)
        .maybe_season_id(season_id)
        .name(&name)
        .scheduled_at(&source.scheduled_at)
        .settings(&settings)
        .levels(&levels)
        .call()?;
    let tournament = db::get_tournament(&conn, tid).map_err(internal)?;
    conn.commit().map_err(|e| internal(e.into()))?;
    drop(guard);
    state.broadcast(tid);
    Ok(Json(json!({ "tournament": tournament })))
}

#[bon::builder]
fn insert_tournament(
    #[builder(start_fn)] conn: &Connection,
    profile_id: Option<i64>,
    season_id: Option<i64>,
    name: &str,
    scheduled_at: &str,
    #[builder(name = settings)] s: &Settings,
    levels: &[db::Level],
    #[builder(default = db::now_secs())] created_at: i64,
) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT INTO tournaments (profile_id, season_id, name, scheduled_at, status, game, \
         buyin_cents, starting_stack, bounty_cents, promo_cents, rebuy_enabled, rebuy_cost_cents, \
         rebuy_chips, rebuy_max, rebuy_until_level, reentry_enabled, reentry_cost_cents, \
         reentry_chips, reentry_max, reentry_until_level, addon_enabled, addon_cost_cents, \
         addon_chips, payout_structure, points_formula, current_level, created_at, registration_until_level, options, house_fee_cents, event_credit_cents) \
         VALUES (?1,?2,?3,?4,'scheduled',?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,1,?25,?26,?27,?28,?29)",
        params![
            profile_id, season_id, name, scheduled_at, s.game, s.buyin_cents, s.starting_stack,
            s.bounty_cents, s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents,
            s.rebuy_chips, s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
            s.reentry_cost_cents, s.reentry_chips, s.reentry_max, s.reentry_until_level,
            s.addon_enabled as i64, s.addon_cost_cents, s.addon_chips,
            s.payout_structure.to_string(), s.points_formula.to_string(), created_at, s.registration_until_level, json!(s.options).to_string(), s.house_fee_cents, s.event_credit_cents
        ],
    )
    .map_err(|e| internal(e.into()))?;
    let tid = conn.last_insert_rowid();
    for l in levels {
        conn.execute(
            "INSERT INTO tournament_levels (tournament_id, level_no, small_blind, big_blind, ante, duration_secs, is_break) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                tid, l.level_no, l.small_blind, l.big_blind, l.ante, l.duration_secs,
                l.is_break as i64
            ],
        )
        .map_err(|e| internal(e.into()))?;
    }
    Ok(tid)
}

pub async fn get_tournament(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    let state_json = state::state_for(&conn, &t).map_err(internal)?;
    Ok(Json(json!({"tournament": t, "state": state_json})))
}

pub async fn get_state(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    match state::tournament_state(&conn, id).map_err(internal)? {
        Some(mut s) => {
            // Serialize HTTP and socket reads under the same database lock.
            s["revision"] = json!(state.hub.current_revision(id));
            Ok(Json(s))
        }
        None => Err(not_found("tournament not found")),
    }
}

/// Public seat lookup for the `/seat/{id}` page (the QR target):
/// entered players only (a result row exists — checked-in/waitlisted
/// arrivals who have not bought in are not listed), read-only, no
/// PIN. Names/nicknames and table/seat only; money, email and
/// payment handles never leave through here.
pub async fn get_seats(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    let size = t.settings.options.seats_per_table as i64;
    let mut stmt = conn
        .prepare(
            "SELECT p.name, p.nickname, r.alive, r.seat, r.finish_position \
             FROM results r JOIN players p ON p.id = r.player_id \
             WHERE r.tournament_id = ?1 ORDER BY p.name",
        )
        .map_err(|e| internal(e.into()))?;
    let players = stmt
        .query_map(params![id], |r| {
            let alive: i64 = r.get(2)?;
            let seat: i64 = r.get(3)?;
            // A table/seat pair only exists while the player is in
            // and seating is on; busts clear the seat (seat = 0).
            let (table, seat_no) = if alive != 0 && seat > 0 && size > 0 {
                (Some((seat - 1) / size + 1), Some((seat - 1) % size + 1))
            } else {
                (None, None)
            };
            Ok(json!({
                "name": r.get::<_, String>(0)?,
                "nickname": r.get::<_, String>(1)?,
                "alive": alive != 0,
                "table": table,
                "seat": seat_no,
                "finish_position": r.get::<_, Option<i64>>(4)?,
            }))
        })
        .map_err(|e| internal(e.into()))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| internal(e.into()))?;
    Ok(Json(json!({
        "tournament": {
            "id": t.id,
            "name": t.name,
            "game": t.settings.game,
            "status": t.status,
            "seats_per_table": size,
        },
        "players": players,
    })))
}

pub async fn delete_tournament(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let mut conn = state.lock_db();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    if t.status == "running" || t.status == "paused" {
        return Err(conflict("cannot delete a live tournament; cancel it first"));
    }
    // Its settle checklists (tournament-only and combined, both
    // keyed by the tournament) go with it; no orphaned
    // settlement rows pointing at a gone source.
    let tx = conn.transaction()?;
    promotions::check_event_removal(&tx, id)?;
    // Deleting a finished tournament erases its vested event
    // credit; refuse if that would take a balance below zero.
    event_credit::check_tournament_removal(&tx, id)?;
    tx.execute(
        "UPDATE game_nights SET tournament_id=NULL,published=0,revision=revision+1,
         plan=json_set(plan,'$.tournament_id',NULL,'$.published',json('false'),'$.mode','manual')
         WHERE tournament_id=?1",
        [id],
    )?;
    settle::delete_checklists_for_tournament(&tx, id)?;
    tx.execute("DELETE FROM tournaments WHERE id = ?1", params![id])
        .map_err(|e| internal(e.into()))?;
    tx.commit()?;
    drop(conn);
    state.broadcast_gone(id);
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Clock controls
// ---------------------------------------------------------------------------

fn level_duration(conn: &Connection, tournament_id: i64, level_no: i64) -> i64 {
    conn.query_row(
        "SELECT duration_secs FROM tournament_levels WHERE tournament_id = ?1 AND level_no = ?2",
        params![tournament_id, level_no],
        |r| r.get(0),
    )
    .unwrap_or(1200)
    .clamp(1, limits::MAX_LEVEL_DURATION_SECS)
}

fn max_level(conn: &Connection, tournament_id: i64) -> i64 {
    conn.query_row(
        "SELECT COALESCE(MAX(level_no),1) FROM tournament_levels WHERE tournament_id = ?1",
        params![tournament_id],
        |r| r.get(0),
    )
    .unwrap_or(1)
}

/// Persist any expired-level advance, then reload. Clock/entry
/// handlers run this first so they never act on a stale level
/// (pause-after-expiry, re-entry window already closed, …) even if
/// the engine tick is delayed.
fn advance_and_reload(conn: &Connection, id: i64, now: i64) -> Result<db::Tournament, ApiError> {
    let t = db::get_tournament(conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    if state::advance_clock(conn, &t, now).map_err(internal)? {
        db::get_tournament(conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))
    } else {
        Ok(t)
    }
}

fn clamped_remaining(t: &db::Tournament, conn: &Connection, id: i64) -> i64 {
    t.paused_remaining_secs
        .unwrap_or_else(|| level_duration(conn, id, t.current_level))
        .clamp(0, limits::MAX_LEVEL_DURATION_SECS)
}

pub async fn clock_control(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let action = body
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let now = db::now_secs();

    {
        let conn = state.lock_db();
        let prior_notice = db::get_tournament(&conn, id)
            .map_err(internal)?
            .map(|t| t.clock_notice)
            .unwrap_or_default();
        let t = advance_and_reload(&conn, id, now)?;
        if t.status == "finished" || t.status == "cancelled" {
            return Err(conflict(format!("tournament is {}", t.status)));
        }
        // Any manual clock action acknowledges a pre-existing
        // downtime notice (but not one this request's advance just
        // created — the admin still needs to see that one).
        if action != "next_hand" && !prior_notice.is_empty() && t.clock_notice == prior_notice {
            conn.execute(
                "UPDATE tournaments SET clock_notice='' WHERE id=?1",
                params![id],
            )
            .map_err(|e| internal(e.into()))?;
        }

        match action.as_str() {
            "dismiss_clock_notice" => {
                conn.execute(
                    "UPDATE tournaments SET clock_notice='' WHERE id=?1",
                    params![id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "hand_for_hand_on" => {
                // Bubble mode: freeze the level timer while every table
                // plays the same hand. The clock stays paused for the whole
                // mode; "next_hand" just counts completed hands. Turning
                // the mode off resumes the clock if it was running when the
                // mode was turned on (hand_for_hand = 1), and leaves it
                // paused if it was already paused (hand_for_hand = 2).
                if t.hand_for_hand != 0 {
                    return Err(conflict("hand-for-hand is already on"));
                }
                match t.status.as_str() {
                    "running" => {
                        let remaining = t
                            .level_ends_at
                            .map(|e| e.saturating_sub(now).max(0))
                            .unwrap_or(0)
                            .min(limits::MAX_LEVEL_DURATION_SECS);
                        conn.execute(
                            "UPDATE tournaments SET status='paused', paused_remaining_secs=?1, \
                             level_ends_at=NULL, hand_for_hand=1, h4h_hands=0 WHERE id=?2",
                            params![remaining, id],
                        )
                    }
                    "paused" => conn.execute(
                        "UPDATE tournaments SET hand_for_hand=2, h4h_hands=0 WHERE id=?1",
                        params![id],
                    ),
                    _ => return Err(conflict("start the clock before hand-for-hand")),
                }
                .map_err(|e| internal(e.into()))?;
            }
            "hand_for_hand_off" => {
                if t.hand_for_hand == 0 {
                    return Err(conflict("hand-for-hand is not on"));
                }
                if t.hand_for_hand == 1 && t.status == "paused" {
                    let remaining = clamped_remaining(&t, &conn, id);
                    conn.execute(
                        "UPDATE tournaments SET status='running', level_ends_at=?1, \
                         paused_remaining_secs=NULL, hand_for_hand=0 WHERE id=?2",
                        params![now.saturating_add(remaining), id],
                    )
                } else {
                    conn.execute(
                        "UPDATE tournaments SET hand_for_hand=0 WHERE id=?1",
                        params![id],
                    )
                }
                .map_err(|e| internal(e.into()))?;
            }
            "next_hand" => {
                if t.hand_for_hand == 0 {
                    return Err(conflict("hand-for-hand is not on"));
                }
                conn.execute(
                    "UPDATE tournaments SET h4h_hands=MIN(h4h_hands+1, ?1) WHERE id=?2",
                    params![limits::MAX_H4H_HANDS, id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "start" => {
                if t.hand_for_hand != 0 {
                    return Err(conflict("turn off hand-for-hand to resume the clock"));
                }
                if t.status == "running" {
                    return Err(conflict("clock already running"));
                }
                // From scheduled, a paused remainder is impossible
                // state (only a crafted import could set it): always
                // start the level fresh. From paused, honour it.
                let remaining = if t.status == "paused" {
                    clamped_remaining(&t, &conn, id)
                } else {
                    level_duration(&conn, id, t.current_level)
                };
                conn.execute(
                    "UPDATE tournaments SET status='running', level_ends_at=?1, paused_remaining_secs=NULL WHERE id=?2",
                    params![now.saturating_add(remaining), id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "pause" => {
                if t.status != "running" {
                    return Err(conflict("clock is not running"));
                }
                let remaining = t
                    .level_ends_at
                    .map(|e| e.saturating_sub(now).max(0))
                    .unwrap_or(0)
                    .min(limits::MAX_LEVEL_DURATION_SECS);
                conn.execute(
                    "UPDATE tournaments SET status='paused', paused_remaining_secs=?1, level_ends_at=NULL WHERE id=?2",
                    params![remaining, id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "resume" => {
                if t.hand_for_hand != 0 {
                    return Err(conflict("turn off hand-for-hand to resume the clock"));
                }
                if t.status != "paused" {
                    return Err(conflict("clock is not paused"));
                }
                let remaining = clamped_remaining(&t, &conn, id);
                conn.execute(
                    "UPDATE tournaments SET status='running', level_ends_at=?1, paused_remaining_secs=NULL WHERE id=?2",
                    params![now.saturating_add(remaining), id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "next_level" | "prev_level" | "set_level" => {
                let target = match action.as_str() {
                    "next_level" => t.current_level.saturating_add(1).min(max_level(&conn, id)),
                    "prev_level" => t.current_level.saturating_sub(1).max(1),
                    _ => body
                        .get("level")
                        .and_then(|v| v.as_i64())
                        .ok_or_else(|| bad("level is required"))?
                        .clamp(1, max_level(&conn, id)),
                };
                // At the boundary (or set to the current level) this
                // is a no-op: it must not reset the timer, or repeated
                // taps keep re-arming the final/first level.
                if target != t.current_level {
                    let duration = level_duration(&conn, id, target);
                    match t.status.as_str() {
                        "running" => conn.execute(
                            "UPDATE tournaments SET current_level=?1, level_ends_at=?2 WHERE id=?3",
                            params![target, now.saturating_add(duration), id],
                        ),
                        // During hand-for-hand the frozen remainder is
                        // the bubble clock: changing level must not
                        // silently reset it to a full duration.
                        "paused" if t.hand_for_hand != 0 => conn.execute(
                            "UPDATE tournaments SET current_level=?1 WHERE id=?2",
                            params![target, id],
                        ),
                        "paused" => conn.execute(
                            "UPDATE tournaments SET current_level=?1, paused_remaining_secs=?2 WHERE id=?3",
                            params![target, duration, id],
                        ),
                        _ => conn.execute(
                            "UPDATE tournaments SET current_level=?1, paused_remaining_secs=NULL WHERE id=?2",
                            params![target, id],
                        ),
                    }
                    .map_err(|e| internal(e.into()))?;
                }
            }
            "adjust_seconds" => {
                let delta = body
                    .get("seconds")
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| bad("seconds is required"))?;
                if !(-limits::MAX_ADJUST_SECS..=limits::MAX_ADJUST_SECS).contains(&delta) {
                    return Err(bad(format!(
                        "Adjust by at most {} seconds at a time",
                        limits::MAX_ADJUST_SECS
                    )));
                }
                match t.status.as_str() {
                    "running" => {
                        let ends = t.level_ends_at.unwrap_or(now);
                        let new_ends = ends
                            .saturating_add(delta)
                            .clamp(now, now.saturating_add(limits::MAX_LEVEL_DURATION_SECS));
                        conn.execute(
                            "UPDATE tournaments SET level_ends_at=?1 WHERE id=?2",
                            params![new_ends, id],
                        )
                    }
                    "paused" => {
                        let remaining = t.paused_remaining_secs.unwrap_or(0);
                        let new_remaining = remaining
                            .saturating_add(delta)
                            .clamp(0, limits::MAX_LEVEL_DURATION_SECS);
                        conn.execute(
                            "UPDATE tournaments SET paused_remaining_secs=?1 WHERE id=?2",
                            params![new_remaining, id],
                        )
                    }
                    _ => return Err(conflict("clock is not running or paused")),
                }
                .map_err(|e| internal(e.into()))?;
            }
            "cancel" => {
                promotions::check_event_removal(&conn, id)?;
                // No event-credit guard or ledger writes here:
                // accruals vest only on finish, so cancelling
                // voids the pending accrual by derivation.
                conn.execute(
                    "UPDATE tournaments SET status='cancelled', level_ends_at=NULL, \
                     paused_remaining_secs=NULL, hand_for_hand=0 WHERE id=?1",
                    params![id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "finish" => {
                // Finalize results (also stops the clock).
                finalize_tournament(&conn, &t)?;
            }
            _ => return Err(bad(format!("unknown clock action: {action}"))),
        }
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

// ---------------------------------------------------------------------------
// Registration, entries, busts, finalize
// ---------------------------------------------------------------------------

fn ensure_playable(t: &db::Tournament) -> Result<(), ApiError> {
    if t.status == "finished" || t.status == "cancelled" {
        return Err(conflict(format!("tournament is {}", t.status)));
    }
    Ok(())
}

/// A recorded chip count stays accurate across a rebuy/add-on by
/// adding the known chips; unrecorded (0) stays unrecorded.
fn refresh_chip_count(
    conn: &Connection,
    tournament_id: i64,
    player_id: i64,
    added_chips: i64,
) -> Result<(), ApiError> {
    conn.execute(
        "UPDATE results SET chip_count=MIN(chip_count+?1, ?2) \
         WHERE tournament_id=?3 AND player_id=?4 AND chip_count>0",
        params![added_chips, limits::MAX_CHIPS, tournament_id, player_id],
    )
    .map_err(|e| internal(e.into()))?;
    Ok(())
}

/// Any change to the field, the money or the finish order invalidates a
/// previously recorded deal split. Deal-apply is transactional now, so
/// a persisted deal on an unfinished tournament can only be legacy or
/// imported — clearing it here (and validating the sum at finalize)
/// keeps it from ever paying out on top of the table.
fn clear_deal(conn: &Connection, tournament_id: i64) -> Result<(), ApiError> {
    conn.execute(
        "UPDATE results SET deal_payout_cents=-1 \
         WHERE tournament_id=?1 AND deal_payout_cents>=0",
        params![tournament_id],
    )
    .map_err(|e| internal(e.into()))?;
    Ok(())
}

fn add_entry(
    conn: &Connection,
    tournament_id: i64,
    player_id: i64,
    kind: &str,
    amount_cents: i64,
    chips: i64,
    surrendered_bounty_cents: i64,
) -> Result<(), ApiError> {
    if !(0..=limits::MAX_AMOUNT_CENTS).contains(&amount_cents)
        || surrendered_bounty_cents < 0
        || !(-limits::MAX_CHIPS..=limits::MAX_CHIPS).contains(&chips)
    {
        return Err(bad("Entry amount or chips out of range"));
    }
    let total: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM entries WHERE tournament_id = ?1",
            params![tournament_id],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?;
    if total >= limits::MAX_ENTRIES_PER_TOURNAMENT as i64 {
        return Err(conflict("Tournament entry limit reached"));
    }
    // Event credit accrues on funded entries only (buy-in,
    // re-entry, surrender-and-re-enter), snapshotted from the
    // tournament settings onto the entry row so the player's
    // balance and the pool slice always reconcile, and undoing
    // or deleting the entry reverses the accrual exactly.
    // Rebuys and add-ons contribute in full to the prize pool
    // and accrue nothing.
    let event_credit_cents: i64 = if matches!(kind, "buyin" | "reentry" | "surrender") {
        conn.query_row(
            "SELECT event_credit_cents FROM tournaments WHERE id=?1",
            params![tournament_id],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?
    } else {
        0
    };
    if !(0..=limits::MAX_AMOUNT_CENTS).contains(&event_credit_cents) {
        return Err(bad("Event credit amount out of range"));
    }
    conn.execute(
        "INSERT INTO entries (tournament_id, player_id, kind, amount_cents, chips, \
                              surrendered_bounty_cents, event_credit_cents, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            tournament_id,
            player_id,
            kind,
            amount_cents,
            chips,
            surrendered_bounty_cents,
            event_credit_cents,
            db::now_secs()
        ],
    )
    .map_err(|e| internal(e.into()))?;
    Ok(())
}

fn ensure_registration(conn: &Connection, t: &db::Tournament) -> Result<(), ApiError> {
    let id = t.id;
    // Account for expiry between engine ticks, before quick-add can create a player.
    let levels = db::tournament_levels(conn, id).map_err(internal)?;
    let row = match (t.status.as_str(), t.level_ends_at) {
        ("running", Some(end)) => {
            state::advance_math(&levels, t.current_level, end, db::now_secs()).0
        }
        _ => t.current_level,
    };
    if !state::registration_open(t, state::current_play_level(&levels, row)) {
        return Err(conflict("Registration is closed"));
    }

    Ok(())
}

fn resolve_player(conn: &Connection, id: i64, body: &Value) -> Result<i64, ApiError> {
    // Existing player by id, or quick-add by name.
    let player_id = if let Some(pid) = body.get("player_id").and_then(|v| v.as_i64()) {
        if db::get_player(conn, pid).map_err(internal)?.is_none() {
            return Err(not_found("player not found"));
        }
        pid
    } else if let Some(name) = body.get("name").and_then(|v| v.as_str()) {
        let name = name.trim();
        if name.is_empty() {
            return Err(bad("name is required"));
        }
        check_len(name, limits::MAX_NAME_CHARS, "Name")?;
        // Reuse an existing player with the same name (case-insensitive).
        let existing: Option<i64> = conn
            .query_row(
                "SELECT id FROM players WHERE lower(name) = lower(?1) ORDER BY id LIMIT 1",
                params![name],
                |r| r.get(0),
            )
            .ok();
        match existing {
            Some(pid) => pid,
            None => {
                conn.execute(
                    "INSERT INTO players (name, created_at, portable_id) \
                     VALUES (?1, ?2, lower(hex(randomblob(16))))",
                    params![name, db::now_secs()],
                )
                .map_err(|e| internal(e.into()))?;
                conn.last_insert_rowid()
            }
        }
    } else {
        return Err(bad("player_id or name is required"));
    };

    let already: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM results WHERE tournament_id = ?1 AND player_id = ?2",
            params![id, player_id],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?;
    if already > 0 {
        return Err(conflict("player is already registered"));
    }

    Ok(player_id)
}

pub async fn register_player(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    {
        let mut db = state.lock_db();
        let conn = db.transaction()?;
        let t = advance_and_reload(&conn, id, db::now_secs())?;
        ensure_playable(&t)?;

        ensure_registration(&conn, &t)?;
        let registered: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM results WHERE tournament_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .map_err(|e| internal(e.into()))?;
        if registered >= limits::MAX_PLAYERS_PER_TOURNAMENT as i64 {
            return Err(conflict("Tournament player limit reached"));
        }
        clear_deal(&conn, id)?;
        let player_id = resolve_player(&conn, id, &body)?;
        conn.execute(
            "DELETE FROM arrivals WHERE tournament_id=?1 AND player_id=?2",
            params![id, player_id],
        )?;
        // A late first buy-in moves all provisional finishes down one place.
        conn.execute("UPDATE results SET finish_position=finish_position+1 WHERE tournament_id=?1 AND busted_at IS NOT NULL",[id])?;
        conn.execute(
            "INSERT INTO results (tournament_id, player_id, alive, head_cents) VALUES (?1, ?2, 1, ?3)",
            params![id, player_id,t.settings.bounty_cents],
        )
        .map_err(|e| internal(e.into()))?;
        add_entry(
            &conn,
            id,
            player_id,
            "buyin",
            t.settings.buyin_cents,
            t.settings.starting_stack,
            0,
        )?;
        desk::balance(&conn, id, t.settings.options.seats_per_table, false)?;
        conn.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn add_entry_endpoint(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let player_id = body
        .get("player_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("player_id is required"))?;
    let kind = body
        .get("kind")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    {
        let mut db = state.lock_db();
        let conn = db.transaction()?;
        let t = advance_and_reload(&conn, id, db::now_secs())?;
        ensure_playable(&t)?;
        let s = &t.settings;

        let alive: Option<i64> = conn
            .query_row(
                "SELECT alive FROM results WHERE tournament_id = ?1 AND player_id = ?2",
                params![id, player_id],
                |r| r.get(0),
            )
            .ok();
        let alive = match alive {
            Some(a) => a != 0,
            None => return Err(bad("player is not registered in this tournament")),
        };
        clear_deal(&conn, id)?;
        let count_kind = |kind: &str| -> Result<i64, ApiError> {
            conn.query_row(
                "SELECT COUNT(*) FROM entries WHERE tournament_id = ?1 AND player_id = ?2 AND kind = ?3",
                params![id, player_id, kind],
                |r| r.get(0),
            )
            .map_err(|e| internal(e.into()))
        };
        // "Through level N" counts play levels only (breaks don't count),
        // so re-entry through level 7 stays open during the break after
        // level 7 and closes when level 8 starts.
        let levels = db::tournament_levels(&conn, id).map_err(internal)?;
        let play_level = state::current_play_level(&levels, t.current_level);
        let window = |until: i64| until == 0 || play_level <= until;

        match kind.as_str() {
            "rebuy" => {
                if !s.rebuy_enabled {
                    return Err(conflict("rebuys are not enabled in this tournament"));
                }
                if !alive {
                    return Err(conflict("player is busted; use re-entry instead"));
                }
                if !window(s.rebuy_until_level) {
                    return Err(conflict("rebuy period is over"));
                }
                if s.rebuy_max > 0 && count_kind("rebuy")? >= s.rebuy_max {
                    return Err(conflict("player has used all their rebuys"));
                }
                add_entry(
                    &conn,
                    id,
                    player_id,
                    "rebuy",
                    s.rebuy_cost_cents,
                    s.rebuy_chips,
                    0,
                )?;
                refresh_chip_count(&conn, id, player_id, s.rebuy_chips)?;
            }
            "reentry" => {
                if !s.reentry_enabled {
                    return Err(conflict("re-entries are not enabled in this tournament"));
                }
                if alive {
                    return Err(conflict(
                        "player is still alive; re-entry is for busted players",
                    ));
                }
                if !window(s.reentry_until_level) {
                    return Err(conflict("re-entry period is over"));
                }
                if s.reentry_max > 0
                    && count_kind("reentry")? + count_kind("surrender")? >= s.reentry_max
                {
                    return Err(conflict("player has used all their re-entries"));
                }
                add_entry(
                    &conn,
                    id,
                    player_id,
                    "reentry",
                    s.reentry_cost_cents,
                    s.reentry_chips,
                    0,
                )?;
                conn.execute("UPDATE results SET finish_position=finish_position+1 WHERE tournament_id=?1 AND busted_at IS NOT NULL AND finish_position < (SELECT finish_position FROM results WHERE tournament_id=?1 AND player_id=?2)",params![id,player_id])?;
                conn.execute(
                    "UPDATE results SET head_cents=?1, chip_count=?2 WHERE tournament_id=?3 AND player_id=?4",
                    params![s.bounty_cents, s.reentry_chips, id, player_id],
                )?;
                // Back in: clear the provisional finish from the bust.
                conn.execute(
                    "UPDATE results SET alive=1, finish_position=NULL, eliminated_by_player_id=NULL, busted_at=NULL \
                     WHERE tournament_id=?1 AND player_id=?2",
                    params![id, player_id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "surrender" => {
                // Surrender-and-re-enter: a live player gives up their
                // stack (typically at the first break) and buys a fresh
                // entry. Counts as a re-entry for the cap, pools and
                // points. The old stack leaves play: the entry records
                // the net chip change, assuming the surrendered stack
                // was a starting stack (recorded chip counts refine
                // this). The bounty head resets to the starting value;
                // the surrendered head value is recorded on the entry
                // and disposed of per the tournament's surrender_bounty
                // option (prize pool / winner / removed).
                if !s.reentry_enabled {
                    return Err(conflict("re-entries are not enabled in this tournament"));
                }
                if !alive {
                    return Err(conflict(
                        "player is busted; use re-entry instead of surrender",
                    ));
                }
                if s.options.mystery {
                    return Err(conflict(
                        "surrender is not available in mystery bounty tournaments",
                    ));
                }
                if !window(s.reentry_until_level) {
                    return Err(conflict("re-entry period is over"));
                }
                if s.reentry_max > 0
                    && count_kind("reentry")? + count_kind("surrender")? >= s.reentry_max
                {
                    return Err(conflict("player has used all their re-entries"));
                }
                // The surrendered stack leaves play. Use the recorded
                // chip count when there is one; otherwise assume a
                // starting stack. The entry records the net chip change.
                let (recorded, head_cents): (i64, i64) = conn
                    .query_row(
                        "SELECT chip_count, head_cents FROM results \
                         WHERE tournament_id = ?1 AND player_id = ?2",
                        params![id, player_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .map_err(|e| internal(e.into()))?;
                let surrendered = if recorded > 0 {
                    recorded
                } else {
                    s.starting_stack
                };
                // Fixed bounties surrender the standard head;
                // progressive bounties surrender the grown head.
                let surrendered_bounty = if s.options.progressive {
                    if head_cents < 0 {
                        return Err(conflict("player's bounty head is negative"));
                    }
                    head_cents
                } else {
                    s.bounty_cents
                };
                add_entry(
                    &conn,
                    id,
                    player_id,
                    "surrender",
                    s.reentry_cost_cents,
                    s.reentry_chips.saturating_sub(surrendered),
                    surrendered_bounty,
                )?;
                conn.execute(
                    "UPDATE results SET head_cents=?1, chip_count=?2 \
                     WHERE tournament_id=?3 AND player_id=?4",
                    params![s.bounty_cents, s.reentry_chips, id, player_id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "addon" => {
                if !s.addon_enabled {
                    return Err(conflict("add-ons are not enabled in this tournament"));
                }
                if !alive {
                    return Err(conflict("player is busted"));
                }
                if count_kind("addon")? >= 1 {
                    return Err(conflict("player already took their add-on"));
                }
                add_entry(
                    &conn,
                    id,
                    player_id,
                    "addon",
                    s.addon_cost_cents,
                    s.addon_chips,
                    0,
                )?;
                refresh_chip_count(&conn, id, player_id, s.addon_chips)?;
            }
            _ => return Err(bad(format!("unknown entry kind: {kind}"))),
        }
        desk::balance(&conn, id, t.settings.options.seats_per_table, false)?;
        conn.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn bust_player(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let player_id = body
        .get("player_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("player_id is required"))?;
    // Local only. A re-bust of the same player must invalidate the old Undo strip.
    let token = rand::random_range(1..=i64::MAX);
    let hunter = body.get("eliminated_by_player_id").and_then(|v| v.as_i64());

    {
        let mut db = state.lock_db();
        let conn = db.transaction()?;
        let t = advance_and_reload(&conn, id, db::now_secs())?;
        ensure_playable(&t)?;

        let alive: Option<i64> = conn
            .query_row(
                "SELECT alive FROM results WHERE tournament_id = ?1 AND player_id = ?2",
                params![id, player_id],
                |r| r.get(0),
            )
            .optional()?;
        match alive {
            None => return Err(bad("player is not registered in this tournament")),
            Some(0) => return Err(conflict("player is already busted")),
            _ => {}
        }
        if (t.settings.options.progressive || t.settings.options.mystery) && hunter.is_none() {
            return Err(bad("Choose the player who won the bounty"));
        }
        if let Some(h) = hunter {
            if h == player_id {
                return Err(bad("a player cannot bust themselves"));
            }
            let hunter_alive: Option<i64> = conn
                .query_row(
                    "SELECT alive FROM results WHERE tournament_id = ?1 AND player_id = ?2",
                    params![id, h],
                    |r| r.get(0),
                )
                .optional()?;
            if hunter_alive != Some(1) {
                return Err(bad(
                    "the player who busted them must be alive in the tournament",
                ));
            }
        }

        // Finish position = number of players alive right now (including victim).
        let alive_count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM results WHERE tournament_id = ?1 AND alive = 1",
                params![id],
                |r| r.get(0),
            )
            .map_err(|e| internal(e.into()))?;
        if alive_count <= 1 {
            return Err(conflict(
                "only one player remains; finalize the tournament instead",
            ));
        }

        clear_deal(&conn, id)?;
        conn.execute(
            "UPDATE results SET alive=0, seat=0, chip_count=0, finish_position=?1,
                eliminated_by_player_id=?2, busted_at=?3, bust_token=?6,
                bust_order=(SELECT COALESCE(MAX(bust_order),0)+1 FROM results WHERE tournament_id=?4)
             WHERE tournament_id=?4 AND player_id=?5",
            params![alive_count, hunter, db::now_secs(), id, player_id, token],
        )
        .map_err(|e| internal(e.into()))?;
        // The hunter's stack just grew by the victim's chips; any
        // recorded count for them is stale and must be re-recorded
        // before a deal can use it.
        if let Some(h) = hunter {
            conn.execute(
                "UPDATE results SET chip_count=0 WHERE tournament_id=?1 AND player_id=?2",
                params![id, h],
            )
            .map_err(|e| internal(e.into()))?;
        }

        if let Some(h) = hunter.filter(|_| t.settings.bounty_cents > 0) {
            let (cash, carry) = if t.settings.options.mystery {
                let entries = state::aggregates(&conn, id).map_err(internal)?.entries();
                let draws = state::mystery_draws(&conn, id)?;
                let pool = state::remaining_prizes(&t, entries, &draws).map_err(conflict)?;
                let count: i64 = pool.values().fold(0i64, |a, c| a.saturating_add(*c));
                if count == 0 {
                    return Err(conflict("No mystery prizes remain"));
                }
                let mut ticket = rand::random_range(0..count);
                let prize = pool
                    .into_iter()
                    .find(|(_, copies)| {
                        ticket -= copies;
                        ticket < 0
                    })
                    .ok_or_else(|| conflict("No mystery prizes remain"))?
                    .0;
                (prize, 0)
            } else if t.settings.options.progressive {
                let head: i64 = conn.query_row(
                    "SELECT head_cents FROM results WHERE tournament_id=?1 AND player_id=?2",
                    params![id, player_id],
                    |r| r.get(0),
                )?;
                (head / 2, head - head / 2)
            } else {
                (t.settings.bounty_cents, 0)
            };
            if carry != 0 {
                let hunter_head: i64 = conn.query_row(
                    "SELECT head_cents FROM results WHERE tournament_id=?1 AND player_id=?2",
                    params![id, h],
                    |r| r.get(0),
                )?;
                let new_head = hunter_head
                    .checked_add(carry)
                    .ok_or_else(|| conflict("bounty head value is too large"))?;
                conn.execute(
                    "UPDATE results SET head_cents=?1 WHERE tournament_id=?2 AND player_id=?3",
                    params![new_head, id, h],
                )?;
            }
            conn.execute("INSERT INTO bounty_events (tournament_id,hunter_player_id,victim_player_id,amount_cents,carried_cents,created_at) VALUES (?1,?2,?3,?4,?5,?6)",params![id,h,player_id,cash,carry,db::now_secs()])?;
        }
        desk::balance(&conn, id, t.settings.options.seats_per_table, false)?;
        conn.commit()?;
    }
    state.broadcast(id);
    let Json(mut response) = get_state(State(state), Path(id)).await?;
    response["undo_token"] = json!(token.to_string());
    Ok(Json(response))
}

pub async fn undo_bust(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    undo_latest(state, id, None).await
}

pub async fn undo_specific_bust(
    State(state): State<AppState>,
    Path((id, token)): Path<(i64, i64)>,
) -> ApiResult {
    undo_latest(state, id, Some(token)).await
}

async fn undo_latest(state: AppState, id: i64, expected: Option<i64>) -> ApiResult {
    {
        let mut db = state.lock_db();
        let conn = db.transaction()?;
        let t = advance_and_reload(&conn, id, db::now_secs())?;
        ensure_playable(&t)?;

        // Most recent bust that hasn't been undone / re-entered.
        let victim: Option<(i64, i64, Option<i64>)> = conn
            .query_row(
                "SELECT player_id,bust_token,eliminated_by_player_id FROM results \
                 WHERE tournament_id = ?1 AND alive = 0 AND busted_at IS NOT NULL \
                 ORDER BY bust_order DESC, busted_at DESC, id DESC LIMIT 1",
                params![id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let (victim, token, hunter) = victim.ok_or_else(|| conflict("no bust to undo"))?;
        if expected.is_some_and(|key| key <= 0 || key != token) {
            return Err(conflict(
                "The latest knockout changed. Check the player list before undoing.",
            ));
        }
        clear_deal(&conn, id)?;

        // Validate the progressive unwind before writing anything. The
        // carried bounty sits on the hunter's head; if the hunter has
        // since surrendered or re-entered, their head was reset to the
        // starting value and the carry already left play — subtracting
        // it again would underfund every future bounty. A reset head
        // is exactly bounty_cents, so head < bounty + carry proves the
        // carry is gone. (If the hunter busted someone else since, the
        // last-event check below blocks the undo instead.)
        let mut progressive_unwind: Option<(i64, i64)> = None;
        if t.settings.options.progressive {
            let event: Option<(i64, i64, i64)> = conn
                .query_row(
                    "SELECT victim_player_id,hunter_player_id,carried_cents \
                     FROM bounty_events WHERE tournament_id=?1 ORDER BY id DESC LIMIT 1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let (last, hunter, carry) =
                event.ok_or_else(|| conflict("Cannot undo: no bounty event to unwind"))?;
            if last != victim {
                return Err(conflict("Cannot undo across a progressive re-entry"));
            }
            let (hunter_alive, hunter_head): (i64, i64) = conn.query_row(
                "SELECT alive, head_cents FROM results \
                 WHERE tournament_id=?1 AND player_id=?2",
                params![id, hunter],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if hunter_alive == 0
                || carry < 0
                || hunter_head < t.settings.bounty_cents.saturating_add(carry)
            {
                return Err(conflict(
                    "Cannot undo across a progressive surrender or re-entry",
                ));
            }
            progressive_unwind = Some((hunter, carry));
        }
        // The hunter's recorded chip count (if any) is stale once the
        // victim's chips move back; the victim's count stays 0.
        if let Some(h) = hunter {
            conn.execute(
                "UPDATE results SET chip_count=0 WHERE tournament_id=?1 AND player_id=?2",
                params![id, h],
            )
            .map_err(|e| internal(e.into()))?;
        }

        conn.execute(
            "UPDATE results SET alive=1, finish_position=NULL, eliminated_by_player_id=NULL, busted_at=NULL \
             WHERE tournament_id=?1 AND player_id=?2",
            params![id, victim],
        )
        .map_err(|e| internal(e.into()))?;
        if let Some((hunter, carry)) = progressive_unwind {
            conn.execute(
                "UPDATE results SET head_cents=head_cents-?1 \
                 WHERE tournament_id=?2 AND player_id=?3",
                params![carry, id, hunter],
            )?;
        }
        // A no-hunter bust created no event. Older lives retain their awards.
        if let Some(h) = hunter.filter(|_| t.settings.bounty_cents > 0) {
            conn.execute(
                "DELETE FROM bounty_events WHERE id = ( \
                SELECT id FROM bounty_events WHERE tournament_id=?1 AND victim_player_id=?2 \
                AND hunter_player_id=?3 ORDER BY id DESC LIMIT 1)",
                params![id, victim, h],
            )?;
        }
        desk::balance(&conn, id, t.settings.options.seats_per_table, false)?;
        conn.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn set_finish(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let player_id = body
        .get("player_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("player_id is required"))?;
    let position = body
        .get("position")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("position is required"))?;
    if !(1..=limits::MAX_PLAYERS_PER_TOURNAMENT as i64).contains(&position) {
        return Err(bad("position is out of range"));
    }
    {
        let mut db = state.lock_db();
        let conn = db.transaction()?;
        let t = advance_and_reload(&conn, id, db::now_secs())?;
        ensure_playable(&t)?;
        if t.settings.options.progressive || t.settings.options.mystery {
            return Err(conflict("Record each knockout to settle bounties"));
        }
        // Positions are bounded by the unique field; an out-of-range
        // place (99th of 3) would skip paid places at finalize.
        let unique: i64 = conn.query_row(
            "SELECT COUNT(*) FROM results WHERE tournament_id=?1",
            [id],
            |r| r.get(0),
        )?;
        if position > unique {
            return Err(bad(format!(
                "position must be between 1 and {unique} (the number of players)"
            )));
        }
        clear_deal(&conn, id)?;
        let n = conn
            .execute(
                "UPDATE results SET finish_position=?1, alive=0, seat=0, chip_count=0 WHERE tournament_id=?2 AND player_id=?3",
                params![position, id, player_id],
            )
            .map_err(|e| internal(e.into()))?;
        if n == 0 {
            return Err(bad("player is not registered in this tournament"));
        }
        desk::balance(&conn, id, t.settings.options.seats_per_table, false)?;
        conn.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

/// Compute payouts/bounties/points and lock the tournament as finished.
/// If exactly one player is still alive without a position, they're the winner.
/// If several remain unpositioned, the admin must assign positions first.
///
/// Everything is validated and computed before any row is written, and
/// the caller owns the transaction: a rejected finalize (or deal-apply)
/// leaves the tournament exactly as it was. Conservation is asserted,
/// not assumed: prize payouts sum to the prize pool and bounty
/// payouts sum to the bounty pool, both already adjusted for the
/// tournament's surrender_bounty disposition.
fn finalize_tournament(conn: &Connection, t: &db::Tournament) -> Result<(), ApiError> {
    let tx = conn.unchecked_transaction()?;
    finalize_in_tx(&tx, t)?;
    tx.commit()?;
    Ok(())
}

fn finalize_in_tx(conn: &Connection, t: &db::Tournament) -> Result<(), ApiError> {
    let agg = state::aggregates(conn, t.id).map_err(internal)?;
    if agg.unique_players == 0 {
        return Err(conflict("no players registered"));
    }
    // (player_id, finish_position, deal_payout_cents, head_cents)
    let mut results: Vec<(i64, Option<i64>, i64, i64)> = {
        let mut stmt = conn
            .prepare(
                "SELECT player_id, finish_position, deal_payout_cents, head_cents \
                 FROM results WHERE tournament_id = ?1",
            )
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![t.id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, Option<i64>>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(|e| internal(e.into()))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| internal(e.into()))?
    };

    let unpositioned: Vec<usize> = results
        .iter()
        .enumerate()
        .filter(|(_, r)| r.1.is_none())
        .map(|(i, _)| i)
        .collect();
    if unpositioned.len() > 1 && (t.settings.options.mystery || t.settings.options.progressive) {
        return Err(conflict("Record each knockout until one player remains"));
    }
    if unpositioned.len() > 1 {
        return Err(conflict(format!(
            "{} players have no finish position yet; assign positions before finalizing",
            unpositioned.len()
        )));
    }
    if unpositioned.len() == 1 {
        // Winner: best unclaimed position (normally 1st).
        let taken: Vec<i64> = results.iter().filter_map(|r| r.1).collect();
        let mut pos = 1;
        while taken.contains(&pos) {
            pos += 1;
        }
        results[unpositioned[0]].1 = Some(pos);
    }

    // Positions must be exactly 1..=unique_players: duplicates and gaps
    // both strand paid places (and award points for places that do not
    // exist), so reject before writing anything.
    let mut places: Vec<i64> = results.iter().filter_map(|r| r.1).collect();
    places.sort_unstable();
    if places.windows(2).any(|w| w[0] == w[1]) {
        return Err(conflict(
            "duplicate finish positions; fix them before finalizing",
        ));
    }
    if places != (1..=agg.unique_players).collect::<Vec<_>>() {
        return Err(conflict(format!(
            "finish positions must be exactly 1 to {} with no gaps; fix them before finalizing",
            agg.unique_players
        )));
    }

    // The promo, house-fee and event-credit slices leave the pool
    // here, exactly as displayed: payouts + bounties conserve
    // collected minus those slices (and any removed surrendered
    // heads). Event credit stays recorded on the entries.
    let pools = money::pools(
        agg.total_amount_cents,
        agg.entries(),
        money::Slices::of(&t.settings),
        agg.surrendered_bounty_cents,
        t.settings.options.surrender_bounty,
    );
    let (prize_pool, bounty_pool) = (pools.prize, pools.bounty);
    if prize_pool < 0 {
        return Err(conflict(
            "prize pool is negative: bounty + promo + house fee + event credit carve-outs exceed \
             the money collected (check the re-entry cost); refusing to invent money",
        ));
    }
    let percents = money::payout_percents(
        &t.settings.payout_structure,
        agg.entries(),
        agg.unique_players,
    );
    let table = money::compute_payouts(prize_pool, &percents);

    // A recorded deal overrides the table for its players, but only a
    // deal that still adds up: recipients must hold the top places
    // contiguously and deal + table payouts must equal the pool. A
    // stale deal (legacy/imported, or positions changed since) is a
    // conflict the admin can clear by re-setting a finish position,
    // never a second payout on top of the table.
    let deal_places: Vec<i64> = results
        .iter()
        .filter(|r| r.2 >= 0)
        .map(|r| r.1.unwrap())
        .collect();
    if !deal_places.is_empty() {
        let mut sorted = deal_places.clone();
        sorted.sort_unstable();
        if sorted != (1..=deal_places.len() as i64).collect::<Vec<_>>() {
            return Err(conflict(
                "recorded deal payouts do not cover the top places; \
                 re-set a finish position to clear the deal, then finalize",
            ));
        }
    }
    let payout_of = |place: i64, deal_payout: i64| -> i64 {
        if deal_payout >= 0 {
            deal_payout
        } else {
            table.get((place - 1) as usize).copied().unwrap_or(0)
        }
    };
    let total_payout: i128 = results
        .iter()
        .map(|r| payout_of(r.1.unwrap(), r.2) as i128)
        .sum();
    if total_payout != prize_pool as i128 {
        return Err(conflict(format!(
            "payouts add up to {total_payout} but the prize pool is {prize_pool}; \
             re-set a finish position to clear any stale deal, then finalize"
        )));
    }

    // Bounty accounting. Events are what hunters already collected.
    let mut bounty_won: std::collections::HashMap<i64, i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT hunter_player_id, COALESCE(SUM(MIN(MAX(amount_cents,0),10000000000)),0) \
                 FROM bounty_events WHERE tournament_id = ?1 GROUP BY hunter_player_id",
            )
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![t.id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| internal(e.into()))?;
        rows.collect::<rusqlite::Result<std::collections::HashMap<_, _>>>()
            .map_err(|e| internal(e.into()))?
    };
    let events_total: i128 = bounty_won.values().map(|v| *v as i128).sum();
    if bounty_pool < 0 || events_total < 0 || events_total > bounty_pool as i128 {
        return Err(conflict(
            "recorded bounty payouts exceed the bounty pool; refusing to invent money",
        ));
    }
    let winner = results.iter().find(|r| r.1 == Some(1)).unwrap().0;
    if t.settings.options.mystery {
        let draws = state::mystery_draws(conn, t.id)?;
        let pool = state::remaining_prizes(t, agg.entries(), &draws).map_err(conflict)?;
        let remaining: i64 = pool.values().fold(0i64, |a, c| a.saturating_add(*c));
        if remaining != 1 {
            return Err(conflict("Expected one final mystery prize"));
        }
        let final_envelope = pool
            .keys()
            .next()
            .copied()
            .ok_or_else(|| conflict("Expected one final mystery prize"))?;
        let total = bounty_won.entry(winner).or_default();
        *total = total
            .checked_add(final_envelope)
            .ok_or_else(|| conflict("bounty total is too large"))?;
    } else if t.settings.options.progressive {
        // Winner collects their own head. In `winner` mode they also
        // collect every surrendered head; in the other modes those
        // heads already left the bounty pool (prize pool / removed),
        // which the adjusted bounty_pool reflects.
        let head = results
            .iter()
            .find(|r| r.0 == winner)
            .map(|r| r.3)
            .ok_or_else(|| conflict("winner is not registered"))?;
        if head < 0 {
            return Err(conflict("winner's bounty head is negative"));
        }
        let surrendered = match t.settings.options.surrender_bounty {
            db::SurrenderBounty::Winner => agg.surrendered_bounty_cents,
            _ => 0,
        };
        let total = bounty_won.entry(winner).or_default();
        *total = total
            .checked_add(head)
            .and_then(|v| v.checked_add(surrendered))
            .ok_or_else(|| conflict("bounty total is too large"))?;
    } else if t.settings.bounty_cents > 0 {
        // Fixed bounty: the winner collects their own head plus any
        // unclaimed heads (no-hunter busts, manual finishes), so the
        // displayed bounty pool always pays out in full instead of
        // the house silently keeping the last head. Surrendered heads
        // are in that unclaimed remainder only in `winner` mode; the
        // adjusted bounty_pool already excludes them otherwise.
        let unclaimed = bounty_pool as i128 - events_total;
        let total = bounty_won.entry(winner).or_default();
        *total = i64::try_from(*total as i128 + unclaimed)
            .map_err(|_| conflict("bounty total is too large"))?;
    }

    // Bounty conservation, asserted for every bounty type like the
    // prize pool above: what hunters collected, plus the winner's
    // settlement (own head, surrendered heads in `winner` mode, the
    // final mystery envelope, or the fixed-bounty unclaimed
    // remainder), must equal the adjusted bounty pool exactly.
    // Normal play maintains this invariant by construction; an
    // imported or hand-edited head/surrendered amount that breaks
    // it is refused here instead of inventing (or vanishing) money.
    let bounty_total: i128 = bounty_won.values().map(|v| *v as i128).sum();
    if bounty_total != bounty_pool as i128 {
        return Err(conflict(format!(
            "bounty payouts add up to {bounty_total} but the bounty pool is {bounty_pool}; \
             the recorded bounty heads or surrendered bounties do not reconcile, \
             refusing to invent money"
        )));
    }

    // All validation passed; write the locked results.
    for (player_id, place, deal_payout, _head) in &results {
        let place = place.ok_or_else(|| conflict("finish positions are incomplete"))?;
        let payout = payout_of(place, *deal_payout);
        let bounty = bounty_won.get(player_id).copied().unwrap_or(0);
        let points = money::points_for(&t.settings.points_formula, agg.entries(), place);
        conn.execute(
            "UPDATE results SET finish_position=?1, payout_cents=?2, bounty_cents=?3, \
             points=?4, alive=0 WHERE tournament_id=?5 AND player_id=?6",
            params![place, payout, bounty, points, t.id, player_id],
        )
        .map_err(|e| internal(e.into()))?;
    }
    conn.execute(
        "UPDATE tournaments SET status='finished', level_ends_at=NULL, \
         paused_remaining_secs=NULL, hand_for_hand=0, finished_at=?1 WHERE id=?2",
        params![db::now_secs(), t.id],
    )
    .map_err(|e| internal(e.into()))?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Chip counts + deal calculator (ICM / chip chop / even split)
// ---------------------------------------------------------------------------

pub async fn set_chip_counts(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    {
        let mut db = state.lock_db();
        let conn = db.transaction()?;
        let t = advance_and_reload(&conn, id, db::now_secs())?;
        ensure_playable(&t)?;
        let counts = body
            .get("counts")
            .and_then(|v| v.as_array())
            .ok_or_else(|| bad("counts array is required"))?;
        if counts.len() > limits::MAX_PLAYERS_PER_TOURNAMENT {
            return Err(bad("Too many chip counts"));
        }
        for entry in counts {
            let player_id = entry
                .get("player_id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| bad("player_id is required"))?;
            let chips = entry
                .get("chips")
                .and_then(|v| v.as_i64())
                .filter(|c| (0..=limits::MAX_CHIPS).contains(c))
                .ok_or_else(|| bad(format!("chips must be between 0 and {}", limits::MAX_CHIPS)))?;
            let updated = conn
                .execute(
                    "UPDATE results SET chip_count=?1 \
                     WHERE tournament_id=?2 AND player_id=?3 AND alive=1",
                    params![chips, id, player_id],
                )
                .map_err(|e| internal(e.into()))?;
            if updated == 0 {
                return Err(bad("chip counts are for players still in the tournament"));
            }
        }
        conn.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

/// Deal proposal for the players still in: ICM equity, chip chop and an
/// even split of the prizes for the places still in play. Bounties are
/// not part of the split.
fn deal_proposal(conn: &Connection, t: &db::Tournament) -> Result<Value, ApiError> {
    let players = state::player_rows(conn, t.id).map_err(internal)?;
    let alive: Vec<&state::Participant> = players.iter().filter(|p| p.alive).collect();
    if alive.len() < 2 {
        return Err(conflict("a deal needs at least two players still in"));
    }
    let missing: Vec<&str> = alive
        .iter()
        .filter(|p| p.chip_count <= 0)
        .map(|p| p.name.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(conflict(format!(
            "record chip counts first — missing: {}",
            missing.join(", ")
        )));
    }
    let stacks: Vec<i64> = alive.iter().map(|p| p.chip_count).collect();
    let agg = state::aggregates(conn, t.id).map_err(internal)?;
    let prize_pool = money::pools(
        agg.total_amount_cents,
        agg.entries(),
        money::Slices::of(&t.settings),
        agg.surrendered_bounty_cents,
        t.settings.options.surrender_bounty,
    )
    .prize;
    if prize_pool < 0 {
        return Err(conflict(
            "prize pool is negative: bounty + promo + house fee + event credit carve-outs exceed \
             the money collected",
        ));
    }
    let percents = money::payout_percents(
        &t.settings.payout_structure,
        agg.entries(),
        agg.unique_players,
    );
    let table = money::compute_payouts(prize_pool, &percents);
    // Places already paid out to busted players are gone; the remaining
    // players split the top `alive` prizes.
    let remaining: Vec<i64> = (0..alive.len())
        .map(|i| table.get(i).copied().unwrap_or(0))
        .collect();
    let remaining_pool: i64 = remaining.iter().fold(0i64, |a, c| a.saturating_add(*c));
    let icm = money::icm_equities(&stacks, &remaining).ok_or_else(|| {
        conflict("ICM is exact up to 12 players; record counts at the final table")
    })?;
    let total_chips: i64 = stacks.iter().fold(0i64, |a, c| a.saturating_add(*c));
    let chip_chop: Vec<f64> = stacks
        .iter()
        .map(|s| remaining_pool as f64 * *s as f64 / total_chips as f64)
        .collect();
    let even: Vec<f64> = vec![remaining_pool as f64 / alive.len() as f64; alive.len()];
    let icm_rounded = money::round_equities(&icm, remaining_pool);
    let chop_rounded = money::round_equities(&chip_chop, remaining_pool);
    let even_rounded = money::round_equities(&even, remaining_pool);
    let rows: Vec<Value> = alive
        .iter()
        .enumerate()
        .map(|(i, p)| {
            json!({
                "player_id": p.player_id,
                "name": p.name,
                "chips": stacks[i],
                "icm_cents": icm_rounded[i],
                "chip_chop_cents": chop_rounded[i],
                "even_cents": even_rounded[i],
            })
        })
        .collect();
    let mut proposal = json!({
        "remaining_pool_cents": remaining_pool,
        "remaining_payouts_cents": remaining,
        // Counted chips vs chips actually in play: a mismatch means the
        // counts are stale or mistyped, and applying needs an explicit
        // override (see apply_deal).
        "total_chips": total_chips,
        "chips_in_play": agg.total_chips,
        "chip_count_mismatch": total_chips != agg.total_chips,
        "players": rows,
        "bounties_excluded": t.settings.bounty_cents > 0,
        "can_apply": !t.settings.options.progressive && !t.settings.options.mystery,
    });
    use sha2::{Digest, Sha256};
    let bytes = serde_json::to_vec(&(t.id, &proposal)).map_err(|e| internal(e.into()))?;
    proposal["proposal_id"] = json!(crate::auth::hex(&Sha256::digest(bytes)));
    Ok(proposal)
}

pub async fn get_deal(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    Ok(Json(deal_proposal(&conn, &t)?))
}

/// Apply a deal: finish positions by chip count, payouts from the chosen
/// split, then finalize. Blocked for progressive/mystery bounties, where
/// unsettled heads/envelopes make a clean split impossible — use the
/// calculator as a guide and play it out or settle bounties by hand.
pub async fn apply_deal(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let method = body
        .get("method")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let key = match method.as_str() {
        "icm" => "icm_cents",
        "chip_chop" => "chip_chop_cents",
        "even" => "even_cents",
        _ => return Err(bad("method must be icm, chip_chop or even")),
    };
    {
        // One transaction for deal writes + finalize: any rejection
        // (duplicate positions, stale counts, conservation) rolls the
        // whole apply back instead of stranding deal payouts that a
        // later finalize would pay on top of the table.
        let mut db = state.lock_db();
        let tx = db.transaction()?;
        let t = advance_and_reload(&tx, id, db::now_secs())?;
        ensure_playable(&t)?;
        if t.settings.options.progressive || t.settings.options.mystery {
            return Err(conflict(
                "deals cannot be applied with progressive or mystery bounties; \
                 the calculator is a guide only",
            ));
        }
        let proposal = deal_proposal(&tx, &t)?;
        if body["proposal_id"] != proposal["proposal_id"] {
            return Err(conflict("Deal preview missing or changed. Recalculate and review the payouts before applying."));
        }
        if proposal["chip_count_mismatch"] == true
            && body.get("confirm_chip_mismatch").and_then(|v| v.as_bool()) != Some(true)
        {
            return Err(conflict(format!(
                "chip counts add up to {} but {} chips are in play; \
                 re-record the counts, or confirm the mismatch to apply anyway",
                proposal["total_chips"], proposal["chips_in_play"]
            )));
        }
        let mut rows: Vec<&Value> = proposal["players"]
            .as_array()
            .expect("deal_proposal builds a players array")
            .iter()
            .collect();
        rows.sort_by(|a, b| {
            b["chips"]
                .as_i64()
                .unwrap_or(0)
                .cmp(&a["chips"].as_i64().unwrap_or(0))
                .then_with(|| {
                    a["name"]
                        .as_str()
                        .unwrap_or("")
                        .cmp(b["name"].as_str().unwrap_or(""))
                })
        });
        // Validate before writing: players already out must hold places
        // below the deal places, or finalize would see duplicates/gaps.
        let alive_count = rows.len() as i64;
        let clash: i64 = tx.query_row(
            "SELECT COUNT(*) FROM results WHERE tournament_id=?1 AND alive=0 \
             AND (finish_position IS NULL OR finish_position<=?2)",
            params![id, alive_count],
            |r| r.get(0),
        )?;
        if clash > 0 {
            return Err(conflict(
                "duplicate finish positions; fix them before applying a deal",
            ));
        }
        for (i, row) in rows.iter().enumerate() {
            tx.execute(
                "UPDATE results SET finish_position=?1, deal_payout_cents=?2, alive=0, seat=0 \
                 WHERE tournament_id=?3 AND player_id=?4",
                params![
                    (i + 1) as i64,
                    row[key].as_i64().unwrap_or(0),
                    id,
                    row["player_id"].as_i64().unwrap_or(0)
                ],
            )
            .map_err(|e| internal(e.into()))?;
        }
        finalize_in_tx(&tx, &t)?;
        tx.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn generate_structure(Json(params): Json<structure::GenerateParams>) -> ApiResult {
    // Compute off the async workers, with a timeout, so even a
    // pathological parameter set cannot starve the clock engine.
    let generated = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::task::spawn_blocking(move || structure::generate(&params)),
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::REQUEST_TIMEOUT,
            "structure generation timed out".into(),
        )
    })?
    .map_err(|e| internal(e.into()))?
    .map_err(bad)?;
    Ok(Json(
        serde_json::to_value(generated).map_err(|e| internal(e.into()))?,
    ))
}

pub async fn plan_structure(Json(params): Json<structure::PlanParams>) -> ApiResult {
    // Same off-worker, timed-out compute as generate_structure.
    let planned = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        tokio::task::spawn_blocking(move || structure::plan(&params)),
    )
    .await
    .map_err(|_| {
        ApiError(
            StatusCode::REQUEST_TIMEOUT,
            "structure planning timed out".into(),
        )
    })?
    .map_err(|e| internal(e.into()))?
    .map_err(bad)?;
    Ok(Json(
        serde_json::to_value(planned).map_err(|e| internal(e.into()))?,
    ))
}

pub async fn finalize(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    {
        let conn = state.lock_db();
        let t = advance_and_reload(&conn, id, db::now_secs())?;
        ensure_playable(&t)?;
        finalize_tournament(&conn, &t)?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> AppState {
        AppState::builder()
            .db(db::open(":memory:").unwrap())
            .build()
    }

    async fn create(app: &AppState, body: Value) -> i64 {
        let Json(result) = create_tournament(State(app.clone()), Json(body))
            .await
            .unwrap();
        result["tournament"]["id"].as_i64().unwrap()
    }

    async fn control(app: &AppState, id: i64, action: &str) -> Value {
        clock_control(State(app.clone()), Path(id), Json(json!({"action":action})))
            .await
            .unwrap()
            .0
    }

    async fn register(app: &AppState, id: i64, name: &str) -> ApiResult {
        register_player(State(app.clone()), Path(id), Json(json!({"name":name}))).await
    }

    #[tokio::test]
    async fn one_off_structure_and_registration_across_break() {
        let app = app();
        let id = create(
            &app,
            json!({
                "profile_id":1, "buyin_cents":8500, "starting_stack":25001,
                "registration_until_level":1,
                "levels":[
                    {"small_blind":25,"big_blind":50,"ante":5,"duration_secs":780},
                    {"is_break":true,"duration_secs":300},
                    {"small_blind":50,"big_blind":100,"duration_secs":900}
                ]
            }),
        )
        .await;
        let start = control(&app, id, "start").await;
        assert_eq!(start["current_level"]["ante"], 5);
        assert_eq!(start["current_level"]["duration_secs"], 780);
        let pause = control(&app, id, "pause").await;
        assert_eq!(pause["registration_open"], true);
        let on_break = control(&app, id, "next_level").await;
        assert_eq!(on_break["seconds_remaining"], 300);
        let Json(result) = register(&app, id, "Late").await.unwrap();
        assert_eq!(result["total_chips"], 25001);
        assert_eq!(result["buyin_cents"], 8500);
        let closed = control(&app, id, "next_level").await;
        assert_eq!(closed["registration_open"], false);
        assert_eq!(closed["reentry_open"], true);
        assert_eq!(
            register(&app, id, "Too late").await.unwrap_err().0,
            StatusCode::CONFLICT
        );
        let conn = app.lock_db();
        assert_eq!(db::list_players(&conn, true).unwrap().len(), 1);
        let profile = db::get_profile(&conn, 1).unwrap().unwrap();
        assert_eq!(profile.settings.registration_until_level, 0);
        assert_eq!(profile.settings.buyin_cents, 10000);
        assert_eq!(profile.levels[0].duration_secs, 1080);
    }

    #[tokio::test]
    async fn cutoff_is_snapshotted_and_off_closes_at_start() {
        let app = app();
        let mut body = json!({"name":"Test","registration_until_level":-1,
            "levels":[{"big_blind":100,"duration_secs":1200}]});
        let pid = write_profile(&app.lock_db(), None, &body).unwrap();
        let id = create(&app, json!({"profile_id":pid})).await;
        body["registration_until_level"] = json!(0);
        write_profile(&app.lock_db(), Some(pid), &body).unwrap();
        let _ = register(&app, id, "Early").await.unwrap();
        assert_eq!(control(&app, id, "start").await["registration_open"], false);
        assert!(register(&app, id, "Late").await.is_err());
        let unlimited = create(&app, json!({"profile_id":pid})).await;
        assert_eq!(
            control(&app, unlimited, "start").await["registration_open"],
            true
        );
    }

    #[test]
    fn payout_and_points_configs_are_validated() {
        // A2: string percents were stored verbatim and rendered
        // unescaped on the public structure sheet (stored XSS).
        for bad_payout in [
            json!({"mode":"custom","percents":["<img src=x onerror=alert(1)>",50]}),
            json!({"mode":"custom","percents":[-50,-50]}),
            json!({"mode":"custom","percents":[0,0]}),
            json!({"mode":"custom","percents":[60,60]}),
            json!({"mode":"custom","percents":[]}),
            json!({"mode":"custom"}),
            json!({"mode":"winner-take-all"}),
            json!({"mode":"custom","percents":[50,50],"extra":1}),
            json!("custom"),
        ] {
            assert!(
                money::validate_payout_structure(&bad_payout).is_err(),
                "{bad_payout}"
            );
        }
        for good_payout in [
            json!({"mode":"auto"}),
            json!({"mode":"custom","percents":[50,30,20]}),
            json!({"mode":"custom","percents":[65,35]}),
            json!({"mode":"custom","percents":[100]}),
        ] {
            assert!(
                money::validate_payout_structure(&good_payout).is_ok(),
                "{good_payout}"
            );
        }
        for bad_points in [
            json!({"type":"sqrt","base":"<script>"}),
            json!({"type":"sqrt","base":1.5e308}),
            json!({"type":"linear","first":50,"decay":-5}),
            json!({"type":"table","points":[-100,50]}),
            json!({"type":"table"}),
            json!({"type":"exponential"}),
            json!({"type":"inverse","participation":-5}),
        ] {
            assert!(
                money::validate_points_formula(&bad_points).is_err(),
                "{bad_points}"
            );
        }
        for good_points in [
            json!({"type":"sqrt","base":10,"participation":1}),
            json!({"type":"inverse","participation":1}),
            json!({"type":"table","points":[100,70,50],"participation":1}),
            json!({"type":"linear","first":50,"decay":5,"participation":1}),
        ] {
            assert!(
                money::validate_points_formula(&good_points).is_ok(),
                "{good_points}"
            );
        }
        // And the validation is wired into the shared structure path
        // used by profiles, tournaments and imports.
        let body = json!({
            "levels":[{"big_blind":100,"duration_secs":1200}],
            "payout_structure":{"mode":"custom","percents":["<svg onload=alert(1)>"]}
        });
        assert!(tournament_structure(&body, Settings::default(), vec![]).is_err());
    }

    #[test]
    fn reject_invalid_structures() {
        for body in [
            json!({"levels":[{"duration_secs":300,"is_break":true}]}),
            json!({"levels":[{"duration_secs":0,"big_blind":100}]}),
            json!({"levels":[{"duration_secs":60,"big_blind":100,"small_blind":200}]}),
            json!({"levels":[{"duration_secs":60,"big_blind":100}],"registration_until_level":2}),
        ] {
            assert!(tournament_structure(&body, Settings::default(), vec![]).is_err());
        }
    }

    async fn desk(app: &AppState, id: i64, body: Value) -> ApiResult {
        desk_action(State(app.clone()), Path(id), Json(body)).await
    }

    async fn bust(app: &AppState, id: i64, victim: i64, hunter: i64) -> Value {
        bust_player(
            State(app.clone()),
            Path(id),
            Json(json!({"player_id":victim,"eliminated_by_player_id":hunter})),
        )
        .await
        .unwrap()
        .0
    }

    #[tokio::test]
    async fn mystery_undo_and_reentry_settle_every_envelope_once() {
        let app = app();
        let id = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2500,"options":{
                "mystery":true,"mystery_prizes_cents":[1000,1000,2000,6000]
            }}),
        )
        .await;
        for name in ["A", "B", "C", "D"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        assert!(
            bust_player(State(app.clone()), Path(id), Json(json!({"player_id":4})))
                .await
                .is_err()
        );
        let first = bust(&app, id, 4, 1).await;
        assert_eq!(
            first["mystery"]["last"]["amount_cents"],
            first["players"][0]["bounty_cents"]
        );
        let Json(undo) = undo_bust(State(app.clone()), Path(id)).await.unwrap();
        assert_eq!(
            undo["mystery"]["remaining"],
            json!({"1000":2,"2000":1,"6000":1})
        );
        assert!(undo["mystery"]["last"].is_null());
        bust(&app, id, 4, 1).await;
        let _ = add_entry_endpoint(
            State(app.clone()),
            Path(id),
            Json(json!({"player_id":4,"kind":"reentry"})),
        )
        .await
        .unwrap();
        bust(&app, id, 4, 3).await;
        bust(&app, id, 3, 2).await;
        let heads_up = bust(&app, id, 2, 1).await;
        let mut prizes: Vec<_> = state::mystery_draws(&app.lock_db(), id)
            .unwrap()
            .into_iter()
            .map(|(_, amount)| amount)
            .collect();
        let last = heads_up["mystery"]["remaining"]
            .as_object()
            .unwrap()
            .keys()
            .next()
            .unwrap()
            .parse::<i64>()
            .unwrap();
        prizes.push(last);
        prizes.sort();
        assert_eq!(prizes, [1000, 1000, 2000, 2500, 6000]);
        let end = control(&app, id, "finish").await;
        assert_eq!(end["mystery"]["remaining"], json!({}));
        assert_eq!(
            end["players"][0]["bounty_cents"],
            heads_up["players"][0]["bounty_cents"].as_i64().unwrap() + last
        );
        assert_eq!(
            end["players"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p["bounty_cents"].as_i64().unwrap())
                .sum::<i64>(),
            12500
        );
    }

    #[tokio::test]
    async fn progressive_cash_carry_undo_and_reentry_conserve_cents() {
        let app = app();
        let id = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2501,"options":{"progressive":true}}),
        )
        .await;
        for name in ["A", "B", "C"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        let first = bust(&app, id, 3, 2).await;
        assert_eq!(first["players"][1]["head_cents"], 3752);
        assert_eq!(first["players"][1]["bounty_cents"], 1250);
        let Json(undo) = undo_bust(State(app.clone()), Path(id)).await.unwrap();
        assert_eq!(undo["players"][1]["head_cents"], 2501);
        assert_eq!(undo["players"][1]["bounty_cents"], 0);
        bust(&app, id, 3, 2).await;
        bust(&app, id, 2, 1).await;
        let Json(back) = add_entry_endpoint(
            State(app.clone()),
            Path(id),
            Json(json!({"player_id":2,"kind":"reentry"})),
        )
        .await
        .unwrap();
        assert_eq!(back["players"][1]["head_cents"], 2501);
        assert!(undo_bust(State(app.clone()), Path(id)).await.is_err());
        let _ = register(&app, id, "D").await.unwrap();
        bust(&app, id, 4, 2).await;
        bust(&app, id, 2, 1).await;
        let end = control(&app, id, "finish").await;
        let players = end["players"].as_array().unwrap();
        assert_eq!(players[0]["name"], "A");
        assert_eq!(players[1]["bounty_cents"], 2500);
        assert_eq!(
            players
                .iter()
                .map(|p| p["bounty_cents"].as_i64().unwrap())
                .sum::<i64>(),
            5 * 2501
        );
    }

    #[tokio::test]
    async fn christmas_surrender_reentry_resets_bounty_and_pools() {
        let app = app();
        let christmas = {
            let conn = app.lock_db();
            db::list_profiles(&conn)
                .unwrap()
                .into_iter()
                .find(|p| p.name == "Christmas Progressive Bounty")
                .expect("christmas seed profile")
                .id
        };
        let id = create(&app, json!({"profile_id": christmas})).await;
        for name in ["A", "B", "C"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // B busts C: B's head grows from $24 to $36.
        let after_bust = bust(&app, id, 3, 2).await;
        assert_eq!(after_bust["players"][1]["head_cents"], 3600);
        assert_eq!(after_bust["prize_pool_cents"], 3 * 3700);
        assert_eq!(after_bust["promo_pool_cents"], 3 * 3900);
        // B surrenders the grown stack/bounty and re-enters fresh.
        let Json(after) = add_entry_endpoint(
            State(app.clone()),
            Path(id),
            Json(json!({"player_id":2,"kind":"surrender"})),
        )
        .await
        .unwrap();
        assert_eq!(after["players"][1]["head_cents"], 2400);
        assert_eq!(after["players"][1]["alive"], true);
        assert_eq!(after["players"][1]["surrenders"], 1);
        assert_eq!(after["players"][1]["spent_cents"], 20000);
        assert_eq!(after["total_entries"], 4);
        assert_eq!(after["surrenders"], 1);
        // Each entry funds $37 prize + $39 promos; chips unchanged
        // (fresh 25k replaces an assumed 25k surrendered stack). The
        // seeded profile defaults to prize_pool disposition, so B's
        // grown $36 head moves from the bounty pool to the prize pool.
        assert_eq!(after["surrendered_bounty_cents"], 3600);
        assert_eq!(after["prize_pool_cents"], 4 * 3700 + 3600);
        assert_eq!(after["bounty_pool_cents"], 4 * 2400 - 3600);
        assert_eq!(after["promo_pool_cents"], 4 * 3900);
        assert_eq!(after["total_chips"], 3 * 25000);
        // Busted players cannot surrender.
        assert!(add_entry_endpoint(
            State(app.clone()),
            Path(id),
            Json(json!({"player_id":3,"kind":"surrender"})),
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn surrender_bounty_disposition_modes_conserve_money() {
        // Every mode x fixed/progressive: live pools reflect the
        // disposition immediately and finalize pays out exactly the
        // displayed pools.
        for mode in ["prize_pool", "winner", "removed"] {
            for progressive in [false, true] {
                let app = app();
                let id = create(
                    &app,
                    json!({"profile_id":1,"buyin_cents":10000,"bounty_cents":2500,
                           "promo_cents":0,"reentry_enabled":true,
                           "reentry_cost_cents":10000,"reentry_chips":25000,
                           "options":{"progressive":progressive,
                                      "surrender_bounty":mode}}),
                )
                .await;
                for name in ["A", "B", "C"] {
                    let _ = register(&app, id, name).await.unwrap();
                }
                // B busts C, then surrenders. Progressive: B's head has
                // grown to 3750; fixed: the standard 2500 head.
                bust(&app, id, 3, 2).await;
                let Json(after) = add_entry_endpoint(
                    State(app.clone()),
                    Path(id),
                    Json(json!({"player_id":2,"kind":"surrender"})),
                )
                .await
                .unwrap();
                let surrendered = if progressive { 3750 } else { 2500 };
                // 4 entries x $100: base prize 30000, base bounty 10000.
                let prize = 30000 + if mode == "prize_pool" { surrendered } else { 0 };
                let bounty = 10000 - if mode == "winner" { 0 } else { surrendered };
                assert_eq!(
                    after["surrendered_bounty_cents"], surrendered,
                    "{mode} prog={progressive}"
                );
                assert_eq!(
                    after["prize_pool_cents"], prize,
                    "{mode} prog={progressive}"
                );
                assert_eq!(
                    after["bounty_pool_cents"], bounty,
                    "{mode} prog={progressive}"
                );
                assert_eq!(after["options"]["surrender_bounty"], mode);
                // A busts B and wins.
                bust(&app, id, 2, 1).await;
                let done = finalize(State(app.clone()), Path(id)).await.unwrap().0;
                let sum = |field: &str| {
                    done["players"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|p| p[field].as_i64().unwrap())
                        .sum::<i64>()
                };
                assert_eq!(sum("payout_cents"), prize, "{mode} prog={progressive}");
                assert_eq!(sum("bounty_cents"), bounty, "{mode} prog={progressive}");
            }
        }
        // Invalid disposition values are rejected at the API boundary.
        let body = json!({"levels":[{"big_blind":100,"duration_secs":1200}],
            "options":{"surrender_bounty":"house"}});
        assert!(tournament_structure(&body, Settings::default(), vec![]).is_err());
    }

    #[tokio::test]
    async fn finalize_refuses_unreconciled_progressive_bounty() {
        // Regression (M1): progressive finalize paid the winner's
        // recorded head plus surrendered heads with no equality
        // against the bounty pool, so an imported/hand-edited head
        // invented money (100,002,400c paid from a 7,200c pool in
        // the audit). Every surrender mode must now refuse, leave
        // the tournament unfinished, and finalize cleanly once the
        // recorded amounts reconcile again.
        for mode in ["prize_pool", "winner", "removed"] {
            let app = app();
            let id = create(
                &app,
                json!({"profile_id":1,"buyin_cents":10000,"bounty_cents":2500,
                       "promo_cents":0,"reentry_enabled":true,
                       "reentry_cost_cents":10000,"reentry_chips":25000,
                       "options":{"progressive":true,"surrender_bounty":mode}}),
            )
            .await;
            for name in ["A", "B", "C"] {
                let _ = register(&app, id, name).await.unwrap();
            }
            bust(&app, id, 3, 2).await;
            let _ = add_entry_endpoint(
                State(app.clone()),
                Path(id),
                Json(json!({"player_id":2,"kind":"surrender"})),
            )
            .await
            .unwrap();
            bust(&app, id, 2, 1).await;

            // Tampered winner head (the audit's crafted import).
            {
                let conn = app.lock_db();
                conn.execute(
                    "UPDATE results SET head_cents=100000000 \
                     WHERE tournament_id=?1 AND player_id=1",
                    [id],
                )
                .unwrap();
            }
            let err = finalize(State(app.clone()), Path(id)).await.unwrap_err();
            assert_eq!(err.0, StatusCode::CONFLICT, "{mode}");
            assert!(err.1.contains("bounty pool"), "{mode}: {}", err.1);
            {
                let conn = app.lock_db();
                let t = db::get_tournament(&conn, id).unwrap().unwrap();
                assert_ne!(t.status, "finished", "{mode}: refused finalize wrote state");
                // Restore the true head: A busted B's fresh 2500 head,
                // collecting 1250 cash and carrying 1250 onto 2500.
                conn.execute(
                    "UPDATE results SET head_cents=3750 \
                     WHERE tournament_id=?1 AND player_id=1",
                    [id],
                )
                .unwrap();
                // Tampered surrendered amount.
                conn.execute(
                    "UPDATE entries SET surrendered_bounty_cents=\
                     surrendered_bounty_cents+1000 \
                     WHERE tournament_id=?1 AND kind='surrender'",
                    [id],
                )
                .unwrap();
            }
            let err = finalize(State(app.clone()), Path(id)).await.unwrap_err();
            assert_eq!(err.0, StatusCode::CONFLICT, "{mode} surrendered");
            {
                let conn = app.lock_db();
                conn.execute(
                    "UPDATE entries SET surrendered_bounty_cents=\
                     surrendered_bounty_cents-1000 \
                     WHERE tournament_id=?1 AND kind='surrender'",
                    [id],
                )
                .unwrap();
            }
            // Reconciled again: finalize pays exactly the pools.
            let done = finalize(State(app.clone()), Path(id)).await.unwrap().0;
            let sum = |field: &str| {
                done["players"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| p[field].as_i64().unwrap())
                    .sum::<i64>()
            };
            assert_eq!(sum("payout_cents"), done["prize_pool_cents"], "{mode}");
            assert_eq!(sum("bounty_cents"), done["bounty_pool_cents"], "{mode}");
        }
    }

    #[test]
    fn database_busy_is_a_retryable_conflict_not_a_500() {
        // M3: a clock write that waits out busy_timeout behind a
        // large import apply must surface as retryable, not as a
        // raw "database is locked" internal error.
        let dir = std::env::temp_dir().join(format!(
            "poker-clock-busy-{}-{}",
            std::process::id(),
            db::now_secs()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("busy.db").to_string_lossy().into_owned();
        let holder = db::open(&path).unwrap();
        holder.execute_batch("BEGIN IMMEDIATE").unwrap();
        let writer = Connection::open(&path).unwrap();
        writer.execute_batch("PRAGMA busy_timeout = 0").unwrap();
        let err = writer
            .execute("INSERT INTO players (name, created_at) VALUES ('X', 0)", [])
            .unwrap_err();
        let api_err = internal(err.into());
        assert_eq!(api_err.0, StatusCode::CONFLICT);
        assert!(api_err.1.contains("try again"), "{}", api_err.1);
        holder.execute_batch("ROLLBACK").unwrap();
        drop(writer);
        drop(holder);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn csv_exports_results_and_standings() {
        assert_eq!(csv_field("plain"), "plain");
        assert_eq!(csv_field("Doe, Jane"), "\"Doe, Jane\"");
        assert_eq!(csv_field("say \"hi\""), "\"say \"\"hi\"\"\"");
        // A4: formula injection — names that a spreadsheet would
        // evaluate are forced to text with a leading single quote.
        assert_eq!(csv_field("=2+5+cmd|calc"), "'=2+5+cmd|calc");
        assert_eq!(csv_field("@SUM(1+1)"), "'@SUM(1+1)");
        assert_eq!(csv_field("+2+2"), "'+2+2");
        assert_eq!(csv_field("-2+2"), "'-2+2");
        assert_eq!(csv_field("|calc"), "'|calc");
        assert_eq!(csv_field("%2+2"), "'%2+2");
        assert_eq!(csv_field("  =2+2"), "'  =2+2");
        assert_eq!(csv_field("\t=2+2"), "'\t=2+2");
        assert_eq!(csv_money(12345), "123.45");
        assert_eq!(csv_money(-500), "-5.00");
        assert_eq!(csv_money(0), "0.00");

        let app = app();
        let Json(season) = create_season(State(app.clone()), Json(json!({"name":"Winter"})))
            .await
            .unwrap();
        let season_id = season["season"]["id"].as_i64().unwrap();
        let id = create(
            &app,
            json!({"profile_id":1, "season_id":season_id, "name":"Friday, Night"}),
        )
        .await;
        for name in ["Doe, Jane", "Bob"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        bust(&app, id, 2, 1).await;
        control(&app, id, "finish").await;

        let conn = app.lock_db();
        let results = results_csv(&conn, id).unwrap().unwrap();
        let lines: Vec<&str> = results.lines().collect();
        assert_eq!(
            lines[0],
            "finish,player,entries,spent,prize,bounties_won,bounty_amount,points,net"
        );
        // Winner first; comma in the name is quoted. $190 prize pool
        // (2 x $95 after the $5 promo) split 65/35 by the auto table.
        assert!(
            lines[1].starts_with("1,\"Doe, Jane\",1,100.00,123.00,"),
            "{}",
            lines[1]
        );
        assert!(lines[1].ends_with(",23.00"), "{}", lines[1]);
        assert!(
            lines[2].starts_with("2,Bob,1,100.00,67.00,"),
            "{}",
            lines[2]
        );
        assert!(lines[2].ends_with(",-33.00"), "{}", lines[2]);

        let standings = standings_csv(&conn, season_id).unwrap().unwrap();
        let lines: Vec<&str> = standings.lines().collect();
        assert_eq!(
            lines[0],
            "rank,player,points,events,wins,top3,cashes,spent,won,net"
        );
        assert!(lines[1].starts_with("1,\"Doe, Jane\","), "{}", lines[1]);
        assert!(
            lines[1].contains(",1,1,1,1,100.00,123.00,23.00"),
            "{}",
            lines[1]
        );
        assert!(results_csv(&conn, 9999).unwrap().is_none());
        assert!(standings_csv(&conn, 9999).unwrap().is_none());
    }

    #[tokio::test]
    async fn player_stats_and_season_links_respect_module_switches() {
        // Regressions (Dec 21 audit M5/M6): retained tournament
        // history leaked through player stats with tournaments
        // off (points with seasons off), and season links could
        // still be minted with seasons off via create/duplicate.
        let app = app();
        let Json(season) = create_season(State(app.clone()), Json(json!({"name":"Winter"})))
            .await
            .unwrap();
        let season_id = season["season"]["id"].as_i64().unwrap();
        let id = create(
            &app,
            json!({"profile_id":1, "season_id":season_id, "name":"Friday"}),
        )
        .await;
        for name in ["Ann", "Bob"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        bust(&app, id, 2, 1).await;
        control(&app, id, "finish").await;

        let stats = |state: AppState| async move {
            player_stats(
                State(state),
                tower_sessions::Session::new(
                    None,
                    std::sync::Arc::new(tower_sessions::MemoryStore::default()),
                    None,
                ),
                Path(1),
            )
            .await
            .unwrap()
            .0
        };

        // Baseline: history, points and the season link served.
        let full = stats(app.clone()).await;
        assert_eq!(full["summary"]["events"], 1);
        assert!(full["summary"]["points"].as_f64().unwrap() > 0.0);
        assert_eq!(full["history"][0]["season_id"], season_id);

        // Seasons off: history/money stay, points zero out and
        // the season link is not served.
        let mut no_seasons = app.clone();
        no_seasons.modules.seasons = false;
        let gated = stats(no_seasons.clone()).await;
        assert_eq!(gated["summary"]["events"], 1);
        assert_eq!(gated["summary"]["points"], 0.0);
        assert!(gated["summary"]["won_cents"].as_i64().unwrap() > 0);
        assert_eq!(gated["history"][0]["points"], 0.0);
        assert!(gated["history"][0]["season_id"].is_null());

        // Tournaments off: no tournament history or summary at
        // all (the roster record itself is core and stays).
        let mut no_tournaments = app.clone();
        no_tournaments.modules.tournaments = false;
        let gated = stats(no_tournaments).await;
        assert_eq!(gated["player"]["name"], "Ann");
        assert!(gated["history"].as_array().unwrap().is_empty());
        for key in [
            "events",
            "wins",
            "cashes",
            "spent_cents",
            "won_cents",
            "net_cents",
            "bounties_won",
        ] {
            assert_eq!(gated["summary"][key], 0, "{key} with tournaments off");
        }
        assert_eq!(gated["summary"]["points"], 0.0);

        // Season-link side doors with seasons off: create is a
        // plain 404, duplicate still works but drops the link.
        let err = create_tournament(
            State(no_seasons.clone()),
            Json(json!({"profile_id":1, "season_id":season_id})),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, StatusCode::NOT_FOUND);
        let Json(copy) = duplicate_tournament(State(no_seasons.clone()), Path(id))
            .await
            .unwrap();
        assert!(
            copy["tournament"]["season_id"].is_null(),
            "duplicate must not mint a season link with seasons off: {copy}"
        );
        // Clearing/omitting the link still creates fine.
        let _ = create(&no_seasons, json!({"profile_id":1, "season_id":null})).await;
    }

    #[tokio::test]
    async fn chip_counts_icm_deal_and_apply() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        for name in ["A", "B", "C", "D"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // Deal without counts names the missing players.
        assert!(get_deal(State(app.clone()), Path(id)).await.is_err());
        let Json(state) = set_chip_counts(
            State(app.clone()),
            Path(id),
            Json(json!({"counts":[
                {"player_id":1,"chips":40000},
                {"player_id":2,"chips":30000},
                {"player_id":3,"chips":20000},
                {"player_id":4,"chips":10000}
            ]})),
        )
        .await
        .unwrap();
        assert_eq!(state["counted_chips"], 100000);
        assert_eq!(state["counted_players"], 4);
        let Json(deal) = get_deal(State(app.clone()), Path(id)).await.unwrap();
        // 4 x $95 prize pool; auto table pays 2 places 65/35 here, but
        // the remaining split covers the top 4 prizes (two are $0).
        let pool = deal["remaining_pool_cents"].as_i64().unwrap();
        assert_eq!(pool, 4 * 9500);
        let sum = |key: &str| {
            deal["players"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| p[key].as_i64().unwrap())
                .sum::<i64>()
        };
        assert_eq!(sum("icm_cents"), pool);
        assert_eq!(sum("chip_chop_cents"), pool);
        assert_eq!(sum("even_cents"), pool);
        // Chip leader: ICM < chip chop (payouts flatten), even < ICM.
        let a = &deal["players"][0];
        assert!(a["icm_cents"].as_i64().unwrap() < a["chip_chop_cents"].as_i64().unwrap());
        assert!(a["even_cents"].as_i64().unwrap() < a["icm_cents"].as_i64().unwrap());
        assert_eq!(deal["can_apply"], true);
        // Apply ICM: positions by chips, payouts from the deal.
        let Json(done) = apply_deal(
            State(app.clone()),
            Path(id),
            Json(json!({"method":"icm","proposal_id":deal["proposal_id"]})),
        )
        .await
        .unwrap();
        assert_eq!(done["status"], "finished");
        let players = done["players"].as_array().unwrap();
        assert_eq!(players[0]["name"], "A");
        assert_eq!(players[0]["finish_position"], 1);
        assert_eq!(players[0]["payout_cents"], a["icm_cents"]);
        assert_eq!(
            players
                .iter()
                .map(|p| p["payout_cents"].as_i64().unwrap())
                .sum::<i64>(),
            pool
        );

        // Progressive bounties: calculator works, apply is refused.
        let pko = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2500,"options":{"progressive":true}}),
        )
        .await;
        for name in ["E", "F"] {
            let _ = register(&app, pko, name).await.unwrap();
        }
        let _ = set_chip_counts(
            State(app.clone()),
            Path(pko),
            Json(json!({"counts":[
                {"player_id":5,"chips":30000},
                {"player_id":6,"chips":20000}
            ]})),
        )
        .await
        .unwrap();
        let Json(deal) = get_deal(State(app.clone()), Path(pko)).await.unwrap();
        assert_eq!(deal["can_apply"], false);
        assert_eq!(deal["bounties_excluded"], true);
        assert!(
            apply_deal(State(app.clone()), Path(pko), Json(json!({"method":"icm"})),)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn logo_upload_serve_remove_and_rejection() {
        let app = app();
        let png = axum::body::Bytes::from_static(&[
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0,
        ]);
        // Nothing set yet.
        let response = branding::serve_logo(State(app.clone()), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        // Non-images are rejected by content, whatever they claim to be.
        assert!(branding::upload_logo(
            State(app.clone()),
            axum::body::Bytes::from_static(b"#!/bin/sh\necho pwned"),
        )
        .await
        .is_err());
        // Oversize is rejected with a clear error.
        let big = axum::body::Bytes::from(vec![0u8; branding::MAX_LOGO_BYTES + 1]);
        assert!(branding::upload_logo(State(app.clone()), big)
            .await
            .is_err());
        let Json(uploaded) = branding::upload_logo(State(app.clone()), png.clone())
            .await
            .unwrap();
        assert_eq!(uploaded["content_type"], "image/png");
        let response = branding::serve_logo(State(app.clone()), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "image/png");
        let etag = response.headers()[header::ETAG]
            .to_str()
            .unwrap()
            .to_string();
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, etag.parse().unwrap());
        let response = branding::serve_logo(State(app.clone()), headers).await;
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        // Replace with SVG, then remove.
        let Json(replaced) = branding::upload_logo(
            State(app.clone()),
            axum::body::Bytes::from_static(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        )
        .await
        .unwrap();
        assert_eq!(replaced["content_type"], "image/svg+xml");
        let Json(_) = branding::remove_logo(State(app.clone())).await.unwrap();
        let response = branding::serve_logo(State(app.clone()), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn sound_upload_serve_assign_and_delete_unassigns() {
        let app = app();
        let mp3 = axum::body::Bytes::from(sounds::tests::mp3());
        let upload = |name: &str, body: axum::body::Bytes| {
            sounds::upload(
                State(app.clone()),
                Query(sounds::UploadQuery {
                    name: Some(name.to_string()),
                }),
                body,
            )
        };
        // Non-audio and oversize are rejected by content/size.
        assert!(upload(
            "Script",
            axum::body::Bytes::from_static(b"#!/bin/sh\necho pwned")
        )
        .await
        .is_err());
        let big = axum::body::Bytes::from(vec![0u8; sounds::MAX_SOUND_BYTES + 1]);
        assert!(upload("Big", big).await.is_err());
        assert!(upload("  ", mp3.clone()).await.is_err());

        let Json(uploaded) = upload("Air horn", mp3.clone()).await.unwrap();
        let sound_id = uploaded["sound"]["id"].as_i64().unwrap();
        assert_eq!(uploaded["sound"]["content_type"], "audio/mpeg");
        // Duplicate names (case-insensitive) are refused.
        assert!(upload("air horn", mp3.clone()).await.is_err());
        let Json(list) = sounds::list(State(app.clone())).await.unwrap();
        assert_eq!(list["sounds"].as_array().unwrap().len(), 1);
        assert_eq!(list["sounds"][0]["name"], "Air horn");

        // Serving: content type, ETag revalidation, byte ranges.
        let response = sounds::serve(State(app.clone()), Path(sound_id), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CONTENT_TYPE], "audio/mpeg");
        assert_eq!(response.headers()[header::ACCEPT_RANGES], "bytes");
        let etag = response.headers()[header::ETAG]
            .to_str()
            .unwrap()
            .to_string();
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, etag.parse().unwrap());
        let response = sounds::serve(State(app.clone()), Path(sound_id), headers).await;
        assert_eq!(response.status(), StatusCode::NOT_MODIFIED);
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=10-19".parse().unwrap());
        let response = sounds::serve(State(app.clone()), Path(sound_id), headers).await;
        assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            response.headers()[header::CONTENT_RANGE],
            format!("bytes 10-19/{}", mp3.len())
        );
        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        assert_eq!(&body[..], &mp3[10..20]);
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, "bytes=999999-".parse().unwrap());
        let response = sounds::serve(State(app.clone()), Path(sound_id), headers).await;
        assert_eq!(response.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        let response = sounds::serve(State(app.clone()), Path(9999), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        // Assign to events on a tournament; partial overlays inherit
        // the rest, explicit null clears, unknown IDs are rejected.
        let id = create(
            &app,
            json!({"profile_id":1, "options":{
                "sounds":{"level_change":sound_id, "winner":sound_id},
                "sound_voice_mode":"sound_only"}}),
        )
        .await;
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["options"]["sounds"]["level_change"], sound_id);
        assert_eq!(state["options"]["sounds"]["winner"], sound_id);
        assert_eq!(state["options"]["sounds"]["bubble"], Value::Null);
        // Legacy global setting migrated to per-event modes.
        assert_eq!(state["options"]["sound_modes"]["level_change"], "custom");
        assert_eq!(state["options"]["sound_modes"]["winner"], "custom");
        assert_eq!(state["options"]["sound_modes"]["bubble"], "tone_voice");
        assert!(state["options"].get("sound_voice_mode").is_none());
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1, "options":{"sounds":{"bubble":9999}}})),
        )
        .await
        .is_err());
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1, "options":{"sounds":{"nope":sound_id}}})),
        )
        .await
        .is_err());

        // Deleting unassigns everywhere and the file stops serving.
        let Json(deleted) = sounds::delete(State(app.clone()), Path(sound_id))
            .await
            .unwrap();
        assert_eq!(deleted["unassigned"], 2);
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["options"]["sounds"]["level_change"], Value::Null);
        assert_eq!(state["options"]["sounds"]["winner"], Value::Null);
        // Custom modes fall back to tone when their sound is deleted.
        assert_eq!(state["options"]["sound_modes"]["level_change"], "tone");
        assert_eq!(state["options"]["sound_modes"]["winner"], "tone");
        let response = sounds::serve(State(app.clone()), Path(sound_id), HeaderMap::new()).await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert!(sounds::delete(State(app.clone()), Path(sound_id))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn sound_assignments_inherit_from_profile_and_partial_overlay() {
        let app = app();
        let Json(uploaded) = sounds::upload(
            State(app.clone()),
            Query(sounds::UploadQuery {
                name: Some("Chime".into()),
            }),
            axum::body::Bytes::from(sounds::tests::mp3()),
        )
        .await
        .unwrap();
        let sound_id = uploaded["sound"]["id"].as_i64().unwrap();
        // Profile carries the assignment; tournaments snapshot it.
        let Json(profile) = create_profile(
            State(app.clone()),
            Json(json!({"name":"Sounds","levels":[
                {"small_blind":50,"big_blind":100,"duration_secs":1200}],
                "options":{"sounds":{"break_start":sound_id}}})),
        )
        .await
        .unwrap();
        let profile_id = profile["profile"]["id"].as_i64().unwrap();
        let id = create(&app, json!({"profile_id":profile_id})).await;
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["options"]["sounds"]["break_start"], sound_id);
        // Assigning without modes defaults that event to custom+voice.
        assert_eq!(
            state["options"]["sound_modes"]["break_start"],
            "custom_voice"
        );
        // A partial options overlay keeps inherited assignments;
        // an explicit null clears just that event.
        let id = create(
            &app,
            json!({"profile_id":profile_id, "options":{"voice_announcements":true}}),
        )
        .await;
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["options"]["sounds"]["break_start"], sound_id);
        let id = create(
            &app,
            json!({"profile_id":profile_id, "options":{"sounds":{"break_start":null}}}),
        )
        .await;
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["options"]["sounds"]["break_start"], Value::Null);
        // Clearing the assignment falls back to tone+voice.
        assert_eq!(state["options"]["sound_modes"]["break_start"], "tone_voice");
    }

    #[tokio::test]
    async fn sound_modes_validate_and_inherit_per_event() {
        let app = app();
        let Json(uploaded) = sounds::upload(
            State(app.clone()),
            Query(sounds::UploadQuery {
                name: Some("Horn".into()),
            }),
            axum::body::Bytes::from(sounds::tests::mp3()),
        )
        .await
        .unwrap();
        let sound_id = uploaded["sound"]["id"].as_i64().unwrap();
        // Custom modes require an assigned, existing sound.
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1, "options":{
                "sound_modes":{"winner":"custom"}}})),
        )
        .await
        .is_err());
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1, "options":{
                "sounds":{"winner":9999},
                "sound_modes":{"winner":"custom_voice"}}})),
        )
        .await
        .is_err());
        // Unknown mode/event rejected by serde.
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1, "options":{
                "sound_modes":{"winner":"airhorn"}}})),
        )
        .await
        .is_err());
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1, "options":{
                "sound_modes":{"nope":"tone"}}})),
        )
        .await
        .is_err());

        // Profile modes snapshot into tournaments; a partial mode
        // overlay changes one event and inherits the rest. Switching
        // away from custom keeps the assignment stored.
        let Json(profile) = create_profile(
            State(app.clone()),
            Json(json!({"name":"Modes","levels":[
                {"small_blind":50,"big_blind":100,"duration_secs":1200}],
                "options":{
                    "sounds":{"winner":sound_id},
                    "sound_modes":{"winner":"custom","bubble":"voice","heads_up":"off"}}})),
        )
        .await
        .unwrap();
        let profile_id = profile["profile"]["id"].as_i64().unwrap();
        let id = create(
            &app,
            json!({"profile_id":profile_id, "options":{
                "sound_modes":{"winner":"tone"}}}),
        )
        .await;
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["options"]["sound_modes"]["winner"], "tone");
        assert_eq!(state["options"]["sound_modes"]["bubble"], "voice");
        assert_eq!(state["options"]["sound_modes"]["heads_up"], "off");
        assert_eq!(
            state["options"]["sound_modes"]["level_change"],
            "tone_voice"
        );
        assert_eq!(state["options"]["sounds"]["winner"], sound_id);
    }

    #[tokio::test]
    async fn duplicate_tournament_and_profile_copy_snapshot_only() {
        let app = app();
        let Json(uploaded) = sounds::upload(
            State(app.clone()),
            Query(sounds::UploadQuery {
                name: Some("Horn".into()),
            }),
            axum::body::Bytes::from(sounds::tests::mp3()),
        )
        .await
        .unwrap();
        let sound_id = uploaded["sound"]["id"].as_i64().unwrap();
        let Json(profile) = create_profile(
            State(app.clone()),
            Json(json!({"name":"Copy me","levels":[
                {"small_blind":50,"big_blind":100,"duration_secs":1200},
                {"small_blind":0,"big_blind":0,"duration_secs":600,"is_break":true}],
                "options":{
                    "sounds":{"winner":sound_id},
                    "sound_modes":{"winner":"custom","bubble":"voice"}}})),
        )
        .await
        .unwrap();
        let profile_id = profile["profile"]["id"].as_i64().unwrap();

        // Profile copy: same settings/levels/options, suffixed name.
        let Json(copied) = duplicate_profile(State(app.clone()), Path(profile_id))
            .await
            .unwrap();
        assert_eq!(copied["profile"]["name"], "Copy me (copy)");
        assert_ne!(copied["profile"]["id"], profile_id);
        assert_eq!(copied["profile"]["levels"], profile["profile"]["levels"]);
        assert_eq!(copied["profile"]["options"], profile["profile"]["options"]);

        // Tournament with entries/results, then copy it.
        let id = create(
            &app,
            json!({"profile_id":profile_id, "name":"Friday game",
                   "scheduled_at":"2026-12-19"}),
        )
        .await;
        let _ = register(&app, id, "Ann").await.unwrap();
        let _ = register(&app, id, "Ben").await.unwrap();
        let Json(copied) = duplicate_tournament(State(app.clone()), Path(id))
            .await
            .unwrap();
        let copy_id = copied["tournament"]["id"].as_i64().unwrap();
        assert_ne!(copy_id, id);
        assert_eq!(copied["tournament"]["name"], "Friday game (copy)");
        assert_eq!(copied["tournament"]["status"], "scheduled");
        assert_eq!(copied["tournament"]["profile_id"], profile_id);
        assert_eq!(copied["tournament"]["scheduled_at"], "2026-12-19");
        assert_eq!(
            copied["tournament"]["options"],
            profile["profile"]["options"]
        );
        let state = get_state(State(app.clone()), Path(copy_id))
            .await
            .unwrap()
            .0;
        assert_eq!(state["players"].as_array().unwrap().len(), 0);
        assert_eq!(state["total_entries"], 0);
        assert_eq!(state["players_remaining"], 0);
        assert_eq!(state["options"]["sounds"]["winner"], sound_id);
        assert_eq!(state["options"]["sound_modes"]["winner"], "custom");
        assert_eq!(state["options"]["sound_modes"]["bubble"], "voice");
        // Structure copied too (play level + break).
        assert_eq!(state["levels"].as_array().unwrap().len(), 2);
        // Source is untouched.
        let source = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(source["players"].as_array().unwrap().len(), 2);
        // Missing records 404.
        assert!(duplicate_tournament(State(app.clone()), Path(9999))
            .await
            .is_err());
        assert!(duplicate_profile(State(app.clone()), Path(9999))
            .await
            .is_err());
    }

    #[tokio::test]
    async fn checkin_waitlist_draw_and_consolidate_tables() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        let Json(before) = desk(&app, id, json!({"action":"wait","name":"A"}))
            .await
            .unwrap();
        assert_eq!(before["total_entries"], 0);
        assert_eq!(before["total_chips"], 0);
        let _ = desk(&app, id, json!({"action":"checkin","player_id":1}))
            .await
            .unwrap();
        let Json(list) = arrivals(State(app.clone()), Path(id)).await.unwrap();
        assert_eq!(list["arrivals"][0]["waiting"], false);
        for name in ["A", "B", "C", "D", "E", "F", "G"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        let Json(list) = arrivals(State(app.clone()), Path(id)).await.unwrap();
        assert_eq!(list["arrivals"], json!([]));
        let Json(draw) = desk(&app, id, json!({"action":"draw","size":3}))
            .await
            .unwrap();
        let verify = |state: &Value, n: usize| {
            let mut occupied = std::collections::HashSet::new();
            let mut counts = vec![0; n.div_ceil(3)];
            for p in state["players"].as_array().unwrap() {
                let seat = p["seat"].as_u64().unwrap() as usize;
                if p["alive"] == true {
                    assert!(seat > 0 && occupied.insert(seat));
                    counts[(seat - 1) / 3] += 1;
                } else {
                    assert_eq!(seat, 0)
                }
            }
            assert_eq!(occupied.len(), n);
            assert!(counts.iter().max().unwrap() - counts.iter().min().unwrap() <= 1);
        };
        verify(&draw, 7);
        verify(&bust(&app, id, 4, 1).await, 6);
        verify(&bust(&app, id, 5, 1).await, 5);
        let Json(late) = register(&app, id, "H").await.unwrap();
        verify(&late, 6);
    }

    #[tokio::test]
    async fn edit_only_future_levels_with_optimistic_locking() {
        let app = app();
        let id = create(
            &app,
            json!({"profile_id":1,"options":{"theme":"felt","brand":"Club",
           "chips":[{"value":25,"color":"Green","remove_after":4}]}}),
        )
        .await;
        let start = control(&app, id, "start").await;
        let mut original = start["levels"][1].clone();
        original.as_object_mut().unwrap().remove("play_level_no");
        let body = json!({"action":"edit_level","row":2,"original":original,
            "duration_secs":456,"small_blind":200,"big_blind":200,"ante":0});
        let Json(updated) = desk(&app, id, body.clone()).await.unwrap();
        assert_eq!(updated["level_ends_at"], start["level_ends_at"]);
        assert_eq!(updated["next_level"]["duration_secs"], 456);
        assert_eq!(updated["options"]["chips"][0]["value"], 25);
        assert_eq!(updated["options"]["brand"], "Club");
        assert!(desk(&app, id, body.clone()).await.is_err());
        control(&app, id, "next_level").await;
        assert!(desk(&app, id, body).await.is_err());
    }

    #[tokio::test]
    async fn voice_options_round_trip_and_validate() {
        let app = app();
        let id = create(
            &app,
            json!({"profile_id":1,
                   "options":{"voice_announcements":true,"voice_rate":1.25}}),
        )
        .await;
        let state = control(&app, id, "start").await;
        assert_eq!(state["options"]["voice_announcements"], true);
        assert_eq!(state["options"]["voice_rate"], 1.25);
        // Defaults: off, rate 1.0.
        let plain = create(&app, json!({"profile_id":1})).await;
        let state = get_state(State(app.clone()), Path(plain)).await.unwrap().0;
        assert_eq!(state["options"]["voice_announcements"], false);
        assert_eq!(state["options"]["voice_rate"], 1.0);
        // Out-of-range rate is rejected.
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1,"options":{"voice_rate":3.0}})),
        )
        .await
        .is_err());
        // Rotating panels default on at 10s; interval is validated.
        assert_eq!(state["options"]["panels_enabled"], true);
        assert_eq!(state["options"]["panel_interval_secs"], 10);
        assert!(create_tournament(
            State(app.clone()),
            Json(json!({"profile_id":1,"options":{"panel_interval_secs":2}})),
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn hand_for_hand_freezes_and_resumes_clock() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        // Cannot enable before the clock starts.
        assert!(clock_control(
            State(app.clone()),
            Path(id),
            Json(json!({"action":"hand_for_hand_on"}))
        )
        .await
        .is_err());
        let start = control(&app, id, "start").await;
        assert_eq!(start["hand_for_hand"], false);
        let on = control(&app, id, "hand_for_hand_on").await;
        assert_eq!(on["hand_for_hand"], true);
        assert_eq!(on["status"], "paused");
        assert_eq!(on["h4h_hands"], 0);
        let remaining = on["seconds_remaining"].as_i64().unwrap();
        assert!(remaining > 0 && remaining <= 18 * 60);
        // Resume is blocked while the mode is on; next_hand counts hands
        // without moving the timer.
        assert!(clock_control(
            State(app.clone()),
            Path(id),
            Json(json!({"action":"resume"}))
        )
        .await
        .is_err());
        let hand = control(&app, id, "next_hand").await;
        assert_eq!(hand["h4h_hands"], 1);
        assert_eq!(hand["seconds_remaining"], remaining);
        // Turning it off resumes because the clock was running.
        let off = control(&app, id, "hand_for_hand_off").await;
        assert_eq!(off["hand_for_hand"], false);
        assert_eq!(off["status"], "running");
        assert!(off["level_ends_at"].as_i64().unwrap() > db::now_secs());
        // Enabled while manually paused: turning off stays paused.
        control(&app, id, "pause").await;
        let on2 = control(&app, id, "hand_for_hand_on").await;
        assert_eq!(on2["h4h_hands"], 0);
        let off2 = control(&app, id, "hand_for_hand_off").await;
        assert_eq!(off2["status"], "paused");
        // next_hand outside the mode is an error.
        assert!(clock_control(
            State(app.clone()),
            Path(id),
            Json(json!({"action":"next_hand"}))
        )
        .await
        .is_err());
    }

    #[tokio::test]
    async fn live_appearance_reaches_both_displays_without_restarting_clock() {
        let app = app();
        let id = create(
            &app,
            json!({"profile_id":1,"options":{"seats_per_table":8,"brand":"Old"}}),
        )
        .await;
        let start = control(&app, id, "start").await;
        let mut tv = app.hub.subscribe(id);
        let mut phone = app.hub.subscribe(id);
        assert_eq!(start["options"]["hide_finish"], false);
        let Json(updated) = desk(&app,id,json!({
            "action":"appearance","theme":"plum","accent":"#BBCCFF","countdown":"#ffeeff",
            "background":"#14254a","brand":"Club","seats_per_table":2,
            "time_zone":"America/Toronto","locale":"fr-CA","time_format":"24h","hide_finish":true
        })).await.unwrap();
        for rx in [&mut tv, &mut phone] {
            let payload: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
            assert_eq!(payload["options"], updated["options"]);
            assert_eq!(payload["options"]["theme"], "plum");
            assert_eq!(payload["options"]["hide_finish"], true);
            assert_eq!(payload["options"]["time_zone"], "America/Toronto");
            assert_eq!(payload["options"]["time_format"], "24h");
            assert_eq!(payload["options"]["locale"], "fr-CA");
            assert_eq!(payload["options"]["countdown"], "#ffeeff");
            assert_eq!(payload["options"]["seats_per_table"], 8);
            assert_eq!(payload["level_ends_at"], start["level_ends_at"]);
            assert_eq!(payload["status"], "running");
        }
        assert!(
            desk(&app, id, json!({"action":"appearance","accent":"red;"}))
                .await
                .is_err()
        );
        let pause = control(&app, id, "pause").await;
        assert_eq!(pause["options"]["accent"], "#BBCCFF");
        assert!(desk(
            &app,
            id,
            json!({"action":"appearance","time_format":"invalid"})
        )
        .await
        .is_err());
        let Json(reset) = desk(
            &app,
            id,
            json!({"action":"appearance","accent":"","theme":"felt"}),
        )
        .await
        .unwrap();
        assert_eq!(
            reset["paused_remaining_secs"],
            pause["paused_remaining_secs"]
        );
        assert_eq!(reset["options"]["brand"], "Club");
        assert_eq!(reset["options"]["hide_finish"], true);
        let Json(shown) = desk(&app, id, json!({"action":"appearance","hide_finish":false}))
            .await
            .unwrap();
        assert_eq!(shown["options"]["hide_finish"], false);
        assert_eq!(shown["options"]["time_zone"], "America/Toronto");
        assert_eq!(reset["options"]["accent"], "");
        control(&app, id, "cancel").await;
        assert!(
            desk(&app, id, json!({"action":"appearance","theme":"light"}))
                .await
                .is_err()
        );
        assert_eq!(
            db::get_profile(&app.lock_db(), 1)
                .unwrap()
                .unwrap()
                .settings
                .options
                .brand,
            ""
        );
    }

    #[tokio::test]
    async fn tournament_overview_keeps_dates_distinct_and_limits_after_sorting() {
        let app = app();
        // The first event created finishes last. It must make the top eight.
        let mut ids = Vec::new();
        for day in 1..=9 {
            let id = create(
                &app,
                json!({"profile_id":1,"scheduled_at":format!("2026-12-{day:02}")}),
            )
            .await;
            ids.push(id);
            let finished = if day == 1 { 100 } else { day };
            app.lock_db().execute(
                "UPDATE tournaments SET status='finished', created_at=1, finished_at=?1 WHERE id=?2",
                params![finished,id],
            ).unwrap();
        }
        let Json(d) = dashboard(State(app.clone()), Query(HashMap::new()))
            .await
            .unwrap();
        let recent = d["recent"].as_array().unwrap();
        assert_eq!(recent.len(), 8);
        assert_eq!(recent[0]["id"], ids[0]);
        assert_eq!(recent[0]["finished_at"], 100);
        assert_eq!(recent[1]["id"], ids[8]);
        assert_eq!(recent[7]["id"], ids[2]);
        let Json(list) = list_tournaments(State(app)).await.unwrap();
        let first = &list["tournaments"][0];
        assert_eq!(first["scheduled_at"], "2026-12-01");
        assert_eq!(first["created_at"], 1);
        assert_eq!(first["finished_at"], 100);
    }

    #[tokio::test]
    async fn clock_layout_switches_live_and_dashboard_lists_profiles() {
        let app = app();
        let id = create(&app, json!({"profile_id": 1})).await;
        let Json(updated) = desk(
            &app,
            id,
            json!({"action": "appearance", "layout": "broadcast"}),
        )
        .await
        .unwrap();
        assert_eq!(updated["options"]["layout"], "broadcast");
        assert!(desk(
            &app,
            id,
            json!({"action": "appearance", "layout": "jumbotron"})
        )
        .await
        .is_err());
        let Json(dash) = dashboard(State(app.clone()), Query(HashMap::new()))
            .await
            .unwrap();
        let profiles = dash["profiles"].as_array().unwrap();
        assert!(!profiles.is_empty());
        assert!(profiles[0]["buyin_cents"].as_i64().unwrap() > 0);
        assert!(profiles[0].get("bounty_cents").is_some());
        assert!(profiles[0].get("promo_cents").is_some());
        assert_eq!(profiles[0]["house_fee_cents"], 0);
    }
    #[test]
    fn settings_caps_reject_overflow_values() {
        // Regression (C4): magnitude, not just sign.
        for body in [
            json!({"levels":[{"big_blind":100,"duration_secs":60}],"buyin_cents":i64::MAX}),
            json!({"levels":[{"big_blind":100,"duration_secs":60}],"starting_stack":i64::MAX}),
            json!({"levels":[{"big_blind":i64::MAX,"duration_secs":60}]}),
            json!({"levels":[{"big_blind":100,"duration_secs":i64::MAX}]}),
            json!({"levels":[{"big_blind":100,"duration_secs":60}],
                   "payout_structure":{"mode":"custom","percents":[50,-10,60]}}),
            json!({"levels":[{"big_blind":100,"duration_secs":60}],
                   "payout_structure":{"mode":"custom","percents":[1e30]}}),
            json!({"levels":[{"big_blind":100,"duration_secs":60}],
                   "points_formula":{"type":"sqrt","base":-5}}),
            json!({"levels":vec![json!({"big_blind":100,"duration_secs":60}); limits::MAX_LEVELS+1]}),
        ] {
            assert!(
                tournament_structure(&body, Settings::default(), vec![]).is_err(),
                "{body}"
            );
        }
        // Boundary values pass.
        assert!(tournament_structure(
            &json!({"levels":[{"big_blind":limits::MAX_CHIPS,"duration_secs":limits::MAX_LEVEL_DURATION_SECS}],
                    "buyin_cents":limits::MAX_AMOUNT_CENTS,"starting_stack":limits::MAX_CHIPS}),
            Settings::default(),
            vec![]
        )
        .is_ok());
    }

    #[tokio::test]
    async fn clock_boundaries_do_not_reset_or_overflow() {
        // Regression (C9): next_level at the final level and
        // prev_level at level 1 used to reset the timer; adjust and
        // start could overflow now+remaining.
        let app = app();
        let id = create(
            &app,
            json!({"profile_id":1,"levels":[
                {"small_blind":50,"big_blind":100,"duration_secs":600},
                {"small_blind":100,"big_blind":200,"duration_secs":600}]}),
        )
        .await;
        let _ = register(&app, id, "A").await.unwrap();
        // Scheduled with a crafted paused remainder: start ignores it.
        app.lock_db()
            .execute(
                "UPDATE tournaments SET paused_remaining_secs=?1 WHERE id=?2",
                params![i64::MAX, id],
            )
            .unwrap();
        // Assert on level_ends_at, not seconds_remaining: the clock
        // is running against the wall clock, so an exact remaining
        // value flakes whenever a second ticks between the action
        // and the state read (600 -> 599 under parallel load). The
        // end timestamp is the exact invariant each action sets.
        let ends = |state: &Value| state["level_ends_at"].as_i64().unwrap();
        let before = db::now_secs();
        let started = control(&app, id, "start").await;
        assert!(
            (before + 600..=db::now_secs() + 600).contains(&ends(&started)),
            "start arms a fresh 600s level, ends_at={}",
            ends(&started)
        );
        // prev at level 1: no-op, timer preserved (not reset to 600
        // after an adjust down).
        let adjusted = clock_control(
            State(app.clone()),
            Path(id),
            Json(json!({"action":"adjust_seconds","seconds":-300})),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(ends(&adjusted), ends(&started) - 300);
        let prev = control(&app, id, "prev_level").await;
        assert_eq!(prev["current_level"]["level_no"], 1);
        assert_eq!(ends(&prev), ends(&adjusted), "prev at level 1 is a no-op");
        // Huge adjust rejected; saturating adjust clamps.
        assert!(clock_control(
            State(app.clone()),
            Path(id),
            Json(json!({"action":"adjust_seconds","seconds":i64::MAX})),
        )
        .await
        .is_err());
        // Move to final level, adjust down, next is a no-op.
        let before = db::now_secs();
        let final_level = control(&app, id, "next_level").await;
        assert_eq!(final_level["current_level"]["level_no"], 2);
        assert!(
            (before + 600..=db::now_secs() + 600).contains(&ends(&final_level)),
            "next_level arms a fresh 600s level, ends_at={}",
            ends(&final_level)
        );
        let adjusted = clock_control(
            State(app.clone()),
            Path(id),
            Json(json!({"action":"adjust_seconds","seconds":-500})),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(ends(&adjusted), ends(&final_level) - 500);
        let next = control(&app, id, "next_level").await;
        assert_eq!(next["current_level"]["level_no"], 2);
        assert_eq!(
            ends(&next),
            ends(&adjusted),
            "next at final level is a no-op"
        );
        // Pause after expiry advances first instead of freezing 0 in
        // the old level: expire level 2 long ago, pause lands paused
        // on the final level with the snap remainder.
        app.lock_db()
            .execute(
                "UPDATE tournaments SET level_ends_at=?1 WHERE id=?2",
                params![db::now_secs() - 10_000, id],
            )
            .unwrap();
        let paused = control(&app, id, "pause").await;
        assert_eq!(paused["status"], "paused");
        assert_eq!(paused["current_level"]["level_no"], 2);
        assert!(paused["seconds_remaining"].as_i64().unwrap() > 0);
        assert!(paused["clock_notice"].is_string());
        let dismissed = control(&app, id, "dismiss_clock_notice").await;
        assert!(dismissed["clock_notice"].is_null());
    }

    #[tokio::test]
    async fn chip_counts_capped() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        let _ = register(&app, id, "A").await.unwrap();
        assert!(set_chip_counts(
            State(app.clone()),
            Path(id),
            Json(json!({"counts":[{"player_id":1,"chips":i64::MAX}]})),
        )
        .await
        .is_err());
        assert!(set_chip_counts(
            State(app.clone()),
            Path(id),
            Json(json!({"counts":[{"player_id":1,"chips":limits::MAX_CHIPS}]})),
        )
        .await
        .is_ok());
    }

    async fn entry(app: &AppState, id: i64, player_id: i64, kind: &str) -> ApiResult {
        add_entry_endpoint(
            State(app.clone()),
            Path(id),
            Json(json!({"player_id":player_id,"kind":kind})),
        )
        .await
    }

    async fn finish_at(app: &AppState, id: i64, player_id: i64, position: i64) -> ApiResult {
        set_finish(
            State(app.clone()),
            Path(id),
            Json(json!({"player_id":player_id,"position":position})),
        )
        .await
    }

    fn sum_field(state: &Value, field: &str) -> i64 {
        state["players"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p[field].as_i64().unwrap())
            .sum()
    }

    /// B1: paid places must be capped by unique players, not entries, or
    /// the tail places' money vanishes at finalize.
    #[tokio::test]
    async fn paid_places_capped_by_unique_players_not_entries() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        for name in ["A", "B"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // 18 alternating bust/re-entries: 20 entries, 2 unique players.
        for i in 0..18 {
            let (victim, hunter) = if i % 2 == 0 { (2, 1) } else { (1, 2) };
            bust(&app, id, victim, hunter).await;
            let _ = entry(&app, id, victim, "reentry").await.unwrap();
        }
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["total_entries"], 20);
        assert_eq!(state["unique_players"], 2);
        assert_eq!(state["places_paid"], 2, "places capped by unique players");
        let table_sum: i64 = state["payouts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["amount_cents"].as_i64().unwrap())
            .sum();
        assert_eq!(table_sum, state["prize_pool_cents"].as_i64().unwrap());

        bust(&app, id, 2, 1).await;
        let done = finalize(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(
            sum_field(&done, "payout_cents"),
            done["prize_pool_cents"].as_i64().unwrap(),
            "every cent of the prize pool is paid out"
        );
    }

    /// B2/C3: a rejected deal-apply must not persist deal payouts or
    /// finish positions; the tournament stays recoverable and a later
    /// finalize pays exactly the pool, not pool + stale deal.
    #[tokio::test]
    async fn failed_deal_apply_leaves_no_stale_deal() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        for name in ["A", "B", "C"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // C manually placed 1st; A/B still in with counts summing to the
        // 75,000 chips in play. Applying a deal would duplicate 1st.
        let _ = finish_at(&app, id, 3, 1).await.unwrap();
        let _ = set_chip_counts(
            State(app.clone()),
            Path(id),
            Json(json!({"counts":[
                {"player_id":1,"chips":40000},
                {"player_id":2,"chips":35000}
            ]})),
        )
        .await
        .unwrap();
        let deal = get_deal(State(app.clone()), Path(id)).await.unwrap().0;
        assert!(
            apply_deal(
                State(app.clone()),
                Path(id),
                Json(json!({"method":"icm","proposal_id":deal["proposal_id"]}))
            )
            .await
            .is_err(),
            "duplicate 1st place must reject the deal"
        );
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["status"], "scheduled");
        let alive: Vec<bool> = state["players"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["alive"] == true)
            .collect();
        assert_eq!(alive.iter().filter(|a| **a).count(), 2, "A/B still alive");
        {
            let conn = app.lock_db();
            let deals: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM results WHERE tournament_id=?1 AND deal_payout_cents>=0",
                    [id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(deals, 0, "no deal payout persisted by the failed apply");
        }
        // Recover by hand and finalize: exactly the pool is paid.
        let _ = finish_at(&app, id, 1, 2).await.unwrap();
        let _ = finish_at(&app, id, 2, 3).await.unwrap();
        let done = finalize(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(
            sum_field(&done, "payout_cents"),
            done["prize_pool_cents"].as_i64().unwrap()
        );
    }

    /// B3: a re-entry (or surrender, same price) must fund the bounty +
    /// promo + house-fee carve-out for every bounty type, not just
    /// progressive/mystery.
    #[tokio::test]
    async fn reentry_cost_must_fund_bounty_promo_and_house_fee() {
        let app = app();
        for body in [
            // Fixed bounty, free re-entry.
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500,
                   "reentry_enabled":true,"reentry_cost_cents":0}),
            // Fixed bounty, re-entry below bounty + promo.
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500,
                   "reentry_enabled":true,"reentry_cost_cents":2999}),
            // Promo only, discounted re-entry.
            json!({"profile_id":1,"bounty_cents":0,"promo_cents":500,
                   "reentry_enabled":true,"reentry_cost_cents":100}),
            // House fee only, discounted re-entry.
            json!({"profile_id":1,"bounty_cents":0,"promo_cents":0,
                   "house_fee_cents":1000,
                   "reentry_enabled":true,"reentry_cost_cents":999}),
            // All three slices: one cent under bounty+promo+house.
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500,
                   "house_fee_cents":1000,
                   "reentry_enabled":true,"reentry_cost_cents":3999}),
        ] {
            assert!(
                create_tournament(State(app.clone()), Json(body))
                    .await
                    .is_err(),
                "underfunded re-entry must be rejected"
            );
        }
        // Exactly bounty + promo is fine (prize contribution zero).
        let _ = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500,
                   "reentry_enabled":true,"reentry_cost_cents":3000}),
        )
        .await;
        // Exactly bounty + promo + house fee is fine too.
        let _ = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500,
                   "house_fee_cents":1000,
                   "reentry_enabled":true,"reentry_cost_cents":4000}),
        )
        .await;
    }

    /// House fee must fit inside the buy-in after bounty and promo,
    /// and round-trips through profile save + tournament snapshot.
    #[tokio::test]
    async fn house_fee_must_fit_within_buyin() {
        let app = app();
        for body in [
            // Fee alone exceeds the $100 buy-in.
            json!({"profile_id":1,"bounty_cents":0,"promo_cents":0,
                   "house_fee_cents":10001}),
            // Bounty + promo + fee exceeds the buy-in by a cent.
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500,
                   "house_fee_cents":7001}),
            // Negative fee.
            json!({"profile_id":1,"house_fee_cents":-1}),
        ] {
            assert!(
                create_tournament(State(app.clone()), Json(body))
                    .await
                    .is_err(),
                "house fee outside the buy-in must be rejected"
            );
        }
        // Exactly the remainder is fine (prize contribution zero),
        // and the snapshot carries the fee into state.
        let id = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500,
                   "house_fee_cents":7000}),
        )
        .await;
        let _ = register(&app, id, "A").await.unwrap();
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["house_fee_cents"], 7000);
        assert_eq!(state["house_fee_pool_cents"], 7000);
        assert_eq!(state["prize_pool_cents"], 0);
    }
    /// B4: finish positions must be exactly 1..=unique at finalize, and
    /// set_finish is bounded by the field.
    #[tokio::test]
    async fn finish_positions_must_be_contiguous_and_bounded() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        for name in ["A", "B", "C"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // 99th of 3 is rejected at write time.
        assert_eq!(
            finish_at(&app, id, 3, 99).await.unwrap_err().0,
            StatusCode::BAD_REQUEST
        );
        // Duplicates are rejected at finalize and write nothing.
        let _ = finish_at(&app, id, 2, 3).await.unwrap();
        let _ = finish_at(&app, id, 3, 3).await.unwrap();
        assert!(finalize(State(app.clone()), Path(id)).await.is_err());
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_ne!(state["status"], "finished");
        assert_eq!(sum_field(&state, "payout_cents"), 0);
        // A legacy/imported gap (99th of 3, 2nd place skipped) is also
        // rejected instead of stranding the 2nd-place money.
        {
            let conn = app.lock_db();
            conn.execute(
                "UPDATE results SET finish_position=99 \
                 WHERE tournament_id=?1 AND player_id=3",
                [id],
            )
            .unwrap();
        }
        assert!(finalize(State(app.clone()), Path(id)).await.is_err());
        // Fix positions by hand: C=1st, A=2nd (B already 3rd), then
        // the whole pool pays out.
        let _ = finish_at(&app, id, 3, 1).await.unwrap();
        let _ = finish_at(&app, id, 1, 2).await.unwrap();
        let done = finalize(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(
            sum_field(&done, "payout_cents"),
            done["prize_pool_cents"].as_i64().unwrap()
        );
    }

    /// B5: fixed bounty — winner collects their own head plus any
    /// unclaimed heads, so the bounty pool always pays out in full.
    #[tokio::test]
    async fn fixed_bounty_winner_collects_unclaimed_heads() {
        let app = app();
        // NLHE $100 Bounty shape: 2500 bounty + 500 promo on 10000.
        let id = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500}),
        )
        .await;
        for name in ["A", "B", "C"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // C busts with no hunter (split pot / unknown): head unclaimed.
        let _ = bust_player(State(app.clone()), Path(id), Json(json!({"player_id":3})))
            .await
            .unwrap();
        bust(&app, id, 2, 1).await;
        let done = finalize(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(done["bounty_pool_cents"], 7500);
        assert_eq!(
            sum_field(&done, "bounty_cents"),
            7500,
            "whole bounty pool paid: hunter head + own head + unclaimed head"
        );
        let winner = &done["players"][0];
        assert_eq!(winner["name"], "A");
        assert_eq!(winner["bounty_cents"], 7500);

        // Manual finishes (set_finish) also conserve the bounty pool.
        let id2 = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2500,"promo_cents":500}),
        )
        .await;
        for name in ["D", "E"] {
            let _ = register(&app, id2, name).await.unwrap();
        }
        let _ = finish_at(&app, id2, 5, 2).await.unwrap();
        let done = finalize(State(app.clone()), Path(id2)).await.unwrap().0;
        assert_eq!(sum_field(&done, "bounty_cents"), 5000);
    }

    /// B6: PKO undo after the hunter surrenders must be refused, not
    /// subtract the carried bounty a second time.
    #[tokio::test]
    async fn pko_undo_after_hunter_surrender_is_refused() {
        let app = app();
        let id = create(
            &app,
            json!({"profile_id":1,"bounty_cents":2400,"promo_cents":0,
                   "options":{"progressive":true}}),
        )
        .await;
        for name in ["A", "B", "C"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // A busts B: cash 1200, A head 3600. A surrenders: head 2400.
        let state = bust(&app, id, 2, 1).await;
        assert_eq!(state["players"][0]["head_cents"], 3600);
        let state = entry(&app, id, 1, "surrender").await.unwrap().0;
        assert_eq!(state["players"][0]["head_cents"], 2400);
        assert!(
            undo_bust(State(app.clone()), Path(id)).await.is_err(),
            "undo across the surrender would double-subtract the carry"
        );
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["players"][0]["head_cents"], 2400, "head untouched");
        assert_eq!(state["players_remaining"], 2, "B stays busted");
    }

    /// B7: payout percents / points formulas / best-N validated at
    /// profile, season and tournament write.
    #[tokio::test]
    async fn payout_and_points_configs_validated_on_write() {
        let app = app();
        for body in [
            json!({"profile_id":1,"payout_structure":{"mode":"custom","percents":[-50,-50]}}),
            json!({"profile_id":1,"payout_structure":{"mode":"custom","percents":[0,0]}}),
            json!({"profile_id":1,"payout_structure":{"mode":"custom","percents":["50",30]}}),
            json!({"profile_id":1,"payout_structure":{"mode":"typo"}}),
            json!({"profile_id":1,"points_formula":{"type":"table","points":[-100],"participation":-5}}),
            json!({"profile_id":1,"points_formula":{"type":"linear","decay":-5}}),
            json!({"profile_id":1,"points_formula":{"type":"sqrt","base":1.5e308}}),
        ] {
            assert!(create_tournament(State(app.clone()), Json(body))
                .await
                .is_err());
        }
        // Season formula + best-N.
        assert!(create_season(
            State(app.clone()),
            Json(json!({"name":"S","best_n_results":-5})),
        )
        .await
        .is_err());
        assert!(create_season(
            State(app.clone()),
            Json(json!({"name":"S","points_formula":{"type":"sqrt","base":-1}})),
        )
        .await
        .is_err());
        let _ = create_season(
            State(app.clone()),
            Json(json!({"name":"S","best_n_results":3,
                        "points_formula":{"type":"inverse","participation":1}})),
        )
        .await
        .unwrap();
    }

    /// B8: absurd amounts/stacks/counts are 400s, not overflows.
    #[tokio::test]
    async fn absurd_amounts_rejected_not_overflowed() {
        let app = app();
        for body in [
            json!({"profile_id":1,"buyin_cents":i64::MAX}),
            json!({"profile_id":1,"buyin_cents":10000,"bounty_cents":i64::MAX}),
            json!({"profile_id":1,"starting_stack":i64::MAX}),
            json!({"profile_id":1,"reentry_cost_cents":i64::MAX}),
            json!({"profile_id":1,"levels":[{"small_blind":0,"big_blind":i64::MAX,"duration_secs":60}]}),
        ] {
            assert_eq!(
                create_tournament(State(app.clone()), Json(body))
                    .await
                    .unwrap_err()
                    .0,
                StatusCode::BAD_REQUEST
            );
        }
        let id = create(&app, json!({"profile_id":1})).await;
        for name in ["A", "B"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        assert!(set_chip_counts(
            State(app.clone()),
            Path(id),
            Json(json!({"counts":[{"player_id":1,"chips":i64::MAX},
                                  {"player_id":2,"chips":i64::MAX}]})),
        )
        .await
        .is_err());
        // Server still healthy afterwards.
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["unique_players"], 2);
        assert_eq!(csv_money(i64::MIN), "-92233720368547758.08");
    }

    /// B9: deal counts are checked against chips in play; applying a
    /// mismatched deal needs an explicit override, and stale counts
    /// expire when chips move.
    #[tokio::test]
    async fn deal_counts_checked_against_chips_in_play() {
        let app = app();
        let id = create(&app, json!({"profile_id":1})).await;
        for name in ["A", "B"] {
            let _ = register(&app, id, name).await.unwrap();
        }
        // 50,000 chips in play; counts claim 1,000,001.
        let _ = set_chip_counts(
            State(app.clone()),
            Path(id),
            Json(json!({"counts":[{"player_id":1,"chips":1000000},
                                  {"player_id":2,"chips":1}]})),
        )
        .await
        .unwrap();
        let deal = get_deal(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(deal["chip_count_mismatch"], true);
        assert_eq!(deal["chips_in_play"], 50000);
        assert_eq!(deal["total_chips"], 1000001);
        // Apply without override: refused, nothing written.
        assert!(apply_deal(
            State(app.clone()),
            Path(id),
            Json(json!({"method":"icm","proposal_id":deal["proposal_id"]})),
        )
        .await
        .is_err());
        let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
        assert_eq!(state["players_remaining"], 2);
        // Explicit override applies and conserves the pool.
        let done = apply_deal(
            State(app.clone()),
            Path(id),
            Json(json!({"method":"icm","proposal_id":deal["proposal_id"],"confirm_chip_mismatch":true})),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(
            sum_field(&done, "payout_cents"),
            done["prize_pool_cents"].as_i64().unwrap()
        );

        // Stale counts expire: hunter's count clears on a bust, the
        // victim's on undo, and rebuy/add-on refresh a recorded count.
        let id2 = create(
            &app,
            json!({"profile_id":1,"rebuy_enabled":true,"rebuy_cost_cents":5000,
                   "rebuy_chips":10000,"addon_enabled":true,
                   "addon_cost_cents":5000,"addon_chips":5000}),
        )
        .await;
        for name in ["C", "D", "E"] {
            let _ = register(&app, id2, name).await.unwrap();
        }
        let _ = set_chip_counts(
            State(app.clone()),
            Path(id2),
            Json(json!({"counts":[{"player_id":3,"chips":30000},
                                  {"player_id":4,"chips":25000},
                                  {"player_id":5,"chips":20000}]})),
        )
        .await
        .unwrap();
        let state = entry(&app, id2, 3, "rebuy").await.unwrap().0;
        let c = state["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["player_id"] == 3)
            .unwrap();
        assert_eq!(c["chip_count"], 40000, "rebuy refreshes recorded count");
        let state = bust(&app, id2, 5, 3).await;
        let c = state["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["player_id"] == 3)
            .unwrap();
        assert_eq!(c["chip_count"], 0, "hunter count expires on bust");
        let state = undo_bust(State(app.clone()), Path(id2)).await.unwrap().0;
        let e = state["players"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["player_id"] == 5)
            .unwrap();
        assert_eq!(e["chip_count"], 0, "victim must be recounted after undo");
    }

    /// Property: random legal-ish operation sequences in fixed-bounty,
    /// promo, house-fee and plain games always conserve money at
    /// finalize — payouts = prize pool, bounties = bounty pool, and
    /// prize + bounty + promo + house = collected.
    #[tokio::test]
    async fn property_random_sequences_conserve_money() {
        // xorshift64*, deterministic.
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut rng = move || {
            seed ^= seed >> 12;
            seed ^= seed << 25;
            seed ^= seed >> 27;
            seed.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        for case in 0..30 {
            let app = app();
            let bounty = [0, 2500, 1000][(rng() % 3) as usize];
            let promo = [0, 500][(rng() % 2) as usize];
            let house = [0, 1000][(rng() % 2) as usize];
            let mode = ["prize_pool", "winner", "removed"][case % 3];
            let id = create(
                &app,
                json!({"profile_id":1,"buyin_cents":10000,"bounty_cents":bounty,
                       "promo_cents":promo,"house_fee_cents":house,
                       "reentry_enabled":true,
                       "options":{"surrender_bounty":mode},
                       "reentry_cost_cents":10000,"reentry_chips":25000,
                       "rebuy_enabled":true,"rebuy_cost_cents":5000,
                       "rebuy_chips":10000,"addon_enabled":true,
                       "addon_cost_cents":5000,"addon_chips":5000}),
            )
            .await;
            let players = 3 + (rng() % 5) as i64;
            for i in 0..players {
                let _ = register(&app, id, &format!("P{i}")).await.unwrap();
            }
            for _ in 0..60 {
                let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
                let rows = state["players"].as_array().unwrap();
                let alive: Vec<i64> = rows
                    .iter()
                    .filter(|p| p["alive"] == true)
                    .map(|p| p["player_id"].as_i64().unwrap())
                    .collect();
                let dead: Vec<i64> = rows
                    .iter()
                    .filter(|p| p["alive"] != true)
                    .map(|p| p["player_id"].as_i64().unwrap())
                    .collect();
                match rng() % 6 {
                    0 if alive.len() > 1 => {
                        let victim = alive[(rng() as usize) % alive.len()];
                        let hunters: Vec<i64> =
                            alive.iter().copied().filter(|p| *p != victim).collect();
                        // Sometimes no hunter (fixed bounty only path).
                        if rng() % 4 == 0 {
                            let _ = bust_player(
                                State(app.clone()),
                                Path(id),
                                Json(json!({"player_id":victim})),
                            )
                            .await;
                        } else {
                            let hunter = hunters[(rng() as usize) % hunters.len()];
                            bust(&app, id, victim, hunter).await;
                        }
                    }
                    1 if !dead.is_empty() => {
                        let p = dead[(rng() as usize) % dead.len()];
                        let _ = entry(&app, id, p, "reentry").await;
                    }
                    2 if !alive.is_empty() => {
                        let p = alive[(rng() as usize) % alive.len()];
                        let _ = entry(&app, id, p, "surrender").await;
                    }
                    3 if !alive.is_empty() => {
                        let p = alive[(rng() as usize) % alive.len()];
                        let _ = entry(&app, id, p, "rebuy").await;
                    }
                    4 if !alive.is_empty() => {
                        let p = alive[(rng() as usize) % alive.len()];
                        let _ = entry(&app, id, p, "addon").await;
                    }
                    _ => {
                        let _ = undo_bust(State(app.clone()), Path(id)).await;
                    }
                }
            }
            // Place everyone still alive in the top spots, then finalize.
            let state = get_state(State(app.clone()), Path(id)).await.unwrap().0;
            let mut alive: Vec<i64> = state["players"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|p| p["alive"] == true)
                .map(|p| p["player_id"].as_i64().unwrap())
                .collect();
            alive.sort_unstable();
            for (i, p) in alive.iter().enumerate() {
                let _ = finish_at(&app, id, *p, i as i64 + 1).await.unwrap();
            }
            let before = get_state(State(app.clone()), Path(id)).await.unwrap().0;
            let done = finalize(State(app.clone()), Path(id)).await.unwrap().0;
            let collected: i64 = {
                let conn = app.lock_db();
                conn.query_row(
                    "SELECT COALESCE(SUM(amount_cents),0) FROM entries WHERE tournament_id=?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap()
            };
            assert_eq!(
                sum_field(&done, "payout_cents"),
                before["prize_pool_cents"].as_i64().unwrap(),
                "case {case}: prize pool"
            );
            assert_eq!(
                sum_field(&done, "bounty_cents"),
                before["bounty_pool_cents"].as_i64().unwrap(),
                "case {case}: bounty pool"
            );
            // Removed-mode surrendered heads leave play; every other
            // cent collected is in exactly one displayed pool.
            let removed = if mode == "removed" {
                before["surrendered_bounty_cents"].as_i64().unwrap()
            } else {
                0
            };
            assert_eq!(
                before["prize_pool_cents"].as_i64().unwrap()
                    + before["bounty_pool_cents"].as_i64().unwrap()
                    + before["promo_pool_cents"].as_i64().unwrap()
                    + before["house_fee_pool_cents"].as_i64().unwrap()
                    + removed,
                collected,
                "case {case}: pools = collected"
            );
        }
    }
}
