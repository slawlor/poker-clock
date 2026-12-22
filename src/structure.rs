//! Blind structure generator: geometric progression from a starting big
//! blind to the level where the field holds ~20 big blinds in total
//! (the same heuristic as the estimated-finish clock), snapped to
//! chip-friendly values.

use crate::limits;
use serde::{Deserialize, Serialize};

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct GenerateParams {
    pub starting_stack: i64,
    /// Expected entries including re-entries.
    pub entries: i64,
    pub level_minutes: i64,
    /// 0 = derive from the stack (stack / 250, snapped).
    pub starting_big_blind: i64,
    /// Total tournament length target including breaks; 0 = no target,
    /// use ~35% blind growth per level.
    pub target_minutes: i64,
    /// "none", "bb" (big-blind ante from level 1) or "bb_from".
    pub ante_style: String,
    pub ante_from_level: i64,
    /// Insert a break after every N play levels; 0 = no breaks.
    pub break_every_levels: i64,
    pub break_minutes: i64,
    /// Equal blinds, no antes.
    pub pot_limit: bool,
    /// Chip denominations in play, for snapping and colour-up hints.
    pub chips: Vec<i64>,
}

impl Default for GenerateParams {
    fn default() -> Self {
        Self {
            starting_stack: 25_000,
            entries: 20,
            level_minutes: 18,
            starting_big_blind: 0,
            target_minutes: 0,
            ante_style: "bb_from".into(),
            ante_from_level: 5,
            break_every_levels: 7,
            break_minutes: 10,
            pot_limit: false,
            chips: Vec::new(),
        }
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GeneratedLevel {
    pub small_blind: i64,
    pub big_blind: i64,
    pub ante: i64,
    pub duration_secs: i64,
    pub is_break: bool,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
pub struct ColourUp {
    pub value: i64,
    /// Remove after this play level (0 = keep in play).
    pub remove_after_level: i64,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
pub struct Generated {
    pub levels: Vec<GeneratedLevel>,
    pub play_levels: i64,
    pub total_minutes: i64,
    pub starting_big_blind: i64,
    pub final_big_blind: i64,
    pub colour_ups: Vec<ColourUp>,
}

const STEPS: [f64; 9] = [1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0];

/// Snap to a chip-friendly value: 1/1.5/2/2.5/3/4/5/6/8 × 10^k, and a
/// multiple of `unit` (smallest chip) when given.
fn snap(value: f64, unit: i64) -> i64 {
    if value <= 0.0 {
        return unit.max(1);
    }
    let magnitude = 10f64.powf(value.log10().floor());
    let mut best = magnitude;
    for step in STEPS.iter().chain([10.0].iter()) {
        let candidate = step * magnitude;
        if (candidate - value).abs() < (best - value).abs() {
            best = candidate;
        }
    }
    // Clamp before casting: an extreme f64 cast saturates to
    // i64::MAX, and the unit rounding below must not overflow.
    let mut snapped = best.round().clamp(1.0, limits::MAX_CHIPS as f64) as i64;
    if unit > 1 {
        let unit = i128::from(unit.min(limits::MAX_CHIPS));
        snapped = (((i128::from(snapped) + unit / 2) / unit * unit)
            .max(unit)
            .min(i128::from(limits::MAX_CHIPS))) as i64;
    }
    snapped.max(1)
}

/// Next chip-friendly value strictly above `value`. Provably
/// terminating: bounded iterations, then a saturating step. (The old
/// unbounded loop spun forever when snap() saturated at i64::MAX.)
fn snap_above(value: i64, unit: i64) -> i64 {
    let mut candidate = snap(value as f64 * 1.15 + 1.0, unit);
    for _ in 0..64 {
        if candidate > value {
            return candidate;
        }
        candidate = snap(candidate as f64 * 1.15 + 1.0, unit);
    }
    value.saturating_add(unit.max(1))
}

pub fn generate(params: &GenerateParams) -> Result<Generated, String> {
    if !(100..=limits::MAX_CHIPS).contains(&params.starting_stack) {
        return Err(format!(
            "Starting stack must be between 100 and {}",
            limits::MAX_CHIPS
        ));
    }
    if params.starting_big_blind != 0
        && !(1..=limits::MAX_CHIPS).contains(&params.starting_big_blind)
    {
        return Err(format!(
            "Starting big blind must be between 1 and {} (or 0 to derive it)",
            limits::MAX_CHIPS
        ));
    }
    if params.chips.len() > limits::MAX_DENOMINATIONS
        || params
            .chips
            .iter()
            .any(|c| !(1..=limits::MAX_CHIPS).contains(c))
    {
        return Err(format!(
            "Chip denominations must be at most {} values between 1 and {}",
            limits::MAX_DENOMINATIONS,
            limits::MAX_CHIPS
        ));
    }
    if !(0..=200).contains(&params.ante_from_level) {
        return Err("Ante-from level must be between 0 and 200".into());
    }
    // 20,000 = the planner's players (10,000) plus extra stacks
    // (10,000); the planner passes their sum as entries.
    if !(2..=20_000).contains(&params.entries) {
        return Err("Expected entries must be between 2 and 20,000".into());
    }
    if !(1..=120).contains(&params.level_minutes) {
        return Err("Level length must be between 1 and 120 minutes".into());
    }
    if params.target_minutes != 0 && !(30..=24 * 60).contains(&params.target_minutes) {
        return Err("Target duration must be between 30 minutes and 24 hours".into());
    }
    if !matches!(params.ante_style.as_str(), "none" | "bb" | "bb_from") {
        return Err("Ante style must be none, bb or bb_from".into());
    }
    if !(0..=60).contains(&params.break_every_levels)
        || !(0..=24 * 60).contains(&params.break_minutes)
    {
        return Err("Breaks must be every 0–60 levels and at most 24 hours long".into());
    }

    let unit = params
        .chips
        .iter()
        .copied()
        .filter(|c| *c > 0)
        .min()
        .unwrap_or(1);
    let start_bb = if params.starting_big_blind > 0 {
        snap(params.starting_big_blind as f64, unit)
    } else {
        snap(params.starting_stack as f64 / 250.0, unit)
    };
    // The tournament ends around the level where all chips total 20 BB.
    let total_chips = params.starting_stack as f64 * params.entries as f64;
    let end_bb = (total_chips / 20.0).max(start_bb as f64 * 4.0);

    let breaks_for = |play_levels: i64| -> i64 {
        if params.break_every_levels > 0 {
            (play_levels - 1) / params.break_every_levels
        } else {
            0
        }
    };
    let play_levels = if params.target_minutes > 0 {
        // Solve play*level + breaks(play)*break ≈ target by iteration.
        let mut play = (params.target_minutes / params.level_minutes).max(4);
        for _ in 0..4 {
            let break_mins = breaks_for(play) * params.break_minutes;
            play = ((params.target_minutes - break_mins) / params.level_minutes).max(4);
        }
        play.clamp(4, 60)
    } else {
        let growth = 1.35f64;
        let n = ((end_bb / start_bb as f64).ln() / growth.ln()).ceil() as i64 + 1;
        n.clamp(6, 40)
    };

    let growth = (end_bb / start_bb as f64).powf(1.0 / (play_levels - 1).max(1) as f64);
    // Denominations in play shrink as colour-ups remove small chips
    // (a denomination comes off once the small blind reaches 4x its
    // value), so blinds must snap to the smallest denomination still
    // in play at that level — otherwise a 150 small blind could be
    // scheduled after the 25s are gone.
    let mut denoms_sorted: Vec<i64> = params.chips.iter().copied().filter(|c| *c > 0).collect();
    denoms_sorted.sort_unstable();
    denoms_sorted.dedup();
    let unit_at = |sb: i64| -> i64 {
        denoms_sorted
            .iter()
            .copied()
            .find(|d| 4 * i128::from(*d) > i128::from(sb))
            .unwrap_or_else(|| denoms_sorted.last().copied().unwrap_or(unit))
    };
    let mut levels = Vec::new();
    let mut previous_bb = 0;
    for i in 0..play_levels {
        let play_no = i + 1;
        let raw = start_bb as f64 * growth.powi(i as i32);
        // Snap, then re-snap if the resulting small blind colours up
        // the unit we snapped to (bounded: the unit only grows).
        let mut level_unit = unit;
        let mut bb = snap(raw, level_unit);
        let mut sb = bb;
        for _ in 0..8 {
            if bb <= previous_bb {
                bb = snap_above(previous_bb, level_unit);
            }
            sb = if params.pot_limit {
                bb
            } else {
                let snapped = snap(bb as f64 / 2.0, level_unit).min(bb);
                if snapped >= bb && bb > level_unit {
                    bb - level_unit
                } else {
                    snapped
                }
            };
            let in_play = unit_at(sb);
            if in_play <= level_unit {
                break;
            }
            level_unit = in_play;
            bb = snap(raw.max(previous_bb as f64 + 1.0), level_unit);
        }
        if bb <= previous_bb {
            bb = snap_above(previous_bb, level_unit);
            sb = if params.pot_limit {
                bb
            } else {
                snap(bb as f64 / 2.0, level_unit).min(bb)
            };
        }
        previous_bb = bb;
        let ante = if params.pot_limit {
            0
        } else {
            match params.ante_style.as_str() {
                "bb" => bb,
                "bb_from" if play_no >= params.ante_from_level.max(1) => bb,
                _ => 0,
            }
        };
        levels.push(GeneratedLevel {
            small_blind: sb,
            big_blind: bb,
            ante,
            duration_secs: params.level_minutes.saturating_mul(60),
            is_break: false,
        });
        if params.break_every_levels > 0
            && play_no % params.break_every_levels == 0
            && play_no < play_levels
        {
            levels.push(GeneratedLevel {
                small_blind: 0,
                big_blind: 0,
                ante: 0,
                duration_secs: params.break_minutes.saturating_mul(60),
                is_break: true,
            });
        }
    }

    // Colour up a denomination once the small blind reaches 4× its value
    // (e.g. 25s come off when blinds reach 100/200).
    let play: Vec<&GeneratedLevel> = levels.iter().filter(|l| !l.is_break).collect();
    let largest_denom = denoms_sorted.last().copied();
    let colour_ups = denoms_sorted
        .iter()
        .map(|value| {
            // The largest denomination stays in play to the end.
            if Some(*value) == largest_denom {
                return ColourUp {
                    value: *value,
                    remove_after_level: 0,
                };
            }
            let remove_after = play
                .iter()
                .position(|l| i128::from(l.small_blind) >= 4 * i128::from(*value))
                .map(|idx| idx as i64) // remove after the previous play level
                .unwrap_or(0);
            ColourUp {
                value: *value,
                remove_after_level: remove_after,
            }
        })
        .collect();

    Ok(Generated {
        total_minutes: levels.iter().map(|l| l.duration_secs).sum::<i64>() / 60,
        play_levels,
        starting_big_blind: start_bb,
        final_big_blind: previous_bb,
        levels,
        colour_ups,
    })
}

// ---------------------------------------------------------------------
// Structure planner: from "how many players, how long" to suggested
// denominations, a starting stack with an exact per-player chip
// breakdown, field-wide chip totals, and a generated blind structure.
// ---------------------------------------------------------------------

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Deserialize, Default)]
#[serde(default)]
pub struct PlanChip {
    pub value: i64,
    pub color: String,
    /// Chips of this denomination the host owns; None = not stated.
    pub inventory: Option<i64>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct PlanParams {
    /// Players expected (first entries).
    pub entries: i64,
    /// Extra stacks for re-entries / rebuys / add-ons.
    pub extra_entries: i64,
    pub target_minutes: i64,
    /// 0 = derive a level length from the target duration.
    pub level_minutes: i64,
    /// Starting-stack depth in big blinds (100 turbo, 250 standard,
    /// 400 deep). 0 = standard.
    pub depth_bb: i64,
    /// 0 = suggest a stack from depth and denominations.
    pub starting_stack: i64,
    /// 0 = derive from stack and depth.
    pub starting_big_blind: i64,
    pub ante_style: String,
    pub ante_from_level: i64,
    pub break_every_levels: i64,
    pub break_minutes: i64,
    pub pot_limit: bool,
    /// Suggest a denomination set instead of using `chips`.
    pub suggest_chips: bool,
    /// Preferred smallest denomination when suggesting; 0 = 25.
    pub smallest_chip: i64,
    /// How many denominations to suggest (4–6); 0 = 5.
    pub denomination_count: i64,
    /// Host's denominations (or, when suggesting, inventory counts in
    /// smallest-to-largest order matched onto the suggested set).
    pub chips: Vec<PlanChip>,
}

impl Default for PlanParams {
    fn default() -> Self {
        Self {
            entries: 20,
            extra_entries: 0,
            target_minutes: 300,
            level_minutes: 0,
            depth_bb: 0,
            starting_stack: 0,
            starting_big_blind: 0,
            ante_style: "bb_from".into(),
            ante_from_level: 5,
            break_every_levels: 7,
            break_minutes: 10,
            pot_limit: false,
            suggest_chips: true,
            smallest_chip: 0,
            denomination_count: 0,
            chips: Vec::new(),
        }
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
pub struct PlannedChip {
    pub value: i64,
    pub color: String,
    pub remove_after_level: i64,
    pub per_player: i64,
    pub total_needed: i64,
    pub inventory: Option<i64>,
    /// Chips short of the stated inventory (0 when covered/unstated).
    pub shortfall: i64,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub chips: Vec<PlannedChip>,
    pub starting_stack: i64,
    pub starting_small_blind: i64,
    pub starting_big_blind: i64,
    /// Starting stack measured in starting big blinds.
    pub depth_bb: i64,
    pub level_minutes: i64,
    pub entries: i64,
    pub extra_entries: i64,
    pub total_stacks: i64,
    pub target_minutes: i64,
    pub levels: Vec<GeneratedLevel>,
    pub play_levels: i64,
    pub total_minutes: i64,
    pub final_big_blind: i64,
    pub warnings: Vec<String>,
}

const COLOUR_PALETTE: [&str; 8] = [
    "green", "black", "purple", "yellow", "orange", "grey", "blue", "pink",
];

fn default_colour(value: i64, index: usize) -> String {
    // Common casino colour conventions where they exist.
    let known = match value {
        1 => "white",
        5 => "red",
        25 => "green",
        100 => "black",
        500 => "purple",
        1_000 => "yellow",
        5_000 => "orange",
        25_000 => "grey",
        _ => "",
    };
    if known.is_empty() {
        COLOUR_PALETTE[index % COLOUR_PALETTE.len()].into()
    } else {
        known.into()
    }
}

/// Standard denomination ladder from `smallest`: ×4, ×5, ×2, ×5, ×2…
/// (25/100/500/1000/5000/10000…), so every value divides the next and
/// blinds stay makeable after each colour-up.
fn suggest_denominations(smallest: i64, count: usize) -> Vec<i64> {
    let ratios = [4i64, 5, 2, 5, 2, 5, 2, 5];
    let mut values = vec![smallest];
    for i in 0..count.saturating_sub(1) {
        let next = values[i].saturating_mul(ratios[i % ratios.len()]);
        values.push(next.min(limits::MAX_CHIPS));
    }
    values
}

fn gcd(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.unsigned_abs(), b.unsigned_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a as i64
}

/// Exact per-player chip breakdown summing to `stack`, with sensible
/// counts (plenty of small chips for early blinds/antes, the bulk of
/// the value in the larger denominations). Bounded search: counts are
/// tried near their preferred values, pruned by the gcd of the
/// denominations still to place.
fn chip_breakdown(stack: i64, denoms: &[i64]) -> Result<Vec<i64>, String> {
    let n = denoms.len();
    // Preferred counts by rank; scaled down when a denomination is
    // large relative to the stack.
    let rank_pref = [16i64, 12, 10, 8, 6, 5, 4, 4, 3, 3, 2, 2];
    let mut preferred: Vec<i64> = denoms
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let by_rank = rank_pref.get(i).copied().unwrap_or(2);
            // A denomination worth more than ~1/6 of the stack gets
            // only a couple of chips in the preferred mix.
            let by_value = (stack / (*v).max(1) / 6).max(1);
            by_rank.min(by_value.max(2)).max(1)
        })
        .collect();
    // The largest denomination takes the bulk of the remaining value.
    if let Some(last) = preferred.last_mut() {
        *last = (stack / denoms[n - 1].max(1) / 2).max(1);
    }
    // If the preferred small chips alone exceed the stack, scale down.
    let preferred_value: i128 = preferred
        .iter()
        .zip(denoms)
        .map(|(c, v)| i128::from(*c) * i128::from(*v))
        .sum();
    if preferred_value > i128::from(stack) {
        for c in preferred.iter_mut() {
            *c = (*c / 2).max(1);
        }
    }

    // suffix_gcd[i] = gcd of denoms[i..], for pruning.
    let mut suffix_gcd = vec![0i64; n + 1];
    for i in (0..n).rev() {
        suffix_gcd[i] = gcd(suffix_gcd[i + 1], denoms[i]);
    }
    if stack % suffix_gcd[0].max(1) != 0 {
        return Err(format!(
            "A {stack} stack cannot be made exactly from these denominations; \
             adjust the stack to a multiple of {} or change the denominations",
            suffix_gcd[0]
        ));
    }

    fn search(
        idx: usize,
        remaining: i64,
        denoms: &[i64],
        preferred: &[i64],
        suffix_gcd: &[i64],
        counts: &mut Vec<i64>,
        budget: &mut i64,
    ) -> bool {
        if *budget <= 0 {
            return false;
        }
        *budget -= 1;
        if idx == denoms.len() {
            return remaining == 0;
        }
        if remaining < 0 || remaining % suffix_gcd[idx].max(1) != 0 {
            return false;
        }
        let value = denoms[idx];
        if idx == denoms.len() - 1 {
            if remaining % value == 0 {
                counts[idx] = remaining / value;
                return true;
            }
            return false;
        }
        // Even maxing out the rest must be able to reach `remaining`:
        // the remaining denominations are unbounded above, so only the
        // minimum (0) matters; the real constraint is leaving a
        // remainder the rest can form, checked via gcd above.
        let max_count = remaining / value;
        let pref = preferred[idx].min(max_count);
        // Try counts nearest the preference first, within a window
        // wide enough to satisfy congruences (ratios up to ~10).
        let window = 40i64;
        let mut candidates: Vec<i64> = (0..=window)
            .flat_map(|d| [pref + d, pref - d])
            .filter(|c| *c >= 0 && *c <= max_count)
            .collect();
        candidates.sort_by_key(|c| (c - pref).abs());
        candidates.dedup();
        for count in candidates {
            let rest = remaining - count * value;
            if rest < 0 || rest % suffix_gcd[idx + 1].max(1) != 0 {
                continue;
            }
            counts[idx] = count;
            if search(idx + 1, rest, denoms, preferred, suffix_gcd, counts, budget) {
                return true;
            }
        }
        counts[idx] = 0;
        false
    }

    let mut counts = vec![0i64; n];
    let mut budget = 200_000i64;
    if search(
        0,
        stack,
        denoms,
        &preferred,
        &suffix_gcd,
        &mut counts,
        &mut budget,
    ) {
        Ok(counts)
    } else {
        Err(format!(
            "A {stack} stack cannot be made exactly from these denominations \
             with sensible chip counts; adjust the stack or denominations"
        ))
    }
}

/// Derive a level length from the target duration: enough levels for
/// ~35% blind growth to reach the end, snapped to a round number.
fn derive_level_minutes(params: &PlanParams, depth_bb: i64) -> i64 {
    let total_stacks = (params.entries + params.extra_entries).max(2) as f64;
    // Blind growth needed from start to ~20 BB total in play.
    let growth_ratio = (total_stacks * depth_bb as f64 / 20.0).max(4.0);
    let play_levels = (growth_ratio.ln() / 1.35f64.ln()).ceil() + 1.0;
    let breaks = if params.break_every_levels > 0 {
        ((play_levels as i64 - 1) / params.break_every_levels).max(0) as f64
    } else {
        0.0
    };
    let play_minutes = params.target_minutes as f64 - breaks * params.break_minutes as f64;
    let raw = play_minutes / play_levels.max(4.0);
    // Snap to a friendly level length.
    let options = [5i64, 8, 10, 12, 15, 18, 20, 25, 30, 40, 45, 60];
    options
        .into_iter()
        .min_by_key(|o| ((*o as f64) - raw).abs() as i64)
        .unwrap_or(20)
        .clamp(5, 60)
}

pub fn plan(params: &PlanParams) -> Result<Plan, String> {
    if !(2..=10_000).contains(&params.entries) {
        return Err("Players must be between 2 and 10,000".into());
    }
    if !(0..=10_000).contains(&params.extra_entries) {
        return Err("Extra stacks must be between 0 and 10,000".into());
    }
    if !(30..=24 * 60).contains(&params.target_minutes) {
        return Err("Target duration must be between 30 minutes and 24 hours".into());
    }
    if params.level_minutes != 0 && !(1..=120).contains(&params.level_minutes) {
        return Err("Level length must be between 1 and 120 minutes".into());
    }
    let depth_bb = if params.depth_bb == 0 {
        250
    } else {
        params.depth_bb
    };
    if !(20..=2_000).contains(&depth_bb) {
        return Err("Stack depth must be between 20 and 2,000 big blinds".into());
    }
    if params.starting_stack != 0 && !(100..=limits::MAX_CHIPS).contains(&params.starting_stack) {
        return Err(format!(
            "Starting stack must be between 100 and {} (or 0 to suggest one)",
            limits::MAX_CHIPS
        ));
    }
    if params.starting_big_blind != 0
        && !(1..=limits::MAX_CHIPS).contains(&params.starting_big_blind)
    {
        return Err("Starting big blind is out of range".into());
    }
    if params.chips.len() > 12 {
        return Err("The planner handles at most 12 denominations".into());
    }
    for chip in &params.chips {
        if !(1..=limits::MAX_CHIPS).contains(&chip.value) && !params.suggest_chips {
            return Err("Chip denominations must be between 1 and 1,000,000,000".into());
        }
        if chip
            .inventory
            .is_some_and(|i| !(0..=1_000_000).contains(&i))
        {
            return Err("Chip inventory counts must be between 0 and 1,000,000".into());
        }
        if !limits::str_ok(&chip.color, 32) {
            return Err("Chip colour names must be at most 32 characters".into());
        }
    }

    // Denominations: suggested ladder, or the host's own (sorted).
    let mut warnings = Vec::new();
    let (denoms, colours, inventories): (Vec<i64>, Vec<String>, Vec<Option<i64>>) =
        if params.suggest_chips {
            let smallest = if params.smallest_chip == 0 {
                25
            } else {
                params.smallest_chip
            };
            if !(1..=limits::MAX_CHIPS / 10_000).contains(&smallest) {
                return Err("Smallest chip is out of range".into());
            }
            let count = if params.denomination_count == 0 {
                5
            } else {
                params.denomination_count
            };
            if !(3..=8).contains(&count) {
                return Err("Suggest between 3 and 8 denominations".into());
            }
            let denoms = suggest_denominations(smallest, count as usize);
            let colours = denoms
                .iter()
                .enumerate()
                .map(|(i, v)| default_colour(*v, i))
                .collect();
            // Inventory counts, if given, match smallest-to-largest.
            let inventories = (0..denoms.len())
                .map(|i| params.chips.get(i).and_then(|c| c.inventory))
                .collect();
            (denoms, colours, inventories)
        } else {
            if params.chips.is_empty() {
                return Err("Enter your chip denominations, or ask for a suggested set".into());
            }
            let mut chips: Vec<&PlanChip> = params.chips.iter().collect();
            chips.sort_by_key(|c| c.value);
            chips.dedup_by_key(|c| c.value);
            let denoms: Vec<i64> = chips.iter().map(|c| c.value).collect();
            let colours = chips
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    if c.color.trim().is_empty() {
                        default_colour(c.value, i)
                    } else {
                        c.color.trim().to_string()
                    }
                })
                .collect();
            let inventories = chips.iter().map(|c| c.inventory).collect();
            (denoms, colours, inventories)
        };
    let unit = denoms[0];

    // Starting blinds and stack, consistent with the denominations:
    // small blind = 2× the smallest chip by default (50/100 with 25s),
    // stack = depth × big blind. Explicit values win.
    let start_bb = if params.starting_big_blind > 0 {
        snap(params.starting_big_blind as f64, unit)
    } else if params.starting_stack > 0 {
        snap(params.starting_stack as f64 / depth_bb as f64, unit)
    } else {
        unit.saturating_mul(4)
    };
    let starting_stack = if params.starting_stack > 0 {
        params.starting_stack
    } else {
        // Round the suggested stack to a multiple of the largest
        // denomination when that stays close, so breakdowns are clean.
        let raw = start_bb.saturating_mul(depth_bb);
        let largest = *denoms.last().unwrap();
        let rounded = (raw + largest / 2) / largest * largest;
        if rounded > 0 && (rounded - raw).abs() * 10 <= raw {
            rounded
        } else {
            raw
        }
    };
    if !(100..=limits::MAX_CHIPS).contains(&starting_stack) {
        return Err(
            "The suggested starting stack is out of range; adjust depth or denominations".into(),
        );
    }

    let level_minutes = if params.level_minutes > 0 {
        params.level_minutes
    } else {
        derive_level_minutes(params, depth_bb)
    };
    let total_stacks = params.entries + params.extra_entries;

    let generated = generate(&GenerateParams {
        starting_stack,
        entries: total_stacks,
        level_minutes,
        starting_big_blind: start_bb,
        target_minutes: params.target_minutes,
        ante_style: params.ante_style.clone(),
        ante_from_level: params.ante_from_level,
        break_every_levels: params.break_every_levels,
        break_minutes: params.break_minutes,
        pot_limit: params.pot_limit,
        chips: denoms.clone(),
    })?;

    let breakdown = chip_breakdown(starting_stack, &denoms)?;
    let chips: Vec<PlannedChip> = denoms
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let per_player = breakdown[i];
            let total_needed = per_player.saturating_mul(total_stacks);
            let inventory = inventories[i];
            let shortfall = inventory
                .map(|owned| (total_needed - owned).max(0))
                .unwrap_or(0);
            PlannedChip {
                value: *value,
                color: colours[i].clone(),
                remove_after_level: generated
                    .colour_ups
                    .iter()
                    .find(|c| c.value == *value)
                    .map(|c| c.remove_after_level)
                    .unwrap_or(0),
                per_player,
                total_needed,
                inventory,
                shortfall,
            }
        })
        .collect();
    for chip in &chips {
        if chip.shortfall > 0 {
            warnings.push(format!(
                "Not enough {} chips: need {} for {} stacks, you have {} ({} short). \
                 Reduce players/extra stacks, change the breakdown, or use a larger stack denomination mix.",
                chip.value,
                chip.total_needed,
                total_stacks,
                chip.inventory.unwrap_or(0),
                chip.shortfall
            ));
        }
    }
    if params.extra_entries > 0 {
        warnings.push(format!(
            "Chip totals cover {} first entries plus {} extra stacks for re-entries/add-ons.",
            params.entries, params.extra_entries
        ));
    }
    let first = generated
        .levels
        .iter()
        .find(|l| !l.is_break)
        .cloned()
        .unwrap_or(GeneratedLevel {
            small_blind: 0,
            big_blind: start_bb,
            ante: 0,
            duration_secs: 0,
            is_break: false,
        });

    Ok(Plan {
        chips,
        starting_stack,
        starting_small_blind: first.small_blind,
        starting_big_blind: generated.starting_big_blind,
        depth_bb: starting_stack / generated.starting_big_blind.max(1),
        level_minutes,
        entries: params.entries,
        extra_entries: params.extra_entries,
        total_stacks,
        target_minutes: params.target_minutes,
        levels: generated.levels,
        play_levels: generated.play_levels,
        total_minutes: generated.total_minutes,
        final_big_blind: generated.final_big_blind,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(g: &Generated) -> Vec<&GeneratedLevel> {
        g.levels.iter().filter(|l| !l.is_break).collect()
    }

    #[test]
    fn defaults_match_house_shape() {
        let g = generate(&GenerateParams::default()).unwrap();
        let play = play(&g);
        assert_eq!((play[0].small_blind, play[0].big_blind), (50, 100));
        assert!(play.iter().all(|l| l.duration_secs == 18 * 60));
        // BB ante from level 5.
        assert!(play[..4].iter().all(|l| l.ante == 0));
        assert!(play[4..].iter().all(|l| l.ante == l.big_blind));
        // Blinds strictly increase; final BB near total/20 = 25,000.
        assert!(play.windows(2).all(|w| w[1].big_blind > w[0].big_blind));
        assert!(
            g.final_big_blind >= 15_000 && g.final_big_blind <= 40_000,
            "{}",
            g.final_big_blind
        );
        // Breaks after every 7 play levels, none at the end.
        assert!(!g.levels.last().unwrap().is_break);
        let breaks = g.levels.iter().filter(|l| l.is_break).count();
        assert_eq!(breaks as i64, (g.play_levels - 1) / 7);
    }

    #[test]
    fn target_duration_is_approximate() {
        let params = GenerateParams {
            target_minutes: 300,
            level_minutes: 20,
            entries: 30,
            ..GenerateParams::default()
        };
        let g = generate(&params).unwrap();
        assert!(
            (g.total_minutes - 300).abs() <= 20,
            "total {} vs target 300",
            g.total_minutes
        );
        assert!(play(&g).windows(2).all(|w| w[1].big_blind > w[0].big_blind));
    }

    #[test]
    fn pot_limit_equal_blinds_no_ante() {
        let params = GenerateParams {
            pot_limit: true,
            ..GenerateParams::default()
        };
        let g = generate(&params).unwrap();
        assert!(play(&g)
            .iter()
            .all(|l| l.small_blind == l.big_blind && l.ante == 0));
    }

    #[test]
    fn chips_snap_and_colour_up() {
        let params = GenerateParams {
            chips: vec![25, 100, 500, 1000, 5000],
            ..GenerateParams::default()
        };
        let g = generate(&params).unwrap();
        assert!(play(&g)
            .iter()
            .all(|l| l.small_blind % 25 == 0 && l.big_blind % 25 == 0));
        let up25 = g.colour_ups.iter().find(|c| c.value == 25).unwrap();
        assert!(up25.remove_after_level >= 1);
        // The level after removal has SB >= 100.
        let play = play(&g);
        assert!(play[up25.remove_after_level as usize].small_blind >= 100);
    }

    #[test]
    fn extreme_inputs_rejected_not_hung() {
        // Regression (C2): starting_big_blind = i64::MAX used to
        // infinite-loop snap_above and hang a worker (and the clock).
        for params in [
            GenerateParams {
                starting_big_blind: i64::MAX,
                ..GenerateParams::default()
            },
            GenerateParams {
                starting_stack: i64::MAX,
                ..GenerateParams::default()
            },
            GenerateParams {
                break_minutes: i64::MAX,
                ..GenerateParams::default()
            },
            GenerateParams {
                chips: vec![i64::MAX],
                ..GenerateParams::default()
            },
            GenerateParams {
                chips: vec![25; limits::MAX_DENOMINATIONS + 1],
                ..GenerateParams::default()
            },
            GenerateParams {
                break_every_levels: i64::MAX,
                ..GenerateParams::default()
            },
        ] {
            assert!(generate(&params).is_err(), "{params:?}");
        }
        // Boundary values still generate, with strictly rising blinds.
        let g = generate(&GenerateParams {
            starting_stack: limits::MAX_CHIPS,
            starting_big_blind: limits::MAX_CHIPS / 1000,
            chips: vec![limits::MAX_CHIPS],
            break_minutes: 24 * 60,
            ..GenerateParams::default()
        })
        .unwrap();
        assert!(play(&g).windows(2).all(|w| w[1].big_blind > w[0].big_blind));
    }

    #[test]
    fn invalid_inputs_rejected() {
        assert!(generate(&GenerateParams {
            entries: 1,
            ..GenerateParams::default()
        })
        .is_err());
        assert!(generate(&GenerateParams {
            ante_style: "bogus".into(),
            ..GenerateParams::default()
        })
        .is_err());
        assert!(generate(&GenerateParams {
            target_minutes: 10,
            ..GenerateParams::default()
        })
        .is_err());
    }
    #[test]
    fn plan_accepts_players_plus_extra_stacks_over_10000() {
        // Regression: entries and extra_entries each validate to
        // 10,000, but their sum was passed to generate() whose cap
        // rejected the plan with a message about the wrong field.
        let params = PlanParams {
            entries: 6_000,
            extra_entries: 6_000,
            ..PlanParams::default()
        };
        let planned = plan(&params).unwrap();
        assert_eq!(planned.entries, 6_000);
        assert_eq!(planned.extra_entries, 6_000);
        let maxed = PlanParams {
            entries: 10_000,
            extra_entries: 10_000,
            ..PlanParams::default()
        };
        assert!(plan(&maxed).is_ok());
        // Direct generate() beyond the combined cap still errors.
        let generated = generate(&GenerateParams {
            entries: 20_001,
            ..GenerateParams::default()
        });
        assert!(generated.is_err());
    }

    #[test]
    fn plan_suggests_denominations_stack_and_breakdown() {
        let p = plan(&PlanParams {
            entries: 20,
            target_minutes: 300,
            ..PlanParams::default()
        })
        .unwrap();
        let values: Vec<i64> = p.chips.iter().map(|c| c.value).collect();
        assert_eq!(values, vec![25, 100, 500, 1000, 5000]);
        assert_eq!((p.starting_small_blind, p.starting_big_blind), (50, 100));
        assert_eq!(p.starting_stack, 25_000);
        assert_eq!(p.depth_bb, 250);
        // Breakdown sums exactly, with plenty of small chips.
        let sum: i64 = p.chips.iter().map(|c| c.value * c.per_player).sum();
        assert_eq!(sum, p.starting_stack);
        assert!(p.chips[0].per_player >= 8, "{:?}", p.chips[0]);
        assert!(p.chips.iter().all(|c| c.per_player >= 1));
        assert!(p.chips.iter().all(|c| c.total_needed == c.per_player * 20));
        // Duration lands within a level of the 5h target.
        assert!(
            (p.total_minutes - 300).abs() <= p.level_minutes,
            "total {} level {}",
            p.total_minutes,
            p.level_minutes
        );
    }

    #[test]
    fn plan_matrix_duration_and_makeable_blinds() {
        for entries in [6, 10, 20, 40, 100] {
            for target in [120, 240, 360, 600] {
                for depth in [100, 250, 400] {
                    let p = plan(&PlanParams {
                        entries,
                        target_minutes: target,
                        depth_bb: depth,
                        ..PlanParams::default()
                    })
                    .unwrap_or_else(|e| panic!("{entries} players {target}m depth {depth}: {e}"));
                    assert!(
                        (p.total_minutes - target).abs() <= p.level_minutes + 10,
                        "{entries} players {target}m depth {depth}: total {} level {}",
                        p.total_minutes,
                        p.level_minutes
                    );
                    // Every blind/ante is makeable from denominations
                    // still in play at that level.
                    let mut play_no = 0;
                    for level in p.levels.iter().filter(|l| !l.is_break) {
                        play_no += 1;
                        let in_play: Vec<i64> = p
                            .chips
                            .iter()
                            .filter(|c| {
                                c.remove_after_level == 0 || play_no <= c.remove_after_level
                            })
                            .map(|c| c.value)
                            .collect();
                        let unit = *in_play.iter().min().unwrap();
                        assert_eq!(level.small_blind % unit, 0, "level {play_no} sb");
                        assert_eq!(level.big_blind % unit, 0, "level {play_no} bb");
                        assert_eq!(level.ante % unit, 0, "level {play_no} ante");
                    }
                    let sum: i64 = p.chips.iter().map(|c| c.value * c.per_player).sum();
                    assert_eq!(sum, p.starting_stack);
                }
            }
        }
    }

    #[test]
    fn plan_with_host_chips_and_inventory_shortfall() {
        let p = plan(&PlanParams {
            entries: 10,
            extra_entries: 5,
            target_minutes: 240,
            level_minutes: 20,
            suggest_chips: false,
            chips: vec![
                PlanChip {
                    value: 25,
                    color: "green".into(),
                    inventory: Some(100),
                },
                PlanChip {
                    value: 100,
                    color: "black".into(),
                    inventory: None,
                },
                PlanChip {
                    value: 500,
                    color: "purple".into(),
                    inventory: None,
                },
                PlanChip {
                    value: 1000,
                    color: "yellow".into(),
                    inventory: None,
                },
            ],
            ..PlanParams::default()
        })
        .unwrap();
        assert_eq!(p.total_stacks, 15);
        assert!(p.chips[0].shortfall > 0);
        assert!(p.warnings.iter().any(|w| w.contains("Not enough 25 chips")));
        assert!(p.warnings.iter().any(|w| w.contains("extra stacks")));
    }

    #[test]
    fn plan_pot_limit_equal_blinds() {
        let p = plan(&PlanParams {
            pot_limit: true,
            smallest_chip: 5,
            denomination_count: 4,
            ..PlanParams::default()
        })
        .unwrap();
        assert!(p
            .levels
            .iter()
            .filter(|l| !l.is_break)
            .all(|l| l.small_blind == l.big_blind && l.ante == 0));
        let values: Vec<i64> = p.chips.iter().map(|c| c.value).collect();
        assert_eq!(values, vec![5, 20, 100, 200]);
    }

    #[test]
    fn breakdown_exact_or_clear_error() {
        assert_eq!(
            chip_breakdown(25_000, &[25, 100, 500, 1000, 5000])
                .unwrap()
                .iter()
                .zip([25, 100, 500, 1000, 5000])
                .map(|(c, v)| c * v)
                .sum::<i64>(),
            25_000
        );
        // Not a multiple of the gcd: clear error, no hang.
        assert!(chip_breakdown(10_001, &[25, 100, 500]).is_err());
        // Non-divisible denominations still solve when possible.
        let counts = chip_breakdown(1_000, &[30, 70, 200]).unwrap();
        assert_eq!(counts[0] * 30 + counts[1] * 70 + counts[2] * 200, 1_000);
    }

    #[test]
    fn plan_hostile_inputs_rejected() {
        for params in [
            PlanParams {
                entries: i64::MAX,
                ..PlanParams::default()
            },
            PlanParams {
                target_minutes: i64::MAX,
                ..PlanParams::default()
            },
            PlanParams {
                smallest_chip: i64::MAX,
                ..PlanParams::default()
            },
            PlanParams {
                denomination_count: 99,
                ..PlanParams::default()
            },
            PlanParams {
                depth_bb: i64::MAX,
                ..PlanParams::default()
            },
            PlanParams {
                suggest_chips: false,
                chips: vec![PlanChip {
                    value: i64::MAX,
                    color: "x".into(),
                    inventory: None,
                }],
                ..PlanParams::default()
            },
            PlanParams {
                chips: (0..13)
                    .map(|i| PlanChip {
                        value: i + 1,
                        color: "x".into(),
                        inventory: Some(1),
                    })
                    .collect(),
                ..PlanParams::default()
            },
        ] {
            assert!(plan(&params).is_err(), "{params:?}");
        }
    }
}
