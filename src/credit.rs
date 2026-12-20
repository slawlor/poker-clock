//! Host credit ledger: pure ledger math, debt ageing, interest,
//! plain-text statements and statement import parsing.
//!
//! Sign convention: a positive balance is money the host holds on
//! deposit for the player; a negative balance is money the player
//! owes the host. Every transaction stores a signed delta in cents,
//! so the balance is always the sum of the ledger.

use crate::limits;
use serde::{Deserialize, Serialize};

pub const KINDS: [&str; 6] = [
    "deposit",
    "withdrawal",
    "borrow",
    "repayment",
    "interest",
    "adjustment",
];

pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        "deposit" => "Deposited",
        "withdrawal" => "Withdrew",
        "borrow" => "Borrowed",
        "repayment" => "Paid Back",
        "interest" => "Interest",
        _ => "Adjustment",
    }
}

fn kind_from_label(label: &str) -> Option<&'static str> {
    match label.trim().to_ascii_lowercase().as_str() {
        "deposited" | "deposit" => Some("deposit"),
        "withdrew" | "withdrawal" | "withdrawn" => Some("withdrawal"),
        "borrowed" | "borrow" => Some("borrow"),
        "paid back" | "repayment" | "repaid" | "paid" => Some("repayment"),
        "interest" => Some("interest"),
        "adjustment" | "opening balance" => Some("adjustment"),
        _ => None,
    }
}

/// Configurable host credit policies. Stored as one row; also travels
/// in all-data exports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CreditSettings {
    /// Name used in statements ("owed to <host>").
    pub host_name: String,
    pub currency_symbol: String,
    /// Recent transactions shown on a statement.
    pub statement_recent_count: i64,
    /// Days a debt may sit unpaid before it is overdue / interest runs.
    pub grace_days: i64,
    /// Annual interest rate in basis points (100 = 1%/year). 0 = off.
    pub interest_rate_bps: i64,
    /// Cash buy-ins a player should pay before borrowing (warning only).
    pub cash_buyins_required: i64,
    /// Remind borrowers to repay the same night at cash-out.
    pub same_night_reminder: bool,
    /// Host-wide default credit limit (maximum debt) in cents;
    /// `None` = no host-wide limit. Per-player limits override it.
    pub default_credit_limit_cents: Option<i64>,
    /// "warn" (confirm to proceed) or "block" over-limit borrows.
    pub credit_limit_mode: String,
    /// Included in statements when money is owed. Supports the
    /// placeholders {host}, {player} and {amount}.
    pub payment_instructions: String,
}

impl Default for CreditSettings {
    fn default() -> Self {
        Self {
            host_name: "Host".into(),
            currency_symbol: "$".into(),
            statement_recent_count: 17,
            grace_days: 21,
            interest_rate_bps: 0,
            cash_buyins_required: 1,
            same_night_reminder: true,
            default_credit_limit_cents: None,
            credit_limit_mode: "warn".into(),
            payment_instructions: "Please arrange payment with {host}.".into(),
        }
    }
}

impl CreditSettings {
    pub fn validate(&self) -> Result<(), String> {
        if self.host_name.trim().is_empty()
            || !limits::str_ok(&self.host_name, limits::MAX_NAME_CHARS)
        {
            return Err("Host name is required (max 200 characters)".into());
        }
        if self.currency_symbol.trim().is_empty() || !limits::str_ok(&self.currency_symbol, 8) {
            return Err("Currency symbol is required (max 8 characters)".into());
        }
        if !(1..=200).contains(&self.statement_recent_count) {
            return Err("Statement transactions must be between 1 and 200".into());
        }
        if !(0..=3650).contains(&self.grace_days) {
            return Err("Grace period must be between 0 and 3650 days".into());
        }
        if !(0..=100_000).contains(&self.interest_rate_bps) {
            return Err("Interest rate must be between 0% and 1000% per year".into());
        }
        if !(0..=1000).contains(&self.cash_buyins_required) {
            return Err("Cash buy-ins required must be between 0 and 1000".into());
        }
        if let Some(limit) = self.default_credit_limit_cents {
            if !(0..=limits::MAX_AMOUNT_CENTS).contains(&limit) {
                return Err("Default credit limit is out of range".into());
            }
        }
        if !matches!(self.credit_limit_mode.as_str(), "warn" | "block") {
            return Err("Credit limit mode must be \"warn\" or \"block\"".into());
        }
        if !limits::str_ok(&self.payment_instructions, limits::MAX_NOTES_CHARS) {
            return Err("Payment instructions are too long".into());
        }
        Ok(())
    }
}

/// One ledger entry. `amount_cents` is the signed balance delta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreditTxn {
    #[serde(default)]
    pub id: i64,
    pub kind: String,
    pub amount_cents: i64,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub tournament_id: Option<i64>,
    #[serde(default)]
    pub reverses_id: Option<i64>,
    /// For interest postings: interest was charged through this time,
    /// so a later preview never charges the same days twice.
    #[serde(default)]
    pub interest_through_at: Option<i64>,
    pub created_at: i64,
    #[serde(default)]
    pub recorded_at: i64,
}

pub fn balance(txns: &[CreditTxn]) -> i64 {
    txns.iter().map(|t| t.amount_cents).sum()
}

/// Chronological order: effective time, then insertion order.
pub fn chronological(txns: &mut [CreditTxn]) {
    txns.sort_by_key(|t| (t.created_at, t.id));
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ageing {
    /// Unpaid principal lots, oldest first: (borrowed_at, cents).
    pub lots: Vec<(i64, i64)>,
    /// Unpaid posted interest, in cents.
    pub interest_owed_cents: i64,
    pub oldest_debt_at: Option<i64>,
}

impl Ageing {
    pub fn principal_owed_cents(&self) -> i64 {
        self.lots.iter().map(|(_, c)| c).sum()
    }
}

/// FIFO ageing. Positive deltas pay posted interest first, then the
/// oldest principal lots, then become deposit. Negative deltas spend
/// any deposit first; the remainder is a new principal lot (interest
/// postings are tracked separately so interest never bears interest).
pub fn ageing(txns: &[CreditTxn]) -> Ageing {
    let mut sorted: Vec<CreditTxn> = txns.to_vec();
    chronological(&mut sorted);
    let mut deposit: i64 = 0;
    let mut out = Ageing::default();
    for txn in &sorted {
        if txn.amount_cents >= 0 {
            let mut left = txn.amount_cents;
            let pay_interest = left.min(out.interest_owed_cents);
            out.interest_owed_cents -= pay_interest;
            left -= pay_interest;
            while left > 0 && !out.lots.is_empty() {
                let pay = left.min(out.lots[0].1);
                out.lots[0].1 -= pay;
                left -= pay;
                if out.lots[0].1 == 0 {
                    out.lots.remove(0);
                }
            }
            deposit += left;
        } else if txn.kind == "interest" {
            out.interest_owed_cents += -txn.amount_cents;
        } else {
            let mut owed = -txn.amount_cents;
            let spend = owed.min(deposit);
            deposit -= spend;
            owed -= spend;
            if owed > 0 {
                out.lots.push((txn.created_at, owed));
            }
        }
    }
    out.oldest_debt_at = out.lots.first().map(|(at, _)| *at);
    out
}

pub fn days_owing(ageing: &Ageing, now: i64) -> Option<i64> {
    ageing.oldest_debt_at.map(|at| ((now - at).max(0)) / 86_400)
}

/// Simple interest on unpaid principal, accruing only for whole days
/// beyond the grace period and only since the last interest posting.
/// Exact integer-cent math, rounded half-up per lot.
pub fn accrued_interest_cents(txns: &[CreditTxn], settings: &CreditSettings, now: i64) -> i64 {
    if settings.interest_rate_bps <= 0 {
        return 0;
    }
    let last_through = txns
        .iter()
        .filter(|t| t.kind == "interest")
        .filter_map(|t| t.interest_through_at)
        .max()
        .unwrap_or(0);
    let grace_secs = settings.grace_days.saturating_mul(86_400);
    let mut total: i128 = 0;
    for (at, principal) in ageing(txns).lots {
        let start = (at + grace_secs).max(last_through);
        let days = (now - start).max(0) / 86_400;
        if days == 0 || principal <= 0 {
            continue;
        }
        // principal * bps/10000 * days/365, rounded half-up.
        let numerator = principal as i128 * settings.interest_rate_bps as i128 * days as i128;
        let denominator: i128 = 10_000 * 365;
        total += (numerator + denominator / 2) / denominator;
    }
    total.clamp(0, limits::MAX_AMOUNT_CENTS as i128) as i64
}

// ---------------------------------------------------------------------------
// Dates (no timezone database: callers pass minutes east of UTC)
// ---------------------------------------------------------------------------

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn format_datetime(epoch: i64, tz_offset_minutes: i64) -> String {
    let local = epoch + tz_offset_minutes * 60;
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let (y, m, d) = civil_from_days(days);
    let (h24, min) = (secs / 3600, (secs % 3600) / 60);
    let (h12, ampm) = match h24 {
        0 => (12, "AM"),
        1..=11 => (h24, "AM"),
        12 => (12, "PM"),
        _ => (h24 - 12, "PM"),
    };
    format!("{y:04}-{m:02}-{d:02} {h12:02}:{min:02} {ampm}")
}

fn parse_datetime(s: &str, tz_offset_minutes: i64) -> Option<i64> {
    // "2026-10-28 02:24 AM"
    let b = s.as_bytes();
    if b.len() != 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b' ' || b[13] != b':' {
        return None;
    }
    let num = |a: usize, b2: usize| s[a..b2].parse::<i64>().ok();
    let (y, mo, d) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (mut h, min) = (num(11, 13)?, num(14, 16)?);
    match &s[17..19] {
        "AM" => {
            if h == 12 {
                h = 0;
            }
        }
        "PM" => {
            if h != 12 {
                h += 12;
            }
        }
        _ => return None,
    }
    if !(1970..=2100).contains(&y)
        || !(1..=12).contains(&mo)
        || !(1..=31).contains(&d)
        || h > 23
        || min > 59
    {
        return None;
    }
    // Reject impossible dates (Feb 30) by round-tripping.
    let days = days_from_civil(y, mo, d);
    if civil_from_days(days) != (y, mo, d) {
        return None;
    }
    Some(days * 86_400 + h * 3600 + min * 60 - tz_offset_minutes * 60)
}

// ---------------------------------------------------------------------------
// Statement rendering
// ---------------------------------------------------------------------------

fn grouped(cents_abs: i64) -> String {
    let dollars = cents_abs / 100;
    let rem = cents_abs % 100;
    let digits = dollars.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    format!("{out}.{rem:02}")
}

/// "$   840.00" / "-$   500.00", amount right-aligned in `width`.
fn money_col(cents: i64, symbol: &str, width: usize) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    format!(
        "{sign}{symbol} {:>width$}",
        grouped(cents.abs()),
        width = width
    )
}

fn percent_text(bps: i64) -> String {
    let whole = bps / 100;
    let frac = bps % 100;
    if frac == 0 {
        format!("{whole}")
    } else if frac % 10 == 0 {
        format!("{whole}.{}", frac / 10)
    } else {
        format!("{whole}.{frac:02}")
    }
}

/// Render the plain-text statement / payment notice for one player.
pub fn statement(
    player_name: &str,
    txns: &[CreditTxn],
    settings: &CreditSettings,
    tz_offset_minutes: i64,
) -> String {
    let mut sorted: Vec<CreditTxn> = txns.to_vec();
    chronological(&mut sorted);
    let total = balance(&sorted);
    let sym = &settings.currency_symbol;
    let mut out = String::new();
    if total < 0 {
        out += &format!(
            "CURRENT BALANCE: {} owed to {}\n",
            money_col(-total, sym, 8),
            settings.host_name
        );
    } else if total > 0 {
        out += &format!(
            "CURRENT BALANCE: {} {} owes you\n",
            money_col(total, sym, 8),
            settings.host_name
        );
    } else {
        out += "CURRENT BALANCE: We are all square\n";
    }
    out += "\n\nRecent Transactions:\n\n";
    out += &format!(
        "{:<21}   {:<15}    {:>11}   {:>11}        {:>14}\n",
        "DATE/TIME", "DESCRIPTION", "WITHDRAWLS", "DEPOSITS", "BALANCE"
    );
    out += &format!(
        "{:<21}   {:<15}    {:>11}   {:>11}        {:>14}\n",
        "-".repeat(21),
        "-".repeat(15),
        "-".repeat(11),
        "-".repeat(11),
        "-".repeat(14)
    );
    // Running balances in chronological order, then newest first.
    let mut running = 0i64;
    let mut rows: Vec<(&CreditTxn, i64)> = Vec::new();
    for txn in &sorted {
        running += txn.amount_cents;
        rows.push((txn, running));
    }
    let recent = (settings.statement_recent_count.max(0) as usize).min(rows.len());
    let prior = if recent < rows.len() {
        rows[rows.len() - recent - 1].1
    } else {
        0
    };
    for (txn, bal) in rows.iter().rev().take(recent) {
        let (withdrawals, deposits) = if txn.amount_cents < 0 {
            (money_col(txn.amount_cents, sym, 8), String::new())
        } else {
            (String::new(), money_col(txn.amount_cents, sym, 8))
        };
        out += &format!(
            "{:<21}   {:<15}    {:>11}   {:>11}        {:>14}\n",
            format_datetime(txn.created_at, tz_offset_minutes),
            kind_label(&txn.kind),
            withdrawals,
            deposits,
            money_col(*bal, sym, 9)
        );
    }
    out += &format!(
        "{:<21}   {:<15}    {:>11}   {:>11}        {:>14}\n",
        "",
        "Prior Balance",
        "",
        "",
        money_col(prior, sym, 9)
    );
    if total < 0 {
        out += "\n";
        let instructions = settings
            .payment_instructions
            .replace("{host}", &settings.host_name)
            .replace("{player}", player_name)
            .replace("{amount}", money_col(-total, sym, 0).trim());
        if !instructions.trim().is_empty() {
            out += instructions.trim_end();
            out += "\n";
        }
        if settings.same_night_reminder {
            out += "Please repay borrowed funds the same night at cash-out when you can.\n";
        }
        if settings.interest_rate_bps > 0 {
            out += &format!(
                "Interest of {}% per year applies to balances unpaid after {} days.\n",
                percent_text(settings.interest_rate_bps),
                settings.grace_days
            );
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Statement import parsing
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedStatement {
    /// Transactions oldest first, ready to insert.
    pub txns: Vec<CreditTxn>,
    pub final_balance_cents: i64,
}

/// Find every money amount in a line: optional '-', currency symbol
/// (any non-digit run up to the number), grouped digits with cents.
/// Returns (byte index where the amount starts, signed cents).
fn amounts_in(line: &str) -> Vec<(usize, i64)> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b'$') || line[i..].starts_with(['€', '£', '¥', '₹']) {
            // Number after optional spaces.
            let mut j = i + line[i..].chars().next().map_or(1, |c| c.len_utf8());
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            let start = j;
            while j < bytes.len()
                && (bytes[j].is_ascii_digit() || bytes[j] == b',' || bytes[j] == b'.')
            {
                j += 1;
            }
            if j > start {
                if let Some(cents) = parse_amount(&line[start..j]) {
                    let negative = i > 0 && bytes[i - 1] == b'-';
                    let at = if negative { i - 1 } else { i };
                    out.push((at, if negative { -cents } else { cents }));
                }
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out
}

fn parse_amount(s: &str) -> Option<i64> {
    let clean: String = s.chars().filter(|c| *c != ',').collect();
    let (dollars, cents) = match clean.split_once('.') {
        Some((d, c)) => {
            if c.len() != 2 || !c.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (d, c)
        }
        None => (clean.as_str(), "00"),
    };
    if dollars.is_empty() || !dollars.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = dollars.parse::<i64>().ok()?.checked_mul(100)? + cents.parse::<i64>().ok()?;
    (value <= limits::MAX_AMOUNT_CENTS).then_some(value)
}

/// Parse a statement in the format [`statement`] produces (the format
/// hosts already email around). Validates every running balance and
/// the current-balance line; any mismatch is an error and nothing is
/// imported. A non-zero prior balance becomes an opening adjustment.
pub fn parse_statement(text: &str, tz_offset_minutes: i64) -> Result<ParsedStatement, String> {
    if text.chars().count() > 1_000_000 {
        return Err("Statement file is too large".into());
    }
    let mut declared: Option<i64> = None;
    // (created_at, kind, delta, balance_after) newest first, as written.
    let mut rows: Vec<(i64, &'static str, i64, i64)> = Vec::new();
    let mut prior: Option<i64> = None;
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim_end();
        let at = |msg: &str| format!("Line {}: {msg}", lineno + 1);
        if let Some(rest) = line.strip_prefix("CURRENT BALANCE:") {
            let lower = rest.to_ascii_lowercase();
            declared = Some(if lower.contains("square") {
                0
            } else {
                let amounts = amounts_in(rest);
                if amounts.len() != 1 {
                    return Err(at("cannot read the current balance amount"));
                }
                let cents = amounts[0].1.abs();
                if lower.contains("owed to") {
                    -cents
                } else if lower.contains("owes you") {
                    cents
                } else {
                    return Err(at(
                        "current balance must say \"owed to\", \"owes you\" or \"all square\"",
                    ));
                }
            });
            continue;
        }
        if line.contains("Prior Balance") {
            let amounts = amounts_in(line);
            if amounts.len() != 1 {
                return Err(at("cannot read the prior balance amount"));
            }
            prior = Some(amounts[0].1);
            continue;
        }
        // Transaction rows start with a date.
        if line.len() < 19
            || parse_datetime(&line[..19.min(line.len())], tz_offset_minutes).is_none()
        {
            continue;
        }
        let created_at = parse_datetime(&line[..19], tz_offset_minutes).unwrap();
        let amounts = amounts_in(line);
        if amounts.len() != 2 {
            return Err(at("expected a transaction amount and a running balance"));
        }
        let description = line[19..amounts[0].0].trim();
        let kind = kind_from_label(description)
            .ok_or_else(|| at(&format!("unknown description \"{description}\"")))?;
        let delta = amounts[0].1;
        if delta == 0 {
            return Err(at("transaction amount is zero"));
        }
        // Sign must agree with the description's direction, except
        // adjustments which may go either way.
        let expect_negative = matches!(kind, "withdrawal" | "borrow" | "interest");
        if kind != "adjustment" && (delta < 0) != expect_negative {
            return Err(at("amount sign does not match the description"));
        }
        rows.push((created_at, kind, delta, amounts[1].1));
        if rows.len() > limits::MAX_CREDIT_IMPORT_ROWS {
            return Err("Statement has too many transactions".into());
        }
    }
    let declared = declared.ok_or("No CURRENT BALANCE line found")?;
    rows.reverse(); // oldest first
    let derived_prior = match rows.first() {
        Some((_, _, delta, bal)) => bal - delta,
        None => declared,
    };
    if let Some(prior) = prior {
        if prior != derived_prior {
            return Err(format!(
                "Prior balance ({prior} cents) does not match the transactions ({derived_prior} cents)"
            ));
        }
    }
    let mut running = derived_prior;
    let mut txns = Vec::new();
    if derived_prior != 0 {
        let at = rows.first().map(|r| r.0 - 1).unwrap_or(0);
        txns.push(CreditTxn {
            id: 0,
            kind: "adjustment".into(),
            amount_cents: derived_prior,
            note: "Opening balance (imported statement)".into(),
            tournament_id: None,
            reverses_id: None,
            interest_through_at: None,
            created_at: at,
            recorded_at: 0,
        });
    }
    for (created_at, kind, delta, bal) in rows {
        running += delta;
        if running != bal {
            return Err(format!(
                "Running balance mismatch at {}: statement says {bal} cents, transactions add up to {running} cents",
                format_datetime(created_at, tz_offset_minutes)
            ));
        }
        txns.push(CreditTxn {
            id: 0,
            kind: kind.into(),
            amount_cents: delta,
            note: "Imported statement".into(),
            tournament_id: None,
            reverses_id: None,
            interest_through_at: None,
            created_at,
            recorded_at: 0,
        });
    }
    if running != declared {
        return Err(format!(
            "Current balance ({declared} cents) does not match the transactions ({running} cents)"
        ));
    }
    Ok(ParsedStatement {
        txns,
        final_balance_cents: declared,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txn(kind: &str, amount_cents: i64, created_at: i64) -> CreditTxn {
        CreditTxn {
            id: created_at,
            kind: kind.into(),
            amount_cents,
            note: String::new(),
            tournament_id: None,
            reverses_id: None,
            interest_through_at: None,
            created_at,
            recorded_at: created_at,
        }
    }

    const DAY: i64 = 86_400;

    #[test]
    fn ageing_fifo_and_deposit_spending() {
        // Deposit 100, withdraw 40, borrow 50 (spends 60 deposit,
        // owes 50... wait: balance 60, borrow delta -110 -> owes 50).
        let txns = vec![
            txn("deposit", 10_000, 0),
            txn("withdrawal", -4_000, DAY),
            txn("borrow", -11_000, 2 * DAY),
            txn("borrow", -3_000, 3 * DAY),
            txn("repayment", 6_000, 4 * DAY),
        ];
        assert_eq!(balance(&txns), -2_000);
        let age = ageing(&txns);
        // FIFO: first lot (5000) fully repaid, second lot 3000 -> 2000.
        assert_eq!(age.lots, vec![(3 * DAY, 2_000)]);
        assert_eq!(age.oldest_debt_at, Some(3 * DAY));
        assert_eq!(days_owing(&age, 13 * DAY), Some(10));
        // Repay the rest and deposit: no lots.
        let mut txns2 = txns.clone();
        txns2.push(txn("repayment", 5_000, 5 * DAY));
        assert!(ageing(&txns2).lots.is_empty());
        assert_eq!(balance(&txns2), 3_000);
    }

    #[test]
    fn interest_exact_math_and_no_double_charge() {
        let settings = CreditSettings {
            grace_days: 21,
            interest_rate_bps: 1000, // 10%/year
            ..Default::default()
        };
        // Borrow $365.00 at t=0. At day 21+365 interest is exactly
        // $36.50; at day 21 it is zero (grace just expired).
        let txns = vec![txn("borrow", -36_500, 0)];
        assert_eq!(accrued_interest_cents(&txns, &settings, 21 * DAY), 0);
        assert_eq!(
            accrued_interest_cents(&txns, &settings, (21 + 365) * DAY),
            3_650
        );
        // Half a year: $18.25.
        assert_eq!(
            accrued_interest_cents(&txns, &settings, (21 + 182) * DAY),
            1_820 // 36500*1000*182/(10000*365) = 1820 exactly
        );
        // After posting through day 386, the same moment accrues 0
        // more, and 365 further days accrues another $36.50 on the
        // principal (posted interest itself bears no interest).
        let mut posted = txns.clone();
        let mut interest = txn("interest", -3_650, 386 * DAY);
        interest.interest_through_at = Some(386 * DAY);
        posted.push(interest);
        assert_eq!(accrued_interest_cents(&posted, &settings, 386 * DAY), 0);
        assert_eq!(
            accrued_interest_cents(&posted, &settings, (386 + 365) * DAY),
            3_650
        );
        assert_eq!(ageing(&posted).interest_owed_cents, 3_650);
        // Rate off by default.
        assert_eq!(
            accrued_interest_cents(&txns, &CreditSettings::default(), 999 * DAY),
            0
        );
    }

    #[test]
    fn statement_golden_format() {
        let settings = CreditSettings {
            host_name: "Host".into(),
            statement_recent_count: 2,
            ..Default::default()
        };
        // 2026-10-20 12:00 UTC etc. (epoch days computed via parser).
        let t = |s: &str| parse_datetime(s, 0).unwrap();
        let txns = vec![
            txn("deposit", 448_500, t("2026-10-20 08:00 PM")),
            txn("borrow", -50_000, t("2026-10-28 12:14 AM")),
            txn("repayment", 84_000, t("2026-10-28 02:24 AM")),
            // balance: 448500-50000+84000 = 482500... use a withdrawal
            // to land on the owed example instead:
            txn("withdrawal", -502_000, t("2026-10-28 03:00 AM")),
        ];
        // Balance -19500, recent 2, prior 398500.
        let text = statement("Player One", &txns, &settings, 0);
        let expected = r#"CURRENT BALANCE: $   195.00 owed to Host


Recent Transactions:

DATE/TIME               DESCRIPTION         WITHDRAWLS      DEPOSITS               BALANCE
---------------------   ---------------    -----------   -----------        --------------
2026-10-28 03:00 AM     Withdrew           -$ 5,020.00                        -$    195.00
2026-10-28 02:24 AM     Paid Back                         $   840.00           $  4,825.00
                        Prior Balance                                          $  3,985.00

Please arrange payment with Host.
Please repay borrowed funds the same night at cash-out when you can.
"#;
        assert_eq!(text, expected);
        // Square and host-owes variants.
        assert!(
            statement("P", &[], &settings, 0).starts_with("CURRENT BALANCE: We are all square\n")
        );
        let owed = statement("P", &[txn("deposit", 136_500, 0)], &settings, 0);
        assert!(owed.starts_with("CURRENT BALANCE: $ 1,365.00 Host owes you\n"));
    }

    #[test]
    fn statement_round_trips_through_import() {
        let settings = CreditSettings {
            host_name: "Host".into(),
            statement_recent_count: 17,
            ..Default::default()
        };
        let t = |s: &str| parse_datetime(s, -300).unwrap();
        let txns = vec![
            txn("deposit", 448_500, t("2026-10-20 08:00 PM")),
            txn("withdrawal", -10_000, t("2026-10-21 09:00 PM")),
            txn("borrow", -500_000, t("2026-10-28 12:14 AM")),
            txn("repayment", 42_000, t("2026-10-28 02:24 AM")),
        ];
        let text = statement("Player One", &txns, &settings, -300);
        let parsed = parse_statement(&text, -300).unwrap();
        assert_eq!(parsed.final_balance_cents, balance(&txns));
        assert_eq!(parsed.txns.len(), txns.len());
        for (a, b) in parsed.txns.iter().zip(&txns) {
            assert_eq!(
                (a.kind.as_str(), a.amount_cents, a.created_at),
                (b.kind.as_str(), b.amount_cents, b.created_at)
            );
        }
        // Windowed statement: prior balance becomes opening adjustment.
        let windowed = CreditSettings {
            statement_recent_count: 2,
            ..settings.clone()
        };
        let text = statement("Player One", &txns, &windowed, -300);
        let parsed = parse_statement(&text, -300).unwrap();
        assert_eq!(parsed.final_balance_cents, balance(&txns));
        assert_eq!(parsed.txns[0].kind, "adjustment");
        assert_eq!(parsed.txns[0].amount_cents, 438_500);
    }

    #[test]
    fn import_rejects_malformed() {
        assert!(parse_statement("hello\n", 0).is_err());
        assert!(parse_statement("CURRENT BALANCE: We are all square\n", 0).is_ok());
        // Running balance lies.
        let bad = "\
CURRENT BALANCE: $     195.00 owed to Host

Recent Transactions:

DATE/TIME               DESCRIPTION        WITHDRAWLS     DEPOSITS              BALANCE
---------------------   ---------------    -----------   -----------        --------------
2026-10-28 02:24 AM     Paid Back                            $   840.00         -$    195.00
2026-10-28 12:14 AM     Borrowed           -$   500.00                      -$  1,035.00
                        Prior Balance                                        -$    535.00
";
        // -103500 + 84000 = -19500: actually consistent.
        assert_eq!(
            parse_statement(bad, 0).unwrap().final_balance_cents,
            -19_500
        );
        let lying = bad.replace("840.00", "841.00");
        assert!(parse_statement(&lying, 0).is_err());
        let unknown = bad.replace("Borrowed", "Gifted  ");
        assert!(parse_statement(&unknown, 0).is_err());
        let wrong_sign = bad.replace("-$   500.00", "$   500.00");
        assert!(parse_statement(&wrong_sign, 0).is_err());
    }

    #[test]
    fn datetime_round_trip_and_offsets() {
        for s in [
            "2026-01-01 12:00 AM",
            "2026-12-31 11:59 PM",
            "2024-02-29 12:00 PM",
            "2026-10-28 02:24 AM",
        ] {
            let epoch = parse_datetime(s, 0).unwrap();
            assert_eq!(format_datetime(epoch, 0), s);
        }
        assert!(parse_datetime("2026-02-30 01:00 AM", 0).is_none());
        // UTC-5: local midnight is 05:00 UTC.
        let epoch = parse_datetime("2026-01-01 12:00 AM", -300).unwrap();
        assert_eq!(format_datetime(epoch, 0), "2026-01-01 05:00 AM");
    }
}
