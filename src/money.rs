//! Prize-pool, payout and points math. Pure functions, unit-tested.
//!
//! Conservation invariant: for any funded tournament, prize payouts sum
//! to the prize pool, bounty payouts sum to the bounty pool (the winner
//! collects any unclaimed fixed bounties; see finalize), and
//! prize + bounty + promo + house fee + event credit equals the money
//! collected from entries,
//! except in `removed` surrender mode, where surrendered heads leave
//! play and the pools sum to collected minus the surrendered total.
//! Every function here is total: hostile or legacy inputs (negative,
//! non-finite, near-i64::MAX) saturate or fall back instead of panicking
//! or wrapping, because a panic under the DB mutex bricks the server.

use serde_json::Value;
use std::collections::BTreeMap;

// Input caps live in limits.rs (single source of truth, shared with
// the API/import boundaries); this module only enforces config shape.
use crate::limits;

fn clamp_i64(v: i128) -> i64 {
    v.clamp(i64::MIN as i128, i64::MAX as i128) as i64
}

fn check_number(v: &Value, what: &str, max: f64) -> Result<f64, String> {
    match v.as_f64() {
        Some(x) if x.is_finite() && (0.0..=max).contains(&x) => Ok(x),
        _ => Err(format!("{what} must be a number between 0 and {max}")),
    }
}

/// Validate a payout-structure config at write time (profile, tournament,
/// import). The config is stored verbatim and rendered on the public
/// structure sheet, so non-numeric values must never reach the database
/// (stored XSS via a crafted import). Runtime math additionally
/// sanitizes, so a legacy row that predates validation still cannot
/// produce negative payouts.
///
/// Strictest merged rules: no unknown fields; custom percents are
/// finite, 0-100 each, 1..=MAX_PAYOUT_PLACES of them, summing to
/// (0, 100] (a smaller sum is normalized up by the payout math).
/// A percents list is validated whenever present, even in auto mode,
/// so poison cannot sit dormant until the mode flips.
pub fn validate_payout_structure(config: &Value) -> Result<(), String> {
    let obj = config
        .as_object()
        .ok_or("payout structure must be an object")?;
    if obj
        .keys()
        .any(|k| !matches!(k.as_str(), "mode" | "percents"))
    {
        return Err("payout_structure has unknown fields".into());
    }
    let mode = match obj.get("mode") {
        None => "auto",
        Some(Value::String(mode)) if matches!(mode.as_str(), "auto" | "custom") => mode.as_str(),
        _ => return Err("payout mode must be \"auto\" or \"custom\"".into()),
    };
    match obj.get("percents") {
        None if mode == "custom" => Err("custom payout structure needs a percents list".into()),
        None => Ok(()),
        Some(percents) => {
            let percents = percents
                .as_array()
                .ok_or("custom percents must be a list of numbers")?;
            if percents.is_empty() || percents.len() > limits::MAX_PAYOUT_PLACES {
                return Err(format!(
                    "custom percents must list 1 to {} places",
                    limits::MAX_PAYOUT_PLACES
                ));
            }
            let mut sum = 0.0;
            for percent in percents {
                sum += check_number(percent, "each payout percent", 100.0)?;
            }
            if sum <= 0.0 || sum > 100.0 + 1e-9 {
                return Err("payout percentages must add up to more than 0 and at most 100".into());
            }
            Ok(())
        }
    }
}

/// Validate a points-formula config at write time (profile, season,
/// tournament snapshot, import). No unknown fields; all parameters
/// finite and non-negative (decay included, so worse finishes never
/// earn more); a points table is 1..=MAX_POINTS_PLACES entries and is
/// validated whenever present.
pub fn validate_points_formula(config: &Value) -> Result<(), String> {
    let obj = config
        .as_object()
        .ok_or("points formula must be an object")?;
    if obj.keys().any(|k| {
        !matches!(
            k.as_str(),
            "type" | "participation" | "base" | "points" | "first" | "decay"
        )
    }) {
        return Err("points_formula has unknown fields".into());
    }
    let kind = match obj.get("type") {
        None => "sqrt",
        Some(Value::String(t)) => t.as_str(),
        _ => return Err("points formula type must be a string".into()),
    };
    if !matches!(kind, "sqrt" | "inverse" | "table" | "linear") {
        return Err("points formula type must be sqrt, inverse, table or linear".into());
    }
    for key in ["participation", "base", "first", "decay"] {
        if let Some(v) = obj.get(key) {
            check_number(v, &format!("points {key}"), limits::MAX_POINTS)?;
        }
    }
    if kind == "table" || obj.contains_key("points") {
        let points = obj
            .get("points")
            .and_then(|p| p.as_array())
            .ok_or("table points formula needs a points list")?;
        if points.is_empty() || points.len() > limits::MAX_POINTS_PLACES {
            return Err(format!(
                "points table must list 1 to {} places",
                limits::MAX_POINTS_PLACES
            ));
        }
        for p in points {
            check_number(p, "each points table entry", limits::MAX_POINTS)?;
        }
    }
    Ok(())
}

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
    if entries < 0 || paid.len() as i64 > entries {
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
            // with a winner's premium. Normalized to 100. Places are
            // capped so a hostile entries count cannot force a huge
            // allocation; payout_percents truncates to the field anyway.
            let places =
                (((entries as f64) * 0.15).ceil() as usize).min(limits::MAX_AUTO_PAYOUT_PLACES);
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

/// Truncate to `cap` places and renormalize to 100. None when the
/// truncated list has no positive weight (nothing to renormalize).
fn capped_percents(percents: &[f64], cap: usize) -> Option<Vec<f64>> {
    let mut p: Vec<f64> = percents.iter().take(cap).copied().collect();
    let sum: f64 = p.iter().sum();
    if sum <= 0.0 || !sum.is_finite() {
        return None;
    }
    for x in p.iter_mut() {
        *x = *x / sum * 100.0;
    }
    Some(p)
}

/// Percents to use for a tournament given its payout-structure JSON
/// config, the number of entries (buy-ins + re-entries + surrenders,
/// which sizes the auto table) and the number of unique players.
/// Paid places are capped at the unique field: with heavy re-entry the
/// entries-sized table would otherwise pay places nobody can finish in
/// and that money would vanish at finalize. Truncated tables are
/// renormalized so the full pool is always paid. Invalid legacy configs
/// (negative / non-finite / non-numeric percents) fall back to auto.
pub fn payout_percents(config: &Value, entries: i64, unique_players: i64) -> Vec<f64> {
    let cap = entries.min(unique_players).max(1) as usize;
    let mode = config
        .get("mode")
        .and_then(|m| m.as_str())
        .unwrap_or("auto");
    if mode == "custom" {
        if let Some(arr) = config.get("percents").and_then(|p| p.as_array()) {
            let percents: Option<Vec<f64>> = arr
                .iter()
                .map(|v| v.as_f64().filter(|x| x.is_finite() && *x >= 0.0))
                .collect();
            if let Some(percents) = percents.filter(|p| !p.is_empty()) {
                if let Some(p) = capped_percents(&percents, cap) {
                    return p;
                }
            }
        }
    }
    capped_percents(&auto_payout_percents(entries), cap).unwrap_or_else(|| vec![100.0])
}

/// Exact cent split of `total` by non-negative weights, largest
/// remainder first. Always sums to `total`, never negative. Used when
/// dollar rounding would drive a place negative (tiny pools, skewed
/// tables) and to round deal equities that do not sum to the total.
fn largest_remainder_split(total: i64, weights: &[f64]) -> Vec<i64> {
    if total <= 0 || weights.is_empty() {
        return vec![0; weights.len()];
    }
    let clean: Vec<f64> = weights
        .iter()
        .map(|w| if w.is_finite() && *w > 0.0 { *w } else { 0.0 })
        .collect();
    let max = clean.iter().copied().fold(0.0f64, f64::max);
    if max <= 0.0 {
        let mut out = vec![0; weights.len()];
        out[0] = total;
        return out;
    }
    // Scale weights to integers so the split is exact in i128.
    let scaled: Vec<i128> = clean
        .iter()
        .map(|w| (w / max * 1e9).round() as i128)
        .collect();
    let scale_total: i128 = scaled.iter().sum();
    let total128 = total as i128;
    let mut out: Vec<i128> = scaled.iter().map(|s| total128 * s / scale_total).collect();
    let mut remainders: Vec<(i128, usize)> = scaled
        .iter()
        .enumerate()
        .map(|(i, s)| (total128 * s % scale_total, i))
        .collect();
    // Largest fractional remainder first; earlier place wins ties.
    remainders.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut left = total128 - out.iter().sum::<i128>();
    for &(_, i) in &remainders {
        if left <= 0 {
            break;
        }
        out[i] += 1;
        left -= 1;
    }
    out.into_iter().map(clamp_i64).collect()
}

/// Split `prize_pool_cents` into payouts by place. Each payout is rounded
/// to the nearest dollar; any rounding remainder goes to 1st place so
/// the sum always equals the prize pool exactly. If dollar rounding
/// would make a payout negative (small pool, skewed table), falls back
/// to an exact cent split. Non-finite/negative percents count as zero.
pub fn compute_payouts(prize_pool_cents: i64, percents: &[f64]) -> Vec<i64> {
    if prize_pool_cents <= 0 || percents.is_empty() {
        return vec![0; percents.len()];
    }
    let clean: Vec<f64> = percents
        .iter()
        .map(|p| if p.is_finite() && *p > 0.0 { *p } else { 0.0 })
        .collect();
    let sum: f64 = clean.iter().sum();
    if sum <= 0.0 || !sum.is_finite() {
        return largest_remainder_split(prize_pool_cents, &clean);
    }
    let pool = prize_pool_cents as i128;
    let mut payouts: Vec<i128> = clean
        .iter()
        .map(|p| {
            let raw = prize_pool_cents as f64 * p / sum;
            ((raw / 100.0).round() as i128 * 100).clamp(0, pool)
        })
        .collect();
    let diff = pool - payouts.iter().sum::<i128>();
    payouts[0] += diff;
    if payouts.iter().any(|p| *p < 0) {
        return largest_remainder_split(prize_pool_cents, &clean);
    }
    payouts.into_iter().map(clamp_i64).collect()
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
    // Legacy configs that predate write-time validation are clamped, so
    // points are always finite and non-negative: an infinite value in
    // SQLite would serialize as JSON null and poison the standings.
    let param = |key: &str, default: f64| -> f64 {
        match config.get(key) {
            None => default,
            Some(v) => v
                .as_f64()
                .filter(|x| x.is_finite())
                .map(|x| x.clamp(0.0, limits::MAX_POINTS))
                .unwrap_or(0.0),
        }
    };
    let participation = param("participation", 0.0);
    let kind = config
        .get("type")
        .and_then(|t| t.as_str())
        .unwrap_or("sqrt");
    let earned = match kind {
        "inverse" => entries.saturating_sub(place).saturating_add(1).max(0) as f64,
        "table" => config
            .get("points")
            .and_then(|p| p.as_array())
            .and_then(|arr| arr.get((place - 1) as usize))
            .and_then(|v| v.as_f64())
            .filter(|x| x.is_finite())
            .map(|x| x.clamp(0.0, limits::MAX_POINTS))
            .unwrap_or(0.0),
        "linear" => {
            let first = param("first", 50.0);
            let decay = param("decay", 5.0);
            (first - decay * (place - 1) as f64).max(0.0)
        }
        _ => {
            // "sqrt" and anything unrecognized (validation rejects
            // unknown types on write; this is the legacy fallback)
            let base = param("base", 10.0);
            (base * ((entries as f64) / (place as f64)).sqrt()).round()
        }
    };
    let total = participation + earned;
    if total.is_finite() {
        total.clamp(0.0, 1e12)
    } else {
        0.0
    }
}

/// The five slices every funded entry is split into. `prize` and
/// `bounty` are paid back out to players; `promo`, `house` and
/// `event_credit` leave the pool (promotions jackpot / house fee /
/// per-player credit toward a future event) and finalize discards
/// them from the payout. Promo and house are never owed between
/// players at settle-up. Event credit is different: it is
/// recorded on each entry and accrues to that player's
/// event-credit balance, so it is a host liability — settle-up
/// routes exactly that slice to the host in every mode (plain
/// minimised included), and only the promo/house remainder
/// stays residual.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Pools {
    pub prize: i64,
    pub bounty: i64,
    pub promo: i64,
    pub house: i64,
    pub event_credit: i64,
}

/// Per-funded-entry carve-out slices, in cents. Everything in a
/// buy-in/re-entry that is not prize pool.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Slices {
    pub bounty: i64,
    pub promo: i64,
    pub house: i64,
    pub event_credit: i64,
}

impl Slices {
    pub fn of(settings: &crate::db::Settings) -> Self {
        Self {
            bounty: settings.bounty_cents,
            promo: settings.promo_cents,
            house: settings.house_fee_cents,
            event_credit: settings.event_credit_cents,
        }
    }

    /// Total carved out of each funded entry.
    pub fn total(&self) -> i64 {
        self.bounty
            .saturating_add(self.promo)
            .saturating_add(self.house)
            .saturating_add(self.event_credit)
    }
}

/// Prize pool, bounty pool, promo-jackpot, house-fee and
/// event-credit totals from entry aggregates. Bounty, promo,
/// house-fee and event-credit portions are carved
/// out of each buy-in / re-entry only (rebuys and add-ons contribute
/// their full amount to the prize pool).
/// Example: "$70+$25/$5 Bounty" — of each $100 entry, $70 is prize
/// pool, $25 bounty, $5 Promotions Jackpot; a $100 buy-in with a $10
/// house fee and no other slice puts $90 in the prize pool.
///
/// `surrendered_bounty_cents` is the total head value given up by
/// surrender-and-re-entries, disposed of per the tournament option:
/// `PrizePool` moves it from the bounty pool to the prize pool,
/// `Winner` leaves both pools untouched (the winner collects it as
/// unclaimed at finalize), and `Removed` shrinks the bounty pool.
///
/// The prize pool is deliberately not clamped at zero: config validation
/// requires every entry (buy-in and re-entry/surrender alike) to fund its
/// bounty, promo, house-fee and event-credit carve-out, so a negative
/// prize pool can only come from a legacy/imported config. Surfacing it
/// (and refusing to finalize) beats silently inventing
/// bounty/promo/house/event-credit money.
pub fn pools(
    total_entry_amount_cents: i64,
    buyins_and_reentries: i64,
    slices: Slices,
    surrendered_bounty_cents: i64,
    surrender_bounty: crate::db::SurrenderBounty,
) -> Pools {
    use crate::db::SurrenderBounty;
    let entries = buyins_and_reentries.max(0) as i128;
    let surrendered = surrendered_bounty_cents.max(0) as i128;
    let mut bounty_pool = slices.bounty.max(0) as i128 * entries;
    let promo_pool = slices.promo.max(0) as i128 * entries;
    let house_pool = slices.house.max(0) as i128 * entries;
    let event_credit_pool = slices.event_credit.max(0) as i128 * entries;
    let mut prize_pool = total_entry_amount_cents as i128
        - bounty_pool
        - promo_pool
        - house_pool
        - event_credit_pool;
    match surrender_bounty {
        SurrenderBounty::PrizePool => {
            prize_pool += surrendered;
            bounty_pool -= surrendered;
        }
        SurrenderBounty::Winner => {}
        SurrenderBounty::Removed => {
            bounty_pool -= surrendered;
        }
    }
    Pools {
        prize: clamp_i64(prize_pool),
        bounty: clamp_i64(bounty_pool),
        promo: clamp_i64(promo_pool),
        house: clamp_i64(house_pool),
        event_credit: clamp_i64(event_credit_pool),
    }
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
    // i128 sum: two near-i64::MAX stacks must not overflow.
    if n == 0
        || n > 12
        || stacks.iter().any(|s| *s < 0)
        || stacks.iter().map(|s| *s as i128).sum::<i128>() <= 0
    {
        return None;
    }
    let payout = |place: usize| payouts_cents.get(place).copied().unwrap_or(0).max(0) as f64;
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
            let total: f64 = remaining.iter().map(|i| stacks[*i] as f64).sum();
            for &i in &remaining {
                let p_first = if total > 0.0 {
                    stacks[i] as f64 / total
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
    if total_cents <= 0 {
        return vec![0; equities.len()];
    }
    let clean: Vec<f64> = equities
        .iter()
        .map(|e| if e.is_finite() && *e > 0.0 { *e } else { 0.0 })
        .collect();
    let unit: i128 = if total_cents % 100 == 0 { 100 } else { 1 };
    let total = total_cents as i128;
    let mut rounded: Vec<i128> = clean
        .iter()
        .map(|e| ((e / unit as f64).round() as i128 * unit).clamp(0, total))
        .collect();
    let diff = total - rounded.iter().sum::<i128>();
    if diff != 0 {
        let biggest = clean
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i)
            .unwrap_or(0);
        rounded[biggest] += diff;
    }
    if rounded.iter().any(|r| *r < 0) {
        // Equities did not sum to the total; split proportionally.
        return largest_remainder_split(total_cents, &clean);
    }
    rounded.into_iter().map(clamp_i64).collect()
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
        assert_eq!(payout_percents(&cfg, 10, 10), vec![50.0, 30.0, 20.0]);
        // Only 2 entries: pay 2 places, renormalized.
        let p = payout_percents(&cfg, 2, 2);
        assert_eq!(p.len(), 2);
        assert!((p.iter().sum::<f64>() - 100.0).abs() < 0.001);
        // Non-100 sums are normalized.
        let cfg2 = json!({"mode":"custom","percents":[2,1,1]});
        assert_eq!(payout_percents(&cfg2, 10, 10), vec![50.0, 25.0, 25.0]);
    }

    #[test]
    fn payout_places_capped_by_unique_players() {
        // B1: 20 entries but 2 unique players — auto table pays 2 places.
        let auto = json!({"mode":"auto"});
        let p = payout_percents(&auto, 20, 2);
        assert_eq!(p.len(), 2);
        assert!((p.iter().sum::<f64>() - 100.0).abs() < 0.001);
        assert_eq!(compute_payouts(190_000, &p).iter().sum::<i64>(), 190_000);
        // Custom table longer than the unique field truncates + renormalizes.
        let cfg = json!({"mode":"custom","percents":[40,30,15,10,5]});
        let p = payout_percents(&cfg, 10, 3);
        assert_eq!(p.len(), 3);
        assert!((p.iter().sum::<f64>() - 100.0).abs() < 0.001);
        // No players yet still shows a winner-take-all placeholder.
        assert_eq!(payout_percents(&auto, 0, 0), vec![100.0]);
        // Invalid legacy percents fall back to auto instead of paying
        // negative money.
        for bad in [
            json!({"mode":"custom","percents":[-50,-50]}),
            json!({"mode":"custom","percents":[0,0]}),
            json!({"mode":"custom","percents":["50",30,20]}),
            json!({"mode":"custom","percents":[]}),
            json!({"mode":"typo","percents":[50,50]}),
        ] {
            let p = payout_percents(&bad, 4, 4);
            assert!(p.iter().all(|x| x.is_finite() && *x >= 0.0), "{bad}: {p:?}");
            assert!(
                (p.iter().sum::<f64>() - 100.0).abs() < 0.001,
                "{bad}: {p:?}"
            );
        }
    }

    #[test]
    fn validate_payout_and_points_configs() {
        // B7: every one of these used to be accepted silently.
        for bad in [
            json!({"mode":"custom","percents":[-50,-50]}),
            json!({"mode":"custom","percents":[0,0]}),
            json!({"mode":"custom","percents":["50",30,20]}),
            json!({"mode":"custom","percents":[]}),
            json!({"mode":"custom"}),
            json!({"mode":"typo"}),
            json!({"mode":42}),
            json!([50, 50]),
            json!({"mode":"custom","percents":[1e308, 1.0]}),
        ] {
            assert!(validate_payout_structure(&bad).is_err(), "{bad}");
        }
        for good in [
            json!({"mode":"auto"}),
            json!({}),
            json!({"mode":"custom","percents":[65,35]}),
            json!({"mode":"custom","percents":[100]}),
            json!({"mode":"custom","percents":[50.5,49.5]}),
        ] {
            assert!(validate_payout_structure(&good).is_ok(), "{good}");
        }
        for bad in [
            json!({"type":"table","points":[-100,50],"participation":-5}),
            json!({"type":"linear","first":50,"decay":-5}),
            json!({"type":"sqrt","base":1.5e308}),
            json!({"type":"sqrt","base":"10"}),
            json!({"type":"nope"}),
            json!({"type":"table","points":[]}),
            json!({"type":"table"}),
            json!({"participation":-1}),
        ] {
            assert!(validate_points_formula(&bad).is_err(), "{bad}");
        }
        for good in [
            json!({"type":"sqrt","base":10,"participation":1}),
            json!({"type":"inverse","participation":1}),
            json!({"type":"table","points":[100,70,50],"participation":1}),
            json!({"type":"linear","first":50,"decay":5,"participation":1}),
            json!({}),
        ] {
            assert!(validate_points_formula(&good).is_ok(), "{good}");
        }
        // Runtime sanitization for legacy rows: never negative/infinite.
        assert_eq!(
            points_for(
                &json!({"type":"table","points":[-100,50],"participation":-5}),
                4,
                1
            ),
            0.0
        );
        assert!(points_for(&json!({"type":"sqrt","base":1.5e308}), 4, 1).is_finite());
        let linear = json!({"type":"linear","first":50,"decay":-5,"participation":0});
        assert!(points_for(&linear, 10, 4) <= points_for(&linear, 10, 1));
    }

    #[test]
    fn money_math_never_overflows() {
        // B8: each of these panicked in debug / wrapped in release.
        let pools = pools(
            i64::MAX,
            2,
            Slices {
                bounty: i64::MAX,
                promo: i64::MAX,
                house: i64::MAX,
                event_credit: i64::MAX,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert!(
            pools.prize < 0
                && pools.bounty == i64::MAX
                && pools.promo == i64::MAX
                && pools.house == i64::MAX
                && pools.event_credit == i64::MAX
        );
        let payouts = compute_payouts(i64::MAX, &[65.0, 35.0]);
        assert_eq!(
            payouts.iter().map(|p| *p as i128).sum::<i128>(),
            i64::MAX as i128
        );
        assert!(payouts.iter().all(|p| *p >= 0));
        assert_eq!(compute_payouts(20_000, &[-50.0, -50.0]), vec![20_000, 0]);
        assert!(icm_equities(&[i64::MAX, i64::MAX], &[10_000, 0]).is_some());
        let rounded = round_equities(&[f64::INFINITY, f64::NAN], 10_000);
        assert_eq!(rounded.iter().sum::<i64>(), 10_000);
        assert!(auto_payout_percents(i64::MAX).len() <= limits::MAX_AUTO_PAYOUT_PLACES);
        assert!(points_for(&json!({"type":"inverse"}), i64::MAX, 1).is_finite());
    }

    #[test]
    fn payouts_never_negative_on_small_skewed_pools() {
        // B10 shape: dollar rounding used to pay [-47, 100, 100].
        let payouts = compute_payouts(153, &[1.0, 49.5, 49.5]);
        assert_eq!(payouts.iter().sum::<i64>(), 153);
        assert!(payouts.iter().all(|p| *p >= 0), "{payouts:?}");
    }

    /// Deterministic RNG for property-style tests (no new dev-deps).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            // xorshift64*
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n
        }
    }

    #[test]
    fn property_payouts_and_pools_conserve() {
        let mut rng = Rng(0x5eed_1234_5678_9abc);
        for case in 0..2000 {
            // Random field: unique <= entries, random table shape.
            let unique = 1 + rng.below(60) as i64;
            let entries = unique + rng.below(120) as i64;
            let pool = rng.below(2_000_000) as i64;
            let cfg = if rng.below(2) == 0 {
                json!({"mode":"auto"})
            } else {
                let places = 1 + rng.below(20);
                let percents: Vec<f64> = (0..places)
                    .map(|_| rng.below(6000) as f64 / 100.0)
                    .collect();
                json!({"mode":"custom","percents":percents})
            };
            let percents = payout_percents(&cfg, entries, unique);
            assert!(
                percents.len() as i64 <= unique,
                "case {case}: {} places for {unique} players",
                percents.len()
            );
            let payouts = compute_payouts(pool, &percents);
            assert_eq!(
                payouts.iter().sum::<i64>(),
                pool.max(0),
                "case {case}: pool {pool} percents {percents:?}"
            );
            assert!(payouts.iter().all(|p| *p >= 0), "case {case}: {payouts:?}");

            // Random funded entries: buy-in/re-entry each cover the
            // bounty+promo+house+event-credit carve-out; rebuys and
            // add-ons add prize money.
            let bounty = rng.below(5000) as i64;
            let promo = rng.below(1000) as i64;
            let house = rng.below(1000) as i64;
            let event_credit = rng.below(1000) as i64;
            let funded = 1 + rng.below(50) as i64;
            let per_entry = bounty + promo + house + event_credit + rng.below(20_000) as i64;
            let extra = rng.below(100_000) as i64; // rebuys + add-ons
            let collected = funded * per_entry + extra;
            let pools = pools(
                collected,
                funded,
                Slices {
                    bounty,
                    promo,
                    house,
                    event_credit,
                },
                0,
                crate::db::SurrenderBounty::PrizePool,
            );
            assert_eq!(pools.event_credit, funded * event_credit, "case {case}");
            assert_eq!(
                pools.prize + pools.bounty + pools.promo + pools.house + pools.event_credit,
                collected,
                "case {case}"
            );
            assert!(
                pools.prize >= 0,
                "case {case}: funded entries, negative prize"
            );

            // Random ICM stacks: rounded equities conserve the total.
            let n = 2 + rng.below(8) as usize;
            let stacks: Vec<i64> = (0..n).map(|_| 1 + rng.below(200_000) as i64).collect();
            let table = compute_payouts(
                pool,
                &payout_percents(&json!({"mode":"auto"}), n as i64, n as i64),
            );
            if let Some(eq) = icm_equities(&stacks, &table) {
                let rounded = round_equities(&eq, table.iter().sum());
                assert_eq!(
                    rounded.iter().sum::<i64>(),
                    table.iter().sum::<i64>(),
                    "case {case}: ICM rounding"
                );
                assert!(rounded.iter().all(|r| *r >= 0), "case {case}");
            }
        }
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
        let p = pools(
            120_000,
            10,
            Slices {
                bounty: 2_500,
                promo: 0,
                house: 0,
                event_credit: 0,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!(
            p,
            Pools {
                prize: 95_000,
                bounty: 25_000,
                promo: 0,
                house: 0,
                event_credit: 0
            }
        );
        // No slices: everything is prize pool.
        let p = pools(
            100_000,
            10,
            Slices {
                bounty: 0,
                promo: 0,
                house: 0,
                event_credit: 0,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!(p.prize, 100_000);
        assert_eq!((p.bounty, p.promo, p.house), (0, 0, 0));
    }

    #[test]
    fn pools_carve_out_promo() {
        // "$95/$5 Re-Entry": 8 × $100, $5 promo each.
        let p = pools(
            80_000,
            8,
            Slices {
                bounty: 0,
                promo: 500,
                house: 0,
                event_credit: 0,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!(p.prize, 76_000); // 8 × $95
        assert_eq!(p.bounty, 0);
        assert_eq!(p.promo, 4_000); // 8 × $5
        assert_eq!(p.house, 0);
    }

    #[test]
    fn pools_carve_out_house_fee() {
        // $100 buy-in with a $10 house fee: $90 prize, $10 house.
        let p = pools(
            80_000,
            8,
            Slices {
                bounty: 0,
                promo: 0,
                house: 1_000,
                event_credit: 0,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!(p.prize, 72_000); // 8 × $90
        assert_eq!(p.house, 8_000); // 8 × $10
        assert_eq!((p.bounty, p.promo), (0, 0));
        // Negative/legacy slices never invent house money.
        let p = pools(
            80_000,
            8,
            Slices {
                bounty: 0,
                promo: 0,
                house: -500,
                event_credit: 0,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!((p.prize, p.house), (80_000, 0));
    }

    #[test]
    fn pools_carve_out_event_credit() {
        // Rotating format: $100 = $95 prize + $5 event credit.
        // 8 buy-ins + 2 re-entries accrue $50 of credit in total;
        // a $50 rebuy contributes in full to the prize pool and
        // accrues no credit.
        let p = pools(
            105_000,
            10,
            Slices {
                bounty: 0,
                promo: 0,
                house: 0,
                event_credit: 500,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!(p.prize, 100_000); // 10 x $95 + $50 rebuy
        assert_eq!(p.event_credit, 5_000); // 10 x $5
        assert_eq!((p.bounty, p.promo, p.house), (0, 0, 0));
        // Negative/legacy slices never invent credit.
        let p = pools(
            80_000,
            8,
            Slices {
                bounty: 0,
                promo: 0,
                house: 0,
                event_credit: -500,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!((p.prize, p.event_credit), (80_000, 0));
    }

    #[test]
    fn pools_carve_out_bounty_promo_and_house() {
        // $100 = $60 prize + $25 bounty + $5 promo + $10 house fee.
        let p = pools(
            80_000,
            8,
            Slices {
                bounty: 2_500,
                promo: 500,
                house: 1_000,
                event_credit: 0,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!(p.prize, 48_000); // 8 × $60
        assert_eq!(p.bounty, 20_000);
        assert_eq!(p.promo, 4_000);
        assert_eq!(p.house, 8_000);
        // Re-entries pay every slice again; a rebuy's money does not.
        // 8 buy-ins + 2 re-entries at $100, plus one $50 rebuy in the total.
        let p = pools(
            105_000,
            10,
            Slices {
                bounty: 2_500,
                promo: 500,
                house: 1_000,
                event_credit: 0,
            },
            0,
            crate::db::SurrenderBounty::PrizePool,
        );
        assert_eq!(p.prize, 65_000); // 10 × $60 + $50 rebuy
        assert_eq!(p.bounty, 25_000);
        assert_eq!(p.promo, 5_000);
        assert_eq!(p.house, 10_000);
    }

    #[test]
    fn pools_dispose_of_surrendered_bounties_by_mode() {
        use crate::db::SurrenderBounty;
        // 4 entries x $100, $25 bounty, $5 house fee: base prize
        // $280, bounty $100, house $20. One surrendered head worth
        // $37.50 (grown progressive head); the house slice is
        // untouched by surrender disposition in every mode.
        let base = (40_000, 4, 2_500, 0, 500, 3_750);
        let pools_for = |mode| {
            pools(
                base.0,
                base.1,
                Slices {
                    bounty: base.2,
                    promo: base.3,
                    house: base.4,
                    event_credit: 0,
                },
                base.5,
                mode,
            )
        };
        assert_eq!(
            pools_for(SurrenderBounty::PrizePool),
            Pools {
                prize: 31_750,
                bounty: 6_250,
                promo: 0,
                house: 2_000,
                event_credit: 0
            }
        );
        assert_eq!(
            pools_for(SurrenderBounty::Winner),
            Pools {
                prize: 28_000,
                bounty: 10_000,
                promo: 0,
                house: 2_000,
                event_credit: 0
            }
        );
        assert_eq!(
            pools_for(SurrenderBounty::Removed),
            Pools {
                prize: 28_000,
                bounty: 6_250,
                promo: 0,
                house: 2_000,
                event_credit: 0
            }
        );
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
