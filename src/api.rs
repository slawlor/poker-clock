//! JSON API + admin auth. Admin HTML pages drive these endpoints via fetch.

use crate::db::{self, Settings};
use crate::money;
use crate::state::{self, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Json, Response};
use rusqlite::{params, Connection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;

type ApiResult = Result<Json<Value>, ApiError>;

pub struct ApiError(StatusCode, String);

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
// Admin PIN auth (LAN-grade; only active when ADMIN_PIN is set)
// ---------------------------------------------------------------------------

pub fn is_admin(state: &AppState, headers: &HeaderMap) -> bool {
    match &state.admin_pin {
        None => true,
        Some(pin) => headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok())
            .map(|cookies| {
                cookies.split(';').any(|c| {
                    let c = c.trim();
                    c.strip_prefix("admin_pin=")
                        .map(|v| v == pin.as_str())
                        .unwrap_or(false)
                })
            })
            .unwrap_or(false),
    }
}

fn require_admin(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    if is_admin(state, headers) {
        Ok(())
    } else {
        Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "admin PIN required".into(),
        ))
    }
}

#[derive(Deserialize)]
pub struct LoginBody {
    pin: String,
}

pub async fn login(
    State(state): State<AppState>,
    Json(body): Json<LoginBody>,
) -> Result<Response, ApiError> {
    match &state.admin_pin {
        None => Ok(Json(json!({"ok": true, "pin_required": false})).into_response()),
        Some(pin) if *pin == body.pin => {
            let cookie = format!(
                "admin_pin={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000",
                body.pin
            );
            Ok(([(header::SET_COOKIE, cookie)], Json(json!({"ok": true}))).into_response())
        }
        Some(_) => Err(ApiError(StatusCode::UNAUTHORIZED, "wrong PIN".into())),
    }
}

// ---------------------------------------------------------------------------
// Dashboard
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
    let (season_json, standings) = match seasons.first() {
        Some(s) => (
            json!({"id": s.id, "name": s.name}),
            season_standings(&conn, s.id).map_err(internal)?,
        ),
        None => (Value::Null, Vec::new()),
    };

    Ok(Json(json!({
        "live": live,
        "upcoming": upcoming,
        "recent": recent,
        "season": season_json,
        "standings_top": standings.into_iter().take(10).collect::<Vec<_>>(),
    })))
}

// ---------------------------------------------------------------------------
// Players
// ---------------------------------------------------------------------------

pub async fn list_players(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
) -> ApiResult {
    let conn = state.db.lock().unwrap();
    let include_inactive = q.get("all").map(|v| v == "1").unwrap_or(false);
    let players = db::list_players(&conn, include_inactive).map_err(internal)?;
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

pub async fn create_player(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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

pub async fn get_player(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.db.lock().unwrap();
    match db::get_player(&conn, id).map_err(internal)? {
        Some(p) => Ok(Json(json!({"player": p}))),
        None => Err(not_found("player not found")),
    }
}

pub async fn update_player(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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

pub async fn delete_player(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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

pub async fn player_stats(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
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
                     WHERE e.tournament_id = t.id AND e.player_id = ?1 AND e.kind IN ('buyin','reentry')) AS entries \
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
        "player": player,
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

fn write_profile(conn: &Connection, id: Option<i64>, body: &Value) -> Result<i64, ApiError> {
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
    let s = Settings::from_json(body);
    let levels = body
        .get("levels")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if levels.is_empty() {
        return Err(bad("profile needs at least one level"));
    }

    let profile_id = match id {
        Some(pid) => {
            let n = conn
                .execute(
                    "UPDATE profiles SET name=?1, notes=?2, game=?3, buyin_cents=?4, starting_stack=?5, \
                     bounty_cents=?6, promo_cents=?7, rebuy_enabled=?8, rebuy_cost_cents=?9, rebuy_chips=?10, rebuy_max=?11, \
                     rebuy_until_level=?12, reentry_enabled=?13, reentry_cost_cents=?14, reentry_chips=?15, \
                     reentry_max=?16, reentry_until_level=?17, addon_enabled=?18, addon_cost_cents=?19, \
                     addon_chips=?20, payout_structure=?21, points_formula=?22 WHERE id=?23",
                    params![
                        name, notes, s.game, s.buyin_cents, s.starting_stack, s.bounty_cents,
                        s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents, s.rebuy_chips,
                        s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
                        s.reentry_cost_cents, s.reentry_chips, s.reentry_max,
                        s.reentry_until_level, s.addon_enabled as i64, s.addon_cost_cents,
                        s.addon_chips, s.payout_structure.to_string(),
                        s.points_formula.to_string(), pid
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
                 addon_enabled, addon_cost_cents, addon_chips, payout_structure, points_formula) \
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)",
                params![
                    name, notes, s.game, s.buyin_cents, s.starting_stack, s.bounty_cents,
                    s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents, s.rebuy_chips,
                    s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
                    s.reentry_cost_cents, s.reentry_chips, s.reentry_max,
                    s.reentry_until_level, s.addon_enabled as i64, s.addon_cost_cents,
                    s.addon_chips, s.payout_structure.to_string(),
                    s.points_formula.to_string()
                ],
            )
            .map_err(|e| internal(e.into()))?;
            conn.last_insert_rowid()
        }
    };

    for (i, l) in levels.iter().enumerate() {
        let gi = |k: &str, dv: i64| l.get(k).and_then(|v| v.as_i64()).unwrap_or(dv);
        let is_break = l.get("is_break").and_then(|v| v.as_bool()).unwrap_or(false);
        conn.execute(
            "INSERT INTO profile_levels (profile_id, level_no, small_blind, big_blind, ante, duration_secs, is_break) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                profile_id,
                (i + 1) as i64,
                if is_break { 0 } else { gi("small_blind", 0) },
                if is_break { 0 } else { gi("big_blind", 0) },
                if is_break { 0 } else { gi("ante", 0) },
                gi("duration_secs", 1200).max(1),
                is_break as i64
            ],
        )
        .map_err(|e| internal(e.into()))?;
    }
    Ok(profile_id)
}

pub async fn create_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    let conn = state.db.lock().unwrap();
    let id = write_profile(&conn, None, &body)?;
    let profile = db::get_profile(&conn, id).map_err(internal)?;
    Ok(Json(json!({"profile": profile})))
}

pub async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    let conn = state.db.lock().unwrap();
    write_profile(&conn, Some(id), &body)?;
    let profile = db::get_profile(&conn, id).map_err(internal)?;
    Ok(Json(json!({"profile": profile})))
}

pub async fn duplicate_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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

pub async fn delete_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
        Some(v) => Some(v.to_string()),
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

pub async fn create_season(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    let conn = state.db.lock().unwrap();
    let id = write_season(&conn, None, &body)?;
    let season = db::get_season(&conn, id).map_err(internal)?;
    Ok(Json(json!({"season": season})))
}

pub async fn update_season(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    let conn = state.db.lock().unwrap();
    write_season(&conn, Some(id), &body)?;
    let season = db::get_season(&conn, id).map_err(internal)?;
    Ok(Json(json!({"season": season})))
}

pub async fn delete_season(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
         WHERE t.season_id = ?1 AND t.status = 'finished'",
    )?;
    let rows = stmt
        .query_map(params![season_id], |r| {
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
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
    let s = &profile.settings;

    // Season points formula overrides the profile's, snapshotted now.
    let points_formula = match season_id {
        Some(sid) => db::get_season(&conn, sid)
            .map_err(internal)?
            .and_then(|season| season.points_formula)
            .unwrap_or_else(|| s.points_formula.clone()),
        None => s.points_formula.clone(),
    };

    conn.execute(
        "INSERT INTO tournaments (profile_id, season_id, name, scheduled_at, status, game, \
         buyin_cents, starting_stack, bounty_cents, promo_cents, rebuy_enabled, rebuy_cost_cents, \
         rebuy_chips, rebuy_max, rebuy_until_level, reentry_enabled, reentry_cost_cents, \
         reentry_chips, reentry_max, reentry_until_level, addon_enabled, addon_cost_cents, \
         addon_chips, payout_structure, points_formula, current_level, created_at) \
         VALUES (?1,?2,?3,?4,'scheduled',?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,1,?25)",
        params![
            profile_id, season_id, name, scheduled_at, s.game, s.buyin_cents, s.starting_stack,
            s.bounty_cents, s.promo_cents, s.rebuy_enabled as i64, s.rebuy_cost_cents,
            s.rebuy_chips, s.rebuy_max, s.rebuy_until_level, s.reentry_enabled as i64,
            s.reentry_cost_cents, s.reentry_chips, s.reentry_max, s.reentry_until_level,
            s.addon_enabled as i64, s.addon_cost_cents, s.addon_chips,
            s.payout_structure.to_string(), points_formula.to_string(), db::now_secs()
        ],
    )
    .map_err(|e| internal(e.into()))?;
    let tid = conn.last_insert_rowid();
    for l in &profile.levels {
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
    let t = db::get_tournament(&conn, tid).map_err(internal)?;
    Ok(Json(json!({"tournament": t})))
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

pub async fn delete_tournament(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
            "start" => {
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
                    "UPDATE tournaments SET status='cancelled', level_ends_at=NULL WHERE id=?1",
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

pub async fn register_player(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    {
        let conn = state.db.lock().unwrap();
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;

        // Existing player by id, or quick-add by name.
        let player_id = if let Some(pid) = body.get("player_id").and_then(|v| v.as_i64()) {
            if db::get_player(&conn, pid).map_err(internal)?.is_none() {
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

        conn.execute(
            "INSERT INTO results (tournament_id, player_id, alive) VALUES (?1, ?2, 1)",
            params![id, player_id],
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
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn add_entry_endpoint(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
        let conn = state.db.lock().unwrap();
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
                if s.reentry_max > 0 && count_kind("reentry")? >= s.reentry_max {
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
                // Back in: clear the provisional finish from the bust.
                conn.execute(
                    "UPDATE results SET alive=1, finish_position=NULL, eliminated_by_player_id=NULL, busted_at=NULL \
                     WHERE tournament_id=?1 AND player_id=?2",
                    params![id, player_id],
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
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn bust_player(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    let player_id = body
        .get("player_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("player_id is required"))?;
    let hunter = body.get("eliminated_by_player_id").and_then(|v| v.as_i64());

    {
        let conn = state.db.lock().unwrap();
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
            "UPDATE results SET alive=0, finish_position=?1, eliminated_by_player_id=?2, busted_at=?3 \
             WHERE tournament_id=?4 AND player_id=?5",
            params![alive_count, hunter, db::now_secs(), id, player_id],
        )
        .map_err(|e| internal(e.into()))?;

        if t.settings.bounty_cents > 0 {
            if let Some(h) = hunter {
                conn.execute(
                    "INSERT INTO bounty_events (tournament_id, hunter_player_id, victim_player_id, amount_cents, created_at) \
                     VALUES (?1,?2,?3,?4,?5)",
                    params![id, h, player_id, t.settings.bounty_cents, db::now_secs()],
                )
                .map_err(|e| internal(e.into()))?;
            }
        }
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn undo_bust(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
    {
        let conn = state.db.lock().unwrap();
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;

        // Most recent bust that hasn't been undone / re-entered.
        let victim: Option<i64> = conn
            .query_row(
                "SELECT player_id FROM results \
                 WHERE tournament_id = ?1 AND alive = 0 AND busted_at IS NOT NULL \
                 ORDER BY busted_at DESC, id DESC LIMIT 1",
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
        // Remove the bounty event from that bust, if any.
        conn.execute(
            "DELETE FROM bounty_events WHERE id = ( \
                SELECT id FROM bounty_events WHERE tournament_id=?1 AND victim_player_id=?2 \
                ORDER BY created_at DESC, id DESC LIMIT 1)",
            params![id, victim],
        )
        .map_err(|e| internal(e.into()))?;
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

pub async fn set_finish(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
        let conn = state.db.lock().unwrap();
        let t = db::get_tournament(&conn, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("tournament not found"))?;
        ensure_playable(&t)?;
        let n = conn
            .execute(
                "UPDATE results SET finish_position=?1, alive=0 WHERE tournament_id=?2 AND player_id=?3",
                params![position, id, player_id],
            )
            .map_err(|e| internal(e.into()))?;
        if n == 0 {
            return Err(bad("player is not registered in this tournament"));
        }
    }
    state.broadcast(id);
    get_state(State(state), Path(id)).await
}

/// Compute payouts/bounties/points and lock the tournament as finished.
/// If exactly one player is still alive without a position, they're the winner.
/// If several remain unpositioned, the admin must assign positions first.
fn finalize_tournament(conn: &Connection, t: &db::Tournament) -> Result<(), ApiError> {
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

    let agg = state::aggregates(conn, t.id).map_err(internal)?;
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

    let results: Vec<(i64, i64)> = {
        let mut stmt = conn
            .prepare("SELECT player_id, finish_position FROM results WHERE tournament_id = ?1")
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![t.id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| internal(e.into()))?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
            .map_err(|e| internal(e.into()))?
    };

    for (player_id, place) in results {
        let payout = payouts.get((place - 1) as usize).copied().unwrap_or(0);
        let bounty_won: i64 = conn
            .query_row(
                "SELECT COALESCE(SUM(amount_cents),0) FROM bounty_events \
                 WHERE tournament_id = ?1 AND hunter_player_id = ?2",
                params![t.id, player_id],
                |r| r.get(0),
            )
            .map_err(|e| internal(e.into()))?;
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
         paused_remaining_secs=NULL, finished_at=?1 WHERE id=?2",
        params![db::now_secs(), t.id],
    )
    .map_err(|e| internal(e.into()))?;
    Ok(())
}

pub async fn finalize(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> ApiResult {
    require_admin(&state, &headers)?;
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
