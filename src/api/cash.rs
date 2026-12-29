//! Admin-only cash-game session API. Every route here is mounted
//! behind the admin middleware in main; nothing cash-related is
//! served on public/clock routes. The whole module is optional
//! (--cash / CASH_ENABLED, on by default; --no-cash turns it off): the shared module
//! guard in api.rs 404s every cash route while it is disabled.
//! Linking a session to a tournament is a mixed-night action
//! (api::mixed, needs tournaments too); setting `tournament_id`
//! here is refused with the same plain 404 while tournaments
//! are off, so cash alone cannot create a link. The optional
//! `season_id` link is refused the same way while seasons are
//! not effectively enabled (seasons need tournaments).
//!
//! Durations are derived, never stored: session elapsed is
//! opened -> closed/now minus the accumulated closed gap
//! (reopening a session closed overnight does not accrue the
//! gap; closing marks seated/waitlisted players left at the
//! close time, so their stints stop there too), per-player
//! seated time sums the seat stints that actually held a seat
//! (waitlist time excluded), and the hourly rate is net per
//! seated hour (display-only, absent under 15 minutes seated).
//! See src/cash.rs.
//!
//! A session is seats + a ledger. Entries are editable (the
//! first-recorded amount and last edit time are kept as an
//! audit trail) and voidable but never hard-deleted, so the
//! history always explains the totals; per-player in/out/net,
//! money on the table and the balancing discrepancy are
//! derived from the entries on every read (src/cash.rs), never
//! stored. Closing with players still seated or chips counted
//! on the table needs explicit confirmation: those stacks are
//! not allocated to per-player cash-outs, so the session is
//! not settle-ready and settle-up carries the residual.

use super::*;
use crate::cash::{self, EntryAmounts, Totals};

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct CashPlayer {
    pub player_id: i64,
    pub name: String,
    pub nickname: String,
    pub active: bool,
    pub seat_status: Option<String>,
    pub seat_no: Option<i64>,
    pub waitlist_pos: Option<i64>,
    pub in_cents: i64,
    pub out_cents: i64,
    pub adjustment_cents: i64,
    pub net_cents: i64,
    pub entry_count: usize,
    pub voided_entry_count: usize,
    pub seated_secs: i64,
    pub hourly_cents: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct CashSessionRow {
    pub portable_id: String,
    pub id: i64,
    pub name: String,
    pub stakes_label: String,
    pub small_blind_cents: i64,
    pub big_blind_cents: i64,
    pub min_buyin_cents: i64,
    pub max_buyin_cents: i64,
    pub seats: i64,
    pub status: String,
    pub tournament_id: Option<i64>,
    pub season_id: Option<i64>,
    pub opened_at: i64,
    pub closed_at: Option<i64>,
    pub counted_chips_cents: Option<i64>,
    pub close_discrepancy_cents: Option<i64>,
    pub closed_gap_secs: i64,
    pub notes: String,
}

#[derive(Debug, Clone)]
pub struct CashSeatRow {
    pub id: i64,
    pub session_id: i64,
    pub player_id: i64,
    pub seat_no: Option<i64>,
    pub waitlist_pos: Option<i64>,
    pub status: String,
    pub joined_at: i64,
    pub left_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct CashEntryRow {
    pub id: i64,
    pub session_id: i64,
    pub player_id: i64,
    pub kind: String,
    pub amount_cents: i64,
    pub chips: Option<i64>,
    pub note: String,
    pub voided_at: Option<i64>,
    pub created_at: i64,
    pub edited_at: Option<i64>,
    pub original_amount_cents: Option<i64>,
}

const SESSION_COLS: &str = "id, name, stakes_label, small_blind_cents, \
    big_blind_cents, min_buyin_cents, max_buyin_cents, seats, status, \
    tournament_id, opened_at, closed_at, counted_chips_cents, \
    close_discrepancy_cents, notes, season_id, closed_gap_secs, portable_id";
const SEAT_COLS: &str =
    "id, session_id, player_id, seat_no, waitlist_pos, status, joined_at, left_at";
const ENTRY_COLS: &str = "id, session_id, player_id, kind, amount_cents, \
    chips, note, voided_at, created_at, edited_at, original_amount_cents";

fn session_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CashSessionRow> {
    Ok(CashSessionRow {
        id: r.get(0)?,
        name: r.get(1)?,
        stakes_label: r.get(2)?,
        small_blind_cents: r.get(3)?,
        big_blind_cents: r.get(4)?,
        min_buyin_cents: r.get(5)?,
        max_buyin_cents: r.get(6)?,
        seats: r.get(7)?,
        status: r.get(8)?,
        tournament_id: r.get(9)?,
        opened_at: r.get(10)?,
        closed_at: r.get(11)?,
        counted_chips_cents: r.get(12)?,
        close_discrepancy_cents: r.get(13)?,
        notes: r.get(14)?,
        season_id: r.get(15)?,
        closed_gap_secs: r.get(16)?,
        portable_id: r.get(17)?,
    })
}

fn seat_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CashSeatRow> {
    Ok(CashSeatRow {
        id: r.get(0)?,
        session_id: r.get(1)?,
        player_id: r.get(2)?,
        seat_no: r.get(3)?,
        waitlist_pos: r.get(4)?,
        status: r.get(5)?,
        joined_at: r.get(6)?,
        left_at: r.get(7)?,
    })
}

fn entry_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<CashEntryRow> {
    Ok(CashEntryRow {
        id: r.get(0)?,
        session_id: r.get(1)?,
        player_id: r.get(2)?,
        kind: r.get(3)?,
        amount_cents: r.get(4)?,
        chips: r.get(5)?,
        note: r.get(6)?,
        voided_at: r.get(7)?,
        created_at: r.get(8)?,
        edited_at: r.get(9)?,
        original_amount_cents: r.get(10)?,
    })
}

pub fn load_sessions(conn: &Connection) -> Result<Vec<CashSessionRow>, ApiError> {
    load_sessions_for(conn, None)
}
fn load_sessions_for(
    conn: &Connection,
    player: Option<i64>,
) -> Result<Vec<CashSessionRow>, ApiError> {
    let filter = if player.is_some() {
        "WHERE id IN (SELECT session_id FROM cash_entries WHERE player_id=?1 UNION SELECT session_id FROM cash_seats WHERE player_id=?1)"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {SESSION_COLS} FROM cash_sessions {filter} ORDER BY opened_at DESC, id DESC"
    ))?;
    let rows = stmt.query_map(rusqlite::params_from_iter(player), session_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_session(conn: &Connection, id: i64) -> Result<Option<CashSessionRow>, ApiError> {
    let row = conn
        .query_row(
            &format!("SELECT {SESSION_COLS} FROM cash_sessions WHERE id=?1"),
            params![id],
            session_from_row,
        )
        .optional()?;
    Ok(row)
}

pub(crate) fn ensure_session(conn: &Connection, id: i64) -> Result<CashSessionRow, ApiError> {
    load_session(conn, id)?.ok_or_else(|| not_found("Cash session not found"))
}

pub(crate) fn ensure_open(session: &CashSessionRow) -> Result<(), ApiError> {
    if session.status == "open" {
        Ok(())
    } else {
        Err(conflict(
            "This cash session is closed; reopen it to make changes",
        ))
    }
}

pub fn load_seats(conn: &Connection, session_id: i64) -> Result<Vec<CashSeatRow>, ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SEAT_COLS} FROM cash_seats WHERE session_id=?1 ORDER BY id"
    ))?;
    let rows = stmt.query_map(params![session_id], seat_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_all_seats(conn: &Connection) -> Result<Vec<CashSeatRow>, ApiError> {
    load_all_seats_for(conn, None)
}
fn load_all_seats_for(
    conn: &Connection,
    player: Option<i64>,
) -> Result<Vec<CashSeatRow>, ApiError> {
    let filter = if player.is_some() {
        "WHERE player_id=?1"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {SEAT_COLS} FROM cash_seats {filter} ORDER BY session_id, id"
    ))?;
    let rows = stmt.query_map(rusqlite::params_from_iter(player), seat_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_entries(conn: &Connection, session_id: i64) -> Result<Vec<CashEntryRow>, ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {ENTRY_COLS} FROM cash_entries WHERE session_id=?1 \
         ORDER BY created_at, id"
    ))?;
    let rows = stmt.query_map(params![session_id], entry_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_all_entries(conn: &Connection) -> Result<Vec<CashEntryRow>, ApiError> {
    load_all_entries_for(conn, None)
}
fn load_all_entries_for(
    conn: &Connection,
    player: Option<i64>,
) -> Result<Vec<CashEntryRow>, ApiError> {
    let filter = if player.is_some() {
        "WHERE player_id=?1"
    } else {
        ""
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {ENTRY_COLS} FROM cash_entries {filter} ORDER BY session_id, created_at, id"
    ))?;
    let rows = stmt.query_map(rusqlite::params_from_iter(player), entry_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Insert helpers shared with the transfer import, which remaps
/// player/session/tournament IDs to local ones.
pub fn insert_session_row(
    conn: &Connection,
    row: &CashSessionRow,
    tournament_id: Option<i64>,
    season_id: Option<i64>,
) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT INTO cash_sessions(name, stakes_label, small_blind_cents, \
         big_blind_cents, min_buyin_cents, max_buyin_cents, seats, status, \
         tournament_id, opened_at, closed_at, counted_chips_cents, \
         close_discrepancy_cents, notes, season_id, closed_gap_secs, portable_id) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,COALESCE(NULLIF(?17,''),lower(hex(randomblob(16)))))",
        params![
            row.name,
            row.stakes_label,
            row.small_blind_cents,
            row.big_blind_cents,
            row.min_buyin_cents,
            row.max_buyin_cents,
            row.seats,
            row.status,
            tournament_id,
            row.opened_at,
            row.closed_at,
            row.counted_chips_cents,
            row.close_discrepancy_cents,
            row.notes,
            season_id,
            row.closed_gap_secs,
            row.portable_id,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn insert_seat_row(
    conn: &Connection,
    row: &CashSeatRow,
    session_id: i64,
    player_id: i64,
) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT INTO cash_seats(session_id, player_id, seat_no, waitlist_pos, \
         status, joined_at, left_at) VALUES (?1,?2,?3,?4,?5,?6,?7)",
        params![
            session_id,
            player_id,
            row.seat_no,
            row.waitlist_pos,
            row.status,
            row.joined_at,
            row.left_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn insert_entry_row(
    conn: &Connection,
    row: &CashEntryRow,
    session_id: i64,
    player_id: i64,
) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT INTO cash_entries(session_id, player_id, kind, amount_cents, \
         chips, note, voided_at, created_at, edited_at, original_amount_cents) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
        params![
            session_id,
            player_id,
            row.kind,
            row.amount_cents,
            row.chips,
            row.note,
            row.voided_at,
            row.created_at,
            row.edited_at,
            row.original_amount_cents,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn entry_amounts(entry: &CashEntryRow) -> EntryAmounts<'_> {
    EntryAmounts {
        kind: &entry.kind,
        amount_cents: entry.amount_cents,
        voided: entry.voided_at.is_some(),
    }
}

pub(super) fn session_totals(entries: &[CashEntryRow]) -> Totals {
    cash::totals(entries.iter().map(entry_amounts))
}

/// Entry totals grouped by session in one pass. The list/stats
/// endpoints run under the global DB mutex, so filtering every
/// entry per session (O(sessions × entries)) would stall the
/// clock on a large database; grouping keeps them linear.
fn totals_by_session(entries: &[CashEntryRow]) -> HashMap<i64, Totals> {
    let mut out: HashMap<i64, Totals> = HashMap::new();
    for entry in entries {
        out.entry(entry.session_id)
            .or_default()
            .add(entry_amounts(entry));
    }
    out
}

fn totals_view(totals: &Totals) -> Value {
    json!({
        "in_cents": totals.in_cents,
        "out_cents": totals.out_cents,
        "adjustment_cents": totals.adjustment_cents,
        "net_cents": totals.net_cents(),
        "money_on_table_cents": totals.money_on_table_cents(),
    })
}

pub(crate) fn session_view(session: &CashSessionRow) -> Value {
    json!({
        "id": session.id,
        "name": session.name,
        "stakes_label": session.stakes_label,
        "small_blind_cents": session.small_blind_cents,
        "big_blind_cents": session.big_blind_cents,
        "min_buyin_cents": session.min_buyin_cents,
        "max_buyin_cents": session.max_buyin_cents,
        "seats": session.seats,
        "status": session.status,
        "tournament_id": session.tournament_id,
        "season_id": session.season_id,
        "opened_at": session.opened_at,
        "closed_at": session.closed_at,
        // Active length at read time (closed gaps excluded);
        // the page ticks it live from opened_at while open.
        "elapsed_secs": cash::elapsed_secs(
            session.opened_at,
            session.closed_at,
            db::now_secs(),
            session.closed_gap_secs,
        ),
        "closed_gap_secs": session.closed_gap_secs,
        "counted_chips_cents": session.counted_chips_cents,
        "close_discrepancy_cents": session.close_discrepancy_cents,
        "notes": session.notes,
    })
}

/// When seated time stops accruing for a session: its close
/// time, or now while it is still open.
fn session_end_cap(session: &CashSessionRow, now: i64) -> i64 {
    session.closed_at.unwrap_or(now)
}

/// Whether a seat row is a seated stint (held a chair) rather
/// than waitlist time. Admitting rewrites joined_at to the admit
/// moment, and leaving keeps seat_no, so a left row with a seat
/// number was seated; a left waitlist row has none.
fn is_seated_stint(seat: &CashSeatRow) -> bool {
    seat.status == "seated" || (seat.status == "left" && seat.seat_no.is_some())
}

/// Full session detail: seats, waitlist, ledger, per-player roll-up
/// and the balancing check. `counted_override` is a live chip count
/// from the query string (not persisted); without one the count
/// stored at close is used.
pub(crate) fn detail_view(
    conn: &Connection,
    session: &CashSessionRow,
    counted_override: Option<i64>,
) -> Result<Value, ApiError> {
    let seats = load_seats(conn, session.id)?;
    let entries = load_entries(conn, session.id)?;
    let totals = session_totals(&entries);
    let players: HashMap<i64, db::Player> = db::list_players(conn, true)
        .map_err(internal)?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    let player_name = |id: i64| {
        players
            .get(&id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Player {id}"))
    };

    let end_cap = session_end_cap(session, db::now_secs());
    let seat_view = |seat: &CashSeatRow| {
        json!({
            "id": seat.id,
            "player_id": seat.player_id,
            "name": player_name(seat.player_id),
            "seat_no": seat.seat_no,
            "waitlist_pos": seat.waitlist_pos,
            "status": seat.status,
            "joined_at": seat.joined_at,
            "left_at": seat.left_at,
            "seated_secs": if is_seated_stint(seat) {
                cash::stint_secs(seat.joined_at, seat.left_at, end_cap)
            } else {
                0
            },
        })
    };
    let mut seated: Vec<&CashSeatRow> = seats.iter().filter(|s| s.status == "seated").collect();
    seated.sort_by_key(|s| s.seat_no.unwrap_or(i64::MAX));
    let mut waitlist: Vec<&CashSeatRow> = seats.iter().filter(|s| s.status == "waitlist").collect();
    waitlist.sort_by_key(|s| (s.waitlist_pos.unwrap_or(i64::MAX), s.id));

    // Per-player roll-up over everyone who sat, waited, left or has
    // ledger entries. The latest seat row decides the status shown.
    let mut rollup: HashMap<i64, Totals> = HashMap::new();
    // Counting entries only; voided rows are tallied apart so a
    // summary count never silently includes them.
    let mut entry_counts: HashMap<i64, usize> = HashMap::new();
    let mut voided_counts: HashMap<i64, usize> = HashMap::new();
    for entry in &entries {
        rollup
            .entry(entry.player_id)
            .or_default()
            .add(entry_amounts(entry));
        if entry.voided_at.is_some() {
            *voided_counts.entry(entry.player_id).or_default() += 1;
        } else {
            *entry_counts.entry(entry.player_id).or_default() += 1;
        }
    }
    let mut latest_seat: HashMap<i64, &CashSeatRow> = HashMap::new();
    for seat in &seats {
        latest_seat.insert(seat.player_id, seat);
    }
    let mut player_ids: Vec<i64> = rollup.keys().copied().collect();
    for id in latest_seat.keys() {
        if !rollup.contains_key(id) {
            player_ids.push(*id);
        }
    }
    let status_rank = |id: i64| match latest_seat.get(&id).map(|s| s.status.as_str()) {
        Some("seated") => 0,
        Some("waitlist") => 1,
        _ => 2,
    };
    player_ids.sort_by(|a, b| {
        status_rank(*a)
            .cmp(&status_rank(*b))
            .then_with(|| {
                let seat_key = |id: i64| {
                    latest_seat
                        .get(&id)
                        .and_then(|s| s.seat_no.or(s.waitlist_pos))
                        .unwrap_or(i64::MAX)
                };
                seat_key(*a).cmp(&seat_key(*b))
            })
            .then_with(|| player_name(*a).cmp(&player_name(*b)))
    });
    // Seated time per player in one pass over the seat rows,
    // not one filter per player.
    let mut stints: HashMap<i64, Vec<(i64, Option<i64>)>> = HashMap::new();
    for seat in seats.iter().filter(|seat| is_seated_stint(seat)) {
        stints
            .entry(seat.player_id)
            .or_default()
            .push((seat.joined_at, seat.left_at));
    }
    let player_views: Vec<CashPlayer> = player_ids
        .iter()
        .map(|id| {
            let t = rollup.get(id).copied().unwrap_or_default();
            let seat = latest_seat.get(id);
            let seated_secs = stints
                .get(id)
                .map(|rows| cash::seated_secs(rows.iter().copied(), end_cap))
                .unwrap_or(0);
            CashPlayer {
                player_id: *id,
                name: player_name(*id),
                nickname: players
                    .get(id)
                    .map(|p| p.nickname.clone())
                    .unwrap_or_default(),
                active: players.get(id).map(|p| p.active).unwrap_or(false),
                seat_status: seat.map(|s| s.status.clone()),
                seat_no: seat.and_then(|s| s.seat_no),
                waitlist_pos: seat.and_then(|s| s.waitlist_pos),
                in_cents: t.in_cents,
                out_cents: t.out_cents,
                adjustment_cents: t.adjustment_cents,
                net_cents: t.net_cents(),
                entry_count: entry_counts.get(id).copied().unwrap_or(0),
                voided_entry_count: voided_counts.get(id).copied().unwrap_or(0),
                seated_secs,
                hourly_cents: cash::hourly_cents(t.net_cents(), seated_secs),
            }
        })
        .collect();

    let counted = counted_override.or(if session.status == "closed" {
        session.counted_chips_cents
    } else {
        None
    });
    let discrepancy =
        counted
            .map(|c| cash::discrepancy_cents(&totals, c))
            .or(if session.status == "closed" {
                session.close_discrepancy_cents
            } else {
                None
            });
    // Settle-ready means every stack is allocated to a
    // per-player cash-out: nobody still seated and no money
    // left on the table. Otherwise the unallocated stacks are
    // part of the settle-up residual (sum of nets), however
    // well the aggregate chip count balances.
    let residual_cents = totals.net_cents();
    let settle_ready = seated.is_empty() && totals.money_on_table_cents() == 0;
    let mut view = session_view(session);
    view["seats_list"] = json!(seated.iter().map(|s| seat_view(s)).collect::<Vec<_>>());
    view["waitlist"] = json!(waitlist.iter().map(|s| seat_view(s)).collect::<Vec<_>>());
    let mut revisions = std::collections::HashMap::new();
    let mut history = conn.prepare(
        "SELECT entry_id,changed_at,before_cents,after_cents,before_chips,after_chips,
                before_note,after_note,voided,id
         FROM cash_corrections WHERE session_id=?1 ORDER BY id DESC",
    )?;
    let corrections = history
        .query_map([session.id], |r| {
            let entry_id: i64 = r.get(0)?;
            revisions.entry(entry_id).or_insert(r.get::<_, i64>(9)?);
            Ok(json!({
                "entry_id":entry_id,"at":r.get::<_,i64>(1)?,
                "before":r.get::<_,i64>(2)?,"after":r.get::<_,i64>(3)?,
                "before_chips":r.get::<_,Option<i64>>(4)?,"after_chips":r.get::<_,Option<i64>>(5)?,
                "before_note":r.get::<_,String>(6)?,"after_note":r.get::<_,String>(7)?,
                "voided":r.get::<_,bool>(8)?
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    view["entries"] = json!(entries
        .iter()
        .map(|e| json!({
            "id": e.id,
            "revision": revisions.get(&e.id).copied().unwrap_or(0),
            "player_id": e.player_id,
            "name": player_name(e.player_id),
            "kind": e.kind,
            "amount_cents": e.amount_cents,
            "chips": e.chips,
            "note": e.note,
            "voided_at": e.voided_at,
            "created_at": e.created_at,
            "edited_at": e.edited_at,
            "original_amount_cents": e.original_amount_cents,
        }))
        .collect::<Vec<_>>());
    view["corrections"] = json!(corrections);
    view["players"] = json!(player_views);
    view["totals"] = totals_view(&totals);
    view["balancing"] = json!({
        "counted_chips_cents": counted,
        "expected_chips_cents": totals.money_on_table_cents(),
        "discrepancy_cents": discrepancy,
        "balanced": discrepancy.map(|d| d == 0),
        "seated_count": seated.len(),
        "waitlist_count": waitlist.len(),
        "residual_cents": residual_cents,
        "settle_ready": settle_ready,
    });
    Ok(view)
}

pub async fn list_sessions(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let sessions = load_sessions(&conn)?;
    let totals = totals_by_session(&load_all_entries(&conn)?);
    // (seated, waitlist) counts per session, one pass.
    let mut seat_counts: HashMap<i64, (usize, usize)> = HashMap::new();
    for seat in load_all_seats(&conn)? {
        let counts = seat_counts.entry(seat.session_id).or_default();
        match seat.status.as_str() {
            "seated" => counts.0 += 1,
            "waitlist" => counts.1 += 1,
            _ => {}
        }
    }
    let views: Vec<Value> = sessions
        .iter()
        .map(|session| {
            let mut view = session_view(session);
            view["totals"] = totals_view(&totals.get(&session.id).copied().unwrap_or_default());
            let (seated, waitlist) = seat_counts.get(&session.id).copied().unwrap_or_default();
            view["seated_count"] = json!(seated);
            view["waitlist_count"] = json!(waitlist);
            view
        })
        .collect();
    Ok(Json(json!({ "sessions": views })))
}

fn body_i64(body: &Value, key: &str, default: i64) -> Result<i64, ApiError> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_i64()
            .ok_or_else(|| bad(format!("{key} must be a whole number"))),
    }
}

fn body_str(body: &Value, key: &str, default: &str) -> Result<String, ApiError> {
    match body.get(key) {
        None | Some(Value::Null) => Ok(default.to_string()),
        Some(v) => v
            .as_str()
            .map(|s| s.trim().to_string())
            .ok_or_else(|| bad(format!("{key} must be text"))),
    }
}

/// Parse + validate the editable session fields over `base`
/// (defaults for create, the stored row for patch).
pub(crate) fn session_fields(
    conn: &Connection,
    body: &Value,
    base: &CashSessionRow,
) -> Result<CashSessionRow, ApiError> {
    let mut row = base.clone();
    row.name = body_str(body, "name", &base.name)?;
    if row.name.is_empty() {
        return Err(bad("Give the session a name"));
    }
    check_len(&row.name, limits::MAX_NAME_CHARS, "Session name")?;
    row.stakes_label = body_str(body, "stakes_label", &base.stakes_label)?;
    check_len(&row.stakes_label, limits::MAX_GAME_CHARS, "Stakes label")?;
    row.notes = body_str(body, "notes", &base.notes)?;
    check_len(&row.notes, limits::MAX_NOTES_CHARS, "Notes")?;
    for (key, field) in [
        ("small_blind_cents", &mut row.small_blind_cents),
        ("big_blind_cents", &mut row.big_blind_cents),
        ("min_buyin_cents", &mut row.min_buyin_cents),
        ("max_buyin_cents", &mut row.max_buyin_cents),
    ] {
        *field = body_i64(body, key, *field)?;
        if !(0..=limits::MAX_AMOUNT_CENTS).contains(field) {
            return Err(bad(format!("{key} is out of range")));
        }
    }
    if row.min_buyin_cents > 0
        && row.max_buyin_cents > 0
        && row.min_buyin_cents > row.max_buyin_cents
    {
        return Err(bad("Minimum buy-in cannot exceed the maximum buy-in"));
    }
    // Small blind above the big blind is a typo, not a game.
    // Only checked when the caller is setting blinds, so a
    // name-only patch of a legacy/imported row with inverted
    // blinds is not trapped by data it is not touching.
    if (body.get("small_blind_cents").is_some() || body.get("big_blind_cents").is_some())
        && row.small_blind_cents > 0
        && row.big_blind_cents > 0
        && row.small_blind_cents > row.big_blind_cents
    {
        return Err(bad("Small blind cannot exceed the big blind"));
    }
    row.seats = body_i64(body, "seats", base.seats)?;
    if !(2..=limits::MAX_CASH_SEATS).contains(&row.seats) {
        return Err(bad(format!(
            "Seats must be between 2 and {}",
            limits::MAX_CASH_SEATS
        )));
    }
    if let Some(v) = body.get("tournament_id") {
        row.tournament_id = match v {
            Value::Null => None,
            v => {
                let id = v.as_i64().ok_or_else(|| bad("Invalid tournament"))?;
                if db::get_tournament(conn, id).map_err(internal)?.is_none() {
                    return Err(not_found("Tournament not found"));
                }
                Some(id)
            }
        };
    }
    if let Some(v) = body.get("season_id") {
        row.season_id = match v {
            Value::Null => None,
            v => {
                let id = v.as_i64().ok_or_else(|| bad("Invalid season"))?;
                if db::get_season(conn, id).map_err(internal)?.is_none() {
                    return Err(not_found("Season not found"));
                }
                Some(id)
            }
        };
    }
    Ok(row)
}

/// Refuse to set a tournament link while the tournaments module
/// is off: linking is a mixed-night action, and mixed routes 404
/// unless both modules are on — the cash endpoints must not be a
/// side door. The season link is the same shape: seasons are
/// only served while effectively enabled (they need
/// tournaments), so setting one then is a plain 404 too.
/// Clearing a link (null) is always allowed cleanup.
pub(crate) fn check_link_allowed(state: &AppState, body: &Value) -> Result<(), ApiError> {
    if !state.modules.tournaments && matches!(body.get("tournament_id"), Some(v) if !v.is_null()) {
        return Err(not_found("not found"));
    }
    if !state.modules.seasons_effective()
        && matches!(body.get("season_id"), Some(v) if !v.is_null())
    {
        return Err(not_found("not found"));
    }
    Ok(())
}

/// Create a session from validated fields. `default_name` fills
/// an empty/absent name (the mixed-night "open linked session"
/// flow); `tournament_id`, when given, overrides the body's link.
pub(crate) fn create_session_row(
    conn: &Connection,
    body: &Value,
    default_name: &str,
    tournament_id: Option<i64>,
) -> Result<CashSessionRow, ApiError> {
    let base = CashSessionRow {
        portable_id: String::new(),
        id: 0,
        name: default_name.to_string(),
        stakes_label: String::new(),
        small_blind_cents: 0,
        big_blind_cents: 0,
        min_buyin_cents: 0,
        max_buyin_cents: 0,
        seats: 9,
        status: "open".into(),
        tournament_id: None,
        season_id: None,
        opened_at: db::now_secs(),
        closed_at: None,
        counted_chips_cents: None,
        close_discrepancy_cents: None,
        closed_gap_secs: 0,
        notes: String::new(),
    };
    // A blank name means "use the default" when there is one
    // (the mixed-night open-linked flow sends the empty field).
    let owned_body: Value;
    let body = if !default_name.is_empty()
        && body
            .get("name")
            .is_some_and(|v| v.as_str().is_some_and(|name| name.trim().is_empty()))
    {
        let mut trimmed = body.clone();
        if let Some(object) = trimmed.as_object_mut() {
            object.remove("name");
        }
        owned_body = trimmed;
        &owned_body
    } else {
        body
    };
    let mut row = session_fields(conn, body, &base)?;
    if tournament_id.is_some() {
        row.tournament_id = tournament_id;
    }
    let id = insert_session_row(conn, &row, row.tournament_id, row.season_id)?;
    ensure_session(conn, id)
}

pub async fn create_session(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult {
    check_link_allowed(&state, &body)?;
    let conn = state.lock_db();
    let session = create_session_row(&conn, &body, "", None)?;
    Ok(Json(detail_view(&conn, &session, None)?))
}

pub async fn get_session(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    let conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    let counted = match query.get("counted_chips_cents") {
        None => None,
        Some(raw) => Some(
            raw.parse::<i64>()
                .ok()
                .filter(|c| (0..=limits::MAX_AMOUNT_CENTS).contains(c))
                .ok_or_else(|| bad("counted_chips_cents is out of range"))?,
        ),
    };
    Ok(Json(detail_view(&conn, &session, counted)?))
}

pub async fn update_session(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    check_link_allowed(&state, &body)?;
    let conn = state.lock_db();
    let current = ensure_session(&conn, id)?;
    let row = session_fields(&conn, &body, &current)?;
    // Same rule as the mixed link endpoint: a session linked to
    // one tournament cannot be moved straight to another, so a
    // combined checklist never silently changes which night it
    // settles. Unlink first (tournament_id: null), then link.
    if let (Some(existing), Some(new)) = (current.tournament_id, row.tournament_id) {
        if existing != new {
            return Err(conflict(
                "That cash session is already linked to another tournament; \
                 unlink it there first",
            ));
        }
    }
    if current.status != "open"
        && (row.stakes_label != current.stakes_label
            || row.small_blind_cents != current.small_blind_cents
            || row.big_blind_cents != current.big_blind_cents
            || row.min_buyin_cents != current.min_buyin_cents
            || row.max_buyin_cents != current.max_buyin_cents
            || row.seats != current.seats)
    {
        return Err(conflict(
            "This cash session is closed; only its name, notes and tournament/season links can change",
        ));
    }
    // Shrinking the table must not strand a seated player past the
    // new last seat.
    let max_seat_in_use: Option<i64> = conn.query_row(
        "SELECT MAX(seat_no) FROM cash_seats WHERE session_id=?1 AND status='seated'",
        params![id],
        |r| r.get(0),
    )?;
    if let Some(in_use) = max_seat_in_use {
        if row.seats < in_use {
            return Err(bad(format!(
                "Seat {in_use} is occupied; the table cannot shrink below it"
            )));
        }
    }
    conn.execute(
        "UPDATE cash_sessions SET name=?1, stakes_label=?2, small_blind_cents=?3, \
         big_blind_cents=?4, min_buyin_cents=?5, max_buyin_cents=?6, seats=?7, \
         tournament_id=?8, notes=?9, season_id=?10 WHERE id=?11",
        params![
            row.name,
            row.stakes_label,
            row.small_blind_cents,
            row.big_blind_cents,
            row.min_buyin_cents,
            row.max_buyin_cents,
            row.seats,
            row.tournament_id,
            row.notes,
            row.season_id,
            id,
        ],
    )?;
    let session = ensure_session(&conn, id)?;
    Ok(Json(detail_view(&conn, &session, None)?))
}

/// Delete a session that never took money. A session with ledger
/// entries (even voided ones) is history and stays; close it
/// instead.
pub async fn delete_session(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let mut conn = state.lock_db();
    ensure_session(&conn, id)?;
    let entries: i64 = conn.query_row(
        "SELECT COUNT(*) FROM cash_entries WHERE session_id=?1",
        params![id],
        |r| r.get(0),
    )?;
    if entries > 0 {
        return Err(conflict(
            "This session has ledger entries and cannot be deleted; close it instead",
        ));
    }
    let tx = conn.transaction()?;
    // The session's own settle checklist goes with it; no
    // orphaned settlement rows pointing at a gone source.
    super::settle::delete_checklists_for_cash_session(&tx, id)?;
    tx.execute("DELETE FROM cash_seats WHERE session_id=?1", params![id])?;
    tx.execute("DELETE FROM cash_sessions WHERE id=?1", params![id])?;
    tx.commit()?;
    Ok(Json(json!({ "ok": true })))
}

/// Keep waitlist positions contiguous 1..=n in arrival order after
/// an admit/remove.
pub(super) fn renumber_waitlist(conn: &Connection, session_id: i64) -> Result<(), ApiError> {
    let mut stmt = conn.prepare(
        "SELECT id FROM cash_seats WHERE session_id=?1 AND status='waitlist' \
         ORDER BY waitlist_pos, id",
    )?;
    let ids = stmt
        .query_map(params![session_id], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    for (index, seat_id) in ids.iter().enumerate() {
        conn.execute(
            "UPDATE cash_seats SET waitlist_pos=?1 WHERE id=?2",
            params![index as i64 + 1, seat_id],
        )?;
    }
    Ok(())
}

pub(crate) fn free_seat(seats: &[CashSeatRow], table_seats: i64) -> Option<i64> {
    let taken: std::collections::HashSet<i64> = seats
        .iter()
        .filter(|s| s.status == "seated")
        .filter_map(|s| s.seat_no)
        .collect();
    (1..=table_seats).find(|n| !taken.contains(n))
}

fn check_seat_no(
    seats: &[CashSeatRow],
    session: &CashSessionRow,
    seat_no: i64,
) -> Result<(), ApiError> {
    if !(1..=session.seats).contains(&seat_no) {
        return Err(bad(format!("Seat must be between 1 and {}", session.seats)));
    }
    if seats
        .iter()
        .any(|s| s.status == "seated" && s.seat_no == Some(seat_no))
    {
        return Err(conflict(format!("Seat {seat_no} is taken")));
    }
    Ok(())
}

pub(crate) fn ensure_player(conn: &Connection, player_id: i64) -> Result<db::Player, ApiError> {
    db::get_player(conn, player_id)
        .map_err(internal)?
        .ok_or_else(|| not_found("Player not found"))
}

/// Like `ensure_player`, but a deactivated player cannot take a
/// seat or put new money in. Settling up for someone deactivated
/// mid-session (cash-out, adjustment, edit, void) stays allowed
/// through the plain check, so nobody is trapped in the ledger.
pub(crate) fn ensure_active_player(
    conn: &Connection,
    player_id: i64,
) -> Result<db::Player, ApiError> {
    let player = ensure_player(conn, player_id)?;
    if !player.active {
        return Err(bad(
            "That player is inactive; reactivate them before seating them or recording money in",
        ));
    }
    Ok(player)
}

/// Seat a player, or waitlist them when the table is full (or when
/// `waitlist: true` forces it). An explicit `seat_no` must be free.
pub async fn add_seat(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    ensure_open(&session)?;
    let player_id = body["player_id"]
        .as_i64()
        .ok_or_else(|| bad("Choose a player"))?;
    ensure_active_player(&conn, player_id)?;
    let seats = load_seats(&conn, id)?;
    if seats
        .iter()
        .any(|s| s.player_id == player_id && s.status != "left")
    {
        return Err(conflict("That player is already seated or on the waitlist"));
    }
    let force_waitlist = body["waitlist"].as_bool() == Some(true);
    // An explicit seat and a forced waitlist spot contradict
    // each other; refuse instead of silently ignoring one (the
    // cash page can send both when the seat box is left filled).
    if force_waitlist && matches!(body.get("seat_no"), Some(v) if !v.is_null()) {
        return Err(bad("Choose either a seat number or the waitlist, not both"));
    }
    let (status, seat_no, waitlist_pos) = match body.get("seat_no") {
        Some(v) if !v.is_null() => {
            let seat_no = v.as_i64().ok_or_else(|| bad("Invalid seat"))?;
            check_seat_no(&seats, &session, seat_no)?;
            ("seated", Some(seat_no), None)
        }
        _ if !force_waitlist => match free_seat(&seats, session.seats) {
            Some(seat_no) => ("seated", Some(seat_no), None),
            None => ("waitlist", None, Some(next_waitlist_pos(&seats))),
        },
        _ => ("waitlist", None, Some(next_waitlist_pos(&seats))),
    };
    insert_seat_row(
        &conn,
        &CashSeatRow {
            id: 0,
            session_id: id,
            player_id,
            seat_no,
            waitlist_pos,
            status: status.into(),
            joined_at: db::now_secs(),
            left_at: None,
        },
        id,
        player_id,
    )?;
    Ok(Json(detail_view(&conn, &session, None)?))
}

pub(crate) fn next_waitlist_pos(seats: &[CashSeatRow]) -> i64 {
    seats
        .iter()
        .filter(|s| s.status == "waitlist")
        .filter_map(|s| s.waitlist_pos)
        .max()
        .unwrap_or(0)
        + 1
}

fn ensure_seat(conn: &Connection, session_id: i64, seat_id: i64) -> Result<CashSeatRow, ApiError> {
    let row = conn
        .query_row(
            &format!("SELECT {SEAT_COLS} FROM cash_seats WHERE id=?1 AND session_id=?2"),
            params![seat_id, session_id],
            seat_from_row,
        )
        .optional()?;
    row.ok_or_else(|| not_found("Seat not found"))
}

/// Admit a waitlisted player to a seat (the lowest free one, or an
/// explicit `seat_no`).
pub async fn admit_seat(
    State(state): State<AppState>,
    Path((id, seat_id)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    ensure_open(&session)?;
    let seat = ensure_seat(&conn, id, seat_id)?;
    if seat.status != "waitlist" {
        return Err(conflict("That player is not on the waitlist"));
    }
    let seats = load_seats(&conn, id)?;
    let seat_no = match body.get("seat_no") {
        Some(v) if !v.is_null() => {
            let seat_no = v.as_i64().ok_or_else(|| bad("Invalid seat"))?;
            check_seat_no(&seats, &session, seat_no)?;
            seat_no
        }
        _ => free_seat(&seats, session.seats)
            .ok_or_else(|| conflict("The table is full; no seat is free"))?,
    };
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE cash_seats SET status='seated', seat_no=?1, waitlist_pos=NULL, \
         joined_at=?2 WHERE id=?3",
        params![seat_no, db::now_secs(), seat_id],
    )?;
    renumber_waitlist(&tx, id)?;
    tx.commit()?;
    Ok(Json(detail_view(&conn, &session, None)?))
}

/// Remove a seated or waitlisted player (they left). The row stays
/// as history; the player can rejoin later as a new row.
pub async fn remove_seat(
    State(state): State<AppState>,
    Path((id, seat_id)): Path<(i64, i64)>,
) -> ApiResult {
    let mut conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    ensure_open(&session)?;
    let seat = ensure_seat(&conn, id, seat_id)?;
    if seat.status == "left" {
        return Err(conflict("That player has already left"));
    }
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE cash_seats SET status='left', waitlist_pos=NULL, left_at=?1 WHERE id=?2",
        params![db::now_secs(), seat_id],
    )?;
    renumber_waitlist(&tx, id)?;
    tx.commit()?;
    Ok(Json(detail_view(&conn, &session, None)?))
}

fn check_entry_amount(kind: &str, amount: i64) -> Result<(), ApiError> {
    if !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS).contains(&amount) {
        return Err(bad("Amount is out of range"));
    }
    if !cash::sign_ok(kind, amount) {
        return Err(bad(if kind == "adjustment" {
            "Adjustment amount cannot be zero"
        } else {
            "Amount must be positive"
        }));
    }
    Ok(())
}

fn body_chips(body: &Value, default: Option<i64>) -> Result<Option<i64>, ApiError> {
    match body.get("chips") {
        None => Ok(default),
        Some(Value::Null) => Ok(None),
        Some(v) => {
            let chips = v
                .as_i64()
                .filter(|c| (0..=limits::MAX_CHIPS).contains(c))
                .ok_or_else(|| bad("Chip count is out of range"))?;
            Ok(Some(chips))
        }
    }
}

/// Confirmation warnings for recording (or editing to) an entry
/// amount. The buy-in range is not a per-entry formality that a
/// top-up, a repeated buy-in or an edit can walk around:
///
/// - a buy-in below the minimum or above the maximum warns
///   (the original rule);
/// - a top-up above the maximum warns (top-ups below the
///   minimum are normal — topping a short stack up to the cap
///   — and do not);
/// - money in that first takes the player's cumulative in past
///   the maximum warns, so repeated at-cap buy-ins ask once at
///   the crossing instead of never (later rebuys past an
///   already-confirmed crossing do not nag every time; a
///   single entry above the cap still always asks);
/// - a cash-out above everything on the table warns: no stack
///   can be worth more than all the chips in play
///   (`money_on_table_excluding_this` is the table total before
///   this cash-out counts).
///
/// `cumulative_in_before` is the player's counting in-total
/// excluding this entry's (new) amount. Adjustments never warn:
/// they are explicit net corrections, not chip movements.
pub(crate) fn entry_warnings(
    session: &CashSessionRow,
    kind: &str,
    amount: i64,
    cumulative_in_before: i64,
    money_on_table_excluding_this: i64,
) -> Vec<String> {
    let mut warnings = Vec::new();
    let label = match kind {
        "buyin" => "Buy-in",
        "topup" => "Top-up",
        _ => "",
    };
    if kind == "buyin" && session.min_buyin_cents > 0 && amount < session.min_buyin_cents {
        warnings.push(format!(
            "Buy-in of {} is below the session minimum of {}.",
            money_text(amount),
            money_text(session.min_buyin_cents)
        ));
    }
    if matches!(kind, "buyin" | "topup") && session.max_buyin_cents > 0 {
        if amount > session.max_buyin_cents {
            warnings.push(format!(
                "{label} of {} is above the session maximum of {}.",
                money_text(amount),
                money_text(session.max_buyin_cents)
            ));
        } else if cumulative_in_before <= session.max_buyin_cents
            && cumulative_in_before.saturating_add(amount) > session.max_buyin_cents
        {
            warnings.push(format!(
                "This takes the player's total in to {}, above the session maximum buy-in of {}.",
                money_text(cumulative_in_before.saturating_add(amount)),
                money_text(session.max_buyin_cents)
            ));
        }
    }
    if kind == "cashout" && amount > money_on_table_excluding_this {
        warnings.push(format!(
            "Cash-out of {} exceeds the {} on the table. Check for a missing buy-in or a typo.",
            money_text(amount),
            money_text(money_on_table_excluding_this)
        ));
    }
    warnings
}

/// Record a buy-in / top-up / cash-out / adjustment. Amounts
/// that bend the session's rules ask for confirmation
/// (409 + `requires_confirmation`, retry with `confirm: true`)
/// rather than refusing outright — home games bend their own
/// rules, but not by accident. See `entry_warnings`.
pub async fn create_entry(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let mut conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    let receipt = Receipt::lookup(&conn, "cash", id, &body)?;
    if receipt.as_ref().and_then(|r| r.existing).is_some() {
        return Ok(Json(detail_view(&conn, &session, None)?).into_response());
    }
    ensure_open(&session)?;
    let player_id = body["player_id"]
        .as_i64()
        .ok_or_else(|| bad("Choose a player"))?;
    let kind = body["kind"]
        .as_str()
        .filter(|k| cash::KINDS.contains(k))
        .ok_or_else(|| bad("Kind must be buyin, topup, cashout or adjustment"))?
        .to_string();
    // New money in needs an active player; cashing out or
    // adjusting someone deactivated mid-session stays allowed.
    if matches!(kind.as_str(), "buyin" | "topup") {
        ensure_active_player(&conn, player_id)?;
    } else {
        ensure_player(&conn, player_id)?;
    }
    let amount = body["amount_cents"]
        .as_i64()
        .ok_or_else(|| bad("Enter an amount"))?;
    check_entry_amount(&kind, amount)?;
    let chips = body_chips(&body, None)?;
    let note = body_str(&body, "note", "")?;
    check_len(&note, limits::MAX_NOTES_CHARS, "Note")?;

    // The player must belong to the session: buy-ins/top-ups need
    // a seat, a cash-out can be recorded after leaving,
    // adjustments can correct anyone who took part. Taking part
    // means holding a seat at some point or already having a
    // counting entry — merely waitlisting and leaving is not
    // playing, so it earns neither a cash-out nor an adjustment.
    let seats = load_seats(&conn, id)?;
    let mine: Vec<&CashSeatRow> = seats.iter().filter(|s| s.player_id == player_id).collect();
    let seated = mine.iter().any(|s| s.status == "seated");
    let entries = load_entries(&conn, id)?;
    let took_part = mine.iter().any(|s| is_seated_stint(s))
        || entries
            .iter()
            .any(|e| e.player_id == player_id && e.voided_at.is_none());
    match kind.as_str() {
        "buyin" | "topup" if !seated => {
            return Err(bad("Seat the player before recording a buy-in or top-up"));
        }
        "cashout" | "adjustment" if !took_part => {
            return Err(bad("That player has not played in this session"));
        }
        _ => {}
    }

    let player_totals = cash::totals(
        entries
            .iter()
            .filter(|e| e.player_id == player_id)
            .map(entry_amounts),
    );
    let warnings = entry_warnings(
        &session,
        &kind,
        amount,
        player_totals.in_cents,
        session_totals(&entries).money_on_table_cents(),
    );
    if !warnings.is_empty() && body["confirm"].as_bool() != Some(true) {
        return Ok(warning_response(warnings));
    }

    let tx = conn.transaction()?;
    let row_id = insert_entry_row(
        &tx,
        &CashEntryRow {
            id: 0,
            session_id: id,
            player_id,
            kind,
            amount_cents: amount,
            chips,
            note,
            voided_at: None,
            created_at: db::now_secs(),
            edited_at: None,
            original_amount_cents: None,
        },
        id,
        player_id,
    )?;
    if let Some(r) = receipt {
        r.save(&tx, row_id)?;
    }
    tx.commit()?;
    Ok(Json(detail_view(&conn, &session, None)?).into_response())
}

fn ensure_entry(
    conn: &Connection,
    session_id: i64,
    entry_id: i64,
) -> Result<CashEntryRow, ApiError> {
    let row = conn
        .query_row(
            &format!("SELECT {ENTRY_COLS} FROM cash_entries WHERE id=?1 AND session_id=?2"),
            params![entry_id, session_id],
            entry_from_row,
        )
        .optional()?;
    row.ok_or_else(|| not_found("Entry not found"))
}

// A correction ID distinguishes even same-second edits and changes to
// chip counts or notes. Keep amount-only clients working as before.
fn check_revision(
    conn: &Connection,
    session: i64,
    entry: i64,
    body: &Value,
) -> Result<(), ApiError> {
    if let Some(expected) = body.get("revision") {
        let current: i64 = conn.query_row(
            "SELECT COALESCE(MAX(id),0) FROM cash_corrections WHERE session_id=?1 AND entry_id=?2",
            params![session, entry],
            |r| r.get(0),
        )?;
        if expected.as_i64() != Some(current) {
            return Err(conflict(
                "This entry changed. Refresh and review it before editing or voiding.",
            ));
        }
    }
    Ok(())
}

/// Edit an entry's amount, chip count or note. Totals recompute
/// from the ledger on the next read, so an edit is the whole
/// fix — but it is not a side door around the range/cash-out
/// warnings (an amount change re-checks them, with the same
/// confirm flow), and it leaves an audit trail: the
/// first-recorded amount is kept in `original_amount_cents`
/// and `edited_at` stamps the last change. A caller that sends
/// `expected_amount_cents` (the amount it saw when it opened
/// the edit) gets a 409 instead of silently overwriting a
/// concurrent editor's change.
pub async fn update_entry(
    State(state): State<AppState>,
    Path((id, entry_id)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    ensure_open(&session)?;
    let entry = ensure_entry(&conn, id, entry_id)?;
    check_revision(&conn, id, entry_id, &body)?;
    if entry.voided_at.is_some() {
        return Err(conflict(
            "A voided entry cannot be edited; record a new entry instead",
        ));
    }
    if let Some(expected) = body.get("expected_amount_cents") {
        let expected = expected
            .as_i64()
            .ok_or_else(|| bad("expected_amount_cents must be a whole number"))?;
        if expected != entry.amount_cents {
            return Err(conflict(
                "This entry was changed since you opened it; reload before editing",
            ));
        }
    }
    let amount = body_i64(&body, "amount_cents", entry.amount_cents)?;
    check_entry_amount(&entry.kind, amount)?;
    let chips = body_chips(&body, entry.chips)?;
    let note = body_str(&body, "note", &entry.note)?;
    check_len(&note, limits::MAX_NOTES_CHARS, "Note")?;

    if amount != entry.amount_cents {
        let entries = load_entries(&conn, id)?;
        let player_in = cash::totals(
            entries
                .iter()
                .filter(|e| e.player_id == entry.player_id)
                .map(entry_amounts),
        )
        .in_cents;
        let cumulative_in_before = if matches!(entry.kind.as_str(), "buyin" | "topup") {
            player_in.saturating_sub(entry.amount_cents)
        } else {
            player_in
        };
        let money_on_table_excluding_this = session_totals(&entries)
            .money_on_table_cents()
            .saturating_add(if entry.kind == "cashout" {
                entry.amount_cents
            } else {
                0
            });
        let warnings = entry_warnings(
            &session,
            &entry.kind,
            amount,
            cumulative_in_before,
            money_on_table_excluding_this,
        );
        if !warnings.is_empty() && body["confirm"].as_bool() != Some(true) {
            return Ok(warning_response(warnings));
        }
    }

    let changed = amount != entry.amount_cents || chips != entry.chips || note != entry.note;
    let (edited_at, original_amount_cents) = if changed {
        (
            Some(db::now_secs()),
            Some(entry.original_amount_cents.unwrap_or(entry.amount_cents)),
        )
    } else {
        (entry.edited_at, entry.original_amount_cents)
    };
    conn.execute(
        "UPDATE cash_entries SET amount_cents=?1, chips=?2, note=?3, \
         edited_at=?4, original_amount_cents=?5 WHERE id=?6",
        params![
            amount,
            chips,
            note,
            edited_at,
            original_amount_cents,
            entry_id
        ],
    )?;
    Ok(Json(detail_view(&conn, &session, None)?).into_response())
}

/// Void an entry: it stops counting everywhere, but the row stays
/// visible (struck through in the UI) as the audit trail.
pub async fn void_entry(
    State(state): State<AppState>,
    Path((id, entry_id)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    ensure_open(&session)?;
    let entry = ensure_entry(&conn, id, entry_id)?;
    check_revision(&conn, id, entry_id, &body)?;
    if entry.voided_at.is_some() {
        return Err(conflict("That entry has already been voided"));
    }
    let reason = body_str(&body, "note", "")?;
    let note = if reason.is_empty() {
        entry.note.clone()
    } else if entry.note.is_empty() {
        format!("[void: {reason}]")
    } else {
        format!("{} [void: {reason}]", entry.note)
    };
    check_len(&note, limits::MAX_NOTES_CHARS, "Note")?;
    conn.execute(
        "UPDATE cash_entries SET voided_at=?1, note=?2 WHERE id=?3",
        params![db::now_secs(), note, entry_id],
    )?;
    Ok(Json(detail_view(&conn, &session, None)?))
}

/// Close the session. The host may pass the counted value of
/// the chips still on the table; the balancing discrepancy is
/// `(out + counted) - in` (a missing count counts as zero
/// chips left). Confirmation (`confirm: true`, first attempt
/// 409 with the numbers) is needed when:
///
/// - the discrepancy is nonzero, or
/// - players are still seated, or a positive chip count is
///   entered: those stacks were never allocated to per-player
///   cash-outs, so even a perfectly balancing count leaves
///   settle-up holding the residual (sum of nets) for nobody
///   in particular — the session is not settle-ready until
///   everyone has cashed out individually.
///
/// Closing marks seated and waitlisted players left at the
/// close time (seat numbers kept as history), so a closed
/// session never lists anyone as still seated and seated time
/// stops at the close. The count + discrepancy are stored for
/// audit until a reopen clears them.
pub async fn close_session(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let mut conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    if session.status != "open" {
        return Err(conflict("This cash session is already closed"));
    }
    let counted = match body.get("counted_chips_cents") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_i64()
                .filter(|c| (0..=limits::MAX_AMOUNT_CENTS).contains(c))
                .ok_or_else(|| bad("Counted chips value is out of range"))?,
        ),
    };
    let totals = session_totals(&load_entries(&conn, id)?);
    let discrepancy = cash::discrepancy_cents(&totals, counted.unwrap_or(0));
    let seats = load_seats(&conn, id)?;
    let seated: Vec<&CashSeatRow> = seats.iter().filter(|s| s.status == "seated").collect();
    let waitlisted = seats.iter().filter(|s| s.status == "waitlist").count();
    // Sum of per-player nets: what settle-up cannot match to
    // another player while stacks stay unallocated.
    let residual_cents = totals.net_cents();

    let mut warnings = Vec::new();
    if discrepancy != 0 {
        let bought = money_text(totals.in_cents);
        let paid = money_text(totals.out_cents);
        warnings.push(if let Some(count) = counted {
            format!(
                "The chip count is {} {}. Bought in {bought}, cashed out {paid}, counted {}.",
                money_text(discrepancy.saturating_abs()),
                if discrepancy < 0 { "short" } else { "over" },
                money_text(count)
            )
        } else {
            let remaining = totals.money_on_table_cents();
            let summary = if remaining < 0 {
                format!("Cash-outs exceed buy-ins by {}.",money_text(remaining.saturating_abs()))
            } else {
                format!("{} is still on the table or unaccounted for.",money_text(remaining))
            };
            format!("{summary} Bought in {bought}, cashed out {paid}. Cash everyone out or enter a chip count before closing.")
        });
    }
    if !seated.is_empty() || counted.is_some_and(|c| c > 0) {
        let names: Vec<String> = {
            let players: HashMap<i64, String> = db::list_players(&conn, true)
                .map_err(internal)?
                .into_iter()
                .map(|p| (p.id, p.name))
                .collect();
            seated
                .iter()
                .map(|s| {
                    players
                        .get(&s.player_id)
                        .cloned()
                        .unwrap_or_else(|| format!("Player {}", s.player_id))
                })
                .collect()
        };
        let who = if names.is_empty() {
            "Nobody is seated, but".to_string()
        } else {
            format!(
                "{} still seated ({}), and",
                if names.len() == 1 {
                    "1 player is".to_string()
                } else {
                    format!("{} players are", names.len())
                },
                names.join(", ")
            )
        };
        let unallocated = counted.unwrap_or_else(|| totals.money_on_table_cents().max(0));
        let marks_left = if waitlisted > 0 {
            "seated and waitlisted"
        } else {
            "seated"
        };
        if unallocated == 0 && residual_cents == 0 {
            // Everyone has cashed out; only the seat state is
            // at stake, so say exactly that.
            warnings.push(format!(
                "{who} no money is left on the table. Confirming closes the \
                 session and marks {marks_left} players left at the close time."
            ));
        } else {
            warnings.push(format!(
                "{who} {} remains unallocated. Closing now leaves a residual balance of {} for the host to reconcile. Record each player's cash-out first. Confirming marks {marks_left} players left at the close time.",
                money_text(unallocated), money_text(residual_cents)
            ));
        }
    }
    if !warnings.is_empty() && body["confirm"].as_bool() != Some(true) {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({
                "error": warnings.join(" "),
                "warnings": warnings,
                "requires_confirmation": true,
                "discrepancy_cents": discrepancy,
                "money_on_table_cents": totals.money_on_table_cents(),
                "counted_chips_cents": counted,
                "seated_count": seated.len(),
                "waitlist_count": waitlisted,
                "residual_cents": residual_cents,
                "settle_ready": false,
            })),
        )
            .into_response());
    }
    let closed_at = db::now_secs();
    let tx = conn.transaction()?;
    close_rows(&tx, id, closed_at, counted, discrepancy)?;
    tx.commit()?;
    let session = ensure_session(&conn, id)?;
    Ok(Json(detail_view(&conn, &session, None)?).into_response())
}

/// Apply the same seat and ledger snapshot for a confirmed local close
/// and for an imported close that reconciles with the local table.
pub(super) fn close_rows(
    tx: &Connection,
    id: i64,
    closed_at: i64,
    counted: Option<i64>,
    discrepancy: i64,
) -> Result<(), ApiError> {
    tx.execute(
        "UPDATE cash_sessions SET status='closed', closed_at=?1, \
         counted_chips_cents=?2, close_discrepancy_cents=?3 WHERE id=?4",
        params![closed_at, counted, discrepancy, id],
    )?;
    // Nobody stays "seated" (or waitlisted) in a closed
    // session: stints end at the close, seat numbers stay as
    // history, and a later reopen does not resume them.
    tx.execute(
        "UPDATE cash_seats SET status='left', waitlist_pos=NULL, left_at=?1 \
         WHERE session_id=?2 AND status IN ('seated', 'waitlist')",
        params![closed_at, id],
    )?;
    Ok(())
}

/// Reopen a closed session to fix the ledger. The closed gap
/// is banked into `closed_gap_secs` so elapsed time excludes
/// it, any seat rows still marked seated/waitlisted (legacy or
/// imported sessions closed before close marked them left) are
/// ended at the old close time so seated time excludes the
/// gap too, and the stored count/discrepancy are cleared so
/// the balancing card never presents the previous close as
/// current. Players who want to play on are re-seated as new
/// stints; the reopened session starts with nobody seated.
pub async fn reopen_session(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let mut conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    if session.status == "open" {
        return Err(conflict("This cash session is already open"));
    }
    let now = db::now_secs();
    let gap = session
        .closed_at
        .map(|closed_at| now.saturating_sub(closed_at).max(0))
        .unwrap_or(0);
    let left_at = session.closed_at.unwrap_or(now);
    let tx = conn.transaction()?;
    tx.execute(
        "UPDATE cash_seats SET status='left', waitlist_pos=NULL, left_at=?1 \
         WHERE session_id=?2 AND status IN ('seated', 'waitlist')",
        params![left_at, id],
    )?;
    tx.execute(
        "UPDATE cash_sessions SET status='open', closed_at=NULL, \
         counted_chips_cents=NULL, close_discrepancy_cents=NULL, \
         closed_gap_secs=closed_gap_secs+?1 WHERE id=?2",
        params![gap, id],
    )?;
    tx.commit()?;
    let session = ensure_session(&conn, id)?;
    Ok(Json(detail_view(&conn, &session, None)?))
}

// ---------------------------------------------------------------------------
// Cash history stats + CSV export
// ---------------------------------------------------------------------------

/// One player's result in one session: ledger roll-up plus
/// seated time. `played` separates actually playing (held a
/// seat, or has a counting ledger entry) from merely waitlisting
/// and leaving, which is not a session in anyone's history.
struct PlayerSessionCash {
    session_id: i64,
    session_name: String,
    status: String,
    opened_at: i64,
    closed_at: Option<i64>,
    season_id: Option<i64>,
    totals: Totals,
    seated_secs: i64,
    played: bool,
}

impl PlayerSessionCash {
    fn view(&self) -> Value {
        json!({
            "session_id": self.session_id,
            "name": self.session_name,
            "status": self.status,
            "opened_at": self.opened_at,
            "closed_at": self.closed_at,
            "season_id": self.season_id,
            "in_cents": self.totals.in_cents,
            "out_cents": self.totals.out_cents,
            "adjustment_cents": self.totals.adjustment_cents,
            "net_cents": self.totals.net_cents(),
            "seated_secs": self.seated_secs,
            "hourly_cents": cash::hourly_cents(self.totals.net_cents(), self.seated_secs),
        })
    }
}

/// Every player's per-session cash results, keyed by player.
/// Entries and seats are grouped by session (and player) in one
/// pass each: this runs under the global DB mutex for the
/// roster/player/season pages, so the old per-session filter
/// over every entry and seat — O(sessions × entries), with a
/// per-player seat filter inside — could stall the clock on a
/// large database.
fn player_session_cash(
    conn: &Connection,
    player: Option<i64>,
    now: i64,
) -> Result<HashMap<i64, Vec<PlayerSessionCash>>, ApiError> {
    let sessions = load_sessions_for(conn, player)?;
    // session -> player -> ledger totals, plus who has a
    // counting (non-voided) entry there.
    let mut totals: HashMap<i64, HashMap<i64, Totals>> = HashMap::new();
    let mut counting: std::collections::HashSet<(i64, i64)> = Default::default();
    for entry in load_all_entries_for(conn, player)? {
        totals
            .entry(entry.session_id)
            .or_default()
            .entry(entry.player_id)
            .or_default()
            .add(entry_amounts(&entry));
        if entry.voided_at.is_none() {
            counting.insert((entry.session_id, entry.player_id));
        }
    }
    // session -> player -> seated stints; and every player with
    // any seat row in the session (waitlist-only included, so
    // they still get a not-played row as before).
    type StintsBySession = HashMap<i64, HashMap<i64, Vec<(i64, Option<i64>)>>>;
    let mut stints: StintsBySession = HashMap::new();
    let mut seat_players: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut seen_seat_players: std::collections::HashSet<(i64, i64)> = Default::default();
    for seat in load_all_seats_for(conn, player)? {
        if seen_seat_players.insert((seat.session_id, seat.player_id)) {
            seat_players
                .entry(seat.session_id)
                .or_default()
                .push(seat.player_id);
        }
        if is_seated_stint(&seat) {
            stints
                .entry(seat.session_id)
                .or_default()
                .entry(seat.player_id)
                .or_default()
                .push((seat.joined_at, seat.left_at));
        }
    }
    let mut out: HashMap<i64, Vec<PlayerSessionCash>> = HashMap::new();
    for session in &sessions {
        let end_cap = session_end_cap(session, now);
        let session_totals = totals.get(&session.id);
        let session_stints = stints.get(&session.id);
        let mut player_ids: Vec<i64> = session_totals
            .map(|rows| rows.keys().copied().collect())
            .unwrap_or_default();
        if let Some(players) = seat_players.get(&session.id) {
            let known: std::collections::HashSet<i64> = player_ids.iter().copied().collect();
            for player_id in players {
                if !known.contains(player_id) {
                    player_ids.push(*player_id);
                }
            }
        }
        for player_id in player_ids {
            let held_seat = session_stints.is_some_and(|rows| rows.contains_key(&player_id));
            let seated_secs = session_stints
                .and_then(|rows| rows.get(&player_id))
                .map(|rows| cash::seated_secs(rows.iter().copied(), end_cap))
                .unwrap_or(0);
            out.entry(player_id).or_default().push(PlayerSessionCash {
                session_id: session.id,
                session_name: session.name.clone(),
                status: session.status.clone(),
                opened_at: session.opened_at,
                closed_at: session.closed_at,
                season_id: session.season_id,
                totals: session_totals
                    .and_then(|rows| rows.get(&player_id))
                    .copied()
                    .unwrap_or_default(),
                seated_secs,
                played: held_seat || counting.contains(&(session.id, player_id)),
            });
        }
    }
    Ok(out)
}

/// Summary over a player's played sessions: count, net, seated
/// time, hourly rate, best/worst session by net (ties go to the
/// earlier session, deterministically).
fn cash_summary(rows: &[PlayerSessionCash]) -> Value {
    let played: Vec<&PlayerSessionCash> = rows.iter().filter(|r| r.played).collect();
    let net: i64 = played
        .iter()
        .fold(0i64, |acc, r| acc.saturating_add(r.totals.net_cents()));
    let seated_secs: i64 = played
        .iter()
        .fold(0i64, |acc, r| acc.saturating_add(r.seated_secs));
    let extreme = |want_best: bool| {
        played
            .iter()
            .min_by(|a, b| {
                let by_net = if want_best {
                    b.totals.net_cents().cmp(&a.totals.net_cents())
                } else {
                    a.totals.net_cents().cmp(&b.totals.net_cents())
                };
                by_net
                    .then_with(|| a.opened_at.cmp(&b.opened_at))
                    .then_with(|| a.session_id.cmp(&b.session_id))
            })
            .map(|r| r.view())
    };
    json!({
        "sessions": played.len(),
        "net_cents": net,
        "seated_secs": seated_secs,
        "hourly_cents": cash::hourly_cents(net, seated_secs),
        "best_session": extreme(true),
        "worst_session": extreme(false),
    })
}

/// One player's cash history for the player stats endpoint.
/// Admin-only data: the caller gates on admin + cash module.
pub fn player_cash_view(conn: &Connection, player_id: i64) -> Result<Value, ApiError> {
    let all = player_session_cash(conn, Some(player_id), db::now_secs())?;
    let rows = all.get(&player_id).map(Vec::as_slice).unwrap_or(&[]);
    let mut history: Vec<&PlayerSessionCash> = rows.iter().filter(|r| r.played).collect();
    history.sort_by(|a, b| {
        b.opened_at
            .cmp(&a.opened_at)
            .then_with(|| b.session_id.cmp(&a.session_id))
    });
    let mut view = cash_summary(rows);
    view["history"] = json!(history.iter().map(|r| r.view()).collect::<Vec<_>>());
    Ok(view)
}

/// Per-player cash summaries for the admin roster. Admin-only
/// route (cash module), like every cash endpoint.
pub async fn list_player_stats(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let all = player_session_cash(&conn, None, db::now_secs())?;
    let mut players: Vec<Value> = all
        .iter()
        .filter_map(|(player_id, rows)| {
            let summary = cash_summary(rows);
            if summary["sessions"].as_u64().unwrap_or(0) == 0 {
                return None;
            }
            let mut row = summary;
            row["player_id"] = json!(player_id);
            Some(row)
        })
        .collect();
    players.sort_by_key(|p| p["player_id"].as_i64().unwrap_or(0));
    Ok(Json(json!({ "players": players })))
}

/// Cash picture for one season: net per player (for the
/// standings column), the linked sessions, and per-player
/// totals including players who only played cash. Admin-only
/// data: the caller gates on admin + cash module.
pub fn season_cash_view(conn: &Connection, season_id: i64) -> Result<Value, ApiError> {
    let now = db::now_secs();
    let sessions: Vec<CashSessionRow> = load_sessions(conn)?
        .into_iter()
        .filter(|s| s.season_id == Some(season_id))
        .collect();
    let all = player_session_cash(conn, None, now)?;
    let names: HashMap<i64, String> = db::list_players(conn, true)
        .map_err(internal)?
        .into_iter()
        .map(|p| (p.id, p.name))
        .collect();

    let mut by_player: HashMap<i64, Vec<&PlayerSessionCash>> = HashMap::new();
    for (player_id, rows) in &all {
        for row in rows
            .iter()
            .filter(|r| r.played && r.season_id == Some(season_id))
        {
            by_player.entry(*player_id).or_default().push(row);
        }
    }
    let mut net_by_player = serde_json::Map::new();
    let mut players: Vec<Value> = Vec::new();
    for (player_id, rows) in &by_player {
        let net: i64 = rows
            .iter()
            .fold(0i64, |acc, r| acc.saturating_add(r.totals.net_cents()));
        let seated_secs: i64 = rows
            .iter()
            .fold(0i64, |acc, r| acc.saturating_add(r.seated_secs));
        net_by_player.insert(player_id.to_string(), json!(net));
        players.push(json!({
            "player_id": player_id,
            "name": names
                .get(player_id)
                .cloned()
                .unwrap_or_else(|| format!("Player {player_id}")),
            "sessions": rows.len(),
            "net_cents": net,
            "seated_secs": seated_secs,
            "hourly_cents": cash::hourly_cents(net, seated_secs),
        }));
    }
    players.sort_by(|a, b| {
        b["net_cents"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["net_cents"].as_i64().unwrap_or(0))
            .then_with(|| {
                a["name"]
                    .as_str()
                    .unwrap_or("")
                    .cmp(b["name"].as_str().unwrap_or(""))
            })
    });

    // Session totals and player counts in one pass over the
    // already-loaded per-player rows (avoids scanning cash_entries
    // a second time under the global DB mutex).
    let mut totals: HashMap<i64, Totals> = HashMap::new();
    let mut player_counts: HashMap<i64, usize> = HashMap::new();
    for rows in by_player.values() {
        for row in rows {
            let entry = totals.entry(row.session_id).or_default();
            entry.in_cents = entry.in_cents.saturating_add(row.totals.in_cents);
            entry.out_cents = entry.out_cents.saturating_add(row.totals.out_cents);
            entry.adjustment_cents = entry
                .adjustment_cents
                .saturating_add(row.totals.adjustment_cents);
            *player_counts.entry(row.session_id).or_default() += 1;
        }
    }
    let session_views: Vec<Value> = sessions
        .iter()
        .map(|session| {
            let mut view = session_view(session);
            view["totals"] = totals_view(&totals.get(&session.id).copied().unwrap_or_default());
            view["player_count"] = json!(player_counts.get(&session.id).copied().unwrap_or(0));
            view
        })
        .collect();

    Ok(json!({
        "net_by_player": Value::Object(net_by_player),
        "players": players,
        "sessions": session_views,
    }))
}

fn csv_filename(session: &CashSessionRow, suffix: &str) -> String {
    let base = slug(&session.name);
    let base = if base.is_empty() {
        format!("cash-session-{}", session.id)
    } else {
        base
    };
    format!("{base}-{suffix}.csv")
}

/// Session ledger as CSV (admin-only, cash module). Amounts are
/// plain decimals; buy-in/top-up/cash-out are positive magnitudes
/// whose direction is the kind, adjustments are signed — the
/// stored convention. Voided rows are included and flagged, and
/// edited rows carry their first-recorded amount, so the file
/// explains the totals like the ledger page does. Timestamps
/// are Unix seconds.
pub async fn entries_csv(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    let detail = detail_view(&conn, &session, None)?;
    let mut out = String::from(
        "entry_id,created_at_unix,player,kind,amount,chips,note,voided,voided_at_unix,\
         edited_at_unix,original_amount\n",
    );
    if let Some(entries) = detail["entries"].as_array() {
        for e in entries {
            out.push_str(&format!(
                "{},{},{},{},{},{},{},{},{},{},{}\n",
                e["id"].as_i64().unwrap_or(0),
                e["created_at"].as_i64().unwrap_or(0),
                csv_field(e["name"].as_str().unwrap_or("")),
                csv_field(e["kind"].as_str().unwrap_or("")),
                csv_money(e["amount_cents"].as_i64().unwrap_or(0)),
                e["chips"]
                    .as_i64()
                    .map(|c| c.to_string())
                    .unwrap_or_default(),
                csv_field(e["note"].as_str().unwrap_or("")),
                if e["voided_at"].is_null() {
                    "no"
                } else {
                    "yes"
                },
                e["voided_at"]
                    .as_i64()
                    .map(|t| t.to_string())
                    .unwrap_or_default(),
                e["edited_at"]
                    .as_i64()
                    .map(|t| t.to_string())
                    .unwrap_or_default(),
                e["original_amount_cents"]
                    .as_i64()
                    .map(csv_money)
                    .unwrap_or_default(),
            ));
        }
    }
    Ok(csv_response(csv_filename(&session, "cash-entries"), out))
}

/// Per-player session summary as CSV (admin-only, cash module):
/// in/out/adjustments/net, seated time and hourly rate (blank
/// under 15 minutes seated), counting entry count and voided
/// entry count as separate columns.
pub async fn summary_csv(
    State(state): State<AppState>,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let session = ensure_session(&conn, id)?;
    let detail = detail_view(&conn, &session, None)?;
    let mut out = String::from(
        "player,seat_status,in,out,adjustments,net,seated_hours,seated_secs,hourly,\
         entries,voided_entries\n",
    );
    if let Some(players) = detail["players"].as_array() {
        for p in players {
            let seated_secs = p["seated_secs"].as_i64().unwrap_or(0);
            out.push_str(&format!(
                "{},{},{},{},{},{},{:.2},{},{},{},{}\n",
                csv_field(p["name"].as_str().unwrap_or("")),
                csv_field(p["seat_status"].as_str().unwrap_or("")),
                csv_money(p["in_cents"].as_i64().unwrap_or(0)),
                csv_money(p["out_cents"].as_i64().unwrap_or(0)),
                csv_money(p["adjustment_cents"].as_i64().unwrap_or(0)),
                csv_money(p["net_cents"].as_i64().unwrap_or(0)),
                seated_secs as f64 / 3600.0,
                seated_secs,
                p["hourly_cents"]
                    .as_i64()
                    .map(csv_money)
                    .unwrap_or_default(),
                p["entry_count"].as_i64().unwrap_or(0),
                p["voided_entry_count"].as_i64().unwrap_or(0),
            ));
        }
    }
    Ok(csv_response(csv_filename(&session, "cash-summary"), out))
}
