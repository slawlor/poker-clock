//! Admin-only mixed-night API: cash sessions linked to a
//! tournament night (`cash_sessions.tournament_id`), so busted
//! players flow into the cash game and the night settles once on
//! combined nets.
//!
//! Mixed nights are not a module: every route here lives under
//! `/api/mixed/…`, which the module guard 404s unless BOTH the
//! cash and tournaments modules are enabled (see modules.rs).
//! The link itself is just the column — unlinking never deletes
//! the session or its ledger. Combined nets aggregate the
//! tournament (counted once) plus *all* linked sessions, and
//! the combined checklist is keyed by the tournament (see
//! api::settle), so it survives unlink/relink of any one
//! session and can never be retargeted at another tournament.
//! This module owns linking, opening a linked session, the
//! tournament overview the control room renders, and one-tap
//! seating of busted players.

use super::*;

fn ensure_tournament(conn: &Connection, id: i64) -> Result<db::Tournament, ApiError> {
    db::get_tournament(conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("Tournament not found"))
}

/// What the control room's mixed-night card renders: the
/// tournament, its linked sessions, and the unlinked sessions
/// available to link.
fn overview(conn: &Connection, tournament_id: i64) -> Result<Value, ApiError> {
    let tournament = ensure_tournament(conn, tournament_id)?;
    let sessions = super::cash::load_sessions(conn)?;
    // Seat counts and active players grouped by session in one
    // pass: filtering every seat row per session is
    // O(sessions × seats) under the DB mutex.
    let mut seated_counts: HashMap<i64, usize> = HashMap::new();
    let mut waitlist_counts: HashMap<i64, usize> = HashMap::new();
    let mut active_players: HashMap<i64, Vec<i64>> = HashMap::new();
    for seat in super::cash::load_all_seats(conn)? {
        match seat.status.as_str() {
            "seated" => *seated_counts.entry(seat.session_id).or_default() += 1,
            "waitlist" => *waitlist_counts.entry(seat.session_id).or_default() += 1,
            _ => {}
        }
        if seat.status != "left" {
            active_players
                .entry(seat.session_id)
                .or_default()
                .push(seat.player_id);
        }
    }
    let session_view = |session: &super::cash::CashSessionRow| {
        let mut view = super::cash::session_view(session);
        view["seated_count"] = json!(seated_counts.get(&session.id).copied().unwrap_or(0));
        view["waitlist_count"] = json!(waitlist_counts.get(&session.id).copied().unwrap_or(0));
        // Who is already in the cash game, so the control room
        // can hide the one-tap seat button for them.
        view["player_ids"] = json!(active_players.get(&session.id).cloned().unwrap_or_default());
        view
    };
    Ok(json!({
        "tournament": {
            "id": tournament.id,
            "name": tournament.name,
            "status": tournament.status,
        },
        "linked_sessions": sessions.iter()
            .filter(|s| s.tournament_id == Some(tournament_id))
            .map(session_view)
            .collect::<Vec<_>>(),
        "available_sessions": sessions.iter()
            .filter(|s| s.tournament_id.is_none())
            .map(session_view)
            .collect::<Vec<_>>(),
    }))
}

pub async fn get_overview(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    Ok(Json(overview(&conn, id)?))
}

/// Open a new cash session already linked to this tournament.
/// Accepts the usual session fields; the name defaults to
/// "<tournament> — cash".
pub async fn open_linked_session(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    // The body may carry a season_id: apply the same module
    // gate the cash create/patch handlers use, so opening a
    // linked session cannot mint a season link while seasons
    // are off.
    super::cash::check_link_allowed(&state, &body)?;
    let conn = state.lock_db();
    let tournament = ensure_tournament(&conn, id)?;
    let default_name = format!("{} — cash", tournament.name);
    let session = super::cash::create_session_row(&conn, &body, &default_name, Some(id))?;
    Ok(Json(super::cash::detail_view(&conn, &session, None)?))
}

fn body_session_id(body: &Value) -> Result<i64, ApiError> {
    body["cash_session_id"]
        .as_i64()
        .ok_or_else(|| bad("Choose a cash session"))
}

/// Link an existing session to this tournament. Idempotent for
/// the same link; a session linked elsewhere must be unlinked
/// first, so a combined checklist never silently changes which
/// tournament it settles.
pub async fn link_session(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.lock_db();
    ensure_tournament(&conn, id)?;
    let session_id = body_session_id(&body)?;
    let session = super::cash::ensure_session(&conn, session_id)?;
    match session.tournament_id {
        Some(existing) if existing == id => {}
        Some(_) => {
            return Err(conflict(
                "That cash session is already linked to another tournament; \
                 unlink it there first",
            ));
        }
        None => {
            conn.execute(
                "UPDATE cash_sessions SET tournament_id=?1 WHERE id=?2",
                params![id, session_id],
            )?;
        }
    }
    Ok(Json(overview(&conn, id)?))
}

/// Unlink a session from this tournament. The session and its
/// ledger stay; only the link goes. The combined checklist
/// belongs to the tournament and stays with it (going stale if
/// this session contributed nets).
pub async fn unlink_session(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.lock_db();
    ensure_tournament(&conn, id)?;
    let session_id = body_session_id(&body)?;
    let session = super::cash::ensure_session(&conn, session_id)?;
    if session.tournament_id != Some(id) {
        return Err(conflict(
            "That cash session is not linked to this tournament",
        ));
    }
    conn.execute(
        "UPDATE cash_sessions SET tournament_id=NULL WHERE id=?1",
        params![session_id],
    )?;
    Ok(Json(overview(&conn, id)?))
}

/// Combined per-player nets for a linked session. Readable while
/// the tournament is still running (provisional tournament nets,
/// warned about in the payload); combined settle-up is the part
/// that waits for finalize.
pub async fn get_combined(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let combined = super::settle::combined_nets(&conn, id)?;
    let players: HashMap<i64, db::Player> = db::list_players(&conn, true)
        .map_err(internal)?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    Ok(Json(json!({
        "cash_session_id": combined.session_id,
        "cash_session_name": combined.session_name,
        "cash_session_status": combined.session_status,
        // Combined figures aggregate every linked session; the
        // tournament net is counted once.
        "linked_sessions": combined.linked_sessions.iter()
            .map(|(id, name, status)| json!({
                "id": id, "name": name, "status": status,
            }))
            .collect::<Vec<_>>(),
        "tournament_id": combined.tournament_id,
        "tournament_name": combined.tournament_name,
        "tournament_status": combined.tournament_status,
        "tournament_final": combined.tournament_final,
        "withheld_event_credit_cents": combined.withheld_event_credit_cents,
        "warnings": combined.warnings,
        "players": combined.rows.iter().map(|(player_id, tournament_net, cash_net, net)| json!({
            "player_id": player_id,
            "name": players.get(player_id)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| format!("Player {player_id}")),
            "tournament_net_cents": tournament_net,
            "cash_net_cents": cash_net,
            "combined_net_cents": net,
        })).collect::<Vec<_>>(),
    })))
}

/// One-tap seat a busted tournament player into the linked cash
/// session: next free seat, or the waitlist when the table is
/// full (or `waitlist: true`). An optional `buyin_cents` records
/// the buy-in in the same transaction when they take a seat;
/// waitlisted players buy in when admitted, so a buy-in sent for
/// a waitlist spot is reported back unrecorded rather than
/// silently dropped or recorded against the rules of the ledger.
/// Buy-ins outside the session range use the usual 409
/// confirmation flow, and nothing is seated until it confirms.
pub async fn seat_busted(
    State(state): State<AppState>,
    Path((tournament_id, session_id)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let mut conn = state.lock_db();
    let tournament = ensure_tournament(&conn, tournament_id)?;
    let session = super::cash::ensure_session(&conn, session_id)?;
    if session.tournament_id != Some(tournament_id) {
        return Err(conflict(
            "That cash session is not linked to this tournament",
        ));
    }
    super::cash::ensure_open(&session)?;
    let player_id = body["player_id"]
        .as_i64()
        .ok_or_else(|| bad("Choose a player"))?;
    super::cash::ensure_active_player(&conn, player_id)?;
    // Entered and out of the tournament — or entered at all once
    // it has finished, so the winner can take a cash seat too.
    let alive: Option<i64> = conn
        .query_row(
            "SELECT alive FROM results WHERE tournament_id=?1 AND player_id=?2",
            params![tournament_id, player_id],
            |r| r.get(0),
        )
        .optional()?;
    match alive {
        None => {
            return Err(conflict("That player is not entered in this tournament"));
        }
        Some(1) if tournament.status != "finished" => {
            return Err(conflict(
                "That player is still in the tournament; bust them out first",
            ));
        }
        _ => {}
    }
    let seats = super::cash::load_seats(&conn, session_id)?;
    if seats
        .iter()
        .any(|s| s.player_id == player_id && s.status != "left")
    {
        return Err(conflict(
            "That player is already seated or on the cash waitlist",
        ));
    }
    let buyin = match body.get("buyin_cents") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .filter(|c| (1..=limits::MAX_AMOUNT_CENTS).contains(c))
                .ok_or_else(|| bad("Buy-in amount is out of range"))?,
        ),
    };
    let force_waitlist = body["waitlist"].as_bool() == Some(true);
    let free = if force_waitlist {
        None
    } else {
        super::cash::free_seat(&seats, session.seats)
    };
    if let (Some(amount), Some(_)) = (buyin, free) {
        // Same warnings as recording the buy-in on the cash
        // page; a first buy-in has no cumulative-in yet.
        let warnings = super::cash::entry_warnings(&session, "buyin", amount, 0, 0);
        if !warnings.is_empty() && body["confirm"].as_bool() != Some(true) {
            return Ok(warning_response(warnings));
        }
    }
    let (status, seat_no, waitlist_pos) = match free {
        Some(seat_no) => ("seated", Some(seat_no), None),
        None => (
            "waitlist",
            None,
            Some(super::cash::next_waitlist_pos(&seats)),
        ),
    };
    let buyin_recorded = buyin.is_some() && status == "seated";
    let tx = conn.transaction()?;
    super::cash::insert_seat_row(
        &tx,
        &super::cash::CashSeatRow {
            id: 0,
            session_id,
            player_id,
            seat_no,
            waitlist_pos,
            status: status.into(),
            joined_at: db::now_secs(),
            left_at: None,
        },
        session_id,
        player_id,
    )?;
    if buyin_recorded {
        super::cash::insert_entry_row(
            &tx,
            &super::cash::CashEntryRow {
                id: 0,
                session_id,
                player_id,
                kind: "buyin".into(),
                amount_cents: buyin.unwrap_or(0),
                chips: None,
                note: String::new(),
                voided_at: None,
                created_at: db::now_secs(),
                edited_at: None,
                original_amount_cents: None,
            },
            session_id,
            player_id,
        )?;
    }
    tx.commit()?;
    Ok(Json(json!({
        "player_id": player_id,
        "cash_session_id": session_id,
        "seat_status": status,
        "seat_no": seat_no,
        "waitlist_pos": waitlist_pos,
        "buyin_recorded": buyin_recorded,
        "buyin_cents": if buyin_recorded { buyin } else { None },
        "note": if buyin.is_some() && !buyin_recorded {
            Some("Waitlisted — record the buy-in when they are admitted to a seat.")
        } else {
            None
        },
    }))
    .into_response())
}
