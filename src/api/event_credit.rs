//! Event-credit ledger: per-player credit toward a future main
//! event, accrued automatically from funded tournament entries.
//!
//! Accruals are recorded on the entry rows themselves
//! (`entries.event_credit_cents`, snapshotted from the tournament
//! settings at entry time), so a balance is always
//! `SUM(entries) + SUM(event_credit_adjustments)` and undoing or
//! deleting an entry reverses its accrual exactly. Adjustments
//! are redemptions (negative) and manual corrections (either
//! sign); a balance may never go negative.
//!
//! This is deliberately separate from the host credit ledger
//! (`api::credit`): event credit is restricted credit, never cash
//! on deposit, and must not offset host debt or ageing. It gates
//! with the tournaments module, not the credit module — the
//! per-profile `event_credit_cents` amount is the toggle (0 = off).

use super::*;
use rusqlite::Connection;

/// One player's event-credit position.
#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub player_id: i64,
    pub accrued_cents: i64,
    pub adjusted_cents: i64,
}

impl Balance {
    pub fn balance_cents(&self) -> i64 {
        self.accrued_cents.saturating_add(self.adjusted_cents)
    }
}

/// Accrued + adjusted totals for one player (0/0 when no activity).
pub fn balance_for(conn: &Connection, player_id: i64) -> Result<Balance, ApiError> {
    let accrued: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(MIN(MAX(event_credit_cents,0),?2)),0) \
             FROM entries WHERE player_id=?1",
            params![player_id, limits::MAX_AMOUNT_CENTS],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?;
    let adjusted: i64 = conn
        .query_row(
            "SELECT COALESCE(SUM(MIN(MAX(amount_cents,-?2),?2)),0) \
             FROM event_credit_adjustments WHERE player_id=?1",
            params![player_id, limits::MAX_AMOUNT_CENTS],
            |r| r.get(0),
        )
        .map_err(|e| internal(e.into()))?;
    Ok(Balance {
        player_id,
        accrued_cents: accrued,
        adjusted_cents: adjusted,
    })
}

/// GET /api/event-credit — every player with accruals, adjustments
/// or a balance, plus the most recent adjustments for audit.
pub async fn overview(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let mut stmt = conn
        .prepare(
            "SELECT p.id, p.name, p.nickname, \
                    COALESCE(a.accrued,0), COALESCE(a.funded_entries,0), \
                    COALESCE(j.adjusted,0), COALESCE(j.redeemed,0) \
             FROM players p \
             LEFT JOIN (SELECT player_id, \
                               SUM(MIN(MAX(event_credit_cents,0),?1)) AS accrued, \
                               SUM(event_credit_cents>0) AS funded_entries \
                        FROM entries GROUP BY player_id) a \
               ON a.player_id = p.id \
             LEFT JOIN (SELECT player_id, \
                               SUM(MIN(MAX(amount_cents,-?1),?1)) AS adjusted, \
                               -SUM(MIN(amount_cents,0)) AS redeemed \
                        FROM event_credit_adjustments GROUP BY player_id) j \
               ON j.player_id = p.id \
             WHERE COALESCE(a.accrued,0) != 0 OR COALESCE(j.adjusted,0) != 0 \
             ORDER BY p.name",
        )
        .map_err(|e| internal(e.into()))?;
    let rows = stmt
        .query_map(params![limits::MAX_AMOUNT_CENTS], |r| {
            let accrued: i64 = r.get(3)?;
            let adjusted: i64 = r.get(5)?;
            Ok(json!({
                "player_id": r.get::<_, i64>(0)?,
                "name": r.get::<_, String>(1)?,
                "nickname": r.get::<_, String>(2)?,
                "accrued_cents": accrued,
                "funded_entries": r.get::<_, i64>(4)?,
                "adjusted_cents": adjusted,
                "redeemed_cents": r.get::<_, i64>(6)?,
                "balance_cents": accrued.saturating_add(adjusted),
            }))
        })
        .map_err(|e| internal(e.into()))?;
    let players: Vec<Value> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let total_balance: i64 = players
        .iter()
        .map(|p| p["balance_cents"].as_i64().unwrap_or(0))
        .fold(0i64, i64::saturating_add);
    let adjustments = recent_adjustments(&conn, None, 50)?;
    Ok(Json(json!({
        "players": players,
        "total_balance_cents": total_balance,
        "adjustments": adjustments,
    })))
}

fn recent_adjustments(
    conn: &Connection,
    player_id: Option<i64>,
    limit: i64,
) -> Result<Vec<Value>, ApiError> {
    let mut stmt = conn
        .prepare(
            "SELECT j.id, j.player_id, p.name, j.kind, j.amount_cents, j.note, j.created_at \
             FROM event_credit_adjustments j JOIN players p ON p.id = j.player_id \
             WHERE (?1 IS NULL OR j.player_id = ?1) \
             ORDER BY j.id DESC LIMIT ?2",
        )
        .map_err(|e| internal(e.into()))?;
    let rows = stmt
        .query_map(params![player_id, limit], |r| {
            Ok(json!({
                "id": r.get::<_, i64>(0)?,
                "player_id": r.get::<_, i64>(1)?,
                "player_name": r.get::<_, String>(2)?,
                "kind": r.get::<_, String>(3)?,
                "amount_cents": r.get::<_, i64>(4)?,
                "note": r.get::<_, String>(5)?,
                "created_at": r.get::<_, i64>(6)?,
            }))
        })
        .map_err(|e| internal(e.into()))?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// GET /api/event-credit/players/{id} — one player's audit trail:
/// every accrual (tied to its tournament entry) and adjustment.
pub async fn player_detail(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let player = db::get_player(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("player not found"))?;
    let balance = balance_for(&conn, id)?;
    let mut stmt = conn
        .prepare(
            "SELECT e.id, e.tournament_id, t.name, e.kind, e.event_credit_cents, e.created_at \
             FROM entries e JOIN tournaments t ON t.id = e.tournament_id \
             WHERE e.player_id=?1 AND e.event_credit_cents != 0 \
             ORDER BY e.id",
        )
        .map_err(|e| internal(e.into()))?;
    let rows = stmt
        .query_map(params![id], |r| {
            Ok(json!({
                "entry_id": r.get::<_, i64>(0)?,
                "tournament_id": r.get::<_, i64>(1)?,
                "tournament_name": r.get::<_, String>(2)?,
                "kind": r.get::<_, String>(3)?,
                "amount_cents": r.get::<_, i64>(4)?,
                "created_at": r.get::<_, i64>(5)?,
            }))
        })
        .map_err(|e| internal(e.into()))?;
    let accruals: Vec<Value> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Json(json!({
        "player_id": player.id,
        "name": player.name,
        "accrued_cents": balance.accrued_cents,
        "adjusted_cents": balance.adjusted_cents,
        "balance_cents": balance.balance_cents(),
        "accruals": accruals,
        "adjustments": recent_adjustments(&conn, Some(id), 200)?,
    })))
}

/// POST /api/event-credit/adjustments — record a redemption or a
/// manual correction. `amount_cents` is the signed balance delta:
/// negative for `redeem`, either sign (non-zero) for `adjustment`.
/// The resulting balance may not go negative.
pub async fn create_adjustment(
    State(state): State<AppState>,
    Json(body): Json<Value>,
) -> ApiResult {
    let player_id = body
        .get("player_id")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("player_id is required"))?;
    let kind = body.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    let amount = body
        .get("amount_cents")
        .and_then(|v| v.as_i64())
        .ok_or_else(|| bad("amount_cents is required"))?;
    let note = body
        .get("note")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    check_len(&note, limits::MAX_NOTES_CHARS, "Note")?;
    let sign_ok = match kind {
        "redeem" => amount < 0,
        "adjustment" => amount != 0,
        _ => return Err(bad("kind must be \"redeem\" or \"adjustment\"")),
    };
    if !sign_ok || !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS).contains(&amount) {
        return Err(bad(
            "amount_cents must be negative for a redemption and non-zero for an adjustment",
        ));
    }
    let mut db = state.lock_db();
    let conn = db.transaction()?;
    if db::get_player(&conn, player_id)
        .map_err(internal)?
        .is_none()
    {
        return Err(not_found("player not found"));
    }
    let balance = balance_for(&conn, player_id)?;
    if balance.balance_cents().saturating_add(amount) < 0 {
        return Err(conflict(format!(
            "event credit balance is {} cents; that would take it below zero",
            balance.balance_cents()
        )));
    }
    conn.execute(
        "INSERT INTO event_credit_adjustments (player_id, kind, amount_cents, note, created_at) \
         VALUES (?1,?2,?3,?4,?5)",
        params![player_id, kind, amount, note, db::now_secs()],
    )
    .map_err(|e| internal(e.into()))?;
    let id = conn.last_insert_rowid();
    conn.commit()?;
    drop(db);
    state.broadcast_watched();
    Ok(Json(json!({
        "id": id,
        "player_id": player_id,
        "kind": kind,
        "amount_cents": amount,
        "balance_cents": balance.balance_cents().saturating_add(amount),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Connection {
        let conn = db::open(":memory:").unwrap();
        conn.execute_batch(
            "INSERT INTO players (id, name, created_at) VALUES (1,'Ann',1),(2,'Ben',1);
             INSERT INTO tournaments (id, name, buyin_cents, event_credit_cents, created_at)
                 VALUES (1,'Weekly',10000,500,1),(2,'Main',20000,0,1);
             INSERT INTO entries (tournament_id, player_id, kind, amount_cents, chips, event_credit_cents, created_at) VALUES
                 (1,1,'buyin',10000,25000,500,10),
                 (1,1,'reentry',10000,25000,500,20),
                 (1,1,'rebuy',5000,10000,0,30),
                 (1,2,'buyin',10000,25000,500,10);",
        )
        .unwrap();
        conn
    }

    #[test]
    fn balance_accrues_per_funded_entry_and_reverses_with_entry() {
        let conn = fixture();
        // Ann: buy-in + re-entry accrue $5 each; the rebuy accrues 0.
        let ann = balance_for(&conn, 1).unwrap();
        assert_eq!(ann.accrued_cents, 1000);
        assert_eq!(ann.balance_cents(), 1000);
        assert_eq!(balance_for(&conn, 2).unwrap().balance_cents(), 500);
        // Deleting (undoing) the re-entry reverses its accrual.
        conn.execute("DELETE FROM entries WHERE kind='reentry'", [])
            .unwrap();
        assert_eq!(balance_for(&conn, 1).unwrap().balance_cents(), 500);
        // Redemption + correction ride on top of accruals.
        conn.execute_batch(
            "INSERT INTO event_credit_adjustments (player_id,kind,amount_cents,note,created_at)
                 VALUES (1,'redeem',-500,'Main Event entry',40),
                        (1,'adjustment',250,'goodwill',50);",
        )
        .unwrap();
        let ann = balance_for(&conn, 1).unwrap();
        assert_eq!(ann.adjusted_cents, -250);
        assert_eq!(ann.balance_cents(), 250);
    }
}
