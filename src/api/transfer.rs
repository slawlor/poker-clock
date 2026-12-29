//! Portable data files. All references in a file are local to that file.
//! Preview runs the same inserts and constraint checks as apply, then rolls back.
use super::*;
use serde::Serialize;
use std::collections::HashSet;

const FORMAT: &str = "poker-clock";
const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Archive {
    format: String,
    version: u32,
    exported_at: i64,
    players: Vec<db::Player>,
    seasons: Vec<db::Season>,
    profiles: Vec<db::Profile>,
    tournaments: Vec<Event>,
    /// Club logo, included in "all data" exports. Absent in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branding: Option<BrandingExport>,
    /// Custom sounds referenced by the exported profiles/tournaments
    /// (the whole library in "all data" exports), so event
    /// assignments survive the trip. Absent in older files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    sounds: Vec<SoundExport>,
    /// Host credit ledger (settings, accounts, transactions).
    /// Included in "all" and "players" exports only when the
    /// optional credit module is enabled (--credit); omitted
    /// entirely otherwise, and skipped on import while disabled.
    /// Absent in older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credit: Option<CreditExport>,
    /// Cash-game sessions with their seats and ledger entries.
    /// Included in "all" exports only when the cash module is
    /// enabled (--cash, on by default); omitted entirely
    /// otherwise, and skipped on import while disabled. Absent in
    /// older files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cash: Option<CashExport>,
    /// Settle-up checklist transfers whose source (cash session,
    /// tournament, or mixed night) and players all travel in
    /// this file. Each row gates with its source module on
    /// import, like the sections above. Absent in older files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    settlements: Vec<SettlementExport>,
    /// Settle-up checklist headers (generation markers, so an
    /// empty checklist travels too). Absent in older files;
    /// headers are then backfilled from the transfer rows.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    settlement_checklists: Vec<ChecklistExport>,
    /// Event-credit redemptions/adjustments. Accruals travel on
    /// the tournament entries themselves. Adjustments travel in
    /// all-data exports (every adjustment) and in tournament /
    /// season exports (the full adjustment history of every
    /// player who accrued in an exported tournament), so a
    /// partial export can never resurrect already-redeemed
    /// credit; they gate with the tournaments module. Absent in
    /// older files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    event_credit_adjustments: Vec<EventCreditAdjustmentExport>,
    /// Whether the event-credit adjustments in this file are
    /// complete for the accruals that travel with it: `true`
    /// for all-data, tournament and season exports (see above),
    /// absent (`None`) in older files and in scopes that carry
    /// no event credit at all (players/profiles/seasons), and
    /// `false` only in hand-built files declaring their
    /// adjustment history incomplete — import then restores
    /// tournament entries with accruals zeroed and refuses any
    /// adjustments present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_credit_complete: Option<bool>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EventCreditAdjustmentExport {
    id: i64,
    player_id: i64,
    kind: String,
    amount_cents: i64,
    #[serde(default)]
    note: String,
    created_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SettlementExport {
    id: i64,
    source_kind: String,
    /// Cash session for `cash`; tournament for `tournament`
    /// and `mixed` (combined settle-up aggregates every linked
    /// session under the tournament). Older files keyed `mixed`
    /// rows by cash session and have no `tournament_id`; import
    /// resolves those through the session's link in the file.
    source_id: i64,
    #[serde(default = "default_settlement_mode")]
    mode: String,
    #[serde(default)]
    host_player_id: Option<i64>,
    #[serde(default)]
    absorb_residual: bool,
    from_player_id: i64,
    to_player_id: i64,
    amount_cents: i64,
    #[serde(default)]
    paid_at: Option<i64>,
    #[serde(default)]
    paid_changed_at: i64,
    #[serde(default)]
    credit_recorded_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tournament_id: Option<i64>,
    /// Credit-ledger pair from record-credit, remapped on
    /// import when the credit section travels with the file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credit_repayment_txn_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credit_withdrawal_txn_id: Option<i64>,
    created_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ChecklistExport {
    source_kind: String,
    source_id: i64,
    #[serde(default = "default_settlement_mode")]
    mode: String,
    #[serde(default)]
    host_player_id: Option<i64>,
    #[serde(default)]
    absorb_residual: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tournament_id: Option<i64>,
    /// Mixed checklists only: the cash sessions the checklist
    /// aggregated when generated, restricted to sessions that
    /// travel in this file. This is what keeps an unlinked
    /// session recognised as covered by the paid checklist
    /// (drawer exclusion, overlap) after a restore. Absent in
    /// older files; import then falls back to the sessions
    /// linked on the importing install.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    cash_session_ids: Vec<i64>,
    generated_at: i64,
}

fn default_settlement_mode() -> String {
    "minimised".into()
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CashExport {
    sessions: Vec<CashSessionExport>,
    seats: Vec<CashSeatExport>,
    entries: Vec<CashEntryExport>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CashSessionExport {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    portable_id: String,
    id: i64,
    name: String,
    #[serde(default)]
    stakes_label: String,
    #[serde(default)]
    small_blind_cents: i64,
    #[serde(default)]
    big_blind_cents: i64,
    #[serde(default)]
    min_buyin_cents: i64,
    #[serde(default)]
    max_buyin_cents: i64,
    #[serde(default = "default_cash_seats")]
    seats: i64,
    status: String,
    #[serde(default)]
    tournament_id: Option<i64>,
    /// Optional season link. Absent in older files; only
    /// exported when the season itself travels in the file.
    #[serde(default)]
    season_id: Option<i64>,
    opened_at: i64,
    #[serde(default)]
    closed_at: Option<i64>,
    #[serde(default)]
    counted_chips_cents: Option<i64>,
    #[serde(default)]
    close_discrepancy_cents: Option<i64>,
    /// Accumulated closed-gap seconds (reopen accounting).
    /// Absent in older files = never reopened.
    #[serde(default)]
    closed_gap_secs: i64,
    #[serde(default)]
    notes: String,
}

fn default_cash_seats() -> i64 {
    9
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CashSeatExport {
    id: i64,
    session_id: i64,
    player_id: i64,
    #[serde(default)]
    seat_no: Option<i64>,
    #[serde(default)]
    waitlist_pos: Option<i64>,
    status: String,
    joined_at: i64,
    #[serde(default)]
    left_at: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CashEntryExport {
    id: i64,
    session_id: i64,
    player_id: i64,
    kind: String,
    amount_cents: i64,
    #[serde(default)]
    chips: Option<i64>,
    #[serde(default)]
    note: String,
    #[serde(default)]
    voided_at: Option<i64>,
    created_at: i64,
    /// Edit audit trail; absent in older files = unedited.
    #[serde(default)]
    edited_at: Option<i64>,
    #[serde(default)]
    original_amount_cents: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreditExport {
    settings: crate::credit::CreditSettings,
    accounts: Vec<CreditAccountExport>,
    transactions: Vec<CreditTxnExport>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreditAccountExport {
    player_id: i64,
    credit_limit_cents: Option<i64>,
    // Read legacy exports, but never apply or re-export buy-in counts.
    #[serde(rename = "cash_buyins_paid", default, skip_serializing)]
    _legacy_cash_count: Option<i64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreditTxnExport {
    id: i64,
    player_id: i64,
    kind: String,
    amount_cents: i64,
    #[serde(default)]
    note: String,
    #[serde(default)]
    tournament_id: Option<i64>,
    #[serde(default)]
    reverses_id: Option<i64>,
    #[serde(default)]
    interest_through_at: Option<i64>,
    created_at: i64,
    #[serde(default)]
    recorded_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SoundExport {
    id: i64,
    name: String,
    content_type: String,
    data_base64: String,
    #[serde(default)]
    created_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BrandingExport {
    content_type: String,
    data_base64: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    tournament: db::Tournament,
    levels: Vec<db::Level>,
    entries: Vec<Entry>,
    results: Vec<Finish>,
    bounty_events: Vec<Bounty>,
    arrivals: Vec<Arrival>,
}

// One explicit field list for reading and writing each ordered child table.
// No SQL identifiers come from the uploaded file. IDs are allocated locally.
macro_rules! records {
    ($record:ident, $table:ident, $($field:ident: $ty:ty $(= $def:literal)?),+ $(,)?) => {
        #[derive(Serialize,Deserialize)]
        #[serde(deny_unknown_fields)]
        // Defaults keep older export files importable when columns are added.
        struct $record { $(#[serde(default $(= $def)?)] $field: $ty),+ }
        impl $record {
            fn load(conn:&Connection,id:i64)->rusqlite::Result<Vec<Self>> {
                let columns=[$(stringify!($field)),+].join(",");
                let mut stmt=conn.prepare_cached(&format!(
                    "SELECT {columns} FROM {} WHERE tournament_id=?1 ORDER BY id",stringify!($table)))?;
                let rows=stmt.query_map([id],|r|Ok(Self{$($field:r.get(stringify!($field))?),+}))?;
                rows.collect()
            }
            fn save(&self,conn:&Connection,id:i64)->rusqlite::Result<()>{
                let columns=["tournament_id",$(stringify!($field)),+];
                let sql=format!("INSERT INTO {} ({}) VALUES ({})",stringify!($table),columns.join(","),vec!["?";columns.len()].join(","));
                conn.prepare_cached(&sql)?.execute(params![id,$(self.$field),+])?;
                Ok(())
            }
        }
    }
}
fn minus_one() -> i64 {
    -1
}
// surrendered_bounty_cents and event_credit_cents are Option so
// files exported before those features (field absent) can be told
// apart from a recorded zero and backfilled on restore.
records!(Entry, entries, player_id:i64, kind:String, amount_cents:i64, chips:i64,
    surrendered_bounty_cents:Option<i64>, event_credit_cents:Option<i64>, created_at:i64);
records!(Finish, results, player_id:i64, alive:bool, finish_position:Option<i64>,
    payout_cents:i64, bounty_cents:i64, points:f64, eliminated_by_player_id:Option<i64>,
    busted_at:Option<i64>, seat:i64, head_cents:i64, bust_order:i64,
    chip_count:i64, deal_payout_cents:i64 = "minus_one",
    prize_paid:bool, bounty_paid_cents:i64, cash_paid_revision:i64);
records!(Bounty, bounty_events, hunter_player_id:i64, victim_player_id:i64,
    amount_cents:i64, carried_cents:i64, created_at:i64);
records!(Arrival, arrivals, player_id:i64, waiting:bool);

#[derive(Deserialize)]
pub struct Selection {
    scope: String,
    id: Option<i64>,
}

#[cfg(test)]
fn archive(conn: &Connection, selection: Selection) -> Result<Archive, ApiError> {
    Ok(archive_snapshot(conn, selection, crate::modules::Modules::default())?.into_archive())
}

/// Snapshot rows under the caller's lock/connection; the logo and
/// sounds are returned raw so base64 encoding (and JSON
/// serialization by the caller) happen after the lock is released.
struct Snapshot {
    data: Archive,
    logo: Option<(Vec<u8>, String)>,
    sounds: Vec<super::sounds::SoundRow>,
}

impl Snapshot {
    fn into_archive(mut self) -> Archive {
        if let Some((bytes, content_type)) = self.logo {
            self.data.branding = Some(BrandingExport {
                content_type,
                data_base64: super::branding::base64_encode(&bytes),
            });
        }
        self.data.sounds = self
            .sounds
            .into_iter()
            .map(|sound| SoundExport {
                id: sound.id,
                name: sound.name,
                content_type: sound.content_type,
                data_base64: super::branding::base64_encode(&sound.data),
                created_at: sound.created_at,
            })
            .collect();
        self.data
    }
}

fn archive_snapshot(
    conn: &Connection,
    selection: Selection,
    modules: crate::modules::Modules,
) -> Result<Snapshot, ApiError> {
    let mut data = Archive {
        format: FORMAT.into(),
        version: VERSION,
        exported_at: db::now_secs(),
        players: vec![],
        profiles: vec![],
        seasons: vec![],
        tournaments: vec![],
        branding: None,
        sounds: vec![],
        credit: None,
        cash: None,
        settlements: vec![],
        settlement_checklists: vec![],
        event_credit_adjustments: vec![],
        event_credit_complete: None,
    };
    let scope = selection.scope.as_str();
    let id = selection.id;
    let selected = |key| id.is_none_or(|v| v == key);
    if !matches!(
        scope,
        "all" | "players" | "profiles" | "seasons" | "tournaments" | "season"
    ) || (scope == "season" && id.is_none())
        || (scope == "all" && id.is_some())
    {
        return Err(bad("Choose an export scope"));
    }
    // A scope that is entirely a disabled module's data is an
    // error, not an empty file; "all" simply omits disabled
    // modules' sections (see below).
    if matches!(scope, "profiles" | "tournaments" | "season") && !modules.tournaments {
        return Err(bad(
            "The tournaments module is disabled; enable it (--tournaments) to export this",
        ));
    }
    if matches!(scope, "seasons" | "season") && !modules.seasons_effective() {
        return Err(bad(
            "The seasons module is disabled; enable it (--seasons, with tournaments) to export this",
        ));
    }
    let mut players = HashSet::new();
    let mut profiles = HashSet::new();
    let mut seasons = HashSet::new();
    if modules.tournaments && matches!(scope, "all" | "tournaments" | "season") {
        for tournament in db::list_tournaments(conn).map_err(internal)? {
            let tid = tournament.id;
            if (scope == "season" && tournament.season_id != id)
                || (scope == "tournaments" && !selected(tid))
            {
                continue;
            }
            let mut tournament = tournament;
            if !modules.seasons_effective() {
                // Seasons omitted from the file; the link must not
                // dangle into a section that is not travelling.
                tournament.season_id = None;
            }
            let event = Event {
                levels: db::tournament_levels(conn, tid).map_err(internal)?,
                entries: Entry::load(conn, tid)?,
                results: Finish::load(conn, tid)?,
                bounty_events: Bounty::load(conn, tid)?,
                arrivals: Arrival::load(conn, tid)?,
                tournament,
            };
            players.extend(event.results.iter().map(|p| p.player_id));
            players.extend(event.arrivals.iter().map(|p| p.player_id));
            profiles.extend(event.tournament.profile_id);
            seasons.extend(event.tournament.season_id);
            data.tournaments.push(event);
        }
    }
    if matches!(scope, "all" | "players") || !players.is_empty() {
        data.players = db::list_players(conn, true)
            .map_err(internal)?
            .into_iter()
            .filter(|p| {
                players.contains(&p.id) || (matches!(scope, "all" | "players") && selected(p.id))
            })
            .collect();
    }
    if modules.tournaments && (matches!(scope, "all" | "profiles") || !profiles.is_empty()) {
        data.profiles = db::list_profiles(conn)
            .map_err(internal)?
            .into_iter()
            .filter(|p| {
                profiles.contains(&p.id) || (matches!(scope, "all" | "profiles") && selected(p.id))
            })
            .collect();
    }
    if modules.seasons_effective()
        && (matches!(scope, "all" | "seasons" | "season") || !seasons.is_empty())
    {
        data.seasons = db::list_seasons(conn)
            .map_err(internal)?
            .into_iter()
            .filter(|p| {
                seasons.contains(&p.id)
                    || (matches!(scope, "all" | "seasons" | "season") && selected(p.id))
            })
            .collect();
    }
    let logo = if scope == "all" {
        super::branding::get_logo(conn)
            .map_err(internal)?
            .map(|(bytes, content_type, _)| (bytes, content_type))
    } else {
        None
    };
    if id.is_some()
        && data.players.is_empty()
        && data.profiles.is_empty()
        && data.seasons.is_empty()
        && data.tournaments.is_empty()
    {
        return Err(not_found("Export selection no longer exists"));
    }
    // Sounds: the whole library for "all", otherwise just the ones
    // the exported profiles/tournaments assign to events, so their
    // assignments resolve on the importing install.
    let referenced: HashSet<i64> = data
        .profiles
        .iter()
        .flat_map(|p| p.settings.options.sounds.assigned_ids())
        .chain(
            data.tournaments
                .iter()
                .flat_map(|e| e.tournament.settings.options.sounds.assigned_ids()),
        )
        .collect();
    let sounds = if modules.tournaments && (scope == "all" || !referenced.is_empty()) {
        super::sounds::list_sounds(conn)
            .map_err(internal)?
            .into_iter()
            .filter(|s| scope == "all" || referenced.contains(&s.id))
            .collect()
    } else {
        Vec::new()
    };
    if modules.credit && matches!(scope, "all" | "players") {
        let exported_tournaments: HashSet<i64> =
            data.tournaments.iter().map(|e| e.tournament.id).collect();
        let mut accounts = Vec::new();
        let mut transactions = Vec::new();
        for player in &data.players {
            let account = super::credit::load_account(conn, player.id)?;
            // Only export an account row when it carries settings;
            // a default account is recreated implicitly on import.
            if account.credit_limit_cents.is_some() {
                accounts.push(CreditAccountExport {
                    player_id: player.id,
                    credit_limit_cents: account.credit_limit_cents,
                    _legacy_cash_count: None,
                });
            }
            for txn in super::credit::load_txns(conn, player.id)? {
                transactions.push(CreditTxnExport {
                    id: txn.id,
                    player_id: player.id,
                    kind: txn.kind,
                    amount_cents: txn.amount_cents,
                    note: txn.note,
                    // Only reference tournaments that travel in the file.
                    tournament_id: txn
                        .tournament_id
                        .filter(|id| exported_tournaments.contains(id)),
                    reverses_id: txn.reverses_id,
                    interest_through_at: txn.interest_through_at,
                    created_at: txn.created_at,
                    recorded_at: txn.recorded_at,
                });
            }
        }
        data.credit = Some(CreditExport {
            settings: super::credit::load_settings(conn)?,
            accounts,
            transactions,
        });
    }
    if modules.tournaments && matches!(scope, "all" | "tournaments" | "season") {
        // Accruals travel on the exported entries, so the
        // adjustments that spend them must travel too, or a
        // partial export imported elsewhere would resurrect
        // already-redeemed credit. All-data carries every
        // adjustment; a tournament/season export carries the
        // full adjustment history of each player who accrued
        // in an exported tournament (any status) — enough that
        // the exported accrual can never be spent twice, though
        // it may under-transfer credit funded elsewhere or be
        // refused where redemptions outrun local credit.
        data.event_credit_complete = Some(true);
        let exported_players: HashSet<i64> = data.players.iter().map(|p| p.id).collect();
        let accrued_players: HashSet<i64> = data
            .tournaments
            .iter()
            .flat_map(|event| &event.entries)
            .filter(|entry| entry.event_credit_cents.unwrap_or(0) > 0)
            .map(|entry| entry.player_id)
            .collect();
        let mut stmt = conn
            .prepare(
                "SELECT id, player_id, kind, amount_cents, note, created_at \
                 FROM event_credit_adjustments ORDER BY id",
            )
            .map_err(|e| internal(e.into()))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(EventCreditAdjustmentExport {
                    id: r.get(0)?,
                    player_id: r.get(1)?,
                    kind: r.get(2)?,
                    amount_cents: r.get(3)?,
                    note: r.get(4)?,
                    created_at: r.get(5)?,
                })
            })
            .map_err(|e| internal(e.into()))?;
        for row in rows {
            let row = row.map_err(|e| internal(e.into()))?;
            if exported_players.contains(&row.player_id)
                && (scope == "all" || accrued_players.contains(&row.player_id))
            {
                data.event_credit_adjustments.push(row);
            }
        }
    }
    if modules.cash && scope == "all" {
        let exported_tournaments: HashSet<i64> =
            data.tournaments.iter().map(|e| e.tournament.id).collect();
        let exported_seasons: HashSet<i64> = data.seasons.iter().map(|s| s.id).collect();
        data.cash = Some(CashExport {
            sessions: super::cash::load_sessions(conn)?
                .into_iter()
                .map(|s| CashSessionExport {
                    portable_id: s.portable_id,
                    id: s.id,
                    name: s.name,
                    stakes_label: s.stakes_label,
                    small_blind_cents: s.small_blind_cents,
                    big_blind_cents: s.big_blind_cents,
                    min_buyin_cents: s.min_buyin_cents,
                    max_buyin_cents: s.max_buyin_cents,
                    seats: s.seats,
                    status: s.status,
                    // Only reference tournaments that travel in the file.
                    tournament_id: s
                        .tournament_id
                        .filter(|id| exported_tournaments.contains(id)),
                    // Only reference seasons that travel in the file.
                    season_id: s.season_id.filter(|id| exported_seasons.contains(id)),
                    opened_at: s.opened_at,
                    closed_at: s.closed_at,
                    counted_chips_cents: s.counted_chips_cents,
                    close_discrepancy_cents: s.close_discrepancy_cents,
                    closed_gap_secs: s.closed_gap_secs,
                    notes: s.notes,
                })
                .collect(),
            seats: super::cash::load_all_seats(conn)?
                .into_iter()
                .map(|s| CashSeatExport {
                    id: s.id,
                    session_id: s.session_id,
                    player_id: s.player_id,
                    seat_no: s.seat_no,
                    waitlist_pos: s.waitlist_pos,
                    status: s.status,
                    joined_at: s.joined_at,
                    left_at: s.left_at,
                })
                .collect(),
            entries: super::cash::load_all_entries(conn)?
                .into_iter()
                .map(|e| CashEntryExport {
                    id: e.id,
                    session_id: e.session_id,
                    player_id: e.player_id,
                    kind: e.kind,
                    amount_cents: e.amount_cents,
                    chips: e.chips,
                    note: e.note,
                    voided_at: e.voided_at,
                    created_at: e.created_at,
                    edited_at: e.edited_at,
                    original_amount_cents: e.original_amount_cents,
                })
                .collect(),
        });
    }
    // Settle-up checklists travel when their source is in the
    // file, and only for source modules that are enabled (a
    // disabled module's data is omitted, like its section
    // above). A mixed checklist belongs to its tournament, so
    // it travels whenever the tournament does — all-data,
    // tournament and season exports alike — whether or not any
    // session it aggregated is still linked (or in the file at
    // all; the header snapshot below then simply names fewer
    // sessions). Gating it on a still-linked exported session
    // silently dropped the paid checklist after a routine
    // unlink, resurrecting the night as unsettled on restore.
    // Players a travelling checklist references — above all a
    // host who did not play, so a tournament-scope export would
    // otherwise drop the whole checklist silently — are added
    // to the file's roster.
    if modules.cash || modules.tournaments {
        let exported_tournaments: HashSet<i64> =
            data.tournaments.iter().map(|e| e.tournament.id).collect();
        let exported_sessions: HashSet<i64> = data
            .cash
            .as_ref()
            .map(|cash| cash.sessions.iter().map(|s| s.id).collect())
            .unwrap_or_default();
        let source_travels = |kind: &str, source_id: i64, tournament_id: Option<i64>| match kind {
            "cash" => modules.cash && exported_sessions.contains(&source_id),
            "tournament" => modules.tournaments && exported_tournaments.contains(&source_id),
            // Unattributed legacy rows (tournament_id 0/NULL, or
            // not matching the source) never travel.
            "mixed" => {
                modules.mixed_effective()
                    && tournament_id == Some(source_id)
                    && exported_tournaments.contains(&source_id)
            }
            _ => false,
        };
        let rows: Vec<_> = super::settle::load_all_settlements(conn)?
            .into_iter()
            .filter(|row| source_travels(&row.source_kind, row.source_id, row.tournament_id))
            .collect();
        let headers: Vec<_> = super::settle::load_all_checklists(conn)?
            .into_iter()
            .filter(|header| {
                source_travels(&header.source_kind, header.source_id, header.tournament_id)
            })
            .collect();
        let mut exported_players: HashSet<i64> = data.players.iter().map(|p| p.id).collect();
        let referenced: HashSet<i64> = rows
            .iter()
            .flat_map(|row| {
                [
                    Some(row.from_player_id),
                    Some(row.to_player_id),
                    row.host_player_id,
                ]
                .into_iter()
                .flatten()
            })
            .chain(headers.iter().filter_map(|header| header.host_player_id))
            .collect();
        let missing: Vec<i64> = referenced.difference(&exported_players).copied().collect();
        if !missing.is_empty() {
            // Deterministic order: roster order, appended after
            // the players the scope itself selected.
            for player in db::list_players(conn, true).map_err(internal)? {
                if missing.contains(&player.id) {
                    exported_players.insert(player.id);
                    data.players.push(player);
                }
            }
        }
        // The credit-ledger pair only travels when the credit
        // section does (all/players scope with the module on).
        // A row recorded in a ledger that is not in the file
        // must not arrive claiming to be recorded — record-credit
        // would be refused forever on the importing install,
        // with no ledger entries to show for it — so the
        // recorded state is cleared here and the transfer can
        // be recorded there. Re-importing into this install
        // keeps the local recorded state (merge never
        // downgrades it).
        let exported_credit_txns: HashSet<i64> = data
            .credit
            .as_ref()
            .map(|credit| credit.transactions.iter().map(|txn| txn.id).collect())
            .unwrap_or_default();
        data.settlements = rows
            .into_iter()
            .filter(|row| {
                exported_players.contains(&row.from_player_id)
                    && exported_players.contains(&row.to_player_id)
                    && row
                        .host_player_id
                        .is_none_or(|host| exported_players.contains(&host))
            })
            .map(|row| {
                let pair_travels = matches!(
                    (row.credit_repayment_txn_id, row.credit_withdrawal_txn_id),
                    (Some(a), Some(b))
                        if exported_credit_txns.contains(&a)
                            && exported_credit_txns.contains(&b)
                );
                SettlementExport {
                    id: row.id,
                    source_kind: row.source_kind,
                    source_id: row.source_id,
                    mode: row.mode,
                    host_player_id: row.host_player_id,
                    absorb_residual: row.absorb_residual,
                    from_player_id: row.from_player_id,
                    to_player_id: row.to_player_id,
                    amount_cents: row.amount_cents,
                    paid_at: row.paid_at,
                    paid_changed_at: row.paid_changed_at,
                    credit_recorded_at: pair_travels.then_some(row.credit_recorded_at).flatten(),
                    tournament_id: row.tournament_id,
                    credit_repayment_txn_id: pair_travels
                        .then_some(row.credit_repayment_txn_id)
                        .flatten(),
                    credit_withdrawal_txn_id: pair_travels
                        .then_some(row.credit_withdrawal_txn_id)
                        .flatten(),
                    created_at: row.created_at,
                }
            })
            .collect();
        data.settlement_checklists = headers
            .into_iter()
            .filter(|header| {
                header
                    .host_player_id
                    .is_none_or(|host| exported_players.contains(&host))
            })
            .map(|header| ChecklistExport {
                cash_session_ids: if header.source_kind == "mixed" {
                    header
                        .cash_session_ids
                        .iter()
                        .copied()
                        .filter(|id| exported_sessions.contains(id))
                        .collect()
                } else {
                    Vec::new()
                },
                source_kind: header.source_kind,
                source_id: header.source_id,
                mode: header.mode,
                host_player_id: header.host_player_id,
                absorb_residual: header.absorb_residual,
                tournament_id: header.tournament_id,
                generated_at: header.generated_at,
            })
            .collect();
    }
    Ok(Snapshot { data, logo, sounds })
}

/// A second connection to the same database file, for read-only
/// bulk work that must not hold the global DB mutex: export
/// snapshots and the import-preview VACUUM. Import *apply* never
/// uses it (see `import`). WAL lets the main connection proceed
/// during these reads; busy_timeout makes a reader queue briefly
/// instead of failing with SQLITE_BUSY.
fn second_connection(path: &str) -> Result<Connection, ApiError> {
    let conn = Connection::open(path).map_err(|e| internal(e.into()))?;
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA synchronous = FULL;",
    )
    .map_err(|e| internal(e.into()))?;
    Ok(conn)
}

pub async fn export(
    State(state): State<AppState>,
    Query(selection): Query<Selection>,
) -> Result<Response, ApiError> {
    let scope = selection.scope.clone();
    // Snapshot + encode + (later) serialize off the async workers;
    // with a file-backed DB the snapshot runs on a second connection
    // inside a read transaction, so the global mutex — and with it
    // the clock engine and every other request — is never held for
    // the duration of a large export.
    let job_state = state.clone();
    let modules = state.modules;
    let data = tokio::task::spawn_blocking(move || -> Result<Archive, ApiError> {
        let snapshot = match &job_state.db_path {
            Some(path) => {
                let conn = second_connection(path)?;
                conn.execute_batch("BEGIN")
                    .map_err(|e| internal(e.into()))?;
                let snapshot = archive_snapshot(&conn, selection, modules);
                let _ = conn.execute_batch("ROLLBACK");
                snapshot?
            }
            None => archive_snapshot(&job_state.lock_db(), selection, modules)?,
        };
        Ok(snapshot.into_archive())
    })
    .await
    .map_err(|e| internal(e.into()))??;
    let attachment = format!(
        "attachment; filename=\"poker-clock-{scope}-{}.json\"",
        data.exported_at
    );
    Ok((
        [
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::CONTENT_DISPOSITION, attachment),
        ],
        Json(data),
    )
        .into_response())
}

#[derive(Default, Serialize)]
struct Counts {
    added: usize,
    matched: usize,
    /// Rows in the file that did not land (a seat conflict, a
    /// stale checklist version): reported, never counted as
    /// matched. The reason is named in `Report::skipped`.
    skipped: usize,
}

type IdMap = HashMap<i64, i64>;
fn mapped(map: &IdMap, id: i64) -> Result<i64, ApiError> {
    map.get(&id)
        .copied()
        .ok_or_else(|| bad(format!("Unresolved reference to ID {id} in file")))
}

// Match by content, never by a bare ID. Consume each match once so even
// two distinct people with identical roster fields survive a round trip.
fn merge<T: Serialize>(
    incoming: &[T],
    local: Vec<T>,
    counts: &mut Counts,
    insert: impl Fn(&T) -> Result<i64, ApiError>,
) -> Result<IdMap, ApiError> {
    fn key<T: Serialize>(record: &T) -> (i64, String) {
        let mut value = json!(record);
        let fields = value
            .as_object_mut()
            .expect("records serialize to JSON objects");
        let id = fields
            .remove("id")
            .and_then(|id| id.as_i64())
            .expect("records serialize with an integer id");
        // CSV rosters may omit creation times.
        fields.remove("created_at");
        (id, value.to_string())
    }
    let mut available: HashMap<String, Vec<i64>> = HashMap::new();
    for item in local {
        let (id, k) = key(&item);
        available.entry(k).or_default().push(id);
    }
    let mut ids = HashMap::new();
    for item in incoming {
        let (id, k) = key(item);
        if id <= 0 || ids.contains_key(&id) {
            return Err(bad("Duplicate or invalid record ID"));
        }
        let dest = if let Some(matches) = available.get_mut(&k).filter(|m| !m.is_empty()) {
            counts.matched += 1;
            let pos = matches.iter().position(|m| *m == id).unwrap_or(0);
            matches.swap_remove(pos)
        } else {
            counts.added += 1;
            insert(item)?
        };
        ids.insert(id, dest);
    }
    Ok(ids)
}

/// Merge the roster. A player edited after exporting must still
/// match on re-import of the stale file: exact-content matching
/// alone inserted them as a duplicate, and their credit rows
/// then re-inserted under the duplicate, doubling the ledger
/// (H1, Dec 23 audit). Matching passes, each consuming local
/// records once so distinct people who share a name (or even
/// every roster field) survive:
///
/// 1. portable identity — survives any field change, renames
///    included (exports from before it existed carry none);
/// 2. exact roster content for files without portable IDs, ignoring
///    creation time (the historical behaviour, CSV rosters included);
/// 3. legacy identity for old files: normalized name, nickname
///    and creation time, only when that identity is unambiguous
///    on both sides and the portable identities do not prove
///    the two records are different people.
///
/// Local details always win over the file's. A remaining player
/// who would be inserted beside a same-name local player while
/// carrying credit rows identical to that player's is refused:
/// that is the stale-file double-credit shape with no identity
/// left to match on, and importing it would create money.
fn merge_players(
    tx: &Connection,
    incoming: &[db::Player],
    credit: Option<&CreditExport>,
    event_adjustments: Option<&[EventCreditAdjustmentExport]>,
    report: &mut Report,
) -> Result<IdMap, ApiError> {
    fn normalized(value: &str) -> String {
        value
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    }
    fn content(player: &db::Player) -> String {
        json!([
            player.name,
            player.nickname,
            player.email,
            player.notes,
            player.payment_method,
            player.payment_handle,
            player.active
        ])
        .to_string()
    }
    let local = db::list_players(tx, true).map_err(internal)?;
    let mut ids = IdMap::new();
    let mut consumed: HashSet<i64> = HashSet::new();
    let mut remaining: Vec<&db::Player> = Vec::new();
    // Players matched by identity whose file details differ from
    // the local record kept, for one aggregated preview note.
    let mut kept_local: Vec<String> = Vec::new();
    for player in incoming {
        if player.id <= 0 || ids.contains_key(&player.id) {
            return Err(bad("Duplicate or invalid record ID"));
        }
        ids.insert(player.id, 0);
        remaining.push(player);
    }
    let mut take = |ids: &mut IdMap,
                    consumed: &mut HashSet<i64>,
                    player: &db::Player,
                    matched: &db::Player,
                    by_identity: bool| {
        consumed.insert(matched.id);
        ids.insert(player.id, matched.id);
        report.players.matched += 1;
        if by_identity && content(player) != content(matched) {
            kept_local.push(matched.name.clone());
        }
    };
    // Pass 1: portable identity.
    let portable: HashMap<&str, &db::Player> = local
        .iter()
        .filter(|p| !p.portable_id.is_empty())
        .map(|p| (p.portable_id.as_str(), p))
        .collect();
    remaining.retain(|player| {
        match portable
            .get(player.portable_id.as_str())
            .filter(|_| !player.portable_id.is_empty())
            .filter(|matched| !consumed.contains(&matched.id))
        {
            Some(matched) => {
                take(&mut ids, &mut consumed, player, matched, true);
                false
            }
            None => true,
        }
    });
    // Pass 2: only legacy files lack portable identities. A known ID
    // left after pass 1 is a distinct person, even if every field
    // matches. Matching by name here loses the incoming ID forever.
    let mut same_details = 0;
    let mut by_content: HashMap<String, Vec<&db::Player>> = HashMap::new();
    for player in local.iter().filter(|p| !consumed.contains(&p.id)) {
        by_content.entry(content(player)).or_default().push(player);
    }
    remaining.retain(|player| match by_content.get_mut(&content(player)) {
        Some(matches) if !matches.is_empty() => {
            if !player.portable_id.is_empty() {
                same_details += 1;
                return true;
            }
            let pos = matches.iter().position(|m| m.id == player.id).unwrap_or(0);
            let matched = matches.swap_remove(pos);
            take(&mut ids, &mut consumed, player, matched, false);
            false
        }
        _ => true,
    });
    if same_details > 0 {
        report.notes.push(format!("{same_details} new player(s) have identical details to local players but distinct portable IDs. Review their records before importing."));
    }
    // Pass 3: legacy identity, unambiguous on both sides.
    let identity = |player: &db::Player| {
        (
            normalized(&player.name),
            normalized(&player.nickname),
            player.created_at,
        )
    };
    let mut incoming_counts: HashMap<_, usize> = HashMap::new();
    for player in &remaining {
        if player.created_at > 0 {
            *incoming_counts.entry(identity(player)).or_default() += 1;
        }
    }
    let mut local_by_identity: HashMap<_, Vec<&db::Player>> = HashMap::new();
    for player in local.iter().filter(|p| !consumed.contains(&p.id)) {
        if player.created_at > 0 {
            local_by_identity
                .entry(identity(player))
                .or_default()
                .push(player);
        }
    }
    remaining.retain(|player| {
        if !player.portable_id.is_empty()
            || player.created_at <= 0
            || incoming_counts.get(&identity(player)) != Some(&1)
        {
            return true;
        }
        match local_by_identity.get(&identity(player)) {
            Some(matches) if matches.len() == 1 => {
                let matched = matches[0];
                take(&mut ids, &mut consumed, player, matched, true);
                false
            }
            _ => true,
        }
    });
    if !kept_local.is_empty() {
        let examples = kept_local
            .iter()
            .take(3)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        report.notes.push(format!(
            "{} player(s) in the file matched an existing player despite \
             different details ({examples}); kept the local details",
            kept_local.len()
        ));
    }
    // Double-credit guard for whoever is left: identical credit
    // rows already held by a same-name local player mean this
    // insert would duplicate that ledger under a second record.
    // Both ledgers are checked, tuples namespaced by ledger so
    // a host row can never collide with an event-credit row.
    let host_txns: &[CreditTxnExport] = credit.map_or(&[], |c| &c.transactions);
    let event_txns: &[EventCreditAdjustmentExport] = event_adjustments.unwrap_or(&[]);
    if !remaining.is_empty() && (!host_txns.is_empty() || !event_txns.is_empty()) {
        let name_key =
            |player: &db::Player| (normalized(&player.name), normalized(&player.nickname));
        type LedgerTuple = (&'static str, String, i64, i64, String);
        let mut held: HashMap<_, HashSet<LedgerTuple>> = HashMap::new();
        if !host_txns.is_empty() {
            let local_txns = super::credit::load_all_txns(tx)?;
            for player in &local {
                if let Some(rows) = local_txns.get(&player.id) {
                    held.entry(name_key(player))
                        .or_default()
                        .extend(rows.iter().map(|row| {
                            (
                                "host",
                                row.kind.clone(),
                                row.amount_cents,
                                row.created_at,
                                row.note.clone(),
                            )
                        }));
                }
            }
        }
        if !event_txns.is_empty() {
            let mut stmt = tx.prepare(
                "SELECT player_id, kind, amount_cents, created_at, note \
                 FROM event_credit_adjustments",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            let names: HashMap<i64, _> = local.iter().map(|p| (p.id, name_key(p))).collect();
            for row in rows {
                let (player_id, kind, amount, created_at, note) = row?;
                if let Some(key) = names.get(&player_id) {
                    held.entry(key.clone())
                        .or_default()
                        .insert(("event", kind, amount, created_at, note));
                }
            }
        }
        let mut incoming_txns: HashMap<i64, Vec<LedgerTuple>> = HashMap::new();
        for txn in host_txns {
            incoming_txns.entry(txn.player_id).or_default().push((
                "host",
                txn.kind.clone(),
                txn.amount_cents,
                txn.created_at,
                txn.note.clone(),
            ));
        }
        for adj in event_txns {
            incoming_txns.entry(adj.player_id).or_default().push((
                "event",
                adj.kind.clone(),
                adj.amount_cents,
                adj.created_at,
                adj.note.clone(),
            ));
        }
        for player in &remaining {
            let mut ledgers: Vec<&str> = Vec::new();
            if let (Some(rows), Some(existing)) =
                (incoming_txns.get(&player.id), held.get(&name_key(player)))
            {
                for row in rows {
                    if existing.contains(row) && !ledgers.contains(&row.0) {
                        ledgers.push(row.0);
                    }
                }
            }
            if !ledgers.is_empty() {
                let which = ledgers
                    .iter()
                    .map(|ledger| match *ledger {
                        "host" => "host credit",
                        _ => "event credit",
                    })
                    .collect::<Vec<_>>()
                    .join(" and ");
                return Err(bad(format!(
                    "Player “{}” in the file looks like the existing player \
                     with that name, and importing would duplicate {which} \
                     ledger entries. If they are the same person, import a \
                     fresh export; if they are different people, give one \
                     of them a distinct nickname first.",
                    player.name
                )));
            }
        }
    }
    for player in remaining {
        if player.name.trim().is_empty() {
            return Err(bad("Player name is required"));
        }
        tx.execute(
            "INSERT INTO players (name,nickname,email,notes,payment_method,payment_handle,active,created_at,portable_id) \
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,COALESCE(NULLIF(?9,''),lower(hex(randomblob(16)))))",
            params![
                player.name,
                player.nickname,
                player.email,
                player.notes,
                player.payment_method,
                player.payment_handle,
                player.active,
                player.created_at,
                player.portable_id
            ],
        )?;
        report.players.added += 1;
        ids.insert(player.id, tx.last_insert_rowid());
    }
    Ok(ids)
}

/// Event-credit accrual restored (or held back) by one
/// tournament, classified by tournament status so the report
/// can tell vested credit (finished) from pending credit
/// (scheduled/running/paused) and cancelled accrual, which
/// never vests. `excluded` is accrual deliberately zeroed on
/// restore (a changed-as-copy duplicate, or a file declaring
/// its adjustment history incomplete).
#[derive(Default, Clone, Copy)]
struct AccrualTotals {
    vested_cents: i64,
    pending_cents: i64,
    cancelled_cents: i64,
    excluded_cents: i64,
}

impl AccrualTotals {
    fn restored_cents(&self) -> i64 {
        self.vested_cents
            .saturating_add(self.pending_cents)
            .saturating_add(self.cancelled_cents)
    }
    fn add(&mut self, other: AccrualTotals) {
        self.vested_cents = self.vested_cents.saturating_add(other.vested_cents);
        self.pending_cents = self.pending_cents.saturating_add(other.pending_cents);
        self.cancelled_cents = self.cancelled_cents.saturating_add(other.cancelled_cents);
        self.excluded_cents = self.excluded_cents.saturating_add(other.excluded_cents);
    }
}

/// Accrual one file entry carries, applying the same legacy
/// backfill `Event::restore` writes (older files recorded no
/// per-entry accrual; the settings slice defaults to 0 for
/// files from before event credit existed).
fn entry_accrual_cents(entry: &Entry, settings: &Settings) -> i64 {
    entry.event_credit_cents.unwrap_or(
        if matches!(entry.kind.as_str(), "buyin" | "reentry" | "surrender") {
            settings.event_credit_cents
        } else {
            0
        },
    )
}

/// Gross accrual in one file tournament, by file player ID.
fn file_accrual_by_player(event: &Event) -> HashMap<i64, i64> {
    let mut totals: HashMap<i64, i64> = HashMap::new();
    for entry in &event.entries {
        let accrual = entry_accrual_cents(entry, &event.tournament.settings);
        if accrual != 0 {
            let total = totals.entry(entry.player_id).or_default();
            *total = total.saturating_add(accrual);
        }
    }
    totals
}

impl Event {
    /// Restore one tournament. With `zero_event_credit` the
    /// entries land with accruals zeroed (reported as excluded)
    /// so the copy can never re-mint credit the original
    /// already granted. Returns the new tournament ID and the
    /// accrual restored/excluded per local player.
    fn restore(
        &mut self,
        conn: &Connection,
        exported: i64,
        players: &IdMap,
        profiles: &IdMap,
        seasons: &IdMap,
        zero_event_credit: bool,
    ) -> Result<(i64, HashMap<i64, AccrualTotals>), ApiError> {
        let t = &mut self.tournament;
        let profile = t.profile_id.map(|i| mapped(profiles, i)).transpose()?;
        let season = t.season_id.map(|i| mapped(seasons, i)).transpose()?;
        if t.name.trim().is_empty()
            || t.current_level < 1
            || t.current_level as usize > self.levels.len()
            || !matches!(
                t.status.as_str(),
                "scheduled" | "running" | "paused" | "cancelled" | "finished"
            )
        {
            return Err(bad("Invalid tournament name, status or current level"));
        }
        let (settings, levels) = tournament_structure(
            &Value::Null,
            t.settings.clone(),
            std::mem::take(&mut self.levels),
        )?;
        if t.status == "running" {
            let end = t
                .level_ends_at
                .ok_or_else(|| bad("Running clock has no end time"))?;
            let remaining = end.saturating_sub(exported);
            if !(0..=limits::MAX_LEVEL_DURATION_SECS).contains(&remaining) {
                return Err(bad("Invalid running clock end time"));
            }
            t.status = "paused".into();
            t.paused_remaining_secs = Some(remaining);
            t.level_ends_at = None;
        }
        if t.status == "paused"
            && !matches!(
                t.paused_remaining_secs,
                Some(0..=limits::MAX_LEVEL_DURATION_SECS)
            )
        {
            return Err(bad("Invalid paused clock duration"));
        }
        let tid = insert_tournament(conn)
            .maybe_profile_id(profile)
            .maybe_season_id(season)
            .name(&t.name)
            .scheduled_at(&t.scheduled_at)
            .settings(&settings)
            .levels(&levels)
            .created_at(t.created_at)
            .call()?;
        conn.execute("UPDATE tournaments SET status=?1,current_level=?2,paused_remaining_secs=?3,finished_at=?4,hand_for_hand=?5,h4h_hands=?6 WHERE id=?7",
            params![t.status,t.current_level,t.paused_remaining_secs,t.finished_at,t.hand_for_hand,t.h4h_hands,tid])?;
        let mut registered = HashSet::new();
        let mut seats = HashSet::new();
        let mut places = HashSet::new();
        let alive = self.results.iter().filter(|r| r.alive).count();
        let size = settings.options.seats_per_table;
        for row in &self.results {
            if !registered.insert(row.player_id)
                || row.finish_position.is_some_and(|p| p < 1)
                || row.head_cents < 0
                || row.bounty_cents < 0
                || row.bust_order < 0
                || (t.status == "finished"
                    && (row.alive
                        || row.finish_position.is_none()
                        || !places.insert(row.finish_position)))
                || (row.alive
                    && size > 0
                    && (row.seat == 0
                        || row.seat > (alive.div_ceil(size) * size) as i64
                        || !seats.insert(row.seat)))
                || (size == 0 && row.seat != 0)
            {
                return Err(bad("Invalid result, duplicate player, finish or seat"));
            }
        }
        let participant = |pid| {
            if registered.contains(&pid) {
                mapped(players, pid)
            } else {
                Err(bad("Tournament references an unregistered player"))
            }
        };
        let mut buyins = HashSet::new();
        let mut accruals: HashMap<i64, AccrualTotals> = HashMap::new();
        for e in &mut self.entries {
            if !matches!(
                e.kind.as_str(),
                "buyin" | "reentry" | "addon" | "rebuy" | "surrender"
            ) || (e.kind == "buyin" && !buyins.insert(e.player_id))
                || e.amount_cents < 0
                // Surrender entries record the net chip change, which
                // can be negative when the fresh stack is smaller.
                || (e.chips < 0 && e.kind != "surrender")
            {
                return Err(bad("Invalid entry or duplicate buy-in"));
            }
            // Older exports recorded no accrual; backfill the
            // settings slice (0 before event credit existed).
            let file_accrual = entry_accrual_cents(e, &settings);
            e.event_credit_cents = Some(if zero_event_credit { 0 } else { file_accrual });
            if e.surrendered_bounty_cents.is_none() {
                // Older export: the surrendered head was not recorded.
                // Fixed bounties surrender exactly the standard head;
                // progressive heads had grown by an unrecorded amount,
                // so only the starting head value is restored.
                e.surrendered_bounty_cents = Some(if e.kind == "surrender" {
                    settings.bounty_cents
                } else {
                    0
                });
            }
            e.player_id = participant(e.player_id)?;
            if file_accrual != 0 {
                let totals = accruals.entry(e.player_id).or_default();
                if zero_event_credit {
                    totals.excluded_cents = totals.excluded_cents.saturating_add(file_accrual);
                } else {
                    match t.status.as_str() {
                        "finished" => {
                            totals.vested_cents = totals.vested_cents.saturating_add(file_accrual)
                        }
                        "cancelled" => {
                            totals.cancelled_cents =
                                totals.cancelled_cents.saturating_add(file_accrual)
                        }
                        _ => {
                            totals.pending_cents = totals.pending_cents.saturating_add(file_accrual)
                        }
                    }
                }
            }
            e.save(conn, tid)?;
        }
        if buyins != registered {
            return Err(bad("Each participant needs one buy-in"));
        }
        for r in &mut self.results {
            r.player_id = participant(r.player_id)?;
            r.eliminated_by_player_id = r.eliminated_by_player_id.map(participant).transpose()?;
            r.save(conn, tid)?;
        }
        for b in &mut self.bounty_events {
            if b.hunter_player_id == b.victim_player_id || b.amount_cents < 0 || b.carried_cents < 0
            {
                return Err(bad("Invalid bounty event"));
            }
            b.hunter_player_id = participant(b.hunter_player_id)?;
            b.victim_player_id = participant(b.victim_player_id)?;
            b.save(conn, tid)?;
        }
        if settings.options.mystery {
            let entries = state::aggregates(conn, tid).map_err(internal)?.entries();
            let draws = state::mystery_draws(conn, tid)?;
            let pool = state::remaining_prizes(t, entries, &draws).map_err(bad)?;
            let finished = t.status == "finished";
            let expected = if finished { 1 } else { alive as i64 };
            if pool.values().sum::<i64>() != expected
                || self.bounty_events.iter().any(|b| b.carried_cents != 0)
            {
                return Err(bad("Invalid mystery knockout count or carry"));
            }
            if finished {
                let mut cash = std::collections::HashMap::new();
                for (hunter, amount) in draws {
                    *cash.entry(hunter).or_insert(0i64) += amount;
                }
                for r in &self.results {
                    let prize = if r.finish_position == Some(1) {
                        pool.keys()
                            .next()
                            .copied()
                            .ok_or_else(|| bad("Invalid mystery payout"))?
                    } else {
                        0
                    };
                    if r.bounty_cents != cash.get(&r.player_id).copied().unwrap_or(0) + prize {
                        return Err(bad("Invalid mystery payout"));
                    }
                }
            }
        }
        let mut pending = HashSet::new();
        for a in &mut self.arrivals {
            if registered.contains(&a.player_id) || !pending.insert(a.player_id) {
                return Err(bad("Duplicate check-in or waiting player"));
            }
            a.player_id = mapped(players, a.player_id)?;
            a.save(conn, tid)?;
        }
        Ok((tid, accruals))
    }
}

/// One player's event-credit movement in an import preview /
/// report: balances before and after (from `balance_for`, so
/// they mean the same thing whatever the vesting rules are),
/// and what the file added, excluded or held back.
#[derive(Clone, Serialize)]
struct EventCreditChange {
    player: String,
    before_cents: i64,
    /// Accrual added by finished tournaments (vested).
    accrual_added_cents: i64,
    /// Accrual added by unfinished, non-cancelled tournaments.
    pending_added_cents: i64,
    /// Gross positive adjustments newly added.
    positive_adjustments_cents: i64,
    /// Gross negative adjustments newly added (signed).
    negative_adjustments_cents: i64,
    /// Accrual zeroed on restore (copy / incomplete file).
    excluded_accrual_cents: i64,
    /// Accrual in conflicting tournaments that did not land.
    held_accrual_cents: i64,
    delta_cents: i64,
    after_cents: i64,
    adjustments_matched: usize,
}

#[derive(Default, Serialize)]
struct Report {
    players: Counts,
    profiles: Counts,
    seasons: Counts,
    tournaments: Counts,
    sounds: Counts,
    credit_transactions: Counts,
    cash_sessions: Counts,
    cash_seats: Counts,
    cash_entries: Counts,
    settlements: Counts,
    event_credit_adjustments: Counts,
    event_credit_changes: Vec<EventCreditChange>,
    event_credit_warnings: Vec<String>,
    /// Applying needs the preview's digest confirmed back
    /// (`confirm_event_credit`): the file grants positive
    /// adjustments, lowers a balance, or is a legacy file
    /// whose missing adjustment history cannot be told apart
    /// from a complete one.
    event_credit_requires_confirmation: bool,
    /// Conflicting tournaments plus adjustments: adjustments
    /// were held back in preview and applying is refused.
    event_credit_held: bool,
    /// Deterministic digest of the event-credit changes and
    /// confirmation reasons, present when confirmation is
    /// required. Not a security signature — it only binds the
    /// confirmation to the preview the operator reviewed.
    event_credit_digest: Option<String>,
    credit_changes: Vec<Value>,
    credit_links: usize,
    payout_updates: usize,
    credit_warnings: Vec<String>,
    legacy_bounties: Vec<Value>,
    paused: usize,
    entries: usize,
    results: usize,
    bounties: usize,
    arrivals: usize,
    /// The file carries a club logo that will replace the current one.
    branding: bool,
    /// Tournaments already present with identical content; skipped.
    skipped: Vec<String>,
    /// Reconcile explanations the preview must show: stale rows
    /// kept local, seat conflicts, checklists kept local, credit
    /// recorded state cleared because the ledger did not travel.
    notes: Vec<String>,
    /// Tournaments whose identity (name, scheduled time, creation
    /// time) matches a local tournament but whose content differs.
    /// They are not imported (and credit transactions referencing
    /// them are not attached to the local tournament) unless the
    /// import is applied with `changed_as_copy`, in which case each
    /// is added as a separate copy and still listed here.
    conflicts: Vec<String>,
    /// Local IDs of tournaments added by an applied import, for
    /// broadcasting to watching screens. Not part of the API report.
    #[serde(skip)]
    added_tournament_ids: Vec<i64>,
}

/// Decoded, sniffed archive payloads that travel as base64.
struct Validated {
    legacy_bounties: Vec<Value>,
    branding: Option<(Vec<u8>, &'static str)>,
    sounds: Vec<DecodedSound>,
}

struct DecodedSound {
    id: i64,
    name: String,
    content_type: &'static str,
    data: Vec<u8>,
    created_at: i64,
}

/// Validate an archive completely *before* any database lock or
/// transaction: counts, string lengths, magnitude caps, clock-state
/// invariants, duplicate positions, entry caps, references, and the
/// branding logo / sounds (decode + sniff). Returns the decoded
/// logo and sounds.
///
/// This is the feeder fix for C4/C11: imported rows must satisfy the
/// same invariants the live code maintains, or state the rest of the
/// code assumes impossible gets in.
fn validate_archive(
    data: &Archive,
    modules: crate::modules::Modules,
) -> Result<Validated, ApiError> {
    if data.format != FORMAT || data.version != VERSION {
        return Err(bad(
            "Unsupported file. Choose a Poker Clock version 1 export.",
        ));
    }
    if data.players.is_empty()
        && data.profiles.is_empty()
        && data.seasons.is_empty()
        && data.tournaments.is_empty()
        && data.branding.is_none()
        && data.sounds.is_empty()
        && data.credit.is_none()
        && data.cash.is_none()
        && data.settlements.is_empty()
        && data.event_credit_adjustments.is_empty()
    {
        return Err(bad("The file contains no records"));
    }
    // Record caps gate with their module like validation below:
    // a disabled module's section is skipped wholesale, so its
    // size (within the request-body cap) must not fail the
    // sections that do land.
    if !limits::timestamp_ok(data.exported_at)
        || data.players.len() > limits::MAX_IMPORT_PLAYERS
        || (modules.tournaments && data.profiles.len() > limits::MAX_IMPORT_PROFILES)
        || (modules.seasons_effective() && data.seasons.len() > limits::MAX_IMPORT_SEASONS)
        || (modules.tournaments && data.tournaments.len() > limits::MAX_IMPORT_TOURNAMENTS)
        || (modules.tournaments && data.sounds.len() > limits::MAX_SOUNDS)
    {
        return Err(bad("The file contains too many records"));
    }
    let mut player_ids = HashSet::new();
    let mut player_portable_ids = HashSet::new();
    for p in &data.players {
        if p.id <= 0
            || !player_ids.insert(p.id)
            || (!p.portable_id.is_empty()
                && (p.portable_id.len() != 32
                    || !p
                        .portable_id
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                    || !player_portable_ids.insert(&p.portable_id)))
            || p.name.trim().is_empty()
            || !limits::timestamp_ok(p.created_at)
        {
            return Err(bad("Invalid or duplicate player in file"));
        }
        check_len(&p.name, limits::MAX_NAME_CHARS, "Player name")?;
        check_len(&p.nickname, limits::MAX_NAME_CHARS, "Player nickname")?;
        check_len(&p.email, limits::MAX_EMAIL_CHARS, "Player email")?;
        check_len(&p.notes, limits::MAX_NOTES_CHARS, "Player notes")?;
        if !crate::settle::PAYMENT_METHODS.contains(&p.payment_method.as_str()) {
            return Err(bad("Invalid payment method in file"));
        }
        check_len(
            &p.payment_handle,
            limits::MAX_PAYMENT_HANDLE_CHARS,
            "Player payment handle",
        )?;
    }
    // A disabled module's section is skipped wholesale at merge
    // time, so it is not validated here either — for every
    // module, uniformly. A cash-only install importing a file
    // whose tournament section is corrupt or legacy-invalid
    // still lands the players and cash; the skipped sections
    // are named in the report. IDs are still collected (without
    // duplicate checks) so references from enabled sections can
    // resolve or be dropped, never dangle.
    let profile_ids: HashSet<i64> = data.profiles.iter().map(|p| p.id).collect();
    let mut seen_profiles = HashSet::new();
    for p in &data.profiles {
        if !modules.tournaments {
            continue;
        }
        if p.id <= 0 || !seen_profiles.insert(p.id) {
            return Err(bad("Invalid or duplicate profile in file"));
        }
        check_len(&p.name, limits::MAX_NAME_CHARS, "Profile name")?;
        check_len(&p.notes, limits::MAX_NOTES_CHARS, "Profile notes")?;
        // Same settings/levels validation as the live profile API.
        tournament_structure(&json!(p), Settings::default(), Vec::new())?;
    }
    let season_ids: HashSet<i64> = data.seasons.iter().map(|season| season.id).collect();
    let mut seen_seasons = HashSet::new();
    for season in &data.seasons {
        if !modules.seasons_effective() {
            continue;
        }
        if season.id <= 0
            || !seen_seasons.insert(season.id)
            || season.name.trim().is_empty()
            || !(0..=limits::MAX_BEST_N_RESULTS).contains(&season.best_n_results)
        {
            return Err(bad("Invalid or duplicate season in file"));
        }
        check_len(&season.name, limits::MAX_NAME_CHARS, "Season name")?;
        check_len(&season.starts_on, limits::MAX_DATE_CHARS, "Season start")?;
        check_len(&season.ends_on, limits::MAX_DATE_CHARS, "Season end")?;
        if let Some(formula) = &season.points_formula {
            money::validate_points_formula(formula).map_err(bad)?;
        }
    }
    let tournament_ids: HashSet<i64> = data
        .tournaments
        .iter()
        .map(|event| event.tournament.id)
        .collect();
    let mut seen_tournaments = HashSet::new();
    let mut legacy_bounties = Vec::new();
    for event in &data.tournaments {
        if !modules.tournaments {
            continue;
        }
        let unpaid = validate_event(
            event,
            &player_ids,
            &profile_ids,
            &season_ids,
            modules.seasons_effective(),
        )?;
        if unpaid > 0 {
            legacy_bounties.push(json!({"name":event.tournament.name,"unawarded_cents":unpaid}));
        }
        if event.tournament.id <= 0 || !seen_tournaments.insert(event.tournament.id) {
            return Err(bad("Duplicate or invalid tournament ID"));
        }
    }
    // Credit data likewise: validated and applied only while
    // the credit module is enabled, skipped wholesale while
    // disabled, so a file from a credit-enabled install still
    // imports cleanly here.
    if modules.credit {
        if let Some(credit) = &data.credit {
            credit.settings.validate().map_err(bad)?;
            if credit.accounts.len() > limits::MAX_IMPORT_PLAYERS
                || credit.transactions.len() > limits::MAX_CREDIT_TRANSACTIONS
            {
                return Err(bad("The file contains too many credit records"));
            }
            let mut account_players = HashSet::new();
            for account in &credit.accounts {
                if !player_ids.contains(&account.player_id)
                    || !account_players.insert(account.player_id)
                    || account
                        .credit_limit_cents
                        .is_some_and(|l| !(0..=limits::MAX_AMOUNT_CENTS).contains(&l))
                {
                    return Err(bad("Invalid credit account in file"));
                }
            }
            let txn_ids: HashSet<i64> = credit.transactions.iter().map(|t| t.id).collect();
            if txn_ids.len() != credit.transactions.len() {
                return Err(bad("Duplicate credit transaction ID in file"));
            }
            // Reversal links must be structurally sound before any
            // insert: same player, not self, at most one reversal
            // per target, and the reversal must exactly offset its
            // target (that is what a void writes). Anything else
            // would let a crafted archive create money by voiding
            // the same entry twice.
            let by_id: std::collections::HashMap<i64, &CreditTxnExport> =
                credit.transactions.iter().map(|t| (t.id, t)).collect();
            let mut reversal_targets = HashSet::new();
            for txn in &credit.transactions {
                if let Some(target_id) = txn.reverses_id {
                    let Some(target) = by_id.get(&target_id) else {
                        return Err(bad("Invalid credit transaction in file"));
                    };
                    if target_id == txn.id
                        || target.reverses_id.is_some()
                        || txn.kind != "adjustment"
                        || target.player_id != txn.player_id
                        || !reversal_targets.insert(target_id)
                        || txn.amount_cents.checked_neg() != Some(target.amount_cents)
                    {
                        return Err(bad("Invalid credit transaction reversal in file"));
                    }
                }
            }
            // Keep the same five-minute clock tolerance as interactive
            // credit entries. A future deposit would pay off current debt.
            let latest = db::now_secs() + 300;
            for txn in &credit.transactions {
                if txn.created_at > latest || txn.recorded_at > latest {
                    return Err(bad("Credit transaction is dated in the future. Check the archive and server clock."));
                }
                // Sign must agree with kind (adjustments may go
                // either way), mirroring statement import: a
                // negative "deposit" would otherwise become an
                // interest-bearing principal lot, a positive
                // "interest" row free money.
                let sign_ok = match txn.kind.as_str() {
                    "deposit" | "repayment" => txn.amount_cents > 0,
                    "withdrawal" | "borrow" | "interest" => txn.amount_cents < 0,
                    "adjustment" => txn.amount_cents != 0,
                    _ => false,
                };
                if txn.id <= 0
                    || !player_ids.contains(&txn.player_id)
                    || !sign_ok
                    // Range comparison, not abs(): i64::MIN.abs()
                    // panics in debug and wraps past the cap in
                    // release.
                    || !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS)
                        .contains(&txn.amount_cents)
                    || !limits::timestamp_ok(txn.created_at)
                    || (txn.recorded_at != 0 && !limits::timestamp_ok(txn.recorded_at))
                    || txn.interest_through_at.is_some_and(|t| {
                        // Only interest postings carry a through-date,
                        // and it cannot be after the posting itself
                        // (a year-2100 through-date would suppress
                        // all future accrual).
                        txn.kind != "interest"
                            || !limits::timestamp_ok(t)
                            || t > txn.created_at
                    })
                    // With tournaments disabled the link is
                    // dropped at merge time, so it need not
                    // resolve inside the file.
                    || (modules.tournaments
                        && txn
                            .tournament_id
                            .is_some_and(|id| !tournament_ids.contains(&id)))
                {
                    return Err(bad("Invalid credit transaction in file"));
                }
                check_len(&txn.note, limits::MAX_NOTES_CHARS, "Credit note")?;
            }
        }
    }
    // Event-credit adjustments gate with tournaments (accruals
    // ride on tournament entries); skipped wholesale while that
    // module is disabled, like the tournaments themselves.
    if modules.tournaments
        && data.event_credit_complete == Some(false)
        && !data.event_credit_adjustments.is_empty()
    {
        // A file declaring its adjustment history incomplete
        // must not smuggle adjustments in alongside: with
        // accruals excluded on restore there is nothing to
        // fund them, and partial history is exactly how
        // redeemed credit gets resurrected.
        return Err(bad(
            "The file declares its event credit history incomplete but \
             still contains event credit adjustments; import a complete \
             (all-data, tournament or season) export instead",
        ));
    }
    if modules.tournaments && !data.event_credit_adjustments.is_empty() {
        if data.event_credit_adjustments.len() > limits::MAX_CREDIT_TRANSACTIONS {
            return Err(bad("The file contains too many event credit records"));
        }
        let mut ids = HashSet::new();
        // Same five-minute clock tolerance as credit entries: a
        // future redemption would spend credit not yet accrued.
        let latest = db::now_secs() + 300;
        for adj in &data.event_credit_adjustments {
            let sign_ok = match adj.kind.as_str() {
                "redeem" => adj.amount_cents < 0,
                "adjustment" => adj.amount_cents != 0,
                _ => false,
            };
            if adj.id <= 0
                || !ids.insert(adj.id)
                || !player_ids.contains(&adj.player_id)
                || !sign_ok
                || !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS)
                    .contains(&adj.amount_cents)
                || !limits::timestamp_ok(adj.created_at)
                || adj.created_at > latest
            {
                return Err(bad("Invalid event credit adjustment in file"));
            }
            check_len(&adj.note, limits::MAX_NOTES_CHARS, "Event credit note")?;
        }
        // Gross per-player totals are capped like a single
        // amount, so a file cannot mint (or drain) unbounded
        // credit one capped row at a time, and the sums the
        // merge reports always fit in i64.
        let mut gross: HashMap<i64, (i128, i128)> = HashMap::new();
        for adj in &data.event_credit_adjustments {
            let totals = gross.entry(adj.player_id).or_default();
            if adj.amount_cents > 0 {
                totals.0 += adj.amount_cents as i128;
            } else {
                totals.1 += -(adj.amount_cents as i128);
            }
        }
        if gross.values().any(|(positive, negative)| {
            *positive > limits::MAX_AMOUNT_CENTS as i128
                || *negative > limits::MAX_AMOUNT_CENTS as i128
        }) {
            return Err(bad(
                "Event credit adjustments for one player exceed the maximum amount",
            ));
        }
    }
    // Cash data is validated (and later applied) only while the
    // cash module is enabled; while disabled it is skipped
    // wholesale, like credit. Imported rows must satisfy the same
    // invariants the live API maintains: sign agrees with kind,
    // references resolve inside the file, one active seat row per
    // player per session, no two seated players in one seat.
    if modules.cash {
        if let Some(cash) = &data.cash {
            if cash.sessions.len() > limits::MAX_CASH_SESSIONS
                || cash.seats.len() > limits::MAX_CASH_SEAT_ROWS
                || cash.entries.len() > limits::MAX_CASH_ENTRIES
            {
                return Err(bad("The file contains too many cash records"));
            }
            let mut session_ids = HashSet::new();
            let mut portable_ids = HashSet::new();
            let mut session_seats = std::collections::HashMap::new();
            for session in &cash.sessions {
                let amounts_ok = [
                    session.small_blind_cents,
                    session.big_blind_cents,
                    session.min_buyin_cents,
                    session.max_buyin_cents,
                ]
                .iter()
                .all(|v| (0..=limits::MAX_AMOUNT_CENTS).contains(v));
                if session.id <= 0
                    || !session_ids.insert(session.id)
                    || (!session.portable_id.is_empty() && (session.portable_id.len()!=32
                        || !session.portable_id.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                        || !portable_ids.insert(&session.portable_id)))
                    || session.name.trim().is_empty()
                    || !amounts_ok
                    || (session.min_buyin_cents > 0
                        && session.max_buyin_cents > 0
                        && session.min_buyin_cents > session.max_buyin_cents)
                    || !(2..=limits::MAX_CASH_SEATS).contains(&session.seats)
                    || !matches!(session.status.as_str(), "open" | "closed")
                    || !limits::timestamp_ok(session.opened_at)
                    || session.closed_at.is_some_and(|t| !limits::timestamp_ok(t))
                    // Status/timestamp pairing the live code
                    // maintains: closing stamps closed_at (and
                    // the count/discrepancy), reopening clears
                    // all three. An open session carrying
                    // closed_at would freeze its elapsed/seated
                    // caps; a closed one without it would accrue
                    // time forever.
                    || (session.status == "closed" && session.closed_at.is_none())
                    || (session.status == "open"
                        && (session.closed_at.is_some()
                            || session.counted_chips_cents.is_some()
                            || session.close_discrepancy_cents.is_some()))
                    || session
                        .closed_at
                        .is_some_and(|t| t < session.opened_at)
                    || session
                        .counted_chips_cents
                        .is_some_and(|v| !(0..=limits::MAX_AMOUNT_CENTS).contains(&v))
                    || session.close_discrepancy_cents.is_some_and(|v| {
                        !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS).contains(&v)
                    })
                    || !(0..=limits::MAX_TIMESTAMP).contains(&session.closed_gap_secs)
                    // Links into disabled modules are dropped
                    // at merge time, so they need not resolve.
                    || (modules.tournaments
                        && session
                            .tournament_id
                            .is_some_and(|id| !tournament_ids.contains(&id)))
                    || (modules.seasons_effective()
                        && session
                            .season_id
                            .is_some_and(|id| !season_ids.contains(&id)))
                {
                    return Err(bad("Invalid cash session in file"));
                }
                check_len(&session.name, limits::MAX_NAME_CHARS, "Cash session name")?;
                check_len(
                    &session.stakes_label,
                    limits::MAX_GAME_CHARS,
                    "Stakes label",
                )?;
                check_len(
                    &session.notes,
                    limits::MAX_NOTES_CHARS,
                    "Cash session notes",
                )?;
                session_seats.insert(session.id, session.seats);
            }
            let mut seat_ids = HashSet::new();
            let mut active_players = HashSet::new();
            let mut taken_seats = HashSet::new();
            let mut waitlist_positions = HashSet::new();
            // Players who held a chair in each session, for the
            // entry check below.
            let mut seated_players: HashSet<(i64, i64)> = HashSet::new();
            for seat in &cash.seats {
                let Some(&capacity) = session_seats.get(&seat.session_id) else {
                    return Err(bad("Invalid cash seat in file"));
                };
                // Departed players keep the chair they occupied before a resize.
                let max_chair = if seat.status == "left" {
                    limits::MAX_CASH_SEATS
                } else {
                    capacity
                };
                if seat.id <= 0
                    || !seat_ids.insert(seat.id)
                    || !player_ids.contains(&seat.player_id)
                    || !matches!(seat.status.as_str(), "seated" | "waitlist" | "left")
                    || !limits::timestamp_ok(seat.joined_at)
                    || seat.left_at.is_some_and(|t| !limits::timestamp_ok(t))
                    || seat
                        .seat_no
                        .is_some_and(|n| !(1..=max_chair).contains(&n))
                    || seat
                        .waitlist_pos
                        .is_some_and(|n| !(1..=limits::MAX_CASH_SEAT_ROWS as i64).contains(&n))
                    || (seat.status == "seated" && seat.seat_no.is_none())
                    || (seat.status == "waitlist" && seat.waitlist_pos.is_none())
                    // Cross-field shape the live code maintains:
                    // a waitlist row holds no chair (a seat_no
                    // there would count as seated time), seated
                    // and waitlist rows have not left, a left row
                    // has a left_at and no waitlist position. A
                    // left row keeping its seat_no is a seated
                    // stint's history, not an error.
                    || (seat.status == "waitlist" && seat.seat_no.is_some())
                    || (seat.status == "seated" && seat.waitlist_pos.is_some())
                    || (seat.status != "left" && seat.left_at.is_some())
                    || (seat.status == "left"
                        && (seat.left_at.is_none() || seat.waitlist_pos.is_some()))
                    || seat.left_at.is_some_and(|t| t < seat.joined_at)
                {
                    return Err(bad("Invalid cash seat in file"));
                }
                if seat.status == "seated" || (seat.status == "left" && seat.seat_no.is_some()) {
                    seated_players.insert((seat.session_id, seat.player_id));
                }
                if seat.status == "waitlist"
                    && !waitlist_positions.insert((seat.session_id, seat.waitlist_pos))
                {
                    return Err(bad("Duplicate cash waitlist position in file"));
                }
                if seat.status != "left"
                    && !active_players.insert((seat.session_id, seat.player_id))
                {
                    return Err(bad("Duplicate active cash seat in file"));
                }
                if seat.status == "seated" && !taken_seats.insert((seat.session_id, seat.seat_no)) {
                    return Err(bad("Duplicate cash seat number in file"));
                }
            }
            let mut entry_ids = HashSet::new();
            for entry in &cash.entries {
                if entry.id <= 0
                    || !entry_ids.insert(entry.id)
                    || !session_ids.contains(&entry.session_id)
                    || !player_ids.contains(&entry.player_id)
                    // Every entry's player held a chair in the
                    // session: buy-ins need a seat, cash-outs and
                    // adjustments need to have played. An entry
                    // for a player with no seat row (or only a
                    // waitlist stint) is money from nowhere.
                    || !seated_players.contains(&(entry.session_id, entry.player_id))
                    || !crate::cash::sign_ok(&entry.kind, entry.amount_cents)
                    || !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS)
                        .contains(&entry.amount_cents)
                    || entry
                        .chips
                        .is_some_and(|c| !(0..=limits::MAX_CHIPS).contains(&c))
                    || !limits::timestamp_ok(entry.created_at)
                    || entry.voided_at.is_some_and(|t| !limits::timestamp_ok(t))
                    // Edit audit trail travels as a pair, and the
                    // original amount obeys the kind's sign rule
                    // like the current amount does.
                    || entry.edited_at.is_some() != entry.original_amount_cents.is_some()
                    || entry.edited_at.is_some_and(|t| !limits::timestamp_ok(t))
                    || entry.original_amount_cents.is_some_and(|v| {
                        !crate::cash::sign_ok(&entry.kind, v)
                            || !(-limits::MAX_AMOUNT_CENTS..=limits::MAX_AMOUNT_CENTS)
                                .contains(&v)
                    })
                {
                    return Err(bad("Invalid cash entry in file"));
                }
                check_len(&entry.note, limits::MAX_NOTES_CHARS, "Cash entry note")?;
            }
        }
    }
    // Settle-up rows validate per source module, like the cash
    // and credit sections: a row whose source module is disabled
    // is skipped wholesale at merge time, so it is not validated
    // here either. References must resolve inside the file.
    if (modules.cash || modules.tournaments)
        && (data.settlements.len() > limits::MAX_SETTLEMENTS
            || data.settlement_checklists.len() > limits::MAX_SETTLEMENTS)
    {
        return Err(bad("The file contains too many settlement records"));
    }
    {
        let cash_session_ids: HashSet<i64> = data
            .cash
            .as_ref()
            .map(|cash| cash.sessions.iter().map(|s| s.id).collect())
            .unwrap_or_default();
        // A mixed row in the current format is keyed by its
        // tournament (tournament_id == source_id, resolving to
        // a tournament in the file); an older file keyed it by
        // cash session with no tournament_id, resolving to a
        // session in the file.
        let mixed_resolves = |source_id: i64, tournament_id: Option<i64>| match tournament_id {
            Some(tid) => tid == source_id && tournament_ids.contains(&source_id),
            None => cash_session_ids.contains(&source_id),
        };
        // Withheld event credit per file tournament: a minimised
        // checklist may carry a host without absorbing the whole
        // residual when the host collects the withheld credit
        // slice (settle-up default mode). Anything else with a
        // host in minimised mode is not a live checklist shape.
        let withheld_by_tournament: std::collections::HashMap<i64, i64> = data
            .tournaments
            .iter()
            .map(|event| {
                let withheld = event
                    .entries
                    .iter()
                    .map(|entry| {
                        entry_accrual_cents(entry, &event.tournament.settings)
                            .clamp(0, limits::MAX_AMOUNT_CENTS)
                    })
                    .fold(0i64, i64::saturating_add);
                (event.tournament.id, withheld)
            })
            .collect();
        let withheld_for = |source_kind: &str, source_id: i64, tournament_id: Option<i64>| {
            let tid = match source_kind {
                "tournament" => Some(source_id),
                "mixed" => tournament_id.or(Some(source_id)),
                _ => None,
            };
            tid.and_then(|tid| withheld_by_tournament.get(&tid).copied())
                .unwrap_or(0)
        };
        let minimised_shape_ok = |absorb: bool, host: Option<i64>, withheld: i64| {
            absorb == host.is_some() || (!absorb && host.is_some() && withheld > 0)
        };
        // The recorded pair, when the credit section travels with
        // the file, must be the pair record-credit writes for
        // this transfer: a repayment of +amount from the payer
        // and a withdrawal of -amount from the recipient. A pair
        // pointing at unrelated rows would arrive paid+recorded
        // and stranded (M2, Dec 23 audit). A pair whose rows do
        // not travel is not an error: the recorded mark is
        // cleared at merge time instead.
        let credit_txns_by_id: std::collections::HashMap<i64, &CreditTxnExport> = if modules.credit
        {
            data.credit
                .as_ref()
                .map(|credit| {
                    credit
                        .transactions
                        .iter()
                        .map(|txn| (txn.id, txn))
                        .collect()
                })
                .unwrap_or_default()
        } else {
            std::collections::HashMap::new()
        };
        let mut settlement_ids = HashSet::new();
        for row in &data.settlements {
            let source_enabled = match row.source_kind.as_str() {
                "cash" => modules.cash,
                "tournament" => modules.tournaments,
                "mixed" => modules.mixed_effective(),
                _ => false,
            };
            if !source_enabled {
                // Unknown kinds are invalid files, not a disabled
                // module; known-but-disabled rows skip validation.
                if !matches!(row.source_kind.as_str(), "cash" | "tournament" | "mixed") {
                    return Err(bad("Invalid settlement in file"));
                }
                continue;
            }
            let source_resolves = match row.source_kind.as_str() {
                "cash" => cash_session_ids.contains(&row.source_id),
                "mixed" => mixed_resolves(row.source_id, row.tournament_id),
                _ => tournament_ids.contains(&row.source_id),
            };
            let credit_pair_ok = match (row.credit_repayment_txn_id, row.credit_withdrawal_txn_id) {
                (None, None) => true,
                (Some(a), Some(b)) => {
                    a > 0
                        && b > 0
                        && a != b
                        && row.credit_recorded_at.is_some()
                        && match (credit_txns_by_id.get(&a), credit_txns_by_id.get(&b)) {
                            (Some(repayment), Some(withdrawal)) => {
                                repayment.player_id == row.from_player_id
                                    && repayment.kind == "repayment"
                                    && repayment.amount_cents == row.amount_cents
                                    && withdrawal.player_id == row.to_player_id
                                    && withdrawal.kind == "withdrawal"
                                    && row.amount_cents.checked_neg()
                                        == Some(withdrawal.amount_cents)
                            }
                            (None, None) => true,
                            _ => false,
                        }
                }
                _ => false,
            };
            if row.id <= 0
                || !settlement_ids.insert(row.id)
                || !matches!(row.mode.as_str(), "minimised" | "host_bank")
                // Mode/host/absorb normalization the live
                // validate_options applies: host_bank never
                // absorbs and always has a host; minimised
                // carries a host when absorbing, or when the
                // host collects withheld event credit. Anything
                // else is a checklist the UI can never display
                // or regenerate.
                || (row.mode == "host_bank"
                    && (row.host_player_id.is_none() || row.absorb_residual))
                || (row.mode == "minimised"
                    && !minimised_shape_ok(
                        row.absorb_residual,
                        row.host_player_id,
                        withheld_for(&row.source_kind, row.source_id, row.tournament_id),
                    ))
                // Host-is-bank transfers always involve the host.
                || (row.mode == "host_bank"
                    && row.host_player_id != Some(row.from_player_id)
                    && row.host_player_id != Some(row.to_player_id))
                || !source_resolves
                || (row.source_kind != "mixed" && row.tournament_id.is_some())
                || !credit_pair_ok
                || !player_ids.contains(&row.from_player_id)
                || !player_ids.contains(&row.to_player_id)
                || row.from_player_id == row.to_player_id
                || row
                    .host_player_id
                    .is_some_and(|host| !player_ids.contains(&host))
                || !(1..=limits::MAX_POOL_CENTS).contains(&row.amount_cents)
                || !limits::timestamp_ok(row.created_at)
                || !(0..=limits::MAX_TIMESTAMP).contains(&row.paid_changed_at)
                || row.paid_at.is_some_and(|t| !limits::timestamp_ok(t))
                || row
                    .credit_recorded_at
                    .is_some_and(|t| !limits::timestamp_ok(t))
            {
                return Err(bad("Invalid settlement in file"));
            }
        }
        let mut checklist_identities = HashSet::new();
        for header in &data.settlement_checklists {
            let source_enabled = match header.source_kind.as_str() {
                "cash" => modules.cash,
                "tournament" => modules.tournaments,
                "mixed" => modules.mixed_effective(),
                _ => false,
            };
            if !source_enabled {
                if !matches!(header.source_kind.as_str(), "cash" | "tournament" | "mixed") {
                    return Err(bad("Invalid settlement checklist in file"));
                }
                continue;
            }
            let source_resolves = match header.source_kind.as_str() {
                "cash" => cash_session_ids.contains(&header.source_id),
                "mixed" => mixed_resolves(header.source_id, header.tournament_id),
                _ => tournament_ids.contains(&header.source_id),
            };
            let identity = (
                header.source_kind.clone(),
                header.source_id,
                header.mode.clone(),
                header.host_player_id,
                header.absorb_residual,
            );
            // The aggregated-session snapshot is mixed-only and
            // every session it names must travel in the file
            // (exports restrict it to exported sessions), with
            // no duplicates.
            let snapshot_ok = header.cash_session_ids.len() <= limits::MAX_CASH_SESSIONS
                && (header.source_kind == "mixed" || header.cash_session_ids.is_empty())
                && header.cash_session_ids.iter().collect::<HashSet<_>>().len()
                    == header.cash_session_ids.len()
                && header
                    .cash_session_ids
                    .iter()
                    .all(|id| cash_session_ids.contains(id));
            if !matches!(header.mode.as_str(), "minimised" | "host_bank")
                || (header.mode == "host_bank"
                    && (header.host_player_id.is_none() || header.absorb_residual))
                || (header.mode == "minimised"
                    && !minimised_shape_ok(
                        header.absorb_residual,
                        header.host_player_id,
                        withheld_for(&header.source_kind, header.source_id, header.tournament_id),
                    ))
                || !source_resolves
                || !snapshot_ok
                || (header.source_kind != "mixed" && header.tournament_id.is_some())
                || !checklist_identities.insert(identity)
                || header
                    .host_player_id
                    .is_some_and(|host| !player_ids.contains(&host))
                || !limits::timestamp_ok(header.generated_at)
            {
                return Err(bad("Invalid settlement checklist in file"));
            }
        }
    }
    let branding = match &data.branding {
        None => None,
        Some(branding) => {
            let bytes = super::branding::base64_decode(&branding.data_base64)
                .ok_or_else(|| bad("Logo in file is not valid base64"))?;
            if bytes.len() > super::branding::MAX_LOGO_BYTES {
                return Err(bad("Logo in file is larger than 2 MiB"));
            }
            // Trust the content, not the file's claimed type.
            let content_type = super::branding::sniff_image(&bytes)
                .ok_or_else(|| bad("Logo in file is not a PNG, JPEG, WebP or SVG image"))?;
            Some((bytes, content_type))
        }
    };
    // Sounds gate with tournaments (their only consumers are
    // profiles/tournaments): while disabled the library in the
    // file is skipped wholesale, corrupt or not.
    let mut sounds = Vec::new();
    if modules.tournaments {
        // Sounds: same caps and sniffing as a direct upload, plus every
        // event assignment in the file must reference a sound in the
        // file (exports always include the referenced ones), so an
        // assignment can never silently land on an unrelated local sound.
        let mut sound_ids = HashSet::new();
        let mut total_bytes = 0usize;
        for sound in &data.sounds {
            if sound.id <= 0 || !sound_ids.insert(sound.id) || sound.name.trim().is_empty() {
                return Err(bad("Invalid or duplicate sound in file"));
            }
            check_len(&sound.name, limits::MAX_SOUND_NAME_CHARS, "Sound name")?;
            if !limits::timestamp_ok(sound.created_at) {
                return Err(bad("Invalid sound in file"));
            }
            let bytes = super::branding::base64_decode(&sound.data_base64)
                .ok_or_else(|| bad("Sound in file is not valid base64"))?;
            if bytes.len() > super::sounds::MAX_SOUND_BYTES {
                return Err(bad(format!(
                    "Sound “{}” in file is larger than {} MiB",
                    sound.name,
                    super::sounds::MAX_SOUND_BYTES / (1024 * 1024)
                )));
            }
            total_bytes += bytes.len();
            if total_bytes > limits::MAX_SOUND_LIBRARY_BYTES {
                return Err(bad("Sounds in file exceed the library size limit"));
            }
            let content_type = super::sounds::sniff_audio(&bytes).ok_or_else(|| {
                bad(format!(
                    "Sound “{}” in file is not an MP3, WAV, Ogg or M4A audio file",
                    sound.name
                ))
            })?;
            sounds.push(DecodedSound {
                id: sound.id,
                name: sound.name.trim().to_string(),
                content_type,
                data: bytes,
                created_at: sound.created_at,
            });
        }
        let referenced = data
            .profiles
            .iter()
            .flat_map(|p| p.settings.options.sounds.assigned_ids())
            .chain(
                data.tournaments
                    .iter()
                    .flat_map(|e| e.tournament.settings.options.sounds.assigned_ids()),
            );
        for id in referenced {
            if !sound_ids.contains(&id) {
                return Err(bad("A profile or tournament in the file assigns a sound \
                     that is not included in the file"));
            }
        }
    }
    Ok(Validated {
        branding,
        sounds,
        legacy_bounties,
    })
}

fn validate_event(
    event: &Event,
    player_ids: &HashSet<i64>,
    profile_ids: &HashSet<i64>,
    season_ids: &HashSet<i64>,
    // False while seasons are disabled: the link is stripped at
    // merge time, so it need not resolve inside the file.
    check_season_ref: bool,
) -> Result<i64, ApiError> {
    let t = &event.tournament;
    if event.levels.len() > limits::MAX_LEVELS
        || event.results.len() > limits::MAX_PLAYERS_PER_TOURNAMENT
        || event.entries.len() > limits::MAX_ENTRIES_PER_TOURNAMENT
        || event.bounty_events.len() > limits::MAX_EVENTS_PER_TOURNAMENT
        || event.arrivals.len() > limits::MAX_PLAYERS_PER_TOURNAMENT
    {
        return Err(bad("Tournament in file has too many rows"));
    }
    if t.name.trim().is_empty()
        || t.current_level < 1
        || t.current_level as usize > event.levels.len()
        || !matches!(
            t.status.as_str(),
            "scheduled" | "running" | "paused" | "cancelled" | "finished"
        )
        || !limits::timestamp_ok(t.created_at)
        || t.finished_at.is_some_and(|f| !limits::timestamp_ok(f))
        || t.profile_id.is_some_and(|id| !profile_ids.contains(&id))
        || (check_season_ref && t.season_id.is_some_and(|id| !season_ids.contains(&id)))
    {
        return Err(bad("Invalid tournament in file"));
    }
    check_len(&t.name, limits::MAX_NAME_CHARS, "Tournament name")?;
    check_len(
        &t.scheduled_at,
        limits::MAX_SCHEDULED_CHARS,
        "Scheduled time",
    )?;
    let (settings, _levels) =
        tournament_structure(&Value::Null, t.settings.clone(), event.levels.clone())?;

    // Clock-state invariants the live code maintains.
    if !(0..=2).contains(&t.hand_for_hand)
        || !(0..=limits::MAX_H4H_HANDS).contains(&t.h4h_hands)
        || (t.hand_for_hand != 0 && t.status != "paused")
    {
        return Err(bad("Invalid hand-for-hand state in file"));
    }
    match t.status.as_str() {
        "running" => {
            let end = t
                .level_ends_at
                .ok_or_else(|| bad("Running clock has no end time"))?;
            // Remainder vs exported_at is bounded in restore; here
            // bound the absolute end time.
            if t.paused_remaining_secs.is_some() || !limits::timestamp_ok(end) {
                return Err(bad("Invalid running clock end time"));
            }
        }
        "paused" => {
            if t.level_ends_at.is_some()
                || !matches!(
                    t.paused_remaining_secs,
                    Some(0..=limits::MAX_LEVEL_DURATION_SECS)
                )
            {
                return Err(bad("Invalid paused clock duration"));
            }
        }
        _ => {
            // Scheduled/finished/cancelled clocks carry no remainder:
            // a scheduled tournament with paused_remaining_secs set
            // used to overflow `now + remaining` on start.
            if t.level_ends_at.is_some() || t.paused_remaining_secs.is_some() {
                return Err(bad("Invalid clock state for tournament status"));
            }
        }
    }

    // Results: ranges, duplicate positions in any status, no
    // alive-with-position.
    let mut registered = HashSet::new();
    let mut places = HashSet::new();
    for r in &event.results {
        if !player_ids.contains(&r.player_id)
            || !registered.insert(r.player_id)
            || r.finish_position.is_some_and(|p| {
                p < 1 || p > limits::MAX_PLAYERS_PER_TOURNAMENT as i64 || !places.insert(p)
            })
            || (r.alive && r.finish_position.is_some())
            || !(0..=i32::MAX as i64).contains(&r.cash_paid_revision)
            || (r.cash_paid_revision > 0 && t.status != "finished")
            || (r.prize_paid && r.payout_cents == 0)
            || !(0..=r.bounty_cents).contains(&r.bounty_paid_cents)
            || ((r.prize_paid || r.bounty_paid_cents > 0) && r.cash_paid_revision == 0)
            || !(0..=limits::MAX_POOL_CENTS).contains(&r.payout_cents)
            || !(0..=limits::MAX_POOL_CENTS).contains(&r.bounty_cents)
            || !(0..=limits::MAX_POOL_CENTS).contains(&r.head_cents)
            || !(0..=limits::MAX_CHIPS).contains(&r.chip_count)
            || !(r.deal_payout_cents == -1
                || (0..=limits::MAX_POOL_CENTS).contains(&r.deal_payout_cents))
            || !r.points.is_finite()
            || !(0.0..=limits::MAX_POINTS).contains(&r.points)
            || !(0..=limits::MAX_PLAYERS_PER_TOURNAMENT as i64).contains(&r.seat)
            || !(0..=limits::MAX_EVENTS_PER_TOURNAMENT as i64).contains(&r.bust_order)
            || r.busted_at.is_some_and(|b| !limits::timestamp_ok(b))
            || r.eliminated_by_player_id
                .is_some_and(|id| !player_ids.contains(&id) || id == r.player_id)
        {
            return Err(bad("Invalid result in file"));
        }
    }

    // Entries: kinds, magnitude caps, per-player caps/enabled kinds.
    let mut buyins = HashSet::new();
    let mut per_player: HashMap<i64, HashMap<&str, i64>> = HashMap::new();
    for e in &event.entries {
        if !matches!(
            e.kind.as_str(),
            "buyin" | "reentry" | "addon" | "rebuy" | "surrender"
        ) || !registered.contains(&e.player_id)
            || !(0..=limits::MAX_AMOUNT_CENTS).contains(&e.amount_cents)
            || (e.kind == "surrender"
                && !(-limits::MAX_CHIPS..=limits::MAX_CHIPS).contains(&e.chips))
            || (e.kind != "surrender" && !(0..=limits::MAX_CHIPS).contains(&e.chips))
            || !limits::timestamp_ok(e.created_at)
            || (e.kind == "buyin" && !buyins.insert(e.player_id))
            || (e.kind == "rebuy" && !settings.rebuy_enabled)
            || (matches!(e.kind.as_str(), "reentry" | "surrender") && !settings.reentry_enabled)
            || (e.kind == "surrender" && settings.options.mystery)
            || (e.kind == "addon" && !settings.addon_enabled)
            || e.surrendered_bounty_cents.is_some_and(|v| {
                !(0..=limits::MAX_AMOUNT_CENTS).contains(&v)
                    || (e.kind != "surrender" && v != 0)
                    || (v > 0 && settings.bounty_cents == 0)
            })
            // Recorded accruals are exactly the configured slice
            // on funded entries and zero on rebuys/add-ons, as
            // add_entry snapshots them; anything else would mint
            // or erase event credit. Absent (older files) is
            // backfilled from the settings on restore.
            || e.event_credit_cents.is_some_and(|v| {
                v != if matches!(e.kind.as_str(), "buyin" | "reentry" | "surrender") {
                    settings.event_credit_cents
                } else {
                    0
                }
            })
        {
            return Err(bad("Invalid entry in file"));
        }
        *per_player
            .entry(e.player_id)
            .or_default()
            .entry(e.kind.as_str())
            .or_default() += 1;
    }
    if buyins != registered {
        return Err(bad("Each participant needs one buy-in"));
    }
    for counts in per_player.values() {
        let get = |k: &str| counts.get(k).copied().unwrap_or(0);
        if get("addon") > 1
            || (settings.rebuy_max > 0 && get("rebuy") > settings.rebuy_max)
            || (settings.reentry_max > 0
                && get("reentry") + get("surrender") > settings.reentry_max)
        {
            return Err(bad("Entries in file exceed the tournament limits"));
        }
    }

    for b in &event.bounty_events {
        if b.hunter_player_id == b.victim_player_id
            || !registered.contains(&b.hunter_player_id)
            || !registered.contains(&b.victim_player_id)
            || !(0..=limits::MAX_AMOUNT_CENTS).contains(&b.amount_cents)
            || !(0..=limits::MAX_AMOUNT_CENTS).contains(&b.carried_cents)
            || !limits::timestamp_ok(b.created_at)
        {
            return Err(bad("Invalid bounty event in file"));
        }
    }
    let mut pending = HashSet::new();
    for a in &event.arrivals {
        if !player_ids.contains(&a.player_id)
            || registered.contains(&a.player_id)
            || !pending.insert(a.player_id)
        {
            return Err(bad("Invalid check-in in file"));
        }
    }
    reconcile_event(event, &settings)
}

/// Money reconciliation for one imported tournament: the archive is
/// a trust boundary, so recorded amounts must satisfy the same
/// conservation invariants the live code maintains, not just
/// per-field range caps. Entry amounts are tied to the tournament
/// settings snapshot (the live code always records exactly the
/// configured cost), pools are recomputed from the entries, and:
///
/// - unfinished: no payout/bounty/points may be recorded yet (only
///   finalize writes them), bounty events cannot exceed the pool,
///   and progressive heads still in play plus cash collected plus
///   surrendered heads equal the total bounty funded;
/// - finished: positions are exactly 1..=n with nobody alive,
///   payouts match the payout table (or a recorded deal covering
///   the top places) and sum to the prize pool, bounties match the
///   bounty events (winner takes the residual settlement) and sum
///   to the bounty pool, and points match the formula exactly.
///
/// One legacy concession: exports predating the recorded
/// surrendered-bounty amount carry no value on surrender entries.
/// For a finished progressive tournament the true surrendered head
/// is then unknowable, so the prize/bounty split is checked by
/// total conservation (payouts + bounties = collected − promo − house fee
/// − event credit, less any removed surrendered heads) instead of per-pool
/// equality. Money still cannot be invented; only the split
/// between the two pools is taken on trust for those old files.
fn reconcile_event(event: &Event, settings: &Settings) -> Result<i64, ApiError> {
    let t = &event.tournament;
    let bad_money = |what: &str| {
        bad(format!(
            "Tournament “{}” in file does not reconcile: {what}",
            t.name
        ))
    };
    // Entry amounts are the configured costs, exactly as recorded
    // by register/rebuy/re-entry/surrender/add-on.
    for e in &event.entries {
        let expected = match e.kind.as_str() {
            "buyin" => settings.buyin_cents,
            "reentry" | "surrender" => settings.reentry_cost_cents,
            "rebuy" => settings.rebuy_cost_cents,
            "addon" => settings.addon_cost_cents,
            _ => unreachable!("entry kinds validated above"),
        };
        if e.amount_cents != expected {
            return Err(bad_money(
                "an entry amount does not match the tournament settings",
            ));
        }
        if e.kind == "surrender" {
            if let Some(surrendered) = e.surrendered_bounty_cents {
                // Fixed bounties surrender exactly the standard head;
                // progressive heads start there and only grow.
                let ok = if settings.options.progressive {
                    surrendered >= settings.bounty_cents
                } else {
                    surrendered == settings.bounty_cents
                };
                if !ok {
                    return Err(bad_money("a surrendered bounty amount is impossible"));
                }
            }
        }
    }
    let entries_count = event
        .entries
        .iter()
        .filter(|e| matches!(e.kind.as_str(), "buyin" | "reentry" | "surrender"))
        .count() as i64;
    let total_amount: i128 = event.entries.iter().map(|e| e.amount_cents as i128).sum();
    // Surrendered heads, with the legacy backfill (starting head)
    // where an old export did not record the amount.
    let legacy_surrender = settings.options.progressive
        && event
            .entries
            .iter()
            .any(|e| e.kind == "surrender" && e.surrendered_bounty_cents.is_none());
    let surrendered: i128 = event
        .entries
        .iter()
        .filter(|e| e.kind == "surrender")
        .map(|e| e.surrendered_bounty_cents.unwrap_or(settings.bounty_cents) as i128)
        .sum();
    // Exports from before house fees existed carry no
    // house_fee_cents; Settings defaults it to 0, so old files
    // reconcile exactly as they did when written.
    let pools = money::pools(
        total_amount.min(i64::MAX as i128) as i64,
        entries_count,
        money::Slices::of(settings),
        surrendered.min(i64::MAX as i128) as i64,
        settings.options.surrender_bounty,
    );
    let (prize_pool, bounty_pool, promo_pool, house_pool, event_credit_pool) = (
        pools.prize,
        pools.bounty,
        pools.promo,
        pools.house,
        pools.event_credit,
    );
    if prize_pool < 0 || bounty_pool < 0 {
        return Err(bad_money("the prize or bounty pool is negative"));
    }
    let mut events_by_hunter: HashMap<i64, i128> = HashMap::new();
    let mut events_total: i128 = 0;
    for b in &event.bounty_events {
        *events_by_hunter.entry(b.hunter_player_id).or_default() += b.amount_cents as i128;
        events_total += b.amount_cents as i128;
        if !settings.options.progressive && b.carried_cents != 0 {
            return Err(bad_money("a bounty carry in a non-progressive tournament"));
        }
    }
    if settings.bounty_cents == 0 && events_total != 0 {
        return Err(bad_money("bounty events in a tournament with no bounty"));
    }
    if events_total > bounty_pool as i128 {
        return Err(bad_money("bounty events exceed the bounty pool"));
    }

    if t.status != "finished" {
        // Only finalize writes payouts/bounties/points; a recorded
        // amount on an unfinished tournament is invented display
        // money (state shows max(stored, live events)).
        if event
            .results
            .iter()
            .any(|r| r.payout_cents != 0 || r.bounty_cents != 0 || r.points != 0.0)
        {
            return Err(bad_money(
                "payouts, bounties or points recorded before the tournament finished",
            ));
        }
        if settings.options.progressive {
            // Heads in play + cash collected + surrendered heads =
            // every bounty funded. This is the invariant finalize
            // relies on; an imported head that breaks it could
            // never finalize honestly.
            let alive_heads: i128 = event
                .results
                .iter()
                .filter(|r| r.alive)
                .map(|r| r.head_cents as i128)
                .sum();
            let funded = settings.bounty_cents as i128 * entries_count as i128;
            if alive_heads + events_total + surrendered != funded {
                return Err(bad_money(
                    "progressive bounty heads do not add up to the bounty funded",
                ));
            }
        }
        return Ok(0);
    }

    // Finished: exact positions, nobody alive.
    let n = event.results.len();
    if n == 0 || event.results.iter().any(|r| r.alive) {
        return Err(bad_money(
            "finished tournament with no results or players alive",
        ));
    }
    let mut places: Vec<i64> = event
        .results
        .iter()
        .map(|r| r.finish_position.unwrap_or(0))
        .collect();
    places.sort_unstable();
    if places != (1..=n as i64).collect::<Vec<_>>() {
        return Err(bad_money(
            "finish positions are not exactly 1 to the field size",
        ));
    }
    for r in &event.results {
        let place = r.finish_position.expect("positions checked above");
        let expected_points = money::points_for(&settings.points_formula, entries_count, place);
        if (r.points - expected_points).abs() > 1e-9 {
            return Err(bad_money("points do not match the points formula"));
        }
    }
    let payout_sum: i128 = event.results.iter().map(|r| r.payout_cents as i128).sum();
    let bounty_sum: i128 = event.results.iter().map(|r| r.bounty_cents as i128).sum();
    let mut unpaid = 0;
    if legacy_surrender {
        // Total conservation only (see the legacy note above).
        let distributable =
            total_amount - promo_pool as i128 - house_pool as i128 - event_credit_pool as i128;
        let ok = match settings.options.surrender_bounty {
            db::SurrenderBounty::Removed => payout_sum + bounty_sum <= distributable - surrendered,
            _ => payout_sum + bounty_sum == distributable,
        };
        if !ok {
            return Err(bad_money(
                "payouts plus bounties exceed the money collected",
            ));
        }
    } else {
        if payout_sum != prize_pool as i128 {
            return Err(bad_money("payouts do not add up to the prize pool"));
        }
        if bounty_sum != bounty_pool as i128 {
            // Early fixed-bounty releases paid only attributed knockouts.
            // Retain those exact historical amounts after explicit confirmation.
            if settings.options.progressive
                || settings.options.mystery
                || event.entries.iter().any(|e| e.kind == "surrender")
                || bounty_sum != events_total
                || event
                    .bounty_events
                    .iter()
                    .any(|b| b.amount_cents != settings.bounty_cents)
            {
                return Err(bad_money("bounties do not add up to the bounty pool"));
            }
            unpaid = bounty_pool - bounty_sum as i64;
        }
        // Per-place payouts: the table, or a recorded deal covering
        // the top places contiguously (as finalize requires).
        let mut deal_places: Vec<i64> = event
            .results
            .iter()
            .filter(|r| r.deal_payout_cents >= 0)
            .map(|r| r.finish_position.expect("positions checked above"))
            .collect();
        deal_places.sort_unstable();
        if deal_places != (1..=deal_places.len() as i64).collect::<Vec<_>>() {
            return Err(bad_money("deal payouts do not cover the top places"));
        }
        let percents = money::payout_percents(&settings.payout_structure, entries_count, n as i64);
        let table = money::compute_payouts(prize_pool, &percents);
        for r in &event.results {
            let place = r.finish_position.expect("positions checked above");
            let expected = if r.deal_payout_cents >= 0 {
                r.deal_payout_cents
            } else {
                table.get((place - 1) as usize).copied().unwrap_or(0)
            };
            if r.payout_cents != expected {
                return Err(bad_money(
                    "a payout does not match the payout table or deal",
                ));
            }
        }
    }
    // Per-player bounties: everyone but the winner has exactly what
    // their bounty events paid; the winner additionally takes the
    // residual settlement (own head / surrendered heads / final
    // mystery envelope / unclaimed fixed heads), which the pool
    // sum above already bounds. Mystery per-player amounts are
    // additionally reconciled against the envelope pool in restore.
    if !settings.options.mystery {
        for r in &event.results {
            let collected = events_by_hunter.get(&r.player_id).copied().unwrap_or(0);
            let ok = if r.finish_position == Some(1) {
                r.bounty_cents as i128 >= collected
            } else {
                r.bounty_cents as i128 == collected
            };
            if !ok {
                return Err(bad_money("a bounty does not match the recorded knockouts"));
            }
        }
    }
    Ok(unpaid)
}

#[cfg(test)]
fn import_data(conn: &Connection, data: Archive, apply: bool) -> Result<Report, ApiError> {
    import_data_with_credit(conn, data, apply, false)
}

#[cfg(test)]
fn import_data_with_credit(
    conn: &Connection,
    data: Archive,
    apply: bool,
    credit_enabled: bool,
) -> Result<Report, ApiError> {
    import_data_options(
        conn,
        data,
        apply,
        crate::modules::Modules {
            credit: credit_enabled,
            ..Default::default()
        },
        false,
    )
}

#[cfg(test)]
fn import_data_options(
    conn: &Connection,
    data: Archive,
    apply: bool,
    modules: crate::modules::Modules,
    changed_as_copy: bool,
) -> Result<Report, ApiError> {
    import_data_confirm(conn, data, apply, changed_as_copy, None, modules)
}

#[cfg(test)]
fn import_data_confirm(
    conn: &Connection,
    data: Archive,
    apply: bool,
    changed_as_copy: bool,
    confirm_event_credit: Option<String>,
    modules: crate::modules::Modules,
) -> Result<Report, ApiError> {
    let validated = validate_archive(&data, modules)?;
    import_validated(
        conn,
        data,
        &ImportMode {
            apply,
            changed_as_copy,
            confirm_event_credit,
            ..Default::default()
        },
        validated,
        modules,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

/// Merge sounds by audio content (type + bytes), consuming each
/// local match once like the other record merges. Matching on
/// content rather than name means re-importing the same file
/// reuses the copy already in the library, even if an earlier
/// import renamed it to resolve a name collision. A name collision
/// with different audio gets an " (imported)" suffix rather than
/// overwriting or failing. Returns file-ID → local-ID.
fn merge_sounds(
    conn: &Connection,
    incoming: &[DecodedSound],
    counts: &mut Counts,
) -> Result<IdMap, ApiError> {
    let mut local = super::sounds::list_sounds(conn).map_err(internal)?;
    let mut ids = HashMap::new();
    for sound in incoming {
        if let Some(pos) = local
            .iter()
            .position(|l| l.content_type == sound.content_type && l.data == sound.data)
        {
            counts.matched += 1;
            ids.insert(sound.id, local.swap_remove(pos).id);
            continue;
        }
        counts.added += 1;
        let mut name = sound.name.clone();
        if local.iter().any(|l| l.name.eq_ignore_ascii_case(&name)) {
            let mut n = 1;
            loop {
                let suffix = if n == 1 {
                    " (imported)".to_string()
                } else {
                    format!(" (imported {n})")
                };
                let keep = limits::MAX_SOUND_NAME_CHARS.saturating_sub(suffix.chars().count());
                name = format!(
                    "{}{suffix}",
                    sound.name.chars().take(keep).collect::<String>()
                );
                if !local.iter().any(|l| l.name.eq_ignore_ascii_case(&name)) {
                    break;
                }
                n += 1;
            }
        }
        let created_at = if sound.created_at > 0 {
            sound.created_at
        } else {
            db::now_secs()
        };
        let id =
            super::sounds::insert_sound(conn, &name, sound.content_type, &sound.data, created_at)?;
        local.push(super::sounds::SoundRow {
            id,
            name,
            content_type: sound.content_type.to_string(),
            data: sound.data.clone(),
            created_at,
        });
        ids.insert(sound.id, id);
    }
    Ok(ids)
}

/// Canonical content string for one tournament event, for telling
/// "already imported, identical" apart from "same identity,
/// different content" (M5). IDs are normalized: the tournament's
/// own ID is zeroed and player/profile/season references are mapped
/// through the given maps (identity maps for a local event), so an
/// archive event and the local tournament it produced compare
/// equal. Settings/levels go through the same normalization the
/// restore path applies, a running clock is normalized to the
/// paused form an import produces, and legacy surrender entries
/// get the same backfilled amount restore would write.
fn canonical_event(
    event: &Event,
    players: &IdMap,
    profiles: &IdMap,
    seasons: &IdMap,
    exported_at: i64,
) -> Result<String, ApiError> {
    let (settings, levels) = tournament_structure(
        &Value::Null,
        event.tournament.settings.clone(),
        event.levels.clone(),
    )?;
    let mut value = json!(event);
    let obj = value
        .as_object_mut()
        .expect("Event serializes to a JSON object");
    obj.insert("levels".into(), json!(levels));
    let tournament = obj
        .get_mut("tournament")
        .and_then(Value::as_object_mut)
        .expect("tournament serializes to a JSON object");
    tournament.insert("id".into(), json!(0));
    if let Some(profile_id) = event.tournament.profile_id {
        tournament.insert("profile_id".into(), json!(mapped(profiles, profile_id)?));
    }
    if let Some(season_id) = event.tournament.season_id {
        tournament.insert("season_id".into(), json!(mapped(seasons, season_id)?));
    }
    if let Value::Object(fields) = json!(settings) {
        for (key, field) in fields {
            tournament.insert(key, field);
        }
    }
    if event.tournament.status == "running" {
        let remaining = event
            .tournament
            .level_ends_at
            .map(|end| end.saturating_sub(exported_at));
        tournament.insert("status".into(), json!("paused"));
        tournament.insert("level_ends_at".into(), Value::Null);
        tournament.insert("paused_remaining_secs".into(), json!(remaining));
    }
    let remap = |rows: &mut Value, fields: &[&str]| -> Result<(), ApiError> {
        if let Some(rows) = rows.as_array_mut() {
            for row in rows {
                for field in fields {
                    if let Some(id) = row.get(*field).and_then(Value::as_i64) {
                        row[*field] = json!(mapped(players, id)?);
                    }
                }
            }
        }
        Ok(())
    };
    // Payment progress can change after finalization without changing
    // tournament identity, results, points or the prize pool.
    for result in value["results"].as_array_mut().into_iter().flatten() {
        result["prize_paid"] = json!(false);
        result["bounty_paid_cents"] = json!(0);
        result["cash_paid_revision"] = json!(0);
    }
    remap(&mut value["entries"], &["player_id"])?;
    remap(
        &mut value["results"],
        &["player_id", "eliminated_by_player_id"],
    )?;
    remap(
        &mut value["bounty_events"],
        &["hunter_player_id", "victim_player_id"],
    )?;
    remap(&mut value["arrivals"], &["player_id"])?;
    // Entry accruals normalize to 0 on both sides: a copy
    // restored with accruals zeroed (so it cannot re-mint
    // credit) must still match the file it came from on
    // re-import, and accrual alone never makes a tournament
    // "changed". Legacy surrender backfill matches restore.
    if let Some(entries) = value["entries"].as_array_mut() {
        for (row, entry) in entries.iter_mut().zip(&event.entries) {
            row["event_credit_cents"] = json!(0);
            if entry.surrendered_bounty_cents.is_none() {
                row["surrendered_bounty_cents"] = json!(if entry.kind == "surrender" {
                    settings.bounty_cents
                } else {
                    0
                });
            }
        }
    }
    Ok(value.to_string())
}

/// Canonical content string for a tournament already in the local
/// database (identity ID maps).
fn canonical_local_event(
    conn: &Connection,
    tournament_id: i64,
    exported_at: i64,
) -> Result<String, ApiError> {
    let tournament = db::get_tournament(conn, tournament_id)
        .map_err(internal)?
        .ok_or_else(|| internal(anyhow::anyhow!("tournament {tournament_id} vanished")))?;
    let event = Event {
        levels: db::tournament_levels(conn, tournament_id).map_err(internal)?,
        entries: Entry::load(conn, tournament_id)?,
        results: Finish::load(conn, tournament_id)?,
        bounty_events: Bounty::load(conn, tournament_id)?,
        arrivals: Arrival::load(conn, tournament_id)?,
        tournament,
    };
    let identity = |ids: Vec<i64>| -> IdMap { ids.into_iter().map(|id| (id, id)).collect() };
    let players = identity(
        event
            .results
            .iter()
            .map(|r| r.player_id)
            .chain(event.arrivals.iter().map(|a| a.player_id))
            .collect(),
    );
    let profiles = identity(event.tournament.profile_id.into_iter().collect());
    let seasons = identity(event.tournament.season_id.into_iter().collect());
    canonical_event(&event, &players, &profiles, &seasons, exported_at)
}

/// Disposable scratch copy of the database for import *preview*.
/// Preview used to run the merge in a write transaction on the real
/// database and roll back, holding the WAL write lock for the whole
/// merge: clock writes queued on busy_timeout and then failed with
/// "database is locked" during a large preview that was supposed
/// to be read-only (M3). Preview now merges into a `VACUUM INTO`
/// snapshot instead; the real database only ever sees a reader.
/// The scratch file lives next to the database (same directory
/// permissions; it contains the same player/credit data), is
/// tightened to owner-only, and is deleted on drop.
struct ScratchDb {
    path: std::path::PathBuf,
}

impl Drop for ScratchDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
        }
    }
}

fn preview_scratch(
    source: &Connection,
    dir: &std::path::Path,
) -> Result<(Connection, ScratchDb), ApiError> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let unique = format!(
        ".poker-clock-import-preview-{}-{}-{}.db",
        std::process::id(),
        COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let scratch = ScratchDb {
        path: dir.join(unique),
    };
    // VACUUM INTO takes a consistent snapshot under a read
    // transaction (WAL writers proceed) and requires the
    // destination not to pre-exist. The path is ours; quote-escape
    // it like the backup path in ops.rs.
    let dest = scratch.path.to_string_lossy().replace('\'', "''");
    source
        .execute_batch(&format!("VACUUM INTO '{dest}'"))
        .map_err(|e| internal(e.into()))?;
    db::tighten_permissions(&scratch.path.to_string_lossy());
    let conn = Connection::open(&scratch.path).map_err(|e| internal(e.into()))?;
    // The scratch copy is disposable: no fsync or journal durability
    // needed, which also makes the preview merge faster.
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;
         PRAGMA journal_mode = MEMORY;
         PRAGMA synchronous = OFF;",
    )
    .map_err(|e| internal(e.into()))?;
    Ok((conn, scratch))
}

/// What merging the file's tournaments did to event credit,
/// per local player.
#[derive(Default)]
struct TournamentMerge {
    ids: IdMap,
    /// Accrual restored, classified by tournament status.
    added: HashMap<i64, AccrualTotals>,
    /// Accrual zeroed on restore (copies, incomplete files).
    excluded: HashMap<i64, i64>,
    /// Accrual in conflicting tournaments that did not land.
    conflict_accrual: HashMap<i64, i64>,
    conflicts: usize,
}

// Consume identical matches before resolving conflicts so archive order
// cannot steal a local match from a later tournament. Copies of
// changed tournaments (and every tournament from a file that
// declares its event-credit history incomplete, `zero_all`)
// restore with accruals zeroed: the original already granted
// that credit, and a copy must never re-mint it.
#[allow(clippy::too_many_arguments)]
fn merge_tournaments(
    tx: &Connection,
    data: &mut Archive,
    mode: &ImportMode,
    players: &IdMap,
    profiles: &IdMap,
    seasons: &IdMap,
    zero_all: bool,
    report: &mut Report,
) -> Result<TournamentMerge, ApiError> {
    let identity = |t: &db::Tournament| (t.name.clone(), t.scheduled_at.clone(), t.created_at);
    let mut existing: HashMap<_, Vec<i64>> = HashMap::new();
    for t in db::list_tournaments(tx).map_err(internal)? {
        existing.entry(identity(&t)).or_default().push(t.id);
    }
    let mut outcome = TournamentMerge::default();
    let mut local_canonical = HashMap::new();
    for event in &data.tournaments {
        let t = &event.tournament;
        let Some(candidates) = existing.get_mut(&identity(t)) else {
            continue;
        };
        let incoming = canonical_event(event, players, profiles, seasons, data.exported_at)?;
        for (index, &candidate) in candidates.iter().enumerate() {
            if let std::collections::hash_map::Entry::Vacant(slot) =
                local_canonical.entry(candidate)
            {
                slot.insert(canonical_local_event(tx, candidate, data.exported_at)?);
            }
            if local_canonical[&candidate] == incoming {
                for mark in event.results.iter().filter(|r| r.cash_paid_revision > 0) {
                    let player = mapped(players, mark.player_id)?;
                    let updated=tx.execute("UPDATE results SET prize_paid=?1,bounty_paid_cents=?2,cash_paid_revision=?3
                        WHERE tournament_id=?4 AND player_id=?5 AND cash_paid_revision<?3",
                        params![mark.prize_paid,mark.bounty_paid_cents,mark.cash_paid_revision,candidate,player])?;
                    if updated > 0 {
                        report.payout_updates += 1;
                        report.notes.push(format!("Updated cash payout for player {player} in “{}”.",t.name));
                    } else if tx.query_row("SELECT prize_paid!=?1 OR bounty_paid_cents!=?2 FROM results WHERE tournament_id=?3 AND player_id=?4",
                        params![mark.prize_paid,mark.bounty_paid_cents,candidate,player],|r|r.get::<_,bool>(0))? {
                        report.notes.push(format!("Conflicting cash payout for player {player} in “{}”. Kept the local payment.",t.name));
                    }
                }
                outcome.ids.insert(t.id, candidate);
                candidates.remove(index);
                report.tournaments.matched += 1;
                report.skipped.push(t.name.clone());
                break;
            }
        }
    }
    for event in &mut data.tournaments {
        let t = &event.tournament;
        if outcome.ids.contains_key(&t.id) {
            continue;
        }
        let mut zero_event_credit = zero_all;
        if existing.get_mut(&identity(t)).and_then(Vec::pop).is_some() {
            report.conflicts.push(t.name.clone());
            outcome.conflicts += 1;
            if !mode.changed_as_copy {
                // An unresolved conflict gets no ID, so credit
                // stays unlinked; its accrual is held back.
                for (file_player, accrual) in file_accrual_by_player(event) {
                    let player = mapped(players, file_player)?;
                    let total = outcome.conflict_accrual.entry(player).or_default();
                    *total = total.saturating_add(accrual);
                }
                continue;
            }
            zero_event_credit = true;
        }
        report.tournaments.added += 1;
        report.paused += usize::from(t.status == "running");
        report.entries += event.entries.len();
        report.results += event.results.len();
        report.bounties += event.bounty_events.len();
        report.arrivals += event.arrivals.len();
        let (tid, accruals) = event.restore(
            tx,
            data.exported_at,
            players,
            profiles,
            seasons,
            zero_event_credit,
        )?;
        for (player, totals) in accruals {
            if totals.excluded_cents != 0 {
                let excluded = outcome.excluded.entry(player).or_default();
                *excluded = excluded.saturating_add(totals.excluded_cents);
            }
            outcome.added.entry(player).or_default().add(totals);
        }
        outcome.ids.insert(event.tournament.id, tid);
        report.added_tournament_ids.push(tid);
    }
    Ok(outcome)
}

fn merge_credit_settings(
    tx: &Connection,
    credit: &CreditExport,
    roster: &[db::Player],
    players: &IdMap,
    replace: bool,
    report: &mut Report,
) -> Result<(), ApiError> {
    let local = json!(super::credit::load_settings(tx)?);
    let incoming = json!(credit.settings);
    for (field, value) in incoming.as_object().expect("credit settings object") {
        if value != &local[field] {
            report
                .credit_changes
                .push(json!({"field":field,"before":local[field],"after":value}));
        }
    }
    if replace {
        super::credit::save_settings(tx, &credit.settings)?;
    }
    let names: HashMap<_, _> = roster.iter().map(|p| (p.id, &p.name)).collect();
    for account in &credit.accounts {
        let player_id = mapped(players, account.player_id)?;
        let current = super::credit::load_account(tx, player_id)?;
        if current.credit_limit_cents != account.credit_limit_cents {
            report.credit_changes.push(json!({
                "player": names[&account.player_id],
                "field": "credit_limit_cents",
                "before": current.credit_limit_cents,
                "after": account.credit_limit_cents,
            }));
        }
        if replace {
            super::credit::save_account(tx, player_id, account.credit_limit_cents)?;
        }
    }
    Ok(())
}

/// Per-player outcome of merging event-credit adjustments.
#[derive(Default, Clone, Copy)]
struct AdjustmentStats {
    added_net_cents: i64,
    positive_cents: i64,
    /// Signed (negative) gross of newly added negative rows.
    negative_cents: i64,
    added: usize,
    matched: usize,
}

/// Merge event-credit adjustments, deduping by content
/// (consuming each local match once) so re-importing the same
/// file never double-redeems. Runs after tournaments merge, so
/// entry accruals are in place. The caller checks the
/// resulting balances (a file whose redemptions outrun the
/// credit in the file and already here is refused whole).
fn merge_event_credit_adjustments(
    tx: &Connection,
    adjustments: &[EventCreditAdjustmentExport],
    players: &IdMap,
    report: &mut Report,
) -> Result<HashMap<i64, AdjustmentStats>, ApiError> {
    let mut local: HashMap<(i64, String, i64, i64, String), usize> = HashMap::new();
    {
        let mut stmt = tx.prepare(
            "SELECT player_id, kind, amount_cents, created_at, note \
             FROM event_credit_adjustments",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        for row in rows {
            *local.entry(row?).or_default() += 1;
        }
    }
    let mut stats: HashMap<i64, AdjustmentStats> = HashMap::new();
    let mut ordered: Vec<&EventCreditAdjustmentExport> = adjustments.iter().collect();
    ordered.sort_by_key(|a| a.id);
    for adj in ordered {
        let player_id = mapped(players, adj.player_id)?;
        let key = (
            player_id,
            adj.kind.clone(),
            adj.amount_cents,
            adj.created_at,
            adj.note.clone(),
        );
        if let Some(count) = local.get_mut(&key).filter(|c| **c > 0) {
            *count -= 1;
            report.event_credit_adjustments.matched += 1;
            stats.entry(player_id).or_default().matched += 1;
            continue;
        }
        tx.execute(
            "INSERT INTO event_credit_adjustments (player_id, kind, amount_cents, note, created_at) \
             VALUES (?1,?2,?3,?4,?5)",
            params![player_id, adj.kind, adj.amount_cents, adj.note, adj.created_at],
        )?;
        report.event_credit_adjustments.added += 1;
        let player_stats = stats.entry(player_id).or_default();
        player_stats.added += 1;
        player_stats.added_net_cents = player_stats
            .added_net_cents
            .saturating_add(adj.amount_cents);
        if adj.amount_cents > 0 {
            player_stats.positive_cents =
                player_stats.positive_cents.saturating_add(adj.amount_cents);
        } else {
            player_stats.negative_cents =
                player_stats.negative_cents.saturating_add(adj.amount_cents);
        }
    }
    Ok(stats)
}

fn merge_transactions(
    tx: &Connection,
    transactions: &[CreditTxnExport],
    players: &IdMap,
    tournament_ids: &IdMap,
    report: &mut Report,
) -> Result<IdMap, ApiError> {
    // Dedupe by content, consuming each local match once, so
    // re-importing the same file never doubles the ledger.
    let local = super::credit::load_all_txns(tx)?;
    // Borrow text from the two ledgers. Never build or parse a delimited key.
    let mut local_keys = HashMap::new();
    for (&pid, rows) in &local {
        for row in rows {
            let key = (pid, &row.kind, row.amount_cents, row.created_at, &row.note);
            local_keys
                .entry(key)
                .or_insert_with(std::collections::VecDeque::new)
                .push_back(row);
        }
    }
    // A link is safe to repair only for a single row on each side.
    let mut key_counts = HashMap::new();
    let mut ordered = Vec::with_capacity(transactions.len());
    for txn in transactions {
        let pid = mapped(players, txn.player_id)?;
        let key = (pid, &txn.kind, txn.amount_cents, txn.created_at, &txn.note);
        *key_counts
            .entry(key)
            .or_insert_with(|| local_keys.get(&key).map_or(0, |rows| rows.len())) += 1;
        ordered.push((key, txn));
    }
    let mut txn_ids: IdMap = HashMap::new();
    ordered.sort_by_key(|(_, t)| t.id);
    // Pass 1: insert/match every transaction with no
    // reversal link. A void may precede its target in ID
    // order; resolving links inline silently dropped those,
    // and the target could then be voided a second time.
    for &(key, txn) in &ordered {
        let player_id = key.0;
        let tournament_id = txn
            .tournament_id
            .and_then(|id| tournament_ids.get(&id).copied());
        if let Some(local) = local_keys.get_mut(&key).and_then(|rows| rows.pop_front()) {
            let local_id = local.id;
            if local.interest_through_at != txn.interest_through_at
                || (txn.recorded_at != 0 && local.recorded_at != txn.recorded_at)
            {
                report.credit_warnings.push(format!("Transaction {local_id} has different recording or interest dates. Kept local dates and tournament link."));
            } else if let Some(link) = tournament_id {
                if local.tournament_id.is_none() && key_counts[&key] == 2 {
                    tx.execute(
                        "UPDATE credit_transactions SET tournament_id=?1 WHERE id=?2",
                        params![link, local_id],
                    )?;
                    report.credit_links += 1;
                } else if local.tournament_id != Some(link) {
                    report.credit_warnings.push(format!("Transaction {local_id} has an ambiguous or conflicting tournament. Kept its existing link."));
                }
            }
            txn_ids.insert(txn.id, local_id);
            report.credit_transactions.matched += 1;
            continue;
        }
        let id = super::credit::insert_txn(
            tx,
            player_id,
            &crate::credit::CreditTxn {
                id: 0,
                kind: txn.kind.clone(),
                amount_cents: txn.amount_cents,
                note: txn.note.clone(),
                tournament_id,
                // Reversal links are patched in pass 2
                // below, once every target has a local ID.
                reverses_id: None,
                interest_through_at: txn.interest_through_at,
                created_at: txn.created_at,
                recorded_at: txn.recorded_at,
            },
        )?;
        txn_ids.insert(txn.id, id);
        report.credit_transactions.added += 1;
    }

    // Resolve voids only after every target has a local ID.
    for (_, txn) in ordered {
        let Some(target) = txn.reverses_id else {
            continue;
        };
        let id = mapped(&txn_ids, txn.id)?;
        let target = mapped(&txn_ids, target)?;
        let current: Option<i64> = tx.query_row(
            "SELECT reverses_id FROM credit_transactions WHERE id=?1",
            [id],
            |r| r.get(0),
        )?;
        if current == Some(target) {
            continue;
        }
        let invalid: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM credit_transactions
              WHERE reverses_id IN (?1,?2) OR (id=?2 AND reverses_id IS NOT NULL))",
            params![id, target],
            |r| r.get(0),
        )?;
        if current.is_some() || invalid {
            return Err(bad(
                "Conflicting credit reversal. Check the original transaction and existing voids.",
            ));
        }
        tx.execute(
            "UPDATE credit_transactions SET reverses_id=?1 WHERE id=?2",
            params![target, id],
        )?;
    }
    Ok(txn_ids)
}

#[allow(clippy::too_many_arguments)]
fn session_key(
    name: &str,
    opened_at: i64,
    stakes_label: &str,
    small_blind_cents: i64,
    big_blind_cents: i64,
    min_buyin_cents: i64,
    max_buyin_cents: i64,
    seats: i64,
    status: &str,
    closed_at: Option<i64>,
    counted_chips_cents: Option<i64>,
    close_discrepancy_cents: Option<i64>,
    closed_gap_secs: i64,
    notes: &str,
) -> String {
    // JSON array string: unambiguous for arbitrary names/notes,
    // unlike a delimited join (and a 13-tuple has no Hash impl).
    json!([
        name,
        opened_at,
        stakes_label,
        small_blind_cents,
        big_blind_cents,
        min_buyin_cents,
        max_buyin_cents,
        seats,
        status,
        closed_at,
        counted_chips_cents,
        close_discrepancy_cents,
        closed_gap_secs,
        notes
    ])
    .to_string()
}

/// Merge cash sessions/seats/entries, consuming each local
/// match once, so re-importing the same file never doubles the
/// ledger — and re-importing a *stale* file never resurrects a
/// superseded version either. Sessions match by portable ID, with
/// content and opening details as a fallback for old archives.
///
/// - exact content matches first (the identical re-import);
/// - then identity matches (seat
///   session+player+joined_at, entry
///   session+player+kind+created_at) reconcile mutable state
///   explicitly: a newer edit/void/close/leave in the file
///   updates the local row, a stale version in the file is
///   kept out and noted, never inserted as an additional row.
///
/// A seat row whose player is already active in the session, or
/// whose seat is taken, is counted skipped (with a note), not
/// matched — the live invariants (one active row per player,
/// one player per seat) win over file contents.
#[allow(clippy::too_many_arguments)]
fn merge_cash(
    tx: &Connection,
    cash: &CashExport,
    players: &IdMap,
    tournaments: &IdMap,
    seasons: &IdMap,
    report: &mut Report,
) -> Result<IdMap, ApiError> {
    use std::collections::VecDeque;
    // Portable IDs take priority. Older archives fall back to content and opening details.
    let local_session_rows = super::cash::load_sessions(tx)?;
    let mut local_sessions: std::collections::HashMap<String, VecDeque<i64>> =
        std::collections::HashMap::new();
    let mut session_identity: std::collections::HashMap<(String, i64), VecDeque<i64>> =
        std::collections::HashMap::new();
    let mut local_by_id: std::collections::HashMap<i64, super::cash::CashSessionRow> =
        std::collections::HashMap::new();
    let legacy = cash.sessions.iter().any(|s| s.portable_id.is_empty());
    for local in &local_session_rows {
        local_by_id.insert(local.id, local.clone());
        if !legacy {
            continue;
        }
        local_sessions
            .entry(session_key(
                &local.name,
                local.opened_at,
                &local.stakes_label,
                local.small_blind_cents,
                local.big_blind_cents,
                local.min_buyin_cents,
                local.max_buyin_cents,
                local.seats,
                &local.status,
                local.closed_at,
                local.counted_chips_cents,
                local.close_discrepancy_cents,
                local.closed_gap_secs,
                &local.notes,
            ))
            .or_default()
            .push_back(local.id);
        session_identity
            .entry((local.name.clone(), local.opened_at))
            .or_default()
            .push_back(local.id);
    }
    let portable: HashMap<_, _> = local_session_rows
        .iter()
        .filter(|s| !s.portable_id.is_empty())
        .map(|s| (s.portable_id.as_str(), s.id))
        .collect();
    let mut session_ids: IdMap = cash
        .sessions
        .iter()
        .filter_map(|s| {
            portable
                .get(s.portable_id.as_str())
                .map(|&local| (s.id, local))
        })
        .collect();
    let mut consumed_sessions: HashSet<_> = session_ids.values().copied().collect();
    let mut pending_closes = std::collections::BTreeMap::new();
    // Sessions inserted by this import already closed: the
    // pre-existing-session seat guard below cannot see them, so
    // active seat rows for them are refused here too (archive
    // validation rejects them first; this keeps the invariant
    // if a caller ever bypasses it).
    let mut inserted_closed: HashSet<i64> = HashSet::new();
    let mut closing_seats = HashSet::new();
    let mut divergent = HashSet::new();
    // Reserve exact legacy matches before matching edited legacy sessions.
    for session in cash.sessions.iter().filter(|s| s.portable_id.is_empty()) {
        let key = session_key(
            &session.name,
            session.opened_at,
            &session.stakes_label,
            session.small_blind_cents,
            session.big_blind_cents,
            session.min_buyin_cents,
            session.max_buyin_cents,
            session.seats,
            &session.status,
            session.closed_at,
            session.counted_chips_cents,
            session.close_discrepancy_cents,
            session.closed_gap_secs,
            &session.notes,
        );
        if let Some(local_id) = local_sessions.get_mut(&key).and_then(|ids| {
            let pos = ids.iter().position(|id| !consumed_sessions.contains(id))?;
            ids.remove(pos)
        }) {
            consumed_sessions.insert(local_id);
            session_ids.insert(session.id, local_id);
        }
    }
    // Pass 2: identity matches (same name and opened_at, the
    // cash analogue of tournament identity) and inserts.
    for session in &cash.sessions {
        let matched = session_ids.get(&session.id).copied().or_else(|| {
            if !session.portable_id.is_empty() {
                return None;
            }
            let candidates =
                session_identity.get_mut(&(session.name.clone(), session.opened_at))?;
            let pos = candidates
                .iter()
                .position(|id| !consumed_sessions.contains(id))?;
            candidates.remove(pos)
        });
        if let Some(local_id) = matched {
            consumed_sessions.insert(local_id);
            session_ids.insert(session.id, local_id);
            report.cash_sessions.matched += 1;
            let local = &local_by_id[&local_id];
            if local.opened_at != session.opened_at {
                return Err(bad(
                    "Cash session ID conflicts with a different opening time",
                ));
            }
            if local.status == "open"
                && session.status == "closed"
                && local.closed_gap_secs == session.closed_gap_secs
            {
                let closed_at = session
                    .closed_at
                    .ok_or_else(|| bad("Missing cash closing time"))?;
                pending_closes.insert(local_id, (session, closed_at));
            }
            if local.name != session.name || local.seats != session.seats {
                report.notes.push(format!(
                    "Matched cash session “{}”. Kept local name “{}” and its {} seats.",
                    session.name, local.name, local.seats
                ));
            }
            fill_session_links(tx, session, local_id, &local_by_id, tournaments, seasons)?;
            continue;
        }
        if session.portable_id.is_empty()
            && local_session_rows.iter().any(|s| {
                s.opened_at == session.opened_at
                    && s.name != session.name
                    && !consumed_sessions.contains(&s.id)
            })
        {
            return Err(bad(format!(
                "Legacy cash session “{}” may have been renamed. Match the names \
                 before importing or restore to a separate database.",
                session.name
            )));
        }
        let row = super::cash::CashSessionRow {
            portable_id: session.portable_id.clone(),
            id: 0,
            name: session.name.clone(),
            stakes_label: session.stakes_label.clone(),
            small_blind_cents: session.small_blind_cents,
            big_blind_cents: session.big_blind_cents,
            min_buyin_cents: session.min_buyin_cents,
            max_buyin_cents: session.max_buyin_cents,
            seats: session.seats,
            status: session.status.clone(),
            tournament_id: None,
            season_id: None,
            opened_at: session.opened_at,
            closed_at: session.closed_at,
            counted_chips_cents: session.counted_chips_cents,
            close_discrepancy_cents: session.close_discrepancy_cents,
            closed_gap_secs: session.closed_gap_secs,
            notes: session.notes.clone(),
        };
        // An unresolved/conflicting tournament/season stays
        // unlinked (e.g. seasons module off: the seasons map is
        // empty, so the link simply does not land).
        let tournament_id = session
            .tournament_id
            .and_then(|id| tournaments.get(&id).copied());
        let season_id = session.season_id.and_then(|id| seasons.get(&id).copied());
        let id = super::cash::insert_session_row(tx, &row, tournament_id, season_id)?;
        if session.status == "closed" {
            inserted_closed.insert(id);
        }
        session_ids.insert(session.id, id);
        report.cash_sessions.added += 1;
    }

    // Seats: exact, then identity, then conflict/insert.
    let local_seats = super::cash::load_all_seats(tx)?;
    type SeatKey = (i64, i64, Option<i64>, Option<i64>, String, i64, Option<i64>);
    let mut seat_keys: std::collections::HashMap<SeatKey, VecDeque<i64>> =
        std::collections::HashMap::new();
    let mut seat_identity: std::collections::HashMap<
        (i64, i64, i64),
        VecDeque<super::cash::CashSeatRow>,
    > = std::collections::HashMap::new();
    let mut played = HashSet::new();
    let mut waiting = HashMap::new();
    let mut reorder = HashSet::new();
    let mut blocked = HashSet::new();
    let mut active: HashSet<(i64, i64)> = HashSet::new();
    let mut taken: HashSet<(i64, i64)> = HashSet::new();
    for local in &local_seats {
        seat_keys
            .entry((
                local.session_id,
                local.player_id,
                local.seat_no,
                local.waitlist_pos,
                local.status.clone(),
                local.joined_at,
                local.left_at,
            ))
            .or_default()
            .push_back(local.id);
        seat_identity
            .entry((local.session_id, local.player_id, local.joined_at))
            .or_default()
            .push_back(local.clone());
        if local.seat_no.is_some() {
            played.insert((local.session_id, local.player_id));
        }
        if local.status == "waitlist" {
            waiting.insert((local.session_id, local.player_id), local);
        }
        if local.status != "left" {
            active.insert((local.session_id, local.player_id));
        }
        if local.status == "seated" {
            if let Some(seat_no) = local.seat_no {
                taken.insert((local.session_id, seat_no));
            }
        }
    }
    let mut consumed_seats: HashSet<i64> = HashSet::new();
    let mut seat_done: Vec<bool> = vec![false; cash.seats.len()];
    let mut stale_seats = 0usize;
    let mut conflict_seats = 0usize;
    // Pass 1: exact.
    for (index, seat) in cash.seats.iter().enumerate() {
        let session_id = mapped(&session_ids, seat.session_id)?;
        let player_id = mapped(players, seat.player_id)?;
        let key = (
            session_id,
            player_id,
            seat.seat_no,
            seat.waitlist_pos,
            seat.status.clone(),
            seat.joined_at,
            seat.left_at,
        );
        if let Some(local_id) = seat_keys.get_mut(&key).and_then(VecDeque::pop_front) {
            consumed_seats.insert(local_id);
            seat_done[index] = true;
            report.cash_seats.matched += 1;
        }
    }
    // Pass 2: identity reconcile, conflict, or insert.
    for (index, seat) in cash.seats.iter().enumerate() {
        if seat_done[index] {
            continue;
        }
        let session_id = mapped(&session_ids, seat.session_id)?;
        let player_id = mapped(players, seat.player_id)?;
        let local_session = local_by_id.get(&session_id);
        let chair_conflict = seat.status == "seated"
            && seat.seat_no.is_some_and(|n| {
                taken.contains(&(session_id, n)) || local_session.is_some_and(|s| n > s.seats)
            });
        // Admission resets joined_at. Promote an older waitlist row in place,
        // including when the player has since left the table.
        if let Some(wait) = waiting.get(&(session_id, player_id)).filter(|w| {
            !consumed_seats.contains(&w.id)
                && seat.seat_no.is_some()
                && seat.joined_at >= w.joined_at
        }) {
            if chair_conflict {
                blocked.insert((session_id, player_id));
                divergent.insert(session_id);
                conflict_seats += 1;
                report.cash_seats.skipped += 1;
                continue;
            }
            played.insert((session_id, player_id));
            tx.execute(
                "UPDATE cash_seats SET status=?1, seat_no=?2, joined_at=?3, \
                 left_at=?4, waitlist_pos=NULL WHERE id=?5",
                params![
                    seat.status,
                    seat.seat_no,
                    seat.joined_at,
                    seat.left_at,
                    wait.id
                ],
            )?;
            consumed_seats.insert(wait.id);
            reorder.insert(session_id);
            if let Some(n) = seat.seat_no.filter(|_| seat.status == "seated") {
                taken.insert((session_id, n));
            } else {
                active.remove(&(session_id, player_id));
            }
            report.cash_seats.matched += 1;
            continue;
        }
        let identity_match = seat_identity
            .get_mut(&(session_id, player_id, seat.joined_at))
            .and_then(|candidates| {
                let pos = candidates
                    .iter()
                    .position(|row| !consumed_seats.contains(&row.id))?;
                candidates.remove(pos)
            });
        if let Some(local) = identity_match {
            consumed_seats.insert(local.id);
            if seat.status == "left" && local.status != "left" {
                // A remote close ends every active stint at once. Don't clear
                // local chairs until we know the whole snapshot reconciles.
                if pending_closes
                    .get(&session_id)
                    .is_some_and(|(_, time)| Some(*time) == seat.left_at)
                {
                    if local.seat_no != seat.seat_no {
                        divergent.insert(session_id);
                    }
                    closing_seats.insert(local.id);
                    report.cash_seats.matched += 1;
                    continue;
                }
                // The file saw this player leave; the local row
                // is the older, still-active version.
                tx.execute(
                    "UPDATE cash_seats SET status='left', waitlist_pos=NULL, \
                     seat_no=?1, left_at=?2 WHERE id=?3",
                    params![seat.seat_no.or(local.seat_no), seat.left_at, local.id],
                )?;
                active.remove(&(session_id, player_id));
                if let Some(seat_no) = local.seat_no {
                    taken.remove(&(session_id, seat_no));
                }
                report.cash_seats.matched += 1;
            } else {
                // Local row already left (or otherwise moved
                // on): the file's version is stale and must not
                // resurrect an active seat.
                divergent.insert(session_id);
                stale_seats += 1;
                report.cash_seats.matched += 1;
            }
            continue;
        }
        if (seat.status != "left" && active.contains(&(session_id, player_id))) || chair_conflict {
            divergent.insert(session_id);
            if seat.status == "seated" {
                blocked.insert((session_id, player_id));
            }
            conflict_seats += 1;
            report.cash_seats.skipped += 1;
            continue;
        }
        if local_session.is_some_and(|s| s.status == "closed")
            || (inserted_closed.contains(&session_id) && seat.status != "left")
        {
            return Err(bad(
                "Reopen the closed cash session before merging new seats",
            ));
        }
        if seat.status == "waitlist" {
            reorder.insert(session_id);
        }
        let row = super::cash::CashSeatRow {
            id: 0,
            session_id,
            player_id,
            seat_no: seat.seat_no,
            waitlist_pos: seat.waitlist_pos,
            status: seat.status.clone(),
            joined_at: seat.joined_at,
            left_at: seat.left_at,
        };
        super::cash::insert_seat_row(tx, &row, session_id, player_id)?;
        if seat.seat_no.is_some() {
            played.insert((session_id, player_id));
        }
        if seat.status != "left" {
            active.insert((session_id, player_id));
        }
        if seat.status == "seated" {
            if let Some(seat_no) = seat.seat_no {
                taken.insert((session_id, seat_no));
            }
        }
        report.cash_seats.added += 1;
    }
    for id in reorder {
        super::cash::renumber_waitlist(tx, id)?;
    }
    if stale_seats > 0 {
        report.notes.push(format!(
            "{stale_seats} cash seat row(s) in the file were superseded here \
             (the player has since left or moved); kept the local rows"
        ));
    }
    if conflict_seats > 0 {
        report.notes.push(format!(
            "{conflict_seats} cash seat row(s) conflicted with who is already \
             seated or waitlisted here and were skipped"
        ));
    }

    // Entries: exact, then identity reconcile, then insert.
    let local_entries = super::cash::load_all_entries(tx)?;
    type EntryKey = (
        i64,
        i64,
        String,
        i64,
        Option<i64>,
        String,
        Option<i64>,
        i64,
        Option<i64>,
        Option<i64>,
    );
    let mut entry_keys: std::collections::HashMap<EntryKey, VecDeque<i64>> =
        std::collections::HashMap::new();
    let mut entry_identity: std::collections::HashMap<
        (i64, i64, String, i64),
        VecDeque<super::cash::CashEntryRow>,
    > = std::collections::HashMap::new();
    for local in &local_entries {
        entry_keys
            .entry((
                local.session_id,
                local.player_id,
                local.kind.clone(),
                local.amount_cents,
                local.chips,
                local.note.clone(),
                local.voided_at,
                local.created_at,
                local.edited_at,
                local.original_amount_cents,
            ))
            .or_default()
            .push_back(local.id);
        entry_identity
            .entry((
                local.session_id,
                local.player_id,
                local.kind.clone(),
                local.created_at,
            ))
            .or_default()
            .push_back(local.clone());
    }
    let mut consumed_entries: HashSet<i64> = HashSet::new();
    let mut entry_done: Vec<bool> = vec![false; cash.entries.len()];
    // Pass 1: exact.
    for (index, entry) in cash.entries.iter().enumerate() {
        let session_id = mapped(&session_ids, entry.session_id)?;
        let player_id = mapped(players, entry.player_id)?;
        let key = (
            session_id,
            player_id,
            entry.kind.clone(),
            entry.amount_cents,
            entry.chips,
            entry.note.clone(),
            entry.voided_at,
            entry.created_at,
            entry.edited_at,
            entry.original_amount_cents,
        );
        if let Some(local_id) = entry_keys.get_mut(&key).and_then(VecDeque::pop_front) {
            consumed_entries.insert(local_id);
            entry_done[index] = true;
            report.cash_entries.matched += 1;
        }
    }
    // Remaining counts per identity group bound the pairing: at
    // most min(incoming, local) rows pair up as versions of one
    // entry; any excess incoming rows are genuinely new entries
    // (two same-second buy-ins are indistinguishable from an
    // edit, so the pairing — and the note below — is the
    // visible, conservative choice).
    let mut incoming_remaining: std::collections::HashMap<(i64, i64, String, i64), usize> =
        std::collections::HashMap::new();
    for (index, entry) in cash.entries.iter().enumerate() {
        if entry_done[index] {
            continue;
        }
        let session_id = mapped(&session_ids, entry.session_id)?;
        let player_id = mapped(players, entry.player_id)?;
        *incoming_remaining
            .entry((session_id, player_id, entry.kind.clone(), entry.created_at))
            .or_default() += 1;
    }
    let mut paired: std::collections::HashMap<(i64, i64, String, i64), usize> =
        std::collections::HashMap::new();
    // Local rows left per identity group after exact matching,
    // counted once (not re-filtered per incoming row).
    let local_remaining_counts: std::collections::HashMap<(i64, i64, String, i64), usize> =
        entry_identity
            .iter()
            .map(|(identity, rows)| {
                (
                    identity.clone(),
                    rows.iter()
                        .filter(|row| !consumed_entries.contains(&row.id))
                        .count(),
                )
            })
            .collect();
    let mut stale_entries = 0usize;
    let mut updated_entries = 0usize;
    for (index, entry) in cash.entries.iter().enumerate() {
        if entry_done[index] {
            continue;
        }
        let session_id = mapped(&session_ids, entry.session_id)?;
        let player_id = mapped(players, entry.player_id)?;
        if blocked.contains(&(session_id, player_id)) || !played.contains(&(session_id, player_id))
        {
            return Err(bad(format!(
                "Resolve the cash seat conflict for player {player_id} in session {session_id} \
                 before importing a {} cent {}. No changes applied.",
                entry.amount_cents, entry.kind
            )));
        }
        let closed = local_by_id
            .get(&session_id)
            .is_some_and(|s| s.status == "closed");
        let identity = (session_id, player_id, entry.kind.clone(), entry.created_at);
        let local_remaining = local_remaining_counts.get(&identity).copied().unwrap_or(0);
        let pair_budget = incoming_remaining[&identity].min(local_remaining);
        let identity_match = if paired.get(&identity).copied().unwrap_or(0) < pair_budget {
            entry_identity.get_mut(&identity).and_then(|candidates| {
                // Prefer a candidate chained to this version by
                // the edit audit trail (or the same amount, for
                // a void/note-only change).
                let chained = candidates.iter().position(|row| {
                    !consumed_entries.contains(&row.id)
                        && (row.original_amount_cents == Some(entry.amount_cents)
                            || entry.original_amount_cents == Some(row.amount_cents)
                            || row.amount_cents == entry.amount_cents)
                });
                let pos = chained.or_else(|| {
                    candidates
                        .iter()
                        .position(|row| !consumed_entries.contains(&row.id))
                })?;
                candidates.remove(pos)
            })
        } else {
            None
        };
        if let Some(local) = identity_match {
            consumed_entries.insert(local.id);
            *paired.entry(identity).or_default() += 1;
            let incoming_newer = entry.edited_at.unwrap_or(0) > local.edited_at.unwrap_or(0)
                || (entry.voided_at.is_some() && local.voided_at.is_none());
            let local_newer = local.edited_at.unwrap_or(0) > entry.edited_at.unwrap_or(0)
                || (local.voided_at.is_some() && entry.voided_at.is_none());
            if incoming_newer && !local_newer {
                if closed {
                    return Err(bad(
                        "Reopen the closed cash session before importing ledger changes",
                    ));
                }
                tx.execute(
                    "UPDATE cash_entries SET amount_cents=?1, chips=?2, note=?3, \
                     voided_at=?4, edited_at=?5, original_amount_cents=?6 WHERE id=?7",
                    params![
                        entry.amount_cents,
                        entry.chips,
                        entry.note,
                        entry.voided_at,
                        entry.edited_at,
                        entry.original_amount_cents,
                        local.id
                    ],
                )?;
                updated_entries += 1;
            } else {
                // Stale (or diverged) version: keep local, do
                // not insert a second ledger row.
                divergent.insert(session_id);
                stale_entries += 1;
            }
            report.cash_entries.matched += 1;
            continue;
        }
        if closed {
            return Err(bad(
                "Reopen the closed cash session before importing new entries",
            ));
        }
        let row = super::cash::CashEntryRow {
            id: 0,
            session_id,
            player_id,
            kind: entry.kind.clone(),
            amount_cents: entry.amount_cents,
            chips: entry.chips,
            note: entry.note.clone(),
            voided_at: entry.voided_at,
            created_at: entry.created_at,
            edited_at: entry.edited_at,
            original_amount_cents: entry.original_amount_cents,
        };
        super::cash::insert_entry_row(tx, &row, session_id, player_id)?;
        report.cash_entries.added += 1;
    }
    if stale_entries > 0 {
        report.notes.push(format!(
            "{stale_entries} cash entr{} in the file were older versions of \
             entries edited or voided here; kept the local versions",
            if stale_entries == 1 { "y" } else { "ies" }
        ));
    }
    if updated_entries > 0 {
        report.notes.push(format!(
            "{updated_entries} cash entr{} updated from the file \
             (newer edit or void)",
            if updated_entries == 1 { "y" } else { "ies" }
        ));
    }
    // Only carry a close across when every local row is represented and
    // the merged ledger and seats agree with the remote closing snapshot.
    divergent.extend(
        local_seats
            .iter()
            .filter(|s| !consumed_seats.contains(&s.id))
            .map(|s| s.session_id),
    );
    divergent.extend(
        local_entries
            .iter()
            .filter(|e| !consumed_entries.contains(&e.id))
            .map(|e| e.session_id),
    );
    for (id, (session, closed_at)) in pending_closes {
        let totals = super::cash::session_totals(&super::cash::load_entries(tx, id)?);
        let gap = crate::cash::discrepancy_cents(&totals, session.counted_chips_cents.unwrap_or(0));
        if divergent.contains(&id)
            || session.close_discrepancy_cents.is_some_and(|d| d != gap)
            || super::cash::load_seats(tx, id)?
                .iter()
                .any(|s| s.status != "left" && !closing_seats.contains(&s.id))
        {
            report.notes.push(format!(
                "Kept “{}” open because local activity differs. Recount the table before closing.",
                session.name
            ));
            continue;
        }
        super::cash::close_rows(tx, id, closed_at, session.counted_chips_cents, gap)?;
        report.notes.push(format!(
            "Closed “{}” from the matching cash session in the file.",
            session.name
        ));
    }
    Ok(session_ids)
}

/// Fill a matched session's tournament/season links from the
/// file when it is unlinked locally and the linked record
/// landed. An existing different link is never overwritten.
fn fill_session_links(
    tx: &Connection,
    session: &CashSessionExport,
    local_id: i64,
    local_by_id: &std::collections::HashMap<i64, super::cash::CashSessionRow>,
    tournaments: &IdMap,
    seasons: &IdMap,
) -> Result<(), ApiError> {
    let Some(local) = local_by_id.get(&local_id) else {
        return Ok(());
    };
    if local.tournament_id.is_none() {
        if let Some(tournament_id) = session
            .tournament_id
            .and_then(|id| tournaments.get(&id).copied())
        {
            tx.execute(
                "UPDATE cash_sessions SET tournament_id=?1 WHERE id=?2",
                params![tournament_id, local_id],
            )?;
        }
    }
    if local.season_id.is_none() {
        if let Some(season_id) = session.season_id.and_then(|id| seasons.get(&id).copied()) {
            tx.execute(
                "UPDATE cash_sessions SET season_id=?1 WHERE id=?2",
                params![season_id, local_id],
            )?;
        }
    }
    Ok(())
}

/// Merge settle-up checklists by identity, so re-importing the
/// same file never doubles a checklist or its paid marks — and
/// re-importing a stale file never duplicates a transfer that
/// has since been marked paid/recorded, nor resurrects a
/// checklist that was replaced by a different mode/host/absorb
/// setting (one active checklist per night, import included).
///
/// A checklist is identified by (source, mode, host, absorb);
/// a transfer by that plus from/to/amount. Mutable state —
/// payment corrections travel with their timestamp. An explicit
/// unmark wins a same-second tie. An incoming checklist overlapping a
/// different local checklist for the same night, or whose
/// transfer set differs from the local checklist with the same
/// identity, is skipped whole with a note (the checklist is
/// derived from the nets, which did import; regenerating
/// locally recreates it). Rows whose source module is disabled
/// are skipped with a note; the rest still land. Mixed rows
/// resolve to the tournament (current files key them by
/// tournament; older files keyed them by cash session, resolved
/// through the session's link in the file).
#[allow(clippy::too_many_arguments)]
fn merge_settlements(
    tx: &Connection,
    settlements: &[SettlementExport],
    checklists: &[ChecklistExport],
    players: &IdMap,
    tournaments: &IdMap,
    cash_sessions: &IdMap,
    credit_txns: &IdMap,
    session_tournaments: &HashMap<i64, Option<i64>>,
    modules: crate::modules::Modules,
    report: &mut Report,
) -> Result<(), ApiError> {
    use std::collections::VecDeque;
    // Checklist identity and transfer identity, as JSON strings
    // (unambiguous for arbitrary kinds/modes).
    let identity =
        |kind: &str, source_id: i64, mode: &str, host: Option<i64>, absorb: bool| -> String {
            json!([kind, source_id, mode, host, absorb]).to_string()
        };
    let row_identity = |row: &super::settle::SettlementRow| {
        identity(
            &row.source_kind,
            row.source_id,
            &row.mode,
            row.host_player_id,
            row.absorb_residual,
        )
    };
    let transfer_key = |row: &super::settle::SettlementRow| {
        json!([
            row_identity(row),
            row.from_player_id,
            row.to_player_id,
            row.amount_cents
        ])
        .to_string()
    };
    // Resolve a file source to (enabled, local source id).
    let resolve = |kind: &str, source_id: i64, tournament_id: Option<i64>| -> (bool, Option<i64>) {
        match kind {
            "cash" => (modules.cash, cash_sessions.get(&source_id).copied()),
            "mixed" => {
                let local = match tournament_id {
                    // Current format: keyed by tournament.
                    Some(_) => tournaments.get(&source_id).copied(),
                    // Older format: keyed by cash session; the
                    // tournament follows from its link in the
                    // file. Unlinked in the file = unattributed,
                    // cannot attach.
                    None => session_tournaments
                        .get(&source_id)
                        .copied()
                        .flatten()
                        .and_then(|tid| tournaments.get(&tid).copied()),
                };
                (modules.mixed_effective(), local)
            }
            _ => (modules.tournaments, tournaments.get(&source_id).copied()),
        }
    };
    // Sessions a mixed header aggregated, as now linked
    // locally; used for overlap recognition after unlink.
    let mut linked: HashMap<i64, Vec<i64>> = HashMap::new();
    let mut by_session = HashMap::new();
    if modules.mixed_effective() {
        let mut stmt=tx.prepare("SELECT id,tournament_id FROM cash_sessions WHERE tournament_id IS NOT NULL ORDER BY id")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let sid: i64 = row.get(0)?;
            let tid: i64 = row.get(1)?;
            linked.entry(tid).or_default().push(sid);
            by_session.insert(sid, tid);
        }
    }
    let linked_session_ids = |tid: i64| linked.get(&tid).map(Vec::as_slice).unwrap_or_default();
    let session_tournament = |sid: i64| by_session.get(&sid).copied();

    // Local state, loaded once. The tables exist while either
    // source module is enabled (see db::migrate); with both off
    // every row skips below and the tables are never touched.
    let mut local_rows: HashMap<String, VecDeque<super::settle::SettlementRow>> = HashMap::new();
    let mut local_transfers: HashMap<String, Vec<String>> = HashMap::new();
    let mut local_identities: HashSet<String> = HashSet::new();
    // (kind, source_id) per identity, plus a mixed header's
    // aggregated sessions, for overlap checks.
    let mut local_sources: Vec<(String, String, i64, Vec<i64>)> = Vec::new();
    if modules.cash || modules.tournaments {
        for row in super::settle::load_all_settlements(tx)? {
            let id = row_identity(&row);
            if local_identities.insert(id.clone()) {
                local_sources.push((
                    id.clone(),
                    row.source_kind.clone(),
                    row.source_id,
                    Vec::new(),
                ));
            }
            local_transfers
                .entry(id)
                .or_default()
                .push(transfer_key(&row));
            local_rows
                .entry(transfer_key(&row))
                .or_default()
                .push_back(row);
        }
        for header in super::settle::load_all_checklists(tx)? {
            let id = identity(
                &header.source_kind,
                header.source_id,
                &header.mode,
                header.host_player_id,
                header.absorb_residual,
            );
            if local_identities.insert(id.clone()) {
                local_sources.push((
                    id,
                    header.source_kind.clone(),
                    header.source_id,
                    header.cash_session_ids.clone(),
                ));
            } else if !header.cash_session_ids.is_empty() {
                // Row-derived entry above has no composition;
                // the header's snapshot completes it.
                if let Some(entry) = local_sources.iter_mut().find(|(known, ..)| *known == id) {
                    entry.3 = header.cash_session_ids.clone();
                }
            }
        }
    }
    for transfers in local_transfers.values_mut() {
        transfers.sort();
    }

    // Group incoming rows/headers by checklist identity, in
    // first-appearance order.
    struct Group {
        identity: String,
        kind: String,
        source_id: i64,
        mode: String,
        host: Option<i64>,
        absorb: bool,
        generated_at: i64,
        /// Mixed only: sessions the header snapshot names,
        /// remapped to local ids (empty for older files).
        cash_session_ids: Vec<i64>,
        rows: Vec<super::settle::SettlementRow>,
    }
    let mut groups: Vec<Group> = Vec::new();
    let mut group_index: HashMap<String, usize> = HashMap::new();
    let mut group_for = |groups: &mut Vec<Group>,
                         kind: &str,
                         source_id: i64,
                         mode: &str,
                         host: Option<i64>,
                         absorb: bool,
                         generated_at: i64|
     -> usize {
        let id = identity(kind, source_id, mode, host, absorb);
        if let Some(index) = group_index.get(&id) {
            return *index;
        }
        group_index.insert(id.clone(), groups.len());
        groups.push(Group {
            identity: id,
            kind: kind.to_string(),
            source_id,
            mode: mode.to_string(),
            host,
            absorb,
            generated_at,
            cash_session_ids: Vec::new(),
            rows: Vec::new(),
        });
        groups.len() - 1
    };
    let mut skipped_cash = false;
    let mut skipped_tournament = false;
    let mut skipped_mixed = false;
    let mut note_skip = |kind: &str| match kind {
        "cash" => skipped_cash = true,
        "mixed" => skipped_mixed = true,
        _ => skipped_tournament = true,
    };
    for row in settlements {
        let (enabled, source_id) = resolve(&row.source_kind, row.source_id, row.tournament_id);
        if !enabled {
            note_skip(&row.source_kind);
            continue;
        }
        let Some(source_id) = source_id else {
            // The source tournament/session was a conflict or
            // otherwise did not land; its checklist cannot attach.
            report.skipped.push(format!(
                "Settle-up checklist for {} {} (its source was not imported)",
                row.source_kind, row.source_id
            ));
            continue;
        };
        let host = row
            .host_player_id
            .map(|host| mapped(players, host))
            .transpose()?;
        let local_row = super::settle::SettlementRow {
            id: 0,
            source_kind: row.source_kind.clone(),
            source_id,
            mode: row.mode.clone(),
            host_player_id: host,
            absorb_residual: row.absorb_residual,
            from_player_id: mapped(players, row.from_player_id)?,
            to_player_id: mapped(players, row.to_player_id)?,
            amount_cents: row.amount_cents,
            paid_at: row.paid_at,
            paid_changed_at: row.paid_changed_at,
            credit_recorded_at: row.credit_recorded_at,
            tournament_id: (row.source_kind == "mixed").then_some(source_id),
            // Remapped only when the credit section travelled
            // and landed; otherwise the pair stays unidentified
            // and the recorded state is cleared below rather
            // than stranding the transfer as recorded in a
            // ledger that has no such entries.
            credit_repayment_txn_id: row
                .credit_repayment_txn_id
                .and_then(|id| credit_txns.get(&id).copied()),
            credit_withdrawal_txn_id: row
                .credit_withdrawal_txn_id
                .and_then(|id| credit_txns.get(&id).copied()),
            created_at: row.created_at,
        };
        let index = group_for(
            &mut groups,
            &row.source_kind,
            source_id,
            &row.mode,
            host,
            row.absorb_residual,
            row.created_at,
        );
        groups[index].generated_at = groups[index].generated_at.min(row.created_at);
        groups[index].rows.push(local_row);
    }
    // Headers travel in their own right so an empty checklist
    // (everyone square) survives the round trip.
    for header in checklists {
        let (enabled, source_id) =
            resolve(&header.source_kind, header.source_id, header.tournament_id);
        if !enabled {
            note_skip(&header.source_kind);
            continue;
        }
        let Some(source_id) = source_id else {
            report.skipped.push(format!(
                "Settle-up checklist for {} {} (its source was not imported)",
                header.source_kind, header.source_id
            ));
            continue;
        };
        let host = header
            .host_player_id
            .map(|host| mapped(players, host))
            .transpose()?;
        let index = group_for(
            &mut groups,
            &header.source_kind,
            source_id,
            &header.mode,
            host,
            header.absorb_residual,
            header.generated_at,
        );
        groups[index].generated_at = header.generated_at;
        // Remap the aggregated-session snapshot. A named
        // session that did not land (conflict) drops out: it
        // is not on this install, so nothing here needs the
        // coverage recognition for it.
        groups[index].cash_session_ids = header
            .cash_session_ids
            .iter()
            .filter_map(|id| cash_sessions.get(id).copied())
            .collect();
    }

    // Does an incoming checklist settle any of the same money
    // as a known (local or already-accepted) checklist with a
    // different identity? Same source in any setting, or a
    // mixed checklist against its tournament/cash parts.
    let overlaps = |group: &Group, known: &[(String, String, i64, Vec<i64>)]| -> bool {
        known.iter().any(|(known_id, kind, source_id, sessions)| {
            if *known_id == group.identity {
                return false;
            }
            match (group.kind.as_str(), kind.as_str()) {
                (a, b) if a == b => *source_id == group.source_id,
                // The header snapshot names sessions the mixed
                // checklist aggregated even if they have since
                // unlinked (here or on the exporting install).
                ("mixed", "cash") => {
                    group.cash_session_ids.contains(source_id)
                        || linked_session_ids(group.source_id).contains(source_id)
                }
                ("mixed", "tournament") => *source_id == group.source_id,
                ("cash", "mixed") => {
                    session_tournament(group.source_id) == Some(*source_id)
                        || sessions.contains(&group.source_id)
                }
                ("tournament", "mixed") => *source_id == group.source_id,
                _ => false,
            }
        })
    };

    let mut accepted: Vec<(String, String, i64, Vec<i64>)> = Vec::new();
    let mut cleared_recorded = 0usize;
    // Mixed sources keyed by different tournaments can still share
    // cash after unlink/relink. Reject the entire merge, since skipping
    // only a checklist could leave imported ledger postings behind.
    let mut covered_by = HashMap::<i64, i64>::new();
    for (_, kind, tid, snapshot) in &local_sources {
        if kind == "mixed" {
            for &sid in snapshot.iter().chain(linked_session_ids(*tid)) {
                covered_by.insert(sid, *tid);
            }
        }
    }
    // Transactions merge before checklists. Skipping a conflicting
    // checklist must not commit its independent ledger postings.
    let check_skipped = |group: &Group| -> Result<(), ApiError> {
        for row in &group.rows {
            if let (Some(a), Some(b)) = (row.credit_repayment_txn_id, row.credit_withdrawal_txn_id)
            {
                let accounted: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM settlements
                         WHERE credit_repayment_txn_id=?1 AND credit_withdrawal_txn_id=?2)
                     OR (EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=?1)
                     AND EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=?2))",
                    params![a, b],
                    |r| r.get(0),
                )?;
                if !accounted {
                    return Err(bad("A conflicting checklist has separate credit postings. Reconcile the ledgers before importing."));
                }
            }
        }
        Ok(())
    };
    for group in groups {
        if overlaps(&group, &local_sources) || overlaps(&group, &accepted) {
            check_skipped(&group)?;
            report.settlements.skipped += group.rows.len();
            report.notes.push(format!(
                "Settle-up checklist for {} {} in the file overlaps a different \
                 checklist already saved here; kept the local checklist \
                 (one active checklist per night)",
                group.kind, group.source_id
            ));
            continue;
        }
        let mut incoming_transfers: Vec<String> = group.rows.iter().map(&transfer_key).collect();
        incoming_transfers.sort();
        // Dedupe identical transfers within the file: one
        // checklist never legitimately contains the same
        // from/to/amount twice.
        incoming_transfers.dedup();
        if local_identities.contains(&group.identity)
            && local_transfers
                .get(&group.identity)
                .cloned()
                .unwrap_or_default()
                != incoming_transfers
        {
            check_skipped(&group)?;
            report.settlements.skipped += group.rows.len();
            report.notes.push(format!(
                "Settle-up checklist for {} {} in the file differs from the \
                 checklist saved here; kept the local checklist and its marks",
                group.kind, group.source_id
            ));
            continue;
        }
        // Sessions this mixed checklist covers on this install:
        // the file's snapshot (remapped) plus whatever is linked
        // now — the latter is the fallback for older files that
        // carry no snapshot.
        let mut covered_sessions: Vec<i64> = Vec::new();
        if group.kind == "mixed" {
            covered_sessions.extend(group.cash_session_ids.iter().copied());
            covered_sessions.extend(linked_session_ids(group.source_id));
            covered_sessions.sort_unstable();
            covered_sessions.dedup();
            for &sid in &covered_sessions {
                if covered_by
                    .insert(sid, group.source_id)
                    .is_some_and(|other| other != group.source_id)
                {
                    return Err(bad("Two mixed tournament checklists cover the same cash session. Reconcile them before importing."));
                }
            }
        }
        accepted.push((
            group.identity.clone(),
            group.kind.clone(),
            group.source_id,
            covered_sessions.clone(),
        ));
        super::settle::insert_checklist_row(
            tx,
            &super::settle::ChecklistRow {
                id: 0,
                source_kind: group.kind.clone(),
                source_id: group.source_id,
                mode: group.mode.clone(),
                host_player_id: group.host,
                absorb_residual: group.absorb,
                tournament_id: (group.kind == "mixed").then_some(group.source_id),
                cash_session_ids: covered_sessions.clone(),
                generated_at: group.generated_at,
            },
        )?;
        if group.kind == "mixed" {
            // The insert above is ignored when the header
            // already exists locally (e.g. it arrived via an
            // older file with no snapshot, or a partial export
            // named no sessions). Union the coverage into the
            // stored snapshot instead of shrinking it: coverage
            // recognition is fail-closed for money, so a session
            // either side remembers stays covered.
            let mut snapshot = covered_sessions;
            if let Some((_, _, _, local_sessions)) = local_sources
                .iter()
                .find(|(known, ..)| *known == group.identity)
            {
                snapshot.extend(local_sessions.iter().copied());
                snapshot.sort_unstable();
                snapshot.dedup();
            }
            tx.execute(
                "UPDATE settlement_checklists SET cash_session_ids=?1 \
                 WHERE source_kind='mixed' AND source_id=?2 AND mode=?3 \
                   AND host_player_id IS ?4 AND absorb_residual=?5",
                params![
                    json!(snapshot).to_string(),
                    group.source_id,
                    group.mode,
                    group.host,
                    group.absorb as i64,
                ],
            )?;
        }
        for mut row in group.rows {
            // Recorded state without its ledger pair travelling
            // is stranded state; clear it so the transfer can
            // be recorded on this install.
            let pair_resolved =
                row.credit_repayment_txn_id.is_some() && row.credit_withdrawal_txn_id.is_some();
            if row.credit_recorded_at.is_some() && !pair_resolved {
                row.credit_recorded_at = None;
                row.credit_repayment_txn_id = None;
                row.credit_withdrawal_txn_id = None;
                cleared_recorded += 1;
            }
            if let (Some(a), Some(b)) = (row.credit_repayment_txn_id, row.credit_withdrawal_txn_id)
            {
                // The resolved pair must be this transfer's pair
                // (player, kind and amount on both sides, as
                // reverse_credit_recording verifies), never
                // unrelated ledger rows a crafted file pointed at.
                let pair_matches: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM credit_transactions \
                      WHERE id=?1 AND player_id=?2 AND kind='repayment' \
                        AND amount_cents=?3) \
                     AND EXISTS(SELECT 1 FROM credit_transactions \
                      WHERE id=?4 AND player_id=?5 AND kind='withdrawal' \
                        AND amount_cents=-?3)",
                    params![a, row.from_player_id, row.amount_cents, b, row.to_player_id],
                    |r| r.get(0),
                )?;
                if !pair_matches {
                    return Err(bad(
                        "A settle-up transfer's credit ledger pair does not match the transfer. Check the file before importing.",
                    ));
                }
                let reversed: i64 = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=?1)
                    + EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=?2)",
                    params![a, b],
                    |r| r.get(0),
                )?;
                if reversed == 1 {
                    return Err(bad("Only one side of a settlement was reversed. Reconcile both ledger entries before importing."));
                }
                if reversed == 2 {
                    row.credit_recorded_at = None;
                    row.credit_repayment_txn_id = None;
                    row.credit_withdrawal_txn_id = None;
                    report
                        .notes
                        .push("Ignored a credit recording already reversed in the ledger.".into());
                }
            }
            let key = transfer_key(&row);
            if let Some(existing) = local_rows.get_mut(&key).and_then(VecDeque::pop_front) {
                // Two hosts may independently post the same transfer.
                // Timestamp-based transaction matching cannot reconcile
                // different ledger pairs. Roll back instead of losing
                // the reference to one pair while counting both.
                if existing.credit_recorded_at.is_some()
                    && row.credit_recorded_at.is_some()
                    && (existing.credit_repayment_txn_id != row.credit_repayment_txn_id
                        || existing.credit_withdrawal_txn_id != row.credit_withdrawal_txn_id)
                {
                    return Err(bad("The same settlement was recorded independently in both ledgers. Reconcile the duplicate credit postings before importing."));
                }
                let local_time = existing.paid_changed_at.max(existing.paid_at.unwrap_or(0));
                let file_time = row.paid_changed_at.max(row.paid_at.unwrap_or(0));
                let changed = local_time.max(file_time);
                let mut paid_at = if file_time > local_time
                    || (file_time == local_time && row.paid_at.is_none())
                {
                    row.paid_at
                } else {
                    existing.paid_at
                };
                let (recorded_at, repayment, withdrawal) = if existing.credit_recorded_at.is_some()
                {
                    (
                        existing.credit_recorded_at,
                        existing
                            .credit_repayment_txn_id
                            .or(row.credit_repayment_txn_id),
                        existing
                            .credit_withdrawal_txn_id
                            .or(row.credit_withdrawal_txn_id),
                    )
                } else {
                    (
                        row.credit_recorded_at,
                        row.credit_repayment_txn_id,
                        row.credit_withdrawal_txn_id,
                    )
                };
                paid_at = paid_at.or(recorded_at);
                if existing.paid_at.is_some() != row.paid_at.is_some() {
                    report.notes.push(format!(
                        "Payment status differed for {} transfer {} → {} ({} cents). {}",
                        group.kind,
                        row.from_player_id,
                        row.to_player_id,
                        row.amount_cents,
                        if paid_at.is_some() {
                            "Kept paid."
                        } else {
                            "Kept unpaid."
                        }
                    ));
                }

                if changed != existing.paid_changed_at
                    || paid_at != existing.paid_at
                    || recorded_at != existing.credit_recorded_at
                    || repayment != existing.credit_repayment_txn_id
                    || withdrawal != existing.credit_withdrawal_txn_id
                {
                    tx.execute(
                        "UPDATE settlements SET paid_at=?1, credit_recorded_at=?2, \
                         credit_repayment_txn_id=?3, credit_withdrawal_txn_id=?4, paid_changed_at=?6 \
                         WHERE id=?5",
                        params![paid_at, recorded_at, repayment, withdrawal, existing.id, changed],
                    )?;
                }
                // Keep the reconciled row in the pool so a
                // duplicate transfer in the file collapses onto
                // it instead of inserting a second row.
                let mut reconciled = existing;
                reconciled.paid_at = paid_at;
                reconciled.paid_changed_at = changed;
                reconciled.credit_recorded_at = recorded_at;
                reconciled.credit_repayment_txn_id = repayment;
                reconciled.credit_withdrawal_txn_id = withdrawal;
                local_rows.entry(key).or_default().push_back(reconciled);
                report.settlements.matched += 1;
                continue;
            }
            let id = super::settle::insert_settlement_row(tx, &row)?;
            let mut inserted = row;
            inserted.id = id;
            local_rows.entry(key).or_default().push_back(inserted);
            report.settlements.added += 1;
        }
    }
    if cleared_recorded > 0 {
        report.notes.push(format!(
            "{cleared_recorded} settle-up transfer(s) were marked recorded in \
             the credit ledger, but the ledger entries did not travel with \
             the file; the recorded mark was cleared so they can be recorded here"
        ));
    }
    if skipped_cash {
        report.skipped.push(
            "Cash settle-up checklists (cash module disabled; restart with --cash or CASH_ENABLED=1 and import again to include them)"
                .into(),
        );
    }
    if skipped_tournament {
        report.skipped.push(
            "Tournament settle-up checklists (tournaments module disabled; enable it and import again to include them)"
                .into(),
        );
    }
    if skipped_mixed {
        report.skipped.push(
            "Mixed-night settle-up checklists (mixed nights need both cash and tournaments enabled; enable both and import again to include them)"
                .into(),
        );
    }
    Ok(())
}

/// Merge/insert an already-validated archive in one transaction
/// (preview runs the same merge against a scratch copy; see
/// `preview_scratch`).
/// Build the per-player event-credit report (changes, warnings,
/// confirmation gate) after tournaments and adjustments have
/// merged, and enforce the negative-balance rule: refuse when
/// this import would leave a player below zero *and* move them
/// down — redemptions outrunning the vested credit in the file
/// and already here. A pre-existing negative balance the file
/// does not worsen (a fully matched re-import, say) is allowed
/// with a warning, so an old negative can never brick imports.
/// Confirmation never overrides the refusal.
#[allow(clippy::too_many_arguments)]
fn finish_event_credit(
    tx: &Connection,
    data: &Archive,
    mode: &ImportMode,
    before: &HashMap<i64, (String, i64)>,
    merge: &TournamentMerge,
    stats: &HashMap<i64, AdjustmentStats>,
    held: bool,
    report: &mut Report,
) -> Result<(), ApiError> {
    use sha2::{Digest, Sha256};
    let mut player_ids: HashSet<i64> = before.keys().copied().collect();
    player_ids.extend(merge.added.keys());
    player_ids.extend(merge.excluded.keys());
    player_ids.extend(merge.conflict_accrual.keys());
    player_ids.extend(stats.keys());
    let mut changes = Vec::new();
    for player_id in player_ids {
        let added = merge.added.get(&player_id).copied().unwrap_or_default();
        let excluded = merge.excluded.get(&player_id).copied().unwrap_or(0);
        let held_accrual = merge.conflict_accrual.get(&player_id).copied().unwrap_or(0);
        let player_stats = stats.get(&player_id).copied().unwrap_or_default();
        let after = super::event_credit::balance_for(tx, player_id)?.balance_cents();
        let (player, before_cents) = match before.get(&player_id) {
            Some((name, balance)) => (name.clone(), *balance),
            None => {
                let name = db::get_player(tx, player_id)
                    .map_err(internal)?
                    .map(|p| p.name)
                    .unwrap_or_default();
                (name, after)
            }
        };
        let delta = after.saturating_sub(before_cents);
        let relevant = delta != 0
            || added.restored_cents() != 0
            || excluded != 0
            || held_accrual != 0
            || player_stats.added != 0
            || player_stats.matched != 0;
        if !relevant {
            continue;
        }
        changes.push(EventCreditChange {
            player,
            before_cents,
            accrual_added_cents: added.vested_cents,
            pending_added_cents: added.pending_cents,
            positive_adjustments_cents: player_stats.positive_cents,
            negative_adjustments_cents: player_stats.negative_cents,
            excluded_accrual_cents: excluded,
            held_accrual_cents: held_accrual,
            delta_cents: delta,
            after_cents: after,
            adjustments_matched: player_stats.matched,
        });
    }
    changes.sort_by(|a, b| {
        a.player
            .cmp(&b.player)
            .then(a.before_cents.cmp(&b.before_cents))
    });
    for change in &changes {
        if change.after_cents < 0 && change.delta_cents < 0 {
            return Err(bad(format!(
                "Event credit redemptions in the file exceed the vested \
                 credit in the file and already here for {} ({} would become \
                 {}). Import a complete all-data export so accruals and \
                 redemptions travel together, or cure the balance in the \
                 source installation first. Confirming cannot override this.",
                change.player,
                money_text(change.before_cents),
                money_text(change.after_cents)
            )));
        }
    }
    let mut warnings = Vec::new();
    let positive_added: i64 = changes
        .iter()
        .map(|c| c.positive_adjustments_cents)
        .fold(0i64, i64::saturating_add);
    if positive_added > 0 {
        warnings.push(format!(
            "This file adds {} of positive event credit adjustments — \
             credit granted by the file itself, not funded by tournament \
             entries in it. Confirm the amounts below before importing.",
            money_text(positive_added)
        ));
    }
    let decreases: Vec<&EventCreditChange> = changes.iter().filter(|c| c.delta_cents < 0).collect();
    if !decreases.is_empty() {
        warnings.push(format!(
            "This import lowers the event credit balance of {} player(s): {}.",
            decreases.len(),
            decreases
                .iter()
                .map(|c| format!(
                    "{} {} \u{2192} {}",
                    c.player,
                    money_text(c.before_cents),
                    money_text(c.after_cents)
                ))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // Legacy files carry no completeness marker: accrual with
    // no adjustments may be a complete history (nothing was
    // ever redeemed) or a partial export that would resurrect
    // redeemed credit. Indistinguishable, so the operator
    // confirms — but only when accrual actually lands.
    let file_accrual: i64 = data
        .tournaments
        .iter()
        .flat_map(file_accrual_by_player)
        .map(|(_, accrual)| accrual)
        .fold(0i64, i64::saturating_add);
    let added_accrual: i64 = merge
        .added
        .values()
        .map(|totals| totals.restored_cents())
        .fold(0i64, i64::saturating_add);
    let legacy_ambiguous = data.event_credit_complete.is_none()
        && file_accrual > 0
        && data.event_credit_adjustments.is_empty()
        && added_accrual > 0;
    if legacy_ambiguous {
        warnings.push(
            "This file predates event credit completeness marking and \
             carries tournament accrual with no redemptions or \
             adjustments. If credit from these tournaments was already \
             redeemed in the source installation, importing would \
             resurrect it. Confirm this is a complete history, or \
             re-export with a current version."
                .into(),
        );
    }
    let excluded_total: i64 = changes
        .iter()
        .map(|c| c.excluded_accrual_cents)
        .fold(0i64, i64::saturating_add);
    if excluded_total > 0 {
        warnings.push(if data.event_credit_complete == Some(false) {
            format!(
                "The file declares its event credit history incomplete, so \
                 {} of tournament accrual was excluded (entries restored \
                 with no accrual) rather than risk resurrecting redeemed \
                 credit.",
                money_text(excluded_total)
            )
        } else {
            format!(
                "Changed tournaments imported as copies carry no event \
                 credit accrual ({} excluded): the original tournaments \
                 already granted it, and a copy must not re-mint it.",
                money_text(excluded_total)
            )
        });
    }
    if held {
        let (mut positive, mut negative) = (0i64, 0i64);
        for adj in &data.event_credit_adjustments {
            if adj.amount_cents > 0 {
                positive = positive.saturating_add(adj.amount_cents);
            } else {
                negative = negative.saturating_add(adj.amount_cents);
            }
        }
        let held_accrual: i64 = changes
            .iter()
            .map(|c| c.held_accrual_cents)
            .fold(0i64, i64::saturating_add);
        warnings.push(format!(
            "Event credit adjustments ({} positive, {} negative) are held \
             back because {} tournament(s) in the file conflict with \
             local tournaments carrying {} of accrual: merging the \
             adjustments without their funding tournaments could spend \
             or resurrect credit. Import the changed tournaments as \
             copies, or resolve the conflict, then preview again. \
             Applying as-is will be refused and nothing will import.",
            money_text(positive),
            money_text(negative),
            merge.conflicts,
            money_text(held_accrual)
        ));
    }
    for change in &changes {
        if change.after_cents < 0 && change.delta_cents >= 0 {
            warnings.push(format!(
                "{} already had a negative event credit balance ({}); \
                 this import does not make it worse.",
                change.player,
                money_text(change.after_cents)
            ));
        }
    }
    let mut reasons = Vec::new();
    if positive_added > 0 {
        reasons.push("positive_adjustments");
    }
    if !decreases.is_empty() {
        reasons.push("balance_decrease");
    }
    if legacy_ambiguous {
        reasons.push("legacy_ambiguous");
    }
    report.event_credit_requires_confirmation = !reasons.is_empty();
    report.event_credit_held = held;
    report.event_credit_digest = if reasons.is_empty() {
        None
    } else {
        let canonical = json!({
            "changes": changes,
            "reasons": reasons,
            "held": held,
            "changed_as_copy": mode.changed_as_copy,
            "event_credit_complete": data.event_credit_complete,
        });
        Some(crate::auth::hex(&Sha256::digest(
            canonical.to_string().as_bytes(),
        )))
    };
    report.event_credit_changes = changes;
    report.event_credit_warnings = warnings;
    Ok(())
}

fn import_validated(
    conn: &Connection,
    mut data: Archive,
    mode: &ImportMode,
    validated: Validated,
    modules: crate::modules::Modules,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<Report, ApiError> {
    let Validated {
        branding,
        sounds,
        legacy_bounties,
    } = validated;
    let apply = mode.apply;
    if apply && modules.tournaments && !legacy_bounties.is_empty() && !mode.preserve_legacy_bounties
    {
        return Err(conflict(
            "Preview and confirm the historical unawarded fixed bounties before importing",
        ));
    }
    let tx = conn.unchecked_transaction()?;
    let mut report = Report {
        legacy_bounties,
        branding: branding.is_some(),
        ..Report::default()
    };
    // Sounds first: profile/tournament assignments are remapped to
    // local IDs before those records merge (content matching and
    // the save-path existence check both see local IDs). Sounds
    // gate with tournaments; with that module off the library in
    // the file is skipped like the tournaments themselves.
    if modules.tournaments {
        let sound_ids = merge_sounds(&tx, &sounds, &mut report.sounds)?;
        for profile in &mut data.profiles {
            if !profile.settings.options.sounds.remap(&sound_ids) {
                return Err(bad("Unresolved sound reference in file"));
            }
        }
        for event in &mut data.tournaments {
            if !event.tournament.settings.options.sounds.remap(&sound_ids) {
                return Err(bad("Unresolved sound reference in file"));
            }
        }
    } else if !data.sounds.is_empty() {
        report.skipped.push(
            "Custom sounds (tournaments module disabled; enable it and import again to include them)"
                .into(),
        );
    }
    let players = merge_players(
        &tx,
        &data.players,
        if modules.credit {
            data.credit.as_ref()
        } else {
            None
        },
        if modules.tournaments {
            Some(&data.event_credit_adjustments)
        } else {
            None
        },
        &mut report,
    )?;
    // Event-credit balances before this import touches them,
    // for every player the file could affect (accrual in its
    // tournaments, or an adjustment). Captured after the
    // roster merge so new players exist, before tournaments
    // or adjustments merge.
    let mut event_credit_before: HashMap<i64, (String, i64)> = HashMap::new();
    if modules.tournaments {
        let mut affected: HashSet<i64> = HashSet::new();
        for event in &data.tournaments {
            for (file_player, accrual) in file_accrual_by_player(event) {
                if accrual > 0 {
                    affected.insert(mapped(&players, file_player)?);
                }
            }
        }
        for adj in &data.event_credit_adjustments {
            affected.insert(mapped(&players, adj.player_id)?);
        }
        for player_id in affected {
            let name = db::get_player(&tx, player_id)
                .map_err(internal)?
                .map(|p| p.name)
                .unwrap_or_default();
            let balance = super::event_credit::balance_for(&tx, player_id)?.balance_cents();
            event_credit_before.insert(player_id, (name, balance));
        }
    }
    // Disabled modules' sections are skipped with a note; the
    // rest of the file still lands (the credit behaviour,
    // generalized). Re-enabling the module and importing again
    // picks the skipped sections up.
    let profiles = if modules.tournaments {
        merge(
            &data.profiles,
            db::list_profiles(&tx).map_err(internal)?,
            &mut report.profiles,
            |p| save_profile(&tx, None, &json!(p)),
        )?
    } else {
        if !data.profiles.is_empty() {
            report.skipped.push(
                "Tournament templates (tournaments module disabled; enable it and import again to include them)"
                    .into(),
            );
        }
        IdMap::new()
    };
    let seasons = if modules.seasons_effective() {
        merge(
            &data.seasons,
            db::list_seasons(&tx).map_err(internal)?,
            &mut report.seasons,
            |s| write_season(&tx, None, &json!(s)),
        )?
    } else {
        if !data.seasons.is_empty() {
            report.skipped.push(
                "Seasons (seasons module disabled; enable it and import again to include them)"
                    .into(),
            );
        }
        IdMap::new()
    };
    if !modules.seasons_effective() {
        // Tournaments still import; their season link does not
        // dangle into a skipped section.
        for event in &mut data.tournaments {
            event.tournament.season_id = None;
        }
    }
    let zero_all = data.event_credit_complete == Some(false);
    let tournament_merge = if modules.tournaments {
        merge_tournaments(
            &tx,
            &mut data,
            mode,
            &players,
            &profiles,
            &seasons,
            zero_all,
            &mut report,
        )?
    } else {
        if !data.tournaments.is_empty() {
            report.skipped.push(
                "Tournaments (tournaments module disabled; enable it and import again to include them)"
                    .into(),
            );
        }
        TournamentMerge::default()
    };
    let tournaments = tournament_merge.ids.clone();
    // Conflicting tournaments plus adjustments, without the
    // copy choice: the adjustments' funding tournaments did
    // not land, so merging them against the local versions
    // could spend or resurrect credit. Hold the whole
    // adjustment merge back in preview; applying is refused
    // (below) and rolls the entire import back.
    let event_credit_held = modules.tournaments
        && tournament_merge.conflicts > 0
        && !data.event_credit_adjustments.is_empty()
        && !mode.changed_as_copy;
    let mut adjustment_stats = HashMap::new();
    if !data.event_credit_adjustments.is_empty() {
        if modules.tournaments {
            if !event_credit_held {
                adjustment_stats = merge_event_credit_adjustments(
                    &tx,
                    &data.event_credit_adjustments,
                    &players,
                    &mut report,
                )?;
            }
        } else {
            report.skipped.push(
                "Event credit adjustments (tournaments module disabled; enable it and import again to include them)"
                    .into(),
            );
        }
    }
    if modules.tournaments {
        finish_event_credit(
            &tx,
            &data,
            mode,
            &event_credit_before,
            &tournament_merge,
            &adjustment_stats,
            event_credit_held,
            &mut report,
        )?;
    }
    let mut credit_txns = IdMap::new();
    if let Some(credit) = &data.credit {
        if modules.credit {
            merge_credit_settings(
                &tx,
                credit,
                &data.players,
                &players,
                mode.replace_credit_settings,
                &mut report,
            )?;
            credit_txns = merge_transactions(
                &tx,
                &credit.transactions,
                &players,
                &tournaments,
                &mut report,
            )?;
        } else {
            report.skipped.push("Host credit ledger (credit module disabled; restart with --credit or CREDIT_ENABLED=1 and import again to include it)".into());
        }
    }
    if !credit_txns.is_empty() && (modules.cash || modules.tournaments) {
        // A players-only import can bring in a reversal without
        // carrying the settlement itself. Check local pairs as well.
        let split: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM settlements s
             WHERE s.credit_recorded_at IS NOT NULL
               AND s.credit_repayment_txn_id IS NOT NULL
               AND s.credit_withdrawal_txn_id IS NOT NULL
               AND EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=s.credit_repayment_txn_id)
                != EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=s.credit_withdrawal_txn_id))",
            [],
            |r| r.get(0),
        )?;
        if split {
            return Err(bad("Only one side of a local settlement was reversed. Reconcile both ledger entries before importing."));
        }
        // Imported reversals may have just completed a local pair.
        db::detach_voided_recordings(&tx)?;
    }
    // Legacy archives can carry seated/waitlisted rows in a
    // closed session (closing ends every stint now, close_rows).
    // Normalize them to left at the close, as a live close
    // would have, so an imported closed session never keeps
    // seated players; seated time is unchanged (it already
    // capped at closed_at).
    if modules.cash {
        if let Some(cash) = &mut data.cash {
            let closed_at: HashMap<i64, i64> = cash
                .sessions
                .iter()
                .filter(|session| session.status == "closed")
                .filter_map(|session| session.closed_at.map(|at| (session.id, at)))
                .collect();
            for seat in &mut cash.seats {
                if seat.status != "left" {
                    if let Some(&at) = closed_at.get(&seat.session_id) {
                        seat.status = "left".into();
                        seat.waitlist_pos = None;
                        seat.left_at = Some(at.max(seat.joined_at));
                    }
                }
            }
        }
    }
    let mut cash_sessions = IdMap::new();
    if let Some(cash) = &data.cash {
        if modules.cash {
            cash_sessions = merge_cash(&tx, cash, &players, &tournaments, &seasons, &mut report)?;
        } else {
            report.skipped.push("Cash-game sessions (cash module disabled; restart with --cash or CASH_ENABLED=1 and import again to include them)".into());
        }
    }
    if !data.settlements.is_empty() || !data.settlement_checklists.is_empty() {
        // File session -> its tournament link in the file, for
        // resolving older mixed rows keyed by session.
        let session_tournaments: HashMap<i64, Option<i64>> = data
            .cash
            .as_ref()
            .map(|cash| {
                cash.sessions
                    .iter()
                    .map(|s| (s.id, s.tournament_id))
                    .collect()
            })
            .unwrap_or_default();
        merge_settlements(
            &tx,
            &data.settlements,
            &data.settlement_checklists,
            &players,
            &tournaments,
            &cash_sessions,
            &credit_txns,
            &session_tournaments,
            modules,
            &mut report,
        )?;
    }
    for &id in tournaments.values() {
        if super::payouts::cash_started(&tx, id)? && super::payouts::net_started(&tx, id)? {
            return Err(bad("Cash payouts and paid net transfers conflict for the same tournament. Reconcile them before importing."));
        }
    }
    if let Some((bytes, content_type)) = &branding {
        super::branding::set_logo(&tx, bytes, content_type).map_err(internal)?;
    }
    if apply && report.event_credit_held {
        return Err(conflict(
            "Event credit adjustments are held back by conflicting \
             tournaments; import the changed tournaments as copies or \
             resolve the conflict, preview again, then apply. Nothing \
             was imported.",
        ));
    }
    if apply
        && report.event_credit_requires_confirmation
        && mode.confirm_event_credit.as_deref() != report.event_credit_digest.as_deref()
    {
        return Err(conflict(
            "Preview the event credit changes and confirm them before \
             importing; nothing was imported.",
        ));
    }
    if apply {
        // The HTTP layer may have timed the request out (408) while
        // this merge ran on the blocking pool; applying after the
        // client was told it failed would be a nasty surprise, so
        // honour cancellation up to the commit itself.
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            tx.rollback()?;
            return Err(conflict(
                "import was cancelled before it was applied; nothing was imported",
            ));
        }
        tx.commit()?;
    } else {
        tx.rollback()?;
    }
    Ok(report)
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct ImportMode {
    replace_credit_settings: bool,
    preserve_legacy_bounties: bool,
    apply: bool,
    /// Import tournaments whose identity matches a local tournament
    /// but whose content differs as separate copies, instead of
    /// skipping them as conflicts (see Report::conflicts).
    changed_as_copy: bool,
    /// Digest from the preview report confirming the event-credit
    /// changes it showed (see Report::event_credit_digest).
    /// Required to apply when the report sets
    /// `event_credit_requires_confirmation`.
    confirm_event_credit: Option<String>,
}

pub async fn import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(mode): Query<ImportMode>,
    body: axum::body::Bytes,
) -> ApiResult {
    if !headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.split(';')
                .next()
                .is_some_and(|t| t.trim().eq_ignore_ascii_case("application/json"))
        })
    {
        return Err(bad("Upload a JSON file"));
    }
    let apply = mode.apply;
    let modules = state.modules;
    let report = run_import(&state, apply, move || {
        let data: Archive = serde_json::from_slice(&body)
            .map_err(|e| bad(format!("Invalid Poker Clock file: {e}")))?;
        let validated = validate_archive(&data, modules)?;
        Ok(
            move |conn: &Connection, cancelled: &std::sync::atomic::AtomicBool| {
                import_validated(conn, data, &mode, validated, modules, cancelled)
            },
        )
    })
    .await?;
    if apply {
        for id in &report.added_tournament_ids {
            state.broadcast(*id);
        }
        if report.branding || report.sounds.added > 0 {
            state.broadcast_watched();
        }
    }
    Ok(Json(json!(report)))
}

/// Shared by portable archives and the partial legacy loader.
pub(super) async fn run_import<T, F>(
    state: &AppState,
    apply: bool,
    prepare: impl FnOnce() -> Result<F, ApiError> + Send + 'static,
) -> Result<T, ApiError>
where
    T: Send + 'static,
    F: FnOnce(&Connection, &std::sync::atomic::AtomicBool) -> Result<T, ApiError>,
{
    // Parse + validate on the blocking pool, before any lock:
    // - preview merges into a scratch VACUUM INTO snapshot, so the
    //   real database only sees a reader and clock writes are never
    //   blocked behind a supposedly read-only preview (M3);
    // - apply merges under the global DB mutex, like every other
    //   writer. A second connection would bypass the
    //   check-then-insert invariants the mutex serializes (one
    //   active seat per player, one player per seat, one active
    //   checklist per night): SQLite serializes writes, not the
    //   checks before them, so a concurrent seat/checklist write
    //   could interleave with the merge and duplicate rows. The
    //   partial unique indexes on cash_seats back this up at the
    //   database level. A deliberate admin import briefly
    //   queueing other requests is the right trade.
    // In-memory installs snapshot under the mutex (a file copy
    // only), then merge on the scratch copy like everyone else.
    //
    // Cancellation: if this handler future is dropped before it
    // completes (the request-guard timeout returning 408 is the
    // realistic case), the blocking merge is told not to commit,
    // so an import cannot apply after the client saw a failure.
    struct CancelOnDrop {
        flag: std::sync::Arc<std::sync::atomic::AtomicBool>,
        done: bool,
    }
    impl Drop for CancelOnDrop {
        fn drop(&mut self) {
            if !self.done {
                self.flag.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut cancel_guard = CancelOnDrop {
        flag: cancelled.clone(),
        done: false,
    };
    let job_state = state.clone();
    let report = tokio::task::spawn_blocking(move || -> Result<T, ApiError> {
        let merge = prepare()?;
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(conflict(
                "import was cancelled before it was applied; nothing was imported",
            ));
        }
        if apply {
            return merge(&job_state.lock_db(), &cancelled);
        }
        let (conn, _scratch) = match &job_state.db_path {
            Some(path) => {
                let dir = std::path::Path::new(path)
                    .parent()
                    .unwrap_or_else(|| std::path::Path::new("."));
                preview_scratch(&second_connection(path)?, dir)?
            }
            None => preview_scratch(&job_state.lock_db(), &std::env::temp_dir())?,
        };
        merge(&conn, &cancelled)
    })
    .await
    .map_err(|e| internal(e.into()))??;
    cancel_guard.done = true;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> AppState {
        AppState::builder()
            .db(db::open(":memory:").unwrap())
            .build()
    }
    fn file(app: &AppState, scope: &str, id: Option<i64>) -> Vec<u8> {
        let data = archive(
            &app.lock_db(),
            Selection {
                scope: scope.to_owned(),
                id,
            },
        )
        .unwrap();
        serde_json::to_vec(&data).unwrap()
    }
    fn read(bytes: &[u8]) -> Archive {
        serde_json::from_slice(bytes).unwrap()
    }

    #[tokio::test]
    async fn mystery_archive_preserves_the_draw_and_rejects_invalid_awards() {
        let from = app();
        let dest = app();
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id":1,"bounty_cents":2000,"options":{"mystery":true}})),
        )
        .await
        .unwrap();
        for name in ["A", "B"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        let Json(before) = bust_player(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"eliminated_by_player_id":1})),
        )
        .await
        .unwrap();
        let bytes = file(&from, "tournaments", Some(1));
        {
            let db = dest.lock_db();
            let mut invalid = read(&bytes);
            invalid.tournaments[0].bounty_events[0].amount_cents += 1;
            assert!(import_data(&db, invalid, true).is_err());
            import_data(&db, read(&bytes), true).unwrap();
            let t = db::get_tournament(&db, 1).unwrap().unwrap();
            assert_eq!(
                state::state_for(&db, &t).unwrap()["mystery"],
                before["mystery"]
            );
        }
        let _ = finalize(State(dest.clone()), Path(1)).await.unwrap();
        let finished = file(&dest, "tournaments", Some(1));
        import_data(&app().lock_db(), read(&finished), true).unwrap();
    }

    #[tokio::test]
    async fn old_export_without_surrender_fields_imports_with_default() {
        // Files exported before the surrender disposition option have
        // no surrender_bounty in options and no surrendered amount on
        // entries. They import with the prize-pool default and the
        // surrendered head backfilled at the standard bounty value.
        let from = app();
        let _ = create_tournament(
            State(from.clone()),
            Json(
                json!({"profile_id":1,"buyin_cents":10000,"bounty_cents":2500,
                        "promo_cents":0,"reentry_enabled":true,
                        "reentry_cost_cents":10000,"reentry_chips":25000}),
            ),
        )
        .await
        .unwrap();
        for name in ["A", "B"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        let _ = add_entry_endpoint(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"kind":"surrender"})),
        )
        .await
        .unwrap();
        let mut value: Value =
            serde_json::from_slice(&file(&from, "tournaments", Some(1))).unwrap();
        for profile in value["profiles"].as_array_mut().unwrap() {
            profile["options"]
                .as_object_mut()
                .unwrap()
                .remove("surrender_bounty");
        }
        let event = &mut value["tournaments"][0];
        event["tournament"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("surrender_bounty");
        for entry in event["entries"].as_array_mut().unwrap() {
            entry
                .as_object_mut()
                .unwrap()
                .remove("surrendered_bounty_cents");
        }
        let dest = app();
        let db = dest.lock_db();
        import_data(&db, read(&serde_json::to_vec(&value).unwrap()), true).unwrap();
        let t = db::get_tournament(&db, 1).unwrap().unwrap();
        assert_eq!(
            t.settings.options.surrender_bounty,
            db::SurrenderBounty::PrizePool
        );
        let state = state::state_for(&db, &t).unwrap();
        // 3 entries: base prize 22500 + surrendered 2500; bounty
        // 7500 - 2500.
        assert_eq!(state["surrendered_bounty_cents"], 2500);
        assert_eq!(state["prize_pool_cents"], 25_000);
        assert_eq!(state["bounty_pool_cents"], 5_000);
        // A bogus disposition in the file is rejected, not defaulted.
        let mut bogus = value.clone();
        bogus["tournaments"][0]["tournament"]["options"]["surrender_bounty"] = json!("house");
        assert!(serde_json::from_value::<Archive>(bogus).is_err());
    }

    #[tokio::test]
    async fn event_credit_round_trip_and_old_exports() {
        let from = app();
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id":1,"buyin_cents":10000,"promo_cents":0,
                        "event_credit_cents":500,"reentry_enabled":true,
                        "reentry_cost_cents":10000,"reentry_chips":25000})),
        )
        .await
        .unwrap();
        for name in ["A", "B"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        // B surrenders and re-enters: $5 + $5 accrued, then $7 redeemed.
        let _ = add_entry_endpoint(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"kind":"surrender"})),
        )
        .await
        .unwrap();
        // Accruals vest only once the tournament is finished:
        // bust B and finalize before redeeming.
        let _ = bust_player(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"eliminated_by_player_id":1})),
        )
        .await
        .unwrap();
        let _ = finalize(State(from.clone()), Path(1)).await.unwrap();
        let _ = super::event_credit::create_adjustment(
            State(from.clone()),
            Json(json!({"player_id":2,"kind":"redeem","amount_cents":-700,
                        "note":"Main Event entry"})),
        )
        .await
        .unwrap();

        let bytes = file(&from, "all", None);
        let dest = app();
        {
            let db = dest.lock_db();
            let report = import_data(&db, read(&bytes), true).unwrap();
            assert_eq!(report.event_credit_adjustments.added, 1);
            // Player IDs remap; find B by name.
            let b = db::list_players(&db, true)
                .unwrap()
                .into_iter()
                .find(|p| p.name == "B")
                .unwrap();
            let balance = super::event_credit::balance_for(&db, b.id).unwrap();
            assert_eq!(balance.accrued_cents, 1000);
            assert_eq!(balance.balance_cents(), 300);
            // Re-importing the same file matches everything and
            // never double-redeems.
            let report = import_data(&db, read(&bytes), true).unwrap();
            assert_eq!(report.event_credit_adjustments.added, 0);
            assert_eq!(report.event_credit_adjustments.matched, 1);
            assert_eq!(
                super::event_credit::balance_for(&db, b.id)
                    .unwrap()
                    .balance_cents(),
                300
            );
            // A tampered accrual (minted credit) is rejected.
            let mut tampered = read(&bytes);
            tampered.tournaments[0].entries[0].event_credit_cents = Some(99_999);
            assert!(import_data(&db, tampered, true).is_err());
            // A redemption outrunning the accruals in the file
            // and already here is refused, not written negative.
            let mut greedy = read(&bytes);
            greedy.event_credit_adjustments[0].amount_cents = -99_999;
            greedy.event_credit_adjustments[0].note = "greedy".into();
            assert!(import_data(&app().lock_db(), greedy, true).is_err());
        }

        // Old archive: no event_credit_cents anywhere, no
        // adjustments section. Imports with the slice defaulted
        // to 0 and no accruals invented.
        let mut value: Value = serde_json::from_slice(&bytes).unwrap();
        value
            .as_object_mut()
            .unwrap()
            .remove("event_credit_adjustments");
        for profile in value["profiles"].as_array_mut().unwrap() {
            profile
                .as_object_mut()
                .unwrap()
                .remove("event_credit_cents");
        }
        let event = &mut value["tournaments"][0];
        event["tournament"]
            .as_object_mut()
            .unwrap()
            .remove("event_credit_cents");
        for entry in event["entries"].as_array_mut().unwrap() {
            entry.as_object_mut().unwrap().remove("event_credit_cents");
        }
        // Before event credit existed the $5 slices were prize
        // money: the pool was the full $300 collected, paid
        // 65/35 to the two finishers.
        for result in event["results"].as_array_mut().unwrap() {
            result["payout_cents"] = match result["finish_position"].as_i64() {
                Some(1) => json!(19_500),
                _ => json!(10_500),
            };
        }
        let old_dest = app();
        let db = old_dest.lock_db();
        import_data(&db, read(&serde_json::to_vec(&value).unwrap()), true).unwrap();
        let total: i64 = db
            .query_row(
                "SELECT COALESCE(SUM(event_credit_cents),0) FROM entries",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(total, 0);
    }

    // ---- Event credit transfer (H1/M3/M4/M5) ----

    fn balance_of(db: &Connection, name: &str) -> i64 {
        let player = db::list_players(db, true)
            .unwrap()
            .into_iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("no player {name}"));
        super::event_credit::balance_for(db, player.id)
            .unwrap()
            .balance_cents()
    }

    fn count_rows(db: &Connection, table: &str) -> i64 {
        db.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }

    /// Finished tournament, $5 slice: A accrues 500, B accrues
    /// 1000 (buy-in + surrender/re-entry) and redeems 700, so
    /// B's balance is 300. Optionally linked to a season.
    async fn funded_source(season: bool) -> AppState {
        let from = app();
        let mut body = json!({"profile_id":1,"buyin_cents":10000,"promo_cents":0,
                    "event_credit_cents":500,"reentry_enabled":true,
                    "reentry_cost_cents":10000,"reentry_chips":25000});
        if season {
            let Json(created) = create_season(State(from.clone()), Json(json!({"name":"Winter"})))
                .await
                .unwrap();
            body["season_id"] = created["season"]["id"].clone();
        }
        let _ = create_tournament(State(from.clone()), Json(body))
            .await
            .unwrap();
        for name in ["A", "B"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        let _ = add_entry_endpoint(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"kind":"surrender"})),
        )
        .await
        .unwrap();
        let _ = bust_player(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"eliminated_by_player_id":1})),
        )
        .await
        .unwrap();
        let _ = finalize(State(from.clone()), Path(1)).await.unwrap();
        let _ = super::event_credit::create_adjustment(
            State(from.clone()),
            Json(json!({"player_id":2,"kind":"redeem","amount_cents":-700,
                        "note":"Main Event entry"})),
        )
        .await
        .unwrap();
        from
    }

    #[tokio::test]
    async fn partial_exports_never_resurrect_redeemed_credit() {
        for (scope, id, season) in [("tournaments", Some(1), false), ("season", Some(1), true)] {
            let from = funded_source(season).await;
            let bytes = file(&from, scope, id);
            let archive = read(&bytes);
            assert_eq!(archive.event_credit_complete, Some(true), "{scope}");
            assert_eq!(archive.event_credit_adjustments.len(), 1, "{scope}");
            let dest = app();
            let db = dest.lock_db();
            let report = import_data(&db, read(&bytes), true).unwrap();
            // Net of the redemption, not the gross 1000 accrual.
            assert_eq!(balance_of(&db, "B"), 300, "{scope}");
            let change = report
                .event_credit_changes
                .iter()
                .find(|c| c.player == "B")
                .unwrap();
            assert_eq!(change.before_cents, 0);
            assert_eq!(change.accrual_added_cents, 1000);
            assert_eq!(change.negative_adjustments_cents, -700);
            assert_eq!(change.delta_cents, 300);
            assert_eq!(change.after_cents, 300);
            assert!(!report.event_credit_requires_confirmation);
            // Re-import matches; nothing double-redeems.
            let report = import_data(&db, read(&bytes), true).unwrap();
            assert_eq!(report.event_credit_adjustments.added, 0);
            assert_eq!(report.event_credit_adjustments.matched, 1);
            assert_eq!(balance_of(&db, "B"), 300, "{scope}");
        }
        // Players scope carries no event balances at all.
        let from = funded_source(false).await;
        let bytes = file(&from, "players", None);
        let archive = read(&bytes);
        assert_eq!(archive.event_credit_complete, None);
        assert!(archive.event_credit_adjustments.is_empty());
        let dest = app();
        let db = dest.lock_db();
        import_data(&db, read(&bytes), true).unwrap();
        assert_eq!(balance_of(&db, "B"), 0);
    }

    #[tokio::test]
    async fn partial_export_funded_elsewhere_refuses_atomically() {
        // B's redemption was funded by tournament 1; exporting
        // only tournament 2 (accrual 500) still carries B's full
        // adjustment history (-700), which outruns the file.
        let from = funded_source(false).await;
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id":1,"buyin_cents":10000,"promo_cents":0,
                        "event_credit_cents":500})),
        )
        .await
        .unwrap();
        for player_id in [1, 2] {
            let _ = register_player(
                State(from.clone()),
                Path(2),
                Json(json!({"player_id":player_id})),
            )
            .await
            .unwrap();
        }
        let bytes = file(&from, "tournaments", Some(2));
        assert_eq!(read(&bytes).event_credit_adjustments.len(), 1);
        let dest = app();
        let db = dest.lock_db();
        assert!(import_data(&db, read(&bytes), false).is_err());
        assert!(import_data(&db, read(&bytes), true).is_err());
        assert_eq!(count_rows(&db, "players"), 0);
        assert_eq!(count_rows(&db, "tournaments"), 0);
        assert_eq!(count_rows(&db, "event_credit_adjustments"), 0);
    }

    #[tokio::test]
    async fn zero_accrual_participant_adjustments_omitted_from_partial() {
        // A zero-slice tournament: participants accrued nothing
        // in it, so their adjustment history stays behind.
        let from = funded_source(false).await;
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id":1,"buyin_cents":10000,"promo_cents":0,
                        "event_credit_cents":0})),
        )
        .await
        .unwrap();
        for player_id in [1, 2] {
            let _ = register_player(
                State(from.clone()),
                Path(2),
                Json(json!({"player_id":player_id})),
            )
            .await
            .unwrap();
        }
        let bytes = file(&from, "tournaments", Some(2));
        let archive = read(&bytes);
        assert_eq!(archive.event_credit_complete, Some(true));
        assert!(archive.event_credit_adjustments.is_empty());
        let dest = app();
        let db = dest.lock_db();
        import_data(&db, read(&bytes), true).unwrap();
        assert_eq!(balance_of(&db, "B"), 0);
    }

    #[test]
    fn positive_only_archive_needs_confirmation() {
        let from = app();
        {
            let db = from.lock_db();
            db.execute_batch(
                "INSERT INTO players (id,name,created_at,portable_id)
                     VALUES (1,'Solo',100,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
                 INSERT INTO event_credit_adjustments
                     (player_id,kind,amount_cents,note,created_at)
                     VALUES (1,'adjustment',5000,'goodwill',200);",
            )
            .unwrap();
        }
        let bytes = file(&from, "all", None);
        let dest = app();
        let db = dest.lock_db();
        let preview = import_data(&db, read(&bytes), false).unwrap();
        assert!(preview.event_credit_requires_confirmation);
        assert_eq!(preview.event_credit_changes.len(), 1);
        let change = &preview.event_credit_changes[0];
        assert_eq!(change.player, "Solo");
        assert_eq!(change.positive_adjustments_cents, 5000);
        assert_eq!(change.before_cents, 0);
        assert_eq!(change.after_cents, 5000);
        let digest = preview.event_credit_digest.clone().unwrap();
        // No digest and a wrong digest both refuse, atomically.
        assert!(import_data(&db, read(&bytes), true).is_err());
        assert!(import_data_confirm(
            &db,
            read(&bytes),
            true,
            false,
            Some("wrong".into()),
            crate::modules::Modules::default(),
        )
        .is_err());
        assert_eq!(count_rows(&db, "players"), 0);
        let report = import_data_confirm(
            &db,
            read(&bytes),
            true,
            false,
            Some(digest),
            crate::modules::Modules::default(),
        )
        .unwrap();
        assert_eq!(report.event_credit_adjustments.added, 1);
        assert_eq!(balance_of(&db, "Solo"), 5000);
    }

    #[tokio::test]
    async fn redemption_only_file_draining_local_balance_needs_confirmation() {
        let from = funded_source(false).await;
        let dest = app();
        let db = dest.lock_db();
        import_data(&db, read(&file(&from, "players", None)), true).unwrap();
        // Local credit the file knows nothing about.
        db.execute(
            "INSERT INTO event_credit_adjustments
                 (player_id,kind,amount_cents,note,created_at)
             SELECT id,'adjustment',1000,'local',300 FROM players WHERE name='B'",
            [],
        )
        .unwrap();
        assert_eq!(balance_of(&db, "B"), 1000);
        // Redemption-only file: no tournaments, just the -700.
        let mut archive = read(&file(&from, "all", None));
        archive.tournaments.clear();
        archive.profiles.clear();
        let preview =
            import_data(&db, read(&serde_json::to_vec(&archive).unwrap()), false).unwrap();
        assert!(preview.event_credit_requires_confirmation);
        let change = preview
            .event_credit_changes
            .iter()
            .find(|c| c.player == "B")
            .unwrap();
        assert_eq!(change.delta_cents, -700);
        assert_eq!(change.after_cents, 300);
        assert!(import_data(&db, read(&serde_json::to_vec(&archive).unwrap()), true).is_err());
        assert_eq!(balance_of(&db, "B"), 1000);
        import_data_confirm(
            &db,
            read(&serde_json::to_vec(&archive).unwrap()),
            true,
            false,
            preview.event_credit_digest,
            crate::modules::Modules::default(),
        )
        .unwrap();
        assert_eq!(balance_of(&db, "B"), 300);
    }

    #[test]
    fn aggregate_adjustment_cap_and_incomplete_marker_validation() {
        let from = app();
        {
            let db = from.lock_db();
            db.execute_batch(
                "INSERT INTO players (id,name,created_at,portable_id)
                     VALUES (1,'Solo',100,'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa');
                 INSERT INTO event_credit_adjustments
                     (player_id,kind,amount_cents,note,created_at)
                     VALUES (1,'adjustment',5000,'goodwill',200);",
            )
            .unwrap();
        }
        let bytes = file(&from, "all", None);
        // Two individually-capped rows gross past the cap.
        let mut archive = read(&bytes);
        archive.event_credit_adjustments[0].amount_cents = limits::MAX_AMOUNT_CENTS;
        let second = EventCreditAdjustmentExport {
            id: 2,
            player_id: 1,
            kind: "adjustment".into(),
            amount_cents: limits::MAX_AMOUNT_CENTS,
            note: "more".into(),
            created_at: 201,
        };
        archive.event_credit_adjustments.push(second);
        assert!(import_data(&app().lock_db(), archive, true).is_err());
        // Incomplete marker with adjustments present: refused.
        let mut archive = read(&bytes);
        archive.event_credit_complete = Some(false);
        assert!(import_data(&app().lock_db(), archive, true).is_err());
        let second = EventCreditAdjustmentExport {
            id: 2,
            player_id: 1,
            kind: "redeem".into(),
            amount_cents: -limits::MAX_AMOUNT_CENTS,
            note: "more".into(),
            created_at: 201,
        };
        let mut archive = read(&bytes);
        archive.event_credit_adjustments[0].amount_cents = -limits::MAX_AMOUNT_CENTS;
        archive.event_credit_adjustments[0].kind = "redeem".into();
        archive.event_credit_adjustments.push(second);
        assert!(import_data(&app().lock_db(), archive, true).is_err());
    }

    #[tokio::test]
    async fn legacy_ambiguous_and_incomplete_files() {
        let from = funded_source(false).await;
        let bytes = file(&from, "tournaments", Some(1));
        // Legacy shape: no completeness marker, no adjustments.
        let mut legacy = read(&bytes);
        legacy.event_credit_complete = None;
        legacy.event_credit_adjustments.clear();
        let dest = app();
        let db = dest.lock_db();
        let preview = import_data(&db, read(&serde_json::to_vec(&legacy).unwrap()), false).unwrap();
        assert!(preview.event_credit_requires_confirmation);
        assert!(preview
            .event_credit_warnings
            .iter()
            .any(|w| w.contains("predates")));
        assert!(import_data(&db, read(&serde_json::to_vec(&legacy).unwrap()), true).is_err());
        assert_eq!(count_rows(&db, "tournaments"), 0);
        import_data_confirm(
            &db,
            read(&serde_json::to_vec(&legacy).unwrap()),
            true,
            false,
            preview.event_credit_digest,
            crate::modules::Modules::default(),
        )
        .unwrap();
        assert_eq!(balance_of(&db, "B"), 1000);
        // Declared incomplete: accrual excluded, reported, and
        // re-import matches the zeroed copy instead of duplicating.
        let mut incomplete = read(&bytes);
        incomplete.event_credit_complete = Some(false);
        incomplete.event_credit_adjustments.clear();
        let dest = app();
        let db = dest.lock_db();
        let report =
            import_data(&db, read(&serde_json::to_vec(&incomplete).unwrap()), true).unwrap();
        assert_eq!(balance_of(&db, "B"), 0);
        let change = report
            .event_credit_changes
            .iter()
            .find(|c| c.player == "B")
            .unwrap();
        assert_eq!(change.excluded_accrual_cents, 1000);
        assert_eq!(change.delta_cents, 0);
        let report =
            import_data(&db, read(&serde_json::to_vec(&incomplete).unwrap()), true).unwrap();
        assert_eq!(report.tournaments.added, 0);
        assert_eq!(report.tournaments.matched, 1);
        assert_eq!(count_rows(&db, "tournaments"), 1);
    }

    #[tokio::test]
    async fn preexisting_negative_matched_ok_worsening_refused() {
        let from = funded_source(false).await;
        let bytes = file(&from, "tournaments", Some(1));
        let dest = app();
        let db = dest.lock_db();
        import_data(&db, read(&bytes), true).unwrap();
        // A negative balance arrives by some other path.
        db.execute(
            "INSERT INTO event_credit_adjustments
                 (player_id,kind,amount_cents,note,created_at)
             SELECT id,'adjustment',-500,'correction',400 FROM players WHERE name='B'",
            [],
        )
        .unwrap();
        assert_eq!(balance_of(&db, "B"), -200);
        // Fully matched re-import does not worsen it: allowed.
        let report = import_data(&db, read(&bytes), true).unwrap();
        assert_eq!(report.event_credit_adjustments.matched, 1);
        assert!(report
            .event_credit_warnings
            .iter()
            .any(|w| w.contains("negative")));
        assert_eq!(balance_of(&db, "B"), -200);
        // A further redemption worsens it: refused, even with
        // the confirmation digest from its own preview shape.
        let mut worse = read(&bytes);
        worse
            .event_credit_adjustments
            .push(EventCreditAdjustmentExport {
                id: 99,
                player_id: 2,
                kind: "redeem".into(),
                amount_cents: -100,
                note: "more".into(),
                created_at: 500,
            });
        assert!(import_data(&db, worse, true).is_err());
        assert_eq!(balance_of(&db, "B"), -200);
    }

    #[tokio::test]
    async fn conflict_holds_adjustments_and_copy_never_resurrects() {
        let from = funded_source(false).await;
        let bytes = file(&from, "tournaments", Some(1));
        // Same identity, changed contents.
        let mut changed = read(&bytes);
        changed.tournaments[0].levels[0].duration_secs += 60;
        let changed_bytes = serde_json::to_vec(&changed).unwrap();

        // Conflict + a new adjustment: held in preview, apply
        // refused atomically.
        let mut held_file = read(&bytes);
        held_file.tournaments[0].levels[0].duration_secs += 60;
        held_file
            .event_credit_adjustments
            .push(EventCreditAdjustmentExport {
                id: 99,
                player_id: 2,
                kind: "redeem".into(),
                amount_cents: -100,
                note: "more".into(),
                created_at: 500,
            });
        let held_bytes = serde_json::to_vec(&held_file).unwrap();
        let dest = app();
        let db = dest.lock_db();
        import_data(&db, read(&bytes), true).unwrap();
        assert_eq!(balance_of(&db, "B"), 300);
        let preview = import_data(&db, read(&held_bytes), false).unwrap();
        assert!(preview.event_credit_held);
        assert_eq!(preview.event_credit_adjustments.added, 0);
        let change = preview
            .event_credit_changes
            .iter()
            .find(|c| c.player == "B")
            .unwrap();
        assert_eq!(change.held_accrual_cents, 1000);
        assert!(preview
            .event_credit_warnings
            .iter()
            .any(|w| w.contains("held")));
        assert!(import_data(&db, read(&held_bytes), true).is_err());
        assert_eq!(balance_of(&db, "B"), 300);
        assert_eq!(count_rows(&db, "tournaments"), 1);
        assert_eq!(count_rows(&db, "event_credit_adjustments"), 1);

        // Copy: accrual zeroed, matched redemption stays matched,
        // balance stays 300; re-import matches, no third copy.
        let report = import_data_options(
            &db,
            read(&changed_bytes),
            true,
            crate::modules::Modules::default(),
            true,
        )
        .unwrap();
        assert_eq!(report.tournaments.added, 1);
        assert_eq!(balance_of(&db, "B"), 300);
        let change = report
            .event_credit_changes
            .iter()
            .find(|c| c.player == "B")
            .unwrap();
        assert_eq!(change.excluded_accrual_cents, 1000);
        assert_eq!(change.adjustments_matched, 1);
        let report = import_data(&db, read(&changed_bytes), true).unwrap();
        assert_eq!(report.tournaments.added, 0);
        assert_eq!(count_rows(&db, "tournaments"), 2);
        assert_eq!(balance_of(&db, "B"), 300);

        // Conflict without adjustments: existing behaviour —
        // reported, skipped, import succeeds.
        let mut no_adjustments = read(&changed_bytes);
        no_adjustments.event_credit_adjustments.clear();
        no_adjustments.event_credit_complete = None;
        let dest = app();
        let db = dest.lock_db();
        import_data(&db, read(&bytes), true).unwrap();
        let report = import_data(
            &db,
            read(&serde_json::to_vec(&no_adjustments).unwrap()),
            true,
        )
        .unwrap();
        assert_eq!(report.conflicts.len(), 1);
        assert!(!report.event_credit_held);
        assert_eq!(report.tournaments.added, 0);
        assert_eq!(balance_of(&db, "B"), 300);
    }

    #[test]
    fn same_name_event_credit_tuple_refused_distinct_imports() {
        let from = app();
        {
            let db = from.lock_db();
            db.execute_batch(
                "INSERT INTO players (id,name,email,created_at,portable_id)
                     VALUES (1,'Sam','sam@example.test',100,
                             'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb');
                 INSERT INTO event_credit_adjustments
                     (player_id,kind,amount_cents,note,created_at)
                     VALUES (1,'adjustment',500,'goodwill',200);",
            )
            .unwrap();
        }
        let bytes = file(&from, "all", None);
        let dest = app();
        let db = dest.lock_db();
        db.execute_batch(
            "INSERT INTO players (id,name,email,created_at,portable_id)
                 VALUES (1,'Sam','other@example.test',50,
                         'cccccccccccccccccccccccccccccccc');
             INSERT INTO event_credit_adjustments
                 (player_id,kind,amount_cents,note,created_at)
                 VALUES (1,'adjustment',500,'goodwill',200);",
        )
        .unwrap();
        // Identical event-credit tuple under a same-name local
        // player: refused, naming event credit.
        let err = match import_data(&db, read(&bytes), true) {
            Ok(_) => panic!("same-name event credit tuple must be refused"),
            Err(err) => err,
        };
        assert!(format!("{err:?}").contains("event credit"), "{err:?}");
        assert_eq!(count_rows(&db, "players"), 1);
        // A distinct tuple is a distinct person: imports (with
        // the positive-adjustment confirmation).
        let mut distinct = read(&bytes);
        distinct.event_credit_adjustments[0].note = "different goodwill".into();
        let distinct_bytes = serde_json::to_vec(&distinct).unwrap();
        let preview = import_data(&db, read(&distinct_bytes), false).unwrap();
        import_data_confirm(
            &db,
            read(&distinct_bytes),
            true,
            false,
            preview.event_credit_digest,
            crate::modules::Modules::default(),
        )
        .unwrap();
        assert_eq!(count_rows(&db, "players"), 2);
    }

    #[tokio::test]
    async fn sounds_round_trip_with_id_remapping_and_old_exports() {
        let from = app();
        let mp3 = super::sounds::tests::mp3();
        let sound_id = {
            let db = from.lock_db();
            super::sounds::insert_sound(&db, "Air horn", "audio/mpeg", &mp3, 100).unwrap()
        };
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id":1,"options":{
                "sounds":{"level_change":sound_id,"winner":sound_id},
                "sound_voice_mode":"sound_only"}})),
        )
        .await
        .unwrap();
        // Tournament-scoped export carries the referenced sound.
        let bytes = file(&from, "tournaments", Some(1));
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(value["sounds"].as_array().unwrap().len(), 1);
        assert_eq!(value["sounds"][0]["name"], "Air horn");

        // Destination already has a different sound with the same
        // name (and the same local ID): the import must remap the
        // assignment to the imported copy, renamed, not collide.
        let dest = app();
        let other = {
            let db = dest.lock_db();
            let mut different = mp3.clone();
            different.push(7);
            super::sounds::insert_sound(&db, "Air horn", "audio/mpeg", &different, 100).unwrap()
        };
        assert_eq!(other, sound_id);
        let report = import_data(&dest.lock_db(), read(&bytes), true).unwrap();
        assert_eq!(report.sounds.added, 1);
        assert_eq!(report.sounds.matched, 0);
        let t = db::get_tournament(&dest.lock_db(), 1).unwrap().unwrap();
        let assigned = t.settings.options.sounds.level_change.unwrap();
        assert_ne!(assigned, other, "assignment remapped to imported sound");
        assert_eq!(t.settings.options.sounds.winner, Some(assigned));
        // Legacy sound_only in the source migrated to custom modes,
        // and the export carries modes (no legacy field).
        assert_eq!(
            t.settings.options.sound_modes.level_change,
            db::EventSoundMode::Custom
        );
        assert_eq!(
            t.settings.options.sound_modes.winner,
            db::EventSoundMode::Custom
        );
        assert_eq!(
            t.settings.options.sound_modes.bubble,
            db::EventSoundMode::ToneVoice
        );
        assert_eq!(
            value["tournaments"][0]["tournament"]["options"]["sound_modes"]["winner"],
            "custom"
        );
        assert!(value["tournaments"][0]["tournament"]["options"]
            .get("sound_voice_mode")
            .is_none());
        let imported = super::sounds::get_sound(&dest.lock_db(), assigned)
            .unwrap()
            .unwrap();
        assert_eq!(imported.name, "Air horn (imported)");
        assert_eq!(imported.data, mp3);
        // Re-import matches by content instead of duplicating.
        let report = import_data(&dest.lock_db(), read(&bytes), true).unwrap();
        assert_eq!(report.sounds.added, 0);
        assert_eq!(report.sounds.matched, 1);
        assert_eq!(
            super::sounds::list_sounds(&dest.lock_db()).unwrap().len(),
            2
        );

        // Older export (no sounds field, no assignments) imports fine.
        let mut old = value.clone();
        old.as_object_mut().unwrap().remove("sounds");
        for profile in old["profiles"].as_array_mut().unwrap() {
            profile["options"].as_object_mut().unwrap().remove("sounds");
            profile["options"]
                .as_object_mut()
                .unwrap()
                .remove("sound_voice_mode");
            profile["options"]
                .as_object_mut()
                .unwrap()
                .remove("sound_modes");
        }
        let event = &mut old["tournaments"][0];
        event["tournament"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("sounds");
        event["tournament"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("sound_voice_mode");
        event["tournament"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("sound_modes");
        let fresh = app();
        import_data(
            &fresh.lock_db(),
            read(&serde_json::to_vec(&old).unwrap()),
            true,
        )
        .unwrap();
        let t = db::get_tournament(&fresh.lock_db(), 1).unwrap().unwrap();
        assert_eq!(t.settings.options.sounds, db::SoundAssignments::default());
        assert_eq!(t.settings.options.sound_modes, db::SoundModes::default());

        // Pre-mode export with assignments + legacy global setting:
        // modes derive on import (sound_only → custom).
        let mut legacy = value.clone();
        for profile in legacy["profiles"].as_array_mut().unwrap() {
            profile["options"]
                .as_object_mut()
                .unwrap()
                .remove("sound_modes");
        }
        let event = &mut legacy["tournaments"][0];
        event["tournament"]["options"]
            .as_object_mut()
            .unwrap()
            .remove("sound_modes");
        event["tournament"]["options"]["sound_voice_mode"] = json!("sound_only");
        let fresh = app();
        import_data(
            &fresh.lock_db(),
            read(&serde_json::to_vec(&legacy).unwrap()),
            true,
        )
        .unwrap();
        let t = db::get_tournament(&fresh.lock_db(), 1).unwrap().unwrap();
        assert_eq!(
            t.settings.options.sound_modes.level_change,
            db::EventSoundMode::Custom
        );
        assert_eq!(
            t.settings.options.sound_modes.bubble,
            db::EventSoundMode::ToneVoice
        );
        assert!(t.settings.options.sounds.level_change.is_some());

        // A sound that is not audio, and an assignment referencing a
        // sound missing from the file, are both rejected.
        let mut bogus = value.clone();
        bogus["sounds"][0]["data_base64"] =
            json!(super::branding::base64_encode(b"#!/bin/sh\necho pwned"));
        assert!(import_data(
            &app().lock_db(),
            read(&serde_json::to_vec(&bogus).unwrap()),
            true
        )
        .is_err());
        let mut missing = value.clone();
        missing["sounds"] = json!([]);
        assert!(import_data(
            &app().lock_db(),
            read(&serde_json::to_vec(&missing).unwrap()),
            true
        )
        .is_err());
        // A custom mode without an assignment is rejected on import.
        let mut unassigned = value.clone();
        unassigned["tournaments"][0]["tournament"]["options"]["sounds"]["winner"] = Value::Null;
        assert!(import_data(
            &app().lock_db(),
            read(&serde_json::to_vec(&unassigned).unwrap()),
            true
        )
        .is_err());
        // Oversize sound in file is rejected before decoding pools.
        let mut huge = value;
        huge["sounds"][0]["data_base64"] = json!(super::branding::base64_encode(&vec![
            0u8;
            super::sounds::MAX_SOUND_BYTES
                + 1
        ]));
        assert!(import_data(
            &app().lock_db(),
            read(&serde_json::to_vec(&huge).unwrap()),
            true
        )
        .is_err());
    }

    #[tokio::test]
    async fn season_round_trip_preserves_history_despite_colliding_ids() {
        let from = app();
        let dest = app();
        {
            let db = from.lock_db();
            write_season(
                &db,
                None,
                &json!({"name":"League","best_n_results":4,"points_formula":{"type":"inverse"}}),
            )
            .unwrap();
            db.execute(
                "INSERT INTO players(name,created_at) VALUES('Unrelated',1)",
                [],
            )
            .unwrap();
            db.execute("UPDATE profiles SET name='Special' WHERE id=1", [])
                .unwrap();
        }
        let _=create_tournament(State(from.clone()),Json(json!({"profile_id":1,"season_id":1,
            "name":"Final","bounty_cents":2000,"options":{"progressive":true,"brand":"Club","seats_per_table":3}}))).await.unwrap();
        for name in ["Bob", "Alice"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        let _ = desk_action(
            State(from.clone()),
            Path(1),
            Json(json!({"action":"wait","name":"Eve"})),
        )
        .await
        .unwrap();
        let _ = bust_player(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"eliminated_by_player_id":3})),
        )
        .await
        .unwrap();
        let _ = finalize(State(from.clone()), Path(1)).await.unwrap();
        from.lock_db()
            .execute(
                "UPDATE players SET active=0,notes='test',email='bob@example.com' WHERE name='Bob'",
                [],
            )
            .unwrap();
        let bytes = file(&from, "season", Some(1));
        assert_eq!(read(&bytes).players.len(), 3);
        let db = dest.lock_db();
        db.execute(
            "INSERT INTO players(name,created_at) VALUES('Local',1),('Another',1),('Third',1)",
            [],
        )
        .unwrap();
        write_season(&db, None, &json!({"name":"Local season"})).unwrap();
        let preview = import_data(&db, read(&bytes), false).unwrap();
        assert_eq!(preview.entries, 2);
        assert_eq!(preview.bounties, 1);
        assert_eq!(db::list_players(&db, true).unwrap().len(), 3);
        assert!(db::list_tournaments(&db).unwrap().is_empty());
        let saved = import_data(&db, read(&bytes), true).unwrap();
        assert_eq!(saved.profiles.added, 1);
        let t = db::get_tournament(&db, 1).unwrap().unwrap();
        assert_eq!(t.season_id, Some(2));
        assert_ne!(t.profile_id, Some(1));
        assert_eq!(t.settings.options.brand, "Club");
        let state = state::state_for(&db, &t).unwrap();
        assert_eq!(state["players"][0]["name"], "Alice");
        assert_eq!(state["players"][0]["bounty_cents"], 4000);
        assert_eq!(
            state["players"][1]["eliminated_by_player_id"],
            state["players"][0]["player_id"]
        );
        assert_eq!(season_standings(&db, 2).unwrap().len(), 2);
        let bob = db::get_player(&db, state["players"][1]["player_id"].as_i64().unwrap())
            .unwrap()
            .unwrap();
        assert!(!bob.active);
        assert_eq!(bob.email, "bob@example.com");
        assert_eq!(bob.notes, "test");
        let pending = Arrival::load(&db, 1).unwrap();
        assert!(pending[0].waiting);
        assert_eq!(
            db::get_player(&db, pending[0].player_id)
                .unwrap()
                .unwrap()
                .name,
            "Eve"
        );
        let again = import_data(&db, read(&bytes), true).unwrap();
        assert_eq!(again.tournaments.matched, 1);
        assert_eq!(
            again.players.added + again.profiles.added + again.seasons.added,
            0
        );
        assert_eq!(Entry::load(&db, 1).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn invalid_dependency_rolls_back_and_running_clocks_pause() {
        let source = app();
        let _ = create_tournament(State(source.clone()), Json(json!({"profile_id":1})))
            .await
            .unwrap();
        let _ = register_player(State(source.clone()), Path(1), Json(json!({"name":"Rae"})))
            .await
            .unwrap();
        let _ = clock_control(
            State(source.clone()),
            Path(1),
            Json(json!({"action":"start"})),
        )
        .await
        .unwrap();
        let bytes = file(&source, "all", None);
        let mut wrong = read(&bytes);
        wrong.tournaments[0].entries[0].player_id = 99;
        let conn = db::open(":memory:").unwrap();
        assert!(import_data(&conn, wrong, true).is_err());
        assert!(db::list_players(&conn, true).unwrap().is_empty());
        assert!(db::list_tournaments(&conn).unwrap().is_empty());
        let mut data = read(&bytes);
        data.tournaments[0].tournament.level_ends_at = Some(data.exported_at + 123);
        let report = import_data(&conn, data, true).unwrap();
        assert_eq!(report.paused, 1);
        let restored = db::get_tournament(&conn, 1).unwrap().unwrap();
        assert_eq!(restored.status, "paused");
        assert_eq!(restored.paused_remaining_secs, Some(123));
        assert_eq!(restored.level_ends_at, None);
        assert_eq!(report.profiles.added, 0);
    }

    #[tokio::test]
    async fn import_rejects_overflow_and_impossible_state() {
        // Regression (C4/C11): unbounded chips/amounts used to import
        // fine, then SQL SUM overflow permanently 500'd every
        // state/list/dashboard endpoint.
        let source = app();
        let _ = create_tournament(State(source.clone()), Json(json!({"profile_id":1})))
            .await
            .unwrap();
        for name in ["A", "B"] {
            let _ = register_player(State(source.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        let bytes = file(&source, "tournaments", Some(1));
        let dest = app();
        let conn = dest.lock_db();
        let mut huge_chips = read(&bytes);
        for e in &mut huge_chips.tournaments[0].entries {
            e.chips = 9_000_000_000_000_000_000;
        }
        assert!(import_data(&conn, huge_chips, true).is_err());
        let mut huge_amount = read(&bytes);
        huge_amount.tournaments[0].entries[0].amount_cents = i64::MAX;
        assert!(import_data(&conn, huge_amount, true).is_err());
        // Impossible clock/result state.
        let mut scheduled_remainder = read(&bytes);
        scheduled_remainder.tournaments[0]
            .tournament
            .paused_remaining_secs = Some(i64::MAX);
        assert!(import_data(&conn, scheduled_remainder, true).is_err());
        let mut bad_h4h = read(&bytes);
        bad_h4h.tournaments[0].tournament.hand_for_hand = 99;
        bad_h4h.tournaments[0].tournament.h4h_hands = i64::MAX;
        assert!(import_data(&conn, bad_h4h, true).is_err());
        let mut alive_position = read(&bytes);
        alive_position.tournaments[0].results[0].finish_position = Some(1);
        assert!(import_data(&conn, alive_position, true).is_err());
        let mut dupe_position = read(&bytes);
        for r in &mut dupe_position.tournaments[0].results {
            r.alive = false;
            r.finish_position = Some(1);
            r.seat = 0;
        }
        assert!(import_data(&conn, dupe_position, true).is_err());
        let mut negative_payout = read(&bytes);
        negative_payout.tournaments[0].results[0].payout_cents = -1;
        assert!(import_data(&conn, negative_payout, true).is_err());
        let mut long_name = read(&bytes);
        long_name.players[0].name = "x".repeat(limits::MAX_NAME_CHARS + 1);
        assert!(import_data(&conn, long_name, true).is_err());
        // Nothing landed, and the clean file still imports.
        assert!(db::list_tournaments(&conn).unwrap().is_empty());
        import_data(&conn, read(&bytes), true).unwrap();
        assert_eq!(db::list_tournaments(&conn).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn large_import_preview_does_not_block_other_requests() {
        // Regression (C5): preview used to hold the global DB mutex
        // for the whole merge (18 s for 60k players in the audit), so
        // a concurrent list request queued behind it. With a
        // file-backed DB the import runs on a second connection.
        let dir = std::env::temp_dir().join(format!(
            "poker-clock-c5-{}-{}",
            std::process::id(),
            db::now_secs()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.db");
        let path_str = path.to_string_lossy().into_owned();
        let state = AppState::builder()
            .db(db::open(&path_str).unwrap())
            .maybe_db_path(Some(path_str))
            .build();
        // 30,000-player archive (preview only; nothing is applied).
        let players: Vec<Value> = (1..=30_000)
            .map(|i| {
                json!({"id":i,"name":format!("Player {i}"),"nickname":"","email":"",
                       "notes":"","active":true,"created_at":1})
            })
            .collect();
        let archive = json!({"format":"poker-clock","version":1,"exported_at":1,
                             "players":players,"seasons":[],"profiles":[],"tournaments":[]});
        let body = axum::body::Bytes::from(serde_json::to_vec(&archive).unwrap());
        let mut headers = HeaderMap::new();
        headers.insert(header::CONTENT_TYPE, "application/json".parse().unwrap());
        let import_state = state.clone();
        let import_task = tokio::spawn(async move {
            import(
                State(import_state),
                headers,
                Query(ImportMode {
                    apply: false,
                    ..Default::default()
                }),
                body,
            )
            .await
        });
        // The probe must complete promptly while the preview is
        // still merging — on the old code it waited for the mutex.
        let probe = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            list_tournaments(State(state.clone())),
        )
        .await;
        assert!(probe.is_ok(), "concurrent request blocked behind import");
        assert!(
            !import_task.is_finished(),
            "import finished before probe; test data too small to prove concurrency"
        );
        // Regression (M3): a *writer* must also proceed during
        // preview. Preview used to hold the WAL write lock for the
        // whole merge (insert-then-rollback on the real database),
        // so a clock write queued on busy_timeout and then failed
        // with "database is locked". Preview now merges into a
        // scratch snapshot; the real database only sees a reader.
        let write_started = std::time::Instant::now();
        state
            .lock_db()
            .execute(
                "INSERT INTO players (name, created_at) VALUES ('Probe', 1)",
                [],
            )
            .unwrap();
        assert!(
            write_started.elapsed() < std::time::Duration::from_secs(2),
            "concurrent writer blocked behind import preview"
        );
        assert!(
            !import_task.is_finished(),
            "import finished before writer probe; test data too small"
        );
        let report = import_task.await.unwrap().unwrap().0;
        assert_eq!(report["players"]["added"], 30_000);
        // Preview rolled back.
        let Json(list) = list_players(
            State(state.clone()),
            // No PIN configured in this test state, so an empty
            // session still counts as admin (see auth.rs).
            tower_sessions::Session::new(
                None,
                std::sync::Arc::new(tower_sessions::MemoryStore::default()),
                None,
            ),
            Query(std::collections::HashMap::from([(
                "all".into(),
                "1".into(),
            )])),
        )
        .await
        .unwrap();
        // Only the writer probe landed; the 30,000 previewed
        // players did not, and no scratch file is left behind.
        let names: Vec<&str> = list["players"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, vec!["Probe"]);
        for entry in std::fs::read_dir(&dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.contains("import-preview"),
                "scratch left behind: {name}"
            );
        }
        drop(state);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn credit_archive(txns: Vec<CreditTxnExport>) -> Archive {
        Archive {
            format: FORMAT.into(),
            version: VERSION,
            exported_at: 1_700_000_000,
            players: vec![
                db::Player {
                    id: 7,
                    name: "Ann".into(),
                    nickname: String::new(),
                    email: String::new(),
                    notes: String::new(),
                    payment_method: String::new(),
                    payment_handle: String::new(),
                    active: true,
                    created_at: 1_700_000_000,
                    portable_id: String::new(),
                },
                db::Player {
                    id: 8,
                    name: "Ben".into(),
                    nickname: String::new(),
                    email: String::new(),
                    notes: String::new(),
                    payment_method: String::new(),
                    payment_handle: String::new(),
                    active: true,
                    created_at: 1_700_000_000,
                    portable_id: String::new(),
                },
            ],
            seasons: vec![],
            profiles: vec![],
            tournaments: vec![],
            branding: None,
            sounds: vec![],
            cash: None,
            settlements: vec![],
            settlement_checklists: vec![],
            event_credit_adjustments: vec![],
            event_credit_complete: None,
            credit: Some(CreditExport {
                settings: crate::credit::CreditSettings::default(),
                accounts: vec![],
                transactions: txns,
            }),
        }
    }

    fn credit_txn(id: i64, kind: &str, amount_cents: i64) -> CreditTxnExport {
        CreditTxnExport {
            id,
            player_id: 7,
            kind: kind.into(),
            amount_cents,
            note: format!("txn {id}"),
            tournament_id: None,
            reverses_id: None,
            interest_through_at: None,
            created_at: 1_700_000_000 + id,
            recorded_at: 1_700_000_000 + id,
        }
    }

    #[test]
    fn distinct_portable_ids_survive_same_details_rename_and_repeat_import() {
        let dest = app();
        let db = dest.lock_db();
        insert_player(&db, &json!({"name":"Ann"})).unwrap();
        let file = || {
            let mut archive = credit_archive(vec![credit_txn(1, "deposit", 10000)]);
            archive.players.truncate(1);
            archive.players[0].portable_id = "a".repeat(32);
            archive
        };
        let preview = import_data_with_credit(&db, file(), false, true).unwrap();
        assert_eq!(preview.players.added, 1);
        assert!(preview
            .notes
            .iter()
            .any(|n| n.contains("distinct portable IDs")));
        import_data_with_credit(&db, file(), true, true).unwrap();
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM credit_transactions WHERE player_id=1"
            ),
            0
        );
        db.execute("UPDATE players SET name='Renamed' WHERE id=1", [])
            .unwrap();
        let replay = import_data_with_credit(&db, file(), true, true).unwrap();
        assert_eq!(replay.players.added, 0);
        assert_eq!(replay.credit_transactions.added, 0);
        assert_eq!(
            count(&db, "SELECT SUM(amount_cents) FROM credit_transactions"),
            10000
        );
    }

    #[test]
    fn archive_credit_dates_follow_live_clock_tolerance() {
        let dest = app();
        let db = dest.lock_db();
        for field in ["effective", "recorded", "interest"] {
            let mut txn = credit_txn(1, "deposit", 5000);
            let future = db::now_secs() + 86400;
            match field {
                "effective" => txn.created_at = future,
                "recorded" => txn.recorded_at = future,
                _ => {
                    txn.kind = "interest".into();
                    txn.amount_cents = -5000;
                    txn.created_at = future;
                    txn.interest_through_at = Some(future);
                }
            }
            assert!(import_data_with_credit(&db, credit_archive(vec![txn]), true, true).is_err());
        }
        assert_eq!(count(&db, "SELECT COUNT(*) FROM players"), 0);
        let mut txn = credit_txn(1, "deposit", 5000);
        txn.created_at = db::now_secs() + 60;
        txn.recorded_at = txn.created_at;
        import_data_with_credit(&db, credit_archive(vec![txn]), true, true).unwrap();
    }

    #[test]
    fn credit_import_void_before_target_keeps_reversal_link() {
        // The void (id 1) precedes its target borrow (id 2) in ID
        // order. The link must survive import, or the borrow could
        // be voided a second time and create money.
        let mut void = credit_txn(1, "adjustment", 5_000);
        void.reverses_id = Some(2);
        let borrow = credit_txn(2, "borrow", -5_000);
        let dest = app();
        let db = dest.lock_db();
        let report =
            import_data_with_credit(&db, credit_archive(vec![void, borrow]), true, true).unwrap();
        assert_eq!(report.credit_transactions.added, 2);
        let txns = super::credit::load_txns(&db, 1).unwrap();
        assert_eq!(crate::credit::balance(&txns), 0);
        let local_void = txns.iter().find(|t| t.amount_cents == 5_000).unwrap();
        let local_borrow = txns.iter().find(|t| t.amount_cents == -5_000).unwrap();
        assert_eq!(local_void.reverses_id, Some(local_borrow.id));
        // Re-import dedupes and keeps the link (no double-void).
        let mut void = credit_txn(1, "adjustment", 5_000);
        void.reverses_id = Some(2);
        let report = import_data_with_credit(
            &db,
            credit_archive(vec![void, credit_txn(2, "borrow", -5_000)]),
            true,
            true,
        )
        .unwrap();
        assert_eq!(report.credit_transactions.added, 0);
        assert_eq!(super::credit::load_txns(&db, 1).unwrap().len(), 2);
    }

    #[test]
    fn credit_import_rejects_hostile_transactions() {
        let dest = app();
        let db = dest.lock_db();
        let mut cases: Vec<Vec<CreditTxnExport>> = vec![
            // Sign/kind mismatches.
            vec![credit_txn(1, "deposit", -7_000)],
            vec![credit_txn(1, "interest", 999)],
            vec![credit_txn(1, "borrow", 5_000)],
            // i64::MIN must not panic or bypass the amount cap.
            vec![credit_txn(1, "adjustment", i64::MIN)],
            vec![credit_txn(1, "adjustment", i64::MAX)],
        ];
        // interest_through_at in year 2100 / on a non-interest row.
        let mut future_through = credit_txn(1, "interest", -100);
        future_through.interest_through_at = Some(4_102_444_800);
        cases.push(vec![future_through]);
        let mut wrong_kind = credit_txn(1, "borrow", -100);
        wrong_kind.interest_through_at = Some(wrong_kind.created_at);
        cases.push(vec![wrong_kind]);
        let mut void = credit_txn(2, "adjustment", 5000);
        void.reverses_id = Some(1);
        let mut second_void = credit_txn(3, "adjustment", -5000);
        second_void.reverses_id = Some(2);
        cases.push(vec![credit_txn(1, "borrow", -5000), void, second_void]);
        // Self-reversal, duplicate reversal, inexact reversal.
        let mut self_rev = credit_txn(1, "adjustment", 5_000);
        self_rev.reverses_id = Some(1);
        cases.push(vec![self_rev]);
        let mut v1 = credit_txn(1, "adjustment", 5_000);
        v1.reverses_id = Some(3);
        let mut v2 = credit_txn(2, "adjustment", 5_000);
        v2.reverses_id = Some(3);
        cases.push(vec![v1, v2, credit_txn(3, "borrow", -5_000)]);
        let mut inexact = credit_txn(1, "adjustment", 4_999);
        inexact.reverses_id = Some(2);
        cases.push(vec![inexact, credit_txn(2, "borrow", -5_000)]);
        // Reversal of another player's transaction.
        let mut cross = credit_txn(1, "adjustment", 5_000);
        cross.reverses_id = Some(2);
        let mut other = credit_txn(2, "borrow", -5_000);
        other.player_id = 8;
        cases.push(vec![cross, other]);
        for case in cases {
            assert!(
                import_data_with_credit(&db, credit_archive(case), true, true).is_err(),
                "hostile credit archive must be rejected"
            );
        }
        // Nothing was applied by any rejected import.
        let count: i64 = db
            .query_row("SELECT count(*) FROM credit_transactions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }

    #[tokio::test]
    async fn finished_import_must_reconcile_money_positions_and_points() {
        // Regression (M2): a finished tournament in an archive was
        // accepted with invented positions/payouts/bounties/points
        // (positions 1/50/99 and ~100M-cent payouts against an
        // 11,100c pool in the audit). Every tampering below must be
        // rejected with nothing imported; the clean file imports
        // and re-imports as identical.
        let from = app();
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id":1,"name":"Final","buyin_cents":10000,
                        "bounty_cents":2500,"promo_cents":0})),
        )
        .await
        .unwrap();
        for name in ["A", "B", "C"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        let _ = bust_player(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":3,"eliminated_by_player_id":2})),
        )
        .await
        .unwrap();
        // Unfinished: invented recorded payout is rejected too.
        let unfinished = file(&from, "tournaments", Some(1));
        let mut invented = read(&unfinished);
        invented.tournaments[0].results[0].payout_cents = 99_999;
        assert!(import_data(&app().lock_db(), invented, true).is_err());

        let _ = bust_player(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id":2,"eliminated_by_player_id":1})),
        )
        .await
        .unwrap();
        let _ = finalize(State(from.clone()), Path(1)).await.unwrap();
        let bytes = file(&from, "tournaments", Some(1));

        type Tamper = Box<dyn Fn(&mut Archive)>;
        let tamperings: Vec<(&str, Tamper)> = vec![
            (
                "positions 1/50/99",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].results[1].finish_position = Some(50);
                    a.tournaments[0].results[2].finish_position = Some(99);
                }),
            ),
            (
                "invented payout",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].results[0].payout_cents = 99_999_999;
                }),
            ),
            (
                "payout shifted between places, sum kept",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].results[0].payout_cents -= 100;
                    a.tournaments[0].results[1].payout_cents += 100;
                }),
            ),
            (
                "invented bounty",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].results[0].bounty_cents = 66_666_666;
                }),
            ),
            (
                "bounty shifted to a non-winner, sum kept",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].results[0].bounty_cents -= 100;
                    a.tournaments[0].results[2].bounty_cents += 100;
                }),
            ),
            (
                "invented points",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].results[0].points = 5000.0;
                }),
            ),
            (
                "entry amount off settings",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].entries[0].amount_cents += 1;
                }),
            ),
            (
                "still alive",
                Box::new(|a: &mut Archive| {
                    a.tournaments[0].results[0].alive = true;
                    a.tournaments[0].results[0].finish_position = None;
                }),
            ),
        ];
        for (label, tamper) in tamperings {
            let dest = app();
            let mut archive = read(&bytes);
            tamper(&mut archive);
            assert!(
                import_data(&dest.lock_db(), archive, true).is_err(),
                "{label} must be rejected"
            );
            assert!(
                db::list_tournaments(&dest.lock_db()).unwrap().is_empty(),
                "{label}: nothing may land"
            );
        }
        // Clean file imports; identical re-import is matched/skipped
        // with no conflict.
        let dest = app();
        let report = import_data(&dest.lock_db(), read(&bytes), true).unwrap();
        assert_eq!(report.tournaments.added, 1);
        let again = import_data(&dest.lock_db(), read(&bytes), true).unwrap();
        assert_eq!(again.tournaments.matched, 1);
        assert_eq!(again.skipped, vec!["Final".to_string()]);
        assert!(again.conflicts.is_empty());
    }

    #[tokio::test]
    async fn changed_tournament_is_a_conflict_until_imported_as_copy() {
        // Regression (M5): identity (name, scheduled_at, created_at)
        // alone decided the merge, so a changed tournament was
        // silently skipped and credit transactions attached to the
        // different local tournament.
        let from = app();
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id":1,"name":"Weekly","buyin_cents":10000,
                        "bounty_cents":0,"promo_cents":0})),
        )
        .await
        .unwrap();
        for name in ["A", "B"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name":name})))
                .await
                .unwrap();
        }
        let bytes = file(&from, "tournaments", Some(1));
        let dest = app();
        import_data(&dest.lock_db(), read(&bytes), true).unwrap();

        // Same identity, different content: buy-in changed, with the
        // entry amounts changed to match (a self-consistent file).
        let mut changed = read(&bytes);
        changed.tournaments[0].tournament.settings.buyin_cents = 55_500;
        for entry in &mut changed.tournaments[0].entries {
            entry.amount_cents = 55_500;
        }
        // A credit transaction referencing the changed tournament.
        changed.credit = Some(CreditExport {
            settings: crate::credit::CreditSettings::default(),
            accounts: vec![],
            transactions: vec![CreditTxnExport {
                id: 1,
                player_id: changed.players[0].id,
                kind: "deposit".into(),
                amount_cents: 10_000,
                note: "buy-in".into(),
                tournament_id: Some(changed.tournaments[0].tournament.id),
                reverses_id: None,
                interest_through_at: None,
                created_at: 1_700_000_000,
                recorded_at: 0,
            }],
        });
        let changed_bytes = serde_json::to_vec(&changed).unwrap();

        // Preview reports the conflict and adds nothing.
        let preview =
            import_data_with_credit(&dest.lock_db(), read(&changed_bytes), false, true).unwrap();
        assert_eq!(preview.conflicts, vec!["Weekly".to_string()]);
        assert_eq!(preview.tournaments.added, 0);
        assert_eq!(preview.tournaments.matched, 0);

        // Apply without the copy opt-in: local tournament untouched,
        // credit transaction imports unlinked, not attached to it.
        let applied =
            import_data_with_credit(&dest.lock_db(), read(&changed_bytes), true, true).unwrap();
        assert_eq!(applied.conflicts, vec!["Weekly".to_string()]);
        assert_eq!(applied.tournaments.added, 0);
        {
            let db = dest.lock_db();
            let tournaments = db::list_tournaments(&db).unwrap();
            assert_eq!(tournaments.len(), 1);
            assert_eq!(tournaments[0].settings.buyin_cents, 10_000);
            let linked: Option<i64> = db
                .query_row("SELECT tournament_id FROM credit_transactions", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(
                linked, None,
                "credit must not attach to the local tournament"
            );
        }

        // Apply as copy: both versions exist, identity fields kept
        // so a later re-import of the changed file matches the copy
        // instead of duplicating it.
        let copied = import_data_options(
            &dest.lock_db(),
            read(&changed_bytes),
            true,
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
            true,
        )
        .unwrap();
        assert_eq!(copied.tournaments.added, 1);
        assert_eq!(copied.conflicts, vec!["Weekly".to_string()]);
        {
            let db = dest.lock_db();
            let mut buyins: Vec<i64> = db::list_tournaments(&db)
                .unwrap()
                .iter()
                .map(|t| t.settings.buyin_cents)
                .collect();
            buyins.sort_unstable();
            assert_eq!(buyins, vec![10_000, 55_500]);
        }
        let again =
            import_data_with_credit(&dest.lock_db(), read(&changed_bytes), true, true).unwrap();
        assert_eq!(again.tournaments.matched, 1);
        assert!(again.conflicts.is_empty());
        assert_eq!(db::list_tournaments(&dest.lock_db()).unwrap().len(), 2);

        // Imported as a copy from the start, the credit transaction
        // attaches to the copy, not the pre-existing tournament.
        let dest2 = app();
        import_data(&dest2.lock_db(), read(&bytes), true).unwrap();
        import_data_options(
            &dest2.lock_db(),
            read(&changed_bytes),
            true,
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
            true,
        )
        .unwrap();
        let db = dest2.lock_db();
        let copy_id = db::list_tournaments(&db)
            .unwrap()
            .into_iter()
            .find(|t| t.settings.buyin_cents == 55_500)
            .unwrap()
            .id;
        let linked: Option<i64> = db
            .query_row("SELECT tournament_id FROM credit_transactions", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(linked, Some(copy_id));
    }

    #[tokio::test]
    async fn version_checked() {
        // Admin gating for export/import is middleware now (auth.rs),
        // covered end-to-end in tests/api_flows.rs.
        let app = app();
        let bytes = file(&app, "profiles", Some(1));
        assert_eq!(read(&bytes).profiles.len(), 1);
        let mut bad_file = read(&bytes);
        bad_file.version = 99;
        assert!(import_data(&app.lock_db(), bad_file, true).is_err());
    }

    /// Seed two players, one open cash session with both seated,
    /// a buy-in each, and a minimised checklist (Ben pays Ann).
    /// Returns (ann, ben, session).
    fn seed_cash_night(conn: &Connection) -> (i64, i64, i64) {
        conn.execute_batch(
            "INSERT INTO players(name, created_at) VALUES ('Ann', 100), ('Ben', 100), ('Host', 100);
             INSERT INTO cash_sessions(name, seats, status, opened_at)
                 VALUES ('Friday cash', 9, 'open', 1000);",
        )
        .unwrap();
        let (ann, ben, host): (i64, i64, i64) = (1, 2, 3);
        let session = conn.last_insert_rowid();
        conn.execute_batch(&format!(
            "INSERT INTO cash_seats(session_id, player_id, seat_no, status, joined_at)
                 VALUES ({session}, {ann}, 1, 'seated', 1010),
                        ({session}, {ben}, 2, 'seated', 1020);
             INSERT INTO cash_entries(session_id, player_id, kind, amount_cents, created_at)
                 VALUES ({session}, {ann}, 'buyin', 10000, 1030),
                        ({session}, {ben}, 'buyin', 10000, 1040),
                        ({session}, {ann}, 'cashout', 15000, 2000),
                        ({session}, {ben}, 'cashout', 5000, 2010);
             INSERT INTO settlement_checklists(source_kind, source_id, mode, generated_at)
                 VALUES ('cash', {session}, 'minimised', 2100);
             INSERT INTO settlements(source_kind, source_id, mode, from_player_id,
                                     to_player_id, amount_cents, created_at)
                 VALUES ('cash', {session}, 'minimised', {ben}, {ann}, 5000, 2100);"
        ))
        .unwrap();
        let _ = host;
        (ann, ben, session)
    }

    fn count(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn stale_reimport_does_not_resurrect_edited_voided_or_paid() {
        let app = app();
        let (_ann, _ben, session) = seed_cash_night(&app.lock_db());
        let bytes = file(&app, "all", None);
        // After the export: edit Ann's cash-out, void Ben's
        // cash-out, mark the transfer paid, close the session
        // (seats left), then re-import the stale file.
        {
            let db = app.lock_db();
            db.execute_batch(&format!(
                "UPDATE cash_entries SET amount_cents=16000, edited_at=3000,
                     original_amount_cents=15000
                   WHERE session_id={session} AND kind='cashout' AND player_id=1;
                 UPDATE cash_entries SET voided_at=3010
                   WHERE session_id={session} AND kind='cashout' AND player_id=2;
                 UPDATE settlements SET paid_at=3020;
                 UPDATE cash_seats SET status='left', left_at=3030;
                 UPDATE cash_sessions SET status='closed', closed_at=3030,
                     counted_chips_cents=0, close_discrepancy_cents=1000;"
            ))
            .unwrap();
        }
        let report = import_data(&app.lock_db(), read(&bytes), true).unwrap();
        assert_eq!(report.cash_sessions.added, 0, "session not duplicated");
        assert_eq!(report.cash_entries.added, 0, "entries not resurrected");
        assert_eq!(report.cash_seats.added, 0, "seats not resurrected");
        assert_eq!(report.settlements.added, 0, "checklist not duplicated");
        assert!(
            report.notes.iter().any(|n| n.contains("older versions")),
            "stale entries noted: {:?}",
            report.notes
        );
        let db = app.lock_db();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM cash_sessions"), 1);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM cash_entries"), 4);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM cash_seats"), 2);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM settlements"), 1);
        // Local newer state survived untouched.
        assert_eq!(
            count(
                &db,
                "SELECT amount_cents FROM cash_entries WHERE kind='cashout' AND player_id=1"
            ),
            16000
        );
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM cash_entries WHERE voided_at IS NOT NULL"
            ),
            1
        );
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM settlements WHERE paid_at IS NOT NULL"
            ),
            1
        );
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM cash_seats WHERE status='left'"),
            2
        );
    }

    #[test]
    fn newer_file_updates_entries_and_marks_forward() {
        // The mirror image: a stale local copy importing a newer
        // file picks up the edit/void/paid marks in place.
        let from = app();
        let (_ann, _ben, session) = seed_cash_night(&from.lock_db());
        let stale = file(&from, "all", None);
        {
            let db = from.lock_db();
            db.execute_batch(&format!(
                "UPDATE cash_entries SET amount_cents=16000, edited_at=3000,
                     original_amount_cents=15000
                   WHERE session_id={session} AND kind='cashout' AND player_id=1;
                 UPDATE settlements SET paid_at=3020;"
            ))
            .unwrap();
        }
        let newer = file(&from, "all", None);
        let dest = app();
        import_data(&dest.lock_db(), read(&stale), true).unwrap();
        let report = import_data(&dest.lock_db(), read(&newer), true).unwrap();
        assert_eq!(report.cash_entries.added, 0);
        assert_eq!(report.settlements.added, 0);
        let db = dest.lock_db();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM cash_entries"), 4);
        assert_eq!(
            count(
                &db,
                "SELECT amount_cents FROM cash_entries WHERE kind='cashout' AND player_id=1"
            ),
            16000,
            "newer edit applied in place"
        );
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM settlements WHERE paid_at IS NOT NULL"
            ),
            1,
            "paid mark reconciled forward"
        );
    }

    #[test]
    fn replaced_checklist_is_not_resurrected_by_stale_import() {
        let app = app();
        let (_ann, _ben, session) = seed_cash_night(&app.lock_db());
        let bytes = file(&app, "all", None);
        // Locally the checklist was replaced with host-is-bank.
        {
            let db = app.lock_db();
            db.execute_batch(&format!(
                "DELETE FROM settlements; DELETE FROM settlement_checklists;
                 INSERT INTO settlement_checklists(source_kind, source_id, mode,
                     host_player_id, generated_at)
                     VALUES ('cash', {session}, 'host_bank', 3, 3000);
                 INSERT INTO settlements(source_kind, source_id, mode, host_player_id,
                     from_player_id, to_player_id, amount_cents, created_at)
                     VALUES ('cash', {session}, 'host_bank', 3, 2, 3, 5000, 3000),
                            ('cash', {session}, 'host_bank', 3, 3, 1, 5000, 3000);"
            ))
            .unwrap();
        }
        let report = import_data(&app.lock_db(), read(&bytes), true).unwrap();
        assert_eq!(report.settlements.added, 0);
        assert_eq!(report.settlements.skipped, 1);
        let db = app.lock_db();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM settlements"), 2);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM settlements WHERE mode='minimised'"
            ),
            0,
            "no parallel checklist"
        );
    }

    #[tokio::test]
    async fn export_includes_nonplaying_host_and_clears_stranded_credit_state() {
        let from = app();
        let (ann, ben, _session) = seed_cash_night(&from.lock_db());
        // A finished tournament Ann and Ben played, with a
        // host-bank checklist whose host did not play, recorded
        // in the credit ledger.
        let _ = create_tournament(
            State(from.clone()),
            Json(json!({"profile_id": 1, "name": "Friday"})),
        )
        .await
        .unwrap();
        for name in ["Ann", "Ben"] {
            let _ = register_player(State(from.clone()), Path(1), Json(json!({"name": name})))
                .await
                .unwrap();
        }
        let _ = bust_player(
            State(from.clone()),
            Path(1),
            Json(json!({"player_id": ben, "eliminated_by_player_id": ann})),
        )
        .await
        .unwrap();
        let _ = finalize(State(from.clone()), Path(1)).await.unwrap();
        let tid = 1;
        {
            let db = from.lock_db();
            db.execute_batch(&format!(
                "INSERT INTO credit_transactions(player_id, kind, amount_cents, created_at, recorded_at)
                     VALUES ({ben}, 'repayment', 5000, 2200, 2200),
                            ({ann}, 'withdrawal', -5000, 2200, 2200);
                 INSERT INTO settlement_checklists(source_kind, source_id, mode,
                     host_player_id, generated_at)
                     VALUES ('tournament', {tid}, 'host_bank', 3, 2100);
                 INSERT INTO settlements(source_kind, source_id, mode, host_player_id,
                     from_player_id, to_player_id, amount_cents, paid_at,
                     credit_recorded_at, credit_repayment_txn_id,
                     credit_withdrawal_txn_id, created_at)
                     VALUES ('tournament', {tid}, 'host_bank', 3, {ben}, 3, 5000,
                             2150, 2200, 1, 2, 2100);"
            ))
            .unwrap();
        }
        // Tournament-scope export: credit does not travel in
        // this scope, and the host is not a participant.
        let data = archive_snapshot(
            &from.lock_db(),
            Selection {
                scope: "tournaments".into(),
                id: Some(tid),
            },
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
        )
        .unwrap()
        .into_archive();
        assert!(
            data.players.iter().any(|p| p.id == 3),
            "non-playing host included in the file roster"
        );
        assert_eq!(data.settlements.len(), 1, "checklist travels");
        assert_eq!(data.settlements[0].paid_at, Some(2150));
        assert_eq!(
            data.settlements[0].credit_recorded_at, None,
            "recorded state cleared when the ledger does not travel"
        );
        assert_eq!(data.settlements[0].credit_repayment_txn_id, None);
        // And it imports into a credit-enabled install as an
        // unrecorded transfer that can be recorded there.
        let dest = app();
        let bytes = serde_json::to_vec(&data).unwrap();
        import_data_with_credit(&dest.lock_db(), read(&bytes), true, true).unwrap();
        let db = dest.lock_db();
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM settlements WHERE credit_recorded_at IS NULL"
            ),
            1
        );
    }

    #[test]
    fn import_clears_credit_state_when_ledger_does_not_travel() {
        // An older file (or a hand-built one) that still carries
        // credit_recorded_at without the credit section.
        let from = app();
        seed_cash_night(&from.lock_db());
        {
            let db = from.lock_db();
            db.execute(
                "UPDATE settlements SET credit_recorded_at=2200,
                     credit_repayment_txn_id=41, credit_withdrawal_txn_id=42",
                [],
            )
            .unwrap();
        }
        let bytes = file(&from, "all", None);
        // The export itself already clears it (credit off by
        // default in this snapshot); restore the stranded state
        // to prove the import side clears it too.
        let mut archive = read(&bytes);
        archive.settlements[0].credit_recorded_at = Some(2200);
        archive.settlements[0].credit_repayment_txn_id = Some(41);
        archive.settlements[0].credit_withdrawal_txn_id = Some(42);
        let dest = app();
        let report = import_data_with_credit(&dest.lock_db(), archive, true, true).unwrap();
        assert!(
            report
                .notes
                .iter()
                .any(|n| n.contains("recorded mark was cleared")),
            "clearing noted: {:?}",
            report.notes
        );
        let db = dest.lock_db();
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM settlements WHERE credit_recorded_at IS NOT NULL"
            ),
            0
        );
    }

    #[test]
    fn disabled_sections_are_not_validated() {
        // A file whose tournament/profile/season/sound sections
        // are corrupt still lands its players and cash on a
        // cash-only install; the skipped sections are named.
        let from = app();
        seed_cash_night(&from.lock_db());
        let bytes = file(&from, "all", None);
        let mut archive = read(&bytes);
        // Corrupt every disabled section.
        archive.profiles[0].name = String::new();
        archive.seasons.push(db::Season {
            id: 99,
            name: String::new(),
            starts_on: String::new(),
            ends_on: String::new(),
            best_n_results: -5,
            points_formula: Some(json!("not a formula ((")),
        });
        {
            let db = from.lock_db();
            db.execute(
                "INSERT INTO tournaments(name, created_at) VALUES ('X', 1)",
                [],
            )
            .unwrap();
        }
        let mut corrupt = db::list_tournaments(&from.lock_db())
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        corrupt.id = 77;
        corrupt.name = String::new();
        corrupt.status = "bogus".into();
        archive.tournaments.push(Event {
            tournament: corrupt,
            levels: Vec::new(),
            entries: Vec::new(),
            results: Vec::new(),
            bounty_events: Vec::new(),
            arrivals: Vec::new(),
        });
        archive.sounds.push(SoundExport {
            id: 5,
            name: "Broken".into(),
            content_type: "audio/mpeg".into(),
            data_base64: "!!!not base64!!!".into(),
            created_at: 1,
        });
        let dest = app();
        let modules = crate::modules::Modules {
            tournaments: false,
            seasons: false,
            casting: false,
            ..Default::default()
        };
        let report = import_data_options(&dest.lock_db(), archive, true, modules, false).unwrap();
        assert_eq!(report.cash_sessions.added, 1, "cash landed");
        assert_eq!(report.cash_entries.added, 4);
        assert!(
            report.skipped.iter().any(|s| s.contains("Tournaments")),
            "skipped sections named: {:?}",
            report.skipped
        );
        // The same file with tournaments enabled is refused.
        let dest2 = app();
        let mut archive2 = read(&bytes);
        archive2.profiles[0].name = String::new();
        assert!(import_data(&dest2.lock_db(), archive2, true).is_err());
    }

    #[test]
    fn crafted_cash_and_settlement_invariants_are_rejected() {
        let from = app();
        seed_cash_night(&from.lock_db());
        let bytes = file(&from, "all", None);
        let reject = |mutate: &dyn Fn(&mut Archive)| {
            let mut archive = read(&bytes);
            mutate(&mut archive);
            let dest = app();
            assert!(
                import_data(&dest.lock_db(), archive, true).is_err(),
                "crafted archive must be rejected"
            );
        };
        // Open session carrying closed_at / counted chips.
        reject(&|a| a.cash.as_mut().unwrap().sessions[0].closed_at = Some(3000));
        reject(&|a| a.cash.as_mut().unwrap().sessions[0].counted_chips_cents = Some(0));
        // Closed session with no closed_at.
        reject(&|a| a.cash.as_mut().unwrap().sessions[0].status = "closed".into());
        // Waitlist row carrying a seat number; duplicate waitlist
        // positions; left row with no left_at.
        reject(&|a| {
            let seat = &mut a.cash.as_mut().unwrap().seats[0];
            seat.status = "waitlist".into();
            seat.waitlist_pos = Some(1);
        });
        reject(&|a| {
            for seat in &mut a.cash.as_mut().unwrap().seats {
                seat.status = "waitlist".into();
                seat.seat_no = None;
                seat.waitlist_pos = Some(1);
            }
        });
        reject(&|a| {
            a.cash.as_mut().unwrap().seats[0].status = "left".into();
        });
        // Entry for a player who never held a chair.
        reject(&|a| {
            a.cash.as_mut().unwrap().entries[0].player_id = 3;
        });
        // Settlement normalization: minimised with a host but no
        // absorb; host_bank with absorb; host_bank transfer not
        // involving the host.
        reject(&|a| a.settlements[0].host_player_id = Some(3));
        reject(&|a| {
            a.settlements[0].mode = "host_bank".into();
            a.settlements[0].host_player_id = Some(3);
            a.settlements[0].absorb_residual = true;
            a.settlements[0].to_player_id = 3;
        });
        reject(&|a| {
            a.settlements[0].mode = "host_bank".into();
            a.settlements[0].host_player_id = Some(3);
        });
    }

    #[test]
    fn seat_conflict_is_skipped_not_matched() {
        // Local session (matched by identity) where Ann already
        // holds seat 1; the file seats Ben in seat 1 of the same
        // session. Ben's seat row conflicts and is reported
        // skipped, not matched.
        let dest = app();
        let (_ann, _ben, _session) = seed_cash_night(&dest.lock_db());
        let from = app();
        seed_cash_night(&from.lock_db());
        {
            let db = from.lock_db();
            // Ben in seat 1, Ann in seat 2, different join times
            // so neither row exact/identity-matches locally.
            db.execute_batch(
                "UPDATE cash_seats SET seat_no=9, joined_at=1110 WHERE player_id=1;
                 UPDATE cash_seats SET seat_no=1, joined_at=1120 WHERE player_id=2;
                 UPDATE cash_seats SET seat_no=2 WHERE player_id=1;",
            )
            .unwrap();
        }
        let bytes = file(&from, "all", None);
        let report = import_data(&dest.lock_db(), read(&bytes), true).unwrap();
        assert_eq!(report.cash_seats.added, 0);
        assert_eq!(report.cash_seats.skipped, 2, "both conflicts skipped");
        assert!(
            report.notes.iter().any(|n| n.contains("conflicted")),
            "conflict noted: {:?}",
            report.notes
        );
    }

    #[test]
    fn player_field_change_reimport_does_not_duplicate_or_double_credit() {
        // H1 (Dec 23 audit): export, add a payment handle locally,
        // then re-import the stale file. The player must match the
        // edited local record, not arrive as a duplicate carrying a
        // second copy of the deposit.
        let dest = app();
        let db = dest.lock_db();
        let deposit = credit_txn(1, "deposit", 5_000);
        import_data_with_credit(&db, credit_archive(vec![deposit]), true, true).unwrap();
        db.execute(
            "UPDATE players SET payment_method='interac', payment_handle='ann@example.com' \
             WHERE name='Ann'",
            [],
        )
        .unwrap();
        let deposit = credit_txn(1, "deposit", 5_000);
        let report =
            import_data_with_credit(&db, credit_archive(vec![deposit]), true, true).unwrap();
        assert_eq!(report.players.added, 0, "edited player not duplicated");
        assert_eq!(report.credit_transactions.added, 0, "deposit not doubled");
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM players WHERE name='Ann'"),
            1
        );
        let ann = db::list_players(&db, true)
            .unwrap()
            .into_iter()
            .find(|p| p.name == "Ann")
            .unwrap();
        assert_eq!(ann.payment_handle, "ann@example.com", "local details kept");
        assert_eq!(
            crate::credit::balance(&super::credit::load_txns(&db, ann.id).unwrap()),
            5_000
        );
    }

    #[test]
    fn player_rename_reimport_does_not_duplicate_or_double_credit() {
        // The portable identity survives even a rename: a player
        // renamed (and given a payment handle) after exporting
        // still matches on re-import of the stale file.
        let app = app();
        {
            let db = app.lock_db();
            // Created through the real insert path, so the row
            // carries its portable identity like a live roster.
            insert_player(&db, &json!({"name": "Ann", "nickname": "Ace"})).unwrap();
            db.execute_batch(
                "INSERT INTO credit_transactions(player_id, kind, amount_cents, note, \
                     created_at, recorded_at) VALUES (1, 'deposit', 5000, 'buy-in money', 1000, 1000);",
            )
            .unwrap();
        }
        let data = archive_snapshot(
            &app.lock_db(),
            Selection {
                scope: "all".into(),
                id: None,
            },
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
        )
        .unwrap()
        .into_archive();
        let bytes = serde_json::to_vec(&data).unwrap();
        {
            let db = app.lock_db();
            db.execute_batch(
                "UPDATE players SET name='Anne', payment_method='interac', \
                 payment_handle='anne@example.com' WHERE id=1;",
            )
            .unwrap();
        }
        let report = import_data_with_credit(&app.lock_db(), read(&bytes), true, true).unwrap();
        assert_eq!(report.players.added, 0, "renamed player not duplicated");
        assert_eq!(report.credit_transactions.added, 0, "deposit not doubled");
        let db = app.lock_db();
        assert_eq!(count(&db, "SELECT COUNT(*) FROM players"), 1);
        assert_eq!(
            crate::credit::balance(&super::credit::load_txns(&db, 1).unwrap()),
            5_000
        );
    }

    #[test]
    fn distinct_same_name_player_still_imports_as_separate_record() {
        // Two different people can share a name. A same-name player
        // with a different creation time and no ledger rows in
        // common is a separate record, not a match.
        let dest = app();
        let db = dest.lock_db();
        let deposit = credit_txn(1, "deposit", 5_000);
        import_data_with_credit(&db, credit_archive(vec![deposit]), true, true).unwrap();
        let mut other = credit_archive(vec![]);
        other.players.retain(|p| p.name == "Ann");
        other.players[0].id = 9;
        other.players[0].email = "other-ann@example.com".into();
        other.players[0].created_at += 86_400;
        let report = import_data_with_credit(&db, other, true, true).unwrap();
        assert_eq!(report.players.added, 1, "distinct Ann added");
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM players WHERE name='Ann'"),
            2
        );
    }

    #[test]
    fn same_name_player_carrying_duplicate_credit_is_refused() {
        // No identity left to match on (different details and
        // creation time), but the file's Ann carries a deposit
        // identical to the local Ann's: inserting her would
        // double that ledger entry, so the import is refused
        // with the way out named.
        let dest = app();
        let db = dest.lock_db();
        let deposit = credit_txn(1, "deposit", 5_000);
        import_data_with_credit(&db, credit_archive(vec![deposit]), true, true).unwrap();
        let mut stale = credit_archive(vec![credit_txn(1, "deposit", 5_000)]);
        stale.players.retain(|p| p.name == "Ann");
        stale.players[0].email = "ann@example.com".into();
        stale.players[0].created_at += 86_400;
        let Err(err) = import_data_with_credit(&db, stale, true, true) else {
            panic!("duplicate-credit import must be refused");
        };
        assert!(
            err.1.contains("duplicate host credit"),
            "refusal explains itself: {}",
            err.1
        );
        assert_eq!(
            count(&db, "SELECT COUNT(*) FROM players WHERE name='Ann'"),
            1
        );
        assert_eq!(count(&db, "SELECT COUNT(*) FROM credit_transactions"), 1);
    }

    #[test]
    fn imported_credit_pair_must_match_the_transfer() {
        // M2 (Dec 23 audit): a crafted archive pointing a
        // transfer's recorded pair at unrelated ledger rows must
        // be rejected, not arrive paid+recorded and stranded.
        // The transfer is Ben (2) paying Ann (1) 5000.
        let from = app();
        seed_cash_night(&from.lock_db());
        let bytes = file(&from, "all", None);
        let with_pair = |repayment: CreditTxnExport, withdrawal: CreditTxnExport| {
            let mut archive = read(&bytes);
            archive.settlements[0].paid_at = Some(2200);
            archive.settlements[0].credit_recorded_at = Some(2200);
            archive.settlements[0].credit_repayment_txn_id = Some(41);
            archive.settlements[0].credit_withdrawal_txn_id = Some(42);
            archive.credit = Some(CreditExport {
                settings: crate::credit::CreditSettings::default(),
                accounts: vec![],
                transactions: vec![repayment, withdrawal],
            });
            archive
        };
        let pair = |rep_kind: &str,
                    rep_player: i64,
                    rep_amount: i64,
                    wd_kind: &str,
                    wd_player: i64,
                    wd_amount: i64| {
            let mut repayment = credit_txn(41, rep_kind, rep_amount);
            repayment.player_id = rep_player;
            let mut withdrawal = credit_txn(42, wd_kind, wd_amount);
            withdrawal.player_id = wd_player;
            with_pair(repayment, withdrawal)
        };
        // Unrelated deposits, wrong amounts, wrong kinds and
        // swapped players are all crafted pairs.
        for archive in [
            pair("deposit", 2, 700, "deposit", 1, 900),
            pair("repayment", 2, 700, "withdrawal", 1, -900),
            pair("adjustment", 2, 5_000, "adjustment", 1, -5_000),
            pair("repayment", 1, 5_000, "withdrawal", 2, -5_000),
        ] {
            let dest = app();
            assert!(
                import_data_with_credit(&dest.lock_db(), archive, true, true).is_err(),
                "mismatched credit pair must be rejected"
            );
            let db = dest.lock_db();
            assert_eq!(count(&db, "SELECT COUNT(*) FROM settlements"), 0);
            assert_eq!(count(&db, "SELECT COUNT(*) FROM credit_transactions"), 0);
        }
        // A single reversal cannot release half the recording, even
        // when the destination is empty or receives just the ledger.
        let half = || {
            let mut data = pair("repayment", 2, 5000, "withdrawal", 1, -5000);
            let mut reversal = credit_txn(43, "adjustment", -5000);
            reversal.player_id = 2;
            reversal.reverses_id = Some(41);
            data.credit.as_mut().unwrap().transactions.push(reversal);
            data
        };
        let empty = app();
        for apply in [false, true] {
            assert!(import_data_with_credit(&empty.lock_db(), half(), apply, true).is_err());
        }
        assert_eq!(
            count(&empty.lock_db(), "SELECT COUNT(*) FROM credit_transactions"),
            0
        );
        // The pair record-credit actually writes imports cleanly
        // and keeps its recorded state.
        let dest = app();
        import_data_with_credit(
            &dest.lock_db(),
            pair("repayment", 2, 5_000, "withdrawal", 1, -5_000),
            true,
            true,
        )
        .unwrap();
        let db = dest.lock_db();
        let mut divergent = pair("repayment", 2, 5100, "withdrawal", 1, -5100);
        divergent.settlements[0].amount_cents = 5100;
        let err = import_data_with_credit(&db, divergent, true, true)
            .err()
            .unwrap();
        assert!(err.1.contains("separate credit postings"), "{}", err.1);
        assert_eq!(count(&db, "SELECT COUNT(*) FROM credit_transactions"), 2);
        let mut partial = half();
        partial.settlements.clear();
        partial.settlement_checklists.clear();
        partial.cash = None;
        assert!(import_data_with_credit(&db, partial, true, true).is_err());
        for apply in [false, true] {
            let mut second = pair("repayment", 2, 5000, "withdrawal", 1, -5000);
            for txn in &mut second.credit.as_mut().unwrap().transactions {
                txn.created_at += 60;
                txn.recorded_at += 60;
            }
            let error = import_data_with_credit(&db, second, apply, true)
                .err()
                .unwrap();
            assert!(error.1.contains("independently"), "{}", error.1);
            assert_eq!(count(&db, "SELECT COUNT(*) FROM credit_transactions"), 2);
        }
        let replay = import_data_with_credit(
            &db,
            pair("repayment", 2, 5000, "withdrawal", 1, -5000),
            true,
            true,
        )
        .unwrap();
        assert_eq!(replay.credit_transactions.added, 0);
        assert_eq!(
            count(
                &db,
                "SELECT COUNT(*) FROM settlements \
                 WHERE credit_recorded_at IS NOT NULL \
                   AND credit_repayment_txn_id IS NOT NULL \
                   AND credit_withdrawal_txn_id IS NOT NULL"
            ),
            1
        );
    }

    #[test]
    fn closed_session_import_has_no_seated_players() {
        // Legacy archives carry seated/waitlisted rows in a
        // closed session. Import ends those stints at the close,
        // as a live close does, instead of keeping players
        // seated in a closed session.
        let from = app();
        seed_cash_night(&from.lock_db());
        let bytes = file(&from, "all", None);
        for waitlist in [false, true] {
            let mut archive = read(&bytes);
            let cash = archive.cash.as_mut().unwrap();
            cash.sessions[0].status = "closed".into();
            cash.sessions[0].closed_at = Some(3000);
            cash.sessions[0].counted_chips_cents = Some(0);
            cash.sessions[0].close_discrepancy_cents = Some(0);
            if waitlist {
                cash.seats[0].status = "waitlist".into();
                cash.seats[0].seat_no = None;
                cash.seats[0].waitlist_pos = Some(1);
                cash.seats[1].status = "left".into();
                cash.seats[1].left_at = Some(3000);
                // A waitlisted player has no ledger entries.
                cash.entries.retain(|entry| entry.player_id != 1);
            }
            let dest = app();
            import_data(&dest.lock_db(), archive, true).unwrap();
            let db = dest.lock_db();
            assert_eq!(
                count(
                    &db,
                    "SELECT COUNT(*) FROM cash_seats WHERE status != 'left'"
                ),
                0,
                "no active seats in the imported closed session"
            );
            assert_eq!(
                count(
                    &db,
                    "SELECT COUNT(*) FROM cash_seats \
                     WHERE left_at = 3000 AND waitlist_pos IS NULL"
                ),
                2,
                "stints ended at the close"
            );
            assert_eq!(
                count(&db, "SELECT COUNT(*) FROM cash_entries"),
                if waitlist { 2 } else { 4 }
            );
        }
    }
}
