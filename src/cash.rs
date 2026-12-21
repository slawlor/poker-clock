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
    fn sign_convention() {
        assert!(sign_ok("buyin", 1));
        assert!(!sign_ok("buyin", 0));
        assert!(!sign_ok("cashout", -1));
        assert!(sign_ok("adjustment", -1));
        assert!(!sign_ok("adjustment", 0));
        assert!(!sign_ok("rake", 100));
    }
}
