//! Cash collected at entry is already paid. Only gross prizes and remaining
//! bounties leave the host's cash box. These marks are private to admins.
use super::*;

pub(super) fn cash_started(conn: &Connection, id: i64) -> Result<bool, ApiError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM results WHERE tournament_id=?1
        AND (prize_paid OR bounty_paid_cents>0))",
        [id],
        |r| r.get(0),
    )?)
}

pub(super) fn net_started(conn: &Connection, id: i64) -> Result<bool, ApiError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM settlements WHERE source_kind IN ('tournament','mixed')
        AND source_id=?1 AND (paid_at IS NOT NULL OR credit_recorded_at IS NOT NULL))",
        [id],
        |r| r.get(0),
    )?)
}

fn view(conn: &Connection, id: i64) -> ApiResult {
    let t = db::get_tournament(conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("Tournament not found"))?;
    if t.status != "finished" {
        return Err(conflict("Finalize the tournament before paying prizes"));
    }
    let mut stmt=conn.prepare("SELECT r.player_id,p.name,r.payout_cents,r.bounty_cents,r.prize_paid,
        r.bounty_paid_cents,r.cash_paid_revision FROM results r JOIN players p ON p.id=r.player_id
        WHERE r.tournament_id=?1 AND (r.payout_cents>0 OR r.bounty_cents>0) ORDER BY r.finish_position,p.name")?;
    let rows = stmt
        .query_map([id], |r| {
            let prize: i64 = r.get(2)?;
            let bounty: i64 = r.get(3)?;
            let prize_paid: bool = r.get(4)?;
            let bounty_paid: i64 = r.get(5)?;
            let due = if prize_paid { 0 } else { prize } + (bounty - bounty_paid);
            Ok(
                json!({"player_id":r.get::<_,i64>(0)?,"name":r.get::<_,String>(1)?,
            "prize_cents":prize,"bounty_cents":bounty,"prize_paid":prize_paid,
            "bounty_paid_cents":bounty_paid,"revision":r.get::<_,i64>(6)?,"due_cents":due}),
            )
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Json(
        json!({"players":rows,"net_started":net_started(conn,id)?}),
    ))
}

pub async fn get(State(state): State<AppState>, Path(id): Path<i64>) -> ApiResult {
    view(&state.lock_db(), id)
}

#[derive(Deserialize)]
pub struct Payment {
    player_id: i64,
    prize_paid: bool,
    bounty_paid_cents: i64,
    revision: i64,
}

pub async fn update(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(mark): Json<Payment>,
) -> ApiResult {
    let conn = state.lock_db();
    if net_started(&conn, id)? {
        return Err(conflict("Net transfers were already paid. Review deferred payments before recording cash payouts."));
    }
    // Match the version displayed to the host so two tabs cannot overwrite
    // each other's corrections or pay a changed balance.
    let changed = conn.execute(
        "UPDATE results SET prize_paid=?1,bounty_paid_cents=?2,
        cash_paid_revision=cash_paid_revision+1 WHERE tournament_id=?3 AND player_id=?4
        AND cash_paid_revision=?5 AND (?1=0 OR payout_cents>0) AND ?2 BETWEEN 0 AND bounty_cents
        AND (payout_cents>0 OR bounty_cents>0)
        AND EXISTS(SELECT 1 FROM tournaments WHERE id=?3 AND status='finished')",
        params![
            mark.prize_paid,
            mark.bounty_paid_cents,
            id,
            mark.player_id,
            mark.revision
        ],
    )?;
    if changed == 0 {
        return Err(conflict(
            "Payout changed or amount is invalid. Refresh the payout list and check the amount.",
        ));
    }
    view(&conn, id)
}
