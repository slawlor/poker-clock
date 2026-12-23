//! A promotion has its own cash balance. Only completed payment records move
//! cash out. The journal is also the portable restore format.
use super::*;
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoRules {
    name: String,
    kind: String,
    rules: String,
    prize_cents: i64,
    reserve_cents: i64,
    first_end: i64,
    interval_minutes: i64,
    split_ties: bool,
    minimum_rank: u8,
    loser_percent: u8,
    winner_percent: u8,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoEntrant {
    player: i64,
    tickets: i64,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoSlice {
    fund: i64,
    cents: i64,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PromoAction {
    Create {
        rules: PromoRules,
    },
    Rollover {
        fund: i64,
        destination: i64,
        cents: i64,
    },
    Contribute {
        fund: i64,
        cents: i64,
        note: String,
    },
    Allocate {
        tournament_id: i64,
        entries: i64,
        slices: Vec<PromoSlice>,
    },
    Claim {
        fund: i64,
        player: i64,
        cards: String,
        table: u16,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        round: Option<i64>,
    },
    Award {
        fund: i64,
        round: i64,
        cents: i64,
        players: Vec<i64>,
        note: String,
        // Journal ref of the recorded draw this award pays, when the
        // recipient was drawn. Absent in journals written before draws
        // were recorded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        draw: Option<i64>,
    },
    /// A weighted draw. The server picks `winner` when the draw is
    /// posted and records entrants, tickets and winner in the journal,
    /// so every draw (including redraws) is auditable. A winner sent
    /// by the client is ignored; restored journals must carry one.
    Draw {
        fund: i64,
        entrants: Vec<PromoEntrant>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(test, ts(optional))]
        winner: Option<i64>,
    },
    Pay {
        award: i64,
        player: i64,
    },
    Reverse {
        event: i64,
        reason: String,
    },
    Publish {
        fund: i64,
        visible: bool,
    },
    Archive {
        fund: i64,
    },
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoEvent {
    at: i64,
    change: PromoAction,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoClaim {
    event: i64,
    round: i64,
    player: i64,
    cards: String,
    table: u16,
    score: Vec<u8>,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoShare {
    player: i64,
    cents: i64,
    payment: Option<i64>,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoAward {
    event: i64,
    round: i64,
    note: String,
    shares: Vec<PromoShare>,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoFund {
    id: i64,
    rules: PromoRules,
    available: i64,
    visible: bool,
    archived: bool,
    claims: Vec<PromoClaim>,
    awards: Vec<PromoAward>,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub struct PromoTournament {
    name: String,
    created_at: i64,
    game: String,
    buyin_cents: i64,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoBackup {
    version: u8,
    players: BTreeMap<i64, String>,
    #[serde(default)]
    tournaments: BTreeMap<i64, PromoTournament>,
    events: Vec<PromoEvent>,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoBook {
    funds: Vec<PromoFund>,
    events: Vec<PromoEvent>,
    reversed: Vec<i64>,
}

const KINDS: &[&str] = &[
    "high_hand",
    "bad_beat",
    "progressive",
    "royal_flush",
    "splash_pot",
    "hot_seat",
    "attendance",
    "target",
    "finale",
    "custom",
];
const MAX: i64 = limits::MAX_AMOUNT_CENTS;

fn check(valid: bool, msg: &str) -> Result<(), ApiError> {
    if valid {
        Ok(())
    } else {
        Err(bad(msg))
    }
}

// Compare only the best five cards supplied by the host. Eligibility under
// the game's hole-card and showdown rules is confirmed at the table.
fn score(cards: &str) -> Result<Vec<u8>, ApiError> {
    let mut used = HashSet::new();
    let mut suits = HashSet::new();
    let mut counts = BTreeMap::<u8, u8>::new();
    for card in cards.split_whitespace() {
        let bytes = card.as_bytes();
        check(
            bytes.len() == 2 && b"CDHS".contains(&bytes[1]) && used.insert(card),
            "Enter five distinct cards like AS KH QC JD TS",
        )?;
        let rank = b"23456789TJQKA"
            .iter()
            .position(|&b| b == bytes[0])
            .ok_or_else(|| bad("Use 2–9, T, J, Q, K or A"))? as u8
            + 2;
        *counts.entry(rank).or_default() += 1;
        suits.insert(bytes[1]);
    }
    check(used.len() == 5, "Five cards required")?;
    let mut groups: Vec<_> = counts.into_iter().map(|(r, c)| (c, r)).collect();
    groups.sort_unstable_by(|a, b| b.cmp(a));
    let mut ranks: Vec<_> = groups.iter().map(|g| g.1).collect();
    if ranks == [14, 5, 4, 3, 2] {
        ranks = vec![5, 4, 3, 2, 1];
    }
    let straight = ranks.len() == 5 && ranks[0] - ranks[4] == 4;
    let flush = suits.len() == 1;
    let category = match (straight, flush, groups[0].0, groups[1].0) {
        (true, true, _, _) => 8,
        (_, _, 4, _) => 7,
        (_, _, 3, 2) => 6,
        (_, true, _, _) => 5,
        (true, _, _, _) => 4,
        (_, _, 3, _) => 3,
        (_, _, 2, 2) => 2,
        (_, _, 2, _) => 1,
        _ => 0,
    };
    ranks.insert(0, category);
    Ok(ranks)
}

fn check_entrants(entrants: &[PromoEntrant]) -> Result<i64, ApiError> {
    check(
        !entrants.is_empty()
            && entrants.len() <= 500
            && entrants
                .iter()
                .all(|e| (1..=1_000_000).contains(&e.tickets))
            && entrants
                .iter()
                .map(|e| e.player)
                .collect::<HashSet<_>>()
                .len()
                == entrants.len(),
        "Add distinct entrants with 1 to 1,000,000 tickets each",
    )?;
    Ok(entrants.iter().map(|e| e.tickets).sum())
}

/// The entrant holding ticket `ticket` (0-based) in entrant order.
fn ticket_holder(entrants: &[PromoEntrant], mut ticket: i64) -> i64 {
    entrants
        .iter()
        .find(|e| {
            ticket -= e.tickets;
            ticket < 0
        })
        .map(|e| e.player)
        .unwrap_or_default()
}

impl PromoFund {
    fn period(&self, now: i64) -> i64 {
        let end = self.rules.first_end;
        if end == 0 || now < end {
            0
        } else {
            1 + (now - end) / (60 * self.rules.interval_minutes)
        }
    }
    fn leaders(&self, round: i64) -> Vec<&PromoClaim> {
        let mut leaders: Vec<&PromoClaim> = vec![];
        for claim in self.claims.iter().filter(|c| c.round == round) {
            if leaders.first().is_some_and(|top| top.score > claim.score) {
                continue;
            }
            if leaders.first().is_some_and(|top| top.score < claim.score) {
                leaders.clear()
            }
            if leaders.is_empty()
                || self.rules.split_ties && !leaders.iter().any(|c| c.player == claim.player)
            {
                leaders.push(claim);
            }
        }
        leaders
    }
    fn add(&mut self, cents: i64) -> Result<(), ApiError> {
        let next = self
            .available
            .checked_add(cents)
            .ok_or_else(|| bad("Balance overflow"))?;
        check(
            (0..=MAX).contains(&next),
            "Insufficient available funds or balance limit exceeded",
        )?;
        self.available = next;
        Ok(())
    }
    fn award(
        &mut self,
        mut award: PromoAward,
        amount: i64,
        players: &[i64],
        now: i64,
    ) -> Result<(), ApiError> {
        let r = &self.rules;
        check(
            (1..=MAX).contains(&amount) && amount <= self.available - r.reserve_cents,
            "Check the prize and reserve",
        )?;
        check(
            r.prize_cents == 0 || amount == r.prize_cents,
            "Use the configured prize amount",
        )?;
        check(
            !players.is_empty()
                && players.len() <= 500
                && players.iter().collect::<HashSet<_>>().len() == players.len(),
            "Choose distinct recipients",
        )?;
        check(
            !award.note.trim().is_empty(),
            "Record the qualifying hand or reason",
        )?;
        if r.kind == "high_hand" {
            let round = award.round;
            check(
                round >= 0 && (r.first_end == 0 && round == 0 || round < self.period(now)),
                "Round is still open",
            )?;
            check(
                !self.awards.iter().any(|a| a.round == round),
                "This round is already awarded",
            )?;
            check(
                self.leaders(round)
                    .iter()
                    .map(|c| c.player)
                    .eq(players.iter().copied()),
                "Review the leading hand and tied players",
            )?;
        }
        let mut remainder = amount;
        let mut start = 0;
        if r.kind == "bad_beat" {
            check(players.len() >= 2, "Select the losing and winning players")?;
            for percent in [r.loser_percent, r.winner_percent] {
                let cents = amount * i64::from(percent) / 100;
                award.shares.push(PromoShare {
                    player: players[start],
                    cents,
                    payment: None,
                });
                remainder -= cents;
                start += 1;
            }
            if r.loser_percent + r.winner_percent == 100 {
                check(players.len() == 2, "No table share configured")?;
                award.shares[0].cents += remainder;
            } else {
                check(
                    players.len() > 2,
                    "Select the other eligible players for the table share",
                )?;
            }
        }
        let count = (players.len() - start) as i64;
        for (i, &player) in players[start..].iter().enumerate() {
            let cents = remainder / count + i64::from((i as i64) < remainder % count);
            award.shares.push(PromoShare {
                player,
                cents,
                payment: None,
            });
        }
        check(
            award.shares.iter().all(|s| s.cents > 0),
            "Prize is too small for this split",
        )?;
        self.add(-amount)?;
        self.awards.push(award);
        Ok(())
    }
}

impl PromoBook {
    fn fund(&mut self, id: i64) -> Result<&mut PromoFund, ApiError> {
        self.funds
            .iter_mut()
            .find(|f| f.id == id && !f.archived)
            .ok_or_else(|| bad("Choose an open fund"))
    }

    /// Apply one journal event atomically: on error the book is
    /// unchanged, so callers never observe a partial mutation.
    fn apply(&mut self, event: PromoEvent) -> Result<(), ApiError> {
        let mut next = self.clone();
        next.apply_inner(event, false)?;
        *self = next;
        Ok(())
    }

    /// `replay` is restore of a recorded journal: historical events
    /// are validated as recorded, without rules that only make sense
    /// for new entries (a timed claim naming its round).
    fn apply_inner(&mut self, event: PromoEvent, replay: bool) -> Result<(), ApiError> {
        use PromoAction::*;
        let id = self.events.len() as i64 + 1;
        let now = event.at;
        match &event.change {
            Create { rules: r } => {
                check(
                    !r.name.trim().is_empty() && KINDS.contains(&r.kind.as_str()),
                    "Name and promotion type required",
                )?;
                check_len(&r.name, 80, "Fund name")?;
                check_len(&r.rules, 1000, "Rules")?;
                check(
                    (0..=MAX).contains(&r.prize_cents)
                        && (0..=MAX).contains(&r.reserve_cents)
                        && r.minimum_rank <= 8,
                    "Invalid prize, reserve or hand rank",
                )?;
                check(
                    r.first_end == 0
                        || (r.kind == "high_hand"
                            && r.first_end > now
                            && limits::timestamp_ok(r.first_end)
                            && (1..=1440).contains(&r.interval_minutes)),
                    "Choose a future first deadline and a 1–1440 minute interval",
                )?;
                check(
                    r.kind != "bad_beat"
                        || (r.loser_percent > 0
                            && r.winner_percent > 0
                            && u16::from(r.loser_percent) + u16::from(r.winner_percent) <= 100),
                    "Check bad beat percentages",
                )?;
                self.funds.push(PromoFund {
                    id,
                    rules: r.clone(),
                    available: 0,
                    visible: false,
                    archived: false,
                    claims: vec![],
                    awards: vec![],
                });
            }
            Rollover {
                fund,
                destination,
                cents,
            } => {
                check(
                    fund != destination && *cents > 0 && self.fund(*fund)?.available == *cents,
                    "Roll the full available balance into a different fund",
                )?;
                self.fund(*fund)?.add(-*cents)?;
                self.fund(*destination)?.add(*cents)?;
            }
            Contribute { fund, cents, note } => {
                check(
                    (1..=MAX).contains(cents) && !note.trim().is_empty(),
                    "Enter a positive contribution and its source",
                )?;
                check_len(note, 300, "Source")?;
                self.fund(*fund)?.add(*cents)?;
            }
            Allocate {
                tournament_id,
                entries,
                slices,
            } => {
                let previous = self
                    .events
                    .iter()
                    .enumerate()
                    .rev()
                    .find_map(|(i, e)| match &e.change {
                        Allocate {
                            tournament_id: t,
                            entries: n,
                            ..
                        } if t == tournament_id && !self.reversed.contains(&(i as i64 + 1)) => {
                            Some(*n)
                        }
                        _ => None,
                    })
                    .unwrap_or(0);
                check(
                    *entries > previous && *entries <= limits::MAX_ENTRIES_PER_TOURNAMENT as i64,
                    "No new entries to allocate",
                )?;
                check(
                    !slices.is_empty()
                        && slices.len() <= 100
                        && slices.iter().map(|s| s.fund).collect::<HashSet<_>>().len()
                            == slices.len(),
                    "Use distinct funds",
                )?;
                for s in slices {
                    check((1..=MAX).contains(&s.cents), "Enter positive allocations")?;
                    self.fund(s.fund)?.add(s.cents * (*entries - previous))?;
                }
            }
            Claim {
                fund,
                player,
                cards,
                table,
                round: expected_round,
            } => {
                let f = self.fund(*fund)?;
                check(
                    f.rules.kind == "high_hand" && *table > 0 && cards.len() <= 32,
                    "Check the high hand and table",
                )?;
                let round = f.period(now);
                if !replay && f.rules.first_end != 0 && expected_round.is_none() {
                    return Err(conflict("Name the high hand round this claim belongs to, so a late hand cannot enter the next round."));
                }
                if expected_round.is_some_and(|expected| expected != round) {
                    return Err(conflict("The high hand round changed. Check the cutoff and clear the cards before starting a new claim."));
                }
                check(!f.awards.iter().any(|a| a.round == round), "Round closed")?;
                let score = score(cards)?;
                check(
                    score[0] >= f.rules.minimum_rank,
                    "Below the qualifying hand",
                )?;
                f.claims.push(PromoClaim {
                    event: id,
                    round,
                    player: *player,
                    cards: cards.clone(),
                    score,
                    table: *table,
                });
            }
            Award {
                fund,
                round,
                cents,
                players,
                note,
                draw,
            } => {
                check_len(note, 300, "Award note")?;
                if let Some(draw) = draw {
                    let drawn = self
                        .events
                        .get((*draw as usize).wrapping_sub(1))
                        .and_then(|e| match &e.change {
                            Draw {
                                fund: drawn_fund,
                                winner,
                                ..
                            } if drawn_fund == fund && !self.reversed.contains(draw) => *winner,
                            _ => None,
                        });
                    check(
                        drawn.is_some_and(|winner| players.contains(&winner)),
                        "This award must pay the winner of the recorded draw it references",
                    )?;
                    check(
                        !self.events.iter().enumerate().any(|(i, e)| {
                            matches!(&e.change, Award { draw: Some(d), .. } if d == draw)
                                && !self.reversed.contains(&(i as i64 + 1))
                        }),
                        "That draw has already been awarded",
                    )?;
                }
                self.fund(*fund)?.award(
                    PromoAward {
                        event: id,
                        round: *round,
                        note: note.clone(),
                        shares: vec![],
                    },
                    *cents,
                    players,
                    now,
                )?;
            }
            Draw {
                fund,
                entrants,
                winner,
            } => {
                let f = self.fund(*fund)?;
                check(
                    !matches!(f.rules.kind.as_str(), "high_hand" | "bad_beat"),
                    "Draws are for recipient promotions, not high hand or bad beat",
                )?;
                check_entrants(entrants)?;
                check(
                    winner.is_some_and(|w| entrants.iter().any(|e| e.player == w)),
                    "Record the drawn winner from the entrants",
                )?;
            }
            Pay { award, player } => {
                let share = self
                    .funds
                    .iter_mut()
                    .flat_map(|f| &mut f.awards)
                    .find(|a| a.event == *award)
                    .and_then(|a| a.shares.iter_mut().find(|s| s.player == *player))
                    .ok_or_else(|| bad("Unknown award share"))?;
                check(share.payment.is_none(), "Already paid")?;
                share.payment = Some(id);
            }
            Publish { fund, visible } => self.fund(*fund)?.visible = *visible,
            Archive { fund } => {
                let f = self.fund(*fund)?;
                check(
                    f.available == 0
                        && f.awards
                            .iter()
                            .all(|a| a.shares.iter().all(|s| s.payment.is_some())),
                    "Pay all awards and distribute the balance first",
                )?;
                f.visible = false;
                f.archived = true;
            }
            Reverse { event, reason } => {
                check(
                    !reason.trim().is_empty()
                        && reason.len() <= 500
                        && !self.reversed.contains(event),
                    "Provide a reason and choose an unreversed entry",
                )?;
                let item = self
                    .events
                    .get((*event as usize).wrapping_sub(1))
                    .ok_or_else(|| bad("Unknown entry"))?;
                match item.change.clone() {
                    Rollover {
                        fund,
                        destination,
                        cents,
                    } => {
                        self.fund(destination)?.add(-cents)?;
                        self.fund(fund)?.add(cents)?;
                    }
                    Contribute { fund, cents, .. } => self.fund(fund)?.add(-cents)?,
                    Allocate {
                        tournament_id,
                        entries,
                        slices,
                    } => {
                        let mut previous = 0;
                        for (i, e) in self.events.iter().enumerate() {
                            if let Allocate {
                                tournament_id: t,
                                entries: n,
                                ..
                            } = e.change
                            {
                                if t == tournament_id
                                    && !self.reversed.contains(&(i as i64 + 1))
                                    && i as i64 + 1 != *event
                                {
                                    check(n < entries, "Reverse newer allocations first")?;
                                    previous = n;
                                }
                            }
                        }
                        for s in slices {
                            self.fund(s.fund)?.add(-s.cents * (entries - previous))?;
                        }
                    }
                    Claim { fund, .. } => {
                        let f = self.fund(fund)?;
                        let round = f
                            .claims
                            .iter()
                            .find(|c| c.event == *event)
                            .ok_or_else(|| bad("Unknown claim"))?
                            .round;
                        check(
                            !f.awards.iter().any(|a| a.round == round),
                            "Reverse the award first",
                        )?;
                        f.claims.retain(|c| c.event != *event);
                    }
                    Award { fund, cents, .. } => {
                        let f = self.fund(fund)?;
                        let a = f
                            .awards
                            .iter()
                            .find(|a| a.event == *event)
                            .ok_or_else(|| bad("Unknown award"))?;
                        check(
                            a.shares.iter().all(|s| s.payment.is_none()),
                            "Recover and reverse paid shares first",
                        )?;
                        f.add(cents)?;
                        f.awards.retain(|a| a.event != *event);
                    }
                    Draw { .. } => {
                        check(
                            !self.events.iter().enumerate().any(|(i, e)| {
                                matches!(&e.change, Award { draw: Some(d), .. } if d == event)
                                    && !self.reversed.contains(&(i as i64 + 1))
                            }),
                            "Reverse the award first",
                        )?;
                    }
                    Pay { .. } => {
                        let share = self
                            .funds
                            .iter_mut()
                            .filter(|f| !f.archived)
                            .flat_map(|f| &mut f.awards)
                            .flat_map(|a| &mut a.shares)
                            .find(|s| s.payment == Some(*event))
                            .ok_or_else(|| bad("Unknown or archived payment"))?;
                        share.payment = None;
                    }
                    _ => return Err(bad("This action cannot be reversed")),
                }
                self.reversed.push(*event);
            }
        }
        self.events.push(event);
        Ok(())
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoRequest {
    revision: usize,
    change: PromoAction,
}
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Clone, Serialize, Deserialize)]
pub struct PromoBoard {
    name: String,
    prize_cents: i64,
    available: i64,
    end: i64,
    cards: String,
    tables: Vec<u16>,
    awarded_cents: Option<i64>,
}

fn read(conn: &Connection) -> Result<PromoBook, ApiError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM app_meta WHERE key='promotion_book'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    match raw {
        Some(data) => serde_json::from_str(&data).map_err(|e| internal(e.into())),
        None => Ok(PromoBook {
            funds: vec![],
            events: vec![],
            reversed: vec![],
        }),
    }
}

fn save(conn: &Connection, b: &PromoBook) -> Result<(), ApiError> {
    let raw = serde_json::to_string(b).map_err(|e| internal(e.into()))?;
    conn.execute("INSERT INTO app_meta(key,value) VALUES('promotion_book',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[raw])?;
    Ok(())
}

fn participants(change: &PromoAction) -> Vec<i64> {
    match change {
        PromoAction::Claim { player, .. } => vec![*player],
        PromoAction::Award { players, .. } => players.clone(),
        PromoAction::Draw { entrants, .. } => entrants.iter().map(|e| e.player).collect(),
        _ => vec![],
    }
}

fn validate(
    conn: &Connection,
    change: &PromoAction,
    tournaments: bool,
    restore: bool,
) -> Result<(), ApiError> {
    for id in participants(change) {
        check(
            db::get_player(conn, id).map_err(internal)?.is_some(),
            "Unknown player",
        )?;
    }
    if let PromoAction::Allocate {
        tournament_id,
        entries,
        slices,
    } = change
    {
        check(tournaments, "Tournaments disabled")?;
        let t = db::get_tournament(conn, *tournament_id)
            .map_err(internal)?
            .ok_or_else(|| not_found("Tournament missing"))?;
        let count = state::aggregates(conn, t.id).map_err(internal)?.entries();
        check(
            t.status != "cancelled" && (*entries == count || restore && *entries < count),
            "Entry count changed or event cancelled. Refresh before allocating.",
        )?;
        check(
            slices.len() <= 100
                && slices.iter().all(|s| (1..=MAX).contains(&s.cents))
                && slices.iter().map(|s| s.cents).sum::<i64>() == t.settings.promo_cents,
            "Allocations must equal the promo amount per entry",
        )?;
    }
    Ok(())
}

pub(super) fn check_event_removal(conn: &Connection, id: i64) -> Result<(), ApiError> {
    let b = read(conn)?;
    if b.events.iter().enumerate().any(|(i, e)| {
        matches!(e.change,PromoAction::Allocate{tournament_id,..} if tournament_id==id)
            && !b.reversed.contains(&(i as i64 + 1))
    }) {
        return Err(conflict(
            "Reverse promotion allocations before cancelling or deleting this tournament",
        ));
    }
    Ok(())
}

/// Only "true"/"false" (or absence) are accepted: a mistyped flag must
/// never silently turn a preview into a commit.
fn flag(q: &HashMap<String, String>, name: &str) -> Result<bool, ApiError> {
    match q.get(name).map(String::as_str) {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err(bad(format!("Use ?{name}=true or ?{name}=false"))),
    }
}

pub async fn book(State(state): State<AppState>) -> ApiResult {
    let book = read(&state.lock_db())?;
    Ok(Json(json!({"book":book,"now":db::now_secs()})))
}

pub async fn change(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    Json(req): Json<PromoRequest>,
) -> ApiResult {
    let mut conn = state.lock_db();
    let tx = conn.transaction()?;
    let mut book = read(&tx)?;
    if book.events.len() != req.revision {
        return Err(conflict(
            "Promotion records changed. Reload and review before retrying.",
        ));
    }
    let preview = flag(&q, "preview")?;
    let mut change = req.change;
    if let PromoAction::Draw {
        entrants, winner, ..
    } = &mut change
    {
        check(
            !preview,
            "Draws are recorded when made and cannot be previewed",
        )?;
        // The server draws; any client-supplied winner is discarded.
        // Invalid entrants leave no winner and apply() rejects them.
        *winner = check_entrants(entrants)
            .ok()
            .map(|total| ticket_holder(entrants, rand::random_range(0..total)));
    }
    validate(&tx, &change, state.modules.tournaments, false)?;
    let at = db::now_secs();
    book.apply(PromoEvent { at, change })?;
    if preview {
        let shares = book
            .funds
            .iter()
            .flat_map(|f| &f.awards)
            .find(|a| a.event == book.events.len() as i64)
            .map(|a| &a.shares);
        return Ok(Json(json!({"shares":shares,"book":book,"now":at})));
    }
    save(&tx, &book)?;
    tx.commit()?;
    drop(conn);
    Ok(Json(json!({"book":book,"now":at})))
}

pub async fn board(State(state): State<AppState>) -> ApiResult {
    let book = read(&state.lock_db())?;
    let now = db::now_secs();
    let funds: Vec<_> = book
        .funds
        .iter()
        .filter(|f| f.visible)
        .map(|f| {
            let round = f.period(now);
            let leaders = f.leaders(round);
            let end = if f.rules.first_end == 0 {
                0
            } else {
                f.rules.first_end + round * f.rules.interval_minutes * 60
            };
            PromoBoard {
                name: f.rules.name.clone(),
                prize_cents: f.rules.prize_cents,
                available: (f.available - f.rules.reserve_cents).max(0),
                end,
                cards: leaders.first().map(|c| c.cards.clone()).unwrap_or_default(),
                tables: leaders.iter().map(|c| c.table).collect(),
                awarded_cents: f
                    .awards
                    .iter()
                    .find(|a| f.rules.kind == "high_hand" && a.round == round)
                    .map(|a| a.shares.iter().map(|s| s.cents).sum()),
            }
        })
        .collect();
    Ok(Json(json!({"now":now,"funds":funds})))
}

// A numeric ID and matching fee alone can refer to an unrelated local
// tournament. Reversed allocations may refer to events since deleted.
fn linked_tournaments(
    conn: &Connection,
    book: &PromoBook,
) -> Result<BTreeMap<i64, PromoTournament>, ApiError> {
    let reversed: HashSet<i64> = book.reversed.iter().copied().collect();
    let mut linked = BTreeMap::new();
    for (i, event) in book.events.iter().enumerate() {
        if let PromoAction::Allocate { tournament_id, .. } = event.change {
            if reversed.contains(&(i as i64 + 1)) || linked.contains_key(&tournament_id) {
                continue;
            }
            let t = db::get_tournament(conn, tournament_id)
                .map_err(internal)?
                .ok_or_else(|| not_found("Missing tournament for promotion allocation"))?;
            linked.insert(
                tournament_id,
                PromoTournament {
                    name: t.name,
                    created_at: t.created_at,
                    game: t.settings.game,
                    buyin_cents: t.settings.buyin_cents,
                },
            );
        }
    }
    Ok(linked)
}

pub async fn export(State(state): State<AppState>) -> Result<Response, ApiError> {
    let conn = state.lock_db();
    let book = read(&conn)?;
    let tournaments = linked_tournaments(&conn, &book)?;
    let events = book.events;
    let mut players = BTreeMap::new();
    for e in &events {
        for id in participants(&e.change) {
            if let std::collections::btree_map::Entry::Vacant(v) = players.entry(id) {
                let p = db::get_player(&conn, id)
                    .map_err(internal)?
                    .ok_or_else(|| bad("Missing player"))?;
                v.insert(p.name);
            }
        }
    }
    drop(conn);
    // Version 3 only when the journal records draws, so draw-free
    // exports still restore on older servers.
    let version = if events.iter().any(|e| {
        matches!(
            e.change,
            PromoAction::Draw { .. } | PromoAction::Award { draw: Some(_), .. }
        )
    }) {
        3
    } else {
        2
    };
    Ok((
        [(
            header::CONTENT_DISPOSITION,
            "attachment; filename=promotions.json",
        )],
        Json(PromoBackup {
            version,
            players,
            tournaments,
            events,
        }),
    )
        .into_response())
}

pub async fn restore(
    State(state): State<AppState>,
    Query(q): Query<HashMap<String, String>>,
    Json(data): Json<PromoBackup>,
) -> ApiResult {
    check(
        matches!(data.version, 1..=3) && data.events.len() <= 100_000,
        "Unsupported promotion file",
    )?;
    check(
        data.version == 3
            || !data.events.iter().any(|e| {
                matches!(
                    e.change,
                    PromoAction::Draw { .. } | PromoAction::Award { draw: Some(_), .. }
                )
            }),
        "Recorded draws require a version 3 promotion file",
    )?;
    let apply = flag(&q, "apply")?;
    let mut conn = state.lock_db();
    let tx = conn.transaction()?;
    let mut b = read(&tx)?;
    if !b.events.is_empty() {
        return Err(conflict("Restore requires an empty promotion journal"));
    }
    let mut last = 0;
    let now = db::now_secs();
    for e in data.events {
        check(e.at >= last && e.at <= now, "Invalid event time")?;
        last = e.at;
        if !matches!(e.change, PromoAction::Allocate { .. }) {
            validate(&tx, &e.change, state.modules.tournaments, true)?;
        }
        for id in participants(&e.change) {
            let name = db::get_player(&tx, id).map_err(internal)?.map(|p| p.name);
            check(
                name.as_ref() == data.players.get(&id),
                "Restore the matching roster first",
            )?;
        }
        // Replay into a scratch book that is discarded on any error,
        // so the atomic apply() clone per event is unnecessary here.
        b.apply_inner(e, true)?;
    }
    for (i, e) in b.events.iter().enumerate() {
        if matches!(e.change, PromoAction::Allocate { .. }) && !b.reversed.contains(&(i as i64 + 1))
        {
            validate(&tx, &e.change, state.modules.tournaments, true)?;
        }
    }
    let linked = linked_tournaments(&tx, &b)?;
    check(data.version != 1 || linked.is_empty(),
        "Re-export this version 1 journal on the original server after upgrading to verify its linked tournaments")?;
    check(data.tournaments==linked,"Linked tournaments differ. Restore the matching records before importing the promotion journal.")?;
    // A backup cannot opt the destination into public display.
    for f in &mut b.funds {
        f.visible = false;
    }
    if apply {
        save(&tx, &b)?;
        tx.commit()?;
    }
    Ok(Json(
        json!({"applied":apply,"funds":b.funds.len(),"events":b.events.len()}),
    ))
}

/// Only external contributions and marked payments move physical cash.
/// Entry allocations are already included in tournament collections.
pub(super) fn drawer_movements(
    conn: &Connection,
) -> Result<BTreeMap<i64, drawer::DrawerMovement>, ApiError> {
    let b = read(conn)?;
    let mut out = BTreeMap::new();
    for (i, e) in b.events.iter().enumerate() {
        let id = i as i64 + 1;
        if let PromoAction::Contribute { fund, cents, note } = &e.change {
            if !b.reversed.contains(&id) {
                out.insert(
                    id,
                    drawer::DrawerMovement {
                        label: format!("Fund #{fund} · {note}"),
                        incoming: *cents,
                        outgoing: 0,
                    },
                );
            }
        }
    }
    for f in b.funds {
        for award in f.awards {
            for share in award.shares {
                if let Some(id) = share.payment {
                    out.insert(
                        id,
                        drawer::DrawerMovement {
                            label: format!(
                                "{} · Award #{} · Player #{}",
                                f.rules.name, award.event, share.player
                            ),
                            outgoing: share.cents,
                            incoming: 0,
                        },
                    );
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timed_claim_cannot_silently_change_rounds_at_the_cutoff() {
        let mut book = PromoBook {
            funds: vec![],
            events: vec![],
            reversed: vec![],
        };
        let rules = PromoRules {
            name: "Friday".into(),
            kind: "high_hand".into(),
            rules: String::new(),
            prize_cents: 2500,
            reserve_cents: 0,
            first_end: 100,
            interval_minutes: 30,
            split_ties: true,
            minimum_rank: 0,
            loser_percent: 50,
            winner_percent: 25,
        };
        book.apply(PromoEvent {
            at: 1,
            change: PromoAction::Create { rules },
        })
        .unwrap();
        let claim = |at, round| PromoEvent {
            at,
            change: PromoAction::Claim {
                fund: 1,
                player: 2,
                cards: "AS AH AD KS KH".into(),
                table: 1,
                round: Some(round),
            },
        };
        book.apply(claim(99, 0)).unwrap();
        assert!(book.apply(claim(100, 0)).is_err());
        assert_eq!(book.events.len(), 2);
        assert!(book.funds[0].leaders(1).is_empty());
        book.apply(claim(100, 1)).unwrap();
        assert_eq!(book.funds[0].leaders(1).len(), 1);
    }

    fn fund_rules(kind: &str) -> PromoRules {
        PromoRules {
            name: "F".into(),
            kind: kind.into(),
            rules: String::new(),
            prize_cents: 0,
            reserve_cents: 0,
            first_end: 0,
            interval_minutes: 30,
            split_ties: true,
            minimum_rank: 0,
            loser_percent: 50,
            winner_percent: 25,
        }
    }
    fn empty_book() -> PromoBook {
        PromoBook {
            funds: vec![],
            events: vec![],
            reversed: vec![],
        }
    }
    fn event(at: i64, change: PromoAction) -> PromoEvent {
        PromoEvent { at, change }
    }
    fn create(book: &mut PromoBook, kind: &str) {
        book.apply(event(
            1,
            PromoAction::Create {
                rules: fund_rules(kind),
            },
        ))
        .unwrap();
    }

    #[test]
    fn timed_claim_must_name_its_round() {
        // Without a round, a hand entered just after the cutoff would
        // silently land in the next round's contest.
        let mut book = empty_book();
        let mut rules = fund_rules("high_hand");
        rules.first_end = 100;
        book.apply(event(1, PromoAction::Create { rules })).unwrap();
        let claim = |round| PromoAction::Claim {
            fund: 1,
            player: 2,
            cards: "AS AH AD KS KH".into(),
            table: 1,
            round,
        };
        assert!(book.apply(event(99, claim(None))).is_err());
        assert_eq!(book.events.len(), 1);
        book.apply(event(99, claim(Some(0)))).unwrap();
        // Restoring a journal recorded before rounds were named still
        // replays its claims as recorded.
        let mut restored = empty_book();
        let mut rules = fund_rules("high_hand");
        rules.first_end = 100;
        restored
            .apply_inner(event(1, PromoAction::Create { rules }), true)
            .unwrap();
        restored.apply_inner(event(99, claim(None)), true).unwrap();
    }

    #[test]
    fn failed_apply_leaves_the_book_unchanged() {
        let mut book = empty_book();
        create(&mut book, "custom");
        // Second slice names a missing fund: the first slice must not stick.
        let allocate = PromoAction::Allocate {
            tournament_id: 7,
            entries: 10,
            slices: vec![
                PromoSlice {
                    fund: 1,
                    cents: 300,
                },
                PromoSlice {
                    fund: 99,
                    cents: 200,
                },
            ],
        };
        assert!(book.apply(event(2, allocate)).is_err());
        assert_eq!(book.funds[0].available, 0);
        assert_eq!(book.events.len(), 1);
        book.apply(event(
            2,
            PromoAction::Contribute {
                fund: 1,
                cents: 1000,
                note: "seed".into(),
            },
        ))
        .unwrap();
        // Rollover to a missing destination must not debit the source.
        let rollover = PromoAction::Rollover {
            fund: 1,
            destination: 99,
            cents: 1000,
        };
        assert!(book.apply(event(3, rollover)).is_err());
        assert_eq!(book.funds[0].available, 1000);
        assert_eq!(book.events.len(), 2);
    }

    fn award_action(fund: i64, cents: i64, players: Vec<i64>, draw: Option<i64>) -> PromoAction {
        PromoAction::Award {
            fund,
            round: 0,
            cents,
            players,
            note: "x".into(),
            draw,
        }
    }

    #[test]
    fn draw_records_entrants_and_award_must_pay_the_winner_once() {
        // Ticket boundaries follow entrant order.
        let entrants = vec![
            PromoEntrant {
                player: 11,
                tickets: 3,
            },
            PromoEntrant {
                player: 12,
                tickets: 1,
            },
            PromoEntrant {
                player: 13,
                tickets: 2,
            },
        ];
        let holders: Vec<i64> = (0..6).map(|t| ticket_holder(&entrants, t)).collect();
        assert_eq!(holders, [11, 11, 11, 12, 13, 13]);

        let mut book = empty_book();
        create(&mut book, "hot_seat"); // event 1
        book.apply(event(
            2,
            PromoAction::Contribute {
                fund: 1,
                cents: 1000,
                note: "seed".into(),
            },
        ))
        .unwrap(); // event 2
        let draw = |winner| PromoAction::Draw {
            fund: 1,
            entrants: entrants.clone(),
            winner,
        };
        // No recorded winner, a non-entrant winner, duplicate entrants
        // and zero tickets are all rejected without touching the book.
        for bad_draw in [
            draw(None),
            draw(Some(99)),
            PromoAction::Draw {
                fund: 1,
                entrants: vec![
                    PromoEntrant {
                        player: 11,
                        tickets: 1,
                    },
                    PromoEntrant {
                        player: 11,
                        tickets: 1,
                    },
                ],
                winner: Some(11),
            },
            PromoAction::Draw {
                fund: 1,
                entrants: vec![PromoEntrant {
                    player: 11,
                    tickets: 0,
                }],
                winner: Some(11),
            },
        ] {
            assert!(book.apply(event(3, bad_draw)).is_err());
            assert_eq!(book.events.len(), 2);
        }
        book.apply(event(3, draw(Some(12)))).unwrap(); // event 3
                                                       // The linked award must pay the recorded winner, exactly once.
        assert!(book
            .apply(event(4, award_action(1, 100, vec![11], Some(3))))
            .is_err());
        book.apply(event(4, award_action(1, 100, vec![12], Some(3))))
            .unwrap(); // event 4
        assert!(book
            .apply(event(5, award_action(1, 100, vec![12], Some(3))))
            .is_err());
        // The draw cannot be reversed under its award; reversing the
        // award frees the draw for a corrected award.
        let reverse = |event_id| PromoAction::Reverse {
            event: event_id,
            reason: "x".into(),
        };
        assert!(book.apply(event(5, reverse(3))).is_err());
        book.apply(event(5, reverse(4))).unwrap();
        book.apply(event(6, award_action(1, 100, vec![12], Some(3))))
            .unwrap();
        // A reversed draw cannot be awarded at all.
        book.apply(event(7, draw(Some(11)))).unwrap(); // event 7
        book.apply(event(8, reverse(7))).unwrap();
        assert!(book
            .apply(event(9, award_action(1, 100, vec![11], Some(7))))
            .is_err());
        // Draws do not belong to high hand or bad beat funds.
        let mut hands = empty_book();
        create(&mut hands, "high_hand");
        assert!(hands.apply(event(2, draw(Some(11)))).is_err());
    }

    #[test]
    fn journals_written_before_draws_still_parse() {
        let backup: PromoBackup = serde_json::from_str(
            r#"{"version":2,"players":{},"tournaments":{},"events":[
              {"at":1,"change":{"action":"award","fund":1,"round":0,"cents":100,"players":[2],"note":"Tie"}}]}"#,
        )
        .unwrap();
        assert!(matches!(
            backup.events[0].change,
            PromoAction::Award { draw: None, .. }
        ));
    }

    #[test]
    fn split_conservation_sweep() {
        // Bad-beat and equal splits: shares always sum to the prize, all > 0.
        for (loser, winner) in [(50u8, 25u8), (50, 50), (1, 1), (99, 1), (33, 33), (70, 20)] {
            for amount in 1..=3000i64 {
                for nplayers in [2usize, 3, 5, 9] {
                    let mut rules = fund_rules("bad_beat");
                    rules.loser_percent = loser;
                    rules.winner_percent = winner;
                    let mut fund = PromoFund {
                        id: 1,
                        rules,
                        available: 10_000_000,
                        visible: false,
                        archived: false,
                        claims: vec![],
                        awards: vec![],
                    };
                    let players: Vec<i64> = (1..=nplayers as i64).collect();
                    let award = PromoAward {
                        event: 1,
                        round: 0,
                        note: "x".into(),
                        shares: vec![],
                    };
                    if fund.award(award, amount, &players, 10).is_ok() {
                        let shares = &fund.awards[0].shares;
                        assert_eq!(
                            shares.iter().map(|s| s.cents).sum::<i64>(),
                            amount,
                            "bad_beat {loser}/{winner} amount {amount} players {nplayers}"
                        );
                        assert!(shares.iter().all(|s| s.cents > 0));
                        assert_eq!(fund.available, 10_000_000 - amount);
                    }
                }
            }
        }
        for amount in 1..=3000i64 {
            for nplayers in [1usize, 2, 3, 7, 50] {
                let mut fund = PromoFund {
                    id: 1,
                    rules: fund_rules("custom"),
                    available: 10_000_000,
                    visible: false,
                    archived: false,
                    claims: vec![],
                    awards: vec![],
                };
                let players: Vec<i64> = (1..=nplayers as i64).collect();
                let award = PromoAward {
                    event: 1,
                    round: 0,
                    note: "x".into(),
                    shares: vec![],
                };
                if fund.award(award, amount, &players, 10).is_ok() {
                    let shares = &fund.awards[0].shares;
                    assert_eq!(shares.iter().map(|s| s.cents).sum::<i64>(), amount);
                    let (lo, hi) = (
                        shares.iter().map(|s| s.cents).min().unwrap(),
                        shares.iter().map(|s| s.cents).max().unwrap(),
                    );
                    assert!(hi - lo <= 1, "equal split spread {lo}..{hi}");
                }
            }
        }
    }

    #[test]
    fn score_kickers_and_wheel() {
        let lt = |a: &str, b: &str| assert!(score(a).unwrap() < score(b).unwrap(), "{a} !< {b}");
        lt("AS 2D 3H 4C 5S", "2S 3H 4D 5H 6S"); // wheel < 6-high straight
        lt("AS 2S 3S 4S 5S", "2H 3H 4H 5H 6H"); // steel wheel < 6-high SF
        lt("KS KH QD QC 2S", "KS KH QD QC AS"); // two-pair kicker
        lt("KS KH QD QC AS", "AS AH 2D 2C 3S"); // top pair decides
        lt("AS AH KD QC 2S", "AS AH KD QC JS"); // pair kickers
        lt("AS AH AD QS QH", "AS AH AD KS KH"); // full house: pair rank
        lt("2S 2H 2D AS AH", "3S 3H 3D 2S 2H"); // full house: trip rank first
        lt("AS AH AD AC 2S", "AS AH AD AC KS"); // quad kicker
        lt("AH KH 9H 7H 2H", "AH KH 9H 7H 3H"); // flush kicker
        lt("AS AH AD KS QS", "AS AH AD KS KH"); // trips kickers
        assert_eq!(score("AS KS QS JS TS").unwrap()[0], 8);
        assert!(score("AS AS KS QS JS").is_err()); // duplicate
        assert!(score("AS KS QS JS").is_err()); // four cards
        assert!(score("1S KS QS JS TS").is_err());
        assert!(score("as ks qs js ts").is_err()); // lowercase rejected
    }

    #[test]
    fn allocation_exactly_once_reversals() {
        let mut book = empty_book();
        create(&mut book, "custom"); // fund 1
        create(&mut book, "custom"); // fund 2
        let alloc = |entries: i64, s1: i64, s2: i64| PromoAction::Allocate {
            tournament_id: 7,
            entries,
            slices: vec![
                PromoSlice { fund: 1, cents: s1 },
                PromoSlice { fund: 2, cents: s2 },
            ],
        };
        book.apply(event(2, alloc(10, 300, 200))).unwrap(); // event 3
        assert_eq!(
            (book.funds[0].available, book.funds[1].available),
            (3000, 2000)
        );
        // Replay / same entries rejected; fewer entries rejected.
        assert!(book.apply(event(3, alloc(10, 300, 200))).is_err());
        assert!(book.apply(event(3, alloc(9, 300, 200))).is_err());
        // Late entries with a changed split: only the delta is charged.
        book.apply(event(3, alloc(12, 100, 400))).unwrap(); // event 4
        assert_eq!(
            (book.funds[0].available, book.funds[1].available),
            (3200, 2800)
        );
        // Out-of-order reversal blocked; newest-first unwinds exactly.
        let reverse = |event_id| PromoAction::Reverse {
            event: event_id,
            reason: "x".into(),
        };
        assert!(book.apply(event(4, reverse(3))).is_err());
        book.apply(event(4, reverse(4))).unwrap();
        assert_eq!(
            (book.funds[0].available, book.funds[1].available),
            (3000, 2000)
        );
        book.apply(event(5, reverse(3))).unwrap();
        assert_eq!((book.funds[0].available, book.funds[1].available), (0, 0));
        // Re-allocate after full reversal: charged once, not twice.
        book.apply(event(6, alloc(12, 250, 250))).unwrap();
        assert_eq!(
            (book.funds[0].available, book.funds[1].available),
            (3000, 3000)
        );
    }

    #[test]
    fn pay_reverse_ordering() {
        let mut book = empty_book();
        create(&mut book, "custom");
        book.apply(event(
            2,
            PromoAction::Contribute {
                fund: 1,
                cents: 1000,
                note: "seed".into(),
            },
        ))
        .unwrap();
        book.apply(event(3, award_action(1, 600, vec![11, 12], None)))
            .unwrap(); // event 3
        assert_eq!(book.funds[0].available, 400);
        book.apply(event(
            4,
            PromoAction::Pay {
                award: 3,
                player: 11,
            },
        ))
        .unwrap(); // event 4
                   // Double pay rejected.
        assert!(book
            .apply(event(
                5,
                PromoAction::Pay {
                    award: 3,
                    player: 11
                }
            ))
            .is_err());
        let reverse = |event_id| PromoAction::Reverse {
            event: event_id,
            reason: "x".into(),
        };
        // Reverse award with a paid share rejected.
        assert!(book.apply(event(5, reverse(3))).is_err());
        // Reverse the payment, then the award: balance restored in full.
        book.apply(event(5, reverse(4))).unwrap();
        book.apply(event(6, reverse(3))).unwrap();
        assert_eq!(book.funds[0].available, 1000);
        assert!(book.funds[0].awards.is_empty());
        // Double reverse rejected.
        assert!(book.apply(event(7, reverse(3))).is_err());
    }

    #[test]
    fn rollover_outstanding_award_and_archive() {
        let mut book = empty_book();
        create(&mut book, "custom"); // 1
        create(&mut book, "custom"); // 2
        book.apply(event(
            2,
            PromoAction::Contribute {
                fund: 1,
                cents: 1000,
                note: "s".into(),
            },
        ))
        .unwrap();
        book.apply(event(3, award_action(1, 300, vec![11], None)))
            .unwrap(); // event 4
                       // Partial rollover rejected; full available (700) rolls, award stays on fund 1.
        assert!(book
            .apply(event(
                4,
                PromoAction::Rollover {
                    fund: 1,
                    destination: 2,
                    cents: 699
                }
            ))
            .is_err());
        book.apply(event(
            4,
            PromoAction::Rollover {
                fund: 1,
                destination: 2,
                cents: 700,
            },
        ))
        .unwrap();
        assert_eq!((book.funds[0].available, book.funds[1].available), (0, 700));
        // Archive blocked while award unpaid; pay from the fund works.
        assert!(book
            .apply(event(5, PromoAction::Archive { fund: 1 }))
            .is_err());
        book.apply(event(
            5,
            PromoAction::Pay {
                award: 4,
                player: 11,
            },
        ))
        .unwrap();
        book.apply(event(6, PromoAction::Archive { fund: 1 }))
            .unwrap();
        // No new money can enter the archived fund.
        assert!(book
            .apply(event(
                7,
                PromoAction::Contribute {
                    fund: 1,
                    cents: 1,
                    note: "x".into()
                }
            ))
            .is_err());
    }

    fn conservation(book: &PromoBook) -> (i64, i64) {
        // (money held in funds and award shares, money sourced from the journal)
        let held: i64 = book
            .funds
            .iter()
            .map(|f| {
                f.available
                    + f.awards
                        .iter()
                        .flat_map(|a| &a.shares)
                        .map(|s| s.cents)
                        .sum::<i64>()
            })
            .sum();
        let mut sourced = 0i64;
        let mut prev_entries: std::collections::HashMap<i64, i64> = Default::default();
        for (i, e) in book.events.iter().enumerate() {
            if book.reversed.contains(&(i as i64 + 1)) {
                continue;
            }
            match &e.change {
                PromoAction::Contribute { cents, .. } => sourced += cents,
                PromoAction::Allocate {
                    tournament_id,
                    entries,
                    slices,
                } => {
                    let prev = prev_entries.get(tournament_id).copied().unwrap_or(0);
                    sourced += slices.iter().map(|s| s.cents).sum::<i64>() * (entries - prev);
                    prev_entries.insert(*tournament_id, *entries);
                }
                _ => {}
            }
        }
        (held, sourced)
    }

    #[test]
    fn conservation_fuzz() {
        // Deterministic pseudo-random valid/invalid op mix. Money is
        // conserved after every accepted op, and a rejected op leaves
        // the book exactly as it was.
        let mut seed = 0x1234_5678_9abc_def0u64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut book = empty_book();
        create(&mut book, "custom");
        create(&mut book, "bad_beat");
        create(&mut book, "custom");
        let mut entries = [0i64; 2];
        for step in 0..4000i64 {
            let at = 10 + step;
            let fund = 1 + (rnd() % 3) as i64;
            let action = match rnd() % 9 {
                0 => PromoAction::Contribute {
                    fund,
                    cents: 1 + (rnd() % 5000) as i64,
                    note: "s".into(),
                },
                1 => {
                    let t = (rnd() % 2) as usize;
                    entries[t] += 1 + (rnd() % 5) as i64;
                    PromoAction::Allocate {
                        tournament_id: t as i64 + 1,
                        entries: entries[t],
                        slices: vec![PromoSlice {
                            fund,
                            cents: 100 + (rnd() % 400) as i64,
                        }],
                    }
                }
                2 => award_action(
                    fund,
                    1 + (rnd() % 3000) as i64,
                    (0..1 + rnd() % 4).map(|i| 100 + i as i64).collect(),
                    None,
                ),
                3 => {
                    let awards: Vec<(i64, i64)> = book
                        .funds
                        .iter()
                        .flat_map(|f| &f.awards)
                        .flat_map(|a| a.shares.iter().map(move |s| (a.event, s.player)))
                        .collect();
                    if awards.is_empty() {
                        continue;
                    }
                    let (award, player) = awards[(rnd() as usize) % awards.len()];
                    PromoAction::Pay { award, player }
                }
                4 => {
                    if book.events.is_empty() {
                        continue;
                    }
                    PromoAction::Reverse {
                        event: 1 + (rnd() as usize % book.events.len()) as i64,
                        reason: "x".into(),
                    }
                }
                5 => {
                    let dest = 1 + (rnd() % 3) as i64;
                    let cents = book
                        .funds
                        .iter()
                        .find(|f| f.id == fund)
                        .map(|f| f.available)
                        .unwrap_or(0);
                    PromoAction::Rollover {
                        fund,
                        destination: dest,
                        cents,
                    }
                }
                6 => PromoAction::Publish {
                    fund,
                    visible: rnd() % 2 == 0,
                },
                7 => {
                    let entrants: Vec<PromoEntrant> = (0..1 + rnd() % 4)
                        .map(|i| PromoEntrant {
                            player: 100 + i as i64,
                            tickets: 1 + (rnd() % 5) as i64,
                        })
                        .collect();
                    let winner = entrants[(rnd() as usize) % entrants.len()].player;
                    PromoAction::Draw {
                        fund,
                        entrants,
                        winner: Some(winner),
                    }
                }
                _ => PromoAction::Contribute {
                    fund,
                    cents: 1 + (rnd() % 100) as i64,
                    note: "s".into(),
                },
            };
            let shape = (
                book.events.len(),
                book.funds.iter().map(|f| f.available).collect::<Vec<_>>(),
            );
            match book.apply(event(at, action)) {
                Ok(()) => {
                    let (held, sourced) = conservation(&book);
                    assert_eq!(held, sourced, "conservation broke at step {step}");
                    assert!(book.funds.iter().all(|f| f.available >= 0));
                }
                Err(_) => assert_eq!(
                    shape,
                    (
                        book.events.len(),
                        book.funds.iter().map(|f| f.available).collect::<Vec<_>>()
                    ),
                    "rejected op mutated the book at step {step}"
                ),
            }
        }
    }

    #[test]
    fn high_hand_ranking() {
        let hands = [
            "AS 2D 3H 4C 5S",
            "2S 3H 4D 5H 6S",
            "AH KH 9H 7H 2H",
            "JS JC JD 2C 2D",
            "AS AH AC AD 2D",
            "2H 3H 4H 5H 6H",
            "TC JC QC KC AC",
        ];
        for pair in hands.windows(2) {
            assert!(score(pair[0]).unwrap() < score(pair[1]).unwrap());
        }
        assert_eq!(
            score("AS AH AC AD KD").unwrap(),
            score("AD AH AC AS KC").unwrap()
        );
        assert!(score("AS AS AC AD KD").is_err());
    }
}
