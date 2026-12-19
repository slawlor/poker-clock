//! Server-authoritative clock engine and live tournament state.

use crate::db::{self, Level, Tournament};
use crate::money;
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;

pub type Db = Arc<Mutex<Connection>>;

/// Per-tournament broadcast channels for WebSocket subscribers (concurrent screens).
#[derive(Default)]
pub struct Hub {
    channels: Mutex<HashMap<i64, broadcast::Sender<String>>>,
}

impl Hub {
    pub fn subscribe(&self, tournament_id: i64) -> broadcast::Receiver<String> {
        let mut map = self.channels.lock().unwrap();
        let tx = map
            .entry(tournament_id)
            .or_insert_with(|| broadcast::channel(64).0);
        tx.subscribe()
    }

    pub fn publish(&self, tournament_id: i64, msg: String) {
        let map = self.channels.lock().unwrap();
        if let Some(tx) = map.get(&tournament_id) {
            let _ = tx.send(msg);
        }
    }

    pub fn has_subscribers(&self, tournament_id: i64) -> bool {
        let map = self.channels.lock().unwrap();
        map.get(&tournament_id)
            .map(|tx| tx.receiver_count() > 0)
            .unwrap_or(false)
    }
}

#[derive(Clone, bon::Builder)]
pub struct AppState {
    #[builder(with = |connection: Connection| Arc::new(Mutex::new(connection)))]
    pub db: Db,
    #[builder(default)]
    pub hub: Arc<Hub>,
    /// Admin PIN auth (see auth.rs). Defaults to no PIN; main sets
    /// the configured one.
    #[builder(default = Arc::new(crate::auth::AdminAuth::new(None)))]
    pub auth: Arc<crate::auth::AdminAuth>,
    /// Public TLS details when HTTPS is enabled (never key material).
    pub tls: Option<crate::tls::TlsInfo>,
}

impl AppState {
    /// Recompute a tournament's state and push it to all watching screens.
    pub fn broadcast(&self, tournament_id: i64) {
        let msg = {
            let conn = self.db.lock().unwrap();
            match tournament_state(&conn, tournament_id) {
                Ok(Some(state)) => state.to_string(),
                _ => return,
            }
        };
        self.hub.publish(tournament_id, msg);
    }
}

fn level_json(l: &Level, play_level_no: i64) -> Value {
    json!({
        "level_no": l.level_no,
        // Play-level number (breaks don't count): the "Level N" players see,
        // and what rebuy/re-entry "through level" windows refer to. For a
        // break row this is the play level it follows.
        "play_level_no": play_level_no,
        "small_blind": l.small_blind,
        "big_blind": l.big_blind,
        "ante": l.ante,
        "duration_secs": l.duration_secs,
        "is_break": l.is_break,
    })
}

/// Play-level number for each row of a structure, parallel to `levels`.
/// Play rows count up from 1; a break row carries the number of the play
/// level it follows (0 if the structure starts with a break).
pub fn play_level_numbers(levels: &[Level]) -> Vec<i64> {
    let mut n = 0;
    levels
        .iter()
        .map(|l| {
            if !l.is_break {
                n += 1;
            }
            n
        })
        .collect()
}

/// The play level the clock is currently in (or, during a break, the play
/// level that just finished). Re-entry "through level 7" therefore stays
/// open through the break after level 7 and closes when level 8 starts.
pub fn current_play_level(levels: &[Level], current_level: i64) -> i64 {
    levels
        .iter()
        .filter(|l| l.level_no <= current_level && !l.is_break)
        .count() as i64
}

/// Aggregate entry counts/amounts for a tournament.
pub struct Aggregates {
    pub buyins: i64,
    pub reentries: i64,
    pub surrenders: i64,
    pub rebuys: i64,
    pub addons: i64,
    pub total_amount_cents: i64,
    pub total_chips: i64,
    pub players_remaining: i64,
    pub unique_players: i64,
}

pub fn aggregates(conn: &Connection, tournament_id: i64) -> Result<Aggregates> {
    let mut stmt = conn.prepare(
        "SELECT kind, COUNT(*), COALESCE(SUM(amount_cents),0), COALESCE(SUM(chips),0) \
         FROM entries WHERE tournament_id = ?1 GROUP BY kind",
    )?;
    let rows = stmt.query_map(params![tournament_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    })?;
    let mut agg = Aggregates {
        buyins: 0,
        reentries: 0,
        surrenders: 0,
        rebuys: 0,
        addons: 0,
        total_amount_cents: 0,
        total_chips: 0,
        players_remaining: 0,
        unique_players: 0,
    };
    for row in rows {
        let (kind, count, amount, chips) = row?;
        match kind.as_str() {
            "buyin" => agg.buyins = count,
            "reentry" => agg.reentries = count,
            "surrender" => agg.surrenders = count,
            "rebuy" => agg.rebuys = count,
            "addon" => agg.addons = count,
            _ => {}
        }
        // Saturating: a legacy/imported row must not panic under the lock.
        agg.total_amount_cents = agg.total_amount_cents.saturating_add(amount);
        agg.total_chips = agg.total_chips.saturating_add(chips);
    }
    agg.players_remaining = conn.query_row(
        "SELECT COUNT(*) FROM results WHERE tournament_id = ?1 AND alive = 1",
        params![tournament_id],
        |r| r.get(0),
    )?;
    agg.unique_players = conn.query_row(
        "SELECT COUNT(*) FROM results WHERE tournament_id = ?1",
        params![tournament_id],
        |r| r.get(0),
    )?;
    Ok(agg)
}

impl Aggregates {
    /// Entries for payout/points purposes: buy-ins + re-entries +
    /// surrender-and-re-entries (each funds a fresh entry).
    pub fn entries(&self) -> i64 {
        self.buyins
            .saturating_add(self.reentries)
            .saturating_add(self.surrenders)
    }
}

/// Is a rebuy/re-entry window open? `until_level` is a play level (breaks
/// don't count); 0 means no limit.
fn window_open(enabled: bool, until_level: i64, play_level: i64) -> bool {
    enabled && (until_level == 0 || play_level <= until_level)
}

pub fn registration_open(t: &Tournament, play_level: i64) -> bool {
    match t.status.as_str() {
        "scheduled" => true,
        "running" | "paused" => window_open(true, t.settings.registration_until_level, play_level),
        _ => false,
    }
}

/// Full live state for a tournament — what clock screens render.
pub fn tournament_state(conn: &Connection, tournament_id: i64) -> Result<Option<Value>> {
    let Some(t) = db::get_tournament(conn, tournament_id)? else {
        return Ok(None);
    };
    Ok(Some(state_for(conn, &t)?))
}

pub fn mystery_draws(conn: &Connection, id: i64) -> rusqlite::Result<Vec<(i64, i64)>> {
    let mut stmt = conn.prepare("SELECT hunter_player_id,amount_cents FROM bounty_events WHERE tournament_id=?1 ORDER BY id")?;
    let rows = stmt.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    rows.collect()
}

pub fn remaining_prizes(
    t: &Tournament,
    entries: i64,
    draws: &[(i64, i64)],
) -> Result<std::collections::BTreeMap<i64, i64>, &'static str> {
    let paid: Vec<_> = draws.iter().map(|&(_, amount)| amount).collect();
    money::mystery_pool(
        t.settings.bounty_cents,
        &t.settings.options.mystery_prizes_cents,
        entries,
        &paid,
    )
}

pub fn state_for(conn: &Connection, t: &Tournament) -> Result<Value> {
    let levels = db::tournament_levels(conn, t.id)?;
    let agg = aggregates(conn, t.id)?;
    let now = db::now_secs();

    let current = levels
        .iter()
        .find(|l| l.level_no == t.current_level)
        .or_else(|| levels.last());
    let next = levels.iter().find(|l| l.level_no == t.current_level + 1);
    // Next non-break level, for "blinds after the break" display.
    let next_play = levels
        .iter()
        .find(|l| l.level_no > t.current_level && !l.is_break);

    let seconds_remaining: i64 = match t.status.as_str() {
        "running" => t.level_ends_at.map(|e| (e - now).max(0)).unwrap_or(0),
        "paused" => t.paused_remaining_secs.unwrap_or(0),
        "scheduled" => current.map(|l| l.duration_secs).unwrap_or(0),
        _ => 0,
    };

    let play_nos = play_level_numbers(&levels);
    let play_no_of = |l: &Level| -> i64 {
        levels
            .iter()
            .position(|x| x.level_no == l.level_no)
            .map(|i| play_nos[i])
            .unwrap_or(0)
    };
    let play_level = current_play_level(&levels, t.current_level);

    let (prize_pool, bounty_pool, promo_pool) = money::pools(
        agg.total_amount_cents,
        agg.entries(),
        t.settings.bounty_cents,
        t.settings.promo_cents,
    );
    let percents = money::payout_percents(
        &t.settings.payout_structure,
        agg.entries(),
        agg.unique_players,
    );
    let payout_amounts = money::compute_payouts(prize_pool, &percents);
    let payouts: Vec<Value> = payout_amounts
        .iter()
        .enumerate()
        .map(|(i, amt)| json!({"place": i + 1, "amount_cents": amt}))
        .collect();

    let average_stack = if agg.players_remaining > 0 {
        agg.total_chips / agg.players_remaining
    } else {
        0
    };

    // Players table for the control room / clock sidebar.
    let players = player_rows(conn, t.id)?;
    // Recorded chip counts (0 = not recorded) for deal making.
    let counted: Vec<i64> = players
        .iter()
        .filter(|p| p["alive"] == true && p["chip_count"].as_i64().unwrap_or(0) > 0)
        .map(|p| p["chip_count"].as_i64().unwrap_or(0))
        .collect();
    let counted_chips: i64 = counted.iter().fold(0i64, |a, c| a.saturating_add(*c));
    let counted_players = counted.len() as i64;
    let mystery = if t.settings.options.mystery {
        let draws = mystery_draws(conn, t.id)?;
        let mut remaining =
            remaining_prizes(t, agg.entries(), &draws).map_err(anyhow::Error::msg)?;
        if t.status == "finished" {
            remaining.clear();
        }
        Some(
            json!({"remaining":remaining,"last":draws.last().map(|(hunter,amount)|json!({"player_id":hunter,"amount_cents":amount}))}),
        )
    } else {
        None
    };

    Ok(json!({
        "id": t.id,
        "name": t.name,
        "options":t.settings.options,
        "arrival_revision":conn.query_row("SELECT arrival_revision FROM tournaments WHERE id=?1",[t.id],|r|r.get::<_,i64>(0))?,
        "game": t.settings.game,
        "status": t.status,
        "scheduled_at": t.scheduled_at,
        "season_id": t.season_id,
        "server_now": now,
        "current_level": current.map(|l| level_json(l, play_no_of(l))),
        "next_level": next.map(|l| level_json(l, play_no_of(l))),
        "next_play_level": next_play.map(|l| level_json(l, play_no_of(l))),
        "current_play_level": play_level,
        "hand_for_hand": t.hand_for_hand != 0,
        "h4h_hands": t.h4h_hands,
        "seconds_remaining": seconds_remaining,
        "level_ends_at": t.level_ends_at,
        "players_remaining": agg.players_remaining,
        "unique_players": agg.unique_players,
        "total_entries": agg.entries(),
        "buyins": agg.buyins,
        "reentries": agg.reentries,
        "surrenders": agg.surrenders,
        "rebuys": agg.rebuys,
        "addons": agg.addons,
        "prize_pool_cents": prize_pool,
        "mystery": mystery,
        "bounty_pool_cents": bounty_pool,
        "bounty_cents": t.settings.bounty_cents,
        "promo_pool_cents": promo_pool,
        "promo_cents": t.settings.promo_cents,
        "buyin_cents": t.settings.buyin_cents,
        "starting_stack": t.settings.starting_stack,
        "total_chips": agg.total_chips,
        "average_stack": average_stack,
        "counted_chips": counted_chips,
        "counted_players": counted_players,
        "payouts": payouts,
        "places_paid": payouts.len(),
        "registration_open": registration_open(t, play_level),
        "registration_until_level": t.settings.registration_until_level,
        "rebuy_open": window_open(t.settings.rebuy_enabled, t.settings.rebuy_until_level, play_level),
        "reentry_open": window_open(t.settings.reentry_enabled, t.settings.reentry_until_level, play_level),
        "reentry_enabled": t.settings.reentry_enabled,
        "addon_enabled": t.settings.addon_enabled,
        "levels": levels.iter().zip(&play_nos).map(|(l, n)| level_json(l, *n)).collect::<Vec<_>>(),
        "players": players,
    }))
}

/// Per-player rows for a tournament: alive, entries, spent, bounties, result.
pub fn player_rows(conn: &Connection, tournament_id: i64) -> Result<Vec<Value>> {
    let mut stmt = conn.prepare(
        "SELECT r.player_id, p.name, p.nickname, r.alive, r.finish_position, \
                r.payout_cents, r.bounty_cents, r.points, r.eliminated_by_player_id,r.seat,r.head_cents, \
                r.chip_count \
         FROM results r JOIN players p ON p.id = r.player_id \
         WHERE r.tournament_id = ?1 \
         ORDER BY r.alive DESC, r.finish_position ASC, p.name",
    )?;
    let base = stmt
        .query_map(params![tournament_id], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, Option<i64>>(4)?,
                r.get::<_, i64>(5)?,
                r.get::<_, i64>(6)?,
                r.get::<_, f64>(7)?,
                r.get::<_, Option<i64>>(8)?,
                r.get::<_, i64>(9)?,
                r.get::<_, i64>(10)?,
                r.get::<_, i64>(11)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let mut out = Vec::new();
    for (
        pid,
        name,
        nickname,
        alive,
        finish,
        payout,
        bounty_won,
        points,
        elim_by,
        seat,
        head,
        chip_count,
    ) in base
    {
        let (entries_count, spent, reentries, rebuys, addons, surrenders): (
            i64,
            i64,
            i64,
            i64,
            i64,
            i64,
        ) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(amount_cents),0), \
                    COALESCE(SUM(kind='reentry'),0), COALESCE(SUM(kind='rebuy'),0), \
                    COALESCE(SUM(kind='addon'),0), COALESCE(SUM(kind='surrender'),0) \
             FROM entries WHERE tournament_id = ?1 AND player_id = ?2",
            params![tournament_id, pid],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )?;
        let bounties_won_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM bounty_events WHERE tournament_id = ?1 AND hunter_player_id = ?2",
            params![tournament_id, pid],
            |r| r.get(0),
        )?;
        let bounties_live_cents: i64 = conn.query_row(
            "SELECT COALESCE(SUM(amount_cents),0) FROM bounty_events \
             WHERE tournament_id = ?1 AND hunter_player_id = ?2",
            params![tournament_id, pid],
            |r| r.get(0),
        )?;
        out.push(json!({
            "player_id": pid,
            "seat":seat, "head_cents":head, "chip_count":chip_count,
            "name": name,
            "nickname": nickname,
            "alive": alive != 0,
            "finish_position": finish,
            "payout_cents": payout,
            "bounty_cents": bounty_won.max(bounties_live_cents),
            "bounties_won": bounties_won_count,
            // Legacy infinite points would serialize as null; show 0.
            "points": if points.is_finite() { points } else { 0.0 },
            "eliminated_by_player_id": elim_by,
            "entries": entries_count,
            "reentries": reentries,
            "surrenders": surrenders,
            "rebuys": rebuys,
            "addons": addons,
            "spent_cents": spent,
        }));
    }
    Ok(out)
}

/// Advance a running tournament past any expired levels. Returns true if the
/// clock changed. Pure-ish: operates on the DB row; unit-tested via advance_math.
pub fn advance_clock(conn: &Connection, t: &Tournament, now: i64) -> Result<bool> {
    if t.status != "running" {
        return Ok(false);
    }
    let Some(ends_at) = t.level_ends_at else {
        return Ok(false);
    };
    if now < ends_at {
        return Ok(false);
    }
    let levels = db::tournament_levels(conn, t.id)?;
    let (new_level, new_ends) = advance_math(&levels, t.current_level, ends_at, now);
    conn.execute(
        "UPDATE tournaments SET current_level = ?1, level_ends_at = ?2 WHERE id = ?3",
        params![new_level, new_ends, t.id],
    )?;
    Ok(true)
}

/// Given the level structure and an expired level end, compute where the
/// clock should be now. Carries the schedule forward level by level (no
/// drift), but if we're more than one level behind (server was down), snap
/// to now + current level duration. On the final level, the clock keeps
/// running and re-arms for another duration at the same blinds.
pub fn advance_math(levels: &[Level], current_level: i64, ends_at: i64, now: i64) -> (i64, i64) {
    let max_level = levels
        .iter()
        .map(|l| l.level_no)
        .max()
        .unwrap_or(current_level);
    let duration_of = |lvl: i64| -> i64 {
        levels
            .iter()
            .find(|l| l.level_no == lvl)
            .map(|l| l.duration_secs)
            .unwrap_or(1200)
    };

    let mut level = current_level;
    let mut end = ends_at;
    let mut steps = 0;
    while now >= end {
        steps += 1;
        if steps > 1 {
            // Badly behind: snap to a fresh duration at the level we reached.
            return (level, now + duration_of(level));
        }
        if level < max_level {
            level += 1;
        }
        end += duration_of(level);
    }
    (level, end)
}

/// Background task: tick the clock, broadcast to watching screens.
pub async fn run_engine(state: AppState) {
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
    let mut last_broadcast = 0i64;
    loop {
        tick.tick().await;
        let now = db::now_secs();
        let mut changed: Vec<i64> = Vec::new();
        let mut active: Vec<i64> = Vec::new();
        {
            let conn = state.db.lock().unwrap();
            if let Ok(tournaments) = db::list_tournaments(&conn) {
                for t in &tournaments {
                    if t.status == "running" || t.status == "paused" {
                        active.push(t.id);
                        if t.status == "running" {
                            match advance_clock(&conn, t, now) {
                                Ok(true) => changed.push(t.id),
                                Ok(false) => {}
                                Err(e) => eprintln!("clock advance error: {e:#}"),
                            }
                        }
                    }
                }
            }
        }
        for id in &changed {
            state.broadcast(*id);
        }
        // Heartbeat broadcast once a second so screens stay in sync even
        // after sleep/wake or a missed message.
        if now != last_broadcast {
            last_broadcast = now;
            for id in active {
                if !changed.contains(&id) && state.hub.has_subscribers(id) {
                    state.broadcast(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn levels() -> Vec<Level> {
        (1..=5)
            .map(|n| Level {
                level_no: n,
                small_blind: n * 100,
                big_blind: n * 200,
                ante: 0,
                duration_secs: 1200,
                is_break: false,
            })
            .collect()
    }

    #[test]
    fn advance_one_level_no_drift() {
        // Level 1 ends at t=1200; we tick at t=1205. Level 2 should end at
        // 2400 (schedule carried forward), not 1205+1200.
        let (lvl, end) = advance_math(&levels(), 1, 1200, 1205);
        assert_eq!(lvl, 2);
        assert_eq!(end, 2400);
    }

    #[test]
    fn advance_snaps_when_badly_behind() {
        // Server down for an hour: level 1 ended at 1200, now is 4800.
        // We advance one level then snap to now + duration.
        let (lvl, end) = advance_math(&levels(), 1, 1200, 4800);
        assert_eq!(lvl, 2);
        assert_eq!(end, 4800 + 1200);
    }

    #[test]
    fn advance_stays_on_final_level() {
        let (lvl, end) = advance_math(&levels(), 5, 6000, 6010);
        assert_eq!(lvl, 5);
        assert_eq!(end, 7200);
    }

    #[test]
    fn advance_exact_boundary() {
        let (lvl, end) = advance_math(&levels(), 2, 2400, 2400);
        assert_eq!(lvl, 3);
        assert_eq!(end, 3600);
    }

    /// Example structure with 5-min break after L4, 15-min break after L7.
    /// Rows: 1-4 play, 5 break, 6-8 play (L5-L7), 9 break, 10 play (L8).
    fn levels_with_breaks() -> Vec<Level> {
        let play = |n: i64| Level {
            level_no: n,
            small_blind: 100,
            big_blind: 200,
            ante: 0,
            duration_secs: 18 * 60,
            is_break: false,
        };
        let brk = |n: i64, mins: i64| Level {
            level_no: n,
            small_blind: 0,
            big_blind: 0,
            ante: 0,
            duration_secs: mins * 60,
            is_break: true,
        };
        vec![
            play(1),
            play(2),
            play(3),
            play(4),
            brk(5, 5),
            play(6),
            play(7),
            play(8),
            brk(9, 15),
            play(10),
        ]
    }

    #[test]
    fn play_level_numbers_skip_breaks() {
        assert_eq!(
            play_level_numbers(&levels_with_breaks()),
            vec![1, 2, 3, 4, 4, 5, 6, 7, 7, 8]
        );
    }

    #[test]
    fn reentry_window_uses_play_levels() {
        let levels = levels_with_breaks();
        // Through level 7: open during L7 (row 8) and the break after it
        // (row 9), closed once L8 starts (row 10).
        for row in [1, 5, 8, 9] {
            assert!(
                window_open(true, 7, current_play_level(&levels, row)),
                "row {row} should be open"
            );
        }
        assert!(!window_open(true, 7, current_play_level(&levels, 10)));
        // Disabled / unlimited windows.
        assert!(!window_open(false, 7, 1));
        assert!(window_open(true, 0, 99));
    }
}
