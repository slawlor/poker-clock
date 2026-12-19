//! JSON API. Admin HTML pages drive these endpoints via fetch.
//! Mutating/admin routes are gated by the auth middleware in main
//! (see auth.rs); handlers here assume the caller is authorized.

pub mod branding;
mod desk;
pub mod transfer;
use crate::db::{self, Settings};
use crate::money;
use crate::state::{self, AppState};
use crate::structure;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
pub use desk::{arrivals, desk_action};
use rusqlite::{params, Connection};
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
    eprintln!("internal error: {e:#}");
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
}

// ---------------------------------------------------------------------------

pub async fn dashboard(State(state): State<AppState>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let tournaments = db::list_tournaments(&conn).map_err(internal)?;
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
                let (prize_pool, _, _) = money::pools(
                    agg.total_amount_cents,
                    agg.entries(),
                    t.settings.bounty_cents,
                    t.settings.promo_cents,
                );
                recent.push(json!({
                    "id": t.id, "name": t.name, "game": t.settings.game,
                    "scheduled_at": t.scheduled_at, "winner": winner,
                    "entries": agg.entries(), "prize_pool_cents": prize_pool,
                }));
            }
            _ => {}
        }
    }

    // Current season = most recent by start date.
    let seasons = db::list_seasons(&conn).map_err(internal)?;
    let (season_json, mut standings) = match seasons.first() {
        Some(s) => (
            json!({"id": s.id, "name": s.name}),
            season_standings(&conn, s.id).map_err(internal)?,
        ),
        None => (Value::Null, Vec::new()),
    };
    // Movement since the season's most recent finished tournament:
    // positive = climbed that many places, null = first result.
    if let Some(s) = seasons.first() {
        let latest: Option<i64> = conn
            .query_row(
                "SELECT id FROM tournaments WHERE season_id = ?1 \
                 AND status = 'finished' ORDER BY id DESC LIMIT 1",
                params![s.id],
                |r| r.get(0),
            )
            .ok();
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
    let profiles: Vec<Value> = db::list_profiles(&conn)
        .map_err(internal)?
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

/// Player record as served by the public endpoints. Email and notes
/// are admin-only (the export warning already treats them as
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
    let conn = state.db.lock().unwrap();
    let include_inactive = q.get("all").map(|v| v == "1").unwrap_or(false);
    let players: Vec<Value> = db::list_players(&conn, include_inactive)
        .map_err(internal)?
        .iter()
        .map(|p| player_view(p, admin))
        .collect();
    Ok(Json(json!({"players": players})))
}

fn player_fields(body: &Value) -> (String, String, String, String, bool) {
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
        body.get("active").and_then(|v| v.as_bool()).unwrap_or(true),
    )
}

pub async fn create_player(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult {
    let (name, nickname, email, notes, active) = player_fields(&body);
    if name.is_empty() {
        return Err(bad("name is required"));
    }
    let conn = state.db.lock().unwrap();
    conn.execute(
        "INSERT INTO players (name, nickname, email, notes, active, created_at) VALUES (?1,?2,?3,?4,?5,?6)",
        params![name, nickname, email, notes, active as i64, db::now_secs()],
    )
    .map_err(|e| internal(e.into()))?;
    let id = conn.last_insert_rowid();
    let player = db::get_player(&conn, id).map_err(internal)?;
    Ok(Json(json!({"player": player})))
}

pub async fn get_player(
    State(state): State<AppState>,
    session: tower_sessions::Session,
    Path(id): Path<i64>,
) -> ApiResult {
    let admin = state.auth.session_is_admin(&session).await;
    let conn = state.db.lock().unwrap();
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
    let (name, nickname, email, notes, active) = player_fields(&body);
    if name.is_empty() {
        return Err(bad("name is required"));
    }
    let conn = state.db.lock().unwrap();
    let n = conn
        .execute(
            "UPDATE players SET name=?1, nickname=?2, email=?3, notes=?4, active=?5 WHERE id=?6",
            params![name, nickname, email, notes, active as i64, id],
        )
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("player not found"));
    }
    let player = db::get_player(&conn, id).map_err(internal)?;
    Ok(Json(json!({"player": player})))
}

pub async fn delete_player(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    // Deactivate rather than delete: history must survive.
    let n = conn
        .execute("UPDATE players SET active = 0 WHERE id = ?1", params![id])
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("player not found"));
    }
    Ok(Json(json!({"ok": true})))
}

pub async fn player_stats(
    State(state): State<AppState>,
    session: tower_sessions::Session,
    Path(id): Path<i64>,
) -> ApiResult {
    let admin = state.auth.session_is_admin(&session).await;
    let conn = state.db.lock().unwrap();
    let player = db::get_player(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("player not found"))?;

    let mut stmt = conn
        .prepare(
            "SELECT t.id, t.name, t.game, t.scheduled_at, t.status, t.season_id, \
                    r.finish_position, r.payout_cents, r.bounty_cents, r.points, \
                    (SELECT COALESCE(SUM(amount_cents),0) FROM entries e \
                     WHERE e.tournament_id = t.id AND e.player_id = ?1) AS spent, \
                    (SELECT COUNT(*) FROM entries e \
                     WHERE e.tournament_id = t.id AND e.player_id = ?1 AND e.kind IN ('buyin','reentry','surrender')) AS entries \
             FROM results r JOIN tournaments t ON t.id = r.tournament_id \
             WHERE r.player_id = ?1 ORDER BY t.scheduled_at DESC, t.id DESC",
        )
        .map_err(|e| internal(e.into()))?;
    let history = stmt
        .query_map(params![id], |r| {
            Ok(json!({
                "tournament_id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "game": r.get::<_, String>(2)?,
                "scheduled_at": r.get::<_, String>(3)?,
                "status": r.get::<_, String>(4)?,
                "season_id": r.get::<_, Option<i64>>(5)?,
                "finish_position": r.get::<_, Option<i64>>(6)?,
                "payout_cents": r.get::<_, i64>(7)?,
                "bounty_cents": r.get::<_, i64>(8)?,
                "points": r.get::<_, f64>(9)?,
                "spent_cents": r.get::<_, i64>(10)?,
                "entries": r.get::<_, i64>(11)?,
            }))
        })
        .map_err(|e| internal(e.into()))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| internal(e.into()))?;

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
    let spent: i64 = finished
        .iter()
        .map(|h| h["spent_cents"].as_i64().unwrap_or(0))
        .sum();
    let won: i64 = finished
        .iter()
        .map(|h| h["payout_cents"].as_i64().unwrap_or(0) + h["bounty_cents"].as_i64().unwrap_or(0))
        .sum();
    let bounties: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM bounty_events WHERE hunter_player_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?;

    Ok(Json(json!({
        "player": player_view(&player, admin),
        "summary": {
            "events": events,
            "wins": wins,
            "cashes": cashes,
            "points": points,
            "spent_cents": spent,
            "won_cents": won,
            "net_cents": won - spent,
            "bounties_won": bounties,
        },
        "history": history,
    })))
}

// ---------------------------------------------------------------------------
// Profiles
// ---------------------------------------------------------------------------

pub async fn list_profiles(State(state): State<AppState>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let profiles = db::list_profiles(&conn).map_err(internal)?;
    Ok(Json(json!({"profiles": profiles})))
}

pub async fn get_profile(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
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

/// Validate the untyped `payout_structure` JSON. It is stored verbatim
/// and later rendered on the public structure sheet, so anything that
/// is not a plain number must never reach the database (stored XSS
/// via a crafted import file). Custom percents are percentages by
/// place: finite, 0–100 each, at least one positive, summing to at
/// most 100 (the payout math normalizes a smaller sum to 100).
fn validate_payout_structure(value: &Value) -> Result<(), ApiError> {
    let obj = value
        .as_object()
        .ok_or_else(|| bad("payout_structure must be an object"))?;
    if obj.keys().any(|k| !matches!(k.as_str(), "mode" | "percents")) {
        return Err(bad("payout_structure has unknown fields"));
    }
    let mode = match obj.get("mode") {
        None => "auto",
        Some(Value::String(mode)) if matches!(mode.as_str(), "auto" | "custom") => mode.as_str(),
        Some(_) => return Err(bad("payout_structure.mode must be \"auto\" or \"custom\"")),
    };
    match obj.get("percents") {
        None if mode == "custom" => {
            Err(bad("custom payout_structure needs a percents list"))
        }
        None => Ok(()),
        Some(percents) => {
            let percents = percents
                .as_array()
                .ok_or_else(|| bad("payout_structure.percents must be a list of numbers"))?;
            if percents.is_empty() || percents.len() > 100 {
                return Err(bad(
                    "payout_structure.percents needs between 1 and 100 places",
                ));
            }
            let mut sum = 0.0;
            for percent in percents {
                let percent = percent.as_f64().filter(|p| p.is_finite()).ok_or_else(|| {
                    bad("payout_structure.percents must be a list of numbers")
                })?;
                if !(0.0..=100.0).contains(&percent) {
                    return Err(bad("payout percentages must be between 0 and 100"));
                }
                sum += percent;
            }
            if sum <= 0.0 || sum > 100.0 + 1e-9 {
                return Err(bad(
                    "payout percentages must add up to more than 0 and at most 100",
                ));
            }
            Ok(())
        }
    }
}

/// Validate the untyped `points_formula` JSON the same way: a known
/// `type` and finite, non-negative numeric parameters only. The cap
/// keeps points arithmetic finite (a huge `base` used to produce
/// infinite points that serialized as JSON null).
fn validate_points_formula(value: &Value) -> Result<(), ApiError> {
    let obj = value
        .as_object()
        .ok_or_else(|| bad("points_formula must be an object"))?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "type" | "participation" | "base" | "points" | "first" | "decay"
        )
    }) {
        return Err(bad("points_formula has unknown fields"));
    }
    let kind = match obj.get("type") {
        None => "sqrt",
        Some(Value::String(kind))
            if matches!(kind.as_str(), "sqrt" | "inverse" | "table" | "linear") =>
        {
            kind.as_str()
        }
        Some(_) => {
            return Err(bad(
                "points_formula.type must be \"sqrt\", \"inverse\", \"table\" or \"linear\"",
            ))
        }
    };
    let number = |key: &str| -> Result<(), ApiError> {
        match obj.get(key) {
            None => Ok(()),
            Some(v) => match v.as_f64().filter(|n| n.is_finite()) {
                Some(n) if (0.0..=1_000_000.0).contains(&n) => Ok(()),
                _ => Err(bad(format!(
                    "points_formula.{key} must be a number between 0 and 1000000"
                ))),
            },
        }
    };
    for key in ["participation", "base", "first", "decay"] {
        number(key)?;
    }
    match obj.get("points") {
        None if kind == "table" => Err(bad("table points_formula needs a points list")),
        None => Ok(()),
        Some(points) => {
            let points = points
                .as_array()
                .ok_or_else(|| bad("points_formula.points must be a list of numbers"))?;
            if points.is_empty() || points.len() > 100 {
                return Err(bad(
                    "points_formula.points needs between 1 and 100 places",
                ));
            }
            if points.iter().any(|p| {
                !matches!(p.as_f64().filter(|n| n.is_finite()), Some(n) if (0.0..=1_000_000.0).contains(&n))
            }) {
                return Err(bad(
                    "points_formula.points must be numbers between 0 and 1000000",
                ));
            }
            Ok(())
        }
    }
}

fn tournament_structure(
    body: &Value,
    defaults: Settings,
    inherited_levels: Vec<db::Level>,
) -> Result<(Settings, Vec<db::Level>), ApiError> {
    // Overlay only supplied settings. All other values inherit the profile.
    let mut settings = json!(defaults);
    for (key, value) in settings.as_object_mut().unwrap() {
        if let Some(v) = body.get(key) {
            *value = v.clone();
        }
    }
    let s: Settings = serde_json::from_value(settings).map_err(|e| bad(e.to_string()))?;
    validate_payout_structure(&s.payout_structure)?;
    validate_points_formula(&s.points_formula)?;
    if [
        s.buyin_cents,
        s.starting_stack,
        s.promo_cents,
        s.bounty_cents,
        s.reentry_cost_cents,
        s.reentry_chips,
        s.reentry_max,
        s.reentry_until_level,
        s.rebuy_cost_cents,
        s.rebuy_chips,
        s.rebuy_max,
        s.rebuy_until_level,
        s.addon_cost_cents,
        s.addon_chips,
    ]
    .iter()
    .any(|&v| v < 0)
        || s.promo_cents > s.buyin_cents - s.bounty_cents
    {
        return Err(bad(
            "Check amounts, stacks and limits. Bounty and promo must fit within the buy-in.",
        ));
    }
    let mut levels = match body.get("levels") {
        Some(value) => serde_json::from_value(value.clone())
            .map_err(|e| bad(format!("Invalid levels: {e}")))?,
        None => inherited_levels,
    };
    let mut play_count = 0;
    for (i, l) in levels.iter_mut().enumerate() {
        l.level_no = i as i64 + 1;
        if !(1..=i32::MAX as i64).contains(&l.duration_secs) {
            return Err(bad(format!("Row {} needs a positive duration", l.level_no)));
        }
        if l.is_break {
            l.small_blind = 0;
            l.big_blind = 0;
            l.ante = 0;
        } else {
            play_count += 1;
            if l.small_blind < 0 || l.big_blind <= 0 || l.big_blind < l.small_blind || l.ante < 0 {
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
    if (options.progressive || options.mystery)
        && (s.bounty_cents == 0
            || (s.reentry_enabled && s.reentry_cost_cents < s.bounty_cents + s.promo_cents))
    {
        return Err(bad("Knockouts need a funded bounty on each entry"));
    }
    if !matches!(options.seats_per_table, 0 | 2..=12) {
        return Err(bad("Choose 2–12 seats per table or turn seating off"));
    }
    if !(0.5..=2.0).contains(&options.voice_rate) {
        return Err(bad("Voice rate must be between 0.5 and 2.0"));
    }
    if !(3..=120).contains(&options.panel_interval_secs) {
        return Err(bad("Panel interval must be between 3 and 120 seconds"));
    }
    validate_appearance(options)?;
    let mut values = std::collections::HashSet::new();
    for chip in &options.chips {
        if chip.value <= 0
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
    let notes = body
        .get("notes")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let (s, levels) = tournament_structure(body, Settings::default(), Vec::new())?;
    let profile_id = match id {
        Some(pid) => {
            let n = conn
                .execute(
                    "UPDATE profiles SET name=?1, notes=?2, game=?3, buyin_cents=?4, starting_stack=?5, \
                     bounty_cents=?6, promo_cents=?7, rebuy_enabled=?8, rebuy_cost_cents=?9, rebuy_chips=?10, rebuy_max=?11, \
                     rebuy_until_level=?12, reentry_enabled=?13, reentry_cost_cents=?14, reentry_chips=?15, \
                     reentry_max=?16, reentry_until_level=?17, addon_enabled=?18, addon_cost_cents=?19, \
                     addon_chips=?20, payout_structure=?21, points_formula=?22, registration_until_level=?23, options=?24 WHERE id=?25",
                    params![
                        name, notes, s.game, s.buyin_cents, s.starting_stack, s.bounty_cents,
                        s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents, s.rebuy_chips,
                        s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
                        s.reentry_cost_cents, s.reentry_chips, s.reentry_max,
                        s.reentry_until_level, s.addon_enabled as i64, s.addon_cost_cents,
                        s.addon_chips, s.payout_structure.to_string(),
                        s.points_formula.to_string(), s.registration_until_level, json!(s.options).to_string(), pid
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
                 addon_enabled, addon_cost_cents, addon_chips, payout_structure, points_formula, registration_until_level, options) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24)",
                params![
                    name, notes, s.game, s.buyin_cents, s.starting_stack, s.bounty_cents,
                    s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents, s.rebuy_chips,
                    s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
                    s.reentry_cost_cents, s.reentry_chips, s.reentry_max,
                    s.reentry_until_level, s.addon_enabled as i64, s.addon_cost_cents,
                    s.addon_chips, s.payout_structure.to_string(),
                    s.points_formula.to_string(), s.registration_until_level, json!(s.options).to_string()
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
    let conn = state.db.lock().unwrap();
    let id = write_profile(&conn, None, &body)?;
    let profile = db::get_profile(&conn, id).map_err(internal)?;
    Ok(Json(json!({"profile": profile})))
}

pub async fn update_profile(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock().unwrap();
    write_profile(&conn, Some(id), &body)?;
    let profile = db::get_profile(&conn, id).map_err(internal)?;
    Ok(Json(json!({"profile": profile})))
}

pub async fn duplicate_profile(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let profile = db::get_profile(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("profile not found"))?;
    let mut body = serde_json::to_value(&profile).map_err(|e| internal(e.into()))?;
    body["name"] = json!(format!("{} (copy)", profile.name));
    let new_id = write_profile(&conn, None, &body)?;
    let profile = db::get_profile(&conn, new_id).map_err(internal)?;
    Ok(Json(json!({"profile": profile})))
}

pub async fn delete_profile(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let n = conn
        .execute("DELETE FROM profiles WHERE id = ?1", params![id])
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("profile not found"));
    }
    Ok(Json(json!({"ok": true})))
}

// ---------------------------------------------------------------------------
// Seasons + standings
// ---------------------------------------------------------------------------

pub async fn list_seasons(State(state): State<AppState>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let seasons = db::list_seasons(&conn).map_err(internal)?;
    Ok(Json(json!({"seasons": seasons})))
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
            validate_points_formula(v)?;
            Some(v.to_string())
        }
    };
    let best_n = body
        .get("best_n_results")
        .and_then(|v| v.as_i64())
        .unwrap_or(0);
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
    let conn = state.db.lock().unwrap();
    let id = write_season(&conn, None, &body)?;
    let season = db::get_season(&conn, id).map_err(internal)?;
    Ok(Json(json!({"season": season})))
}

pub async fn update_season(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.db.lock().unwrap();
    write_season(&conn, Some(id), &body)?;
    let season = db::get_season(&conn, id).map_err(internal)?;
    Ok(Json(json!({"season": season})))
}

pub async fn delete_season(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let n = conn
        .execute("DELETE FROM seasons WHERE id = ?1", params![id])
        .map_err(|e| internal(e.into()))?;
    if n == 0 {
        return Err(not_found("season not found"));
    }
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
                (SELECT COALESCE(SUM(amount_cents),0) FROM entries e \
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
        a.points_list.push(points);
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
        a.spent += spent;
        a.won += payout + bounty;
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
                "net_cents": a.won - a.spent,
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

pub async fn get_standings(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let season = db::get_season(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("season not found"))?;
    let standings = season_standings(&conn, id).map_err(internal)?;
    // Tournaments in the season, for the standings page.
    let tournaments: Vec<Value> = db::list_tournaments(&conn)
        .map_err(internal)?
        .into_iter()
        .filter(|t| t.season_id == Some(id))
        .map(|t| {
            json!({
                "id": t.id, "name": t.name, "game": t.settings.game,
                "scheduled_at": t.scheduled_at, "status": t.status,
            })
        })
        .collect();
    Ok(Json(json!({
        "season": season,
        "standings": standings,
        "tournaments": tournaments,
    })))
}

// ---------------------------------------------------------------------------
// CSV exports (public, like the standings/results they mirror)
// ---------------------------------------------------------------------------

fn csv_field(value: &str) -> String {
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

/// Cents as a plain decimal for spreadsheets: 12345 -> "123.45".
fn csv_money(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.abs();
    format!("{sign}{}.{:02}", abs / 100, abs % 100)
}

fn csv_response(filename: String, body: String) -> Response {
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

fn slug(name: &str) -> String {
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
    let players = state::player_rows(conn, tournament_id)?;
    let mut rows: Vec<&Value> = players.iter().collect();
    rows.sort_by(|a, b| {
        let finish = |p: &Value| p["finish_position"].as_i64().unwrap_or(i64::MAX);
        finish(a).cmp(&finish(b)).then_with(|| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .cmp(b["name"].as_str().unwrap_or(""))
        })
    });
    let mut out =
        String::from("finish,player,entries,spent,prize,bounties_won,bounty_amount,points,net\n");
    for p in rows {
        let spent = p["spent_cents"].as_i64().unwrap_or(0);
        let prize = p["payout_cents"].as_i64().unwrap_or(0);
        let bounty = p["bounty_cents"].as_i64().unwrap_or(0);
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{},{}\n",
            p["finish_position"]
                .as_i64()
                .map(|n| n.to_string())
                .unwrap_or_default(),
            csv_field(p["name"].as_str().unwrap_or("")),
            p["entries"].as_i64().unwrap_or(0),
            csv_money(spent),
            csv_money(prize),
            p["bounties_won"].as_i64().unwrap_or(0),
            csv_money(bounty),
            p["points"].as_f64().unwrap_or(0.0),
            csv_money(prize + bounty - spent),
        ));
    }
    Ok(Some(out))
}

pub async fn tournament_results_csv(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let conn = state.db.lock().unwrap();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    let body = results_csv(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    Ok(csv_response(format!("{}-results.csv", slug(&t.name)), body))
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
    let conn = state.db.lock().unwrap();
    let season = db::get_season(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("season not found"))?;
    let body = standings_csv(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("season not found"))?;
    Ok(csv_response(
        format!("{}-standings.csv", slug(&season.name)),
        body,
    ))
}

// ---------------------------------------------------------------------------
// Tournaments
// ---------------------------------------------------------------------------

pub async fn list_tournaments(State(state): State<AppState>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let tournaments = db::list_tournaments(&conn).map_err(internal)?;
    let mut out = Vec::new();
    for t in &tournaments {
        let agg = state::aggregates(&conn, t.id).map_err(internal)?;
        out.push(json!({
            "id": t.id, "name": t.name, "game": t.settings.game,
            "scheduled_at": t.scheduled_at, "status": t.status,
            "season_id": t.season_id, "profile_id": t.profile_id,
            "buyin_cents": t.settings.buyin_cents,
            "bounty_cents": t.settings.bounty_cents,
            "promo_cents": t.settings.promo_cents,
            "entries": agg.entries(),
            "players_remaining": agg.players_remaining,
        }));
    }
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
    let season_id = body.get("season_id").and_then(|v| v.as_i64());
    let scheduled_at = body
        .get("scheduled_at")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let conn = state.db.lock().unwrap();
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
    let (mut s, levels) = tournament_structure(&body, profile.settings, profile.levels)?;
    let conn = conn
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
    Ok(Json(json!({"tournament": t})))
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
         addon_chips, payout_structure, points_formula, current_level, created_at, registration_until_level, options) \
         VALUES (?1,?2,?3,?4,'scheduled',?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,1,?25,?26,?27)",
        params![
            profile_id, season_id, name, scheduled_at, s.game, s.buyin_cents, s.starting_stack,
            s.bounty_cents, s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents,
            s.rebuy_chips, s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
            s.reentry_cost_cents, s.reentry_chips, s.reentry_max, s.reentry_until_level,
            s.addon_enabled as i64, s.addon_cost_cents, s.addon_chips,
            s.payout_structure.to_string(), s.points_formula.to_string(), created_at, s.registration_until_level, json!(s.options).to_string()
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
    let conn = state.db.lock().unwrap();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    let state_json = state::state_for(&conn, &t).map_err(internal)?;
    Ok(Json(json!({"tournament": t, "state": state_json})))
}

pub async fn get_state(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    match state::tournament_state(&conn, id).map_err(internal)? {
        Some(s) => Ok(Json(s)),
        None => Err(not_found("tournament not found")),
    }
}

pub async fn delete_tournament(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let t = db::get_tournament(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("tournament not found"))?;
    if t.status == "running" || t.status == "paused" {
        return Err(conflict("cannot delete a live tournament; cancel it first"));
    }
    conn.execute("DELETE FROM tournaments WHERE id = ?1", params![id])
        .map_err(|e| internal(e.into()))?;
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
}

fn max_level(conn: &Connection, tournament_id: i64) -> i64 {
    conn.query_row(
        "SELECT COALESCE(MAX(level_no),1) FROM tournament_levels WHERE tournament_id = ?1",
        params![tournament_id],
        |r| r.get(0),
    )
    .unwrap_or(1)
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
        let conn = state.db.lock().unwrap();
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        if t.status == "finished" || t.status == "cancelled" {
            return Err(conflict(format!("tournament is {}", t.status)));
        }

        match action.as_str() {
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
                        let remaining = t.level_ends_at.map(|e| (e - now).max(0)).unwrap_or(0);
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
                    let remaining = t
                        .paused_remaining_secs
                        .unwrap_or_else(|| level_duration(&conn, id, t.current_level));
                    conn.execute(
                        "UPDATE tournaments SET status='running', level_ends_at=?1, \
                         paused_remaining_secs=NULL, hand_for_hand=0 WHERE id=?2",
                        params![now + remaining, id],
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
                    "UPDATE tournaments SET h4h_hands=h4h_hands+1 WHERE id=?1",
                    params![id],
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
                let remaining = t
                    .paused_remaining_secs
                    .unwrap_or_else(|| level_duration(&conn, id, t.current_level));
                conn.execute(
                    "UPDATE tournaments SET status='running', level_ends_at=?1, paused_remaining_secs=NULL WHERE id=?2",
                    params![now + remaining, id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "pause" => {
                if t.status != "running" {
                    return Err(conflict("clock is not running"));
                }
                let remaining = t.level_ends_at.map(|e| (e - now).max(0)).unwrap_or(0);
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
                let remaining = t
                    .paused_remaining_secs
                    .unwrap_or_else(|| level_duration(&conn, id, t.current_level));
                conn.execute(
                    "UPDATE tournaments SET status='running', level_ends_at=?1, paused_remaining_secs=NULL WHERE id=?2",
                    params![now + remaining, id],
                )
                .map_err(|e| internal(e.into()))?;
            }
            "next_level" | "prev_level" | "set_level" => {
                let target = match action.as_str() {
                    "next_level" => (t.current_level + 1).min(max_level(&conn, id)),
                    "prev_level" => (t.current_level - 1).max(1),
                    _ => body
                        .get("level")
                        .and_then(|v| v.as_i64())
                        .ok_or_else(|| bad("level is required"))?
                        .clamp(1, max_level(&conn, id)),
                };
                let duration = level_duration(&conn, id, target);
                match t.status.as_str() {
                    "running" => conn.execute(
                        "UPDATE tournaments SET current_level=?1, level_ends_at=?2 WHERE id=?3",
                        params![target, now + duration, id],
                    ),
                    "paused" => conn.execute(
                        "UPDATE tournaments SET current_level=?1, paused_remaining_secs=?2 WHERE id=?3",
                        params![target, duration, id],
                    ),
                    _ => conn.execute(
                        "UPDATE tournaments SET current_level=?1 WHERE id=?2",
                        params![target, id],
                    ),
                }
                .map_err(|e| internal(e.into()))?;
            }
            "adjust_seconds" => {
                let delta = body
                    .get("seconds")
                    .and_then(|v| v.as_i64())
                    .ok_or_else(|| bad("seconds is required"))?;
                match t.status.as_str() {
                    "running" => {
                        let ends = t.level_ends_at.unwrap_or(now);
                        conn.execute(
                            "UPDATE tournaments SET level_ends_at=?1 WHERE id=?2",
                            params![(ends + delta).max(now), id],
                        )
                    }
                    "paused" => {
                        let remaining = t.paused_remaining_secs.unwrap_or(0);
                        conn.execute(
                            "UPDATE tournaments SET paused_remaining_secs=?1 WHERE id=?2",
                            params![(remaining + delta).max(0), id],
                        )
                    }
                    _ => return Err(conflict("clock is not running or paused")),
                }
                .map_err(|e| internal(e.into()))?;
            }
            "cancel" => {
                conn.execute(
                    "UPDATE tournaments SET status='cancelled', level_ends_at=NULL, hand_for_hand=0 WHERE id=?1",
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

fn add_entry(
    conn: &Connection,
    tournament_id: i64,
    player_id: i64,
    kind: &str,
    amount_cents: i64,
    chips: i64,
) -> Result<(), ApiError> {
    conn.execute(
        "INSERT INTO entries (tournament_id, player_id, kind, amount_cents, chips, created_at) \
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            tournament_id,
            player_id,
            kind,
            amount_cents,
            chips,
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
                    "INSERT INTO players (name, created_at) VALUES (?1, ?2)",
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
        let mut db = state.db.lock().unwrap();
        let conn = db.transaction()?;
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;

        ensure_registration(&conn, &t)?;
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
        let mut db = state.db.lock().unwrap();
        let conn = db.transaction()?;
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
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
                )?;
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
                // this). A progressive bounty resets to the starting
                // head value; the surrendered head value leaves play
                // with the old stack.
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
                let recorded: i64 = conn
                    .query_row(
                        "SELECT chip_count FROM results \
                         WHERE tournament_id = ?1 AND player_id = ?2",
                        params![id, player_id],
                        |r| r.get(0),
                    )
                    .map_err(|e| internal(e.into()))?;
                let surrendered = if recorded > 0 {
                    recorded
                } else {
                    s.starting_stack
                };
                add_entry(
                    &conn,
                    id,
                    player_id,
                    "surrender",
                    s.reentry_cost_cents,
                    s.reentry_chips - surrendered,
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
                )?;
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
    let hunter = body.get("eliminated_by_player_id").and_then(|v| v.as_i64());

    {
        let mut db = state.db.lock().unwrap();
        let conn = db.transaction()?;
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;

        let alive: Option<i64> = conn
            .query_row(
                "SELECT alive FROM results WHERE tournament_id = ?1 AND player_id = ?2",
                params![id, player_id],
                |r| r.get(0),
            )
            .ok();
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
                .ok();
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

        conn.execute(
            "UPDATE results SET alive=0, seat=0, chip_count=0, finish_position=?1, eliminated_by_player_id=?2, busted_at=?3, bust_order=(SELECT COALESCE(MAX(bust_order),0)+1 FROM results WHERE tournament_id=?4) \
             WHERE tournament_id=?4 AND player_id=?5",
            params![alive_count, hunter, db::now_secs(), id, player_id],
        )
        .map_err(|e| internal(e.into()))?;

        if let Some(h) = hunter.filter(|_| t.settings.bounty_cents > 0) {
            let (cash, carry) = if t.settings.options.mystery {
                let entries = state::aggregates(&conn, id).map_err(internal)?.entries();
                let draws = state::mystery_draws(&conn, id)?;
                let pool = state::remaining_prizes(&t, entries, &draws).map_err(conflict)?;
                let count = pool.values().sum::<i64>();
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
                    .unwrap()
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
            conn.execute("UPDATE results SET head_cents=head_cents+?1 WHERE tournament_id=?2 AND player_id=?3",params![carry,id,h])?;
            conn.execute("INSERT INTO bounty_events (tournament_id,hunter_player_id,victim_player_id,amount_cents,carried_cents,created_at) VALUES (?1,?2,?3,?4,?5,?6)",params![id,h,player_id,cash,carry,db::now_secs()])?;
        }
        desk::balance(&conn, id, t.settings.options.seats_per_table, false)?;
        conn.commit()?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn undo_bust(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    {
        let mut db = state.db.lock().unwrap();
        let conn = db.transaction()?;
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;

        // Most recent bust that hasn't been undone / re-entered.
        let victim: Option<i64> = conn
            .query_row(
                "SELECT player_id FROM results \
                 WHERE tournament_id = ?1 AND alive = 0 AND busted_at IS NOT NULL \
                 ORDER BY bust_order DESC, busted_at DESC, id DESC LIMIT 1",
                params![id],
                |r| r.get(0),
            )
            .ok();
        let victim = victim.ok_or_else(|| conflict("no bust to undo"))?;

        conn.execute(
            "UPDATE results SET alive=1, finish_position=NULL, eliminated_by_player_id=NULL, busted_at=NULL \
             WHERE tournament_id=?1 AND player_id=?2",
            params![id, victim],
        )
        .map_err(|e| internal(e.into()))?;
        if t.settings.options.progressive {
            let (last,hunter,carry):(i64,i64,i64)=conn.query_row("SELECT victim_player_id,hunter_player_id,carried_cents FROM bounty_events WHERE tournament_id=?1 ORDER BY id DESC LIMIT 1",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            if last != victim {
                return Err(conflict("Cannot undo across a progressive re-entry"));
            }
            conn.execute("UPDATE results SET head_cents=head_cents-?1 WHERE tournament_id=?2 AND player_id=?3",params![carry,id,hunter])?;
        }
        // Remove the bounty event from that bust, if any.
        conn.execute(
            "DELETE FROM bounty_events WHERE id = ( \
                SELECT id FROM bounty_events WHERE tournament_id=?1 AND victim_player_id=?2 \
                ORDER BY created_at DESC, id DESC LIMIT 1)",
            params![id, victim],
        )
        .map_err(|e| internal(e.into()))?;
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
    if position < 1 {
        return Err(bad("position must be >= 1"));
    }
    {
        let mut db = state.db.lock().unwrap();
        let conn = db.transaction()?;
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;
        if t.settings.options.progressive || t.settings.options.mystery {
            return Err(conflict("Record each knockout to settle bounties"));
        }
        let n = conn
            .execute(
                "UPDATE results SET finish_position=?1, alive=0, seat=0 WHERE tournament_id=?2 AND player_id=?3",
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
fn finalize_tournament(conn: &Connection, t: &db::Tournament) -> Result<(), ApiError> {
    let conn = conn.unchecked_transaction()?;
    let unpositioned: Vec<i64> = {
        let mut stmt = conn
            .prepare(
                "SELECT player_id FROM results \
                 WHERE tournament_id = ?1 AND finish_position IS NULL",
            )
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![t.id], |r| r.get::<_, i64>(0))
            .map_err(|e| internal(e.into()))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| internal(e.into()))?
    };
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
        let taken: Vec<i64> = {
            let mut stmt = conn
                .prepare(
                    "SELECT finish_position FROM results \
                     WHERE tournament_id = ?1 AND finish_position IS NOT NULL",
                )
                .map_err(|e| internal(e.into()))?;
            let rows = stmt
                .query_map(params![t.id], |r| r.get::<_, i64>(0))
                .map_err(|e| internal(e.into()))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|e| internal(e.into()))?
        };
        let mut pos = 1;
        while taken.contains(&pos) {
            pos += 1;
        }
        conn.execute(
            "UPDATE results SET finish_position=?1, alive=0 WHERE tournament_id=?2 AND player_id=?3",
            params![pos, t.id, unpositioned[0]],
        )
        .map_err(|e| internal(e.into()))?;
    }

    // Check for duplicate positions.
    let dupes: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM (SELECT finish_position FROM results \
             WHERE tournament_id = ?1 GROUP BY finish_position HAVING COUNT(*) > 1)",
            params![t.id],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?;
    if dupes > 0 {
        return Err(conflict(
            "duplicate finish positions; fix them before finalizing",
        ));
    }

    let agg = state::aggregates(&conn, t.id).map_err(internal)?;
    if agg.unique_players == 0 {
        return Err(conflict("no players registered"));
    }
    let (prize_pool, _, _) = money::pools(
        agg.total_amount_cents,
        agg.entries(),
        t.settings.bounty_cents,
        t.settings.promo_cents,
    );
    let percents = money::payout_percents(&t.settings.payout_structure, agg.entries());
    let payouts = money::compute_payouts(prize_pool, &percents);

    let results: Vec<(i64, i64, i64)> = {
        let mut stmt = conn
            .prepare(
                "SELECT player_id, finish_position, deal_payout_cents \
                 FROM results WHERE tournament_id = ?1",
            )
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![t.id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(|e| internal(e.into()))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| internal(e.into()))?
    };

    let final_envelope = if t.settings.options.mystery {
        let draws = state::mystery_draws(&conn, t.id)?;
        let pool = state::remaining_prizes(t, agg.entries(), &draws).map_err(conflict)?;
        if pool.values().sum::<i64>() != 1 {
            return Err(conflict("Expected one final mystery prize"));
        }
        *pool.keys().next().unwrap()
    } else {
        0
    };
    for (player_id, place, deal_payout) in results {
        // An applied deal overrides the payout table for that player.
        let payout = if deal_payout >= 0 {
            deal_payout
        } else {
            payouts.get((place - 1) as usize).copied().unwrap_or(0)
        };
        let bounty_won: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(amount_cents),0) FROM bounty_events \
                 WHERE tournament_id = ?1 AND hunter_player_id = ?2",
                params![t.id, player_id],
                |r| r.get(0),
            )
            .map_err(|e| internal(e.into()))?;
        let bounty_won = if t.settings.options.mystery && place == 1 {
            bounty_won + final_envelope
        } else if t.settings.options.progressive && place == 1 {
            bounty_won
                + conn.query_row(
                    "SELECT head_cents FROM results WHERE tournament_id=?1 AND player_id=?2",
                    params![t.id, player_id],
                    |r| r.get::<_, i64>(0),
                )?
        } else {
            bounty_won
        };
        let points = money::points_for(&t.settings.points_formula, agg.entries(), place);
        conn.execute(
            "UPDATE results SET payout_cents=?1, bounty_cents=?2, points=?3, alive=0 \
             WHERE tournament_id=?4 AND player_id=?5",
            params![payout, bounty_won, points, t.id, player_id],
        )
        .map_err(|e| internal(e.into()))?;
    }

    conn.execute(
        "UPDATE tournaments SET status='finished', level_ends_at=NULL, \
         paused_remaining_secs=NULL, hand_for_hand=0, finished_at=?1 WHERE id=?2",
        params![db::now_secs(), t.id],
    )
    .map_err(|e| internal(e.into()))?;
    conn.commit()?;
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
        let mut db = state.db.lock().unwrap();
        let conn = db.transaction()?;
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;
        let counts = body
            .get("counts")
            .and_then(|v| v.as_array())
            .ok_or_else(|| bad("counts array is required"))?;
        for entry in counts {
            let player_id = entry
                .get("player_id")
                .and_then(|v| v.as_i64())
                .ok_or_else(|| bad("player_id is required"))?;
            let chips = entry
                .get("chips")
                .and_then(|v| v.as_i64())
                .filter(|c| *c >= 0)
                .ok_or_else(|| bad("chips must be zero or more"))?;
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
    let alive: Vec<&Value> = players.iter().filter(|p| p["alive"] == true).collect();
    if alive.len() < 2 {
        return Err(conflict("a deal needs at least two players still in"));
    }
    let missing: Vec<&str> = alive
        .iter()
        .filter(|p| p["chip_count"].as_i64().unwrap_or(0) <= 0)
        .map(|p| p["name"].as_str().unwrap_or("?"))
        .collect();
    if !missing.is_empty() {
        return Err(conflict(format!(
            "record chip counts first — missing: {}",
            missing.join(", ")
        )));
    }
    let stacks: Vec<i64> = alive
        .iter()
        .map(|p| p["chip_count"].as_i64().unwrap_or(0))
        .collect();
    let agg = state::aggregates(conn, t.id).map_err(internal)?;
    let (prize_pool, _, _) = money::pools(
        agg.total_amount_cents,
        agg.entries(),
        t.settings.bounty_cents,
        t.settings.promo_cents,
    );
    let percents = money::payout_percents(&t.settings.payout_structure, agg.entries());
    let table = money::compute_payouts(prize_pool, &percents);
    // Places already paid out to busted players are gone; the remaining
    // players split the top `alive` prizes.
    let remaining: Vec<i64> = (0..alive.len())
        .map(|i| table.get(i).copied().unwrap_or(0))
        .collect();
    let remaining_pool: i64 = remaining.iter().sum();
    let icm = money::icm_equities(&stacks, &remaining).ok_or_else(|| {
        conflict("ICM is exact up to 12 players; record counts at the final table")
    })?;
    let total_chips: i64 = stacks.iter().sum();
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
                "player_id": p["player_id"],
                "name": p["name"],
                "chips": stacks[i],
                "icm_cents": icm_rounded[i],
                "chip_chop_cents": chop_rounded[i],
                "even_cents": even_rounded[i],
            })
        })
        .collect();
    Ok(json!({
        "remaining_pool_cents": remaining_pool,
        "remaining_payouts_cents": remaining,
        "total_chips": total_chips,
        "players": rows,
        "bounties_excluded": t.settings.bounty_cents > 0,
        "can_apply": !t.settings.options.progressive && !t.settings.options.mystery,
    }))
}

pub async fn get_deal(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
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
        let conn = state.db.lock().unwrap();
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;
        if t.settings.options.progressive || t.settings.options.mystery {
            return Err(conflict(
                "deals cannot be applied with progressive or mystery bounties; \
                 the calculator is a guide only",
            ));
        }
        let proposal = deal_proposal(&conn, &t)?;
        let mut rows: Vec<&Value> = proposal["players"].as_array().unwrap().iter().collect();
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
        for (i, row) in rows.iter().enumerate() {
            conn.execute(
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
        finalize_tournament(&conn, &t)?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn generate_structure(Json(params): Json<structure::GenerateParams>) -> ApiResult {
    let generated = structure::generate(&params).map_err(bad)?;
    Ok(Json(
        serde_json::to_value(generated).map_err(|e| internal(e.into()))?,
    ))
}

pub async fn finalize(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    {
        let conn = state.db.lock().unwrap();
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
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
        let conn = app.db.lock().unwrap();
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
        let pid = write_profile(&app.db.lock().unwrap(), None, &body).unwrap();
        let id = create(&app, json!({"profile_id":pid})).await;
        body["registration_until_level"] = json!(0);
        write_profile(&app.db.lock().unwrap(), Some(pid), &body).unwrap();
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
                validate_payout_structure(&bad_payout).is_err(),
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
                validate_payout_structure(&good_payout).is_ok(),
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
                validate_points_formula(&bad_points).is_err(),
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
                validate_points_formula(&good_points).is_ok(),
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
        let mut prizes: Vec<_> = state::mystery_draws(&app.db.lock().unwrap(), id)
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
            let conn = app.db.lock().unwrap();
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
        // (fresh 25k replaces an assumed 25k surrendered stack).
        assert_eq!(after["prize_pool_cents"], 4 * 3700);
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

        let conn = app.db.lock().unwrap();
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
        let Json(done) = apply_deal(State(app.clone()), Path(id), Json(json!({"method":"icm"})))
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
            db::get_profile(&app.db.lock().unwrap(), 1)
                .unwrap()
                .unwrap()
                .settings
                .options
                .brand,
            ""
        );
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
        let Json(dash) = dashboard(State(app.clone())).await.unwrap();
        let profiles = dash["profiles"].as_array().unwrap();
        assert!(!profiles.is_empty());
        assert!(profiles[0]["buyin_cents"].as_i64().unwrap() > 0);
        assert!(profiles[0].get("bounty_cents").is_some());
        assert!(profiles[0].get("promo_cents").is_some());
    }
}
