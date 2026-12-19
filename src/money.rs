//! Prize-pool, payout and points math. Pure functions, unit-tested.

use serde_json::Value;
use std::collections::BTreeMap;

/// Rebuild the undrawn envelopes from funded entries and the knockout ledger.
/// Only unclaimed standard envelopes may be combined into new prize sets.
pub fn mystery_pool(
    base: i64,
    prizes: &[i64],
    entries: i64,
    paid: &[i64],
) -> Result<BTreeMap<i64, i64>, &'static str> {
    if base < 2 {
        return Err("Mystery bounties require at least two cents per entry");
    }
    let pair = [
        base / 2,
        base.checked_add(base - base / 2)
            .ok_or("Bounty too large")?,
    ];
    let prizes = if prizes.is_empty() { &pair[..] } else { prizes };
    let varied = prizes.iter().filter(|&&p| p != base).count() as i64;
    let size = prizes.len() as i64;
    if varied == 0
        || prizes.iter().any(|&p| p <= 0)
        || prizes.iter().map(|&p| i128::from(p)).sum::<i128>()
            != i128::from(base) * i128::from(size)
    {
        return Err("Use different positive mystery prizes averaging the bounty per entry");
    }
    let invalid = "Draws do not match the funded mystery pool";
    if paid.len() as i64 > entries {
        return Err(invalid);
    }
    let standard_paid = paid.iter().filter(|&&p| p == base).count() as i64;
    let sets = (entries / size).min((entries - standard_paid) / varied);
    let mut pool = BTreeMap::from([(base, entries - sets * size)]);
    for &amount in prizes {
        *pool.entry(amount).or_default() += sets;
    }
    for amount in paid {
        let count = pool.get_mut(amount).ok_or(invalid)?;
        if *count == 0 {
            return Err(invalid);
        }
        *count -= 1;
    }
    pool.retain(|_, count| *count > 0);
    Ok(pool)
}

/// Number of places paid and their percentages for the "auto" payout table.
/// Roughly top ~15% of the field paid, standard home-game / small-field shape.
pub fn auto_payout_percents(entries: i64) -> Vec<f64> {
    match entries {
        i64::MIN..=1 => vec![100.0],
        2..=6 => vec![65.0, 35.0],
        7..=9 => vec![50.0, 30.0, 20.0],
        10..=14 => vec![45.0, 27.0, 18.0, 10.0],
        15..=19 => vec![40.0, 24.0, 16.0, 12.0, 8.0],
        20..=29 => vec![38.0, 23.0, 15.0, 10.0, 8.0, 6.0],
        30..=39 => vec![36.0, 22.0, 14.0, 10.0, 7.0, 6.0, 5.0],
        40..=59 => vec![33.0, 20.0, 13.0, 9.0, 7.0, 6.0, 5.0, 4.0, 3.0],
        60..=79 => vec![
            30.0, 18.0, 12.0, 9.0, 7.0, 6.0, 5.0, 4.0, 3.0, 2.5, 2.0, 1.5,
        ],
        80..=100 => vec![
            28.0, 17.0, 11.0, 8.5, 6.5, 5.5, 4.5, 4.0, 3.5, 3.0, 2.5, 2.0, 1.5, 1.5, 1.0,
        ],
        _ => {
            // Large field: pay top 15%, weights decaying as 1/sqrt(place),
            // with a winner's premium. Normalized to 100.
            let places = ((entries as f64) * 0.15).ceil() as usize;
            let mut weights: Vec<f64> = (1..=places).map(|p| 1.0 / (p as f64).sqrt()).collect();
            weights[0] *= 1.6;
            if places > 1 {
                weights[1] *= 1.25;
            }
            let total: f64 = weights.iter().sum();
            weights.iter().map(|w| w / total * 100.0).collect()
        }
    }
}

/// Percents to use for a tournament given its payout-structure JSON config
/// and the number of entries (buy-ins + re-entries).
pub fn payout_percents(config: &Value, entries: i64) -> Vec<f64> {
    let mode = config
        .get("mode")
        .and_then(|m| m.as_str())
        .unwrap_or("auto");
    if mode == "custom" {
        if let Some(arr) = config.get("percents").and_then(|p| p.as_array()) {
            let percents: Vec<f64> = arr.iter().filter_map(|v| v.as_f64()).collect();
            if !percents.is_empty() {
                // Never pay more places than there are entries.
                let n = percents.len().min(entries.max(1) as usize);
                let mut p: Vec<f64> = percents.into_iter().take(n).collect();
                let sum: f64 = p.iter().sum();
                if sum > 0.0 {
                    for x in p.iter_mut() {
                        *x = *x / sum * 100.0;
                    }
                }
                return p;
            }
        }
    }
    auto_payout_percents(entries)
}

/// Split `prize_pool_cents` into payouts by place. Each payout is rounded to
/// the nearest dollar; any rounding remainder goes to 1st place so the sum
/// always equals the prize pool exactly.
pub fn compute_payouts(prize_pool_cents: i64, percents: &[f64]) -> Vec<i64> {
    if prize_pool_cents <= 0 || percents.is_empty() {
        return vec![0; percents.len()];
    }
    let mut payouts: Vec<i64> = percents
        .iter()
        .map(|p| {
            let raw = prize_pool_cents as f64 * p / 100.0;
            (raw / 100.0).round() as i64 * 100
        })
        .collect();
    let diff = prize_pool_cents - payouts.iter().sum::<i64>();
    payouts[0] += diff;
    payouts
}

/// Points for a finish, per the JSON formula config.
///
/// - `{"type":"sqrt","base":10,"participation":1}`:
///   participation + round(base * sqrt(entries / place))
/// - `{"type":"inverse","participation":1}`:
///   participation + (entries - place + 1)
/// - `{"type":"table","points":[100,70,50],"participation":1}`:
///   participation + table[place-1] (0 beyond the table)
/// - `{"type":"linear","first":50,"decay":5,"participation":1}`:
///   participation + max(0, first - decay*(place-1))
pub fn points_for(config: &Value, entries: i64, place: i64) -> f64 {
    if entries <= 0 || place <= 0 {
        return 0.0;
    }
    let participation = config
        .get("participation")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);
    let kind = config
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("sqrt");
    let earned = match kind {
        "inverse" => (entries - place + 1).max(0) as f64,
        "table" => config
            .get("points")
            .and_then(|p| p.as_array())
            .and_then(|arr| arr.get((place - 1) as usize))
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0),
        "linear" => {
            let first = config.get("first").and_then(|v| v.as_f64()).unwrap_or(50.0);
            let decay = config.get("decay").and_then(|v| v.as_f64()).unwrap_or(5.0);
            (first - decay * (place - 1) as f64).max(0.0)
        }
        _ => {
            // "sqrt" and anything unrecognized
            let base = config.get("base").and_then(|v| v.as_f64()).unwrap_or(10.0);
            (base * ((entries as f64) / (place as f64)).sqrt()).round()
        }
    };
    participation + earned
}

/// Prize pool, bounty pool and promo-jackpot total from entry aggregates.
/// Bounty and promo portions are carved out of each buy-in / re-entry only
/// (rebuys and add-ons contribute their full amount to the prize pool).
/// Example: "$70+$25/$5 Bounty" — of each $100 entry, $70 is prize
/// pool, $25 bounty, $5 Promotions Jackpot.
pub fn pools(
    total_entry_amount_cents: i64,
    buyins_and_reentries: i64,
    bounty_cents: i64,
    promo_cents: i64,
) -> (i64, i64, i64) {
    let entries = buyins_and_reentries.max(0);
    let bounty_pool = bounty_cents.max(0) * entries;
    let promo_pool = promo_cents.max(0) * entries;
    let prize_pool = (total_entry_amount_cents - bounty_pool - promo_pool).max(0);
    (prize_pool, bounty_pool, promo_pool)
}

/// Independent Chip Model (Malmuth–Harville) equities in cents, as
/// floats. `stacks` are the remaining players' chip counts and
/// `payouts_cents` the prizes for the places still in play (1st first;
/// missing places pay 0). Each player's chance of taking the next place
/// is proportional to their stack, recursively. Exact subset DP, so it
/// is capped at 12 players — beyond a final table the caller should ask
/// for fewer stacks. Returns None for empty/zero stacks or >12 players.
pub fn icm_equities(stacks: &[i64], payouts_cents: &[i64]) -> Option<Vec<f64>> {
    let n = stacks.len();
    if n == 0 || n > 12 || stacks.iter().any(|s| *s < 0) || stacks.iter().sum::<i64>() <= 0 {
        return None;
    }
    let payout = |place: usize| payouts_cents.get(place).copied().unwrap_or(0) as f64;
    // memo[mask] = equities for the players in `mask`, competing for the
    // next place = n - popcount(mask) (0-based).
    let mut memo: std::collections::HashMap<u32, Vec<f64>> = std::collections::HashMap::new();
    fn solve(
        mask: u32,
        stacks: &[i64],
        payout: &dyn Fn(usize) -> f64,
        memo: &mut std::collections::HashMap<u32, Vec<f64>>,
    ) -> Vec<f64> {
        if let Some(hit) = memo.get(&mask) {
            return hit.clone();
        }
        let n = stacks.len();
        let remaining: Vec<usize> = (0..n).filter(|i| mask & (1 << i) != 0).collect();
        let place = n - remaining.len();
        let mut equities = vec![0.0; n];
        if remaining.len() == 1 {
            equities[remaining[0]] = payout(place);
        } else {
            let total: i64 = remaining.iter().map(|i| stacks[*i]).sum();
            for &i in &remaining {
                let p_first = if total > 0 {
                    stacks[i] as f64 / total as f64
                } else {
                    1.0 / remaining.len() as f64
                };
                equities[i] += p_first * payout(place);
                let rest = solve(mask & !(1 << i), stacks, payout, memo);
                for &j in &remaining {
                    if j != i {
                        equities[j] += p_first * rest[j];
                    }
                }
            }
        }
        memo.insert(mask, equities.clone());
        equities
    }
    let full = (1u32 << n) - 1;
    Some(solve(full, stacks, &payout, &mut memo))
}

/// Round float equities to whole dollars that sum exactly to
/// `total_cents` (remainder to the largest equity). Falls back to cents
/// when the total is not a whole number of dollars.
pub fn round_equities(equities: &[f64], total_cents: i64) -> Vec<i64> {
    if equities.is_empty() {
        return Vec::new();
    }
    let unit = if total_cents % 100 == 0 { 100 } else { 1 };
    let mut rounded: Vec<i64> = equities
        .iter()
        .map(|e| (e / unit as f64).round() as i64 * unit)
        .collect();
    let diff = total_cents - rounded.iter().sum::<i64>();
    if diff != 0 {
        let biggest = equities
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
            .unwrap_or(0);
        rounded[biggest] += diff;
    }
    rounded
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mystery_sets_preserve_paid_prizes_when_entries_change() {
        let prizes = [1000, 1000, 2000, 6000];
        let pool = |n, paid: &[i64]| mystery_pool(2500, &prizes, n, paid);
        assert_eq!(
            pool(4, &[]).unwrap(),
            BTreeMap::from([(1000, 2), (2000, 1), (6000, 1)])
        );
        assert_eq!(pool(4, &[2500]).unwrap(), BTreeMap::from([(2500, 3)]));
        assert_eq!(pool(5, &[2500]).unwrap(), pool(4, &[]).unwrap());
        assert!(pool(5, &[6000, 6000]).is_err());
        assert!(pool(4, &[5000]).is_err());
        assert!(mystery_pool(2500, &[0, 5000], 2, &[]).is_err());
        assert!(mystery_pool(2500, &[2000, 2900], 2, &[]).is_err());
        assert_eq!(
            mystery_pool(2501, &[], 2, &[]).unwrap(),
            BTreeMap::from([(1250, 1), (3752, 1)])
        );
        assert_eq!(
            mystery_pool(25, &[10, 25, 40], 6, &[25, 25, 40]).unwrap(),
            BTreeMap::from([(10, 2), (40, 1)])
        );
    }
    use serde_json::json;

    #[test]
    fn auto_table_shapes() {
        assert_eq!(auto_payout_percents(1), vec![100.0]);
        assert_eq!(auto_payout_percents(6), vec![65.0, 35.0]);
        assert_eq!(auto_payout_percents(9).len(), 3);
        assert_eq!(auto_payout_percents(14).len(), 4);
        assert_eq!(auto_payout_percents(19).len(), 5);
        assert_eq!(auto_payout_percents(29).len(), 6);
        assert_eq!(auto_payout_percents(100).len(), 15);
        for n in [2, 6, 9, 14, 19, 29, 39, 59, 79, 100, 150, 400] {
            let p = auto_payout_percents(n);
            let sum: f64 = p.iter().sum();
            assert!((sum - 100.0).abs() < 0.01, "n={n} sum={sum}");
            // Monotonically non-increasing.
            assert!(p.windows(2).all(|w| w[0] >= w[1]), "n={n} not monotonic");
        }
    }

    #[test]
    fn payouts_sum_to_pool_and_round_to_dollars() {
        let percents = auto_payout_percents(12);
        let payouts = compute_payouts(123_456, &percents);
        assert_eq!(payouts.iter().sum::<i64>(), 123_456);
        // All but 1st are whole dollars.
        assert!(payouts[1..].iter().all(|p| p % 100 == 0));
        // 45% of $1234.56 = $555.55 -> $556 before remainder adjustment.
        assert!((payouts[0] - 55_600).abs() <= 200);
    }

    #[test]
    fn payouts_exact_split() {
        let payouts = compute_payouts(100_000, &[65.0, 35.0]);
        assert_eq!(payouts, vec![65_000, 35_000]);
    }

    #[test]
    fn payouts_zero_pool() {
        assert_eq!(compute_payouts(0, &[50.0, 50.0]), vec![0, 0]);
    }

    #[test]
    fn custom_percents_normalized_and_capped() {
        let cfg = json!({"mode":"custom","percents":[50,30,20]});
        assert_eq!(payout_percents(&cfg, 10), vec![50.0, 30.0, 20.0]);
        // Only 2 entries: pay 2 places, renormalized.
        let p = payout_percents(&cfg, 2);
        assert_eq!(p.len(), 2);
        assert!((p.iter().sum::<f64>() - 100.0).abs() < 0.001);
        // Non-100 sums are normalized.
        let cfg2 = json!({"mode":"custom","percents":[2,1,1]});
        assert_eq!(payout_percents(&cfg2, 10), vec![50.0, 25.0, 25.0]);
    }

    #[test]
    fn points_sqrt() {
        let cfg = json!({"type":"sqrt","base":10,"participation":1});
        // 16 entries: 1st = 1 + round(10*4) = 41; 4th = 1 + round(10*2) = 21;
        // 16th = 1 + round(10*1) = 11.
        assert_eq!(points_for(&cfg, 16, 1), 41.0);
        assert_eq!(points_for(&cfg, 16, 4), 21.0);
        assert_eq!(points_for(&cfg, 16, 16), 11.0);
    }

    #[test]
    fn points_inverse() {
        let cfg = json!({"type":"inverse","participation":1});
        assert_eq!(points_for(&cfg, 10, 1), 11.0);
        assert_eq!(points_for(&cfg, 10, 10), 2.0);
    }

    #[test]
    fn points_table() {
        let cfg = json!({"type":"table","points":[100,70,50,30],"participation":2});
        assert_eq!(points_for(&cfg, 20, 1), 102.0);
        assert_eq!(points_for(&cfg, 20, 4), 32.0);
        assert_eq!(points_for(&cfg, 20, 9), 2.0); // participation only
    }

    #[test]
    fn points_linear() {
        let cfg = json!({"type":"linear","first":50,"decay":5,"participation":1});
        assert_eq!(points_for(&cfg, 20, 1), 51.0);
        assert_eq!(points_for(&cfg, 20, 3), 41.0);
        assert_eq!(points_for(&cfg, 20, 20), 1.0); // floored at participation
    }

    #[test]
    fn pools_carve_out_bounty() {
        // 10 buy-ins at $120 with $25 bounty: pool $950, bounties $250.
        let (prize, bounty, promo) = pools(120_000, 10, 2_500, 0);
        assert_eq!(prize, 95_000);
        assert_eq!(bounty, 25_000);
        assert_eq!(promo, 0);
        // No bounty: everything is prize pool.
        let (prize, bounty, promo) = pools(100_000, 10, 0, 0);
        assert_eq!(prize, 100_000);
        assert_eq!(bounty, 0);
        assert_eq!(promo, 0);
    }

    #[test]
    fn pools_carve_out_promo() {
        // "$95/$5 Re-Entry": 8 × $100, $5 promo each.
        let (prize, bounty, promo) = pools(80_000, 8, 0, 500);
        assert_eq!(prize, 76_000); // 8 × $95
        assert_eq!(bounty, 0);
        assert_eq!(promo, 4_000); // 8 × $5
    }

    #[test]
    fn pools_carve_out_bounty_and_promo() {
        // "$70+$25/$5 Bounty": 8 × $100.
        let (prize, bounty, promo) = pools(80_000, 8, 2_500, 500);
        assert_eq!(prize, 56_000); // 8 × $70
        assert_eq!(bounty, 20_000); // 8 × $25
        assert_eq!(promo, 4_000); // 8 × $5
                                  // Re-entries pay bounty + promo again; a rebuy's money does not.
                                  // 8 buy-ins + 2 re-entries at $100, plus one $50 rebuy in the total.
        let (prize, bounty, promo) = pools(105_000, 10, 2_500, 500);
        assert_eq!(prize, 75_000); // 10 × $70 + $50 rebuy
        assert_eq!(bounty, 25_000);
        assert_eq!(promo, 5_000);
    }

    #[test]
    fn icm_known_values() {
        // Heads-up 75/25 chips, $65/$35: 0.75*65 + 0.25*35 = $57.50.
        let eq = icm_equities(&[7500, 2500], &[6500, 3500]).unwrap();
        assert!((eq[0] - 5750.0).abs() < 0.01, "{eq:?}");
        assert!((eq[1] - 4250.0).abs() < 0.01, "{eq:?}");
        // Equal stacks split evenly regardless of payout shape.
        let eq = icm_equities(&[1000, 1000, 1000], &[5000, 3000, 2000]).unwrap();
        assert!(
            eq.iter().all(|e| (e - 10000.0 / 3.0).abs() < 0.01),
            "{eq:?}"
        );
        // Winner-take-all is just chip share.
        let eq = icm_equities(&[3000, 1000], &[10000]).unwrap();
        assert!((eq[0] - 7500.0).abs() < 0.01 && (eq[1] - 2500.0).abs() < 0.01);
        // Equities conserve the remaining pool.
        let payouts = [50_000, 30_000, 20_000, 10_000];
        let eq = icm_equities(&[40_000, 25_000, 20_000, 15_000], &payouts).unwrap();
        assert!((eq.iter().sum::<f64>() - 110_000.0).abs() < 0.01, "{eq:?}");
        // Bigger stack, bigger equity; chip leader gets less than chip
        // chop when payouts flatten.
        assert!(eq[0] > eq[1] && eq[1] > eq[2] && eq[2] > eq[3]);
        assert!(eq[0] < 0.40 * 110_000.0);
        // Caps and degenerate inputs.
        assert!(icm_equities(&[100; 13], &[100]).is_none());
        assert!(icm_equities(&[0, 0], &[100]).is_none());
        assert!(icm_equities(&[], &[100]).is_none());
    }

    #[test]
    fn icm_matches_brute_force_permutations() {
        // Independent check: enumerate every finishing order with its
        // Malmuth-Harville probability.
        let stacks = [5000i64, 3000, 2000, 1000];
        let payouts = [40_000i64, 25_000, 15_000, 10_000];
        let mut brute = [0.0f64; 4];
        fn walk(
            remaining: &mut Vec<usize>,
            prob: f64,
            place: usize,
            stacks: &[i64; 4],
            payouts: &[i64; 4],
            brute: &mut [f64; 4],
        ) {
            if remaining.is_empty() {
                return;
            }
            let total: i64 = remaining.iter().map(|i| stacks[*i]).sum();
            for idx in 0..remaining.len() {
                let i = remaining[idx];
                let p = prob * stacks[i] as f64 / total as f64;
                brute[i] += p * payouts[place] as f64;
                remaining.remove(idx);
                walk(remaining, p, place + 1, stacks, payouts, brute);
                remaining.insert(idx, i);
            }
        }
        walk(&mut vec![0, 1, 2, 3], 1.0, 0, &stacks, &payouts, &mut brute);
        let eq = icm_equities(&stacks, &payouts).unwrap();
        for i in 0..4 {
            assert!(
                (eq[i] - brute[i]).abs() < 0.01,
                "player {i}: {} vs {}",
                eq[i],
                brute[i]
            );
        }
    }

    #[test]
    fn round_equities_conserves_total() {
        let rounded = round_equities(&[5750.0, 4250.0], 10_000);
        assert_eq!(rounded.iter().sum::<i64>(), 10_000);
        assert!(rounded.iter().all(|r| r % 100 == 0));
        let rounded = round_equities(&[3333.3, 3333.3, 3333.4], 10_000);
        assert_eq!(rounded.iter().sum::<i64>(), 10_000);
        // Non-dollar totals round to cents.
        let rounded = round_equities(&[100.4, 100.4], 201);
        assert_eq!(rounded.iter().sum::<i64>(), 201);
    }
}
