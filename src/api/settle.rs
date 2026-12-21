//! Admin-only settle-up API: who-pays-whom for a cash session, a
//! finished tournament, or a mixed night (the two linked), with a
//! persisted paid checklist.
//!
//! Settle-up is not its own module: the cash endpoints live under
//! `/api/cash/…` (gated by the cash module), the tournament
//! endpoints under `/api/tournaments/…` (gated by tournaments) and
//! the mixed-night endpoints under `/api/mixed/…` (gated by both),
//! so each source settles exactly while its modules are enabled.
//! A mixed checklist is its own source kind (`mixed`, keyed by the
//! cash session id — the tournament follows from the link), never
//! the cash checklist reused: the same session can carry a
//! cash-only and a combined checklist side by side.
//! The math is pure (`crate::settle`); this module loads nets,
//! persists checklists in `settlements`, and renders recaps.
//!
//! Checklist lifecycle: `GET …/settle` is a read-only preview
//! (proposed transfers plus any persisted checklist state).
//! `POST …/settle/generate` persists the proposed set; when the
//! set has changed since generation and paid marks exist, it
//! refuses with the usual 409 confirmation body unless the host
//! confirms, so paid marks are never wiped silently. Regenerating
//! an unchanged set is a no-op that keeps every mark.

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
    pub credit_recorded_at: Option<i64>,
    pub created_at: i64,
}

const SETTLEMENT_COLS: &str = "id, source_kind, source_id, mode, host_player_id, \
    absorb_residual, from_player_id, to_player_id, amount_cents, paid_at, \
    credit_recorded_at, created_at";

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
        created_at: r.get(11)?,
    })
}

pub fn load_all_settlements(conn: &Connection) -> Result<Vec<SettlementRow>, ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SETTLEMENT_COLS} FROM settlements ORDER BY source_kind, source_id, id"
    ))?;
    let rows = stmt.query_map([], settlement_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Insert helper shared with the transfer import, which remaps
/// player/source IDs to local ones.
pub fn insert_settlement_row(conn: &Connection, row: &SettlementRow) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT INTO settlements(source_kind, source_id, mode, host_player_id, \
         absorb_residual, from_player_id, to_player_id, amount_cents, paid_at, \
         credit_recorded_at, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)",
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
            row.created_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn load_checklist(
    conn: &Connection,
    source_kind: &str,
    source_id: i64,
    options: &Options,
) -> Result<Vec<SettlementRow>, ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {SETTLEMENT_COLS} FROM settlements \
         WHERE source_kind=?1 AND source_id=?2 AND mode=?3 \
           AND host_player_id IS ?4 AND absorb_residual=?5 ORDER BY id"
    ))?;
    let rows = stmt.query_map(
        params![
            source_kind,
            source_id,
            options.mode,
            options.host_player_id,
            options.absorb_residual as i64,
        ],
        settlement_from_row,
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn load_settlement(
    conn: &Connection,
    source_kind: &str,
    source_id: i64,
    settlement_id: i64,
) -> Result<SettlementRow, ApiError> {
    conn.query_row(
        &format!(
            "SELECT {SETTLEMENT_COLS} FROM settlements \
             WHERE id=?1 AND source_kind=?2 AND source_id=?3"
        ),
        params![settlement_id, source_kind, source_id],
        settlement_from_row,
    )
    .optional()?
    .ok_or_else(|| not_found("Settlement transfer not found"))
}

// ---------------------------------------------------------------------------
// Sources: nets for one cash session / one finished tournament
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
    id: i64,
    name: String,
    /// Tournament to link credit-ledger entries to, when known.
    tournament_id: Option<i64>,
    nets: Vec<NetRow>,
    warnings: Vec<String>,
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
        name: session.name.clone(),
        tournament_id: session.tournament_id,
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
fn tournament_nets(conn: &Connection, id: i64) -> Result<(db::Tournament, Vec<NetRow>), ApiError> {
    let tournament = db::get_tournament(conn, id)
        .map_err(internal)?
        .ok_or_else(|| not_found("Tournament not found"))?;
    // Net = payout + bounty − everything paid in. The promo and
    // house-fee slices (and a removed surrendered bounty) leave
    // the pool, so the
    // nets can sum below zero; that remainder is the residual,
    // shown rather than hidden.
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
    Ok((tournament, nets))
}

fn residual_warning(residual: i64) -> String {
    format!(
        "Nets sum to {}: money that left the pool (promo and house-fee slices, removed \
         surrendered bounties) is not owed between players. It stays as \
         the residual unless the host absorbs it or acts as the bank.",
        money_text(residual)
    )
}

fn tournament_source(conn: &Connection, id: i64) -> Result<Source, ApiError> {
    let (tournament, nets) = tournament_nets(conn, id)?;
    if tournament.status != "finished" {
        return Err(conflict(
            "Settle-up needs final payouts; finalize the tournament first",
        ));
    }
    let residual: i64 = nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    let mut warnings = Vec::new();
    if residual != 0 {
        warnings.push(residual_warning(residual));
    }
    Ok(Source {
        kind: "tournament",
        id,
        name: tournament.name.clone(),
        tournament_id: Some(id),
        nets,
        warnings,
    })
}

/// Combined nets for one linked cash session: tournament net +
/// cash net per player, over the union of both rosters (a player
/// who only played one side carries a zero on the other).
/// Always readable while linked — an unfinished tournament yields
/// provisional tournament nets with a warning, not an error — but
/// combined settle-up (`mixed_source`) waits for final payouts,
/// exactly like tournament settle-up.
pub struct CombinedNets {
    pub session_id: i64,
    pub session_name: String,
    pub session_status: String,
    pub tournament_id: i64,
    pub tournament_name: String,
    pub tournament_status: String,
    pub tournament_final: bool,
    /// (player_id, tournament_net, cash_net, combined_net)
    pub rows: Vec<(i64, i64, i64, i64)>,
    pub warnings: Vec<String>,
}

pub fn combined_nets(conn: &Connection, session_id: i64) -> Result<CombinedNets, ApiError> {
    let session = super::cash::load_session(conn, session_id)?
        .ok_or_else(|| not_found("Cash session not found"))?;
    let tournament_id = session
        .tournament_id
        .ok_or_else(|| conflict("This cash session is not linked to a tournament"))?;
    let cash = cash_source(conn, session_id)?;
    let (tournament, tournament_rows) = tournament_nets(conn, tournament_id)?;
    let tournament_final = tournament.status == "finished";

    let mut by_player: HashMap<i64, (i64, i64)> = HashMap::new();
    for row in &tournament_rows {
        by_player.entry(row.player_id).or_default().0 = row.net_cents;
    }
    for row in &cash.nets {
        by_player.entry(row.player_id).or_default().1 = row.net_cents;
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

    let mut warnings = Vec::new();
    if !tournament_final {
        warnings.push(format!(
            "The tournament is not finished ({}), so tournament nets are \
             provisional: bounties won so far minus money paid in, with no \
             payouts awarded yet and no value on chips still in play. \
             Combined settle-up unlocks at finalize.",
            tournament.status
        ));
    }
    warnings.extend(cash.warnings.iter().cloned());
    if tournament_final {
        let residual: i64 = rows.iter().fold(0i64, |acc, r| acc.saturating_add(r.3));
        // Name the combined residual when nonzero; the cash
        // warnings above already explain its cash-side part.
        if residual != 0 {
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
    Ok(CombinedNets {
        session_id,
        session_name: session.name,
        session_status: session.status,
        tournament_id,
        tournament_name: tournament.name,
        tournament_status: tournament.status,
        tournament_final,
        rows,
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
    Ok(Source {
        kind: "mixed",
        id: session_id,
        name: format!("{} + {}", combined.tournament_name, combined.session_name),
        tournament_id: Some(combined.tournament_id),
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
        warnings: combined.warnings,
    })
}

fn money_text(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    format!("{sign}${}.{:02}", cents.abs() / 100, cents.abs() % 100)
}

// ---------------------------------------------------------------------------
// Options + view
// ---------------------------------------------------------------------------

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

/// Validate and normalize: options that mean nothing in the
/// chosen mode are dropped, so they cannot split one checklist
/// into several (the UI always sends its host pick).
fn validate_options(conn: &Connection, options: &mut Options) -> Result<(), ApiError> {
    if !matches!(options.mode.as_str(), "minimised" | "host_bank") {
        return Err(bad("mode must be minimised or host_bank"));
    }
    if options.mode == "host_bank" {
        options.absorb_residual = false;
    }
    if options.mode == "minimised" && !options.absorb_residual {
        options.host_player_id = None;
    }
    if options.mode == "host_bank" && options.host_player_id.is_none() {
        return Err(bad("Host-is-bank mode needs a host player"));
    }
    if options.absorb_residual && options.host_player_id.is_none() {
        return Err(bad("Absorbing the residual needs a host player"));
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
        "host_bank" => settle::host_bank(&nets, options.host_player_id.unwrap_or(0)),
        _ if options.absorb_residual => settle::minimise(&settle::absorb_residual(
            &nets,
            options.host_player_id.unwrap_or(0),
        )),
        _ => settle::minimise(&nets),
    }
}

fn transfer_key(t: &Transfer) -> (i64, i64, i64) {
    (t.from_player_id, t.to_player_id, t.amount_cents)
}

fn settle_view(
    conn: &Connection,
    credit_enabled: bool,
    source: &Source,
    options: &Options,
) -> Result<Value, ApiError> {
    let mut options = options.clone();
    validate_options(conn, &mut options)?;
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
    let persisted = load_checklist(conn, source.kind, source.id, options)?;
    // Match proposed transfers to persisted rows by content,
    // consuming each row once, so paid marks ride along in the
    // preview and an unchanged set is recognisably unchanged.
    let mut unmatched: Vec<&SettlementRow> = persisted.iter().collect();
    let mut transfer_views = Vec::new();
    for transfer in &settlement.transfers {
        let row = unmatched
            .iter()
            .position(|r| {
                r.from_player_id == transfer.from_player_id
                    && r.to_player_id == transfer.to_player_id
                    && r.amount_cents == transfer.amount_cents
            })
            .map(|pos| unmatched.remove(pos));
        let recipient = players.get(&transfer.to_player_id);
        let (method, handle) = recipient
            .map(|p| (p.payment_method.as_str(), p.payment_handle.as_str()))
            .unwrap_or(("", ""));
        transfer_views.push(json!({
            "id": row.map(|r| r.id),
            "from_player_id": transfer.from_player_id,
            "from_name": name_of(transfer.from_player_id),
            "to_player_id": transfer.to_player_id,
            "to_name": name_of(transfer.to_player_id),
            "amount_cents": transfer.amount_cents,
            "paid_at": row.and_then(|r| r.paid_at),
            "credit_recorded_at": row.and_then(|r| r.credit_recorded_at),
            "payment": {
                "method": method,
                "handle": handle,
                "paypal_url": settle::paypal_me_url(method, handle, transfer.amount_cents),
                "instruction": settle::payment_instruction(
                    method, handle, &name_of(transfer.to_player_id), transfer.amount_cents),
            },
        }));
    }
    let mut proposed_keys: Vec<_> = settlement.transfers.iter().map(transfer_key).collect();
    let mut persisted_keys: Vec<_> = persisted
        .iter()
        .map(|r| (r.from_player_id, r.to_player_id, r.amount_cents))
        .collect();
    proposed_keys.sort();
    persisted_keys.sort();
    let stale = !persisted.is_empty() && proposed_keys != persisted_keys;
    let mut net_views: Vec<Value> = source
        .nets
        .iter()
        .map(|n| {
            let mut view = json!({
                "player_id": n.player_id,
                "name": name_of(n.player_id),
                "net_cents": n.net_cents,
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
    Ok(json!({
        "source_kind": source.kind,
        "source_id": source.id,
        "source_name": source.name,
        "mode": options.mode,
        "host_player_id": options.host_player_id,
        "absorb_residual": options.absorb_residual,
        "residual_cents": settlement.residual_cents,
        "warnings": source.warnings,
        "nets": net_views,
        "transfers": transfer_views,
        "generated": !persisted.is_empty(),
        "stale": stale,
        "paid_count": persisted.iter().filter(|r| r.paid_at.is_some()).count(),
        "credit_enabled": credit_enabled,
        "roster": roster,
    }))
}

// ---------------------------------------------------------------------------
// Handlers (shared bodies; cash/tournament wrappers below)
// ---------------------------------------------------------------------------

fn get_settle(state: &AppState, source: Source, query: &HashMap<String, String>) -> ApiResult {
    let options = options_from_query(query)?;
    let conn = state.lock_db();
    Ok(Json(settle_view(
        &conn,
        state.modules.credit,
        &source,
        &options,
    )?))
}

fn generate_settle(state: &AppState, source: Source, body: &Value) -> Result<Response, ApiError> {
    let mut options = options_from_body(body)?;
    let confirm = body
        .get("confirm")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let mut conn = state.lock_db();
    validate_options(&conn, &mut options)?;
    let settlement = proposed(&source, &options);
    let persisted = load_checklist(&conn, source.kind, source.id, &options)?;
    let mut proposed_keys: Vec<_> = settlement.transfers.iter().map(transfer_key).collect();
    let mut persisted_keys: Vec<_> = persisted
        .iter()
        .map(|r| (r.from_player_id, r.to_player_id, r.amount_cents))
        .collect();
    proposed_keys.sort();
    persisted_keys.sort();
    if proposed_keys == persisted_keys {
        // Unchanged: keep the checklist (and every paid mark).
        return Ok(
            Json(settle_view(&conn, state.modules.credit, &source, &options)?).into_response(),
        );
    }
    let marked = persisted
        .iter()
        .filter(|r| r.paid_at.is_some() || r.credit_recorded_at.is_some())
        .count();
    if marked > 0 && !confirm {
        return Ok(warning_response(vec![format!(
            "The transfers have changed since this checklist was generated, \
             and {marked} transfer(s) are already marked paid or recorded. \
             Regenerating replaces the checklist and clears those marks."
        )]));
    }
    let tx = conn.transaction()?;
    tx.execute(
        "DELETE FROM settlements WHERE source_kind=?1 AND source_id=?2 AND mode=?3 \
         AND host_player_id IS ?4 AND absorb_residual=?5",
        params![
            source.kind,
            source.id,
            options.mode,
            options.host_player_id,
            options.absorb_residual as i64,
        ],
    )?;
    let now = db::now_secs();
    for transfer in &settlement.transfers {
        insert_settlement_row(
            &tx,
            &SettlementRow {
                id: 0,
                source_kind: source.kind.into(),
                source_id: source.id,
                mode: options.mode.clone(),
                host_player_id: options.host_player_id,
                absorb_residual: options.absorb_residual,
                from_player_id: transfer.from_player_id,
                to_player_id: transfer.to_player_id,
                amount_cents: transfer.amount_cents,
                paid_at: None,
                credit_recorded_at: None,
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

fn mark_paid(state: &AppState, source: Source, settlement_id: i64, body: &Value) -> ApiResult {
    let paid = body
        .get("paid")
        .and_then(|v| v.as_bool())
        .ok_or_else(|| bad("paid (true/false) is required"))?;
    let conn = state.lock_db();
    let row = load_settlement(&conn, source.kind, source.id, settlement_id)?;
    conn.execute(
        "UPDATE settlements SET paid_at=?1 WHERE id=?2",
        params![paid.then(db::now_secs), settlement_id],
    )?;
    Ok(Json(settle_view(
        &conn,
        state.modules.credit,
        &source,
        &row_options(&row),
    )?))
}

/// Record one transfer in the host credit ledger. The ledger is
/// host-centric (positive balance = host holds the player's
/// money), so a peer payment A → B settles two host positions at
/// once: A's debt to the host falls (a `repayment` of +amount)
/// and B's deposit with the host falls (a `withdrawal` of
/// −amount). Never automatic, and never twice for one transfer.
fn record_credit(state: &AppState, source: Source, settlement_id: i64) -> ApiResult {
    if !state.modules.credit {
        // Indistinguishable from a route that does not exist,
        // like the module guard's 404s.
        return Err(not_found("not found"));
    }
    let mut conn = state.lock_db();
    let row = load_settlement(&conn, source.kind, source.id, settlement_id)?;
    if row.credit_recorded_at.is_some() {
        return Err(conflict(
            "This transfer was already recorded in the credit ledger",
        ));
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
    let note = format!(
        "Settle-up for {}: {} paid {} {}",
        source.name,
        name_of(row.from_player_id),
        name_of(row.to_player_id),
        money_text(row.amount_cents)
    );
    let now = db::now_secs();
    let tx = conn.transaction()?;
    for (player_id, kind, amount) in [
        (row.from_player_id, "repayment", row.amount_cents),
        (row.to_player_id, "withdrawal", -row.amount_cents),
    ] {
        super::credit::insert_txn(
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
        )?;
    }
    tx.execute(
        "UPDATE settlements SET credit_recorded_at=?1, \
         paid_at=COALESCE(paid_at, ?1) WHERE id=?2",
        params![now, settlement_id],
    )?;
    tx.commit()?;
    Ok(Json(settle_view(
        &conn,
        state.modules.credit,
        &source,
        &row_options(&row),
    )?))
}

fn recap_text(conn: &Connection, source: &Source, options: &Options) -> Result<String, ApiError> {
    let view = settle_view(conn, false, source, options)?;
    let mut out = String::new();
    out += &format!("Settle-up — {}\n", source.name);
    out += &format!(
        "Mode: {}\n\n",
        if options.mode == "host_bank" {
            "host is the bank"
        } else if options.absorb_residual {
            "fewest transfers (host absorbs the residual)"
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
            if transfer["paid_at"].is_number() {
                " (paid)"
            } else {
                ""
            }
        );
        if let Some(instruction) = transfer["payment"]["instruction"].as_str() {
            out += &format!("    {instruction}\n");
        }
    }
    let residual = view["residual_cents"].as_i64().unwrap_or(0);
    if residual != 0 && !options.absorb_residual && options.mode != "host_bank" {
        out += &format!(
            "\nResidual: {} is not owed between players (money that left \
             or entered the pool).\n",
            money_text(residual)
        );
    }
    Ok(out)
}

fn recap(
    state: &AppState,
    source: Source,
    query: &HashMap<String, String>,
) -> Result<Response, ApiError> {
    let options = options_from_query(query)?;
    let conn = state.lock_db();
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
    let source = cash_source(&state.lock_db(), id)?;
    get_settle(&state, source, &query)
}

pub async fn generate_cash_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let source = cash_source(&state.lock_db(), id)?;
    generate_settle(&state, source, &body)
}

pub async fn mark_cash_paid(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    let source = cash_source(&state.lock_db(), id)?;
    mark_paid(&state, source, settlement, &body)
}

pub async fn record_cash_credit(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
) -> ApiResult {
    let source = cash_source(&state.lock_db(), id)?;
    record_credit(&state, source, settlement)
}

pub async fn cash_recap(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let source = cash_source(&state.lock_db(), id)?;
    recap(&state, source, &query)
}

// Tournament wrappers (tournaments module gates the prefix).
pub async fn get_tournament_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    let source = tournament_source(&state.lock_db(), id)?;
    get_settle(&state, source, &query)
}

pub async fn generate_tournament_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let source = tournament_source(&state.lock_db(), id)?;
    generate_settle(&state, source, &body)
}

pub async fn mark_tournament_paid(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    let source = tournament_source(&state.lock_db(), id)?;
    mark_paid(&state, source, settlement, &body)
}

pub async fn record_tournament_credit(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
) -> ApiResult {
    let source = tournament_source(&state.lock_db(), id)?;
    record_credit(&state, source, settlement)
}

pub async fn tournament_recap(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let source = tournament_source(&state.lock_db(), id)?;
    recap(&state, source, &query)
}

// Mixed wrappers (both cash and tournaments gate /api/mixed/).
pub async fn get_mixed_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    let source = mixed_source(&state.lock_db(), id)?;
    get_settle(&state, source, &query)
}

pub async fn generate_mixed_settle(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let source = mixed_source(&state.lock_db(), id)?;
    generate_settle(&state, source, &body)
}

pub async fn mark_mixed_paid(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> ApiResult {
    let source = mixed_source(&state.lock_db(), id)?;
    mark_paid(&state, source, settlement, &body)
}

pub async fn record_mixed_credit(
    State(state): State<AppState>,
    Path((id, settlement)): Path<(i64, i64)>,
) -> ApiResult {
    let source = mixed_source(&state.lock_db(), id)?;
    record_credit(&state, source, settlement)
}

pub async fn mixed_recap(
    State(state): State<AppState>,
    Path(id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let source = mixed_source(&state.lock_db(), id)?;
    recap(&state, source, &query)
}
