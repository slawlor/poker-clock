//! Settle-up math: turn per-player nets into who-pays-whom
//! transfers. Pure functions over i64 cents; persistence and HTTP
//! live in `api::settle`.
//!
//! A net is what a player won: positive = the game owes them,
//! negative = they owe the game. When the nets sum to zero the
//! minimised transfers settle everyone exactly. When they do not
//! (tournament promo/house-fee/event-credit slices leaving the pool, cash adjustments,
//! chips still on the table), the unmatched remainder is reported
//! as the residual instead of being silently invented or dropped;
//! the host can absorb it explicitly (see [`absorb_residual`]) or
//! act as the bank for every transfer (see [`host_bank`]). One
//! slice is special: withheld event credit is a persistent host
//! liability (player balances claim it), so even plain minimised
//! settle-up routes that amount to the host via [`absorb_amount`]
//! and only the promo/house remainder stays residual.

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
    /// tournament promo/house-fee/event-credit slices, or chips still on the table).
    pub residual_cents: i64,
}

/// Largest-first greedy pairing over already-combined nets:
/// repeatedly pair the largest remaining debtor with the largest
/// remaining creditor. Ties break by the smaller player id
/// first, so the same nets always produce the same transfers in
/// the same order.
fn greedy_transfers(combined: &[Net]) -> Vec<Transfer> {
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
    transfers
}

/// Nonzero-net count up to which [`minimise`] partitions the
/// field exactly (see below). 2^18 subset sums is trivial; the
/// partition search only walks zero-sum subsets, which are rare
/// in real money amounts.
const EXACT_MINIMISE_MAX: usize = 18;

/// Fewest-transfers minimisation. Duplicate player ids are
/// combined first and zero nets dropped, so callers may pass one
/// row per entry.
///
/// Plain largest-first greedy is *not* always minimal: debtors
/// 30/30/40 against creditors 60/40 greedily takes 4 transfers,
/// while 30+30→60 and 40→40 takes 3. So for up to
/// [`EXACT_MINIMISE_MAX`] nonzero nets this partitions the field
/// into the maximum number of zero-sum groups (a group of k
/// settles in k−1 transfers, and no solution beats
/// `players − groups`), which is provably the fewest transfers.
/// A nonzero residual joins as a dummy player owed/owing the
/// remainder; transfers to/from the dummy are dropped, leaving
/// the unmatched remainder as the residual. Larger fields fall
/// back to exact-match and exact-subset pre-passes over the
/// greedy pairing, which still finds the common improvements
/// without an exponential search.
///
/// Output order is deterministic: amount descending, then payer
/// id, then recipient id.
pub fn minimise(nets: &[Net]) -> Settlement {
    let residual_cents = nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    let mut combined: Vec<Net> = Vec::new();
    for net in nets {
        match combined.iter_mut().find(|n| n.player_id == net.player_id) {
            Some(existing) => existing.net_cents = existing.net_cents.saturating_add(net.net_cents),
            None => combined.push(*net),
        }
    }
    combined.retain(|n| n.net_cents != 0);
    combined.sort_by_key(|n| n.player_id);
    let mut transfers = exact_transfers(&combined, residual_cents)
        .unwrap_or_else(|| improved_greedy_transfers(&combined));
    transfers.sort_by(|a, b| {
        b.amount_cents
            .cmp(&a.amount_cents)
            .then_with(|| a.from_player_id.cmp(&b.from_player_id))
            .then_with(|| a.to_player_id.cmp(&b.to_player_id))
    });
    Settlement {
        transfers,
        residual_cents,
    }
}

/// Exact partition into the most zero-sum groups, or `None` when
/// the field is too large (or saturation made the sums
/// unrepresentable) and the caller should use the greedy path.
fn exact_transfers(combined: &[Net], residual_cents: i64) -> Option<Vec<Transfer>> {
    // Items: (player_id, net). The residual dummy uses an id no
    // real player can have in this list.
    let mut items: Vec<(i64, i64)> = combined
        .iter()
        .map(|n| (n.player_id, n.net_cents))
        .collect();
    let dummy_id = i64::MIN;
    if items.iter().any(|(id, _)| *id == dummy_id) {
        return None;
    }
    if residual_cents != 0 {
        items.push((dummy_id, residual_cents.checked_neg()?));
    }
    if items.is_empty() {
        return Some(Vec::new());
    }
    if items.len() > EXACT_MINIMISE_MAX {
        return None;
    }
    // i128 sums: crafted extremes must not wrap into a false
    // zero-sum group.
    if items.iter().map(|(_, net)| *net as i128).sum::<i128>() != 0 {
        return None;
    }
    let n = items.len();
    let mut subset_sum = vec![0i128; 1 << n];
    for mask in 1..(1usize << n) {
        let bit = mask.trailing_zeros() as usize;
        subset_sum[mask] = subset_sum[mask & !(1 << bit)] + items[bit].1 as i128;
    }
    let zero_masks: Vec<usize> = (1..(1 << n))
        .filter(|&mask| subset_sum[mask] == 0)
        .collect();
    // Pathological fields (many equal amounts) can have a huge
    // number of zero-sum subsets; the exact-match pre-pass in
    // the greedy path settles those optimally anyway.
    if zero_masks.len() > 20_000 {
        return None;
    }
    // dp[mask] = (most groups mask partitions into, first group).
    // Only masks reachable by removing zero-sum groups are
    // visited; recursion always removes a group containing the
    // lowest set bit, so each partition is considered once.
    fn solve(
        mask: usize,
        zero_masks: &[usize],
        items: &[(i64, i64)],
        dp: &mut std::collections::HashMap<usize, (usize, usize)>,
    ) -> (usize, usize) {
        if mask == 0 {
            return (0, 0);
        }
        if let Some(&cached) = dp.get(&mask) {
            return cached;
        }
        let lowest = 1usize << mask.trailing_zeros();
        let mut best: Option<(usize, usize)> = None;
        for &group in zero_masks {
            if group & lowest == 0 || group & !mask != 0 {
                continue;
            }
            let (rest_groups, _) = solve(mask & !group, zero_masks, items, dp);
            let candidate = (rest_groups + 1, group);
            let better = match best {
                None => true,
                Some((best_groups, best_group)) => {
                    candidate.0 > best_groups
                        || (candidate.0 == best_groups
                            && group_key(items, candidate.1) < group_key(items, best_group))
                }
            };
            if better {
                best = Some(candidate);
            }
        }
        // The whole mask is zero-sum by construction (the caller
        // only recurses on zero-sum remainders), so a group
        // always exists.
        let best = best.expect("zero-sum mask partitions");
        dp.insert(mask, best);
        best
    }
    fn group_key(items: &[(i64, i64)], mask: usize) -> Vec<i64> {
        // Smaller groups first, then smaller player ids: the
        // deterministic tie-break between equally minimal
        // partitions.
        let mut ids: Vec<i64> = (0..items.len())
            .filter(|&i| mask & (1 << i) != 0)
            .map(|i| items[i].0)
            .collect();
        ids.sort_unstable();
        let mut key = vec![ids.len() as i64];
        key.extend(ids);
        key
    }
    let mut dp = std::collections::HashMap::new();
    let mut mask = (1 << n) - 1;
    let mut transfers = Vec::new();
    while mask != 0 {
        let (_, group) = solve(mask, &zero_masks, &items, &mut dp);
        let group_nets: Vec<Net> = (0..n)
            .filter(|&i| group & (1 << i) != 0 && items[i].0 != dummy_id)
            .map(|i| Net {
                player_id: items[i].0,
                net_cents: items[i].1,
            })
            .collect();
        // Within an indecomposable zero-sum group greedy takes
        // exactly size−1 transfers; with the dummy removed the
        // group's real transfers still settle everyone the dummy
        // does not absorb.
        transfers.extend(
            greedy_transfers(&group_nets)
                .into_iter()
                .filter(|t| t.from_player_id != dummy_id && t.to_player_id != dummy_id),
        );
        mask &= !group;
    }
    Some(transfers)
}

/// Greedy pairing with exact-match and exact-subset pre-passes,
/// for fields too large for the exact partition. Each pre-pass
/// settles a creditor (or debtor) in full with a subset of the
/// other side summing exactly to them — the shape greedy misses
/// (30+30→60) — then the remainder pairs greedily.
fn improved_greedy_transfers(combined: &[Net]) -> Vec<Transfer> {
    let mut remaining: Vec<Net> = combined.to_vec();
    let mut transfers = Vec::new();
    // Exact subsets of up to 4 on the paying side. Search is
    // bounded and deterministic (largest target first, smaller
    // ids first); anything it misses still settles greedily.
    loop {
        let mut settled = false;
        let mut targets: Vec<Net> = remaining.clone();
        targets.sort_by(|a, b| {
            b.net_cents
                .unsigned_abs()
                .cmp(&a.net_cents.unsigned_abs())
                .then_with(|| a.player_id.cmp(&b.player_id))
        });
        for target in targets {
            let payers: Vec<Net> = remaining
                .iter()
                .copied()
                .filter(|n| {
                    n.player_id != target.player_id
                        && (n.net_cents < 0) != (target.net_cents < 0)
                        && n.net_cents.unsigned_abs() <= i64::MAX as u64
                })
                .collect();
            if let Some(subset) = exact_subset(&payers, target.net_cents.unsigned_abs()) {
                for payer in &subset {
                    let (from, to) = if target.net_cents > 0 {
                        (payer.player_id, target.player_id)
                    } else {
                        (target.player_id, payer.player_id)
                    };
                    transfers.push(Transfer {
                        from_player_id: from,
                        to_player_id: to,
                        amount_cents: payer.net_cents.unsigned_abs() as i64,
                    });
                }
                let done: std::collections::HashSet<i64> = subset
                    .iter()
                    .map(|n| n.player_id)
                    .chain([target.player_id])
                    .collect();
                remaining.retain(|n| !done.contains(&n.player_id));
                settled = true;
                break;
            }
        }
        if !settled {
            break;
        }
    }
    transfers.extend(greedy_transfers(&remaining));
    transfers
}

/// A subset of `payers` (size 1..=4, each used once) whose
/// magnitudes sum exactly to `target`, preferring smaller
/// subsets then smaller player ids. `None` when no small subset
/// matches.
fn exact_subset(payers: &[Net], target: u64) -> Option<Vec<Net>> {
    fn search(
        payers: &[Net],
        start: usize,
        slots: usize,
        remaining: i128,
        chosen: &mut Vec<Net>,
    ) -> bool {
        if remaining == 0 {
            return !chosen.is_empty();
        }
        if slots == 0 || remaining < 0 {
            return false;
        }
        for i in start..payers.len() {
            chosen.push(payers[i]);
            if search(
                payers,
                i + 1,
                slots - 1,
                remaining - payers[i].net_cents.unsigned_abs() as i128,
                chosen,
            ) {
                return true;
            }
            chosen.pop();
        }
        false
    }
    let mut sorted: Vec<Net> = payers.to_vec();
    sorted.sort_by_key(|n| n.player_id);
    for slots in 1..=4.min(sorted.len()) {
        let mut chosen = Vec::new();
        if search(&sorted, 0, slots, target as i128, &mut chosen) {
            return Some(chosen);
        }
    }
    None
}

/// Credit `amount_cents` to the host's net (host net += amount),
/// adding a host row when the host did not play. This is how a
/// slice that left the pool but is still owed by the host —
/// withheld event credit, which player balances claim — is
/// collected in settle-up: the losers' payments route that much
/// extra to the host, who then holds the cash backing the
/// balances. A zero amount returns the nets unchanged (in
/// particular, no host row is invented).
pub fn absorb_amount(nets: &[Net], host_player_id: i64, amount_cents: i64) -> Vec<Net> {
    let mut adjusted = nets.to_vec();
    if amount_cents == 0 {
        return adjusted;
    }
    match adjusted.iter_mut().find(|n| n.player_id == host_player_id) {
        Some(host) => host.net_cents = host.net_cents.saturating_add(amount_cents),
        None => adjusted.push(Net {
            player_id: host_player_id,
            net_cents: amount_cents,
        }),
    }
    adjusted
}

/// Adjust the host's net so the set sums to zero: the host
/// absorbs the whole residual (covers promo/house-fee/event-credit
/// slices, keeps a rounding remainder, …). Adds a host row when
/// the host did not play. Returns the adjusted nets; [`minimise`]
/// on them has residual zero. A zero residual returns the nets
/// unchanged.
pub fn absorb_residual(nets: &[Net], host_player_id: i64) -> Vec<Net> {
    let residual: i64 = nets
        .iter()
        .fold(0i64, |acc, n| acc.saturating_add(n.net_cents));
    absorb_amount(nets, host_player_id, residual.saturating_neg())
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
/// must never become a PayPal link), and a `paypal.me/…` handle
/// declared as another method (Interac, other) is not turned
/// into a PayPal link either — the declared method wins. With no
/// method declared, a `paypal.me/…` handle speaks for itself.
pub fn paypal_me_username(method: &str, handle: &str) -> Option<String> {
    let handle = handle.trim();
    if handle.is_empty() || matches!(method, "interac" | "other") {
        return None;
    }
    let lower = handle.to_ascii_lowercase();
    let rest = ["https://", "http://"]
        .iter()
        .find_map(|scheme| lower.strip_prefix(scheme))
        .unwrap_or(&lower);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let candidate = if let Some(after) = rest.strip_prefix("paypal.me/") {
        // Drop any path, query or fragment after the username.
        after
            .split(['/', '?', '#'])
            .next()
            .unwrap_or("")
            .to_string()
    } else if method == "paypal" && !handle.contains(['/', '@', ' ', '?', '#']) {
        // Bare username, but keep the original casing.
        handle.to_string()
    } else {
        return None;
    };
    let candidate = candidate.trim_matches('/');
    if candidate.is_empty()
        || candidate.len() > 64
        || !candidate
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        || !candidate
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
        || !candidate
            .chars()
            .last()
            .is_some_and(|c| c.is_ascii_alphanumeric())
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
    let magnitude = amount_cents.unsigned_abs();
    let amount = format!(
        "{}${}.{:02}",
        if amount_cents < 0 { "-" } else { "" },
        magnitude / 100,
        magnitude % 100
    );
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
    fn absorb_amount_collects_withheld_credit_only() {
        // Nets summing to -$45: $15 withheld event credit plus
        // $30 promo (e.g. three $100 entries withholding $5
        // credit + $10 promo each, winner net +$155). Credit-only absorb
        // routes the $15 to the host; the $30 promo stays
        // residual, not owed between players.
        let rows = [(1, 15500), (2, -10000), (3, -10000)];
        // Host played (Ann): her net rises by the withheld $15
        // and she receives it; the $30 promo stays unmatched.
        let adjusted = absorb_amount(&nets(&rows), 1, 1500);
        assert_eq!(adjusted[0].net_cents, 17000);
        let s = minimise(&adjusted);
        assert_eq!(s.residual_cents, -3000, "promo only");
        assert_eq!(
            s.transfers.iter().map(|x| x.amount_cents).sum::<i64>(),
            17000
        );
        // Host did not play: a host row joins and collects $15,
        // so transfers total $15 more than plain minimised.
        let plain = minimise(&nets(&rows));
        let s = minimise(&absorb_amount(&nets(&rows), 99, 1500));
        assert_eq!(s.residual_cents, -3000);
        assert_eq!(
            s.transfers.iter().map(|x| x.amount_cents).sum::<i64>(),
            plain.transfers.iter().map(|x| x.amount_cents).sum::<i64>() + 1500
        );
        assert_eq!(
            s.transfers
                .iter()
                .filter(|x| x.to_player_id == 99)
                .map(|x| x.amount_cents)
                .sum::<i64>(),
            1500,
            "host receives exactly the withheld credit"
        );
        // Zero amount invents no host row.
        assert_eq!(absorb_amount(&nets(&rows), 99, 0), nets(&rows));
    }

    #[test]
    fn absorb_amount_is_not_capped_at_the_residual() {
        // Mixed night: withheld credit $15, but a cash adjustment
        // in a player's favour offsets most of it, so the raw
        // residual is only -$5. The host's net still rises by the
        // full $15 of credit (not capped at $5); the remaining
        // +$10 residual is the cash adjustment, reported rather
        // than netted against the credit.
        let rows = [(1, 15500), (2, -10000), (3, -6000)];
        let adjusted = absorb_amount(&nets(&rows), 99, 1500);
        assert_eq!(
            adjusted
                .iter()
                .find(|n| n.player_id == 99)
                .unwrap()
                .net_cents,
            1500
        );
        let s = minimise(&adjusted);
        assert_eq!(s.residual_cents, 1000);
        assert_eq!(
            s.transfers.iter().map(|x| x.amount_cents).sum::<i64>(),
            16000,
            "every debtor pays in full; the +$10 residual is unmatched"
        );
    }

    #[test]
    fn absorb_all_and_host_bank_collect_credit_once() {
        // Same credit+promo nets: absorb-all and host-bank
        // already route the whole residual (credit included) to
        // the host, so they must not add the credit again.
        let rows = [(1, 15500), (2, -10000), (3, -10000)];
        let s = minimise(&absorb_residual(&nets(&rows), 99));
        assert_eq!(s.residual_cents, 0);
        assert_settles(&[(1, 15500), (2, -10000), (3, -10000), (99, 4500)], &s);
        let s = host_bank(&nets(&rows), 99);
        assert_eq!(s.residual_cents, -4500);
        assert_eq!(
            s.transfers,
            vec![t(99, 1, 15500), t(2, 99, 10000), t(3, 99, 10000)],
            "bank keeps the whole $45 residual, credit included once"
        );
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
    fn exact_partition_beats_greedy_counterexample() {
        // Audit counterexample: debtors 30/30/40, creditors
        // 60/40. Greedy takes 4 transfers; the optimum is 3
        // (30+30→60, 40→40).
        let rows = [(1, -3000), (2, -3000), (3, -4000), (4, 6000), (5, 4000)];
        let s = minimise(&nets(&rows));
        assert_eq!(s.transfers.len(), 3, "{:?}", s.transfers);
        assert_settles(&rows, &s);
        // Deterministic regardless of input order.
        let shuffled = [(5, 4000), (3, -4000), (4, 6000), (2, -3000), (1, -3000)];
        assert_eq!(minimise(&nets(&shuffled)), s);
    }

    #[test]
    fn exact_partition_with_residual() {
        // Residual -20 (money left the pool): debtors 30/30/40,
        // creditors 60/20. Optimum pairs 30+30→60 and leaves 20
        // of the 40 debtor unmatched (the residual): 3 transfers.
        let rows = [(1, -3000), (2, -3000), (3, -4000), (4, 6000), (5, 2000)];
        let s = minimise(&nets(&rows));
        assert_eq!(s.residual_cents, -2000);
        assert_eq!(s.transfers.len(), 3, "{:?}", s.transfers);
        assert_eq!(
            s.transfers.iter().map(|x| x.amount_cents).sum::<i64>(),
            8000
        );
    }

    #[test]
    fn large_field_subset_prepass_still_improves() {
        // 22 nonzero nets: past the exact cap. The 30/30/40 vs
        // 60/40 core plus nine exact 10/10 pairs. Greedy alone
        // would spend 4 on the core; the subset pre-pass finds
        // 30+30→60, so the total is 3 + 9.
        let mut rows = vec![(1, -3000), (2, -3000), (3, -4000), (4, 6000), (5, 4000)];
        for i in 0..9 {
            rows.push((10 + i * 2, -1000));
            rows.push((11 + i * 2, 1000));
        }
        let s = minimise(&nets(&rows));
        assert_eq!(s.transfers.len(), 12, "{:?}", s.transfers);
        assert_settles(&rows, &s);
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
            "URL form counts when no method is declared"
        );
        assert_eq!(
            paypal_me_url("interac", "paypal.me/annpoker", 1000),
            None,
            "a declared Interac method never becomes a PayPal link"
        );
        assert_eq!(paypal_me_url("other", "paypal.me/annpoker", 1000), None);
        assert_eq!(
            paypal_me_url("paypal", "paypal.me/annpoker?x=1", 1000).as_deref(),
            Some("https://paypal.me/annpoker/10.00"),
            "query strings are dropped, not rejected"
        );
        assert_eq!(paypal_me_url("paypal", "paypal.me/ann.", 1000), None);
        assert_eq!(paypal_me_url("paypal", ".ann", 1000), None);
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
        assert_eq!(
            payment_instruction("other", "cash", "Ann", -50).as_deref(),
            Some("Pay Ann -$0.50 via cash"),
            "negative amounts keep their sign"
        );
    }
}
