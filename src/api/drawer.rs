//! A count is a snapshot of specific cash movements, never a posting
//! against the player or the source game.
use super::*;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::HashSet;

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize, Deserialize)]
pub struct DrawerCount {
    label: String,
    opening_cents: i64,
    counted_cents: i64,
    other_cents: i64,
    note: String,
    sessions: Vec<i64>,
    tournaments: Vec<i64>,
    promotions: Vec<i64>,
    #[serde(default)]
    #[cfg_attr(test, ts(optional))]
    review: Option<String>,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Serialize)]
pub struct DrawerMovement {
    pub label: String,
    pub incoming: i64,
    pub outgoing: i64,
}
fn distinct(ids: &[i64]) -> Result<(), ApiError> {
    if ids.len() > 100 || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        return Err(bad("Choose each source once, up to 100 of each kind"));
    }
    Ok(())
}

pub async fn history(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let mut stmt = conn.prepare("SELECT snapshot FROM drawer_counts ORDER BY id DESC LIMIT 50")?;
    let mut history = vec![];
    for raw in stmt.query_map([], |r| r.get::<_, String>(0))? {
        history.push(serde_json::from_str::<Value>(&raw?).map_err(|e| internal(e.into()))?);
    }
    Ok(Json(
        json!({"history":history,"promotions":promotions::drawer_movements(&conn)?}),
    ))
}

pub async fn count(State(state): State<AppState>, Json(mut input): Json<DrawerCount>) -> ApiResult {
    let review = input.review.take();
    let max = limits::MAX_AMOUNT_CENTS;
    if input.label.trim().is_empty()
        || !(0..=max).contains(&input.opening_cents)
        || !(0..=max).contains(&input.counted_cents)
        || !(-max..=max).contains(&input.other_cents)
        || (input.other_cents != 0 && input.note.trim().is_empty())
    {
        return Err(bad(
            "Check drawer name, amounts and reason for other movements",
        ));
    }
    check_len(&input.label, 100, "Label")?;
    check_len(&input.note, 500, "Note")?;
    distinct(&input.sessions)?;
    distinct(&input.tournaments)?;
    distinct(&input.promotions)?;
    if !state.modules.tournaments && !input.tournaments.is_empty() {
        return Err(not_found("Tournaments disabled"));
    }
    let mut conn = state.lock_db();
    let tx = conn.transaction()?;
    let mut movements = vec![];
    for &id in &input.sessions {
        let session = cash::ensure_session(&tx, id)?;
        let deferred: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM settlements WHERE
        ((source_kind='cash' AND source_id=?1) OR (source_kind='mixed' AND source_id=?2))
        AND (paid_at IS NOT NULL OR credit_recorded_at IS NOT NULL))",
            params![id, session.tournament_id],
            |r| r.get(0),
        )?;
        if deferred {
            return Err(conflict(
                "Exclude deferred games and record only their actual cash movements under Other",
            ));
        }
        let totals = cash::session_totals(&cash::load_entries(&tx, id)?);
        movements.push(DrawerMovement {
            label: format!("Cash #{id} · {}", session.name),
            incoming: totals.in_cents,
            outgoing: totals.out_cents,
        });
    }
    for &id in &input.tournaments {
        let t = db::get_tournament(&tx, id)
            .map_err(internal)?
            .ok_or_else(|| not_found("Unknown tournament"))?;
        if t.status == "cancelled" || payouts::net_started(&tx, id)? {
            return Err(conflict("Exclude cancelled or deferred tournaments"));
        }
        let incoming = state::aggregates(&tx, id)
            .map_err(internal)?
            .total_amount_cents;
        let outgoing=tx.query_row("SELECT COALESCE(SUM(CASE WHEN prize_paid THEN payout_cents ELSE 0 END + bounty_paid_cents),0) FROM results WHERE tournament_id=?1",[id],|r|r.get(0))?;
        movements.push(DrawerMovement {
            label: format!("Tournament #{id} · {}", t.name),
            incoming,
            outgoing,
        });
    }
    if !input.promotions.is_empty() {
        let mut options = promotions::drawer_movements(&tx)?;
        for id in &input.promotions {
            movements.push(
                options
                    .remove(id)
                    .ok_or_else(|| conflict("Promotion payment changed. Refresh the drawer."))?,
            );
        }
    }
    let mut balance = i128::from(input.opening_cents) + i128::from(input.other_cents);
    for row in &movements {
        balance += i128::from(row.incoming) - i128::from(row.outgoing);
    }
    if balance.abs() > 9_000_000_000_000_000 {
        return Err(bad("Drawer total exceeds supported range"));
    }
    let expected = balance as i64;
    let mut snapshot = json!({"input":input,"movements":movements,"expected_cents":expected,"difference_cents":input.counted_cents-expected});
    let revision: i64 = tx.query_row("SELECT COALESCE(MAX(id),0) FROM drawer_counts", [], |r| {
        r.get(0)
    })?;
    let digest = crate::auth::hex(&Sha256::digest(format!("{revision}:{snapshot}").as_bytes()));
    snapshot["recorded_at"] = json!(db::now_secs());
    if let Some(value) = review {
        if value != digest {
            return Err(conflict(
                "Drawer or source amounts changed. Preview a fresh count.",
            ));
        }
        tx.execute(
            "INSERT INTO drawer_counts(snapshot) VALUES(?1)",
            [snapshot.to_string()],
        )?;
        tx.commit()?;
    }
    Ok(Json(json!({"snapshot":snapshot,"review":digest})))
}
