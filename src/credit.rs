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
    // Accept old databases and exports without carrying this policy forward.
    #[serde(rename = "cash_buyins_required", skip_serializing)]
    _legacy_cash_count: Option<i64>,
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
            _legacy_cash_count: None,
            same_night_reminder: true,
            default_credit_limit_cents: None,
            credit_limit_mode: "warn".into(),
            payment_instructions: "Please arrange payment with {host}.".into(),
        }
    }
}

impl CreditSettings {
    pub fn validate(&self) -> Result<(), String> {
        // The host name is embedded in the statement's balance line
        // ("… owed to <host>" / "<host> owes you"), which statement
        // import parses back. Newlines/control characters or the
        // direction phrases themselves would make that line
        // ambiguous or inject fake statement structure.
        let host_lower = self.host_name.to_ascii_lowercase();
        if self.host_name.trim().is_empty()
            || !limits::str_ok(&self.host_name, limits::MAX_NAME_CHARS)
            || self.host_name.chars().any(char::is_control)
            || host_lower.contains("owed to")
            || host_lower.contains("owes you")
        {
            return Err("Host name is required (max 200 characters, no newlines, \
                 and it must not contain \"owed to\" or \"owes you\")"
                .into());
        }
        // Symbols like "$", "€", "kr" or "CHF" all round-trip
        // through statement import; digits, signs, spaces and
        // decimal/grouping punctuation would not parse back.
        if self.currency_symbol.trim().is_empty()
            || !limits::str_ok(&self.currency_symbol, 8)
            || !self
                .currency_symbol
                .chars()
                .all(|c| c.is_alphabetic() || CURRENCY_SYMBOL_CHARS.contains(c))
        {
            return Err("Currency symbol must be 1-8 letters or currency symbols \
                 (e.g. $, €, kr, CHF; no digits, spaces or signs)"
                .into());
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
        // Instructions are printed on the statement, which import
        // parses back: they must not contain lines that look like
        // statement structure (a fake balance / prior-balance line
        // would corrupt or block re-import).
        if self.payment_instructions.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("CURRENT BALANCE:") || line.contains("Prior Balance")
        }) {
            return Err(
                "Payment instructions must not contain \"CURRENT BALANCE:\" \
                 or \"Prior Balance\" lines"
                    .into(),
            );
        }
        Ok(())
    }
}

/// Punctuation accepted in a currency symbol (letters are always
/// accepted, for symbols like `kr`/`CHF`). Statement import scans
/// for a token of these/letters immediately before an amount.
const CURRENCY_SYMBOL_CHARS: &str = "$€£¥₹¢₽₩₺₴₸₪₱฿₫₦₲₵₡₭₮₼₾₿";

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
    // Saturating: amounts are capped at every input boundary, but a
    // hand-crafted database must not panic the ledger views.
    txns.iter()
        .fold(0i64, |sum, t| sum.saturating_add(t.amount_cents))
}

/// One unpaid principal lot. `recorded_at` is when the entry was
/// recorded in the ledger (as opposed to `created_at`, its effective
/// date, which may be backdated): an interest posting only covers
/// lots that were already recorded when it was made.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Lot {
    pub transaction_id: i64,
    pub created_at: i64,
    pub recorded_at: i64,
    pub cents: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ageing {
    /// Unpaid principal lots, oldest first.
    pub lots: Vec<Lot>,
    /// Unpaid posted interest, in cents.
    pub interest_owed_cents: i64,
    pub oldest_debt_at: Option<i64>,
}

impl Ageing {
    pub fn principal_owed_cents(&self) -> i64 {
        self.lots
            .iter()
            .fold(0i64, |sum, lot| sum.saturating_add(lot.cents))
    }
}

/// When an entry entered the ledger. Rows written before
/// `recorded_at` existed (or parsed from a statement, not yet
/// inserted) carry 0; their effective date is the best estimate.
fn effective_recorded_at(txn: &CreditTxn) -> i64 {
    if txn.recorded_at > 0 {
        txn.recorded_at
    } else {
        txn.created_at
    }
}

/// FIFO ageing. Positive deltas pay posted interest first, then the
/// oldest principal lots, then become deposit. Negative deltas spend
/// any deposit first; the remainder is a new principal lot (interest
/// postings are tracked separately so interest never bears interest).
pub fn ageing(txns: &[CreditTxn]) -> Ageing {
    let mut sorted: Vec<&CreditTxn> = txns.iter().collect();
    sorted.sort_by_key(|t| (t.created_at, t.id));
    let mut deposit: i64 = 0;
    let mut lots: std::collections::VecDeque<Lot> = std::collections::VecDeque::new();
    let mut interest_owed: i64 = 0;
    for txn in sorted {
        if txn.amount_cents >= 0 {
            let mut left = txn.amount_cents;
            let pay_interest = left.min(interest_owed);
            interest_owed -= pay_interest;
            left -= pay_interest;
            // VecDeque: repaying the oldest lot is O(1), so ageing a
            // large imported ledger stays linear.
            while left > 0 {
                let Some(front) = lots.front_mut() else { break };
                let pay = left.min(front.cents);
                front.cents -= pay;
                left -= pay;
                if front.cents == 0 {
                    lots.pop_front();
                }
            }
            deposit = deposit.saturating_add(left);
        } else if txn.kind == "interest" {
            interest_owed = interest_owed.saturating_add(txn.amount_cents.saturating_neg());
        } else {
            let mut owed = txn.amount_cents.saturating_neg();
            let spend = owed.min(deposit);
            deposit -= spend;
            owed -= spend;
            if owed > 0 {
                lots.push_back(Lot {
                    transaction_id: txn.id,
                    created_at: txn.created_at,
                    recorded_at: effective_recorded_at(txn),
                    cents: owed,
                });
            }
        }
    }
    let lots: Vec<Lot> = lots.into();
    Ageing {
        oldest_debt_at: lots.first().map(|lot| lot.created_at),
        lots,
        interest_owed_cents: interest_owed,
    }
}

pub fn days_owing(ageing: &Ageing, now: i64) -> Option<i64> {
    ageing
        .oldest_debt_at
        .map(|at| now.saturating_sub(at).max(0) / 86_400)
}

/// Simple interest on unpaid principal, accruing only for whole days
/// beyond the grace period. Exact integer-cent math, rounded
/// half-up per lot.
///
/// Coverage is per lot: an interest posting covers a lot only if
/// the lot was already recorded when the posting was recorded, and
/// then only through the posting's `interest_through_at`. So
/// voiding an interest posting makes its period chargeable again,
/// and debt backdated in after a posting still accrues from its
/// own grace expiry instead of being suppressed by that posting.
pub fn accrued_interest_cents(txns: &[CreditTxn], settings: &CreditSettings, now: i64) -> i64 {
    accrued_interest_with_ageing(txns, &ageing(txns), settings, now)
}

/// [`accrued_interest_cents`] reusing an already-computed ageing,
/// so account views age each ledger once.
pub fn accrued_interest_with_ageing(
    txns: &[CreditTxn],
    ageing: &Ageing,
    settings: &CreditSettings,
    now: i64,
) -> i64 {
    if settings.interest_rate_bps <= 0 {
        return 0;
    }
    // Interest postings that have not been voided. A void is an
    // offsetting entry whose `reverses_id` names the posting.
    let reversed: std::collections::HashSet<i64> =
        txns.iter().filter_map(|t| t.reverses_id).collect();
    let mut postings: Vec<((i64, i64), i64)> = txns
        .iter()
        .filter(|t| t.kind == "interest" && t.amount_cents < 0 && !reversed.contains(&t.id))
        .map(|t| {
            // Legacy/imported interest rows may lack a through-date;
            // they charged interest as of their own date. A
            // through-date after the posting itself is nonsense
            // (crafted archive) and must not suppress accrual.
            let through = t
                .interest_through_at
                .unwrap_or(t.created_at)
                .min(t.created_at);
            ((effective_recorded_at(t), t.id), through)
        })
        .collect();
    // Each suffix stores the latest through-date among postings recorded
    // after this loan. IDs break ties when writes share a recording second.
    postings.sort_unstable_by_key(|p| p.0);
    let mut latest = 0;
    for (_, through) in postings.iter_mut().rev() {
        latest = latest.max(*through);
        *through = latest;
    }
    let grace_secs = settings.grace_days.saturating_mul(86_400);
    let mut total: i128 = 0;
    for lot in &ageing.lots {
        let first = postings.partition_point(|p| p.0 < (lot.recorded_at, lot.transaction_id));
        let covered_through = postings.get(first).map_or(0, |p| p.1);
        let start = lot
            .created_at
            .saturating_add(grace_secs)
            .max(covered_through);
        let days = now.saturating_sub(start).max(0) / 86_400;
        if days == 0 || lot.cents <= 0 {
            continue;
        }
        // principal * bps/10000 * days/365, rounded half-up.
        let numerator = lot.cents as i128 * settings.interest_rate_bps as i128 * days as i128;
        let denominator: i128 = 10_000 * 365;
        total += (numerator + denominator / 2) / denominator;
    }
    total.clamp(0, limits::MAX_AMOUNT_CENTS as i128) as i64
}

// ---------------------------------------------------------------------------
// Keep fixed-offset statements readable. Named zones use ISO timestamps
// with each row's own offset, including the repeated hour at DST fall-back.
#[derive(Clone)]
pub enum StatementZone {
    Fixed(i64),
    Named(jiff::tz::TimeZone),
}

impl From<i64> for StatementZone {
    fn from(offset: i64) -> Self {
        Self::Fixed(offset)
    }
}

fn format_datetime(epoch: i64, zone: impl Into<StatementZone>) -> String {
    let (offset, named) = match zone.into() {
        StatementZone::Fixed(minutes) => (minutes * 60, None),
        StatementZone::Named(tz) => (0, Some(tz)),
    };
    let Some(stamp) = epoch
        .checked_add(offset)
        .and_then(|t| jiff::Timestamp::from_second(t).ok())
    else {
        return "Invalid date".into();
    };
    match named {
        Some(tz) => stamp
            .to_zoned_datetime(tz)
            .strftime("%Y-%m-%dT%H:%M:%S%:z")
            .to_string(),
        None => stamp.strftime("%Y-%m-%d %I:%M %p").to_string(),
    }
}

fn parse_datetime(s: &str, zone: impl Into<StatementZone>) -> Option<i64> {
    let local = jiff::civil::DateTime::strptime("%Y-%m-%d %I:%M %p", s).ok()?;
    let tz = match zone.into() {
        StatementZone::Fixed(minutes) => jiff::tz::TimeZone::fixed(
            jiff::tz::Offset::from_seconds((minutes * 60).try_into().ok()?).ok()?,
        ),
        StatementZone::Named(tz) => tz,
    };
    Some(
        tz.to_ambiguous_timestamp(local)
            .unambiguous()
            .ok()?
            .as_second(),
    )
}

// ---------------------------------------------------------------------------
// Statement rendering
// ---------------------------------------------------------------------------

fn grouped(cents_abs: u64) -> String {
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
        grouped(cents.unsigned_abs()),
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
    zone: impl Into<StatementZone>,
) -> String {
    let zone = zone.into();
    let mut sorted: Vec<&CreditTxn> = txns.iter().collect();
    sorted.sort_by_key(|t| (t.created_at, t.id));
    let total = balance(txns);
    let sym = &settings.currency_symbol;
    let mut out = String::new();
    if total < 0 {
        out += &format!(
            "CURRENT BALANCE: {} owed to {}\n",
            money_col(total.saturating_neg(), sym, 8),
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
        running = running.saturating_add(txn.amount_cents);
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
            format_datetime(txn.created_at, zone.clone()),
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
            .replace("{amount}", money_col(total.saturating_neg(), sym, 0).trim());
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

/// One money amount found in a line: byte range (including a
/// leading '-') and signed cents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FoundAmount {
    start: usize,
    end: usize,
    cents: i64,
}

/// Find every money amount in a line: optional '-', a currency
/// symbol token (letters and/or currency punctuation, e.g. `$`,
/// `€`, `kr`, `CHF`, `R$`), optional spaces, then grouped digits
/// with exactly two cent digits — the shape [`statement`] renders.
/// Scanning by `char_indices` keeps multibyte text (accented host
/// or player names) from panicking on a non-char-boundary slice.
fn amounts_in(line: &str) -> Vec<FoundAmount> {
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let byte_at = |idx: usize| chars.get(idx).map_or(line.len(), |(at, _)| *at);
    let is_symbol = |c: char| c.is_alphabetic() || CURRENCY_SYMBOL_CHARS.contains(c);
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if !is_symbol(chars[i].1) {
            i += 1;
            continue;
        }
        // Consume the symbol token, then spaces, then the number.
        let token_start = chars[i].0;
        while i < chars.len() && is_symbol(chars[i].1) {
            i += 1;
        }
        let mut j = i;
        while j < chars.len() && chars[j].1 == ' ' {
            j += 1;
        }
        let number_start = byte_at(j);
        let mut k = j;
        while k < chars.len() && (chars[k].1.is_ascii_digit() || chars[k].1 == ',') {
            k += 1;
        }
        // Exactly ".cc" must follow (a bare integer after a word is
        // prose — a date, a table number — not an amount).
        let has_cents = k > j
            && k + 2 < chars.len()
            && chars[k].1 == '.'
            && chars[k + 1].1.is_ascii_digit()
            && chars[k + 2].1.is_ascii_digit()
            && (k + 3 >= chars.len() || !chars[k + 3].1.is_ascii_digit());
        if !has_cents {
            continue;
        }
        let number_end = byte_at(k + 3);
        if let Some(cents) = parse_amount(&line[number_start..number_end]) {
            let negative = token_start > 0 && line.as_bytes()[token_start - 1] == b'-';
            out.push(FoundAmount {
                start: if negative {
                    token_start - 1
                } else {
                    token_start
                },
                end: number_end,
                cents: if negative { -cents } else { cents },
            });
        }
        i = k + 3;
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
    let value = dollars
        .parse::<i64>()
        .ok()?
        .checked_mul(100)?
        .checked_add(cents.parse::<i64>().ok()?)?;
    (value <= limits::MAX_AMOUNT_CENTS).then_some(value)
}

/// Parse a statement in the format [`statement`] produces (the format
/// hosts already email around). Validates every running balance and
/// the current-balance line; any mismatch is an error and nothing is
/// imported. A non-zero prior balance becomes an opening adjustment.
pub fn parse_statement(
    text: &str,
    zone: impl Into<StatementZone>,
) -> Result<ParsedStatement, String> {
    let zone = zone.into();
    if text.chars().count() > 1_000_000 {
        return Err("Statement file is too large".into());
    }
    let mut declared: Option<i64> = None;
    // (created_at, kind, delta, balance_after) newest first, as written.
    let mut rows: Vec<(i64, &'static str, i64, i64)> = Vec::new();
    let mut prior: Option<i64> = None;
    for (lineno, raw) in text.lines().enumerate() {
        let line = raw.trim();
        let at = |msg: &str| format!("Line {}: {msg}", lineno + 1);
        if let Some(rest) = line.strip_prefix("CURRENT BALANCE:") {
            if declared.is_some() {
                return Err(at("duplicate CURRENT BALANCE line"));
            }
            let amounts = amounts_in(rest);
            declared = Some(if amounts.is_empty() {
                if rest.trim().eq_ignore_ascii_case("We are all square") {
                    0
                } else {
                    return Err(at("cannot read the current balance amount"));
                }
            } else if amounts.len() == 1 {
                // Direction comes from the words immediately after
                // the amount ("… owed to <host>" vs
                // "<host> owes you"), never from the host name.
                let amount = amounts[0];
                let after = rest[amount.end..].trim().to_ascii_lowercase();
                if after == "owed to" || after.starts_with("owed to ") {
                    -(amount.cents.unsigned_abs() as i64)
                } else if after.ends_with("owes you") {
                    amount.cents.unsigned_abs() as i64
                } else {
                    return Err(at(
                        "current balance must say \"owed to\", \"owes you\" or \"all square\"",
                    ));
                }
            } else {
                return Err(at("cannot read the current balance amount"));
            });
            continue;
        }
        if line.contains("Prior Balance") {
            if prior.is_some() {
                return Err(at("duplicate Prior Balance line"));
            }
            let amounts = amounts_in(line);
            if amounts.len() != 1 {
                return Err(at("cannot read the prior balance amount"));
            }
            prior = Some(amounts[0].cents);
            continue;
        }
        // Never silently discard a malformed transaction and fold its
        // amount into a fabricated opening balance.
        if !line.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            if amounts_in(line).len() >= 2 {
                return Err(at("Expected a dated transaction"));
            }
            continue;
        }
        let (created_at, rest) = if line.as_bytes().get(10) == Some(&b'T') {
            let (stamp, rest) = line
                .split_once(' ')
                .ok_or_else(|| at("Missing transaction"))?;
            (
                stamp
                    .parse::<jiff::Timestamp>()
                    .map_err(|_| at("Invalid ISO timestamp"))?
                    .as_second(),
                rest,
            )
        } else {
            let stamp = line
                .get(..19)
                .ok_or_else(|| at("Invalid transaction date"))?;
            (
                parse_datetime(stamp, zone.clone()).ok_or_else(|| {
                    at("Invalid or ambiguous local date. Use an ISO timestamp with offset.")
                })?,
                &line[19..],
            )
        };
        if !limits::timestamp_ok(created_at) || rows.last().is_some_and(|row| row.0 < created_at) {
            return Err(at("Use valid dates in newest-first order"));
        }
        let amounts = amounts_in(rest);
        if amounts.len() != 2 {
            return Err(at("expected a transaction amount and a running balance"));
        }
        let description = rest[..amounts[0].start].trim();
        let kind = kind_from_label(description)
            .ok_or_else(|| at(&format!("unknown description \"{description}\"")))?;
        let delta = amounts[0].cents;
        if delta == 0 {
            return Err(at("transaction amount is zero"));
        }
        // Sign must agree with the description's direction, except
        // adjustments which may go either way.
        let expect_negative = matches!(kind, "withdrawal" | "borrow" | "interest");
        if kind != "adjustment" && (delta < 0) != expect_negative {
            return Err(at("amount sign does not match the description"));
        }
        rows.push((created_at, kind, delta, amounts[1].cents));
        if rows.len() > limits::MAX_CREDIT_IMPORT_ROWS {
            return Err("Statement has too many transactions".into());
        }
    }
    let declared = declared.ok_or("No CURRENT BALANCE line found")?;
    rows.reverse(); // oldest first
    let derived_prior = match rows.first() {
        Some((_, _, delta, bal)) => bal
            .checked_sub(*delta)
            .ok_or("Statement amounts overflow")?,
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
        if !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS).contains(&derived_prior) {
            return Err("Prior balance is out of range".into());
        }
        let at = rows.first().ok_or("A nonzero balance needs dated transactions. Use a dated opening balance in starter data.")?.0.saturating_sub(1).max(0);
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
        running = running
            .checked_add(delta)
            .ok_or("Statement amounts overflow")?;
        if running != bal {
            return Err(format!(
                "Running balance mismatch at {}: statement says {bal} cents, transactions add up to {running} cents",
                format_datetime(created_at, zone.clone())
            ));
        }
        txns.push(CreditTxn {
            id: 0,
            kind: kind.into(),
            amount_cents: delta,
            note: "Imported statement".into(),
            tournament_id: None,
            reverses_id: None,
            // An imported interest line already charged interest
            // through its own date; without this, accrual would
            // re-charge the whole period on top of it.
            interest_through_at: (kind == "interest").then_some(created_at),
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
        assert_eq!(
            age.lots,
            vec![Lot {
                transaction_id: 3 * DAY,
                created_at: 3 * DAY,
                recorded_at: 3 * DAY,
                cents: 2_000
            }]
        );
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
    fn statement_dates_preserve_dst_offsets() {
        let zone = StatementZone::Named(jiff::tz::TimeZone::get("America/Toronto").unwrap());
        let instants = [
            "2026-07-01T00:30:00-04:00",
            "2026-11-01T01:30:00-04:00",
            "2026-11-01T01:30:00-05:00",
        ];
        let txns = instants.map(|s| {
            txn(
                "deposit",
                100,
                s.parse::<jiff::Timestamp>().unwrap().as_second(),
            )
        });
        let text = statement("Jo", &txns, &CreditSettings::default(), zone.clone());
        for stamp in instants {
            assert!(text.contains(stamp));
        }
        let imported = parse_statement(&text, 0).unwrap();
        for (a, b) in txns.iter().zip(&imported.txns) {
            assert_eq!(a.created_at, b.created_at);
        }
        assert!(parse_statement("CURRENT BALANCE: $100.00 owed to Host", 0).is_err());
        assert!(parse_statement(&text.replace("2026-07-01", "2026-02-31"), zone.clone()).is_err());
        assert!(parse_statement(&text.replace(instants[0], "missing"), zone.clone()).is_err());
        assert!(parse_datetime("2026-11-01 01:30 AM", zone).is_none());
    }

    #[test]
    fn same_second_interest_uses_recording_order() {
        let settings = CreditSettings {
            interest_rate_bps: 3650,
            grace_days: 0,
            ..Default::default()
        };
        let mut debt = txn("borrow", -10000, DAY);
        let mut posting = txn("interest", -100, 11 * DAY);
        debt.recorded_at = posting.recorded_at;
        posting.id = 2;
        debt.id = 3;
        assert_eq!(
            accrued_interest_cents(&[debt.clone(), posting.clone()], &settings, 11 * DAY),
            100
        );
        debt.id = 1;
        assert_eq!(
            accrued_interest_cents(&[debt, posting], &settings, 11 * DAY),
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
    fn voided_interest_is_chargeable_again_and_backdated_debt_accrues() {
        let settings = CreditSettings {
            grace_days: 0,
            interest_rate_bps: 1000, // 10%/year
            ..Default::default()
        };
        // Borrow $365 at day 0, post a year's interest ($36.50) at
        // day 365, then void the posting: the period must become
        // chargeable again instead of being forgiven forever.
        let mut borrow = txn("borrow", -36_500, 0);
        borrow.id = 1;
        let mut interest = txn("interest", -3_650, 365 * DAY);
        interest.id = 2;
        interest.interest_through_at = Some(365 * DAY);
        let posted = vec![borrow.clone(), interest.clone()];
        assert_eq!(accrued_interest_cents(&posted, &settings, 365 * DAY), 0);
        let mut void = txn("adjustment", 3_650, 365 * DAY);
        void.id = 3;
        void.reverses_id = Some(2);
        let voided = vec![borrow.clone(), interest, void];
        assert_eq!(balance(&voided), -36_500);
        assert_eq!(
            accrued_interest_cents(&voided, &settings, 365 * DAY),
            3_650,
            "voiding the posting restores the accrual"
        );

        // Debt backdated in *after* a posting (recorded later,
        // effective earlier) was not covered by that posting and
        // accrues from its own grace expiry.
        let mut backdated = txn("adjustment", -36_500, 0);
        backdated.id = 4;
        backdated.recorded_at = 400 * DAY;
        let mut txns = posted.clone();
        txns.push(backdated);
        // Original lot: covered through day 365, 35 more days at
        // day 400 -> 36500*10%*35/365 = 350. Backdated lot: full
        // 400 days -> 4000. Total 4350.
        assert_eq!(accrued_interest_cents(&txns, &settings, 400 * DAY), 4_350);
    }

    #[test]
    fn statement_import_interest_does_not_double_charge() {
        // Borrowed $400 a year ago, $1.00 interest already charged
        // today: importing must not make a full year re-accrue.
        let settings = CreditSettings {
            host_name: "José".into(),
            grace_days: 0,
            interest_rate_bps: 1000,
            ..Default::default()
        };
        let t = |s: &str| parse_datetime(s, 0).unwrap();
        let mut interest = txn("interest", -100, t("2026-10-28 02:24 AM"));
        interest.interest_through_at = Some(interest.created_at);
        let txns = vec![txn("borrow", -40_000, t("2025-10-28 02:24 AM")), interest];
        let text = statement("Player", &txns, &settings, 0);
        assert!(text.contains("owed to José"), "{text}");
        let parsed = parse_statement(&text, 0).unwrap();
        assert_eq!(parsed.final_balance_cents, -40_100);
        let imported_interest = parsed.txns.iter().find(|t| t.kind == "interest").unwrap();
        assert_eq!(
            imported_interest.interest_through_at,
            Some(imported_interest.created_at)
        );
        let now = t("2026-10-28 02:24 AM");
        assert_eq!(accrued_interest_cents(&parsed.txns, &settings, now), 0);
        // A year later exactly one more year accrues on principal.
        assert_eq!(
            accrued_interest_cents(&parsed.txns, &settings, now + 365 * DAY),
            4_000
        );
    }

    #[test]
    fn statement_round_trips_non_ascii_and_letter_currency_symbols() {
        for symbol in ["kr", "CHF", "€", "R$"] {
            let settings = CreditSettings {
                host_name: "José Ñoño".into(),
                currency_symbol: symbol.into(),
                statement_recent_count: 17,
                ..Default::default()
            };
            settings.validate().unwrap();
            let t = |s: &str| parse_datetime(s, 0).unwrap();
            let txns = vec![
                txn("deposit", 10_000, t("2026-10-20 08:00 PM")),
                txn("borrow", -25_000, t("2026-10-28 12:14 AM")),
            ];
            let text = statement("José Ñoño", &txns, &settings, 0);
            let parsed = parse_statement(&text, 0)
                .unwrap_or_else(|e| panic!("symbol {symbol}: {e}\n{text}"));
            assert_eq!(parsed.final_balance_cents, -15_000, "symbol {symbol}");
            assert_eq!(parsed.txns.len(), 2, "symbol {symbol}");
            // Host-owes direction also round-trips.
            let owed = statement(
                "P",
                &[txn("deposit", 5_000, t("2026-10-20 08:00 PM"))],
                &settings,
                0,
            );
            assert_eq!(
                parse_statement(&owed, 0).unwrap().final_balance_cents,
                5_000
            );
        }
        // Multibyte characters straddling byte 19 of a line and in
        // prose must not panic the parser.
        let hostile = "CURRENT BALANCE: $ 1.00 owed to José\n\
                       2026-10-28 02:24 éé Borrowed -$ 1.00 -$ 1.00\n\
                       éééééééééééééééééééé $ 9.99\n";
        let _ = parse_statement(hostile, 0);
        // Duplicate structural lines are rejected, not last-wins.
        let dup = "CURRENT BALANCE: We are all square\nCURRENT BALANCE: $ 1.00 owed to Host\n";
        assert!(parse_statement(dup, 0).is_err());
    }

    #[test]
    fn credit_settings_reject_statement_breaking_values() {
        let base = CreditSettings::default();
        for host in ["Bad\nHost", "owed to Bob", "Bob owes you", ""] {
            let settings = CreditSettings {
                host_name: host.into(),
                ..base.clone()
            };
            assert!(settings.validate().is_err(), "host {host:?}");
        }
        for symbol in ["", "$5", "U S", "-$", "1.5", "a,b"] {
            let settings = CreditSettings {
                currency_symbol: symbol.into(),
                ..base.clone()
            };
            assert!(settings.validate().is_err(), "symbol {symbol:?}");
        }
        let settings = CreditSettings {
            payment_instructions: "Pay up.\nCURRENT BALANCE: $ 0.00 owed to Host".into(),
            ..base.clone()
        };
        assert!(settings.validate().is_err());
    }

    #[test]
    fn ageing_large_ledger_and_extreme_amounts_do_not_panic() {
        // 20k lots repaid FIFO: linear with the deque (the old
        // Vec::remove(0) loop was quadratic under the DB lock).
        let mut txns = Vec::new();
        for i in 0..20_000i64 {
            let mut t = txn("borrow", -100, i);
            t.id = i + 1;
            txns.push(t);
        }
        for i in 0..20_000i64 {
            let mut t = txn("repayment", 100, 20_000 + i);
            t.id = 20_001 + i;
            txns.push(t);
        }
        assert!(ageing(&txns).lots.is_empty());
        assert_eq!(balance(&txns), 0);
        // A crafted i64::MIN row (rejected at input boundaries)
        // must not panic the views if it ever reaches them.
        let extreme = vec![txn("adjustment", i64::MIN, 0)];
        assert_eq!(balance(&extreme), i64::MIN);
        assert_eq!(ageing(&extreme).principal_owed_cents(), i64::MAX);
        let _ = statement("P", &extreme, &CreditSettings::default(), 0);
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
