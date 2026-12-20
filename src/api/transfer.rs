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
    #[serde(default)]
    cash_buyins_paid: i64,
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
// surrendered_bounty_cents is Option so files exported before the
// surrender disposition option (field absent) can be told apart from
// a recorded zero and backfilled on restore.
records!(Entry, entries, player_id:i64, kind:String, amount_cents:i64, chips:i64,
    surrendered_bounty_cents:Option<i64>, created_at:i64);
records!(Finish, results, player_id:i64, alive:bool, finish_position:Option<i64>,
    payout_cents:i64, bounty_cents:i64, points:f64, eliminated_by_player_id:Option<i64>,
    busted_at:Option<i64>, seat:i64, head_cents:i64, bust_order:i64,
    chip_count:i64, deal_payout_cents:i64 = "minus_one");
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
    Ok(archive_snapshot(conn, selection, false)?.into_archive())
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
    credit_enabled: bool,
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
    let mut players = HashSet::new();
    let mut profiles = HashSet::new();
    let mut seasons = HashSet::new();
    if matches!(scope, "all" | "tournaments" | "season") {
        for tournament in db::list_tournaments(conn).map_err(internal)? {
            let tid = tournament.id;
            if (scope == "season" && tournament.season_id != id)
                || (scope == "tournaments" && !selected(tid))
            {
                continue;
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
    if matches!(scope, "all" | "profiles") || !profiles.is_empty() {
        data.profiles = db::list_profiles(conn)
            .map_err(internal)?
            .into_iter()
            .filter(|p| {
                profiles.contains(&p.id) || (matches!(scope, "all" | "profiles") && selected(p.id))
            })
            .collect();
    }
    if matches!(scope, "all" | "seasons" | "season") || !seasons.is_empty() {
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
    let sounds = if scope == "all" || !referenced.is_empty() {
        super::sounds::list_sounds(conn)
            .map_err(internal)?
            .into_iter()
            .filter(|s| scope == "all" || referenced.contains(&s.id))
            .collect()
    } else {
        Vec::new()
    };
    if credit_enabled && matches!(scope, "all" | "players") {
        let exported_players: HashSet<i64> = data.players.iter().map(|p| p.id).collect();
        let exported_tournaments: HashSet<i64> =
            data.tournaments.iter().map(|e| e.tournament.id).collect();
        let mut accounts = Vec::new();
        let mut transactions = Vec::new();
        for player in &data.players {
            let account = super::credit::load_account(conn, player.id)?;
            // Only export an account row when it carries settings;
            // a default account is recreated implicitly on import.
            if account.credit_limit_cents.is_some() || account.cash_buyins_paid != 0 {
                accounts.push(CreditAccountExport {
                    player_id: player.id,
                    credit_limit_cents: account.credit_limit_cents,
                    cash_buyins_paid: account.cash_buyins_paid,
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
        let _ = exported_players;
        data.credit = Some(CreditExport {
            settings: super::credit::load_settings(conn)?,
            accounts,
            transactions,
        });
    }
    Ok(Snapshot { data, logo, sounds })
}

/// A second connection to the same database file, for bulk
/// import/export work that must not hold the global DB mutex.
/// WAL lets readers on the main connection proceed during an import
/// write transaction; busy_timeout makes writers queue briefly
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
    let credit_enabled = state.credit_enabled;
    let data = tokio::task::spawn_blocking(move || -> Result<Archive, ApiError> {
        let snapshot = match &job_state.db_path {
            Some(path) => {
                let conn = second_connection(path)?;
                conn.execute_batch("BEGIN")
                    .map_err(|e| internal(e.into()))?;
                let snapshot = archive_snapshot(&conn, selection, credit_enabled);
                let _ = conn.execute_batch("ROLLBACK");
                snapshot?
            }
            None => archive_snapshot(&job_state.lock_db(), selection, credit_enabled)?,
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

impl Event {
    fn restore(
        &mut self,
        conn: &Connection,
        exported: i64,
        players: &IdMap,
        profiles: &IdMap,
        seasons: &IdMap,
    ) -> Result<i64, ApiError> {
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
        Ok(tid)
    }
}

#[derive(Default, Serialize)]
struct Report {
    players: Counts,
    profiles: Counts,
    seasons: Counts,
    tournaments: Counts,
    sounds: Counts,
    credit_transactions: Counts,
    paused: usize,
    entries: usize,
    results: usize,
    bounties: usize,
    arrivals: usize,
    /// The file carries a club logo that will replace the current one.
    branding: bool,
    /// Tournaments already present with identical content; skipped.
    skipped: Vec<String>,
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
fn validate_archive(data: &Archive, credit_enabled: bool) -> Result<Validated, ApiError> {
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
    {
        return Err(bad("The file contains no records"));
    }
    if !limits::timestamp_ok(data.exported_at)
        || data.players.len() > limits::MAX_IMPORT_PLAYERS
        || data.profiles.len() > limits::MAX_IMPORT_PROFILES
        || data.seasons.len() > limits::MAX_IMPORT_SEASONS
        || data.tournaments.len() > limits::MAX_IMPORT_TOURNAMENTS
        || data.sounds.len() > limits::MAX_SOUNDS
    {
        return Err(bad("The file contains too many records"));
    }
    let mut player_ids = HashSet::new();
    for p in &data.players {
        if p.id <= 0
            || !player_ids.insert(p.id)
            || p.name.trim().is_empty()
            || !limits::timestamp_ok(p.created_at)
        {
            return Err(bad("Invalid or duplicate player in file"));
        }
        check_len(&p.name, limits::MAX_NAME_CHARS, "Player name")?;
        check_len(&p.nickname, limits::MAX_NAME_CHARS, "Player nickname")?;
        check_len(&p.email, limits::MAX_EMAIL_CHARS, "Player email")?;
        check_len(&p.notes, limits::MAX_NOTES_CHARS, "Player notes")?;
    }
    let mut profile_ids = HashSet::new();
    for p in &data.profiles {
        if p.id <= 0 || !profile_ids.insert(p.id) {
            return Err(bad("Invalid or duplicate profile in file"));
        }
        check_len(&p.name, limits::MAX_NAME_CHARS, "Profile name")?;
        check_len(&p.notes, limits::MAX_NOTES_CHARS, "Profile notes")?;
        // Same settings/levels validation as the live profile API.
        tournament_structure(&json!(p), Settings::default(), Vec::new())?;
    }
    let mut season_ids = HashSet::new();
    for season in &data.seasons {
        if season.id <= 0
            || !season_ids.insert(season.id)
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
    let mut tournament_ids = HashSet::new();
    for event in &data.tournaments {
        validate_event(event, &player_ids, &profile_ids, &season_ids)?;
        if event.tournament.id <= 0 || !tournament_ids.insert(event.tournament.id) {
            return Err(bad("Duplicate or invalid tournament ID"));
        }
    }
    // Credit data in the file is only validated (and later
    // applied) when the optional module is enabled; while
    // disabled it is skipped wholesale, so a file from a
    // credit-enabled install still imports cleanly here.
    if credit_enabled {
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
                    || !(0..=100_000).contains(&account.cash_buyins_paid)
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
                        || target.player_id != txn.player_id
                        || !reversal_targets.insert(target_id)
                        || txn.amount_cents.checked_neg() != Some(target.amount_cents)
                    {
                        return Err(bad("Invalid credit transaction reversal in file"));
                    }
                }
            }
            for txn in &credit.transactions {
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
                    || txn
                        .tournament_id
                        .is_some_and(|id| !tournament_ids.contains(&id))
                {
                    return Err(bad("Invalid credit transaction in file"));
                }
                check_len(&txn.note, limits::MAX_NOTES_CHARS, "Credit note")?;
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
    // Sounds: same caps and sniffing as a direct upload, plus every
    // event assignment in the file must reference a sound in the
    // file (exports always include the referenced ones), so an
    // assignment can never silently land on an unrelated local sound.
    let mut sound_ids = HashSet::new();
    let mut sounds = Vec::new();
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
    Ok(Validated { branding, sounds })
}

fn validate_event(
    event: &Event,
    player_ids: &HashSet<i64>,
    profile_ids: &HashSet<i64>,
    season_ids: &HashSet<i64>,
) -> Result<(), ApiError> {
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
        || t.season_id.is_some_and(|id| !season_ids.contains(&id))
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
            || !(0..=limits::MAX_AMOUNT_CENTS).contains(&r.payout_cents)
            || !(0..=limits::MAX_AMOUNT_CENTS).contains(&r.bounty_cents)
            || !(0..=limits::MAX_AMOUNT_CENTS).contains(&r.head_cents)
            || !(0..=limits::MAX_CHIPS).contains(&r.chip_count)
            || !(r.deal_payout_cents == -1
                || (0..=limits::MAX_AMOUNT_CENTS).contains(&r.deal_payout_cents))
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
/// total conservation (payouts + bounties = collected − promo,
/// less any removed surrendered heads) instead of per-pool
/// equality. Money still cannot be invented; only the split
/// between the two pools is taken on trust for those old files.
fn reconcile_event(event: &Event, settings: &Settings) -> Result<(), ApiError> {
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
    let (prize_pool, bounty_pool, promo_pool) = money::pools(
        total_amount.min(i64::MAX as i128) as i64,
        entries_count,
        settings.bounty_cents,
        settings.promo_cents,
        surrendered.min(i64::MAX as i128) as i64,
        settings.options.surrender_bounty,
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
        return Ok(());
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
    if legacy_surrender {
        // Total conservation only (see the legacy note above).
        let distributable = total_amount - promo_pool as i128;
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
            return Err(bad_money("bounties do not add up to the bounty pool"));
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
    Ok(())
}

#[cfg(test)]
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
    import_data_options(conn, data, apply, credit_enabled, false)
}

#[cfg(test)]
fn import_data_options(
    conn: &Connection,
    data: Archive,
    apply: bool,
    credit_enabled: bool,
    changed_as_copy: bool,
) -> Result<Report, ApiError> {
    let validated = validate_archive(&data, credit_enabled)?;
    import_validated(
        conn,
        data,
        apply,
        validated,
        credit_enabled,
        changed_as_copy,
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
    // Legacy surrender backfill, matching Event::restore.
    if let Some(entries) = value["entries"].as_array_mut() {
        for (row, entry) in entries.iter_mut().zip(&event.entries) {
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

/// Merge/insert an already-validated archive in one transaction
/// (preview runs the same merge against a scratch copy; see
/// `preview_scratch`).
fn import_validated(
    conn: &Connection,
    mut data: Archive,
    apply: bool,
    validated: Validated,
    credit_enabled: bool,
    changed_as_copy: bool,
    cancelled: &std::sync::atomic::AtomicBool,
) -> Result<Report, ApiError> {
    let Validated { branding, sounds } = validated;
    let tx = conn.unchecked_transaction()?;
    let mut report = Report {
        branding: branding.is_some(),
        ..Report::default()
    };
    // Sounds first: profile/tournament assignments are remapped to
    // local IDs before those records merge (content matching and
    // the save-path existence check both see local IDs).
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
    let players = merge(
        &data.players,
        db::list_players(&tx, true).map_err(internal)?,
        &mut report.players,
        |p| {
            if p.name.trim().is_empty() {
                return Err(bad("Player name is required"));
            }
            tx.execute("INSERT INTO players (name,nickname,email,notes,active,created_at) VALUES (?1,?2,?3,?4,?5,?6)",
            params![p.name,p.nickname,p.email,p.notes,p.active,p.created_at])?;
            Ok(tx.last_insert_rowid())
        },
    )?;
    let profiles = merge(
        &data.profiles,
        db::list_profiles(&tx).map_err(internal)?,
        &mut report.profiles,
        |p| save_profile(&tx, None, &json!(p)),
    )?;
    let seasons = merge(
        &data.seasons,
        db::list_seasons(&tx).map_err(internal)?,
        &mut report.seasons,
        |s| write_season(&tx, None, &json!(s)),
    )?;
    // Tournament identity is (name, scheduled_at, created_at), but
    // identity alone no longer decides the merge (M5): a tournament
    // that matches by identity *and* content is skipped as already
    // imported, while same identity with different content is a
    // conflict — reported by name and only imported as a separate
    // copy when the caller explicitly asks (`changed_as_copy`).
    // Previously the changed version was silently dropped and any
    // credit transactions in the file attached to the local
    // tournament. Each local candidate is consumed once, so
    // duplicate tournaments in one file round-trip; identical
    // matches are resolved for the whole file before conflicts, so
    // archive order cannot steal a candidate from an identical
    // tournament later in the file.
    let identity = |t: &db::Tournament| (t.name.clone(), t.scheduled_at.clone(), t.created_at);
    let mut existing: HashMap<_, Vec<i64>> = HashMap::new();
    for t in db::list_tournaments(&tx).map_err(internal)? {
        existing.entry(identity(&t)).or_default().push(t.id);
    }
    #[derive(Clone, Copy)]
    enum Decision {
        Matched(i64),
        Conflict,
        Add,
    }
    let mut decisions: Vec<Option<Decision>> = vec![None; data.tournaments.len()];
    let mut seen = HashSet::new();
    for event in &data.tournaments {
        if event.tournament.id <= 0 || !seen.insert(event.tournament.id) {
            return Err(bad("Duplicate or invalid tournament ID"));
        }
    }
    let mut local_canonical: HashMap<i64, String> = HashMap::new();
    for (index, event) in data.tournaments.iter().enumerate() {
        let candidates = existing
            .get(&identity(&event.tournament))
            .cloned()
            .unwrap_or_default();
        if candidates.is_empty() {
            continue;
        }
        let incoming = canonical_event(event, &players, &profiles, &seasons, data.exported_at)?;
        for candidate in candidates {
            if let std::collections::hash_map::Entry::Vacant(slot) =
                local_canonical.entry(candidate)
            {
                slot.insert(canonical_local_event(&tx, candidate, data.exported_at)?);
            }
            if local_canonical[&candidate] == incoming {
                decisions[index] = Some(Decision::Matched(candidate));
                if let Some(remaining) = existing.get_mut(&identity(&event.tournament)) {
                    remaining.retain(|id| *id != candidate);
                }
                break;
            }
        }
    }
    for (index, event) in data.tournaments.iter().enumerate() {
        if decisions[index].is_none() {
            let remaining = existing.entry(identity(&event.tournament)).or_default();
            decisions[index] = Some(if remaining.is_empty() {
                Decision::Add
            } else {
                {
                    remaining.remove(0);
                    Decision::Conflict
                }
            });
        }
    }
    let mut tournament_ids: IdMap = HashMap::new();
    for (event, decision) in data.tournaments.iter_mut().zip(decisions) {
        let t = &event.tournament;
        match decision.expect("every tournament decided above") {
            Decision::Matched(local_id) => {
                tournament_ids.insert(t.id, local_id);
                report.tournaments.matched += 1;
                report.skipped.push(t.name.clone());
            }
            Decision::Conflict if !changed_as_copy => {
                // Not imported, and deliberately absent from
                // tournament_ids so credit transactions referencing
                // it are not attached to the different local
                // tournament (they import unlinked instead).
                report.conflicts.push(t.name.clone());
            }
            Decision::Conflict | Decision::Add => {
                if matches!(decision, Some(Decision::Conflict)) {
                    report.conflicts.push(t.name.clone());
                }
                report.tournaments.added += 1;
                report.paused += usize::from(t.status == "running");
                report.entries += event.entries.len();
                report.results += event.results.len();
                report.bounties += event.bounty_events.len();
                report.arrivals += event.arrivals.len();
                let tid = event.restore(&tx, data.exported_at, &players, &profiles, &seasons)?;
                tournament_ids.insert(event.tournament.id, tid);
                report.added_tournament_ids.push(tid);
            }
        }
    }
    if data.credit.is_some() && !credit_enabled {
        // Optional module off: skip the ledger wholesale (nothing
        // partially applied) and say so in the report. Re-import
        // the same file with --credit to bring it in.
        report.skipped.push(
            "Host credit ledger (credit module disabled; restart with --credit              or CREDIT_ENABLED=1 and import again to include it)"
                .to_owned(),
        );
    }
    if credit_enabled {
        if let Some(credit) = &data.credit {
            super::credit::save_settings(&tx, &credit.settings)?;
            for account in &credit.accounts {
                let player_id = mapped(&players, account.player_id)?;
                tx.execute(
                    "INSERT INTO credit_accounts(player_id, credit_limit_cents, cash_buyins_paid)
                 VALUES (?1,?2,?3)
                 ON CONFLICT(player_id) DO UPDATE SET
                   credit_limit_cents=excluded.credit_limit_cents,
                   cash_buyins_paid=excluded.cash_buyins_paid",
                    params![
                        player_id,
                        account.credit_limit_cents,
                        account.cash_buyins_paid
                    ],
                )?;
            }
            // Dedupe by content, consuming each local match once, so
            // re-importing the same file never doubles the ledger.
            let mut local_keys: HashMap<String, Vec<i64>> = HashMap::new();
            {
                let mut stmt = tx.prepare(
                    "SELECT id, player_id, kind, amount_cents, note, created_at
                 FROM credit_transactions ORDER BY id",
                )?;
                let rows = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, i64>(5)?,
                    ))
                })?;
                for row in rows {
                    let (id, pid, kind, amount, note, created) = row?;
                    local_keys
                        .entry(format!("{pid}|{kind}|{amount}|{created}|{note}"))
                        .or_default()
                        .push(id);
                }
            }
            let mut txn_ids: IdMap = HashMap::new();
            let mut ordered: Vec<&CreditTxnExport> = credit.transactions.iter().collect();
            ordered.sort_by_key(|t| t.id);
            // Pass 1: insert/match every transaction with no
            // reversal link. A void may precede its target in ID
            // order; resolving links inline silently dropped those,
            // and the target could then be voided a second time.
            for txn in &ordered {
                let player_id = mapped(&players, txn.player_id)?;
                let key = format!(
                    "{}|{}|{}|{}|{}",
                    player_id, txn.kind, txn.amount_cents, txn.created_at, txn.note
                );
                if let Some(local_id) = local_keys
                    .get_mut(&key)
                    .filter(|ids| !ids.is_empty())
                    .map(|ids| ids.remove(0))
                {
                    txn_ids.insert(txn.id, local_id);
                    report.credit_transactions.matched += 1;
                    continue;
                }
                let id = super::credit::insert_txn(
                    &tx,
                    player_id,
                    &crate::credit::CreditTxn {
                        id: 0,
                        kind: txn.kind.clone(),
                        amount_cents: txn.amount_cents,
                        note: txn.note.clone(),
                        // A conflicted tournament that was not
                        // imported as a copy has no local ID: the
                        // transaction imports unlinked rather than
                        // attaching to the different local tournament
                        // that shares its identity (M5).
                        tournament_id: txn
                            .tournament_id
                            .and_then(|id| tournament_ids.get(&id).copied()),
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
            // Pass 2: patch reversal links now that every target
            // has a local ID. Refuse (rolling the whole import
            // back) if the link would double-void: the row already
            // reverses something else, or another local row already
            // reverses the target.
            for txn in &ordered {
                let Some(target_file_id) = txn.reverses_id else {
                    continue;
                };
                let local_id = mapped(&txn_ids, txn.id)?;
                let target_local_id = mapped(&txn_ids, target_file_id)?;
                let existing: Option<Option<i64>> = match tx.query_row(
                    "SELECT reverses_id FROM credit_transactions WHERE id=?1",
                    params![local_id],
                    |r| r.get(0),
                ) {
                    Ok(value) => Some(value),
                    Err(rusqlite::Error::QueryReturnedNoRows) => None,
                    Err(err) => return Err(err.into()),
                };
                match existing {
                    Some(Some(current)) if current == target_local_id => continue,
                    Some(Some(_)) => {
                        return Err(bad("Credit transaction in file reverses a different \
                             transaction than the matching local entry"));
                    }
                    Some(None) => {}
                    None => return Err(bad("Invalid credit transaction in file")),
                }
                let other_reversals: i64 = tx.query_row(
                    "SELECT count(*) FROM credit_transactions \
                     WHERE reverses_id=?1 AND id<>?2",
                    params![target_local_id, local_id],
                    |r| r.get(0),
                )?;
                if other_reversals > 0 {
                    return Err(bad("Credit transaction in file would void an entry \
                         that is already voided"));
                }
                tx.execute(
                    "UPDATE credit_transactions SET reverses_id=?1 WHERE id=?2",
                    params![target_local_id, local_id],
                )?;
            }
        }
    }
    if let Some((bytes, content_type)) = &branding {
        super::branding::set_logo(&tx, bytes, content_type).map_err(internal)?;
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

#[derive(Deserialize)]
pub struct ImportMode {
    #[serde(default)]
    apply: bool,
    /// Import tournaments whose identity matches a local tournament
    /// but whose content differs as separate copies, instead of
    /// skipping them as conflicts (see Report::conflicts).
    #[serde(default)]
    changed_as_copy: bool,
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
        .is_some_and(|v| v.split(';').next() == Some("application/json"))
    {
        return Err(bad("Upload a JSON file"));
    }
    // Parse + validate + merge on the blocking pool, never holding
    // the global DB mutex for the merge itself:
    // - preview merges into a scratch VACUUM INTO snapshot, so the
    //   real database only sees a reader and clock writes are never
    //   blocked behind a supposedly read-only preview (M3);
    // - apply merges in one write transaction on a second
    //   connection (atomicity for money/credit beats availability
    //   for a deliberate admin action; concurrent writers queue on
    //   busy_timeout and then get a retryable 409, see internal()).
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
    let apply = mode.apply;
    let changed_as_copy = mode.changed_as_copy;
    let credit_enabled = state.credit_enabled;
    let report = tokio::task::spawn_blocking(move || -> Result<Report, ApiError> {
        let data: Archive = serde_json::from_slice(&body)
            .map_err(|e| bad(format!("Invalid Poker Clock file: {e}")))?;
        let validated = validate_archive(&data, credit_enabled)?;
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(conflict(
                "import was cancelled before it was applied; nothing was imported",
            ));
        }
        match (&job_state.db_path, apply) {
            (Some(path), true) => {
                let conn = second_connection(path)?;
                import_validated(
                    &conn,
                    data,
                    apply,
                    validated,
                    credit_enabled,
                    changed_as_copy,
                    &cancelled,
                )
            }
            (Some(path), false) => {
                let source = second_connection(path)?;
                let dir = std::path::Path::new(path)
                    .parent()
                    .filter(|parent| !parent.as_os_str().is_empty())
                    .map(|parent| parent.to_path_buf())
                    .unwrap_or_else(|| std::path::PathBuf::from("."));
                let (conn, _scratch) = preview_scratch(&source, &dir)?;
                drop(source);
                import_validated(
                    &conn,
                    data,
                    apply,
                    validated,
                    credit_enabled,
                    changed_as_copy,
                    &cancelled,
                )
            }
            (None, _) => {
                // Ephemeral/in-memory: snapshot under the mutex,
                // merge on the scratch copy without it. Apply also
                // goes through the scratch copy first as a dry run
                // would change semantics (the real merge must land
                // in the in-memory database), so apply merges under
                // the mutex as before — there is no second
                // connection to an in-memory database.
                if apply {
                    import_validated(
                        &job_state.lock_db(),
                        data,
                        apply,
                        validated,
                        credit_enabled,
                        changed_as_copy,
                        &cancelled,
                    )
                } else {
                    let (conn, _scratch) = {
                        let source = job_state.lock_db();
                        preview_scratch(&source, &std::env::temp_dir())?
                    };
                    import_validated(
                        &conn,
                        data,
                        apply,
                        validated,
                        credit_enabled,
                        changed_as_copy,
                        &cancelled,
                    )
                }
            }
        }
    })
    .await
    .map_err(|e| internal(e.into()))??;
    cancel_guard.done = true;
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
                    changed_as_copy: false,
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
                    active: true,
                    created_at: 1_700_000_000,
                },
                db::Player {
                    id: 8,
                    name: "Ben".into(),
                    nickname: String::new(),
                    email: String::new(),
                    notes: String::new(),
                    active: true,
                    created_at: 1_700_000_000,
                },
            ],
            seasons: vec![],
            profiles: vec![],
            tournaments: vec![],
            branding: None,
            sounds: vec![],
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
        let copied =
            import_data_options(&dest.lock_db(), read(&changed_bytes), true, true, true).unwrap();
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
        import_data_options(&dest2.lock_db(), read(&changed_bytes), true, true, true).unwrap();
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
}
