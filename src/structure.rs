//! Blind structure generator: geometric progression from a starting big
//! blind to the level where the field holds ~20 big blinds in total
//! (the same heuristic as the estimated-finish clock), snapped to
//! chip-friendly values.

use crate::limits;
use serde::{Deserialize, Serialize};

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

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct GeneratedLevel {
    pub small_blind: i64,
    pub big_blind: i64,
    pub ante: i64,
    pub duration_secs: i64,
    pub is_break: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ColourUp {
    pub value: i64,
    /// Remove after this play level (0 = keep in play).
    pub remove_after_level: i64,
}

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
    if !(2..=10_000).contains(&params.entries) {
        return Err("Expected entries must be between 2 and 10,000".into());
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
    let mut levels = Vec::new();
    let mut previous_bb = 0;
    for i in 0..play_levels {
        let play_no = i + 1;
        let raw = start_bb as f64 * growth.powi(i as i32);
        let mut bb = snap(raw, unit);
        if bb <= previous_bb {
            bb = snap_above(previous_bb, unit);
        }
        previous_bb = bb;
        let sb = if params.pot_limit {
            bb
        } else {
            snap(bb as f64 / 2.0, unit).min(bb)
        };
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
    let mut denoms: Vec<i64> = params.chips.iter().copied().filter(|c| *c > 0).collect();
    denoms.sort_unstable();
    denoms.dedup();
    let colour_ups = denoms
        .iter()
        .map(|value| {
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
}
