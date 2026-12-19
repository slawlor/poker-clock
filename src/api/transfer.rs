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
records!(Entry, entries, player_id:i64, kind:String, amount_cents:i64, chips:i64, created_at:i64);
records!(Finish, results, player_id:i64, alive:bool, finish_position:Option<i64>,
    payout_cents:i64, bounty_cents:i64, points:f64, eliminated_by_player_id:Option<i64>,
    busted_at:Option<i64>, seat:usize, head_cents:i64, bust_order:i64,
    chip_count:i64, deal_payout_cents:i64 = "minus_one");
records!(Bounty, bounty_events, hunter_player_id:i64, victim_player_id:i64,
    amount_cents:i64, carried_cents:i64, created_at:i64);
records!(Arrival, arrivals, player_id:i64, waiting:bool);

#[derive(Deserialize)]
pub struct Selection {
    scope: String,
    id: Option<i64>,
}

fn archive(conn: &Connection, selection: Selection) -> Result<Archive, ApiError> {
    let mut data = Archive {
        format: FORMAT.into(),
        version: VERSION,
        exported_at: db::now_secs(),
        players: vec![],
        profiles: vec![],
        seasons: vec![],
        tournaments: vec![],
        branding: None,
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
    if scope == "all" {
        if let Some((bytes, content_type, _)) = super::branding::get_logo(conn).map_err(internal)? {
            data.branding = Some(BrandingExport {
                content_type,
                data_base64: super::branding::base64_encode(&bytes),
            });
        }
    }
    if id.is_some()
        && data.players.is_empty()
        && data.profiles.is_empty()
        && data.seasons.is_empty()
        && data.tournaments.is_empty()
    {
        return Err(not_found("Export selection no longer exists"));
    }
    Ok(data)
}

pub async fn export(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(selection): Query<Selection>,
) -> Result<Response, ApiError> {
    require_admin(&state, &headers)?;
    let scope = selection.scope.clone();
    let data = archive(&state.db.lock().unwrap(), selection)?;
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
        let fields = value.as_object_mut().unwrap();
        let id = fields.remove("id").unwrap().as_i64().unwrap();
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
    ) -> Result<(), ApiError> {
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
            t.status = "paused".into();
            t.paused_remaining_secs = Some(end.saturating_sub(exported).max(0));
        }
        if t.status == "paused" && !matches!(t.paused_remaining_secs, Some(0..=2147483647)) {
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
                        || row.seat > alive.div_ceil(size) * size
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
                        *pool.keys().next().unwrap()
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
        Ok(())
    }
}

#[derive(Default, Serialize)]
struct Report {
    players: Counts,
    profiles: Counts,
    seasons: Counts,
    tournaments: Counts,
    paused: usize,
    entries: usize,
    results: usize,
    bounties: usize,
    arrivals: usize,
    skipped: Vec<String>,
}

fn import_data(conn: &Connection, mut data: Archive, apply: bool) -> Result<Report, ApiError> {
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
    {
        return Err(bad("The file contains no records"));
    }
    let tx = conn.unchecked_transaction()?;
    let mut report = Report::default();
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
    let identity = |t: &db::Tournament| (t.name.clone(), t.scheduled_at.clone(), t.created_at);
    let mut existing = HashMap::new();
    for t in db::list_tournaments(&tx).map_err(internal)? {
        *existing.entry(identity(&t)).or_insert(0usize) += 1;
    }
    let mut seen = HashSet::new();
    for event in &mut data.tournaments {
        let t = &event.tournament;
        if t.id <= 0 || !seen.insert(t.id) {
            return Err(bad("Duplicate or invalid tournament ID"));
        }
        let count = existing.entry(identity(t)).or_default();
        if *count > 0 {
            *count -= 1;
            report.tournaments.matched += 1;
            report.skipped.push(t.name.clone());
            continue;
        }
        report.tournaments.added += 1;
        report.paused += usize::from(t.status == "running");
        report.entries += event.entries.len();
        report.results += event.results.len();
        report.bounties += event.bounty_events.len();
        report.arrivals += event.arrivals.len();
        event.restore(&tx, data.exported_at, &players, &profiles, &seasons)?;
    }
    if let Some(branding) = &data.branding {
        let bytes = super::branding::base64_decode(&branding.data_base64)
            .ok_or_else(|| bad("Logo in file is not valid base64"))?;
        if bytes.len() > super::branding::MAX_LOGO_BYTES {
            return Err(bad("Logo in file is larger than 2 MiB"));
        }
        // Trust the content, not the file's claimed type.
        let content_type = super::branding::sniff_image(&bytes)
            .ok_or_else(|| bad("Logo in file is not a PNG, JPEG, WebP or SVG image"))?;
        super::branding::set_logo(&tx, &bytes, content_type).map_err(internal)?;
    }
    if apply {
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
}

pub async fn import(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(mode): Query<ImportMode>,
    body: axum::body::Bytes,
) -> ApiResult {
    require_admin(&state, &headers)?;
    if !headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(';').next() == Some("application/json"))
    {
        return Err(bad("Upload a JSON file"));
    }
    let data: Archive =
        serde_json::from_slice(&body).map_err(|e| bad(format!("Invalid Poker Clock file: {e}")))?;
    let report = import_data(&state.db.lock().unwrap(), data, mode.apply)?;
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
            &app.db.lock().unwrap(),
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
            HeaderMap::new(),
            Json(json!({"profile_id":1,"bounty_cents":2000,"options":{"mystery":true}})),
        )
        .await
        .unwrap();
        for name in ["A", "B"] {
            let _ = register_player(
                State(from.clone()),
                HeaderMap::new(),
                Path(1),
                Json(json!({"name":name})),
            )
            .await
            .unwrap();
        }
        let Json(before) = bust_player(
            State(from.clone()),
            HeaderMap::new(),
            Path(1),
            Json(json!({"player_id":2,"eliminated_by_player_id":1})),
        )
        .await
        .unwrap();
        let bytes = file(&from, "tournaments", Some(1));
        {
            let db = dest.db.lock().unwrap();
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
        let _ = finalize(State(dest.clone()), HeaderMap::new(), Path(1))
            .await
            .unwrap();
        let finished = file(&dest, "tournaments", Some(1));
        import_data(&app().db.lock().unwrap(), read(&finished), true).unwrap();
    }

    #[tokio::test]
    async fn season_round_trip_preserves_history_despite_colliding_ids() {
        let from = app();
        let dest = app();
        {
            let db = from.db.lock().unwrap();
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
        let _=create_tournament(State(from.clone()),HeaderMap::new(),Json(json!({"profile_id":1,"season_id":1,
            "name":"Final","bounty_cents":2000,"options":{"progressive":true,"brand":"Club","seats_per_table":3}}))).await.unwrap();
        for name in ["Bob", "Alice"] {
            let _ = register_player(
                State(from.clone()),
                HeaderMap::new(),
                Path(1),
                Json(json!({"name":name})),
            )
            .await
            .unwrap();
        }
        let _ = desk_action(
            State(from.clone()),
            HeaderMap::new(),
            Path(1),
            Json(json!({"action":"wait","name":"Eve"})),
        )
        .await
        .unwrap();
        let _ = bust_player(
            State(from.clone()),
            HeaderMap::new(),
            Path(1),
            Json(json!({"player_id":2,"eliminated_by_player_id":3})),
        )
        .await
        .unwrap();
        let _ = finalize(State(from.clone()), HeaderMap::new(), Path(1))
            .await
            .unwrap();
        from.db
            .lock()
            .unwrap()
            .execute(
                "UPDATE players SET active=0,notes='test',email='bob@example.com' WHERE name='Bob'",
                [],
            )
            .unwrap();
        let bytes = file(&from, "season", Some(1));
        assert_eq!(read(&bytes).players.len(), 3);
        let db = dest.db.lock().unwrap();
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
        let _ = create_tournament(
            State(source.clone()),
            HeaderMap::new(),
            Json(json!({"profile_id":1})),
        )
        .await
        .unwrap();
        let _ = register_player(
            State(source.clone()),
            HeaderMap::new(),
            Path(1),
            Json(json!({"name":"Rae"})),
        )
        .await
        .unwrap();
        let _ = clock_control(
            State(source.clone()),
            HeaderMap::new(),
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
    async fn admin_only_and_version_checked() {
        let mut app = app();
        let bytes = file(&app, "profiles", Some(1));
        assert_eq!(read(&bytes).profiles.len(), 1);
        let mut bad_file = read(&bytes);
        bad_file.version = 99;
        assert!(import_data(&app.db.lock().unwrap(), bad_file, true).is_err());
        app.admin_pin = Some("123".into());
        let result = export(
            State(app.clone()),
            HeaderMap::new(),
            Query(Selection {
                scope: "all".into(),
                id: None,
            }),
        )
        .await;
        assert_eq!(result.unwrap_err().0, StatusCode::UNAUTHORIZED);
        let result = import(
            State(app),
            HeaderMap::new(),
            Query(ImportMode { apply: true }),
            bytes.into(),
        )
        .await;
        assert_eq!(result.unwrap_err().0, StatusCode::UNAUTHORIZED);
    }
}
