//! Admin-only settle-up API: who-pays-whom for a cash session, a
//! finished tournament, or a mixed night (a tournament plus all
//! its linked cash sessions), with a persisted paid checklist.
//!
//! Settle-up is not its own module: the cash endpoints live under
//! `/api/cash/…` (gated by the cash module), the tournament
//! endpoints under `/api/tournaments/…` (gated by tournaments) and
//! the mixed-night endpoints under `/api/mixed/…` (gated by both),
//! so each source settles exactly while its modules are enabled.
//! The math is pure (`crate::settle`); this module loads nets,
//! persists checklists, and renders recaps.
//!
//! Money integrity — one active checklist per night:
//!
//! * A checklist is identified by (source kind, source id, mode,
//!   host, absorb). A mixed checklist's source id is the
//!   *tournament* id: combined settle-up aggregates the
//!   tournament net (counted once) with the cash nets of *all*
//!   linked sessions, whichever session's panel you opened it
//!   from. Mixed rows also stamp `tournament_id`, so relinking a
//!   session can never retarget a checklist at another night.
//! * Checklists *overlap* when they settle any of the same
//!   money: same source in another mode/host/absorb setting, or
//!   a mixed checklist against its tournament-only and cash-only
//!   parts. Cash-only and tournament-only checklists for one
//!   night do not overlap each other (disjoint pools) and may
//!   coexist. Generating a checklist deletes every overlapping
//!   one — with the 409 confirmation flow whenever paid or
//!   credit-recorded marks would be replaced — so the same debt
//!   cannot be paid or recorded twice from parallel checklists.
//!   Views surface overlapping siblings and their marks, and
//!   marking/recording is refused while an overlapping sibling
//!   already has marks (legacy/imported parallels included).
//! * Replacing a checklist carries paid/credit-recorded state
//!   onto identical transfers. Credit-recorded transfers that
//!   are not in the new set have their ledger pair reversed
//!   (offsetting adjustments naming the originals) in the same
//!   transaction, so re-recording can never duplicate them;
//!   when the originals cannot be identified (legacy/imported
//!   rows) or the credit module is off, the confirmation warning
//!   says so specifically before anything is replaced.
//! * `settlement_checklists` is the generation marker: an empty
//!   checklist (everyone square) is still generated, and goes
//!   stale when nets later produce transfers.
//!
//! Withheld event credit is collected in every mode: unlike the
//! promo/house slices (gone by design), it is a persistent host
//! liability that player balances claim, so plain minimised
//! settle-up routes exactly that slice to the host
//! (`settle::absorb_amount`) and only the promo/house remainder
//! stays residual. Absorb-all and host-bank already route the
//! whole residual to the host and never double-count it. A
//! minimised checklist over withheld credit therefore names a
//! host in its identity; the preview may omit the host (with a
//! warning), but generating or marking such a checklist without
//! one is refused — including legacy host-less checklists saved
//! before this rule, which must be regenerated with a host so
//! the credit is actually collected.
//!
//! Checklist lifecycle: `GET …/settle` is a read-only preview
//! (proposed transfers plus any persisted checklist state).
//! `POST …/settle/generate` persists the proposed set as above.
//! Regenerating an unchanged set with no overlapping sibling is
//! a no-op that keeps every mark. Every handler loads its
//! source under the same DB lock as the mutation it performs,
//! so a checklist is never built from a stale snapshot.

use super::*;
use crate::settle::{self, Net, Transfer};

#[derive(Debug, Clone)]
pub struct SettlementRow {
    pub id: i64,
    pub source_kind: String,
    pub source_id: i64,
    pub mode: String,
    pub host_player_id: Option<i64>,
    pub absorb_residual: bool,
    pub from_player_id: i64,
    pub to_player_id: i64,
    pub amount_cents: i64,
    pub paid_at: Option<i64>,
    pub paid_changed_at: i64,
    pub credit_recorded_at: Option<i64>,
    /// Mixed checklists only: the tournament they settle (equal
    /// to `source_id`). `Some(0)` marks a pre-aggregate legacy
    /// row that could not be attributed; it never matches a
    /// live source. `None` for cash/tournament rows.
    pub tournament_id: Option<i64>,
    /// Credit-ledger pair written by record-credit, so a
    /// replacement can reverse exactly those entries.
    pub credit_repayment_txn_id: Option<i64>,
    pub credit_withdrawal_txn_id: Option<i64>,
    pub created_at: i64,
}

/// One generated checklist (the header/marker row). Exists even
/// when the checklist has zero transfers.
#[derive(Debug, Clone)]
pub struct ChecklistRow {
    pub id: i64,
    pub source_kind: String,
    pub source_id: i64,
    pub mode: String,
    pub host_player_id: Option<i64>,
    pub absorb_residual: bool,
    pub tournament_id: Option<i64>,
    /// Sessions a mixed checklist aggregated when generated.
    pub cash_session_ids: Vec<i64>,
    pub generated_at: i64,
}

const SETTLEMENT_COLS: &str = "id, source_kind, source_id, mode, host_player_id, \
    absorb_residual, from_player_id, to_player_id, amount_cents, paid_at, \
    credit_recorded_at, tournament_id, credit_repayment_txn_id, \
    credit_withdrawal_txn_id, created_at, paid_changed_at";

fn settlement_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<SettlementRow> {
    Ok(SettlementRow {
        id: r.get(0)?,
        source_kind: r.get(1)?,
        source_id: r.get(2)?,
        mode: r.get(3)?,
        host_player_id: r.get(4)?,
        absorb_residual: r.get::<_, i64>(5)? != 0,
        from_player_id: r.get(6)?,
        to_player_id: r.get(7)?,
        amount_cents: r.get(8)?,
        paid_at: r.get(9)?,
        credit_recorded_at: r.get(10)?,
        tournament_id: r.get(11)?,
        credit_repayment_txn_id: r.get(12)?,
        credit_withdrawal_txn_id: r.get(13)?,
        created_at: r.get(14)?,
        paid_changed_at: r.get(15)?,
    })
}

const CHECKLIST_COLS: &str = "id, source_kind, source_id, mode, host_player_id, \
    absorb_residual, tournament_id, cash_session_ids, generated_at";

fn checklist_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<ChecklistRow> {
    let cash_session_ids: String = r.get(7)?;
    Ok(ChecklistRow {
        id: r.get(0)?,
        source_kind: r.get(1)?,
        source_id: r.get(2)?,
        mode: r.get(3)?,
        host_player_id: r.get(4)?,
        absorb_residual: r.get::<_, i64>(5)? != 0,
        tournament_id: r.get(6)?,
        cash_session_ids: serde_json::from_str(&cash_session_ids).unwrap_or_default(),
        generated_at: r.get(8)?,
    })
}

pub fn load_all_settlements(conn: &Connection) -> Result<Vec<SettlementRow>, ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SETTLEMENT_COLS} FROM settlements ORDER BY source_kind, source_id, id"
    ))?;
    let rows = stmt.query_map([], settlement_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn load_all_checklists(conn: &Connection) -> Result<Vec<ChecklistRow>, ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {CHECKLIST_COLS} FROM settlement_checklists \
         ORDER BY source_kind, source_id, id"
    ))?;
    let rows = stmt.query_map([], checklist_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Insert helpers shared with the transfer import, which remaps
/// player/source IDs to local ones.
pub fn insert_settlement_row(conn: &Connection, row: &SettlementRow) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT INTO settlements(source_kind, source_id, mode, host_player_id, \
         absorb_residual, from_player_id, to_player_id, amount_cents, paid_at, \
         credit_recorded_at, tournament_id, credit_repayment_txn_id, \
         credit_withdrawal_txn_id, created_at, paid_changed_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
        params![
            row.source_kind,
            row.source_id,
            row.mode,
            row.host_player_id,
            row.absorb_residual as i64,
            row.from_player_id,
            row.to_player_id,
            row.amount_cents,
            row.paid_at,
            row.credit_recorded_at,
            row.tournament_id,
            row.credit_repayment_txn_id,
            row.credit_withdrawal_txn_id,
            row.created_at,
            row.paid_changed_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn insert_checklist_row(conn: &Connection, row: &ChecklistRow) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT OR IGNORE INTO settlement_checklists(source_kind, source_id, mode, \
         host_player_id, absorb_residual, tournament_id, cash_session_ids, generated_at) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
        params![
            row.source_kind,
            row.source_id,
            row.mode,
            row.host_player_id,
            row.absorb_residual as i64,
            row.tournament_id,
            json!(row.cash_session_ids).to_string(),
            row.generated_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

/// Has a paid or credit-recorded checklist already settled this
/// cash session's money peer-to-peer (so it must not also count
/// as drawer cash)? A cash-only checklist is keyed by the
/// session; a mixed checklist is keyed by its tournament, so a
/// session it aggregated stays covered after unlinking — the
/// header's `cash_session_ids` snapshot names it even when
/// `tournament_id` no longer does (the same overlap rule
/// `overlaps_source` applies). The header joins on checklist
/// identity, so a snapshot only ever vouches for its own
/// checklist's transfers.
pub(crate) fn cash_session_deferred(
    conn: &Connection,
    session_id: i64,
    tournament_id: Option<i64>,
) -> Result<bool, ApiError> {
    Ok(conn.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM settlements s
            LEFT JOIN settlement_checklists h
              ON h.source_kind = s.source_kind
             AND h.source_id = s.source_id
             AND h.mode = s.mode
             AND h.host_player_id IS s.host_player_id
             AND h.absorb_residual = s.absorb_residual
            WHERE (s.paid_at IS NOT NULL OR s.credit_recorded_at IS NOT NULL)
              AND ((s.source_kind = 'cash' AND s.source_id = ?1)
                OR (s.source_kind = 'mixed' AND (
                    (?2 IS NOT NULL AND s.tournament_id = ?2)
                    OR EXISTS (
                        SELECT 1 FROM json_each(
                            CASE WHEN h.cash_session_ids IS NOT NULL
                                  AND json_valid(h.cash_session_ids)
                                 THEN h.cash_session_ids ELSE '[]' END)
                        WHERE value = ?1)))))",
        params![session_id, tournament_id],
        |r| r.get(0),
    )?)
}

fn table_exists(conn: &Connection, name: &str) -> Result<bool, ApiError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
        params![name],
        |r| r.get(0),
    )?)
}

/// Delete a deleted cash session's own checklist (rows +
/// header) so no orphaned settlements accumulate. A mixed
/// checklist belongs to the tournament and stays (it goes stale
/// if the session contributed nets); only unattributed legacy
/// mixed rows keyed by this session go with it.
pub(crate) fn delete_checklists_for_cash_session(
    conn: &Connection,
    session_id: i64,
) -> Result<(), ApiError> {
    if !table_exists(conn, "settlements")? {
        return Ok(());
    }
    conn.execute(
        "DELETE FROM settlements WHERE (source_kind='cash' AND source_id=?1) \
         OR (source_kind='mixed' AND source_id=?1 \
             AND (tournament_id IS NULL OR tournament_id=0))",
        params![session_id],
    )?;
    if table_exists(conn, "settlement_checklists")? {
        conn.execute(
            "DELETE FROM settlement_checklists WHERE (source_kind='cash' AND source_id=?1) \
             OR (source_kind='mixed' AND source_id=?1 \
                 AND (tournament_id IS NULL OR tournament_id=0))",
            params![session_id],
        )?;
    }
    Ok(())
}

/// Delete a deleted tournament's tournament-only and combined
/// checklists (both keyed by the tournament id).
pub(crate) fn delete_checklists_for_tournament(
    conn: &Connection,
    tournament_id: i64,
) -> Result<(), ApiError> {
    if !table_exists(conn, "settlements")? {
        return Ok(());
    }
    if super::payouts::cash_started(conn, tournament_id)?
        || super::payouts::net_started(conn, tournament_id)?
    {
        return Err(conflict("This tournament has paid transfers or cash payouts. Reconcile them before deleting it."));
    }
    conn.execute(
        "DELETE FROM settlements WHERE source_kind IN ('tournament','mixed') \
         AND source_id=?1",
        params![tournament_id],
    )?;
    if table_exists(conn, "settlement_checklists")? {
        conn.execute(
            "DELETE FROM settlement_checklists \
             WHERE source_kind IN ('tournament','mixed') AND source_id=?1",
            params![tournament_id],
        )?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Sources: nets for one cash session / one finished tournament /
// one mixed night (tournament + all linked cash sessions)
// ---------------------------------------------------------------------------

struct NetRow {
    player_id: i64,
    net_cents: i64,
    /// Source-specific breakdown shown beside the net (cash
    /// in/out, tournament spent/payout/bounty).
    detail: Value,
}

struct Source {
    kind: &'static str,
    /// Route id: cash session for cash/mixed, tournament for
    /// tournament.
    id: i64,
    /// `settlements.source_id` for this source's checklist:
    /// the session for cash, the tournament for tournament and
    /// mixed (combined settle-up is one checklist per
    /// tournament, however many sessions are linked).
    checklist_id: i64,
    name: String,
    /// Tournament to link credit-ledger entries to, when known.
    /// For mixed this is also the checklist's stamped identity.
    tournament_id: Option<i64>,
    /// Cash sessions whose nets this source settles: itself for
    /// cash, every linked session for mixed, none for
    /// tournament-only.
    cash_session_ids: Vec<i64>,
    nets: Vec<NetRow>,
    /// Event credit withheld from this source's tournament
    /// entries (clamped per-entry snapshots summed; 0 for cash).
    /// It left the prize pool but player balances claim it, so
    /// settle-up must route it to the host in every mode.
    withheld_event_credit_cents: i64,
    warnings: Vec<String>,
}

/// Which source a handler serves. Handlers load the source
/// themselves under the mutation lock (never from a snapshot
/// taken under a released lock).
#[derive(Clone, Copy)]
enum SourceRef {
    Cash(i64),
    Tournament(i64),
    Mixed(i64),
}

impl SourceRef {
    fn load(self, conn: &Connection) -> Result<Source, ApiError> {
        match self {
            SourceRef::Cash(id) => cash_source(conn, id),
            SourceRef::Tournament(id) => tournament_source(conn, id),
            SourceRef::Mixed(id) => mixed_source(conn, id),
        }
    }
}

fn cash_source(conn: &Connection, id: i64) -> Result<Source, ApiError> {
    let session =
        super::cash::load_session(conn, id)?.ok_or_else(|| not_found("Cash session not found"))?;
    let entries = super::cash::load_entries(conn, id)?;
    let seats = super::cash::load_seats(conn, id)?;
    let mut rollup: HashMap<i64, crate::cash::Totals> = HashMap::new();
    for entry in &entries {
        rollup
            .entry(entry.player_id)
            .or_default()
            .add(crate::cash::EntryAmounts {
                kind: &entry.kind,
                amount_cents: entry.amount_cents,
                voided: entry.voided_at.is_some(),
            });
    }
    // Everyone who sat or has ledger entries, even at net zero.
    let mut player_ids: Vec<i64> = rollup.keys().copied().collect();
    for seat in &seats {
        if !rollup.contains_key(&seat.player_id) && !player_ids.contains(&seat.player_id) {
            player_ids.push(seat.player_id);
        }
    }
    let totals = crate::cash::totals(entries.iter().map(|e| crate::cash::EntryAmounts {
        kind: &e.kind,
        amount_cents: e.amount_cents,
        voided: e.voided_at.is_some(),
    }));
    let mut warnings = Vec::new();
    if session.status == "open" {
        warnings.push(
            "This session is still open; nets move as entries are recorded, \
             so a checklist generated now may go stale."
                .into(),
        );
    }
    if totals.money_on_table_cents() != 0 {
        warnings.push(format!(
            "Money on table is {} (bought in minus cashed out); until \
             everyone has cashed out, that value is part of the residual.",
            money_text(totals.money_on_table_cents())
        ));
    }
    Ok(Source {
        kind: "cash",
        id,
        checklist_id: id,
        name: session.name.clone(),
        tournament_id: session.tournament_id,
        cash_session_ids: vec![id],
        nets: player_ids
            .into_iter()
            .map(|player_id| {
                let t = rollup.get(&player_id).copied().unwrap_or_default();
                NetRow {
                    player_id,
                    net_cents: t.net_cents(),
                    detail: json!({
                        "in_cents": t.in_cents,
                        "out_cents": t.out_cents,
                        "adjustment_cents": t.adjustment_cents,
                    }),
                }
            })
            .collect(),
        withheld_event_credit_cents: 0,
        warnings,
    })
}

/// Per-player tournament nets without the finished check, so the
/// mixed-night combined view can show provisional figures while
/// the tournament is still running. Before finalize, payouts are
/// not awarded yet (`payout_cents` stays 0), so a provisional net
/// is bounties won so far minus everything paid in — alive
/// players' remaining equity is not counted, which the combined
/// view warns about. Settle-up itself still requires final
/// payouts (see `tournament_source` / `mixed_source`).
fn tournament_nets(
    conn: &Connection,
    id: i64,
) -> Result<(db::Tournament, Vec<NetRow>, i64), ApiError> {
    let tournament = db::get_tournament(conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("Tournament not found"))?;
    // Net = payout + bounty − everything paid in. The promo,
    // house-fee and event-credit slices (and a removed
    // surrendered bounty) leave the pool, so the nets can sum
    // below zero; that remainder is the residual, shown rather
    // than hidden. The withheld event-credit part is summed
    // from the clamped per-entry snapshots (the same clamp the
    // balances use) so settle-up can route it to the host.
    let mut stmt = conn.prepare(
        "SELECT r.player_id, r.payout_cents, r.bounty_cents, \
                (SELECT COALESCE(SUM(MIN(MAX(amount_cents,0),10000000000)),0) \
                 FROM entries e WHERE e.tournament_id = r.tournament_id \
                   AND e.player_id = r.player_id) AS spent \
         FROM results r WHERE r.tournament_id = ?1 ORDER BY r.player_id",
    )?;
    let rows = stmt.query_map(params![id], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut nets = Vec::new();
    for row in rows {
        let (player_id, payout, bounty, spent) = row?;
        nets.push(NetRow {
            player_id,
            net_cents: payout.saturating_add(bounty).saturating_sub(spent),
            detail: json!({
                "spent_cents": spent,
                "payout_cents": payout,
                "bounty_cents": bounty,
            }),
        });
    }
    let withheld_event_credit_cents: i64 = conn.query_row(
        "SELECT COALESCE(SUM(MIN(MAX(event_credit_cents,0),?2)),0) \
         FROM entries WHERE tournament_id=?1",
        params![id, limits::MAX_AMOUNT_CENTS],
        |r| r.get(0),
    )?;
    Ok((tournament, nets, withheld_event_credit_cents))
}

/// Split the raw residual into the withheld event-credit slice
/// (collected by the host in every mode, because player
/// balances claim it) and the remaining residual (promo/house
/// and friends, owed to nobody unless absorbed or banked).
fn residual_warning(residual: i64, withheld_event_credit_cents: i64) -> String {
    if withheld_event_credit_cents <= 0 {
        return format!(
            "Nets sum to {}: money that left the pool (promo and house-fee slices, removed \
             surrendered bounties) is not owed between players. It stays as \
             the residual unless the host absorbs it or acts as the bank.",
            money_text(residual)
        );
    }
    let remaining = residual.saturating_add(withheld_event_credit_cents);
    if remaining == 0 {
        format!(
            "Nets sum to {}: all of it is withheld event credit ({}), which \
             player balances claim, so the host collects it in settle-up \
             (fewest transfers routes it to the host; absorbing or banking \
             includes it). No other residual remains.",
            money_text(residual),
            money_text(withheld_event_credit_cents)
        )
    } else {
        format!(
            "Nets sum to {}: {} of that is withheld event credit, which \
             player balances claim, so the host collects it in settle-up \
             (fewest transfers routes it to the host; absorbing or banking \
             includes it). The remaining {} (promo and house-fee slices, \
             removed surrendered bounties) is not owed between players and \
             stays as the residual unless the host absorbs it or acts as \
             the bank.",
            money_text(residual),
            money_text(withheld_event_credit_cents),
            money_text(remaining)
        )
    }
}

fn tournament_source(conn: &Connection, id: i64) -> Result<Source, ApiError> {
    let (tournament, nets, withheld_event_credit_cents) = tournament_nets(conn, id)?;
    if tournament.status != "finished" {
        return Err(conflict(
            "Settle-up needs final payouts; finalize the tournament first",
        ));
    }
    let residual: i64 = nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    let mut warnings = Vec::new();
    if residual != 0 || withheld_event_credit_cents > 0 {
        warnings.push(residual_warning(residual, withheld_event_credit_cents));
    }
    Ok(Source {
        kind: "tournament",
        id,
        checklist_id: id,
        name: tournament.name.clone(),
        tournament_id: Some(id),
        cash_session_ids: Vec::new(),
        nets,
        withheld_event_credit_cents,
        warnings,
    })
}

/// Combined nets for a mixed night: the tournament net (counted
/// exactly once) plus the cash nets of *every* session linked
/// to the tournament, summed per player over the union of all
/// rosters. `session_id` is whichever linked session the caller
/// came from; the figures are the same from any of them, so
/// paying the combined checklist once squares the whole night
/// however many cash tables ran. Always readable while linked —
/// an unfinished tournament yields provisional tournament nets
/// with a warning, not an error — but combined settle-up
/// (`mixed_source`) waits for final payouts, exactly like
/// tournament settle-up.
pub struct CombinedNets {
    pub session_id: i64,
    pub session_name: String,
    pub session_status: String,
    /// Every session linked to the tournament, in id order:
    /// (id, name, status). The combined figures aggregate all
    /// of them.
    pub linked_sessions: Vec<(i64, String, String)>,
    pub tournament_id: i64,
    pub tournament_name: String,
    pub tournament_status: String,
    pub tournament_final: bool,
    /// (player_id, tournament_net, cash_net, combined_net);
    /// cash_net is summed across all linked sessions.
    pub rows: Vec<(i64, i64, i64, i64)>,
    /// Event credit withheld from the tournament's entries;
    /// combined settle-up routes it to the host (see `Source`).
    pub withheld_event_credit_cents: i64,
    pub warnings: Vec<String>,
}

pub fn combined_nets(conn: &Connection, session_id: i64) -> Result<CombinedNets, ApiError> {
    let session = super::cash::load_session(conn, session_id)?
        .ok_or_else(|| not_found("Cash session not found"))?;
    let tournament_id = session
        .tournament_id
        .ok_or_else(|| conflict("This cash session is not linked to a tournament"))?;
    let mut linked: Vec<_> = super::cash::load_sessions(conn)?
        .into_iter()
        .filter(|s| s.tournament_id == Some(tournament_id))
        .collect();
    linked.sort_by_key(|s| s.id);
    let (tournament, tournament_rows, withheld_event_credit_cents) =
        tournament_nets(conn, tournament_id)?;
    let tournament_final = tournament.status == "finished";

    let mut by_player: HashMap<i64, (i64, i64)> = HashMap::new();
    for row in &tournament_rows {
        by_player.entry(row.player_id).or_default().0 = row.net_cents;
    }
    let mut warnings = Vec::new();
    if linked.len() > 1 {
        warnings.push(format!(
            "Combined nets aggregate the tournament (counted once) and all {} \
             linked cash sessions ({}); there is one combined checklist for \
             the night, whichever session you open it from.",
            linked.len(),
            linked
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for linked_session in &linked {
        let cash = cash_source(conn, linked_session.id)?;
        for row in &cash.nets {
            let entry = by_player.entry(row.player_id).or_default();
            entry.1 = entry.1.saturating_add(row.net_cents);
        }
        // Name the session in its warnings when several are
        // aggregated; a single session keeps the plain wording.
        for warning in cash.warnings {
            if linked.len() > 1 {
                warnings.push(format!("{}: {warning}", linked_session.name));
            } else {
                warnings.push(warning);
            }
        }
    }
    let mut rows: Vec<(i64, i64, i64, i64)> = by_player
        .into_iter()
        .map(|(player_id, (tournament_net, cash_net))| {
            (
                player_id,
                tournament_net,
                cash_net,
                tournament_net.saturating_add(cash_net),
            )
        })
        .collect();
    rows.sort_by(|a, b| b.3.cmp(&a.3).then_with(|| a.0.cmp(&b.0)));

    if !tournament_final {
        warnings.insert(
            0,
            format!(
                "The tournament is not finished ({}), so tournament nets are \
                 provisional: bounties won so far minus money paid in, with no \
                 payouts awarded yet and no value on chips still in play. \
                 Combined settle-up unlocks at finalize.",
                tournament.status
            ),
        );
    }
    if tournament_final {
        let residual: i64 = rows.iter().fold(0i64, |acc, r| acc.saturating_add(r.3));
        // Name the combined residual when nonzero, splitting
        // out withheld event credit (host-collected, never
        // capped at the residual: a cash-side surplus can
        // offset it in the sum while the full credit is still
        // owed to balances); the cash warnings above already
        // explain the cash-side part.
        if residual != 0 || withheld_event_credit_cents > 0 {
            let remaining = residual.saturating_add(withheld_event_credit_cents);
            if withheld_event_credit_cents > 0 {
                warnings.push(format!(
                    "Combined nets sum to {}: {} of that is withheld event \
                     credit, which player balances claim, so the host \
                     collects it in combined settle-up (fewest transfers \
                     routes it to the host; absorbing or banking includes \
                     it). The remaining {} (promo and house-fee slices, \
                     removed surrendered bounties, cash adjustments, chips \
                     still on the table) is not owed between players and \
                     stays as the residual unless the host absorbs it or \
                     acts as the bank.",
                    money_text(residual),
                    money_text(withheld_event_credit_cents),
                    money_text(remaining)
                ));
            } else {
                warnings.push(format!(
                    "Combined nets sum to {}: money that left or entered \
                     either pool (promo and house-fee slices, removed surrendered \
                     bounties, cash adjustments, chips still on the \
                     table) is not owed between players. It stays as the \
                     residual unless the host absorbs it or acts as the bank.",
                    money_text(residual)
                ));
            }
        }
    }
    Ok(CombinedNets {
        session_id,
        session_name: session.name,
        session_status: session.status,
        linked_sessions: linked
            .iter()
            .map(|s| (s.id, s.name.clone(), s.status.clone()))
            .collect(),
        tournament_id,
        tournament_name: tournament.name,
        tournament_status: tournament.status,
        tournament_final,
        rows,
        withheld_event_credit_cents,
        warnings,
    })
}

fn mixed_source(conn: &Connection, session_id: i64) -> Result<Source, ApiError> {
    let combined = combined_nets(conn, session_id)?;
    if !combined.tournament_final {
        return Err(conflict(
            "Combined settle-up needs final tournament payouts; \
             finalize the tournament first",
        ));
    }
    let session_names = combined
        .linked_sessions
        .iter()
        .map(|(_, name, _)| name.as_str())
        .collect::<Vec<_>>()
        .join(" + ");
    Ok(Source {
        kind: "mixed",
        id: session_id,
        checklist_id: combined.tournament_id,
        name: format!("{} + {}", combined.tournament_name, session_names),
        tournament_id: Some(combined.tournament_id),
        cash_session_ids: combined
            .linked_sessions
            .iter()
            .map(|(id, _, _)| *id)
            .collect(),
        nets: combined
            .rows
            .iter()
            .map(
                |(player_id, tournament_net, cash_net, combined_net)| NetRow {
                    player_id: *player_id,
                    net_cents: *combined_net,
                    detail: json!({
                        "tournament_net_cents": tournament_net,
                        "cash_net_cents": cash_net,
                    }),
                },
            )
            .collect(),
        withheld_event_credit_cents: combined.withheld_event_credit_cents,
        warnings: combined.warnings,
    })
}

// ---------------------------------------------------------------------------
// Options, checklist identity and overlap
// ---------------------------------------------------------------------------

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct PaymentDetails<'a> {
    pub method: &'a str,
    pub handle: &'a str,
    pub paypal_url: Option<String>,
    pub instruction: Option<String>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct SettlementTransfer<'a> {
    pub id: Option<i64>,
    pub from_player_id: i64,
    pub from_name: String,
    pub to_player_id: i64,
    pub to_name: String,
    pub amount_cents: i64,
    pub paid_at: Option<i64>,
    pub credit_recorded_at: Option<i64>,
    pub payment: PaymentDetails<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Options {
    mode: String,
    host_player_id: Option<i64>,
    absorb_residual: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            mode: "minimised".into(),
            host_player_id: None,
            absorb_residual: false,
        }
    }
}

fn options_from_query(query: &HashMap<String, String>) -> Result<Options, ApiError> {
    let mut options = Options::default();
    if let Some(mode) = query.get("mode") {
        options.mode = mode.clone();
    }
    if let Some(host) = query.get("host_player_id") {
        if !host.is_empty() {
            options.host_player_id = Some(
                host.parse::<i64>()
                    .map_err(|_| bad("host_player_id must be a whole number"))?,
            );
        }
    }
    options.absorb_residual = matches!(
        query.get("absorb_residual").map(|v| v.as_str()),
        Some("1" | "true")
    );
    Ok(options)
}

fn options_from_body(body: &Value) -> Result<Options, ApiError> {
    let mut options = Options::default();
    if let Some(mode) = body.get("mode") {
        options.mode = mode
            .as_str()
            .ok_or_else(|| bad("mode must be text"))?
            .to_string();
    }
    match body.get("host_player_id") {
        None | Some(Value::Null) => {}
        Some(v) => {
            options.host_player_id = Some(
                v.as_i64()
                    .ok_or_else(|| bad("host_player_id must be a whole number"))?,
            )
        }
    }
    options.absorb_residual = body
        .get("absorb_residual")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    Ok(options)
}

/// Plain minimised settle-up over withheld event credit: the
/// one mode where the host is not absorbing everything, yet
/// still collects the credit slice, so the host is part of the
/// checklist identity.
fn collects_withheld_credit(source: &Source, options: &Options) -> bool {
    options.mode == "minimised"
        && !options.absorb_residual
        && source.withheld_event_credit_cents > 0
}

/// Validate and normalize: options that mean nothing in the
/// chosen mode are dropped, so they cannot split one checklist
/// into several (the UI always sends its host pick). The host
/// pick means something in plain minimised mode exactly when
/// withheld event credit must be collected, so it is kept (and
/// joins the checklist identity) then. `require_host` is set
/// for writes (generate, mark, record): a preview may omit the
/// host and warn instead, so the panel's first load — before a
/// host is picked — still renders.
fn validate_options(
    conn: &Connection,
    source: &Source,
    options: &mut Options,
    require_host: bool,
) -> Result<(), ApiError> {
    if !matches!(options.mode.as_str(), "minimised" | "host_bank") {
        return Err(bad("mode must be minimised or host_bank"));
    }
    if options.mode == "host_bank" {
        options.absorb_residual = false;
    }
    if options.mode == "minimised"
        && !options.absorb_residual
        && source.withheld_event_credit_cents <= 0
    {
        options.host_player_id = None;
    }
    if options.mode == "host_bank" && options.host_player_id.is_none() {
        return Err(bad("Host-is-bank mode needs a host player"));
    }
    if options.absorb_residual && options.host_player_id.is_none() {
        return Err(bad("Absorbing the residual needs a host player"));
    }
    if require_host && collects_withheld_credit(source, options) && options.host_player_id.is_none()
    {
        return Err(bad(format!(
            "Pick a host player to collect the {} of withheld event credit \
             before saving or marking this checklist; a host-less saved \
             checklist must be regenerated with a host so the credit is \
             collected.",
            money_text(source.withheld_event_credit_cents)
        )));
    }
    if let Some(host) = options.host_player_id {
        if db::get_player(conn, host).map_err(internal)?.is_none() {
            return Err(not_found("Host player not found"));
        }
    }
    Ok(())
}

fn proposed(source: &Source, options: &Options) -> settle::Settlement {
    let nets: Vec<Net> = source
        .nets
        .iter()
        .map(|n| Net {
            player_id: n.player_id,
            net_cents: n.net_cents,
        })
        .collect();
    match options.mode.as_str() {
        // Absorb-all and host-bank already route the whole
        // residual — withheld credit included — to the host;
        // adding the credit again would double-collect it.
        "host_bank" => settle::host_bank(&nets, options.host_player_id.unwrap_or(0)),
        _ if options.absorb_residual => settle::minimise(&settle::absorb_residual(
            &nets,
            options.host_player_id.unwrap_or(0),
        )),
        // Credit-only absorb: the host collects exactly the
        // withheld event credit (never capped at the residual —
        // a cash-side surplus can offset it in the sum), so the
        // returned residual is raw + withheld: promo/house only.
        // Without a host this is the provisional preview; the
        // residual still includes the uncollected credit and
        // the view warns to pick a host.
        _ if collects_withheld_credit(source, options) => match options.host_player_id {
            Some(host) => settle::minimise(&settle::absorb_amount(
                &nets,
                host,
                source.withheld_event_credit_cents,
            )),
            None => settle::minimise(&nets),
        },
        _ => settle::minimise(&nets),
    }
}

fn transfer_key(t: &Transfer) -> (i64, i64, i64) {
    (t.from_player_id, t.to_player_id, t.amount_cents)
}

fn row_key(r: &SettlementRow) -> (i64, i64, i64) {
    (r.from_player_id, r.to_player_id, r.amount_cents)
}

/// Checklist identity: (kind, source id, mode, host, absorb).
type Identity = (String, i64, String, Option<i64>, bool);

fn row_identity(row: &SettlementRow) -> Identity {
    (
        row.source_kind.clone(),
        row.source_id,
        row.mode.clone(),
        row.host_player_id,
        row.absorb_residual,
    )
}

fn header_identity(header: &ChecklistRow) -> Identity {
    (
        header.source_kind.clone(),
        header.source_id,
        header.mode.clone(),
        header.host_player_id,
        header.absorb_residual,
    )
}

fn source_identity(source: &Source, options: &Options) -> Identity {
    (
        source.kind.to_string(),
        source.checklist_id,
        options.mode.clone(),
        options.host_player_id,
        options.absorb_residual,
    )
}

/// Does a persisted checklist settle any of the same money as
/// `source`? Same source in any mode/host/absorb setting, or a
/// mixed checklist against its tournament-only / cash-only
/// parts. Cash-only vs tournament-only is disjoint and does
/// not overlap. `header_sessions` is the mixed checklist's
/// aggregated-session snapshot (empty for other kinds), so a
/// cash session that has since unlinked still overlaps the
/// combined checklist that included it.
fn overlaps_source(
    source: &Source,
    kind: &str,
    source_id: i64,
    tournament_id: Option<i64>,
    header_sessions: &[i64],
) -> bool {
    match (source.kind, kind) {
        ("mixed", "mixed") if source_id != source.checklist_id => header_sessions
            .iter()
            .any(|id| source.cash_session_ids.contains(id)),
        (a, b) if a == b => {
            source_id == source.checklist_id
                // A legacy unattributed mixed row (tournament_id
                // 0/NULL, keyed by session) must never match a
                // live mixed source by id coincidence.
                && (kind != "mixed" || tournament_id == source.tournament_id)
        }
        ("mixed", "cash") => source.cash_session_ids.contains(&source_id),
        ("mixed", "tournament") => Some(source_id) == source.tournament_id,
        ("cash", "mixed") => {
            (source.tournament_id.is_some() && tournament_id == source.tournament_id)
                || header_sessions.contains(&source.id)
        }
        ("tournament", "mixed") => source_id == source.id && tournament_id == Some(source.id),
        _ => false,
    }
}

/// Every persisted checklist (headers + transfer rows) that
/// overlaps `source`, including the source's own checklists in
/// every mode/host/absorb setting.
fn load_overlapping(
    conn: &Connection,
    source: &Source,
) -> Result<(Vec<ChecklistRow>, Vec<SettlementRow>), ApiError> {
    let headers: Vec<ChecklistRow> = load_all_checklists(conn)?
        .into_iter()
        .filter(|h| {
            overlaps_source(
                source,
                &h.source_kind,
                h.source_id,
                h.tournament_id,
                &h.cash_session_ids,
            )
        })
        .collect();
    // Session composition by identity, for row-level overlap
    // after a session unlinks.
    let composition: HashMap<Identity, Vec<i64>> = headers
        .iter()
        .map(|h| (header_identity(h), h.cash_session_ids.clone()))
        .collect();
    // Candidate ids bound the row scan; the exact overlap test
    // runs in Rust.
    let mut candidate_ids: Vec<i64> = vec![source.id, source.checklist_id];
    candidate_ids.extend(source.cash_session_ids.iter().copied());
    if let Some(tid) = source.tournament_id {
        candidate_ids.push(tid);
    }
    for header in &headers {
        candidate_ids.push(header.source_id);
        if let Some(tid) = header.tournament_id {
            candidate_ids.push(tid);
        }
    }
    candidate_ids.sort_unstable();
    candidate_ids.dedup();
    let placeholders = candidate_ids
        .iter()
        .map(|_| "?")
        .collect::<Vec<_>>()
        .join(",");
    let mut stmt = conn.prepare(&format!(
        "SELECT {SETTLEMENT_COLS} FROM settlements \
         WHERE source_id IN ({placeholders}) OR tournament_id IN ({placeholders}) \
         ORDER BY id"
    ))?;
    let params: Vec<i64> = candidate_ids
        .iter()
        .copied()
        .chain(candidate_ids.iter().copied())
        .collect();
    let rows = stmt.query_map(rusqlite::params_from_iter(params), settlement_from_row)?;
    let mut overlapping = Vec::new();
    for row in rows {
        let row = row?;
        let sessions = composition
            .get(&row_identity(&row))
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        if overlaps_source(
            source,
            &row.source_kind,
            row.source_id,
            row.tournament_id,
            sessions,
        ) {
            overlapping.push(row);
        }
    }
    Ok((headers, overlapping))
}

fn checklist_label(
    source: &Source,
    kind: &str,
    mode: &str,
    host_player_id: Option<i64>,
    absorb_residual: bool,
) -> String {
    let what = match kind {
        "cash" => "cash-only checklist",
        "tournament" => "tournament-only checklist",
        "mixed" => "combined mixed-night checklist",
        _ => "checklist",
    };
    let how = if mode == "host_bank" {
        "host is the bank"
    } else if absorb_residual {
        "fewest transfers, host absorbs residual"
    } else if host_player_id.is_some() && source.withheld_event_credit_cents > 0 {
        "fewest transfers, host collects withheld event credit"
    } else {
        "fewest transfers"
    };
    format!("{what} ({how})")
}

/// Summaries of overlapping checklists other than `exact`, for
/// the view's sibling surfacing.
fn other_checklist_views(
    source: &Source,
    headers: &[ChecklistRow],
    rows: &[SettlementRow],
    exact: &Identity,
) -> Vec<Value> {
    let mut identities: Vec<Identity> = Vec::new();
    for header in headers {
        let identity = header_identity(header);
        if identity != *exact && !identities.contains(&identity) {
            identities.push(identity);
        }
    }
    for row in rows {
        let identity = row_identity(row);
        if identity != *exact && !identities.contains(&identity) {
            identities.push(identity);
        }
    }
    identities
        .iter()
        .map(|identity| {
            let own: Vec<&SettlementRow> = rows
                .iter()
                .filter(|r| row_identity(r) == *identity)
                .collect();
            json!({
                "source_kind": identity.0,
                "source_id": identity.1,
                "mode": identity.2,
                "host_player_id": identity.3,
                "absorb_residual": identity.4,
                "label": checklist_label(source, &identity.0, &identity.2, identity.3, identity.4),
                "transfer_count": own.len(),
                "paid_count": own.iter().filter(|r| r.paid_at.is_some()).count(),
                "credit_recorded_count": own
                    .iter()
                    .filter(|r| r.credit_recorded_at.is_some())
                    .count(),
            })
        })
        .collect()
}

fn sibling_warnings(others: &[Value]) -> Vec<String> {
    others
        .iter()
        .map(|other| {
            let label = other["label"].as_str().unwrap_or("checklist");
            let paid = other["paid_count"].as_u64().unwrap_or(0);
            let recorded = other["credit_recorded_count"].as_u64().unwrap_or(0);
            if paid > 0 || recorded > 0 {
                format!(
                    "Another checklist for this night is saved — the {label} — \
                     with {paid} transfer(s) marked paid and {recorded} recorded \
                     in the credit ledger. Saving this checklist replaces it \
                     (confirmation required); do not pay both."
                )
            } else {
                format!(
                    "Another checklist for this night is saved — the {label}. \
                     Saving this checklist replaces it, so the night is only \
                     ever settled from one checklist."
                )
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct SettlementView<'a> {
    source_kind: &'a str,
    source_id: i64,
    checklist_source_id: i64,
    tournament_id: Option<i64>,
    cash_session_ids: &'a [i64],
    source_name: &'a str,
    mode: &'a str,
    host_player_id: Option<i64>,
    absorb_residual: bool,
    residual_cents: i64,
    raw_residual_cents: i64,
    withheld_event_credit_cents: i64,
    warnings: Vec<String>,
    nets: Vec<Value>,
    transfers: Vec<SettlementTransfer<'a>>,
    generated: bool,
    generated_at: Option<i64>,
    stale: bool,
    paid_count: usize,
    persisted_paid_count: usize,
    other_checklists: Vec<Value>,
    credit_enabled: bool,
    roster: Vec<Value>,
}

fn settle_view(
    conn: &Connection,
    credit_enabled: bool,
    source: &Source,
    options: &Options,
) -> Result<Value, ApiError> {
    let mut options = options.clone();
    // Preview: a host-less minimised view over withheld credit
    // renders with a warning instead of erroring, so the panel
    // can load before a host is picked. Writes require the host.
    validate_options(conn, source, &mut options, false)?;
    let options = &options;
    let players: HashMap<i64, db::Player> = db::list_players(conn, true)
        .map_err(internal)?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    let name_of = |id: i64| {
        players
            .get(&id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Player {id}"))
    };
    let settlement = proposed(source, options);
    let raw_residual_cents: i64 = source
        .nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    let exact = source_identity(source, options);
    let (headers, overlapping_rows) = load_overlapping(conn, source)?;
    let header = headers.iter().find(|h| header_identity(h) == exact);
    let persisted: Vec<&SettlementRow> = overlapping_rows
        .iter()
        .filter(|r| row_identity(r) == exact)
        .collect();
    // Match proposed transfers to persisted rows by content,
    // consuming each row once, so paid marks ride along in the
    // preview and an unchanged set is recognisably unchanged.
    let mut unmatched: Vec<&SettlementRow> = persisted.clone();
    let mut transfer_views = Vec::new();
    let mut matched_paid = 0usize;
    for transfer in &settlement.transfers {
        let row = unmatched
            .iter()
            .position(|r| row_key(r) == transfer_key(transfer))
            .map(|pos| unmatched.remove(pos));
        if row.is_some_and(|r| r.paid_at.is_some()) {
            matched_paid += 1;
        }
        let recipient = players.get(&transfer.to_player_id);
        let (method, handle) = recipient
            .map(|p| (p.payment_method.as_str(), p.payment_handle.as_str()))
            .unwrap_or(("", ""));
        transfer_views.push(SettlementTransfer {
            id: row.map(|r| r.id),
            from_player_id: transfer.from_player_id,
            from_name: name_of(transfer.from_player_id),
            to_player_id: transfer.to_player_id,
            to_name: name_of(transfer.to_player_id),
            amount_cents: transfer.amount_cents,
            paid_at: row.and_then(|r| r.paid_at),
            credit_recorded_at: row.and_then(|r| r.credit_recorded_at),
            payment: PaymentDetails {
                method,
                handle,
                paypal_url: settle::paypal_me_url(method, handle, transfer.amount_cents),
                instruction: settle::payment_instruction(
                    method,
                    handle,
                    &name_of(transfer.to_player_id),
                    transfer.amount_cents,
                ),
            },
        });
    }
    let mut proposed_keys: Vec<_> = settlement.transfers.iter().map(transfer_key).collect();
    let mut persisted_keys: Vec<_> = persisted.iter().map(|r| row_key(r)).collect();
    proposed_keys.sort();
    persisted_keys.sort();
    // The header is the generation marker: an empty checklist
    // is generated, and goes stale when transfers appear.
    let generated = header.is_some() || !persisted.is_empty();
    let stale = generated && proposed_keys != persisted_keys;
    let others = other_checklist_views(source, &headers, &overlapping_rows, &exact);
    let mut warnings = source.warnings.clone();
    if collects_withheld_credit(source, options) && options.host_player_id.is_none() {
        warnings.push(format!(
            "Pick a host player to collect the {} of withheld event credit: \
             this preview does not route it to anyone yet, and the checklist \
             cannot be saved or marked paid until a host is picked.",
            money_text(source.withheld_event_credit_cents)
        ));
    }
    warnings.extend(sibling_warnings(&others));
    let mut net_views: Vec<Value> = source
        .nets
        .iter()
        .map(|n| {
            // Nets are pre-absorption; adjusted_net_cents shows
            // the host's net after absorbing the residual — or,
            // in plain minimised mode, after collecting the
            // withheld event credit — so the amount the host
            // takes on is never invisible.
            let adjusted = if Some(n.player_id) != options.host_player_id {
                n.net_cents
            } else if options.absorb_residual {
                n.net_cents.saturating_sub(raw_residual_cents)
            } else if collects_withheld_credit(source, options) {
                n.net_cents
                    .saturating_add(source.withheld_event_credit_cents)
            } else {
                n.net_cents
            };
            let mut view = json!({
                "player_id": n.player_id,
                "name": name_of(n.player_id),
                "net_cents": n.net_cents,
                "adjusted_net_cents": adjusted,
            });
            if let (Some(view), Some(detail)) = (view.as_object_mut(), n.detail.as_object()) {
                for (key, value) in detail {
                    view.insert(key.clone(), value.clone());
                }
            }
            view
        })
        .collect();
    net_views.sort_by(|a, b| {
        b["net_cents"]
            .as_i64()
            .unwrap_or(0)
            .cmp(&a["net_cents"].as_i64().unwrap_or(0))
            .then_with(|| {
                a["player_id"]
                    .as_i64()
                    .unwrap_or(0)
                    .cmp(&b["player_id"].as_i64().unwrap_or(0))
            })
    });
    let mut roster: Vec<Value> = players
        .values()
        .map(|p| json!({"id": p.id, "name": p.name, "active": p.active}))
        .collect();
    roster.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    Ok(json!(SettlementView {
        source_kind: source.kind,
        source_id: source.id,
        checklist_source_id: source.checklist_id,
        tournament_id: source.tournament_id,
        cash_session_ids: &source.cash_session_ids,
        source_name: &source.name,
        mode: &options.mode,
        host_player_id: options.host_player_id,
        absorb_residual: options.absorb_residual,
        residual_cents: settlement.residual_cents,
        // The residual before absorb/host-bank handling, and
        // what the host takes on in those modes: absorbing
        // adjusts the host's net by -raw_residual; as bank the
        // host keeps -raw_residual when it is negative (money
        // left the pool) and covers raw_residual when positive.
        // In plain minimised mode with a host, residual_cents is
        // raw + withheld (promo/house only); withheld is named
        // separately so the split is never hidden.
        raw_residual_cents,
        withheld_event_credit_cents: source.withheld_event_credit_cents,
        warnings,
        nets: net_views,
        transfers: transfer_views,
        generated,
        generated_at: header.map(|h| h.generated_at),
        stale,
        paid_count: matched_paid,
        persisted_paid_count: persisted.iter().filter(|r| r.paid_at.is_some()).count(),
        other_checklists: others,
        credit_enabled,
        roster,
    }))
}

// ---------------------------------------------------------------------------
// Handlers (shared bodies; cash/tournament/mixed wrappers below).
// Every handler loads its source under the same lock acquisition
// as the read/mutation it performs.
// ---------------------------------------------------------------------------

fn get_settle(
    state: &AppState,
    source_ref: SourceRef,
    query: &HashMap<String, String>,
) -> ApiResult {
    let options = options_from_query(query)?;
    let conn = state.lock_db();
    let source = source_ref.load(&conn)?;
    Ok(Json(settle_view(
        &conn,
        state.modules.credit,
        &source,
        &options,
    )?))
}

/// Reverse one transfer's credit-ledger pair with offsetting
/// adjustments naming the originals (the ledger's void shape).
/// Returns false when the originals cannot be identified or do
/// not match the transfer, so the caller can warn that they
/// remain for manual voiding. Already-reversed entries are a
/// success: the money is already backed out.
fn reverse_credit_recording(
    conn: &Connection,
    row: &SettlementRow,
    source_name: &str,
    name_of: &dyn Fn(i64) -> String,
    now: i64,
) -> Result<bool, ApiError> {
    let pair = [
        (
            row.credit_repayment_txn_id,
            row.from_player_id,
            row.amount_cents,
        ),
        (
            row.credit_withdrawal_txn_id,
            row.to_player_id,
            row.amount_cents.saturating_neg(),
        ),
    ];
    // Verify both originals before writing either reversal, so
    // a half-identified pair is never half-reversed.
    let mut originals = Vec::new();
    for (txn_id, player_id, amount) in pair {
        let Some(txn_id) = txn_id else {
            return Ok(false);
        };
        let original: Option<(i64, i64, Option<i64>)> = conn
            .query_row(
                "SELECT player_id, amount_cents, tournament_id \
                 FROM credit_transactions WHERE id=?1",
                params![txn_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        match original {
            Some((p, a, tournament_id)) if p == player_id && a == amount => {
                originals.push((txn_id, player_id, amount, tournament_id));
            }
            _ => return Ok(false),
        }
    }
    for (txn_id, player_id, amount, tournament_id) in originals {
        let already: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=?1)",
            params![txn_id],
            |r| r.get(0),
        )?;
        if already {
            continue;
        }
        super::credit::insert_txn(
            conn,
            player_id,
            &crate::credit::CreditTxn {
                id: 0,
                kind: "adjustment".into(),
                amount_cents: amount.saturating_neg(),
                note: {
                    let note = format!(
                        "Reversal of settle-up credit recording for {source_name}: \
                         {} paid {} {}",
                        name_of(row.from_player_id),
                        name_of(row.to_player_id),
                        money_text(row.amount_cents)
                    );
                    note.chars().take(limits::MAX_NOTES_CHARS).collect()
                },
                tournament_id,
                reverses_id: Some(txn_id),
                interest_through_at: None,
                created_at: now,
                recorded_at: now,
            },
        )?;
    }
    Ok(true)
}

/// A linked credit void belongs to the entire transfer, even when initiated
/// from just one account. Caller holds the database transaction.
pub(super) fn recording_for_txn(
    conn: &Connection,
    id: i64,
) -> Result<Option<SettlementRow>, ApiError> {
    if !table_exists(conn, "settlements")? {
        return Ok(None);
    }
    Ok(conn
        .query_row(
            &format!(
                "SELECT {SETTLEMENT_COLS} FROM settlements WHERE
        credit_repayment_txn_id=?1 OR credit_withdrawal_txn_id=?1"
            ),
            [id],
            settlement_from_row,
        )
        .optional()?)
}

pub(super) fn void_recording(
    conn: &Connection,
    row: &SettlementRow,
    keep_paid: bool,
    now: i64,
) -> Result<(), ApiError> {
    if !reverse_credit_recording(
        conn,
        row,
        "ledger correction",
        &|id| format!("player #{id}"),
        now,
    )? {
        return Err(conflict(
            "Cannot identify both sides of this settlement. Review the original ledger entries.",
        ));
    }
    conn.execute(
        "UPDATE settlements SET credit_recorded_at=NULL, credit_repayment_txn_id=NULL,
        credit_withdrawal_txn_id=NULL, paid_at=CASE WHEN ?1 THEN COALESCE(paid_at,?2) END,
        paid_changed_at=?2 WHERE id=?3",
        params![keep_paid, now, row.id],
    )?;
    Ok(())
}

fn check_deferred(conn: &Connection, source: &Source) -> Result<(), ApiError> {
    if matches!(source.kind, "mixed" | "tournament")
        && super::payouts::cash_started(conn, source.checklist_id)?
    {
        return Err(conflict("Cash payouts have already been recorded. Do not settle tournament winnings a second time."));
    }
    Ok(())
}

fn generate_settle(
    state: &AppState,
    source_ref: SourceRef,
    body: &Value,
) -> Result<Response, ApiError> {
    let mut options = options_from_body(body)?;
    let confirm = body
        .get("confirm")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut conn = state.lock_db();
    let source = source_ref.load(&conn)?;
    check_deferred(&conn, &source)?;
    validate_options(&conn, &source, &mut options, true)?;
    let settlement = proposed(&source, &options);
    let exact = source_identity(&source, &options);
    let (headers, overlapping_rows) = load_overlapping(&conn, &source)?;
    // Confirmation can replace a checklist within this night. It must
    // never drop or carry marks from a different tournament's payout.
    if source.kind == "mixed"
        && overlapping_rows.iter().any(|row| {
            row.source_kind == "mixed"
                && row.source_id != source.checklist_id
                && (row.paid_at.is_some() || row.credit_recorded_at.is_some())
        })
    {
        return Err(conflict("Another tournament already settled a linked cash session. Reconcile the original mixed checklist before generating this one."));
    }
    let exact_header = headers.iter().find(|h| header_identity(h) == exact);
    let exact_rows: Vec<&SettlementRow> = overlapping_rows
        .iter()
        .filter(|r| row_identity(r) == exact)
        .collect();
    let other_headers: Vec<&ChecklistRow> = headers
        .iter()
        .filter(|h| header_identity(h) != exact)
        .collect();
    let other_rows: Vec<&SettlementRow> = overlapping_rows
        .iter()
        .filter(|r| row_identity(r) != exact)
        .collect();
    let mut proposed_keys: Vec<_> = settlement.transfers.iter().map(transfer_key).collect();
    let mut exact_keys: Vec<_> = exact_rows.iter().map(|r| row_key(r)).collect();
    proposed_keys.sort();
    exact_keys.sort();
    if proposed_keys == exact_keys
        && other_headers.is_empty()
        && other_rows.is_empty()
        && (exact_header.is_some() || !exact_rows.is_empty())
    {
        // Unchanged and nothing overlapping: keep the checklist
        // (and every paid mark) exactly as it is, backfilling
        // the generation marker for legacy rows that lack one.
        if exact_header.is_none() {
            insert_checklist_row(
                &conn,
                &ChecklistRow {
                    id: 0,
                    source_kind: source.kind.into(),
                    source_id: source.checklist_id,
                    mode: options.mode.clone(),
                    host_player_id: options.host_player_id,
                    absorb_residual: options.absorb_residual,
                    tournament_id: (source.kind == "mixed").then_some(source.checklist_id),
                    cash_session_ids: if source.kind == "mixed" {
                        source.cash_session_ids.clone()
                    } else {
                        Vec::new()
                    },
                    generated_at: exact_rows
                        .iter()
                        .map(|r| r.created_at)
                        .min()
                        .unwrap_or_else(db::now_secs),
                },
            )?;
        }
        return Ok(
            Json(settle_view(&conn, state.modules.credit, &source, &options)?).into_response(),
        );
    }

    // Carry paid / credit-recorded state onto identical
    // transfers from any overlapping checklist being replaced,
    // consuming each old row once and preferring recorded rows.
    let mut carry_pool: Vec<&SettlementRow> = overlapping_rows.iter().collect();
    carry_pool.sort_by_key(|r| (r.credit_recorded_at.is_none(), r.paid_at.is_none(), r.id));
    let mut carried: Vec<Option<&SettlementRow>> = Vec::new();
    for transfer in &settlement.transfers {
        let pos = carry_pool
            .iter()
            .position(|r| row_key(r) == transfer_key(transfer));
        carried.push(pos.map(|pos| carry_pool.remove(pos)));
    }
    // Credit-recorded rows left in the pool are dropped by the
    // replacement; their ledger pairs must be reversed (or the
    // host warned specifically when they cannot be).
    let dropped_recorded: Vec<&SettlementRow> = carry_pool
        .iter()
        .copied()
        .filter(|r| r.credit_recorded_at.is_some())
        .collect();
    let unidentifiable = dropped_recorded
        .iter()
        .any(|r| r.credit_repayment_txn_id.is_none() || r.credit_withdrawal_txn_id.is_none());
    let marked = overlapping_rows
        .iter()
        .filter(|r| r.paid_at.is_some() || r.credit_recorded_at.is_some())
        .count();

    if marked > 0 && !confirm {
        let others = other_checklist_views(&source, &headers, &overlapping_rows, &exact);
        let mut warnings = Vec::new();
        if others.is_empty() {
            warnings.push(format!(
                "The transfers have changed since this checklist was generated, \
                 and {marked} transfer(s) are already marked paid or recorded \
                 in the credit ledger. Regenerating replaces the checklist: \
                 identical transfers keep their marks, other paid marks are cleared."
            ));
        } else {
            let labels = others
                .iter()
                .map(|o| o["label"].as_str().unwrap_or("checklist").to_string())
                .collect::<Vec<_>>()
                .join(", ");
            warnings.push(format!(
                "Saving this checklist replaces the overlapping {labels} for \
                 this night, and {marked} transfer(s) across the overlapping \
                 checklists are already marked paid or recorded in the credit \
                 ledger. Identical transfers keep their marks; other paid \
                 marks are cleared. The night must only be settled from one \
                 checklist — do not pay both."
            ));
        }
        if !dropped_recorded.is_empty() {
            let mut warning = format!(
                "{} credit-recorded transfer(s) are not in the new checklist. \
                 Confirming reverses their credit-ledger entries with \
                 offsetting adjustments, so recording the new transfers \
                 cannot duplicate them.",
                dropped_recorded.len()
            );
            if unidentifiable || !state.modules.credit {
                warning.push_str(
                    " Some of those ledger entries cannot be identified \
                     automatically (legacy/imported rows, or the credit \
                     module is off): they will remain in the ledger and \
                     must be voided there manually, or recording the new \
                     transfers will double-count them.",
                );
            }
            warnings.push(warning);
        }
        return Ok(warning_response(warnings));
    }

    let players: HashMap<i64, db::Player> = db::list_players(&conn, true)
        .map_err(internal)?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    let name_of = |id: i64| {
        players
            .get(&id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Player {id}"))
    };
    let now = db::now_secs();
    let tx = conn.transaction()?;
    if state.modules.credit {
        for row in &dropped_recorded {
            // Unidentifiable pairs were named in the confirmation
            // warning; identified pairs reverse here, atomically
            // with the checklist replacement.
            reverse_credit_recording(&tx, row, &source.name, &name_of, now)?;
        }
    }
    for row in &overlapping_rows {
        tx.execute("DELETE FROM settlements WHERE id=?1", params![row.id])?;
    }
    for header in &headers {
        tx.execute(
            "DELETE FROM settlement_checklists WHERE id=?1",
            params![header.id],
        )?;
    }
    insert_checklist_row(
        &tx,
        &ChecklistRow {
            id: 0,
            source_kind: source.kind.into(),
            source_id: source.checklist_id,
            mode: options.mode.clone(),
            host_player_id: options.host_player_id,
            absorb_residual: options.absorb_residual,
            tournament_id: if source.kind == "mixed" {
                source.tournament_id
            } else {
                None
            },
            cash_session_ids: if source.kind == "mixed" {
                source.cash_session_ids.clone()
            } else {
                Vec::new()
            },
            generated_at: now,
        },
    )?;
    for (transfer, carry) in settlement.transfers.iter().zip(carried.iter()) {
        insert_settlement_row(
            &tx,
            &SettlementRow {
                id: 0,
                source_kind: source.kind.into(),
                source_id: source.checklist_id,
                mode: options.mode.clone(),
                host_player_id: options.host_player_id,
                absorb_residual: options.absorb_residual,
                from_player_id: transfer.from_player_id,
                to_player_id: transfer.to_player_id,
                amount_cents: transfer.amount_cents,
                paid_changed_at: carry.map_or(0, |r| r.paid_changed_at),
                paid_at: carry.and_then(|r| r.paid_at.or(r.credit_recorded_at)),
                credit_recorded_at: carry.and_then(|r| r.credit_recorded_at),
                tournament_id: if source.kind == "mixed" {
                    source.tournament_id
                } else {
                    None
                },
                credit_repayment_txn_id: carry.and_then(|r| r.credit_repayment_txn_id),
                credit_withdrawal_txn_id: carry.and_then(|r| r.credit_withdrawal_txn_id),
                created_at: now,
            },
        )?;
    }
    tx.commit()?;
    Ok(Json(settle_view(&conn, state.modules.credit, &source, &options)?).into_response())
}

fn row_options(row: &SettlementRow) -> Options {
    Options {
        mode: row.mode.clone(),
        host_player_id: row.host_player_id,
        absorb_residual: row.absorb_residual,
    }
}

fn load_source_settlement(
    conn: &Connection,
    source: &Source,
    settlement_id: i64,
) -> Result<SettlementRow, ApiError> {
    let row: SettlementRow = conn
        .query_row(
            &format!(
                "SELECT {SETTLEMENT_COLS} FROM settlements \
                 WHERE id=?1 AND source_kind=?2 AND source_id=?3"
            ),
            params![settlement_id, source.kind, source.checklist_id],
            settlement_from_row,
        )
        .optional()?
        .ok_or_else(|| not_found("Settlement transfer not found"))?;
    if source.kind == "mixed" && row.tournament_id != source.tournament_id {
        return Err(not_found("Settlement transfer not found"));
    }
    Ok(row)
}

/// Guards shared by mark-paid and record-credit: the row's
/// checklist must still match the current nets (no marking from
/// a stale checklist), and no overlapping sibling checklist may
/// already carry paid/recorded marks (the same money must not
/// be settled from two checklists).
fn ensure_markable(
    conn: &Connection,
    source: &Source,
    row: &SettlementRow,
) -> Result<Options, ApiError> {
    check_deferred(conn, source)?;
    let mut options = row_options(row);
    // A legacy host-less minimised checklist over withheld
    // credit is refused here: marking it paid would strand the
    // credit with no record. Regenerate it with a host.
    validate_options(conn, source, &mut options, true)?;
    let exact = source_identity(source, &options);
    let (headers, overlapping_rows) = load_overlapping(conn, source)?;
    let sibling_marked = overlapping_rows.iter().any(|r| {
        row_identity(r) != exact && (r.paid_at.is_some() || r.credit_recorded_at.is_some())
    });
    if sibling_marked {
        let others = other_checklist_views(source, &headers, &overlapping_rows, &exact);
        let labels = others
            .iter()
            .filter(|o| {
                o["paid_count"].as_u64().unwrap_or(0) > 0
                    || o["credit_recorded_count"].as_u64().unwrap_or(0) > 0
            })
            .map(|o| o["label"].as_str().unwrap_or("checklist").to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(conflict(format!(
            "Another checklist for this night (the {labels}) already has \
             transfers marked paid or recorded in the credit ledger. \
             Regenerate this checklist to replace it before marking \
             transfers here, so the same money is not settled twice."
        )));
    }
    let settlement = proposed(source, &options);
    let mut proposed_keys: Vec<_> = settlement.transfers.iter().map(transfer_key).collect();
    let mut persisted_keys: Vec<_> = overlapping_rows
        .iter()
        .filter(|r| row_identity(r) == exact)
        .map(row_key)
        .collect();
    proposed_keys.sort();
    persisted_keys.sort();
    if proposed_keys != persisted_keys {
        return Err(conflict(
            "This checklist is stale: the nets have changed since it was \
             generated. Regenerate it before marking transfers paid or \
             recording them in the credit ledger.",
        ));
    }
    Ok(options)
}

fn mark_paid(
    state: &AppState,
    source_ref: SourceRef,
    settlement_id: i64,
    body: &Value,
) -> ApiResult {
    let paid = body
        .get("paid")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| bad("paid (true/false) is required"))?;
    let conn = state.lock_db();
    let source = source_ref.load(&conn)?;
    let row = load_source_settlement(&conn, &source, settlement_id)?;
    if !paid && row.credit_recorded_at.is_some() {
        return Err(conflict(
            "This transfer was recorded in the credit ledger, so it cannot \
             be unmarked as paid. Regenerate the checklist (which reverses \
             the ledger entries) or void them in the credit ledger first.",
        ));
    }
    let options = if paid {
        ensure_markable(&conn, &source, &row)?
    } else {
        row_options(&row)
    };
    let now = db::now_secs();
    conn.execute(
        "UPDATE settlements SET paid_at=?1, paid_changed_at=?3 WHERE id=?2",
        params![paid.then_some(now), settlement_id, now],
    )?;
    Ok(Json(settle_view(
        &conn,
        state.modules.credit,
        &source,
        &options,
    )?))
}

/// Record one transfer in the host credit ledger. The ledger is
/// host-centric (positive balance = host holds the player's
/// money), so a peer payment A → B settles two host positions at
/// once: A's debt to the host falls (a `repayment` of +amount)
/// and B's deposit with the host falls (a `withdrawal` of
/// −amount). Never automatic, and never twice for one transfer.
/// The amount must fit the credit ledger's cap, and the
/// recipient-side withdrawal obeys the credit-limit policy
/// exactly like a borrow creating the same debt: refused in
/// block mode, confirmation in warn mode.
fn record_credit(
    state: &AppState,
    source_ref: SourceRef,
    settlement_id: i64,
    body: &Value,
) -> Result<Response, ApiError> {
    if !state.modules.credit {
        // Indistinguishable from a route that does not exist,
        // like the module guard's 404s.
        return Err(not_found("not found"));
    }
    let confirm = body
        .get("confirm")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut conn = state.lock_db();
    let source = source_ref.load(&conn)?;
    let row = load_source_settlement(&conn, &source, settlement_id)?;
    if row.credit_recorded_at.is_some() {
        return Err(conflict(
            "This transfer was already recorded in the credit ledger",
        ));
    }
    if !(1..=limits::MAX_AMOUNT_CENTS).contains(&row.amount_cents) {
        return Err(bad(format!(
            "This transfer ({}) exceeds the credit ledger's maximum entry \
             of {}; record it in the ledger manually in parts, or settle \
             it outside the ledger.",
            money_text(row.amount_cents),
            money_text(limits::MAX_AMOUNT_CENTS)
        )));
    }
    let options = ensure_markable(&conn, &source, &row)?;
    let players: HashMap<i64, db::Player> = db::list_players(&conn, true)
        .map_err(internal)?
        .into_iter()
        .map(|p| (p.id, p))
        .collect();
    let name_of = |id: i64| {
        players
            .get(&id)
            .map(|p| p.name.clone())
            .unwrap_or_else(|| format!("Player {id}"))
    };
    // Credit-limit policy for the withdrawal side: it can take
    // the recipient into debt with the host, which is new
    // borrowing under the same policy as a borrow/adjustment.
    let settings = super::credit::load_settings(&conn)?;
    let recipient_balance =
        crate::credit::balance(&super::credit::load_txns(&conn, row.to_player_id)?);
    let account = super::credit::load_account(&conn, row.to_player_id)?;
    let limit = account
        .credit_limit_cents
        .or(settings.default_credit_limit_cents);
    if let Some(limit) = limit {
        let new_debt = recipient_balance
            .saturating_sub(row.amount_cents)
            .saturating_neg()
            .max(0);
        let old_debt = recipient_balance.saturating_neg().max(0);
        if new_debt > limit && new_debt > old_debt {
            let msg = format!(
                "Recording this transfer takes {}'s debt to the host to {}, \
                 over the {} credit limit.",
                name_of(row.to_player_id),
                money_text(new_debt),
                money_text(limit)
            );
            if settings.credit_limit_mode == "block" {
                return Err(bad(msg));
            }
            if !confirm {
                return Ok(warning_response(vec![msg]));
            }
        }
    }
    let mut note = format!(
        "Settle-up for {}: {} paid {} {}",
        source.name,
        name_of(row.from_player_id),
        name_of(row.to_player_id),
        money_text(row.amount_cents)
    );
    if note.chars().count() > limits::MAX_NOTES_CHARS {
        note = note.chars().take(limits::MAX_NOTES_CHARS).collect();
    }
    let now = db::now_secs();
    let tx = conn.transaction()?;
    let mut txn_ids = Vec::new();
    for (player_id, kind, amount) in [
        (row.from_player_id, "repayment", row.amount_cents),
        (row.to_player_id, "withdrawal", -row.amount_cents),
    ] {
        txn_ids.push(super::credit::insert_txn(
            &tx,
            player_id,
            &crate::credit::CreditTxn {
                id: 0,
                kind: kind.into(),
                amount_cents: amount,
                note: note.clone(),
                tournament_id: source.tournament_id,
                reverses_id: None,
                interest_through_at: None,
                created_at: now,
                recorded_at: now,
            },
        )?);
    }
    tx.execute(
        "UPDATE settlements SET credit_recorded_at=?1, \
         paid_at=COALESCE(paid_at, ?1), paid_changed_at=?1, \
         credit_repayment_txn_id=?2, credit_withdrawal_txn_id=?3 \
         WHERE id=?4",
        params![now, txn_ids[0], txn_ids[1], settlement_id],
    )?;
    tx.commit()?;
    Ok(Json(settle_view(&conn, state.modules.credit, &source, &options)?).into_response())
}

fn recap_text(conn: &Connection, source: &Source, options: &Options) -> Result<String, ApiError> {
    let mut normalized = options.clone();
    validate_options(conn, source, &mut normalized, false)?;
    let options = &normalized;
    let view = settle_view(conn, false, source, options)?;
    let host_name = view["roster"]
        .as_array()
        .and_then(|roster| {
            roster
                .iter()
                .find(|p| p["id"].as_i64() == options.host_player_id)
        })
        .and_then(|p| p["name"].as_str())
        .unwrap_or("the host")
        .to_string();
    let mut out = String::new();
    out += &format!("Settle-up — {}\n", source.name);
    out += &format!(
        "Mode: {}\n\n",
        if options.mode == "host_bank" {
            "host is the bank"
        } else if options.absorb_residual {
            "fewest transfers (host absorbs the residual)"
        } else if collects_withheld_credit(source, options) && options.host_player_id.is_some() {
            "fewest transfers (host collects withheld event credit)"
        } else {
            "fewest transfers"
        }
    );
    out += "Nets:\n";
    for net in view["nets"].as_array().map(|v| v.as_slice()).unwrap_or(&[]) {
        out += &format!(
            "  {}: {}\n",
            net["name"].as_str().unwrap_or(""),
            money_text(net["net_cents"].as_i64().unwrap_or(0))
        );
    }
    out += "\nTransfers:\n";
    let transfers = view["transfers"].as_array().cloned().unwrap_or_default();
    if transfers.is_empty() {
        out += "  Nobody owes anybody. Square.\n";
    }
    for transfer in &transfers {
        out += &format!(
            "  {} pays {} {}{}\n",
            transfer["from_name"].as_str().unwrap_or(""),
            transfer["to_name"].as_str().unwrap_or(""),
            money_text(transfer["amount_cents"].as_i64().unwrap_or(0)),
            if transfer["credit_recorded_at"].is_number() {
                " (paid, in credit ledger)"
            } else if transfer["paid_at"].is_number() {
                " (paid)"
            } else {
                ""
            }
        );
        if let Some(instruction) = transfer["payment"]["instruction"].as_str() {
            out += &format!("    {instruction}\n");
        }
    }
    // Withheld event credit is named in every mode: it is money
    // the host holds against player balances, not money that
    // vanished — and in a host-less preview it is explicitly
    // not collected yet.
    let withheld = source.withheld_event_credit_cents;
    if withheld > 0 {
        if collects_withheld_credit(source, options) {
            if options.host_player_id.is_some() {
                out += &format!(
                    "\nWithheld event credit: {} collected by {host_name} \
                     (host net adjusted by +{}); player event-credit \
                     balances are unchanged.\n",
                    money_text(withheld),
                    money_text(withheld)
                );
            } else {
                out += &format!(
                    "\nWithheld event credit: {} is not collected yet — pick \
                     a host player to collect it before saving the \
                     checklist.\n",
                    money_text(withheld)
                );
            }
        } else if options.absorb_residual {
            out += &format!(
                "\nWithheld event credit: {} collected by {host_name} as \
                 part of the absorbed residual; player event-credit \
                 balances are unchanged.\n",
                money_text(withheld)
            );
        } else if options.mode == "host_bank" {
            out += &format!(
                "\nWithheld event credit: {} stays with {host_name} as \
                 bank; player event-credit balances are unchanged.\n",
                money_text(withheld)
            );
        }
    }
    // The residual is stated in every mode: absorbed and
    // host-bank residuals are money the host takes on, not
    // money that vanished. In plain minimised mode the stated
    // residual excludes the withheld credit named above, so it
    // is promo/house only once a host collects the credit.
    let raw_residual = view["raw_residual_cents"].as_i64().unwrap_or(0);
    let remaining_residual = raw_residual.saturating_add(withheld.max(0));
    if options.absorb_residual {
        if raw_residual != 0 {
            out += &format!(
                "\nResidual: {} absorbed by {host_name} (host net adjusted \
                 by {}).\n",
                money_text(raw_residual),
                money_text(raw_residual.saturating_neg())
            );
        }
    } else if options.mode == "host_bank" {
        if raw_residual < 0 {
            out += &format!(
                "\nResidual: {} stays with {host_name} as bank (host \
                 keeps {} — money that left the pool).\n",
                money_text(raw_residual),
                money_text(raw_residual.saturating_neg())
            );
        } else if raw_residual > 0 {
            out += &format!(
                "\nResidual: {} is covered by {host_name} as bank, beyond \
                 what the losers pay in.\n",
                money_text(raw_residual)
            );
        }
    } else if collects_withheld_credit(source, options) {
        if remaining_residual != 0 {
            out += &format!(
                "\nResidual: {} is not owed between players (promo/house-fee \
                 slices and other money that left or entered the pool, \
                 excluding the withheld event credit above).\n",
                money_text(remaining_residual)
            );
        }
    } else if raw_residual != 0 {
        out += &format!(
            "\nResidual: {} is not owed between players (money that left \
             or entered the pool).\n",
            money_text(raw_residual)
        );
    }
    Ok(out)
}

fn recap(
    state: &AppState,
    source_ref: SourceRef,
    query: &HashMap<String, String>,
) -> Result<Response, ApiError> {
    let options = options_from_query(query)?;
    let conn = state.lock_db();
    let source = source_ref.load(&conn)?;
    let body = recap_text(&conn, &source, &options)?;
    let filename = format!("settle-up-{}-{}.txt", source.kind, source.id);
    Ok((
        [
            (
                header::CONTENT_TYPE,
                "text/plain; charset=utf-8".to_string(),
            ),
            (
                header::CONTENT_DISPOSITION,
                format!("attachment; filename=\"{filename}\""),
            ),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        body,
    )
        .into_response())
}

// Cash wrappers (cash module gates the /api/cash/ prefix).
pub async fn get_cash_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    get_settle(&state, SourceRef::Cash(id), &query)
}

pub async fn generate_cash_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    generate_settle(&state, SourceRef::Cash(id), &body)
}

pub async fn mark_cash_paid(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    mark_paid(&state, SourceRef::Cash(id), settlement, &body)
}

pub async fn record_cash_credit(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    record_credit(
        &state,
        SourceRef::Cash(id),
        settlement,
        &body.map(|Json(v)| v).unwrap_or_else(|| json!({})),
    )
}

pub async fn cash_recap(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    recap(&state, SourceRef::Cash(id), &query)
}

// Tournament wrappers (tournaments module gates the prefix).
pub async fn get_tournament_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    get_settle(&state, SourceRef::Tournament(id), &query)
}

pub async fn generate_tournament_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    generate_settle(&state, SourceRef::Tournament(id), &body)
}

pub async fn mark_tournament_paid(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    mark_paid(&state, SourceRef::Tournament(id), settlement, &body)
}

pub async fn record_tournament_credit(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    record_credit(
        &state,
        SourceRef::Tournament(id),
        settlement,
        &body.map(|Json(v)| v).unwrap_or_else(|| json!({})),
    )
}

pub async fn tournament_recap(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    recap(&state, SourceRef::Tournament(id), &query)
}

// Mixed wrappers (both cash and tournaments gate /api/mixed/).
// The path id is a linked cash session; the checklist itself is
// keyed by the tournament and aggregates every linked session.
pub async fn get_mixed_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    get_settle(&state, SourceRef::Mixed(id), &query)
}

pub async fn generate_mixed_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    generate_settle(&state, SourceRef::Mixed(id), &body)
}

pub async fn mark_mixed_paid(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    mark_paid(&state, SourceRef::Mixed(id), settlement, &body)
}

pub async fn record_mixed_credit(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    body: Option<Json<Value>>,
) -> Result<Response, ApiError> {
    record_credit(
        &state,
        SourceRef::Mixed(id),
        settlement,
        &body.map(|Json(v)| v).unwrap_or_else(|| json!({})),
    )
}

pub async fn mixed_recap(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    recap(&state, SourceRef::Mixed(id), &query)
}
