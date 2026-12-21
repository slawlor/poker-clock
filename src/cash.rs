//! Cash-game session accounting: pure math over ledger entries.
//!
//! Money is i64 cents throughout. Entry sign convention (stored
//! `amount_cents`): buy-in / top-up / cash-out are positive
//! magnitudes whose direction comes from the kind; an adjustment is
//! signed and corrects the player's net directly (positive = the
//! player takes / is owed more) without moving chips, so it is
//! excluded from the chip balancing check. Voided entries
//! (`voided_at` set) never count anywhere; the row stays as the
//! audit trail.

/// Entry kinds accepted by the API and the import validator.
pub const KINDS: [&str; 4] = ["buyin", "topup", "cashout", "adjustment"];

/// One ledger entry, reduced to what the math needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryAmounts<'a> {
    pub kind: &'a str,
    pub amount_cents: i64,
    pub voided: bool,
}

/// Per-player (or whole-session) roll-up. `net_cents` is what the
/// player won: out + adjustments − in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Totals {
    pub in_cents: i64,
    pub out_cents: i64,
    pub adjustment_cents: i64,
}

impl Totals {
    pub fn add(&mut self, entry: EntryAmounts<'_>) {
        if entry.voided {
            return;
        }
        // Saturating: entry counts and amounts are capped at the
        // input boundaries (see limits.rs), so saturation is
        // unreachable in practice and only guards crafted data.
        match entry.kind {
            "buyin" | "topup" => self.in_cents = self.in_cents.saturating_add(entry.amount_cents),
            "cashout" => self.out_cents = self.out_cents.saturating_add(entry.amount_cents),
            "adjustment" => {
                self.adjustment_cents = self.adjustment_cents.saturating_add(entry.amount_cents)
            }
            _ => {}
        }
    }

    pub fn net_cents(&self) -> i64 {
        self.out_cents
            .saturating_add(self.adjustment_cents)
            .saturating_sub(self.in_cents)
    }

    /// Chips that should still be on the table, valued at buy-in
    /// prices: everything bought in that has not been cashed out.
    /// Adjustments do not move chips (see module docs).
    pub fn money_on_table_cents(&self) -> i64 {
        self.in_cents.saturating_sub(self.out_cents)
    }
}

pub fn totals<'a>(entries: impl IntoIterator<Item = EntryAmounts<'a>>) -> Totals {
    let mut totals = Totals::default();
    for entry in entries {
        totals.add(entry);
    }
    totals
}

/// Balancing check: the host counts the chips still on the table
/// (`counted_chips_cents`, their cash value). Everything bought in
/// must be either cashed out or still on the table, so the
/// discrepancy is `(out + counted) − in`: zero balances, positive
/// means more value came out / remains than went in, negative
/// means chips (or a cash-out record) are missing.
pub fn discrepancy_cents(totals: &Totals, counted_chips_cents: i64) -> i64 {
    totals
        .out_cents
        .saturating_add(counted_chips_cents)
        .saturating_sub(totals.in_cents)
}

/// Wall-clock length of a session: opened -> closed, or -> `now`
/// while still open. Never negative (a clock moved backwards, or
/// crafted import timestamps, read as zero rather than wrapping).
pub fn elapsed_secs(opened_at: i64, closed_at: Option<i64>, now: i64) -> i64 {
    closed_at.unwrap_or(now).saturating_sub(opened_at).max(0)
}

/// One seated stint: joined -> left, or -> `end_cap` while still
/// seated. `end_cap` is the session end (close time, or now while
/// open), so a still-seated player in a closed session stops
/// accruing at close, and a crafted left_at past the cap is
/// clamped to it. Waitlist time never reaches here: callers pass
/// only stints that actually held a seat.
pub fn stint_secs(joined_at: i64, left_at: Option<i64>, end_cap: i64) -> i64 {
    left_at
        .unwrap_or(end_cap)
        .min(end_cap)
        .saturating_sub(joined_at)
        .max(0)
}

/// Total seated time over every stint (a player who left and came
/// back sums both), capped at the session end as in `stint_secs`.
pub fn seated_secs(stints: impl IntoIterator<Item = (i64, Option<i64>)>, end_cap: i64) -> i64 {
    stints.into_iter().fold(0i64, |acc, (joined, left)| {
        acc.saturating_add(stint_secs(joined, left, end_cap))
    })
}

/// Net per seated hour, in cents, rounded to the nearest cent
/// (halves away from zero). Display-only: `None` when no seated
/// time is recorded, so a zero-duration session shows no rate
/// instead of dividing by zero or inventing one.
pub fn hourly_cents(net_cents: i64, seated_secs: i64) -> Option<i64> {
    if seated_secs <= 0 {
        return None;
    }
    let scaled = i128::from(net_cents) * 3600;
    let secs = i128::from(seated_secs);
    let rounded = if scaled >= 0 {
        (scaled + secs / 2) / secs
    } else {
        (scaled - secs / 2) / secs
    };
    i64::try_from(rounded).ok()
}

/// Whether a stored amount's sign agrees with its kind. Mirrors the
/// API validation; the import validator uses it so a crafted file
/// cannot smuggle in a negative "buy-in" that creates money.
pub fn sign_ok(kind: &str, amount_cents: i64) -> bool {
    match kind {
        "buyin" | "topup" | "cashout" => amount_cents > 0,
        "adjustment" => amount_cents != 0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(kind: &'static str, amount_cents: i64) -> EntryAmounts<'static> {
        EntryAmounts {
            kind,
            amount_cents,
            voided: false,
        }
    }

    #[test]
    fn rollup_in_out_net_and_money_on_table() {
        let t = totals([
            e("buyin", 10_000),
            e("topup", 5_000),
            e("cashout", 18_000),
            e("adjustment", -500),
        ]);
        assert_eq!(t.in_cents, 15_000);
        assert_eq!(t.out_cents, 18_000);
        assert_eq!(t.adjustment_cents, -500);
        assert_eq!(t.net_cents(), 2_500);
        assert_eq!(t.money_on_table_cents(), -3_000);
    }

    #[test]
    fn voided_entries_never_count() {
        let mut voided = e("buyin", 10_000);
        voided.voided = true;
        let t = totals([voided, e("buyin", 2_000)]);
        assert_eq!(t.in_cents, 2_000);
        assert_eq!(t.net_cents(), -2_000);
    }

    #[test]
    fn balancing_discrepancy_signs() {
        // $300 in, $120 cashed out, $180 counted on the table.
        let t = totals([e("buyin", 30_000), e("cashout", 12_000)]);
        assert_eq!(t.money_on_table_cents(), 18_000);
        assert_eq!(discrepancy_cents(&t, 18_000), 0, "exact count balances");
        assert_eq!(discrepancy_cents(&t, 17_500), -500, "short count");
        assert_eq!(discrepancy_cents(&t, 18_500), 500, "over count");
        // Everyone cashed out: a zero count must balance.
        let done = totals([e("buyin", 30_000), e("cashout", 30_000)]);
        assert_eq!(discrepancy_cents(&done, 0), 0);
        // Adjustments correct nets, not chips: they never unbalance.
        let adjusted = totals([
            e("buyin", 10_000),
            e("cashout", 10_000),
            e("adjustment", 250),
        ]);
        assert_eq!(discrepancy_cents(&adjusted, 0), 0);
        assert_eq!(adjusted.net_cents(), 250);
    }

    #[test]
    fn session_elapsed_open_closed_and_backwards_clock() {
        assert_eq!(elapsed_secs(1_000, None, 4_600), 3_600, "open: to now");
        assert_eq!(
            elapsed_secs(1_000, Some(2_800), 99_999),
            1_800,
            "closed: stops at close, now is irrelevant"
        );
        assert_eq!(elapsed_secs(1_000, Some(500), 2_000), 0, "never negative");
        assert_eq!(elapsed_secs(1_000, None, 500), 0);
    }

    #[test]
    fn seated_duration_sums_stints_and_caps_at_session_end() {
        // Two stints: 1h, left, came back for 30m and is still
        // seated when the session closes at t=10_000.
        let stints = [(0, Some(3_600)), (8_200, None)];
        assert_eq!(seated_secs(stints, 10_000), 3_600 + 1_800);
        // Still seated in an open session: cap is now.
        assert_eq!(seated_secs([(0, None)], 900), 900);
        // A left_at past the cap (crafted import) clamps to it.
        assert_eq!(seated_secs([(0, Some(99_999))], 3_600), 3_600);
        // Backwards / empty stints contribute zero, never negative.
        assert_eq!(seated_secs([(500, Some(100)), (700, Some(700))], 10_000), 0);
        assert_eq!(seated_secs([], 10_000), 0);
    }

    #[test]
    fn hourly_rate_rounds_and_guards_zero_duration() {
        assert_eq!(hourly_cents(10_000, 3_600), Some(10_000), "$100 in 1h");
        assert_eq!(hourly_cents(10_000, 7_200), Some(5_000), "$100 in 2h");
        assert_eq!(hourly_cents(-5_000, 1_800), Some(-10_000), "losing rate");
        assert_eq!(hourly_cents(100, 7_200), Some(50));
        // Rounding to the nearest cent, halves away from zero.
        assert_eq!(hourly_cents(1, 7_200), Some(1), "0.5c/h rounds up");
        assert_eq!(hourly_cents(-1, 7_200), Some(-1), "-0.5c/h rounds down");
        assert_eq!(hourly_cents(1, 10_800), Some(0), "0.33c/h rounds to 0");
        assert_eq!(hourly_cents(10_000, 0), None, "no seated time, no rate");
        assert_eq!(hourly_cents(10_000, -5), None);
        assert_eq!(hourly_cents(0, 3_600), Some(0), "break-even is a rate");
    }

    #[test]
    fn sign_convention() {
        assert!(sign_ok("buyin", 1));
        assert!(!sign_ok("buyin", 0));
        assert!(!sign_ok("cashout", -1));
        assert!(sign_ok("adjustment", -1));
        assert!(!sign_ok("adjustment", 0));
        assert!(!sign_ok("rake", 100));
    }
}
