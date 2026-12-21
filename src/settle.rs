//! Settle-up math: turn per-player nets into who-pays-whom
//! transfers. Pure functions over i64 cents; persistence and HTTP
//! live in `api::settle`.
//!
//! A net is what a player won: positive = the game owes them,
//! negative = they owe the game. When the nets sum to zero the
//! minimised transfers settle everyone exactly. When they do not
//! (tournament promo/house-fee slices leaving the pool, cash adjustments,
//! chips still on the table), the unmatched remainder is reported
//! as the residual instead of being silently invented or dropped;
//! the host can absorb it explicitly (see [`absorb_residual`]) or
//! act as the bank for every transfer (see [`host_bank`]).

use std::cmp::Reverse;
use std::collections::BinaryHeap;

/// One player's result for a game. `net_cents > 0` won money.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net {
    pub player_id: i64,
    pub net_cents: i64,
}

/// One payment: `from_player_id` pays `amount_cents` (always
/// positive) to `to_player_id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Transfer {
    pub from_player_id: i64,
    pub to_player_id: i64,
    pub amount_cents: i64,
}

/// The outcome of minimising a set of nets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settlement {
    pub transfers: Vec<Transfer>,
    /// Sum of the input nets. Zero when the game balances; the
    /// transfers then settle everyone exactly. Non-zero means
    /// that much value is unmatched: positive = winners are owed
    /// more than losers owe (money was added, e.g. a cash
    /// adjustment in a player's favour), negative = losers owe
    /// more than winners are owed (money left the pool, e.g. a
    /// tournament promo/house-fee slices, or chips still on the table).
    pub residual_cents: i64,
}

/// Greedy minimisation: repeatedly pair the largest remaining
/// debtor with the largest remaining creditor. Ties break by the
/// smaller player id first, so the same nets always produce the
/// same transfers in the same order. At most
/// `debtors + creditors - 1` transfers; zero nets never appear.
/// Duplicate player ids are combined first, so callers may pass
/// one row per entry.
pub fn minimise(nets: &[Net]) -> Settlement {
    let residual_cents = nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    // Combine duplicates, drop zeros, split debtors/creditors.
    let mut combined: Vec<Net> = Vec::new();
    for net in nets {
        match combined.iter_mut().find(|n| n.player_id == net.player_id) {
            Some(existing) => existing.net_cents = existing.net_cents.saturating_add(net.net_cents),
            None => combined.push(*net),
        }
    }
    // Max-heaps keyed by (amount, smaller id first).
    let mut debtors: BinaryHeap<(i64, Reverse<i64>)> = BinaryHeap::new();
    let mut creditors: BinaryHeap<(i64, Reverse<i64>)> = BinaryHeap::new();
    for net in combined {
        if net.net_cents < 0 {
            debtors.push((net.net_cents.saturating_neg(), Reverse(net.player_id)));
        } else if net.net_cents > 0 {
            creditors.push((net.net_cents, Reverse(net.player_id)));
        }
    }
    let mut transfers = Vec::new();
    while let (Some((owed, Reverse(debtor))), Some((due, Reverse(creditor)))) =
        (debtors.pop(), creditors.pop())
    {
        let amount = owed.min(due);
        if amount > 0 && debtor != creditor {
            transfers.push(Transfer {
                from_player_id: debtor,
                to_player_id: creditor,
                amount_cents: amount,
            });
        }
        if owed > amount {
            debtors.push((owed - amount, Reverse(debtor)));
        }
        if due > amount {
            creditors.push((due - amount, Reverse(creditor)));
        }
    }
    Settlement {
        transfers,
        residual_cents,
    }
}

/// Adjust the host's net so the set sums to zero: the host
/// absorbs the residual (covers promo/house-fee slices, keeps a rounding
/// remainder, …). Adds a host row when the host did not play.
/// Returns the adjusted nets; [`minimise`] on them has residual
/// zero. A zero residual returns the nets unchanged.
pub fn absorb_residual(nets: &[Net], host_player_id: i64) -> Vec<Net> {
    let residual: i64 = nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    let mut adjusted = nets.to_vec();
    if residual == 0 {
        return adjusted;
    }
    match adjusted.iter_mut().find(|n| n.player_id == host_player_id) {
        Some(host) => host.net_cents = host.net_cents.saturating_sub(residual),
        None => adjusted.push(Net {
            player_id: host_player_id,
            net_cents: residual.saturating_neg(),
        }),
    }
    adjusted
}

/// Host-is-bank transfers: every other player settles with the
/// host alone — winners are paid by the host, losers pay the
/// host. The host's own net (and any residual) stays with the
/// host, which is exactly the bank position: when the nets sum
/// to zero the host's net outflow equals what the host lost, and
/// when they do not, the host absorbs the difference. Ordered by
/// player id for a stable checklist. The host need not have
/// played.
pub fn host_bank(nets: &[Net], host_player_id: i64) -> Settlement {
    let residual_cents = nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    let mut combined: Vec<Net> = Vec::new();
    for net in nets {
        if net.player_id == host_player_id {
            continue;
        }
        match combined.iter_mut().find(|n| n.player_id == net.player_id) {
            Some(existing) => existing.net_cents = existing.net_cents.saturating_add(net.net_cents),
            None => combined.push(*net),
        }
    }
    combined.sort_by_key(|n| n.player_id);
    let transfers = combined
        .into_iter()
        .filter(|n| n.net_cents != 0)
        .map(|n| {
            if n.net_cents > 0 {
                Transfer {
                    from_player_id: host_player_id,
                    to_player_id: n.player_id,
                    amount_cents: n.net_cents,
                }
            } else {
                Transfer {
                    from_player_id: n.player_id,
                    to_player_id: host_player_id,
                    amount_cents: n.net_cents.saturating_neg(),
                }
            }
        })
        .collect();
    Settlement {
        transfers,
        residual_cents,
    }
}

/// Payment methods a roster handle can declare. Empty = no
/// handle recorded; `other` = free text shown as an instruction.
pub const PAYMENT_METHODS: [&str; 4] = ["", "paypal", "interac", "other"];

/// Extract the PayPal.Me username from a handle, if it looks like
/// one: a bare username, `paypal.me/name`, or a full
/// `https://www.paypal.me/name/…` URL. A bare username only
/// counts when the declared method is PayPal (an Interac email
/// must never become a PayPal link).
pub fn paypal_me_username(method: &str, handle: &str) -> Option<String> {
    let handle = handle.trim();
    if handle.is_empty() {
        return None;
    }
    let lower = handle.to_ascii_lowercase();
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| lower.strip_prefix(scheme))
        .unwrap_or(&lower);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let candidate = if let Some(after) = rest.strip_prefix("paypal.me/") {
        after.split('/').next().unwrap_or("")
    } else if method == "paypal" && !handle.contains(['/', '@', ' ']) {
        // Bare username, but keep the original casing.
        handle
    } else {
        return None;
    };
    let candidate = candidate.trim_matches('/');
    if candidate.is_empty()
        || candidate.len() > 64
        || !candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
    {
        return None;
    }
    Some(candidate.to_string())
}

/// PayPal.Me amount URL for a transfer, when the recipient's
/// handle resolves to a username. PayPal.Me accepts the amount
/// as a path segment (`paypal.me/name/25.50`).
pub fn paypal_me_url(method: &str, handle: &str, amount_cents: i64) -> Option<String> {
    let username = paypal_me_username(method, handle)?;
    if amount_cents <= 0 {
        return None;
    }
    Some(format!(
        "https://paypal.me/{username}/{}.{:02}",
        amount_cents / 100,
        amount_cents % 100
    ))
}

/// Plain-text payment instruction for a transfer recipient.
/// Interac e-Transfer has no prefilled deeplink, so the
/// instruction carries the handle to send to; PayPal handles get
/// the amount URL; anything else is shown verbatim. `None` when
/// no handle is recorded.
pub fn payment_instruction(
    method: &str,
    handle: &str,
    recipient_name: &str,
    amount_cents: i64,
) -> Option<String> {
    let handle = handle.trim();
    if handle.is_empty() {
        return None;
    }
    let amount = format!("${}.{:02}", amount_cents / 100, amount_cents.abs() % 100);
    if let Some(url) = paypal_me_url(method, handle, amount_cents) {
        return Some(format!("Pay {recipient_name} {amount} via PayPal: {url}"));
    }
    match method {
        "interac" => Some(format!(
            "Send {amount} to {recipient_name} by Interac e-Transfer to {handle}"
        )),
        "paypal" => Some(format!(
            "Pay {recipient_name} {amount} via PayPal to {handle}"
        )),
        _ => Some(format!("Pay {recipient_name} {amount} via {handle}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nets(rows: &[(i64, i64)]) -> Vec<Net> {
        rows.iter()
            .map(|(player_id, net_cents)| Net {
                player_id: *player_id,
                net_cents: *net_cents,
            })
            .collect()
    }

    fn t(from: i64, to: i64, amount: i64) -> Transfer {
        Transfer {
            from_player_id: from,
            to_player_id: to,
            amount_cents: amount,
        }
    }

    /// Every player's transfers net back to their result.
    fn assert_settles(rows: &[(i64, i64)], settlement: &Settlement) {
        for (player_id, net) in rows {
            let paid: i64 = settlement
                .transfers
                .iter()
                .filter(|x| x.from_player_id == *player_id)
                .map(|x| x.amount_cents)
                .sum();
            let received: i64 = settlement
                .transfers
                .iter()
                .filter(|x| x.to_player_id == *player_id)
                .map(|x| x.amount_cents)
                .sum();
            assert_eq!(
                received - paid,
                *net,
                "player {player_id} does not settle to their net"
            );
        }
    }

    #[test]
    fn zero_sum_minimises_largest_first() {
        // Ann +50, Ben -30, Cat -20: two transfers, largest debtor first.
        let rows = [(1, 5000), (2, -3000), (3, -2000)];
        let s = minimise(&nets(&rows));
        assert_eq!(s.residual_cents, 0);
        assert_eq!(s.transfers, vec![t(2, 1, 3000), t(3, 1, 2000)]);
        assert_settles(&rows, &s);
    }

    #[test]
    fn greedy_re_pairs_after_partial_payment() {
        // Debtors 60/40, creditors 50/50: 60 pays 50, then the
        // remaining 10 is no longer the largest debtor, so 40
        // pays the other creditor next (3 transfers, the greedy
        // bound for 2+2).
        let rows = [(1, -6000), (2, -4000), (3, 5000), (4, 5000)];
        let s = minimise(&nets(&rows));
        assert_eq!(
            s.transfers,
            vec![t(1, 3, 5000), t(2, 4, 4000), t(1, 4, 1000)]
        );
        assert_settles(&rows, &s);
    }

    #[test]
    fn ties_break_by_smaller_player_id_deterministically() {
        let rows = [(9, -1000), (3, -1000), (7, 1000), (2, 1000)];
        let s = minimise(&nets(&rows));
        assert_eq!(s.transfers, vec![t(3, 2, 1000), t(9, 7, 1000)]);
        // Input order does not change the output.
        let shuffled = [(2, 1000), (7, 1000), (3, -1000), (9, -1000)];
        assert_eq!(minimise(&nets(&shuffled)), s);
    }

    #[test]
    fn single_player_and_empty_and_zero_nets() {
        assert_eq!(minimise(&[]).transfers, vec![]);
        assert_eq!(minimise(&[]).residual_cents, 0);
        let s = minimise(&nets(&[(1, 0), (2, 0)]));
        assert_eq!(s.transfers, vec![]);
        // One winner, nobody to pay them: all residual.
        let s = minimise(&nets(&[(1, 2500)]));
        assert_eq!(s.transfers, vec![]);
        assert_eq!(s.residual_cents, 2500);
    }

    #[test]
    fn residual_is_reported_not_invented() {
        // Promo slice: winners owed 100, losers owe 120 in total
        // buy-ins but 20 left the pool, so nets sum to -20 and
        // only 100 can move between players.
        let rows = [(1, 6000), (2, 4000), (3, -12000)];
        let s = minimise(&nets(&rows));
        assert_eq!(s.residual_cents, -2000);
        assert_eq!(
            s.transfers.iter().map(|x| x.amount_cents).sum::<i64>(),
            10000
        );
        // Host absorbs: host (player 3) net rises by the residual
        // magnitude, then everyone settles exactly.
        let adjusted = absorb_residual(&nets(&rows), 3);
        let s = minimise(&adjusted);
        assert_eq!(s.residual_cents, 0);
        assert_settles(&[(1, 6000), (2, 4000), (3, -10000)], &s);
        // A non-playing host absorbs by joining the nets.
        let adjusted = absorb_residual(&nets(&rows), 99);
        assert!(adjusted
            .iter()
            .any(|n| n.player_id == 99 && n.net_cents == 2000));
        assert_eq!(minimise(&adjusted).residual_cents, 0);
    }

    #[test]
    fn duplicate_rows_combine() {
        let rows = [(1, 3000), (1, 2000), (2, -5000)];
        let s = minimise(&nets(&rows));
        assert_eq!(s.transfers, vec![t(2, 1, 5000)]);
    }

    #[test]
    fn host_bank_collapses_to_host() {
        // Host played and lost 10; Ann won 50, Ben lost 40.
        let rows = [(1, 1000), (2, 5000), (3, -4000), (4, -2000)];
        let s = host_bank(&nets(&rows), 1);
        assert_eq!(s.residual_cents, 0);
        assert_eq!(
            s.transfers,
            vec![t(1, 2, 5000), t(3, 1, 4000), t(4, 1, 2000)],
            "ordered by player id, host's own net stays with the host"
        );
        // Non-playing host with a residual absorbs it as bank.
        let rows = [(2, 5000), (3, -7000)];
        let s = host_bank(&nets(&rows), 1);
        assert_eq!(s.residual_cents, -2000);
        assert_eq!(s.transfers, vec![t(1, 2, 5000), t(3, 1, 7000)]);
    }

    #[test]
    fn paypal_me_handles_and_urls() {
        assert_eq!(
            paypal_me_url("paypal", "annpoker", 2550).as_deref(),
            Some("https://paypal.me/annpoker/25.50")
        );
        assert_eq!(
            paypal_me_url("", "https://www.paypal.me/AnnPoker/10", 1000).as_deref(),
            Some("https://paypal.me/annpoker/10.00"),
            "URL form counts whatever the declared method"
        );
        assert_eq!(
            paypal_me_url("interac", "ann@example.com", 1000),
            None,
            "an Interac email is never a PayPal link"
        );
        assert_eq!(paypal_me_url("paypal", "not a handle!", 1000), None);
        assert_eq!(paypal_me_url("paypal", "", 1000), None);
        assert_eq!(paypal_me_url("paypal", "ann", 0), None);
    }

    #[test]
    fn payment_instructions_by_method() {
        assert_eq!(
            payment_instruction("interac", "ann@example.com", "Ann", 2550).as_deref(),
            Some("Send $25.50 to Ann by Interac e-Transfer to ann@example.com")
        );
        assert_eq!(
            payment_instruction("paypal", "annpoker", "Ann", 2550).as_deref(),
            Some("Pay Ann $25.50 via PayPal: https://paypal.me/annpoker/25.50")
        );
        assert_eq!(
            payment_instruction("other", "cash at the door", "Ann", 500).as_deref(),
            Some("Pay Ann $5.00 via cash at the door")
        );
        assert_eq!(payment_instruction("", "", "Ann", 500), None);
    }
}
