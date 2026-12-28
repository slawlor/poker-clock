//! Server-authoritative clock engine and live tournament state.

use crate::db::{self, Level, Tournament};
use crate::limits;
use crate::money;
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::broadcast;

pub type Db = Arc<Mutex<Connection>>;

/// Poison-tolerant lock: a panic in one handler while holding the DB
/// mutex must never brick every later request (and the clock engine).
/// The connection itself is still usable after a handler panic; any
/// open transaction is rolled back when its guard drops during unwind.
pub fn lock_db(db: &Db) -> MutexGuard<'_, Connection> {
    db.lock().unwrap_or_else(|e| e.into_inner())
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// WebSocket ceilings: plenty for a room full of screens, bounded so a
/// misbehaving client cannot exhaust tasks/file descriptors.
pub const MAX_WS_TOTAL: usize = 256;
pub const MAX_WS_PER_IP: usize = 32;
pub const MAX_WS_PER_TOURNAMENT: usize = 64;

#[derive(Default)]
struct HubInner {
    channels: HashMap<i64, broadcast::Sender<String>>,
    revisions: HashMap<i64, u64>,
    per_ip: HashMap<IpAddr, usize>,
    total: usize,
}

/// Per-tournament broadcast channels for WebSocket subscribers (concurrent screens).
#[derive(Default)]
pub struct Hub {
    inner: Mutex<HubInner>,
}

/// RAII slot for one WebSocket connection; dropping it frees the
/// per-IP/total budget and prunes the tournament channel if empty.
pub struct WsGuard {
    hub: Arc<Hub>,
    ip: IpAddr,
    tournament_id: i64,
}

impl Drop for WsGuard {
    fn drop(&mut self) {
        let mut inner = lock(&self.hub.inner);
        inner.total = inner.total.saturating_sub(1);
        if let Some(n) = inner.per_ip.get_mut(&self.ip) {
            *n = n.saturating_sub(1);
            if *n == 0 {
                inner.per_ip.remove(&self.ip);
            }
        }
        prune(&mut inner, self.tournament_id);
    }
}

fn prune(inner: &mut HubInner, tournament_id: i64) {
    if inner
        .channels
        .get(&tournament_id)
        .is_some_and(|tx| tx.receiver_count() == 0)
    {
        inner.channels.remove(&tournament_id);
        inner.revisions.remove(&tournament_id);
    }
}

impl Hub {
    /// Subscribe only if the connection budgets allow it. Callers must
    /// verify the tournament exists first, so probing bogus IDs cannot
    /// leak channels.
    pub fn try_subscribe(
        self: &Arc<Self>,
        tournament_id: i64,
        ip: IpAddr,
    ) -> Option<(broadcast::Receiver<String>, WsGuard)> {
        let mut inner = lock(&self.inner);
        prune(&mut inner, tournament_id);
        let per_tournament = inner
            .channels
            .get(&tournament_id)
            .map(|tx| tx.receiver_count())
            .unwrap_or(0);
        if inner.total >= MAX_WS_TOTAL
            || inner.per_ip.get(&ip).copied().unwrap_or(0) >= MAX_WS_PER_IP
            || per_tournament >= MAX_WS_PER_TOURNAMENT
        {
            return None;
        }
        let tx = inner
            .channels
            .entry(tournament_id)
            .or_insert_with(|| broadcast::channel(64).0);
        let rx = tx.subscribe();
        inner.total += 1;
        *inner.per_ip.entry(ip).or_default() += 1;
        Some((
            rx,
            WsGuard {
                hub: Arc::clone(self),
                ip,
                tournament_id,
            },
        ))
    }

    /// Test subscribe without an IP budget identity.
    #[cfg(test)]
    pub fn subscribe(self: &Arc<Self>, tournament_id: i64) -> broadcast::Receiver<String> {
        let (rx, guard) = self
            .try_subscribe(tournament_id, IpAddr::from([127, 0, 0, 1]))
            .expect("test subscribe within caps");
        std::mem::forget(guard);
        rx
    }

    pub fn publish(&self, tournament_id: i64, msg: String) {
        let mut inner = lock(&self.inner);
        if let Some(tx) = inner.channels.get(&tournament_id) {
            let _ = tx.send(msg);
        }
        prune(&mut inner, tournament_id);
    }

    /// Next monotonic revision for a tournament's broadcasts, so
    /// clients can drop any out-of-order frame.
    pub fn next_revision(&self, tournament_id: i64) -> u64 {
        let mut inner = lock(&self.inner);
        let rev = inner.revisions.entry(tournament_id).or_default();
        *rev += 1;
        *rev
    }

    /// Revision of the most recent broadcast for a tournament (0 if
    /// none yet). A snapshot stamped with this value is at least as
    /// new as every broadcast up to and including that revision, so
    /// clients can drop those frames when they arrive after it.
    pub fn current_revision(&self, tournament_id: i64) -> u64 {
        lock(&self.inner)
            .revisions
            .get(&tournament_id)
            .copied()
            .unwrap_or(0)
    }

    pub fn has_subscribers(&self, tournament_id: i64) -> bool {
        let mut inner = lock(&self.inner);
        prune(&mut inner, tournament_id);
        inner
            .channels
            .get(&tournament_id)
            .is_some_and(|tx| tx.receiver_count() > 0)
    }

    /// Tournaments with at least one watching screen.
    pub fn subscribed_ids(&self) -> Vec<i64> {
        let mut inner = lock(&self.inner);
        let ids: Vec<i64> = inner.channels.keys().copied().collect();
        for id in &ids {
            prune(&mut inner, *id);
        }
        inner.channels.keys().copied().collect()
    }

    #[cfg(test)]
    pub fn channel_count(&self) -> usize {
        lock(&self.inner).channels.len()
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
    #[builder(default = Arc::new(crate::auth::AdminAuth::open()))]
    pub auth: Arc<crate::auth::AdminAuth>,
    /// Public TLS details when HTTPS is enabled (never key material).
    pub tls: Option<crate::tls::TlsInfo>,
    /// Optional feature modules (see modules.rs). A disabled
    /// module's routes 404, the UI hides its surfaces, and
    /// exports omit its data.
    #[builder(default)]
    pub modules: crate::modules::Modules,
    /// Daily update check for the Admin banner ([updates] check).
    #[builder(default = true)]
    pub update_check: bool,
    /// Database file path when file-backed. Import/export open a
    /// second connection to it so bulk work does not hold the global
    /// DB mutex (WAL readers keep running). None = in-memory/tests.
    pub db_path: Option<String>,
    /// Casting state: discovered devices, current target, server
    /// origin for TV URLs (see cast.rs). In-memory only.
    #[builder(default)]
    pub cast: Arc<crate::cast::CastState>,
    /// Global in-flight request budget (see main's request guard).
    #[builder(default = Arc::new(tokio::sync::Semaphore::new(128)))]
    pub request_semaphore: Arc<tokio::sync::Semaphore>,
}

impl AppState {
    pub fn lock_db(&self) -> MutexGuard<'_, Connection> {
        lock_db(&self.db)
    }

    /// Recompute a tournament's state and push it to all watching
    /// screens. Publishing happens while still holding the DB lock
    /// (publish never blocks), so two concurrent mutations cannot
    /// deliver a stale state last; the revision stamp lets clients
    /// drop out-of-order frames as a second line of defence.
    pub fn broadcast(&self, tournament_id: i64) {
        if !self.hub.has_subscribers(tournament_id) {
            return;
        }
        let conn = self.lock_db();
        if let Ok(Some(mut state)) = tournament_state(&conn, tournament_id) {
            state["revision"] = json!(self.hub.next_revision(tournament_id));
            self.hub.publish(tournament_id, state.to_string());
        }
    }

    /// Full state snapshot for a newly connected (or lagged)
    /// WebSocket client, stamped with the hub's current revision.
    ///
    /// The stamp is what makes the subscribe-then-snapshot order
    /// safe: a broadcast queued before the snapshot was read carries
    /// a revision <= the stamp (broadcasts compute, stamp and
    /// publish while holding the DB lock, exactly like this
    /// snapshot computes and reads the revision, so the two are
    /// serialized), and a mutation that committed before the
    /// snapshot but broadcasts after it gets the next revision.
    /// Clients therefore drop every frame with
    /// `revision <= last_seen` and can never regress to a queued
    /// older state. Without the stamp the initial frame left
    /// `last_seen` at 0 and a queued older broadcast was accepted
    /// over the newer snapshot, indefinitely on a paused clock.
    pub fn snapshot(&self, tournament_id: i64) -> Option<Value> {
        let conn = self.lock_db();
        let mut state = tournament_state(&conn, tournament_id).ok().flatten()?;
        state["revision"] = json!(self.hub.current_revision(tournament_id));
        Some(state)
    }

    /// Broadcast to every tournament with watching screens (player,
    /// profile, season and branding edits can affect any of them).
    pub fn broadcast_watched(&self) {
        for id in self.hub.subscribed_ids() {
            self.broadcast(id);
        }
    }

    /// Tell watching screens a tournament is gone, instead of leaving
    /// its last frame up forever.
    pub fn broadcast_gone(&self, tournament_id: i64) {
        let msg = json!({
            "error": "tournament deleted",
            "deleted": true,
            "id": tournament_id,
            "revision": self.hub.next_revision(tournament_id),
        });
        self.hub.publish(tournament_id, msg.to_string());
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct BlindLevel<'a> {
    #[serde(flatten)]
    pub level: &'a Level,
    pub play_level_no: i64,
}

fn live_level(level: &Level, play_level_no: i64) -> BlindLevel<'_> {
    // Breaks carry the number of the preceding play level.
    BlindLevel {
        level,
        play_level_no,
    }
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
    /// Total bounty head value given up by surrender-and-re-entries.
    pub surrendered_bounty_cents: i64,
    pub total_chips: i64,
    pub players_remaining: i64,
    pub unique_players: i64,
}

pub fn aggregates(conn: &Connection, tournament_id: i64) -> Result<Aggregates> {
    // Per-row clamps: caps at the input boundaries keep sums far from
    // overflow, and a legacy/hand-edited corrupt row degrades to the
    // cap instead of making SUM raise "integer overflow" on every
    // list/state/dashboard endpoint.
    let mut stmt = conn.prepare(&format!(
        "SELECT kind, COUNT(*), \
                COALESCE(SUM(MIN(MAX(amount_cents,0),{amt})),0), \
                COALESCE(SUM(MIN(MAX(chips,-{chips}),{chips})),0), \
                COALESCE(SUM(MIN(MAX(surrendered_bounty_cents,0),{amt}*1000)),0) \
         FROM entries WHERE tournament_id = ?1 GROUP BY kind",
        amt = limits::MAX_AMOUNT_CENTS,
        chips = limits::MAX_CHIPS,
    ))?;
    let rows = stmt.query_map(params![tournament_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, i64>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
        ))
    })?;
    let mut agg = Aggregates {
        buyins: 0,
        reentries: 0,
        surrenders: 0,
        rebuys: 0,
        addons: 0,
        total_amount_cents: 0,
        surrendered_bounty_cents: 0,
        total_chips: 0,
        players_remaining: 0,
        unique_players: 0,
    };
    for row in rows {
        let (kind, count, amount, chips, surrendered_bounty) = row?;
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
        if kind == "surrender" {
            agg.surrendered_bounty_cents = agg
                .surrendered_bounty_cents
                .saturating_add(surrendered_bounty);
        }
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

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct Payout {
    pub place: usize,
    pub amount_cents: i64,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct MysteryDraw {
    pub player_id: i64,
    pub amount_cents: i64,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct MysteryPool {
    pub remaining: BTreeMap<i64, i64>,
    pub last: Option<MysteryDraw>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct ClockState<'a> {
    pub id: i64,
    pub name: &'a str,
    pub options: &'a db::Options,
    pub arrival_revision: i64,
    pub game: &'a str,
    pub rotation: Option<crate::api::nights::Rotation>,
    pub status: &'a str,
    pub scheduled_at: &'a str,
    pub season_id: Option<i64>,
    pub server_now: i64,
    pub current_level: Option<BlindLevel<'a>>,
    pub next_level: Option<BlindLevel<'a>>,
    pub next_play_level: Option<BlindLevel<'a>>,
    pub current_play_level: i64,
    pub hand_for_hand: bool,
    pub clock_notice: Option<&'a str>,
    pub branding_updated_at: i64,
    pub h4h_hands: i64,
    pub seconds_remaining: i64,
    pub level_ends_at: Option<i64>,
    pub players_remaining: i64,
    pub unique_players: i64,
    pub total_entries: i64,
    pub buyins: i64,
    pub reentries: i64,
    pub surrenders: i64,
    pub surrendered_bounty_cents: i64,
    pub rebuys: i64,
    pub addons: i64,
    pub prize_pool_cents: i64,
    pub mystery: Option<MysteryPool>,
    pub bounty_pool_cents: i64,
    pub bounty_cents: i64,
    pub promo_pool_cents: i64,
    pub promo_cents: i64,
    pub house_fee_pool_cents: i64,
    pub house_fee_cents: i64,
    pub event_credit_pool_cents: i64,
    pub event_credit_cents: i64,
    pub buyin_cents: i64,
    pub starting_stack: i64,
    pub total_chips: i64,
    pub average_stack: i64,
    pub counted_chips: i64,
    pub counted_players: i64,
    pub payouts: Vec<Payout>,
    pub places_paid: usize,
    pub registration_open: bool,
    pub registration_until_level: i64,
    pub rebuy_open: bool,
    pub reentry_open: bool,
    pub reentry_enabled: bool,
    pub addon_enabled: bool,
    pub levels: Vec<BlindLevel<'a>>,
    pub players: Vec<Participant>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub revision: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(test, ts(optional))]
    pub undo_token: Option<String>,
}

pub fn state_for(conn: &Connection, t: &Tournament) -> Result<Value> {
    let levels = db::tournament_levels(conn, t.id)?;
    let agg = aggregates(conn, t.id)?;
    let now = db::now_secs();

    // Project an expired running clock to where it should be, so
    // displays and rebuy/re-entry windows are never stale between
    // engine ticks (or while the engine is stalled). The engine (and
    // clock/entry handlers) persist the same projection.
    let (effective_level, effective_ends) = match (t.status.as_str(), t.level_ends_at) {
        ("running", Some(ends)) if now >= ends => {
            let (level, end) = advance_math(&levels, t.current_level, ends, now);
            (level, Some(end))
        }
        _ => (t.current_level, t.level_ends_at),
    };
    let current = levels
        .iter()
        .find(|l| l.level_no == effective_level)
        .or_else(|| levels.last());
    let next = levels.iter().find(|l| l.level_no == effective_level + 1);
    // Next non-break level, for "blinds after the break" display.
    let next_play = levels
        .iter()
        .find(|l| l.level_no > effective_level && !l.is_break);

    let seconds_remaining: i64 = match t.status.as_str() {
        "running" => effective_ends.map(|e| (e - now).max(0)).unwrap_or(0),
        "paused" => t
            .paused_remaining_secs
            .unwrap_or(0)
            .clamp(0, limits::MAX_LEVEL_DURATION_SECS),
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
    let play_level = current_play_level(&levels, effective_level);

    let pools = money::pools(
        agg.total_amount_cents,
        agg.entries(),
        money::Slices::of(&t.settings),
        agg.surrendered_bounty_cents,
        t.settings.options.surrender_bounty,
    );
    let (prize_pool, bounty_pool, promo_pool) = (pools.prize, pools.bounty, pools.promo);
    let players = player_rows(conn, t.id)?;
    // A deal can change both the number of paid places and their amounts.
    let payouts: Vec<Payout> = if t.status == "finished" {
        let mut paid = players
            .iter()
            .filter(|p| p.payout_cents > 0)
            .filter_map(|p| {
                Some(Payout {
                    place: usize::try_from(p.finish_position?).ok()?,
                    amount_cents: p.payout_cents,
                })
            })
            .collect::<Vec<_>>();
        paid.sort_by_key(|p| p.place);
        paid
    } else {
        let percents = money::payout_percents(
            &t.settings.payout_structure,
            agg.entries(),
            agg.unique_players,
        );
        let payout_amounts = money::compute_payouts(prize_pool, &percents);
        payout_amounts
            .iter()
            .enumerate()
            .map(|(i, amt)| Payout {
                place: i + 1,
                amount_cents: *amt,
            })
            .collect()
    };

    let average_stack = if agg.players_remaining > 0 {
        agg.total_chips / agg.players_remaining
    } else {
        0
    };

    // Recorded chip counts (0 = not recorded) for deal making.
    let counted: Vec<i64> = players
        .iter()
        .filter(|p| p.alive && p.chip_count > 0)
        .map(|p| p.chip_count)
        .collect();
    let counted_chips: i64 = counted.iter().fold(0i64, |acc, c| acc.saturating_add(*c));
    let counted_players = counted.len() as i64;
    let mystery = if t.settings.options.mystery {
        let draws = mystery_draws(conn, t.id)?;
        let mut remaining =
            remaining_prizes(t, agg.entries(), &draws).map_err(anyhow::Error::msg)?;
        if t.status == "finished" {
            remaining.clear();
        }
        Some(MysteryPool {
            remaining,
            last: draws.last().map(|&(player_id, amount_cents)| MysteryDraw {
                player_id,
                amount_cents,
            }),
        })
    } else {
        None
    };

    Ok(serde_json::to_value(ClockState {
        id: t.id,
        name: &t.name,
        options: &t.settings.options,
        arrival_revision: conn.query_row(
            "SELECT arrival_revision FROM tournaments WHERE id=?1",
            [t.id],
            |r| r.get::<_, i64>(0),
        )?,
        game: &t.settings.game,
        rotation: crate::api::nights::for_clock(conn, t.id, play_level, now)?,
        status: &t.status,
        scheduled_at: &t.scheduled_at,
        season_id: t.season_id,
        server_now: now,
        current_level: current.map(|l| live_level(l, play_no_of(l))),
        next_level: next.map(|l| live_level(l, play_no_of(l))),
        next_play_level: next_play.map(|l| live_level(l, play_no_of(l))),
        current_play_level: play_level,
        hand_for_hand: t.hand_for_hand != 0,
        clock_notice: (!t.clock_notice.is_empty()).then_some(t.clock_notice.as_str()),
        branding_updated_at: conn.query_row(
            "SELECT COALESCE(MAX(updated_at),0) FROM branding",
            [],
            |r| r.get::<_, i64>(0),
        )?,
        h4h_hands: t.h4h_hands,
        seconds_remaining,
        level_ends_at: effective_ends,
        players_remaining: agg.players_remaining,
        unique_players: agg.unique_players,
        total_entries: agg.entries(),
        buyins: agg.buyins,
        reentries: agg.reentries,
        surrenders: agg.surrenders,
        surrendered_bounty_cents: agg.surrendered_bounty_cents,
        rebuys: agg.rebuys,
        addons: agg.addons,
        prize_pool_cents: prize_pool,
        mystery,
        bounty_pool_cents: bounty_pool,
        bounty_cents: t.settings.bounty_cents,
        promo_pool_cents: promo_pool,
        promo_cents: t.settings.promo_cents,
        house_fee_pool_cents: pools.house,
        house_fee_cents: t.settings.house_fee_cents,
        event_credit_pool_cents: pools.event_credit,
        event_credit_cents: t.settings.event_credit_cents,
        buyin_cents: t.settings.buyin_cents,
        starting_stack: t.settings.starting_stack,
        total_chips: agg.total_chips,
        average_stack,
        counted_chips,
        counted_players,
        places_paid: payouts.len(),
        payouts,
        registration_open: registration_open(t, play_level),
        registration_until_level: t.settings.registration_until_level,
        rebuy_open: window_open(
            t.settings.rebuy_enabled,
            t.settings.rebuy_until_level,
            play_level,
        ),
        reentry_open: window_open(
            t.settings.reentry_enabled,
            t.settings.reentry_until_level,
            play_level,
        ),
        reentry_enabled: t.settings.reentry_enabled,
        addon_enabled: t.settings.addon_enabled,
        levels: levels
            .iter()
            .zip(&play_nos)
            .map(|(l, n)| live_level(l, *n))
            .collect::<Vec<_>>(),
        players,
        revision: None,
        undo_token: None,
    })?)
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(serde::Serialize)]
pub(crate) struct Participant {
    pub player_id: i64,
    pub name: String,
    pub nickname: String,
    pub alive: bool,
    pub finish_position: Option<i64>,
    pub payout_cents: i64,
    pub bounty_cents: i64,
    pub points: f64,
    pub eliminated_by_player_id: Option<i64>,
    pub seat: i64,
    pub head_cents: i64,
    pub chip_count: i64,
    pub entries: i64,
    pub spent_cents: i64,
    pub reentries: i64,
    pub rebuys: i64,
    pub addons: i64,
    pub surrenders: i64,
    pub bounties_won: i64,
    /// Event credit accrued by this player in this tournament.
    pub event_credit_cents: i64,
}

/// Per-player rows for a tournament: alive, entries, spent, bounties, result.
/// One query (was 3 per player) — this runs under the global DB lock
/// for every state/dashboard/broadcast computation.
pub fn player_rows(conn: &Connection, tournament_id: i64) -> Result<Vec<Participant>> {
    let sql = format!(
        "SELECT r.player_id, p.name, p.nickname, r.alive, r.finish_position, \
                r.payout_cents, r.bounty_cents, r.points, r.eliminated_by_player_id, \
                r.seat, r.head_cents, r.chip_count, \
                COALESCE(e.entries_count,0), COALESCE(e.spent,0), \
                COALESCE(e.reentries,0), COALESCE(e.rebuys,0), \
                COALESCE(e.addons,0), COALESCE(e.surrenders,0), \
                COALESCE(b.won_count,0), COALESCE(b.won_cents,0), COALESCE(e.event_credit,0) \
         FROM results r JOIN players p ON p.id = r.player_id \
         LEFT JOIN ( \
            SELECT player_id, COUNT(*) AS entries_count, \
                   SUM(MIN(MAX(amount_cents,0),{amt})) AS spent, \
                   SUM(kind='reentry') AS reentries, SUM(kind='rebuy') AS rebuys, \
                   SUM(kind='addon') AS addons, SUM(kind='surrender') AS surrenders, \
                   SUM(MIN(MAX(event_credit_cents,0),{amt})) AS event_credit \
            FROM entries WHERE tournament_id = ?1 GROUP BY player_id \
         ) e ON e.player_id = r.player_id \
         LEFT JOIN ( \
            SELECT hunter_player_id, COUNT(*) AS won_count, \
                   SUM(MIN(MAX(amount_cents,0),{amt})) AS won_cents \
            FROM bounty_events WHERE tournament_id = ?1 GROUP BY hunter_player_id \
         ) b ON b.hunter_player_id = r.player_id \
         WHERE r.tournament_id = ?1 \
         ORDER BY r.alive DESC, r.finish_position ASC, p.name",
        amt = limits::MAX_AMOUNT_CENTS,
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params![tournament_id], |r| {
        let bounty_won: i64 = r.get(6)?;
        // Legacy infinite points would serialize as null; show 0.
        let points: f64 = r.get(7)?;
        let points = if points.is_finite() { points } else { 0.0 };
        let bounties_live_cents: i64 = r.get(19)?;
        Ok(Participant {
            player_id: r.get::<_, i64>(0)?,
            name: r.get::<_, String>(1)?,
            nickname: r.get::<_, String>(2)?,
            alive: r.get::<_, i64>(3)? != 0,
            finish_position: r.get::<_, Option<i64>>(4)?,
            payout_cents: r.get::<_, i64>(5)?,
            bounty_cents: bounty_won.max(bounties_live_cents),
            points,
            eliminated_by_player_id: r.get::<_, Option<i64>>(8)?,
            seat: r.get::<_, i64>(9)?,
            head_cents: r.get::<_, i64>(10)?,
            chip_count: r.get::<_, i64>(11)?,
            entries: r.get::<_, i64>(12)?,
            spent_cents: r.get::<_, i64>(13)?,
            reentries: r.get::<_, i64>(14)?,
            rebuys: r.get::<_, i64>(15)?,
            addons: r.get::<_, i64>(16)?,
            surrenders: r.get::<_, i64>(17)?,
            bounties_won: r.get::<_, i64>(18)?,
            event_credit_cents: r.get::<_, i64>(20)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Advance a running tournament past any expired levels. Returns true if the
/// clock changed. Pure-ish: operates on the DB row; unit-tested via advance_math.
///
/// Downtime semantics (house rule, kept from the original design): if
/// the clock is more than one level behind — server down, host asleep,
/// wall-clock jump — it advances exactly one level and re-arms a full
/// duration there, rather than skipping blinds/breaks the room never
/// played. That used to happen silently; now it records a
/// `clock_notice` (surfaced in state and the admin UI, cleared by any
/// manual clock action) and logs it, so the admin can adjust.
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
    // A trailing break has no next blinds. End the schedule without
    // restarting the break or settling an unfinished tournament.
    if terminal_break(&levels, t.current_level) {
        conn.execute("UPDATE tournaments SET status='paused', paused_remaining_secs=0,
            level_ends_at=NULL, clock_notice='Final break ended. Select a play level to continue or finalize the tournament.' WHERE id=?1",[t.id])?;
        return Ok(true);
    }
    let (new_level, new_ends) = advance_math(&levels, t.current_level, ends_at, now);
    // Behind by more than the level we just advanced into means the
    // snap path was taken (or the final level re-armed after a long
    // absence): surface it instead of silently lagging the schedule.
    let behind_secs = now.saturating_sub(ends_at);
    let snapped = {
        let next_duration = levels
            .iter()
            .find(|l| l.level_no == new_level)
            .map(|l| l.duration_secs)
            .unwrap_or(1200)
            .clamp(1, limits::MAX_LEVEL_DURATION_SECS);
        behind_secs >= next_duration
    };
    if snapped {
        let notice = format!(
            "Clock was behind by {} min (server down or asleep); resumed at level row {} \
             with a full level. Adjust the clock if that is not what you want.",
            behind_secs / 60,
            new_level
        );
        tracing::info!(tournament = t.id, "{notice}");
        conn.execute(
            "UPDATE tournaments SET current_level = ?1, level_ends_at = ?2, \
             clock_notice = ?3 WHERE id = ?4",
            params![new_level, new_ends, notice, t.id],
        )?;
    } else {
        conn.execute(
            "UPDATE tournaments SET current_level = ?1, level_ends_at = ?2 WHERE id = ?3",
            params![new_level, new_ends, t.id],
        )?;
    }
    Ok(true)
}

fn terminal_break(levels: &[Level], level: i64) -> bool {
    levels
        .last()
        .is_some_and(|row| row.level_no == level && row.is_break)
}

/// Given the level structure and an expired level end, compute where the
/// clock should be now. Carries the schedule forward level by level (no
/// drift), but if we're more than one level behind (server was down), snap
/// to now + current level duration (see advance_clock for the notice).
/// On the final level, the clock keeps running and re-arms for another
/// duration at the same blinds.
pub fn advance_math(levels: &[Level], current_level: i64, ends_at: i64, now: i64) -> (i64, i64) {
    let max_level = levels
        .iter()
        .map(|l| l.level_no)
        .max()
        .unwrap_or(current_level);
    if terminal_break(levels, current_level) {
        return (current_level, ends_at);
    }
    let duration_of = |lvl: i64| -> i64 {
        levels
            .iter()
            .find(|l| l.level_no == lvl)
            .map(|l| l.duration_secs)
            .unwrap_or(1200)
            .clamp(1, limits::MAX_LEVEL_DURATION_SECS)
    };

    let mut level = current_level;
    let mut end = ends_at;
    let mut steps = 0;
    while now >= end {
        steps += 1;
        if steps > 1 {
            // Badly behind: snap to a fresh duration at the level we reached.
            return (level, now.saturating_add(duration_of(level)));
        }
        if level < max_level {
            level = level.saturating_add(1);
        }
        end = end.saturating_add(duration_of(level));
    }
    (level, end)
}

/// Background task: tick the clock, broadcast to watching screens.
///
/// With the tournaments module off the engine does not run at
/// all: a clock that was running when the deployment switched
/// to cash-only stays exactly where it was (level, end time,
/// status) instead of advancing unseen behind 404s, and
/// re-enabling tournaments resumes from that stored state —
/// the usual behind-schedule snap/notice then applies, exactly
/// as after server downtime.
pub async fn run_engine(state: AppState) {
    if !state.modules.tournaments {
        tracing::info!(
            "tournaments module off: clock engine idle, running clocks are not advanced"
        );
        return;
    }
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
    // After a host suspend, do not replay every missed 250 ms tick
    // (tokio's default Burst) into a DB-lock/CPU storm on wake.
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_broadcast = 0i64;
    loop {
        tick.tick().await;
        let now = db::now_secs();
        let mut changed: Vec<i64> = Vec::new();
        let mut active: Vec<i64> = Vec::new();
        {
            let conn = state.lock_db();
            // Live tournaments only: finished history must not tax
            // every 250 ms tick.
            if let Ok(tournaments) = db::list_live_tournaments(&conn) {
                for t in &tournaments {
                    active.push(t.id);
                    if t.status == "running" {
                        match advance_clock(&conn, t, now) {
                            Ok(true) => changed.push(t.id),
                            Ok(false) => {}
                            Err(e) => tracing::error!("clock advance error: {e:#}"),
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
    fn poisoned_db_mutex_does_not_brick_locking_or_broadcast() {
        // Regression (C1): a panic under the lock used to poison the
        // mutex and every later lock().unwrap() panicked too.
        let state = AppState::builder()
            .db(db::open(":memory:").unwrap())
            .build();
        let db = state.db.clone();
        let _ = std::thread::spawn(move || {
            let _guard = db.lock().unwrap();
            panic!("simulated handler panic under the DB lock");
        })
        .join();
        assert!(state.db.is_poisoned());
        let count: i64 = state
            .lock_db()
            .query_row("SELECT COUNT(*) FROM tournaments", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
        state.broadcast(1);
    }

    #[test]
    fn hub_caps_and_prunes_channels() {
        let hub = Arc::new(Hub::default());
        let ip = IpAddr::from([10, 0, 0, 9]);
        let mut held = Vec::new();
        for _ in 0..MAX_WS_PER_IP {
            held.push(hub.try_subscribe(7, ip).unwrap());
        }
        assert!(hub.try_subscribe(7, ip).is_none());
        assert!(hub.has_subscribers(7));
        drop(held);
        hub.publish(7, "x".into());
        assert_eq!(hub.channel_count(), 0);
        assert!(!hub.has_subscribers(7));
    }

    #[tokio::test]
    async fn engine_does_not_advance_clocks_with_tournaments_off() {
        // Regression (Dec 21 audit M13): restarting cash-only
        // while a tournament was running kept advancing its
        // levels behind the module's 404s.
        let state = AppState::builder()
            .db(db::open(":memory:").unwrap())
            .modules(crate::modules::Modules {
                tournaments: false,
                ..crate::modules::Modules::default()
            })
            .build();
        {
            let conn = state.lock_db();
            conn.execute_batch(
                "INSERT INTO tournaments (name,status,current_level,level_ends_at,created_at)
                VALUES ('T','running',1,1200,0);
                INSERT INTO tournament_levels(tournament_id,level_no,big_blind,duration_secs,is_break)
                VALUES (1,1,100,600,0),(1,2,200,600,0);",
            )
            .unwrap();
        }
        // The engine returns immediately instead of ticking.
        tokio::time::timeout(std::time::Duration::from_secs(2), run_engine(state.clone()))
            .await
            .expect("engine idles with tournaments off");
        let t = db::get_tournament(&state.lock_db(), 1).unwrap().unwrap();
        assert_eq!(t.status, "running");
        assert_eq!(t.current_level, 1);
        assert_eq!(t.level_ends_at, Some(1200));
    }

    #[test]
    fn final_break_pauses_once_at_zero() {
        let conn = db::open(":memory:").unwrap();
        conn.execute_batch(
            "INSERT INTO tournaments (name,status,current_level,level_ends_at,created_at)
            VALUES ('T','running',2,1200,0);
            INSERT INTO tournament_levels(tournament_id,level_no,big_blind,duration_secs,is_break)
            VALUES (1,1,100,600,0),(1,2,0,600,1);",
        )
        .unwrap();
        let read = || db::get_tournament(&conn, 1).unwrap().unwrap();
        assert!(advance_clock(&conn, &read(), 1200).unwrap());
        let paused = read();
        assert_eq!(paused.status, "paused");
        assert_eq!(paused.paused_remaining_secs, Some(0));
        assert!(paused.level_ends_at.is_none());
        assert!(paused.clock_notice.contains("Final break"));
        assert!(!advance_clock(&conn, &paused, 1800).unwrap());
    }

    #[test]
    fn downtime_snap_sets_clock_notice_normal_advance_does_not() {
        let conn = db::open(":memory:").unwrap();
        conn.execute(
            "INSERT INTO tournaments (name, status, current_level, level_ends_at, created_at) \
             VALUES ('T','running',1,1200,0)",
            [],
        )
        .unwrap();
        let id = conn.last_insert_rowid();
        for n in 1..=5 {
            conn.execute(
                "INSERT INTO tournament_levels \
                 (tournament_id, level_no, small_blind, big_blind, ante, duration_secs, is_break) \
                 VALUES (?1,?2,100,200,0,1200,0)",
                params![id, n],
            )
            .unwrap();
        }
        let t = db::get_tournament(&conn, id).unwrap().unwrap();
        assert!(advance_clock(&conn, &t, 1205).unwrap());
        let t = db::get_tournament(&conn, id).unwrap().unwrap();
        assert_eq!((t.current_level, t.level_ends_at), (2, Some(2400)));
        assert!(t.clock_notice.is_empty());
        assert!(advance_clock(&conn, &t, 2400 + 3600).unwrap());
        let t = db::get_tournament(&conn, id).unwrap().unwrap();
        assert_eq!((t.current_level, t.level_ends_at), (3, Some(6000 + 1200)));
        assert!(
            t.clock_notice.contains("behind by 60 min"),
            "{}",
            t.clock_notice
        );
        conn.execute(
            "UPDATE tournaments SET current_level=5, level_ends_at=10000, clock_notice='' \
             WHERE id=?1",
            [id],
        )
        .unwrap();
        let t = db::get_tournament(&conn, id).unwrap().unwrap();
        assert!(advance_clock(&conn, &t, 10000 + 7200).unwrap());
        let t = db::get_tournament(&conn, id).unwrap().unwrap();
        assert_eq!(t.current_level, 5);
        assert!(!t.clock_notice.is_empty());
    }

    #[test]
    fn aggregates_clamp_corrupt_rows_instead_of_overflowing() {
        // Regression (C4, legacy data): two near-i64::MAX rows used
        // to make SUM raise integer overflow on every endpoint.
        let conn = db::open(":memory:").unwrap();
        conn.execute(
            "INSERT INTO tournaments (name, created_at) VALUES ('T',0)",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO players (name, created_at) VALUES ('A',0)", [])
            .unwrap();
        for _ in 0..2 {
            conn.execute(
                "INSERT INTO entries (tournament_id, player_id, kind, amount_cents, chips, created_at) \
                 VALUES (1,1,'buyin',?1,?2,0)",
                params![i64::MAX, 9_000_000_000_000_000_000i64],
            )
            .unwrap();
        }
        let agg = aggregates(&conn, 1).unwrap();
        assert_eq!(agg.total_amount_cents, 2 * limits::MAX_AMOUNT_CENTS);
        assert_eq!(agg.total_chips, 2 * limits::MAX_CHIPS);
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

    #[test]
    fn snapshot_revision_covers_queued_broadcasts() {
        // Regression (M6): the initial WebSocket snapshot carried no
        // revision, so a broadcast queued before the snapshot was
        // read was accepted over the newer snapshot and could leave
        // a paused clock showing stale state indefinitely.
        let state = AppState::builder()
            .db(db::open(":memory:").unwrap())
            .build();
        let id = {
            let conn = state.lock_db();
            conn.execute(
                "INSERT INTO tournaments (name, created_at) VALUES ('T',0)",
                [],
            )
            .unwrap();
            conn.last_insert_rowid()
        };
        // Before any broadcast the stamp is 0 (clients start at -1).
        assert_eq!(state.snapshot(id).unwrap()["revision"], 0);
        let mut rx = state.hub.subscribe(id);
        // Two mutations broadcast while the new client is connecting;
        // both frames sit queued in its channel.
        state.broadcast(id);
        state
            .lock_db()
            .execute("UPDATE tournaments SET name='Renamed' WHERE id=?1", [id])
            .unwrap();
        state.broadcast(id);
        // The snapshot reflects the second mutation and is stamped
        // with its revision, so both queued frames are droppable
        // (revision <= stamp) and the next broadcast is not.
        let snapshot = state.snapshot(id).unwrap();
        assert_eq!(snapshot["name"], "Renamed");
        assert_eq!(snapshot["revision"], 2);
        for _ in 0..2 {
            let queued: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
            assert!(
                queued["revision"].as_u64().unwrap() <= snapshot["revision"].as_u64().unwrap(),
                "queued frame {queued} would regress the snapshot"
            );
        }
        state.broadcast(id);
        let next: Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(next["revision"], 3);
        // Unknown tournament: no snapshot (error frame path).
        assert!(state.snapshot(999_999).is_none());
    }
}
