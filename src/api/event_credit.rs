//! Event-credit ledger: per-player credit toward a future main
//! event, accrued automatically from funded tournament entries.
//!
//! Accruals are recorded on the entry rows themselves
//! (`entries.event_credit_cents`, snapshotted from the tournament
//! settings at entry time), so undoing or deleting an entry
//! reverses its accrual exactly. Adjustments are redemptions
//! (negative) and manual corrections (either sign).
//!
//! Vesting is derived from the tournament's status — there is no
//! separate vesting record and no schema change. An entry accrual
//! counts toward the redeemable balance only once its tournament
//! is `finished`. While the tournament is scheduled, running,
//! paused (or in any other non-finished, non-cancelled state) the
//! accrual is *pending*: visible, but not redeemable. Cancelling
//! a tournament *voids* its accruals: they never vest, and no
//! ledger rows are written to reverse them. So a balance is
//! `SUM(vested entries) + SUM(event_credit_adjustments)`, and a
//! new adjustment may never create or deepen a negative balance
//! (a positive correction may partially cure a pre-existing
//! negative balance, e.g. one left by a redemption recorded
//! before vesting existed). Positive manual adjustments are
//! immediately vested — they are not tied to a tournament.
//!
//! Deleting a finished tournament removes its vested accruals
//! (entries cascade-delete) while redemptions remain, so deletion
//! is guarded: see `check_tournament_removal`.
//!
//! This is deliberately separate from the host credit ledger
//! (`api::credit`): event credit is restricted credit, never cash
//! on deposit, and must not offset host debt or ageing. It gates
//! with the tournaments module, not the credit module — the
//! per-profile `event_credit_cents` amount is the toggle (0 = off).

use super::*;
use rusqlite::Connection;

/// One player's event-credit position. `accrued_cents` is the
/// *vested* accrual (finished tournaments only) for backward
/// compatibility with existing callers; `pending_cents` is
/// accrued in tournaments that have not finished yet and is not
/// redeemable; `cancelled_cents` was voided by cancellation.
#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub player_id: i64,
    pub accrued_cents: i64,
    pub pending_cents: i64,
    pub cancelled_cents: i64,
    pub adjusted_cents: i64,
}

impl Balance {
    /// Redeemable balance: vested accruals plus adjustments.
    /// Pending and cancelled accruals never count.
    pub fn balance_cents(&self) -> i64 {
        self.accrued_cents.saturating_add(self.adjusted_cents)
    }
}

/// Vested/pending/cancelled accruals plus adjustments for one
/// player (all zero when no activity).
pub fn balance_for(conn: &Connection, player_id: i64) -> Result<Balance, ApiError> {
    let (mut accrued, mut pending, mut cancelled) = (0i64, 0i64, 0i64);
    {
        // One grouped query joining tournaments: the status alone
        // decides which bucket each entry's (clamped) accrual
        // lands in. Unknown statuses are pending, never vested.
        let mut stmt = conn
            .prepare(
                "SELECT CASE WHEN t.status='finished' THEN 'vested' \
                             WHEN t.status='cancelled' THEN 'cancelled' \
                             ELSE 'pending' END, \
                        COALESCE(SUM(MIN(MAX(e.event_credit_cents,0),?2)),0) \
                 FROM entries e JOIN tournaments t ON t.id = e.tournament_id \
                 WHERE e.player_id=?1 GROUP BY 1",
            )
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map(params![player_id, limits::MAX_AMOUNT_CENTS], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .map_err(|e| internal(e.into()))?;
        for row in rows {
            let (bucket, cents) = row.map_err(|e| internal(e.into()))?;
            match bucket.as_str() {
                "vested" => accrued = cents,
                "cancelled" => cancelled = cents,
                _ => pending = cents,
            }
        }
    }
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
        pending_cents: pending,
        cancelled_cents: cancelled,
        adjusted_cents: adjusted,
    })
}

/// Guard for deleting a tournament, mirroring
/// `promotions::check_event_removal`. Only a finished tournament
/// holds vested accrual; deleting it cascade-deletes its entries
/// (and their accruals) while redemptions/adjustments, which
/// reference only the player, remain. If that would take any
/// player's balance below zero the deletion is refused (409)
/// until a correcting positive adjustment is recorded first.
/// Pending (unfinished) and cancelled (void) accruals are not
/// redeemable, so deleting those tournaments needs no guard —
/// and cancelling needs none either: vesting voids the pending
/// accrual by derivation, with no ledger writes.
pub(super) fn check_tournament_removal(conn: &Connection, id: i64) -> Result<(), ApiError> {
    let status: Option<String> = conn
        .query_row("SELECT status FROM tournaments WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|e| internal(e.into()))?;
    if status.as_deref() != Some("finished") {
        return Ok(());
    }
    let mut stmt = conn
        .prepare(
            "SELECT p.id, p.name, \
                    COALESCE(SUM(MIN(MAX(e.event_credit_cents,0),?2)),0) AS removed \
             FROM entries e JOIN players p ON p.id = e.player_id \
             WHERE e.tournament_id=?1 \
             GROUP BY p.id, p.name HAVING removed > 0 \
             ORDER BY p.name, p.id",
        )
        .map_err(|e| internal(e.into()))?;
    let rows = stmt
        .query_map(params![id, limits::MAX_AMOUNT_CENTS], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })
        .map_err(|e| internal(e.into()))?;
    let mut blockers: Vec<(String, i64, i64)> = Vec::new();
    for row in rows {
        let (player_id, name, removed) = row.map_err(|e| internal(e.into()))?;
        let balance = balance_for(conn, player_id)?.balance_cents();
        if removed > 0 && balance < removed {
            blockers.push((name, removed, balance));
        }
    }
    if let Some((name, removed, balance)) = blockers.first() {
        let others = blockers.len() - 1;
        let others = if others == 0 {
            String::new()
        } else if others == 1 {
            " (1 other player is similarly affected)".to_string()
        } else {
            format!(" ({others} other players are similarly affected)")
        };
        return Err(conflict(format!(
            "cannot delete this tournament: it holds {removed} cents of vested \
             event credit for {name}, whose balance is {balance} cents, so \
             deleting it would take that balance below zero{others}; record a \
             correcting positive event-credit adjustment first, then delete"
        )));
    }
    Ok(())
}

/// GET /api/event-credit — every player with vested, pending or
/// cancelled accruals or adjustments, plus the most recent
/// adjustments for audit. `accrued_cents`/`funded_entries` count
/// vested (finished-tournament) accruals only; pending accruals
/// are reported separately and are not part of the balance.
pub async fn overview(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let mut stmt = conn
        .prepare(
            "SELECT p.id, p.name, p.nickname, \
                    COALESCE(a.accrued,0), COALESCE(a.funded_entries,0), \
                    COALESCE(j.adjusted,0), COALESCE(j.redeemed,0), \
                    COALESCE(a.pending,0), COALESCE(a.cancelled,0), \
                    COALESCE(a.pending_entries,0) \
             FROM players p \
             LEFT JOIN (SELECT e.player_id, \
                               SUM(CASE WHEN t.status='finished' \
                                        THEN MIN(MAX(e.event_credit_cents,0),?1) \
                                        ELSE 0 END) AS accrued, \
                               SUM(CASE WHEN t.status='finished' \
                                             AND e.event_credit_cents>0 \
                                        THEN 1 ELSE 0 END) AS funded_entries, \
                               SUM(CASE WHEN t.status='finished' \
                                              OR t.status='cancelled' \
                                        THEN 0 \
                                        ELSE MIN(MAX(e.event_credit_cents,0),?1) \
                                   END) AS pending, \
                               SUM(CASE WHEN t.status='cancelled' \
                                        THEN MIN(MAX(e.event_credit_cents,0),?1) \
                                        ELSE 0 END) AS cancelled, \
                               SUM(CASE WHEN t.status='finished' \
                                              OR t.status='cancelled' \
                                        THEN 0 \
                                        WHEN e.event_credit_cents>0 THEN 1 \
                                        ELSE 0 END) AS pending_entries \
                        FROM entries e \
                        JOIN tournaments t ON t.id = e.tournament_id \
                        GROUP BY e.player_id) a \
               ON a.player_id = p.id \
             LEFT JOIN (SELECT player_id, \
                               SUM(MIN(MAX(amount_cents,-?1),?1)) AS adjusted, \
                               SUM(CASE WHEN kind='redeem' \
                                        THEN -MIN(MAX(amount_cents,-?1),0) \
                                        ELSE 0 END) AS redeemed \
                        FROM event_credit_adjustments GROUP BY player_id) j \
               ON j.player_id = p.id \
             WHERE COALESCE(a.accrued,0) != 0 OR COALESCE(a.pending,0) != 0 \
                OR COALESCE(a.cancelled,0) != 0 OR j.player_id IS NOT NULL \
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
                "pending_cents": r.get::<_, i64>(7)?,
                "cancelled_cents": r.get::<_, i64>(8)?,
                "funded_entries": r.get::<_, i64>(4)?,
                "pending_entries": r.get::<_, i64>(9)?,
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
    let total_pending: i64 = players
        .iter()
        .map(|p| p["pending_cents"].as_i64().unwrap_or(0))
        .fold(0i64, i64::saturating_add);
    let adjustments = recent_adjustments(&conn, None, 50)?;
    Ok(Json(json!({
        "players": players,
        "total_balance_cents": total_balance,
        "total_pending_cents": total_pending,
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
/// every accrual (tied to its tournament entry, with the
/// tournament's status and whether the accrual has vested) and
/// adjustment.
pub async fn player_detail(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    let conn = state.lock_db();
    let player = db::get_player(&conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("player not found"))?;
    let balance = balance_for(&conn, id)?;
    let mut stmt = conn
        .prepare(
            "SELECT e.id, e.tournament_id, t.name, e.kind, e.event_credit_cents, \
                    e.created_at, t.status \
             FROM entries e JOIN tournaments t ON t.id = e.tournament_id \
             WHERE e.player_id=?1 AND e.event_credit_cents > 0 \
             ORDER BY e.id",
        )
        .map_err(|e| internal(e.into()))?;
    let rows = stmt
        .query_map(params![id], |r| {
            let status: String = r.get(6)?;
            Ok(json!({
                "entry_id": r.get::<_, i64>(0)?,
                "tournament_id": r.get::<_, i64>(1)?,
                "tournament_name": r.get::<_, String>(2)?,
                "kind": r.get::<_, String>(3)?,
                "amount_cents": r.get::<_, i64>(4)?,
                "created_at": r.get::<_, i64>(5)?,
                "tournament_status": status,
                "vested": status == "finished",
            }))
        })
        .map_err(|e| internal(e.into()))?;
    let accruals: Vec<Value> = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Json(json!({
        "player_id": player.id,
        "name": player.name,
        "accrued_cents": balance.accrued_cents,
        "pending_cents": balance.pending_cents,
        "cancelled_cents": balance.cancelled_cents,
        "adjusted_cents": balance.adjusted_cents,
        "balance_cents": balance.balance_cents(),
        "accruals": accruals,
        "adjustments": recent_adjustments(&conn, Some(id), 200)?,
    })))
}

/// POST /api/event-credit/adjustments — record a redemption or a
/// manual correction. `amount_cents` is the signed balance delta:
/// negative for `redeem`, either sign (non-zero) for `adjustment`.
/// Only the vested balance can be spent: pending accruals do not
/// count. An adjustment may never create or deepen a negative
/// balance, but a positive correction that only partially cures
/// a pre-existing negative balance is allowed. Positive manual
/// adjustments are immediately vested.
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
    let new_balance = balance.balance_cents().saturating_add(amount);
    if new_balance < 0 && amount < 0 {
        return Err(conflict(format!(
            "event credit balance is {} cents vested ({} cents pending, not \
             redeemable until its tournament finishes); that would take it \
             below zero",
            balance.balance_cents(),
            balance.pending_cents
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
        "balance_cents": new_balance,
        "pending_cents": balance.pending_cents,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Connection {
        let conn = db::open(":memory:").unwrap();
        conn.execute_batch(
            "INSERT INTO players (id, name, created_at) VALUES (1,'Ann',1),(2,'Ben',1);
             INSERT INTO tournaments (id, name, status, buyin_cents, event_credit_cents, created_at)
                 VALUES (1,'Weekly','finished',10000,500,1),(2,'Main','scheduled',20000,0,1);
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
        // Ann: buy-in + re-entry in the finished tournament vest
        // $5 each; the rebuy accrues 0.
        let ann = balance_for(&conn, 1).unwrap();
        assert_eq!(ann.accrued_cents, 1000);
        assert_eq!(ann.pending_cents, 0);
        assert_eq!(ann.cancelled_cents, 0);
        assert_eq!(ann.balance_cents(), 1000);
        assert_eq!(balance_for(&conn, 2).unwrap().balance_cents(), 500);
        // Deleting (undoing) the re-entry reverses its accrual.
        conn.execute("DELETE FROM entries WHERE kind='reentry'", [])
            .unwrap();
        assert_eq!(balance_for(&conn, 1).unwrap().balance_cents(), 500);
        // Redemption + correction ride on top of vested accruals.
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

    #[test]
    fn vesting_depends_on_tournament_status() {
        let conn = db::open(":memory:").unwrap();
        conn.execute_batch(
            "INSERT INTO players (id, name, created_at) VALUES (1,'Ann',1);
             INSERT INTO tournaments (id, name, status, buyin_cents, event_credit_cents, created_at) VALUES
                 (1,'Done','finished',10000,500,1),
                 (2,'Live','running',10000,500,1),
                 (3,'Soon','scheduled',10000,500,1),
                 (4,'Held','paused',10000,500,1),
                 (5,'Odd','mystery',10000,500,1),
                 (6,'Off','cancelled',10000,500,1);
             INSERT INTO entries (tournament_id, player_id, kind, amount_cents, chips, event_credit_cents, created_at) VALUES
                 (1,1,'buyin',10000,25000,500,10),
                 (2,1,'buyin',10000,25000,500,10),
                 (3,1,'buyin',10000,25000,500,10),
                 (4,1,'buyin',10000,25000,500,10),
                 (5,1,'buyin',10000,25000,500,10),
                 (6,1,'buyin',10000,25000,500,10);",
        )
        .unwrap();
        let ann = balance_for(&conn, 1).unwrap();
        // Only the finished tournament vests; running, scheduled,
        // paused and unknown statuses are pending; cancelled is
        // void. Neither pending nor cancelled is redeemable.
        assert_eq!(ann.accrued_cents, 500);
        assert_eq!(ann.pending_cents, 2000);
        assert_eq!(ann.cancelled_cents, 500);
        assert_eq!(ann.balance_cents(), 500);
        // Finishing the live tournament vests its accrual;
        // cancelling the scheduled one voids its pending accrual.
        conn.execute_batch(
            "UPDATE tournaments SET status='finished' WHERE id=2;
             UPDATE tournaments SET status='cancelled' WHERE id=3;",
        )
        .unwrap();
        let ann = balance_for(&conn, 1).unwrap();
        assert_eq!(ann.accrued_cents, 1000);
        assert_eq!(ann.pending_cents, 1000);
        assert_eq!(ann.cancelled_cents, 1000);
        assert_eq!(ann.balance_cents(), 1000);
    }

    #[test]
    fn delete_guard_blocks_only_when_balance_would_go_negative() {
        let conn = fixture();
        // Unredeemed vested accrual: deleting is allowed (the
        // accrual is erased with the entries).
        check_tournament_removal(&conn, 1).unwrap();
        // Ann redeems everything she vested here; Ben does not.
        conn.execute_batch(
            "INSERT INTO event_credit_adjustments (player_id,kind,amount_cents,note,created_at)
                 VALUES (1,'redeem',-1000,'Main Event entry',40);",
        )
        .unwrap();
        let err = check_tournament_removal(&conn, 1).unwrap_err();
        assert_eq!(err.0, StatusCode::CONFLICT);
        assert!(err.1.contains("Ann"), "names the blocker: {}", err.1);
        assert!(
            err.1.contains("correcting positive"),
            "names the remedy: {}",
            err.1
        );
        assert!(!err.1.contains("other player"), "Ben is fine: {}", err.1);
        // A correcting positive adjustment unblocks the deletion.
        conn.execute_batch(
            "INSERT INTO event_credit_adjustments (player_id,kind,amount_cents,note,created_at)
                 VALUES (1,'adjustment',1000,'correction',50);",
        )
        .unwrap();
        check_tournament_removal(&conn, 1).unwrap();
        // Non-finished tournaments hold no vested accrual, so the
        // guard never blocks them (or a missing tournament).
        check_tournament_removal(&conn, 2).unwrap();
        check_tournament_removal(&conn, 999).unwrap();
    }

    #[test]
    fn delete_guard_names_first_blocker_alphabetically_and_counts_others() {
        let conn = fixture();
        // Both players redeem in full: both block deletion.
        conn.execute_batch(
            "INSERT INTO event_credit_adjustments (player_id,kind,amount_cents,note,created_at)
                 VALUES (1,'redeem',-1000,'Main Event entry',40),
                        (2,'redeem',-500,'Main Event entry',40);",
        )
        .unwrap();
        let err = check_tournament_removal(&conn, 1).unwrap_err();
        assert!(err.1.contains("Ann"), "first alphabetically: {}", err.1);
        assert!(err.1.contains("1 other player"), "counts rest: {}", err.1);
    }

    #[tokio::test]
    async fn adjustment_never_creates_or_deepens_negative_but_may_partially_cure() {
        let app = AppState::builder()
            .db(db::open(":memory:").unwrap())
            .build();
        {
            let conn = app.lock_db();
            // A pre-existing negative balance, as a redemption
            // recorded before vesting (against a then-unfinished
            // tournament) would leave behind.
            conn.execute_batch(
                "INSERT INTO players (id, name, created_at) VALUES (1,'Ann',1);
                 INSERT INTO event_credit_adjustments (player_id,kind,amount_cents,note,created_at)
                     VALUES (1,'redeem',-500,'legacy redemption',40);",
            )
            .unwrap();
        }
        // Deepening it is refused...
        let err = create_adjustment(
            State(app.clone()),
            Json(json!({"player_id":1,"kind":"adjustment","amount_cents":-100})),
        )
        .await
        .unwrap_err();
        assert_eq!(err.0, StatusCode::CONFLICT);
        // ...but a partial positive cure lands even though the
        // balance is still negative afterwards.
        let Json(cured) = create_adjustment(
            State(app.clone()),
            Json(json!({"player_id":1,"kind":"adjustment","amount_cents":200})),
        )
        .await
        .unwrap();
        assert_eq!(cured["balance_cents"], -300);
        assert_eq!(cured["pending_cents"], 0);
        // And a full cure brings it back to zero.
        let Json(cured) = create_adjustment(
            State(app.clone()),
            Json(json!({"player_id":1,"kind":"adjustment","amount_cents":300})),
        )
        .await
        .unwrap();
        assert_eq!(cured["balance_cents"], 0);
    }

    #[tokio::test]
    async fn overview_separates_redemptions_from_negative_adjustments_and_keeps_zero_net() {
        let app = AppState::builder()
            .db(db::open(":memory:").unwrap())
            .build();
        {
            let conn = app.lock_db();
            conn.execute_batch(
                "INSERT INTO players (id, name, created_at) VALUES (1,'Ann',1),(2,'Ben',1);
                 INSERT INTO tournaments (id, name, status, buyin_cents, event_credit_cents, created_at)
                     VALUES (1,'Weekly','finished',10000,500,1);
                 INSERT INTO entries (tournament_id, player_id, kind, amount_cents, chips, event_credit_cents, created_at)
                     VALUES (1,1,'buyin',10000,25000,2000,10);
                 INSERT INTO event_credit_adjustments (player_id,kind,amount_cents,note,created_at) VALUES
                     (1,'redeem',-500,'Main Event',20),
                     (1,'adjustment',-300,'correction down',30),
                     (1,'adjustment',200,'correction up',40),
                     (2,'adjustment',500,'manual grant',20),
                     (2,'redeem',-500,'spent grant',30);",
            )
            .unwrap();
        }
        let Json(body) = overview(State(app)).await.unwrap();
        let players = body["players"].as_array().unwrap();
        assert_eq!(players.len(), 2, "zero-net adjustment-only player kept");
        let ann = &players[0];
        assert_eq!(ann["name"], "Ann");
        assert_eq!(ann["redeemed_cents"], 500, "only kind=redeem counts");
        assert_eq!(ann["adjusted_cents"], -600);
        assert_eq!(ann["balance_cents"], 1400);
        let ben = &players[1];
        assert_eq!(ben["name"], "Ben");
        assert_eq!(ben["redeemed_cents"], 500);
        assert_eq!(ben["adjusted_cents"], 0);
        assert_eq!(ben["balance_cents"], 0);
    }
}
