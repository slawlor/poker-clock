//! Admin-only host credit ledger API. Every route here is mounted
//! behind the admin middleware in main; nothing credit-related is
//! served on public/clock routes. The credit module is optional
//! and off by default (--credit / CREDIT_ENABLED): the shared
//! module guard in api.rs 404s every credit route while disabled.

use super::*;
use crate::credit::{self, CreditSettings, CreditTxn};

pub fn load_settings(conn: &Connection) -> Result<CreditSettings, ApiError> {
    let raw: Option<String> = conn
        .query_row("SELECT settings FROM credit_settings WHERE id=1", [], |r| {
            r.get(0)
        })
        .optional()?;
    match raw {
        Some(raw) => serde_json::from_str(&raw).map_err(|e| internal(e.into())),
        None => Ok(CreditSettings::default()),
    }
}

pub fn save_settings(conn: &Connection, settings: &CreditSettings) -> Result<(), ApiError> {
    settings.validate().map_err(bad)?;
    conn.execute(
        "INSERT INTO credit_settings(id, settings) VALUES (1, ?1)
         ON CONFLICT(id) DO UPDATE SET settings=excluded.settings",
        params![json!(settings).to_string()],
    )?;
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub struct Account {
    pub credit_limit_cents: Option<i64>,
}

pub fn load_account(conn: &Connection, player_id: i64) -> Result<Account, ApiError> {
    let row = conn
        .query_row(
            "SELECT credit_limit_cents FROM credit_accounts WHERE player_id=?1",
            params![player_id],
            |r| {
                Ok(Account {
                    credit_limit_cents: r.get(0)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

pub fn load_txns(conn: &Connection, player_id: i64) -> Result<Vec<CreditTxn>, ApiError> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, amount_cents, note, tournament_id, reverses_id,
                interest_through_at, created_at, recorded_at
         FROM credit_transactions WHERE player_id=?1 ORDER BY created_at, id",
    )?;
    let rows = stmt.query_map(params![player_id], |r| {
        Ok(CreditTxn {
            id: r.get(0)?,
            kind: r.get(1)?,
            amount_cents: r.get(2)?,
            note: r.get(3)?,
            tournament_id: r.get(4)?,
            reverses_id: r.get(5)?,
            interest_through_at: r.get(6)?,
            created_at: r.get(7)?,
            recorded_at: r.get(8)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Every player's transactions in one query, grouped by player.
/// Overview/statements use this instead of a query per player
/// under the global DB lock.
pub fn load_all_txns(
    conn: &Connection,
) -> Result<std::collections::HashMap<i64, Vec<CreditTxn>>, ApiError> {
    roster_txns(conn, None)
}

fn roster_filter(tournament_id: Option<i64>) -> &'static str {
    if tournament_id.is_some() {
        " WHERE player_id IN (SELECT player_id FROM results WHERE tournament_id=?1)"
    } else {
        ""
    }
}

fn roster_txns(
    conn: &Connection,
    tournament_id: Option<i64>,
) -> Result<std::collections::HashMap<i64, Vec<CreditTxn>>, ApiError> {
    let filter = roster_filter(tournament_id);
    let mut stmt = conn.prepare(&format!(
        "SELECT player_id, id, kind, amount_cents, note, tournament_id, reverses_id,
                interest_through_at, created_at, recorded_at
         FROM credit_transactions{filter} ORDER BY player_id, created_at, id",
    ))?;
    let rows = stmt.query_map(rusqlite::params_from_iter(tournament_id), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            CreditTxn {
                id: r.get(1)?,
                kind: r.get(2)?,
                amount_cents: r.get(3)?,
                note: r.get(4)?,
                tournament_id: r.get(5)?,
                reverses_id: r.get(6)?,
                interest_through_at: r.get(7)?,
                created_at: r.get(8)?,
                recorded_at: r.get(9)?,
            },
        ))
    })?;
    let mut grouped: std::collections::HashMap<i64, Vec<CreditTxn>> = Default::default();
    for row in rows {
        let (player_id, txn) = row?;
        grouped.entry(player_id).or_default().push(txn);
    }
    Ok(grouped)
}

fn roster_accounts(
    conn: &Connection,
    tournament_id: Option<i64>,
) -> Result<std::collections::HashMap<i64, Account>, ApiError> {
    let mut stmt = conn.prepare(&format!(
        "SELECT player_id, credit_limit_cents FROM credit_accounts{}",
        roster_filter(tournament_id)
    ))?;
    let rows = stmt.query_map(rusqlite::params_from_iter(tournament_id), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            Account {
                credit_limit_cents: r.get(1)?,
            },
        ))
    })?;
    let mut accounts = std::collections::HashMap::new();
    for row in rows {
        let (player_id, account) = row?;
        accounts.insert(player_id, account);
    }
    Ok(accounts)
}

pub fn save_account(conn: &Connection, player_id: i64, limit: Option<i64>) -> Result<(), ApiError> {
    conn.execute(
        "INSERT INTO credit_accounts(player_id, credit_limit_cents)
         VALUES (?1,?2)
         ON CONFLICT(player_id) DO UPDATE SET
           credit_limit_cents=excluded.credit_limit_cents",
        params![player_id, limit],
    )?;
    Ok(())
}

pub fn insert_txn(conn: &Connection, player_id: i64, txn: &CreditTxn) -> Result<i64, ApiError> {
    conn.execute(
        "INSERT INTO credit_transactions
         (player_id, kind, amount_cents, note, tournament_id, reverses_id,
          interest_through_at, created_at, recorded_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            player_id,
            txn.kind,
            txn.amount_cents,
            txn.note,
            txn.tournament_id,
            txn.reverses_id,
            txn.interest_through_at,
            txn.created_at,
            if txn.recorded_at > 0 {
                txn.recorded_at
            } else {
                db::now_secs()
            },
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

fn ensure_player(conn: &Connection, player_id: i64) -> Result<db::Player, ApiError> {
    db::get_player(conn, player_id)
        .map_err(internal)?
        .ok_or_else(|| not_found("Player not found"))
}

/// Summary view of one player's account (no transaction list).
fn account_view(
    conn: &Connection,
    player: &db::Player,
    settings: &CreditSettings,
    now: i64,
) -> Result<Value, ApiError> {
    let account = load_account(conn, player.id)?;
    let txns = load_txns(conn, player.id)?;
    Ok(account_view_from(player, &account, &txns, settings, now))
}

fn account_view_from(
    player: &db::Player,
    account: &Account,
    txns: &[CreditTxn],
    settings: &CreditSettings,
    now: i64,
) -> Value {
    let balance = credit::balance(txns);
    // Age once; accrual reuses the same lots.
    let ageing = credit::ageing(txns);
    let days = credit::days_owing(&ageing, now);
    let limit = account
        .credit_limit_cents
        .or(settings.default_credit_limit_cents);
    let debt = balance.saturating_neg().max(0);
    json!({
        "player_id": player.id,
        "name": player.name,
        "nickname": player.nickname,
        "email": player.email,
        "active": player.active,
        "balance_cents": balance,
        "status": if balance < 0 { "owes_host" } else if balance > 0 { "on_deposit" } else { "square" },
        "credit_limit_cents": account.credit_limit_cents,
        "effective_limit_cents": limit,
        "headroom_cents": limit.map(|l| l.saturating_sub(debt)),
        "oldest_debt_at": ageing.oldest_debt_at,
        "days_owing": days,
        "overdue": days.is_some_and(|d| d > settings.grace_days),
        "principal_owed_cents": ageing.principal_owed_cents(),
        "interest_owed_cents": ageing.interest_owed_cents,
        "accrued_interest_cents": credit::accrued_interest_with_ageing(txns, &ageing, settings, now),
        "transaction_count": txns.len(),
    })
}

pub async fn overview(State(state): State<AppState>) -> ApiResult {
    let conn = state.lock_db();
    let settings = load_settings(&conn)?;
    let now = db::now_secs();
    // One query for every ledger/account, not two per player.
    let mut all_txns = load_all_txns(&conn)?;
    let all_accounts = roster_accounts(&conn, None)?;
    let mut accounts = Vec::new();
    let (mut owed, mut held) = (0i64, 0i64);
    let players = db::list_players(&conn, true).map_err(internal)?;
    drop(conn);
    for player in players {
        let txns = all_txns.remove(&player.id).unwrap_or_default();
        let account = all_accounts.get(&player.id).cloned().unwrap_or_default();
        let view = account_view_from(&player, &account, &txns, &settings, now);
        let balance = view["balance_cents"].as_i64().unwrap_or(0);
        if balance < 0 {
            owed = owed.saturating_add(balance.saturating_neg());
        } else {
            held = held.saturating_add(balance);
        }
        accounts.push(view);
    }
    // Debtors first (largest debt), then deposits, then square.
    accounts.sort_by_key(|a| a["balance_cents"].as_i64().unwrap_or(0));
    Ok(Json(json!({
        "settings": settings,
        "accounts": accounts,
        "totals": {
            "owed_to_host_cents": owed,
            "held_for_players_cents": held,
            "net_cents": held.saturating_sub(owed),
        },
    })))
}

pub async fn update_settings(State(state): State<AppState>, Json(body): Json<Value>) -> ApiResult {
    let settings: CreditSettings =
        serde_json::from_value(body).map_err(|e| bad(format!("Invalid credit settings: {e}")))?;
    let conn = state.lock_db();
    save_settings(&conn, &settings)?;
    Ok(Json(json!({"settings": settings})))
}

pub async fn player_detail(
    State(state): State<AppState>,
    Path(player_id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> ApiResult {
    let conn = state.lock_db();
    let player = ensure_player(&conn, player_id)?;
    let settings = load_settings(&conn)?;
    let now = db::now_secs();
    let account = load_account(&conn, player_id)?;
    let txns = load_txns(&conn, player_id)?;
    drop(conn);
    let mut view = account_view_from(&player, &account, &txns, &settings, now);
    if query.contains_key("tz_offset_minutes") || query.contains_key("time_zone") {
        view["statement"] = json!(credit::statement(
            &player.name,
            &txns,
            &settings,
            statement_zone(&query)?
        ));
    }
    // Running balance per transaction, newest first for display.
    let mut running = 0i64;
    let mut rows: Vec<Value> = Vec::new();
    // load_txns already orders by effective time and insertion ID.
    for txn in &txns {
        running = running.saturating_add(txn.amount_cents);
        let mut row = json!(txn);
        row["balance_after_cents"] = json!(running);
        row["label"] = json!(credit::kind_label(&txn.kind));
        rows.push(row);
    }
    rows.reverse();
    view["transactions"] = json!(rows);
    view["settings"] = json!(settings);
    Ok(Json(view))
}

pub async fn update_account(
    State(state): State<AppState>,
    Path(player_id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let conn = state.lock_db();
    ensure_player(&conn, player_id)?;
    let current = load_account(&conn, player_id)?;
    let limit = match body.get("credit_limit_cents") {
        None => current.credit_limit_cents,
        Some(Value::Null) => None,
        Some(v) => {
            let limit = v
                .as_i64()
                .filter(|l| (0..=limits::MAX_AMOUNT_CENTS).contains(l))
                .ok_or_else(|| bad("Credit limit must be a non-negative amount or null"))?;
            Some(limit)
        }
    };
    save_account(&conn, player_id, limit)?;
    let player = ensure_player(&conn, player_id)?;
    let settings = load_settings(&conn)?;
    Ok(Json(account_view(
        &conn,
        &player,
        &settings,
        db::now_secs(),
    )?))
}

/// Record a deposit / withdrawal / borrow / repayment / adjustment.
/// Amount is a positive magnitude, except adjustments which are
/// signed. Borrows over the credit limit return 409 with warnings unless confirmed; in "block"
/// mode an over-limit borrow is refused outright.
pub async fn create_transaction(
    State(state): State<AppState>,
    Path(player_id): Path<i64>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let mut conn = state.lock_db();
    ensure_player(&conn, player_id)?;
    let settings = load_settings(&conn)?;
    let receipt = Receipt::lookup(&conn, "credit", player_id, &body)?;
    if let Some(id) = receipt.as_ref().and_then(|r| r.existing) {
        let player = ensure_player(&conn, player_id)?;
        let mut view = account_view(&conn, &player, &settings, db::now_secs())?;
        view["transaction_id"] = json!(id);
        return Ok(Json(view).into_response());
    }
    let kind = body["kind"]
        .as_str()
        .filter(|k| credit::KINDS.contains(k) && *k != "interest")
        .ok_or_else(|| bad("Kind must be deposit, withdrawal, borrow, repayment or adjustment"))?
        .to_string();
    let amount = body["amount_cents"]
        .as_i64()
        .ok_or_else(|| bad("Enter an amount"))?;
    // Range comparison, not abs(): i64::MIN.abs() panics in debug
    // and wraps past the cap in release.
    if amount == 0 || !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS).contains(&amount) {
        return Err(bad("Amount is out of range"));
    }
    let delta = match kind.as_str() {
        "deposit" | "repayment" => {
            if amount < 0 {
                return Err(bad("Amount must be positive"));
            }
            amount
        }
        "withdrawal" | "borrow" => {
            if amount < 0 {
                return Err(bad("Amount must be positive"));
            }
            -amount
        }
        _ => amount, // adjustment: signed
    };
    let note = body["note"].as_str().unwrap_or("").trim().to_string();
    check_len(&note, limits::MAX_NOTES_CHARS, "Note")?;
    let now = db::now_secs();
    let created_at = match body.get("created_at") {
        None | Some(Value::Null) => now,
        Some(v) => v
            .as_i64()
            .filter(|t| limits::timestamp_ok(*t))
            .ok_or_else(|| bad("Invalid transaction time"))?,
    };
    // Future-dated entries rewrite ageing (a deposit dated next
    // year "pays" today's debt). Allow small clock skew only.
    if created_at > now + 300 {
        return Err(bad("Transaction time is in the future; check the date"));
    }
    let tournament_id = match body.get("tournament_id") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let id = v.as_i64().ok_or_else(|| bad("Invalid tournament"))?;
            if db::get_tournament(&conn, id).map_err(internal)?.is_none() {
                return Err(not_found("Tournament not found"));
            }
            Some(id)
        }
    };

    let txns = load_txns(&conn, player_id)?;
    let balance = credit::balance(&txns);
    if delta < 0 {
        let balance_then = txns
            .iter()
            .filter(|t| t.created_at <= created_at)
            .fold(0i64, |sum, t| sum.saturating_add(t.amount_cents));
        let mut baseline = balance_then;
        for row in txns.iter().filter(|t| t.created_at > created_at) {
            baseline = baseline.saturating_add(row.amount_cents);
            if row.kind == "withdrawal"
                && baseline.saturating_add(delta) < 0
                && super::settle::recording_for_txn(&conn, row.id)?.is_none()
            {
                return Err(bad("This would leave a later withdrawal unfunded"));
            }
        }
        if kind == "withdrawal"
            && (amount > balance_then.max(0) || balance.saturating_add(delta) < 0)
        {
            return Err(bad(
                "Withdrawal exceeds the player's deposit; record the rest as a borrow",
            ));
        }
    }
    // Policy warnings for new borrowing. A negative adjustment
    // creates debt exactly like a borrow, so the credit limit
    // applies to it too ("block" mode must mean block).
    let mut warnings = Vec::new();
    if kind == "borrow" || (kind == "adjustment" && delta < 0) {
        let account = load_account(&conn, player_id)?;
        let limit = account
            .credit_limit_cents
            .or(settings.default_credit_limit_cents);
        if let Some(limit) = limit {
            let new_debt = balance.saturating_add(delta).saturating_neg().max(0);
            if new_debt > limit {
                let msg = format!(
                    "This entry takes the debt to {} cents, over the {} cent credit limit.",
                    new_debt, limit
                );
                if settings.credit_limit_mode == "block" {
                    return Err(bad(msg));
                }
                warnings.push(msg);
            }
        }
    }
    // Backdating to before the last interest posting rewrites the
    // ageing that posting relied on. Accrual now handles the new
    // lot correctly, but make the host confirm it is intended.
    let last_interest_at = txns
        .iter()
        .filter(|t| t.kind == "interest")
        .map(|t| {
            t.interest_through_at
                .unwrap_or(t.created_at)
                .max(t.created_at)
        })
        .max();
    if let Some(posted_at) = last_interest_at {
        if created_at < posted_at {
            warnings.push(
                "This entry is dated before the last interest posting; \
                 it will change debt ageing and future interest."
                    .into(),
            );
        }
    }
    if !warnings.is_empty() && body["confirm"].as_bool() != Some(true) {
        return Ok(warning_response(warnings));
    }

    let tx = conn.transaction()?;
    let id = insert_txn(
        &tx,
        player_id,
        &CreditTxn {
            id: 0,
            kind: kind.clone(),
            amount_cents: delta,
            note,
            tournament_id,
            reverses_id: None,
            interest_through_at: None,
            created_at,
            recorded_at: now,
        },
    )?;
    if let Some(r) = receipt {
        r.save(&tx, id)?;
    }
    tx.commit()?;
    let player = ensure_player(&conn, player_id)?;
    let mut view = account_view(&conn, &player, &settings, now)?;
    view["transaction_id"] = json!(id);
    if kind == "borrow" && settings.same_night_reminder {
        view["reminder"] = json!(
            "Remind the player to repay borrowed funds the same night at cash-out if they can."
        );
    }
    Ok(Json(view).into_response())
}

/// Void a transaction with an offsetting adjustment entry. The
/// original row stays; the ledger keeps the full story.
pub async fn void_transaction(
    State(state): State<AppState>,
    Path((player_id, txn_id)): Path<(i64, i64)>,
    Json(body): Json<Value>,
) -> Result<Response, ApiError> {
    let mut conn = state.lock_db();
    ensure_player(&conn, player_id)?;
    let txns = load_txns(&conn, player_id)?;
    let original = txns
        .iter()
        .find(|t| t.id == txn_id)
        .ok_or_else(|| not_found("Transaction not found"))?;
    if original.reverses_id.is_some() {
        return Err(conflict(
            "A void cannot be voided. Record a new transaction instead.",
        ));
    }
    if txns.iter().any(|t| t.reverses_id == Some(txn_id)) {
        return Err(conflict("That transaction has already been voided"));
    }
    let note = body["note"].as_str().unwrap_or("").trim().to_string();
    check_len(&note, limits::MAX_NOTES_CHARS, "Note")?;
    let now = db::now_secs();
    let tx = conn.transaction()?;
    let recording = super::settle::recording_for_txn(&tx, txn_id)?;
    let mut warnings = Vec::new();
    // Only the repayment side of a settlement can lose credit.
    let debited = recording.as_ref().map_or(player_id, |r| r.from_player_id);
    let before = if debited == player_id {
        credit::balance(&txns)
    } else {
        credit::balance(&load_txns(&tx, debited)?)
    };
    let id = if let Some(row) = &recording {
        warnings.push(
            "This reverses both sides of a settlement and removes its credit recording.".to_owned(),
        );
        super::settle::void_recording(&tx, row, body["keep_paid"].as_bool().unwrap_or(false), now)?;
        tx.query_row(
            "SELECT id FROM credit_transactions WHERE reverses_id=?1",
            [txn_id],
            |r| r.get::<_, i64>(0),
        )?
    } else {
        insert_txn(
            &tx,
            player_id,
            &CreditTxn {
                id: 0,
                kind: "adjustment".into(),
                amount_cents: original
                    .amount_cents
                    .checked_neg()
                    .ok_or_else(|| bad("That transaction amount cannot be voided"))?,
                note: if note.is_empty() {
                    format!("Void of transaction #{txn_id}")
                } else {
                    note
                },
                tournament_id: original.tournament_id,
                reverses_id: Some(txn_id),
                interest_through_at: None,
                created_at: now,
                recorded_at: now,
            },
        )?
    };
    // Preview the exact corrections in this transaction. An unconfirmed
    // warning rolls back both ledger adjustments and checklist changes.
    let settings = load_settings(&tx)?;
    if let Some(limit) = load_account(&tx, debited)?
        .credit_limit_cents
        .or(settings.default_credit_limit_cents)
    {
        let balance = credit::balance(&load_txns(&tx, debited)?);
        if balance < before && balance.saturating_neg() > limit {
            let name = ensure_player(&tx, debited)?.name;
            warnings.push(format!("{name} will have a balance of {balance} cents, beyond the {limit} cent credit limit. Confirm only to correct the ledger."));
        }
    }
    if !warnings.is_empty() && body["confirm"].as_bool() != Some(true) {
        return Ok((
            StatusCode::CONFLICT,
            Json(json!({"error": warnings.join(" "), "warnings":warnings,
            "requires_confirmation":true,"settlement":recording.is_some()})),
        )
            .into_response());
    }
    tx.commit()?;
    let player = ensure_player(&conn, player_id)?;
    let mut view = account_view(&conn, &player, &settings, now)?;
    view["transaction_id"] = json!(id);
    Ok(Json(view).into_response())
}

/// Post accrued interest (per settings) as an interest transaction.
pub async fn post_interest(State(state): State<AppState>, Path(player_id): Path<i64>) -> ApiResult {
    let mut conn = state.lock_db();
    ensure_player(&conn, player_id)?;
    let settings = load_settings(&conn)?;
    let now = db::now_secs();
    let txns = load_txns(&conn, player_id)?;
    let accrued = credit::accrued_interest_cents(&txns, &settings, now);
    if accrued <= 0 {
        return Err(bad(
            "No interest has accrued (check the rate and grace period in settings)",
        ));
    }
    let tx = conn.transaction()?;
    let id = insert_txn(
        &tx,
        player_id,
        &CreditTxn {
            id: 0,
            kind: "interest".into(),
            amount_cents: -accrued,
            note: format!(
                "Interest at {}% per year after {} days",
                settings.interest_rate_bps as f64 / 100.0,
                settings.grace_days
            ),
            tournament_id: None,
            reverses_id: None,
            interest_through_at: Some(now),
            created_at: now,
            recorded_at: now,
        },
    )?;
    tx.commit()?;
    let player = ensure_player(&conn, player_id)?;
    let mut view = account_view(&conn, &player, &settings, now)?;
    view["transaction_id"] = json!(id);
    view["posted_interest_cents"] = json!(accrued);
    Ok(Json(view))
}

fn parse_zone(name: Option<&str>, offset: i64) -> Result<credit::StatementZone, ApiError> {
    if let Some(name) = name.filter(|s| !s.is_empty()) {
        return jiff::tz::TimeZone::get(name)
            .map(credit::StatementZone::Named)
            .map_err(|_| bad("Unknown time zone"));
    }
    if !(-840..=840).contains(&offset) {
        return Err(bad("Invalid timezone offset"));
    }
    Ok(credit::StatementZone::Fixed(offset))
}

fn statement_zone(query: &HashMap<String, String>) -> Result<credit::StatementZone, ApiError> {
    let offset = query
        .get("tz_offset_minutes")
        .map(|s| s.parse())
        .transpose()
        .map_err(|_| bad("Invalid timezone offset"))?
        .unwrap_or(0);
    parse_zone(query.get("time_zone").map(String::as_str), offset)
}

fn statement_filename(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let clean = clean.trim();
    format!("{}.txt", if clean.is_empty() { "player" } else { clean })
}

/// `Content-Disposition` value for a download filename. ASCII
/// names keep the plain form; non-ASCII names (e.g. "José Ñoño")
/// get an ASCII fallback plus an RFC 5987 `filename*` carrying
/// the real name — a raw non-ASCII header value is invalid and
/// used to 500 the download.
fn content_disposition(filename: &str) -> String {
    if filename.is_ascii() {
        return format!("attachment; filename=\"{filename}\"");
    }
    let fallback: String = filename
        .chars()
        .map(|c| if c.is_ascii() { c } else { '_' })
        .collect();
    let mut encoded = String::new();
    for byte in filename.bytes() {
        // RFC 5987 attr-char set.
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'!' | b'#' | b'$' | b'&' | b'+' | b'-' | b'.' | b'^' | b'_' | b'`' | b'|' | b'~'
            )
        {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    format!("attachment; filename=\"{fallback}\"; filename*=UTF-8''{encoded}")
}

fn text_download(filename: &str, body: String) -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                "text/plain; charset=utf-8".to_string(),
            ),
            (header::CONTENT_DISPOSITION, content_disposition(filename)),
            (header::CACHE_CONTROL, "no-store".to_string()),
        ],
        body,
    )
        .into_response()
}

pub async fn statement(
    State(state): State<AppState>,
    Path(player_id): Path<i64>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let player = ensure_player(&conn, player_id)?;
    let settings = load_settings(&conn)?;
    let txns = load_txns(&conn, player_id)?;
    let body = credit::statement(&player.name, &txns, &settings, statement_zone(&query)?);
    Ok(text_download(&statement_filename(&player.name), body))
}

/// All statements in one combined .txt, each headed by the filename
/// it would download as on its own. Players who are square with no
/// history are skipped unless `?all=1`.
pub async fn statements_all(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let settings = load_settings(&conn)?;
    let zone = statement_zone(&query)?;
    let include_all = query.get("all").map(|v| v == "1").unwrap_or(false);
    let mut all_txns = load_all_txns(&conn)?;
    let mut out = String::new();
    for player in db::list_players(&conn, true).map_err(internal)? {
        let txns = all_txns.remove(&player.id).unwrap_or_default();
        if !include_all && txns.is_empty() {
            continue;
        }
        out += &format!("===== {} =====\n\n", statement_filename(&player.name));
        out += &credit::statement(&player.name, &txns, &settings, zone.clone());
        out += "\n\n";
    }
    if out.is_empty() {
        out = "No credit statements yet.\n".into();
    }
    Ok(text_download("credit-statements.txt", out))
}

/// Import an existing statement .txt to seed a player's ledger.
/// All-or-nothing, and only into an account with no transactions yet
/// so an existing book can never be silently doubled.
pub async fn import_statement(
    State(state): State<AppState>,
    Path(player_id): Path<i64>,
    Json(body): Json<Value>,
) -> ApiResult {
    let mut conn = state.lock_db();
    ensure_player(&conn, player_id)?;
    if conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM credit_transactions WHERE player_id=?1)",
        [player_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Err(conflict(
            "This player already has credit transactions; statement import only seeds an empty account",
        ));
    }
    let text = body["text"]
        .as_str()
        .ok_or_else(|| bad("Paste or upload the statement text"))?;
    let offset = body["tz_offset_minutes"].as_i64().unwrap_or(0);
    if !(-14 * 60..=14 * 60).contains(&offset) {
        return Err(bad("Invalid timezone offset"));
    }
    let zone = parse_zone(body["time_zone"].as_str(), offset)?;
    let parsed = credit::parse_statement(text, zone).map_err(bad)?;
    let now = db::now_secs();
    if parsed.txns.iter().any(|t| t.created_at > now + 300) {
        return Err(bad("Statement includes a future transaction"));
    }
    let tx = conn.transaction()?;
    for txn in &parsed.txns {
        let mut txn = txn.clone();
        txn.recorded_at = now;
        insert_txn(&tx, player_id, &txn)?;
    }
    tx.commit()?;
    let player = ensure_player(&conn, player_id)?;
    let settings = load_settings(&conn)?;
    let mut view = account_view(&conn, &player, &settings, now)?;
    view["imported_transactions"] = json!(parsed.txns.len());
    Ok(Json(view))
}

/// Entered players' credit status for the tournament control room.
/// Display + quick actions only: credit entries never touch the
/// tournament prize/bounty pools.
pub async fn tournament_credit(
    State(state): State<AppState>,
    Path(tournament_id): Path<i64>,
) -> ApiResult {
    let conn = state.lock_db();
    if db::get_tournament(&conn, tournament_id)
        .map_err(internal)?
        .is_none()
    {
        return Err(not_found("Tournament not found"));
    }
    let settings = load_settings(&conn)?;
    let now = db::now_secs();
    let mut stmt=conn.prepare(&format!("SELECT {} FROM players WHERE id IN (SELECT player_id FROM results WHERE tournament_id=?1) ORDER BY name", db::PLAYER_COLS))?;
    let players = stmt
        .query_map([tournament_id], db::player_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    let txns = roster_txns(&conn, Some(tournament_id))?;
    let limits = roster_accounts(&conn, Some(tournament_id))?;
    drop(conn);
    let accounts: Vec<_> = players
        .iter()
        .map(|p| {
            account_view_from(
                p,
                &limits.get(&p.id).cloned().unwrap_or_default(),
                txns.get(&p.id).map(Vec::as_slice).unwrap_or_default(),
                &settings,
                now,
            )
        })
        .collect();
    Ok(Json(json!({"accounts": accounts, "settings": settings})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition_handles_non_ascii_names() {
        assert_eq!(
            content_disposition("Dan.txt"),
            "attachment; filename=\"Dan.txt\""
        );
        let header = content_disposition(&statement_filename("José Ñoño"));
        assert!(header.is_ascii(), "{header}");
        assert!(header.contains("filename=\"Jos_ _o_o.txt\""), "{header}");
        assert!(
            header.contains("filename*=UTF-8''Jos%C3%A9%20%C3%91o%C3%B1o.txt"),
            "{header}"
        );
    }
}
