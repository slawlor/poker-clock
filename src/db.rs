//! SQLite schema, migrations and seed data.

use anyhow::Result;
use rusqlite::{params, Connection};
use serde::Serialize;
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn open(path: &str) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;",
    )?;
    migrate(&conn)?;
    seed(&conn)?;
    Ok(conn)
}

fn migrate(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS players (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            nickname TEXT NOT NULL DEFAULT '',
            email TEXT NOT NULL DEFAULT '',
            notes TEXT NOT NULL DEFAULT '',
            active INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS profiles (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            game TEXT NOT NULL DEFAULT 'NLHE',
            buyin_cents INTEGER NOT NULL DEFAULT 10000,
            starting_stack INTEGER NOT NULL DEFAULT 20000,
            bounty_cents INTEGER NOT NULL DEFAULT 0,
            rebuy_enabled INTEGER NOT NULL DEFAULT 0,
            rebuy_cost_cents INTEGER NOT NULL DEFAULT 0,
            rebuy_chips INTEGER NOT NULL DEFAULT 0,
            rebuy_max INTEGER NOT NULL DEFAULT 0,
            rebuy_until_level INTEGER NOT NULL DEFAULT 0,
            reentry_enabled INTEGER NOT NULL DEFAULT 0,
            reentry_cost_cents INTEGER NOT NULL DEFAULT 0,
            reentry_chips INTEGER NOT NULL DEFAULT 0,
            reentry_max INTEGER NOT NULL DEFAULT 0,
            reentry_until_level INTEGER NOT NULL DEFAULT 0,
            addon_enabled INTEGER NOT NULL DEFAULT 0,
            addon_cost_cents INTEGER NOT NULL DEFAULT 0,
            addon_chips INTEGER NOT NULL DEFAULT 0,
            payout_structure TEXT NOT NULL DEFAULT '{"mode":"auto"}',
            points_formula TEXT NOT NULL DEFAULT '{"type":"sqrt","base":10,"participation":1}',
            notes TEXT NOT NULL DEFAULT ''
        );

        CREATE TABLE IF NOT EXISTS profile_levels (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            profile_id INTEGER NOT NULL REFERENCES profiles(id) ON DELETE CASCADE,
            level_no INTEGER NOT NULL,
            small_blind INTEGER NOT NULL DEFAULT 0,
            big_blind INTEGER NOT NULL DEFAULT 0,
            ante INTEGER NOT NULL DEFAULT 0,
            duration_secs INTEGER NOT NULL DEFAULT 1200,
            is_break INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS seasons (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            starts_on TEXT NOT NULL DEFAULT '',
            ends_on TEXT NOT NULL DEFAULT '',
            points_formula TEXT,
            best_n_results INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS tournaments (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            profile_id INTEGER REFERENCES profiles(id),
            season_id INTEGER REFERENCES seasons(id),
            name TEXT NOT NULL,
            game TEXT NOT NULL DEFAULT 'NLHE',
            scheduled_at TEXT NOT NULL DEFAULT '',
            status TEXT NOT NULL DEFAULT 'scheduled',
            -- Snapshot of profile settings at creation time.
            buyin_cents INTEGER NOT NULL DEFAULT 0,
            starting_stack INTEGER NOT NULL DEFAULT 0,
            bounty_cents INTEGER NOT NULL DEFAULT 0,
            rebuy_enabled INTEGER NOT NULL DEFAULT 0,
            rebuy_cost_cents INTEGER NOT NULL DEFAULT 0,
            rebuy_chips INTEGER NOT NULL DEFAULT 0,
            rebuy_max INTEGER NOT NULL DEFAULT 0,
            rebuy_until_level INTEGER NOT NULL DEFAULT 0,
            reentry_enabled INTEGER NOT NULL DEFAULT 0,
            reentry_cost_cents INTEGER NOT NULL DEFAULT 0,
            reentry_chips INTEGER NOT NULL DEFAULT 0,
            reentry_max INTEGER NOT NULL DEFAULT 0,
            reentry_until_level INTEGER NOT NULL DEFAULT 0,
            addon_enabled INTEGER NOT NULL DEFAULT 0,
            addon_cost_cents INTEGER NOT NULL DEFAULT 0,
            addon_chips INTEGER NOT NULL DEFAULT 0,
            payout_structure TEXT NOT NULL DEFAULT '{"mode":"auto"}',
            points_formula TEXT NOT NULL DEFAULT '{"type":"sqrt","base":10,"participation":1}',
            -- Clock state.
            current_level INTEGER NOT NULL DEFAULT 1,
            level_ends_at INTEGER,
            paused_remaining_secs INTEGER,
            created_at INTEGER NOT NULL,
            finished_at INTEGER
        );

        CREATE TABLE IF NOT EXISTS tournament_levels (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tournament_id INTEGER NOT NULL REFERENCES tournaments(id) ON DELETE CASCADE,
            level_no INTEGER NOT NULL,
            small_blind INTEGER NOT NULL DEFAULT 0,
            big_blind INTEGER NOT NULL DEFAULT 0,
            ante INTEGER NOT NULL DEFAULT 0,
            duration_secs INTEGER NOT NULL DEFAULT 1200,
            is_break INTEGER NOT NULL DEFAULT 0
        );

        CREATE TABLE IF NOT EXISTS entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tournament_id INTEGER NOT NULL REFERENCES tournaments(id) ON DELETE CASCADE,
            player_id INTEGER NOT NULL REFERENCES players(id),
            kind TEXT NOT NULL,
            amount_cents INTEGER NOT NULL,
            chips INTEGER NOT NULL,
            created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS bounty_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tournament_id INTEGER NOT NULL REFERENCES tournaments(id) ON DELETE CASCADE,
            hunter_player_id INTEGER NOT NULL REFERENCES players(id),
            victim_player_id INTEGER NOT NULL REFERENCES players(id),
            amount_cents INTEGER NOT NULL,
            created_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS results (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tournament_id INTEGER NOT NULL REFERENCES tournaments(id) ON DELETE CASCADE,
            player_id INTEGER NOT NULL REFERENCES players(id),
            alive INTEGER NOT NULL DEFAULT 1,
            finish_position INTEGER,
            payout_cents INTEGER NOT NULL DEFAULT 0,
            bounty_cents INTEGER NOT NULL DEFAULT 0,
            points REAL NOT NULL DEFAULT 0,
            eliminated_by_player_id INTEGER REFERENCES players(id),
            busted_at INTEGER,
            UNIQUE(tournament_id, player_id)
        );

        CREATE INDEX IF NOT EXISTS idx_entries_tournament ON entries(tournament_id);
        CREATE INDEX IF NOT EXISTS idx_results_tournament ON results(tournament_id);
        CREATE INDEX IF NOT EXISTS idx_tlevels_tournament ON tournament_levels(tournament_id);
        CREATE INDEX IF NOT EXISTS idx_plevels_profile ON profile_levels(profile_id);
        "#,
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Row types
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
pub struct Player {
    pub id: i64,
    pub name: String,
    pub nickname: String,
    pub email: String,
    pub notes: String,
    pub active: bool,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Level {
    pub level_no: i64,
    pub small_blind: i64,
    pub big_blind: i64,
    pub ante: i64,
    pub duration_secs: i64,
    pub is_break: bool,
}

/// Settings shared by profiles and tournament snapshots.
#[derive(Debug, Clone, Serialize)]
pub struct Settings {
    pub game: String,
    pub buyin_cents: i64,
    pub starting_stack: i64,
    pub bounty_cents: i64,
    pub rebuy_enabled: bool,
    pub rebuy_cost_cents: i64,
    pub rebuy_chips: i64,
    pub rebuy_max: i64,
    pub rebuy_until_level: i64,
    pub reentry_enabled: bool,
    pub reentry_cost_cents: i64,
    pub reentry_chips: i64,
    pub reentry_max: i64,
    pub reentry_until_level: i64,
    pub addon_enabled: bool,
    pub addon_cost_cents: i64,
    pub addon_chips: i64,
    pub payout_structure: Value,
    pub points_formula: Value,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            game: "NLHE".into(),
            buyin_cents: 10_000,
            starting_stack: 20_000,
            bounty_cents: 0,
            rebuy_enabled: false,
            rebuy_cost_cents: 0,
            rebuy_chips: 0,
            rebuy_max: 0,
            rebuy_until_level: 0,
            reentry_enabled: false,
            reentry_cost_cents: 0,
            reentry_chips: 0,
            reentry_max: 0,
            reentry_until_level: 0,
            addon_enabled: false,
            addon_cost_cents: 0,
            addon_chips: 0,
            payout_structure: json!({"mode": "auto"}),
            points_formula: json!({"type": "sqrt", "base": 10, "participation": 1}),
        }
    }
}

impl Settings {
    /// Parse from a JSON request body, falling back to defaults per field.
    pub fn from_json(v: &Value) -> Settings {
        let d = Settings::default();
        let i = |k: &str, dv: i64| v.get(k).and_then(|x| x.as_i64()).unwrap_or(dv);
        let b = |k: &str, dv: bool| v.get(k).and_then(|x| x.as_bool()).unwrap_or(dv);
        Settings {
            game: v
                .get("game")
                .and_then(|x| x.as_str())
                .unwrap_or(&d.game)
                .to_string(),
            buyin_cents: i("buyin_cents", d.buyin_cents),
            starting_stack: i("starting_stack", d.starting_stack),
            bounty_cents: i("bounty_cents", d.bounty_cents),
            rebuy_enabled: b("rebuy_enabled", d.rebuy_enabled),
            rebuy_cost_cents: i("rebuy_cost_cents", d.rebuy_cost_cents),
            rebuy_chips: i("rebuy_chips", d.rebuy_chips),
            rebuy_max: i("rebuy_max", d.rebuy_max),
            rebuy_until_level: i("rebuy_until_level", d.rebuy_until_level),
            reentry_enabled: b("reentry_enabled", d.reentry_enabled),
            reentry_cost_cents: i("reentry_cost_cents", d.reentry_cost_cents),
            reentry_chips: i("reentry_chips", d.reentry_chips),
            reentry_max: i("reentry_max", d.reentry_max),
            reentry_until_level: i("reentry_until_level", d.reentry_until_level),
            addon_enabled: b("addon_enabled", d.addon_enabled),
            addon_cost_cents: i("addon_cost_cents", d.addon_cost_cents),
            addon_chips: i("addon_chips", d.addon_chips),
            payout_structure: v
                .get("payout_structure")
                .cloned()
                .unwrap_or(d.payout_structure),
            points_formula: v.get("points_formula").cloned().unwrap_or(d.points_formula),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub notes: String,
    #[serde(flatten)]
    pub settings: Settings,
    pub levels: Vec<Level>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Season {
    pub id: i64,
    pub name: String,
    pub starts_on: String,
    pub ends_on: String,
    pub points_formula: Option<Value>,
    pub best_n_results: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Tournament {
    pub id: i64,
    pub profile_id: Option<i64>,
    pub season_id: Option<i64>,
    pub name: String,
    pub scheduled_at: String,
    pub status: String,
    #[serde(flatten)]
    pub settings: Settings,
    pub current_level: i64,
    pub level_ends_at: Option<i64>,
    pub paused_remaining_secs: Option<i64>,
    pub created_at: i64,
    pub finished_at: Option<i64>,
}

// ---------------------------------------------------------------------------
// Row readers
// ---------------------------------------------------------------------------

const SETTINGS_COLS: &str = "game, buyin_cents, starting_stack, bounty_cents, \
    rebuy_enabled, rebuy_cost_cents, rebuy_chips, rebuy_max, rebuy_until_level, \
    reentry_enabled, reentry_cost_cents, reentry_chips, reentry_max, reentry_until_level, \
    addon_enabled, addon_cost_cents, addon_chips, payout_structure, points_formula";

fn settings_from_row(row: &rusqlite::Row, offset: usize) -> rusqlite::Result<Settings> {
    let parse = |s: String| serde_json::from_str(&s).unwrap_or_else(|_| json!({}));
    Ok(Settings {
        game: row.get(offset)?,
        buyin_cents: row.get(offset + 1)?,
        starting_stack: row.get(offset + 2)?,
        bounty_cents: row.get(offset + 3)?,
        rebuy_enabled: row.get::<_, i64>(offset + 4)? != 0,
        rebuy_cost_cents: row.get(offset + 5)?,
        rebuy_chips: row.get(offset + 6)?,
        rebuy_max: row.get(offset + 7)?,
        rebuy_until_level: row.get(offset + 8)?,
        reentry_enabled: row.get::<_, i64>(offset + 9)? != 0,
        reentry_cost_cents: row.get(offset + 10)?,
        reentry_chips: row.get(offset + 11)?,
        reentry_max: row.get(offset + 12)?,
        reentry_until_level: row.get(offset + 13)?,
        addon_enabled: row.get::<_, i64>(offset + 14)? != 0,
        addon_cost_cents: row.get(offset + 15)?,
        addon_chips: row.get(offset + 16)?,
        payout_structure: parse(row.get(offset + 17)?),
        points_formula: parse(row.get(offset + 18)?),
    })
}

pub fn get_player(conn: &Connection, id: i64) -> Result<Option<Player>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, nickname, email, notes, active, created_at FROM players WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(r) => Ok(Some(Player {
            id: r.get(0)?,
            name: r.get(1)?,
            nickname: r.get(2)?,
            email: r.get(3)?,
            notes: r.get(4)?,
            active: r.get::<_, i64>(5)? != 0,
            created_at: r.get(6)?,
        })),
        None => Ok(None),
    }
}

pub fn list_players(conn: &Connection, include_inactive: bool) -> Result<Vec<Player>> {
    let sql = if include_inactive {
        "SELECT id, name, nickname, email, notes, active, created_at FROM players ORDER BY name"
    } else {
        "SELECT id, name, nickname, email, notes, active, created_at FROM players WHERE active = 1 ORDER BY name"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([], |r| {
        Ok(Player {
            id: r.get(0)?,
            name: r.get(1)?,
            nickname: r.get(2)?,
            email: r.get(3)?,
            notes: r.get(4)?,
            active: r.get::<_, i64>(5)? != 0,
            created_at: r.get(6)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn profile_levels(conn: &Connection, profile_id: i64) -> Result<Vec<Level>> {
    let mut stmt = conn.prepare(
        "SELECT level_no, small_blind, big_blind, ante, duration_secs, is_break \
         FROM profile_levels WHERE profile_id = ?1 ORDER BY level_no",
    )?;
    let rows = stmt.query_map(params![profile_id], |r| {
        Ok(Level {
            level_no: r.get(0)?,
            small_blind: r.get(1)?,
            big_blind: r.get(2)?,
            ante: r.get(3)?,
            duration_secs: r.get(4)?,
            is_break: r.get::<_, i64>(5)? != 0,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn tournament_levels(conn: &Connection, tournament_id: i64) -> Result<Vec<Level>> {
    let mut stmt = conn.prepare(
        "SELECT level_no, small_blind, big_blind, ante, duration_secs, is_break \
         FROM tournament_levels WHERE tournament_id = ?1 ORDER BY level_no",
    )?;
    let rows = stmt.query_map(params![tournament_id], |r| {
        Ok(Level {
            level_no: r.get(0)?,
            small_blind: r.get(1)?,
            big_blind: r.get(2)?,
            ante: r.get(3)?,
            duration_secs: r.get(4)?,
            is_break: r.get::<_, i64>(5)? != 0,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_profile(conn: &Connection, id: i64) -> Result<Option<Profile>> {
    let sql = format!("SELECT id, name, notes, {SETTINGS_COLS} FROM profiles WHERE id = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(r) => Ok(Some(Profile {
            id: r.get(0)?,
            name: r.get(1)?,
            notes: r.get(2)?,
            settings: settings_from_row(r, 3)?,
            levels: profile_levels(conn, id)?,
        })),
        None => Ok(None),
    }
}

pub fn list_profiles(conn: &Connection) -> Result<Vec<Profile>> {
    let mut stmt = conn.prepare("SELECT id FROM profiles ORDER BY name")?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(p) = get_profile(conn, id)? {
            out.push(p);
        }
    }
    Ok(out)
}

pub fn get_season(conn: &Connection, id: i64) -> Result<Option<Season>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, starts_on, ends_on, points_formula, best_n_results FROM seasons WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(r) => {
            let pf: Option<String> = r.get(4)?;
            Ok(Some(Season {
                id: r.get(0)?,
                name: r.get(1)?,
                starts_on: r.get(2)?,
                ends_on: r.get(3)?,
                points_formula: pf.and_then(|s| serde_json::from_str(&s).ok()),
                best_n_results: r.get(5)?,
            }))
        }
        None => Ok(None),
    }
}

pub fn list_seasons(conn: &Connection) -> Result<Vec<Season>> {
    let mut stmt = conn.prepare("SELECT id FROM seasons ORDER BY starts_on DESC, id DESC")?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(s) = get_season(conn, id)? {
            out.push(s);
        }
    }
    Ok(out)
}

pub fn get_tournament(conn: &Connection, id: i64) -> Result<Option<Tournament>> {
    let sql = format!(
        "SELECT id, profile_id, season_id, name, scheduled_at, status, {SETTINGS_COLS}, \
         current_level, level_ends_at, paused_remaining_secs, created_at, finished_at \
         FROM tournaments WHERE id = ?1"
    );
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(r) => Ok(Some(Tournament {
            id: r.get(0)?,
            profile_id: r.get(1)?,
            season_id: r.get(2)?,
            name: r.get(3)?,
            scheduled_at: r.get(4)?,
            status: r.get(5)?,
            settings: settings_from_row(r, 6)?,
            current_level: r.get(25)?,
            level_ends_at: r.get(26)?,
            paused_remaining_secs: r.get(27)?,
            created_at: r.get(28)?,
            finished_at: r.get(29)?,
        })),
        None => Ok(None),
    }
}

pub fn list_tournaments(conn: &Connection) -> Result<Vec<Tournament>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM tournaments ORDER BY \
         CASE status WHEN 'running' THEN 0 WHEN 'paused' THEN 1 WHEN 'scheduled' THEN 2 ELSE 3 END, \
         scheduled_at, id DESC",
    )?;
    let ids: Vec<i64> = stmt
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut out = Vec::new();
    for id in ids {
        if let Some(t) = get_tournament(conn, id)? {
            out.push(t);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Seed data: home-game profiles, only when the DB is empty.
// ---------------------------------------------------------------------------

/// (small_blind, big_blind, ante, duration_secs, is_break)
type SeedLevel = (i64, i64, i64, i64, bool);

fn nlhe_structure() -> Vec<SeedLevel> {
    let lvl = |sb: i64, bb: i64, ante: i64| (sb, bb, ante, 20 * 60, false);
    let brk = (0, 0, 0, 10 * 60, true);
    vec![
        lvl(100, 200, 0),
        lvl(200, 300, 0),
        lvl(200, 400, 0),
        lvl(300, 500, 0),
        lvl(300, 600, 600),
        lvl(400, 800, 800),
        brk,
        lvl(500, 1000, 1000),
        lvl(600, 1200, 1200),
        lvl(800, 1600, 1600),
        lvl(1000, 2000, 2000),
        lvl(1500, 2500, 2500),
        lvl(1500, 3000, 3000),
        brk,
        lvl(2000, 4000, 4000),
        lvl(3000, 5000, 5000),
        lvl(3000, 6000, 6000),
        lvl(4000, 8000, 8000),
        lvl(5000, 10000, 10000),
        lvl(6000, 12000, 12000),
        brk,
        lvl(8000, 16000, 16000),
        lvl(10000, 20000, 20000),
        lvl(15000, 25000, 25000),
        lvl(15000, 30000, 30000),
        lvl(20000, 40000, 40000),
        lvl(25000, 50000, 50000),
        lvl(30000, 60000, 60000),
    ]
}

/// Pot-limit friendly: smaller blinds relative to stack, antes late.
fn plo_structure() -> Vec<SeedLevel> {
    let lvl = |sb: i64, bb: i64, ante: i64| (sb, bb, ante, 20 * 60, false);
    let brk = (0, 0, 0, 10 * 60, true);
    vec![
        lvl(100, 200, 0),
        lvl(100, 300, 0),
        lvl(200, 400, 0),
        lvl(200, 500, 0),
        lvl(300, 600, 0),
        lvl(400, 800, 0),
        brk,
        lvl(500, 1000, 0),
        lvl(600, 1200, 0),
        lvl(800, 1600, 0),
        lvl(1000, 2000, 0),
        lvl(1000, 2500, 0),
        lvl(1500, 3000, 0),
        brk,
        lvl(2000, 4000, 0),
        lvl(2500, 5000, 0),
        lvl(3000, 6000, 0),
        lvl(4000, 8000, 0),
        lvl(5000, 10000, 0),
        lvl(6000, 12000, 0),
        brk,
        lvl(8000, 16000, 0),
        lvl(10000, 20000, 0),
        lvl(15000, 25000, 0),
        lvl(15000, 30000, 0),
        lvl(20000, 40000, 0),
        lvl(25000, 50000, 0),
        lvl(30000, 60000, 0),
    ]
}

fn insert_profile(
    conn: &Connection,
    name: &str,
    notes: &str,
    s: &Settings,
    levels: &[SeedLevel],
) -> Result<i64> {
    conn.execute(
        "INSERT INTO profiles (name, notes, game, buyin_cents, starting_stack, bounty_cents, \
         rebuy_enabled, rebuy_cost_cents, rebuy_chips, rebuy_max, rebuy_until_level, \
         reentry_enabled, reentry_cost_cents, reentry_chips, reentry_max, reentry_until_level, \
         addon_enabled, addon_cost_cents, addon_chips, payout_structure, points_formula) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)",
        params![
            name,
            notes,
            s.game,
            s.buyin_cents,
            s.starting_stack,
            s.bounty_cents,
            s.rebuy_enabled as i64,
            s.rebuy_cost_cents,
            s.rebuy_chips,
            s.rebuy_max,
            s.rebuy_until_level,
            s.reentry_enabled as i64,
            s.reentry_cost_cents,
            s.reentry_chips,
            s.reentry_max,
            s.reentry_until_level,
            s.addon_enabled as i64,
            s.addon_cost_cents,
            s.addon_chips,
            s.payout_structure.to_string(),
            s.points_formula.to_string(),
        ],
    )?;
    let id = conn.last_insert_rowid();
    for (i, (sb, bb, ante, dur, is_break)) in levels.iter().enumerate() {
        conn.execute(
            "INSERT INTO profile_levels (profile_id, level_no, small_blind, big_blind, ante, duration_secs, is_break) \
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![id, (i + 1) as i64, sb, bb, ante, dur, *is_break as i64],
        )?;
    }
    Ok(id)
}

fn seed(conn: &Connection) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0))?;
    if count > 0 {
        return Ok(());
    }

    let base = Settings {
        game: "NLHE".into(),
        buyin_cents: 10_000,
        starting_stack: 20_000,
        reentry_enabled: true,
        reentry_cost_cents: 10_000,
        reentry_chips: 20_000,
        reentry_max: 2,
        reentry_until_level: 6,
        ..Settings::default()
    };

    insert_profile(
        conn,
        "Saturday NLHE",
        "Saturday tournament. $100 buy-in, 20k stack, re-entry (max 2) through level 6, 20-minute levels, BB ante from level 5.",
        &base,
        &nlhe_structure(),
    )?;

    let bounty = Settings {
        buyin_cents: 12_000,
        bounty_cents: 2_500,
        reentry_cost_cents: 12_000,
        ..base.clone()
    };
    insert_profile(
        conn,
        "Saturday NLHE Bounty",
        "Bounty week: $120 buy-in with a $25 bounty on every head. Re-entries carry a fresh bounty.",
        &bounty,
        &nlhe_structure(),
    )?;

    let plo = Settings {
        game: "PLO".into(),
        ..base.clone()
    };
    insert_profile(
        conn,
        "PLO Tournament",
        "Pot-limit Omaha tournament. $100 buy-in, 20k stack, re-entry through level 6, 20-minute levels, no antes.",
        &plo,
        &plo_structure(),
    )?;

    let drawmaha = Settings {
        game: "Drawmaha".into(),
        ..base.clone()
    };
    insert_profile(
        conn,
        "Drawmaha Tournament",
        "Drawmaha tournament (Omaha + 2-7 triple draw split). $100 buy-in, 20k stack, re-entry through level 6, 20-minute levels.",
        &drawmaha,
        &plo_structure(),
    )?;

    Ok(())
}
