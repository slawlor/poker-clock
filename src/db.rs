//! SQLite schema, migrations and seed data.

use anyhow::Result;
use rusqlite::OptionalExtension;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Tighten the database file (and its WAL/SHM/journal sidecars) to
/// owner-only on Unix. The file holds player emails/notes and live
/// admin session IDs, so world-readable (the umask default) is too
/// broad. Best-effort: a filesystem that refuses chmod still serves.
pub fn tighten_permissions(path: &str) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::set_permissions(
                format!("{path}{suffix}"),
                std::fs::Permissions::from_mode(0o600),
            );
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Open with every optional module's tables created (test helper;
/// production goes through `open_with_modules`).
#[cfg(test)]
pub fn open(path: &str) -> Result<Connection> {
    open_with_modules(
        path,
        crate::modules::Modules {
            credit: true,
            ..Default::default()
        },
    )
}

/// Open the database. Add-on modules' tables (credit, cash) are
/// only created while the module is enabled; a fresh database
/// with a module off never grows them. Tables from an earlier
/// enabled run are left exactly as they are (never dropped), so
/// toggling a module off and back on preserves its data intact.
/// Tournament/season tables are the original core schema and are
/// always created (see modules.rs).
pub fn open_with_modules(path: &str, modules: crate::modules::Modules) -> Result<Connection> {
    if path != ":memory:" {
        // Create a new database owner-only from the start rather
        // than chmod-ing after SQLite has written to it, and tighten
        // a pre-existing world-readable file before opening it.
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let _ = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(path);
        }
        tighten_permissions(path);
    }
    let conn = Connection::open(path)?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA foreign_keys = ON;
         -- Wait for a concurrent writer (sessions/import connection)
         -- instead of failing instantly with SQLITE_BUSY.
         PRAGMA busy_timeout = 5000;
         -- A power cut must not lose the last bust/buy-in; the write
         -- rate of a home game makes FULL essentially free.
         PRAGMA synchronous = FULL;",
    )?;
    migrate(&conn, modules)?;
    let tx = conn.unchecked_transaction()?;
    seed(&tx)?;
    // Normalize legacy template names before matching their blind schedules.
    let version: i64 = tx.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version < 2 {
        update_template_labels(&tx)?;
        upgrade_pot_limit_templates(&tx)?;
        tx.pragma_update(None, "user_version", 2)?;
    }
    if version < 3 {
        // Existing databases get the Christmas profile once; deleting it
        // afterwards sticks because the version moves past 3.
        let exists: i64 = tx.query_row(
            "SELECT COUNT(*) FROM profiles WHERE name='Christmas Progressive Bounty'",
            [],
            |r| r.get(0),
        )?;
        if exists == 0 {
            insert_christmas(&tx)?;
        }
        tx.pragma_update(None, "user_version", 3)?;
    }
    if version < 4 {
        migrate_surrender_bounty(&tx)?;
        tx.pragma_update(None, "user_version", 4)?;
    }
    if version < 5 {
        // Existing databases get the rotating event-credit
        // profiles once; deleting one afterwards sticks because
        // the version moves past 5. Saved profiles are untouched.
        insert_event_credit_profiles(&tx)?;
        tx.pragma_update(None, "user_version", 5)?;
    }
    tx.commit()?;
    if path != ":memory:" {
        // WAL/SHM sidecars appeared during migration; tighten them too.
        tighten_permissions(path);
    }
    Ok(conn)
}

fn migrate(conn: &Connection, modules: crate::modules::Modules) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS players (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            nickname TEXT NOT NULL DEFAULT '',
            email TEXT NOT NULL DEFAULT '',
            notes TEXT NOT NULL DEFAULT '',
            -- Admin-only payment handle for settle-up (like email):
            -- method is '', 'paypal', 'interac' or 'other'.
            payment_method TEXT NOT NULL DEFAULT '',
            payment_handle TEXT NOT NULL DEFAULT '',
            active INTEGER NOT NULL DEFAULT 1,
            created_at INTEGER NOT NULL,
            -- Portable identity for export/import matching, so a
            -- player edited (or renamed) after exporting still
            -- matches on re-import instead of duplicating.
            portable_id TEXT NOT NULL DEFAULT ''
        );

        CREATE TABLE IF NOT EXISTS profiles (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            game TEXT NOT NULL DEFAULT 'NLHE',
            buyin_cents INTEGER NOT NULL DEFAULT 10000,
            starting_stack INTEGER NOT NULL DEFAULT 20000,
            bounty_cents INTEGER NOT NULL DEFAULT 0,
            promo_cents INTEGER NOT NULL DEFAULT 0,
            house_fee_cents INTEGER NOT NULL DEFAULT 0,
            event_credit_cents INTEGER NOT NULL DEFAULT 0,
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
            promo_cents INTEGER NOT NULL DEFAULT 0,
            house_fee_cents INTEGER NOT NULL DEFAULT 0,
            event_credit_cents INTEGER NOT NULL DEFAULT 0,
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
            -- Hand-for-hand bubble mode: 0 = off, 1 = on (resume clock when
            -- turned off), 2 = on (was already paused; stay paused).
            hand_for_hand INTEGER NOT NULL DEFAULT 0,
            h4h_hands INTEGER NOT NULL DEFAULT 0,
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
            -- Event credit accrued by this entry, snapshotted at
            -- entry time (funded kinds only; 0 for rebuys/add-ons).
            event_credit_cents INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL
        );

        -- Event-credit ledger adjustments: redemptions (negative)
        -- and manual corrections (either sign) against the credit
        -- players accrue from entries. Accruals themselves live on
        -- entries.event_credit_cents, so a balance is always
        -- SUM(entries) + SUM(adjustments) and deleting/undoing an
        -- entry reverses its accrual exactly. Deliberately separate
        -- from the host credit ledger: event credit is restricted
        -- credit toward a future event, never cash on deposit, and
        -- must not offset host debt.
        CREATE TABLE IF NOT EXISTS event_credit_adjustments (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            player_id INTEGER NOT NULL REFERENCES players(id),
            kind TEXT NOT NULL,
            amount_cents INTEGER NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_event_credit_adj_player
            ON event_credit_adjustments(player_id);

        CREATE TABLE IF NOT EXISTS bounty_events (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            tournament_id INTEGER NOT NULL REFERENCES tournaments(id) ON DELETE CASCADE,
            hunter_player_id INTEGER NOT NULL REFERENCES players(id),
            victim_player_id INTEGER NOT NULL REFERENCES players(id),
            amount_cents INTEGER NOT NULL,
            created_at INTEGER NOT NULL
        );

        -- Stable legacy keys for partial loads, scoped by source and entity.
        CREATE TABLE IF NOT EXISTS money_operations (
            operation_id TEXT PRIMARY KEY,
            digest BLOB NOT NULL,
            row_id INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS bootstrap_keys (
            source TEXT NOT NULL,
            section TEXT NOT NULL,
            external_id TEXT NOT NULL,
            local_id INTEGER NOT NULL,
            digest BLOB NOT NULL,
            PRIMARY KEY(source,section,external_id)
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
            chip_count INTEGER NOT NULL DEFAULT 0,
            deal_payout_cents INTEGER NOT NULL DEFAULT -1,
            UNIQUE(tournament_id, player_id)
        );

        CREATE TABLE IF NOT EXISTS arrivals (
            id INTEGER PRIMARY KEY,
            tournament_id INTEGER NOT NULL REFERENCES tournaments(id) ON DELETE CASCADE,
            player_id INTEGER NOT NULL REFERENCES players(id),
            waiting INTEGER NOT NULL,
            UNIQUE(tournament_id, player_id)
        );

        -- Single-row club branding. The logo lives in the database so it
        -- survives restarts and rides along in the Docker volume.
        CREATE TABLE IF NOT EXISTS branding (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            logo BLOB NOT NULL,
            content_type TEXT NOT NULL,
            updated_at INTEGER NOT NULL
        );

        -- Custom event sounds for the clock display. Like the logo,
        -- the audio lives in the database so it survives restarts,
        -- rides in the Docker volume and travels in exports.
        -- Profiles/tournaments reference rows by ID from their
        -- options JSON (options.sounds); deleting a sound unassigns
        -- it everywhere (see api::sounds::delete_sound).
        CREATE TABLE IF NOT EXISTS sounds (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            content_type TEXT NOT NULL,
            data BLOB NOT NULL,
            created_at INTEGER NOT NULL
        );


        -- Small key/value store for server bookkeeping that is not
        -- game data (currently the update-check cache, src/updates.rs).
        CREATE TABLE IF NOT EXISTS game_nights(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            revision INTEGER NOT NULL DEFAULT 1,
            plan TEXT NOT NULL,
            tournament_id INTEGER,
            published INTEGER NOT NULL DEFAULT 0
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_rotation_event ON game_nights(tournament_id) WHERE published=1;
        CREATE TABLE IF NOT EXISTS app_meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE INDEX IF NOT EXISTS idx_bounties_tournament ON bounty_events(tournament_id);
        CREATE INDEX IF NOT EXISTS idx_bounties_hunter ON bounty_events(hunter_player_id);
        CREATE INDEX IF NOT EXISTS idx_entries_player_event ON entries(tournament_id,player_id);
        CREATE INDEX IF NOT EXISTS idx_entries_player ON entries(player_id);
        CREATE INDEX IF NOT EXISTS idx_live_clocks ON tournaments(id) WHERE status IN ('running','paused');
        CREATE INDEX IF NOT EXISTS idx_finished_clocks ON tournaments(COALESCE(finished_at,created_at) DESC,id DESC) WHERE status='finished';
        CREATE INDEX IF NOT EXISTS idx_results_tournament ON results(tournament_id);
        CREATE INDEX IF NOT EXISTS idx_results_player ON results(player_id);
        CREATE INDEX IF NOT EXISTS idx_tlevels_tournament ON tournament_levels(tournament_id);
        CREATE INDEX IF NOT EXISTS idx_plevels_profile ON profile_levels(profile_id);
        "#,
    )?;
    // Columns added after the first release: add them to pre-existing DBs.
    for table in ["profiles", "tournaments"] {
        add_column_if_missing(conn, table, "promo_cents")?;
        add_column_if_missing(conn, table, "house_fee_cents")?;
        add_column_if_missing(conn, table, "event_credit_cents")?;
        add_column_if_missing(conn, table, "registration_until_level")?;
        add_column_if_missing(conn, table, "options")?;
    }
    for col in [
        "seat",
        "head_cents",
        "bust_order",
        "chip_count",
        "bust_token",
        "deal_payout_cents",
        "prize_paid",
        "bounty_paid_cents",
        "cash_paid_revision",
    ] {
        add_column_if_missing(conn, "results", col)?;
    }
    add_column_if_missing(conn, "bounty_events", "carried_cents")?;
    add_column_if_missing(conn, "entries", "surrendered_bounty_cents")?;
    add_column_if_missing(conn, "entries", "event_credit_cents")?;
    add_column_if_missing(conn, "tournaments", "arrival_revision")?;
    add_column_if_missing(conn, "tournaments", "hand_for_hand")?;
    add_column_if_missing(conn, "tournaments", "h4h_hands")?;
    add_column_if_missing(conn, "tournaments", "clock_notice")?;
    conn.execute_batch("CREATE TRIGGER IF NOT EXISTS arrival_insert AFTER INSERT ON arrivals BEGIN
        UPDATE tournaments SET arrival_revision=arrival_revision+1 WHERE id=NEW.tournament_id; END;
        CREATE TRIGGER IF NOT EXISTS arrival_update AFTER UPDATE ON arrivals BEGIN
        UPDATE tournaments SET arrival_revision=arrival_revision+1 WHERE id=NEW.tournament_id; END;
        CREATE TRIGGER IF NOT EXISTS arrival_delete AFTER DELETE ON arrivals BEGIN
        UPDATE tournaments SET arrival_revision=arrival_revision+1 WHERE id=OLD.tournament_id; END;")?;
    add_column_if_missing(conn, "players", "payment_method")?;
    add_column_if_missing(conn, "players", "payment_handle")?;
    // Portable player identity, like cash_sessions.portable_id:
    // backfill existing rows once; new rows generate theirs at
    // insert, and this also repairs any row inserted without one.
    add_column_if_missing(conn, "players", "portable_id")?;
    conn.execute_batch(
        "UPDATE players SET portable_id=lower(hex(randomblob(16))) WHERE portable_id='';
         CREATE UNIQUE INDEX IF NOT EXISTS idx_players_portable ON players(portable_id) WHERE portable_id!='';",
    )?;
    if modules.cash
        || modules.tournaments
        || (modules.credit && conn.table_exists(None, "settlements")?)
    {
        // Settle-up checklists (admin-only): the persisted
        // who-pays-whom transfers for one cash session, one
        // finished tournament, or one mixed night, with paid
        // marks. Settle-up is not its own module — it serves
        // whichever source modules are enabled, and each source's
        // routes gate with that module (see modules.rs) — so the
        // tables exist while either is on and are never dropped
        // when both go off.
        //
        // Checklist identity: `settlement_checklists` is the
        // header (one row per generated checklist, including an
        // empty "everyone is square" one, so generated/stale is
        // distinguishable from never-generated) and `settlements`
        // holds its transfers. `source_id` is the cash session
        // for kind 'cash' and the tournament for kinds
        // 'tournament' and 'mixed' — a mixed checklist settles
        // the tournament plus *all* its linked cash sessions, so
        // it is keyed by the tournament, never by one session
        // (keying by session counted the tournament net once per
        // linked session). Mixed rows also stamp `tournament_id`
        // (same value) so a checklist can never be retargeted at
        // a different tournament by relinking. Generating a
        // checklist replaces every overlapping one (same source,
        // or mixed vs its cash/tournament parts) in api::settle,
        // so parallel checklists for one night cannot both be
        // paid/recorded. `cash_session_ids` on the header is the
        // JSON list of sessions a mixed checklist aggregated
        // when generated, so overlap is still recognised after
        // a session unlinks.
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS settlements (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_kind TEXT NOT NULL,
            source_id INTEGER NOT NULL,
            -- 'minimised' (fewest peer transfers) or 'host_bank'
            -- (everyone settles with the host).
            mode TEXT NOT NULL DEFAULT 'minimised',
            host_player_id INTEGER REFERENCES players(id),
            absorb_residual INTEGER NOT NULL DEFAULT 0,
            from_player_id INTEGER NOT NULL REFERENCES players(id),
            to_player_id INTEGER NOT NULL REFERENCES players(id),
            amount_cents INTEGER NOT NULL,
            paid_at INTEGER,
            -- Set when the transfer was also recorded in the host
            -- credit ledger, so it cannot be recorded twice. The
            -- two transaction ids name the repayment/withdrawal
            -- pair so replacing the checklist can reverse exactly
            -- those entries instead of duplicating them.
            credit_recorded_at INTEGER,
            tournament_id INTEGER,
            credit_repayment_txn_id INTEGER,
            credit_withdrawal_txn_id INTEGER,
            created_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_settlements_source
            ON settlements(source_kind, source_id, mode, host_player_id, absorb_residual);
        CREATE TABLE IF NOT EXISTS settlement_checklists (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            source_kind TEXT NOT NULL,
            source_id INTEGER NOT NULL,
            mode TEXT NOT NULL DEFAULT 'minimised',
            host_player_id INTEGER REFERENCES players(id),
            absorb_residual INTEGER NOT NULL DEFAULT 0,
            tournament_id INTEGER,
            cash_session_ids TEXT NOT NULL DEFAULT '[]',
            generated_at INTEGER NOT NULL
        );
        CREATE UNIQUE INDEX IF NOT EXISTS idx_settlement_checklists_identity
            ON settlement_checklists(
                source_kind, source_id, mode,
                COALESCE(host_player_id, 0), absorb_residual);
        "#,
        )?;
        // Columns added after settlements first shipped.
        for col in [
            "tournament_id",
            "credit_repayment_txn_id",
            "credit_withdrawal_txn_id",
            "paid_changed_at",
        ] {
            add_column_if_missing(conn, "settlements", col)?;
        }
        // One-time rekey of mixed checklists written before the
        // aggregate identity existed: they were keyed by cash
        // session, so move them to their session's tournament.
        // Rows whose session is currently unlinked cannot be
        // attributed to a tournament; stamp tournament_id = 0
        // (never a real tournament) so they stay inert instead
        // of resurrecting under whatever tournament the session
        // links to next. The app_meta marker makes this run
        // exactly once — new mixed rows always stamp a real
        // tournament_id, so a later run must not reinterpret
        // them.
        let rekeyed: bool = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM app_meta WHERE key='settlements_mixed_rekey_v1')",
            [],
            |r| r.get(0),
        )?;
        if !rekeyed {
            let has_cash_sessions: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master \
                 WHERE type='table' AND name='cash_sessions')",
                [],
                |r| r.get(0),
            )?;
            if has_cash_sessions {
                conn.execute_batch(
                    "UPDATE settlements
                        SET tournament_id = (SELECT tournament_id FROM cash_sessions
                                              WHERE id = settlements.source_id),
                            source_id = (SELECT tournament_id FROM cash_sessions
                                          WHERE id = settlements.source_id)
                      WHERE source_kind = 'mixed' AND tournament_id IS NULL
                        AND EXISTS (SELECT 1 FROM cash_sessions
                                     WHERE id = settlements.source_id
                                       AND tournament_id IS NOT NULL);
                     UPDATE settlements SET tournament_id = 0
                      WHERE source_kind = 'mixed' AND tournament_id IS NULL;",
                )?;
            }
            conn.execute(
                "INSERT OR IGNORE INTO app_meta(key, value) \
                 VALUES ('settlements_mixed_rekey_v1', '1')",
                [],
            )?;
        }
        // Backfill headers for transfer rows that predate the
        // header table (or arrived via an older export), so
        // every persisted checklist has a generation marker.
        // INSERT OR IGNORE against the identity index keeps this
        // idempotent on every start.
        conn.execute_batch(
            "INSERT OR IGNORE INTO settlement_checklists(
                 source_kind, source_id, mode, host_player_id,
                 absorb_residual, tournament_id, cash_session_ids, generated_at)
             SELECT source_kind, source_id, mode, host_player_id,
                    absorb_residual, tournament_id, '[]', MIN(created_at)
               FROM settlements
              GROUP BY source_kind, source_id, mode,
                       COALESCE(host_player_id, 0), absorb_residual, tournament_id;",
        )?;
    }
    if modules.credit {
        // Optional host credit ledger (admin-only; --credit).
        // One account per player; the balance is always the sum of
        // credit_transactions (positive = host holds the player's
        // money on deposit, negative = player owes the host). Rows
        // are never deleted: corrections are offsetting entries.
        // Created only when the module is enabled; existing tables
        // are never dropped, so toggling preserves the ledger.
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS credit_settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            settings TEXT NOT NULL DEFAULT '{}'
        );
        CREATE TABLE IF NOT EXISTS credit_accounts (
            player_id INTEGER PRIMARY KEY REFERENCES players(id) ON DELETE CASCADE,
            -- NULL = use the host-wide default limit.
            credit_limit_cents INTEGER,
            cash_buyins_paid INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE IF NOT EXISTS credit_transactions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            player_id INTEGER NOT NULL REFERENCES players(id) ON DELETE CASCADE,
            kind TEXT NOT NULL,
            amount_cents INTEGER NOT NULL,
            note TEXT NOT NULL DEFAULT '',
            tournament_id INTEGER REFERENCES tournaments(id) ON DELETE SET NULL,
            reverses_id INTEGER,
            interest_through_at INTEGER,
            created_at INTEGER NOT NULL,
            recorded_at INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_credit_reversals ON credit_transactions(reverses_id)
            WHERE reverses_id IS NOT NULL;
        CREATE INDEX IF NOT EXISTS idx_credit_txns_player
            ON credit_transactions(player_id, created_at, id);
        "#,
        )?;
    }
    if modules.credit && conn.table_exists(None, "settlements")? {
        detach_voided_recordings(conn)?;
    }
    if modules.cash {
        // Cash-game sessions (admin-only; --cash, on by default).
        // A session is a ledger plus seats: entries are never hard
        // deleted (voiding stamps voided_at and keeps the row as
        // the audit trail), and per-player in/out/net plus the
        // balancing check are always derived from them (src/cash.rs).
        // `tournament_id` links a session to a tournament night
        // (mixed nights); stored now so the link needs no migration
        // later. Created only while the module is enabled; existing
        // tables are never dropped, so toggling preserves history.
        conn.execute_batch(
            r#"
        CREATE TABLE IF NOT EXISTS cash_sessions (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            name TEXT NOT NULL,
            stakes_label TEXT NOT NULL DEFAULT '',
            small_blind_cents INTEGER NOT NULL DEFAULT 0,
            big_blind_cents INTEGER NOT NULL DEFAULT 0,
            -- 0 = no stated limit.
            min_buyin_cents INTEGER NOT NULL DEFAULT 0,
            max_buyin_cents INTEGER NOT NULL DEFAULT 0,
            seats INTEGER NOT NULL DEFAULT 9,
            status TEXT NOT NULL DEFAULT 'open',
            tournament_id INTEGER REFERENCES tournaments(id) ON DELETE SET NULL,
            -- Optional season the session counts toward (cash net
            -- on the season page; points stay tournament-only).
            season_id INTEGER REFERENCES seasons(id) ON DELETE SET NULL,
            opened_at INTEGER NOT NULL,
            closed_at INTEGER,
            -- Host's chip count at close (cash value) and the
            -- balancing discrepancy it produced; NULL until closed.
            counted_chips_cents INTEGER,
            close_discrepancy_cents INTEGER,
            -- Accumulated seconds spent closed before a reopen;
            -- subtracted from elapsed so the closed gap (e.g.
            -- overnight, reopened to fix the ledger) never
            -- accrues as session/seated time.
            closed_gap_secs INTEGER NOT NULL DEFAULT 0,
            notes TEXT NOT NULL DEFAULT ''
        );
        CREATE TABLE IF NOT EXISTS cash_seats (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER NOT NULL REFERENCES cash_sessions(id) ON DELETE CASCADE,
            player_id INTEGER NOT NULL REFERENCES players(id),
            -- NULL while waitlisted; kept after leaving as history.
            seat_no INTEGER,
            -- 1-based arrival order while waitlisted, else NULL.
            waitlist_pos INTEGER,
            status TEXT NOT NULL DEFAULT 'seated',
            joined_at INTEGER NOT NULL,
            left_at INTEGER
        );
        CREATE TABLE IF NOT EXISTS cash_entries (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            session_id INTEGER NOT NULL REFERENCES cash_sessions(id) ON DELETE CASCADE,
            player_id INTEGER NOT NULL REFERENCES players(id),
            kind TEXT NOT NULL,
            -- Positive magnitude for buyin/topup/cashout (direction
            -- from the kind); signed for adjustment. See cash.rs.
            amount_cents INTEGER NOT NULL,
            -- Optional chip count behind a cash-out's value.
            chips INTEGER,
            note TEXT NOT NULL DEFAULT '',
            voided_at INTEGER,
            created_at INTEGER NOT NULL,
            -- Edit audit trail: when the entry was last edited
            -- and the amount it was first recorded with (NULL
            -- until the first edit). Totals use amount_cents.
            edited_at INTEGER,
            original_amount_cents INTEGER
        );
        CREATE INDEX IF NOT EXISTS idx_cash_seats_player ON cash_seats(player_id,session_id);
        CREATE INDEX IF NOT EXISTS idx_cash_seats_session
            ON cash_seats(session_id, status, waitlist_pos, seat_no);
        CREATE INDEX IF NOT EXISTS idx_cash_entries_session
            ON cash_entries(session_id, created_at, id);
        CREATE INDEX IF NOT EXISTS idx_cash_entries_player
            ON cash_entries(player_id, created_at, id);
        "#,
        )?;
        // Portable identity survives local renames and import ID remapping.
        add_column_if_missing(conn, "cash_sessions", "portable_id")?;
        conn.execute_batch(
            "UPDATE cash_sessions SET portable_id=lower(hex(randomblob(16))) WHERE portable_id='';
             CREATE UNIQUE INDEX IF NOT EXISTS idx_cash_portable ON cash_sessions(portable_id) WHERE portable_id!='';",
        )?;
        // Sessions opened before the season link existed.
        add_column_if_missing(conn, "cash_sessions", "season_id")?;
        // Closed-gap accounting and the entry edit audit trail.
        add_column_if_missing(conn, "cash_sessions", "closed_gap_secs")?;
        add_column_if_missing(conn, "cash_entries", "edited_at")?;
        add_column_if_missing(conn, "cash_entries", "original_amount_cents")?;
        conn.execute_batch("CREATE TABLE IF NOT EXISTS drawer_counts(
            id INTEGER PRIMARY KEY AUTOINCREMENT, snapshot TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS cash_corrections(
                id INTEGER PRIMARY KEY AUTOINCREMENT,session_id INTEGER NOT NULL,entry_id INTEGER NOT NULL,
                changed_at INTEGER NOT NULL,before_cents INTEGER NOT NULL,after_cents INTEGER NOT NULL,
                before_chips INTEGER,after_chips INTEGER,before_note TEXT NOT NULL,after_note TEXT NOT NULL,voided INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS idx_cash_corrections ON cash_corrections(session_id,id);
            CREATE TRIGGER IF NOT EXISTS cash_edit_history AFTER UPDATE OF amount_cents,chips,note,voided_at ON cash_entries
            WHEN OLD.amount_cents!=NEW.amount_cents OR OLD.chips IS NOT NEW.chips OR OLD.note!=NEW.note OR OLD.voided_at IS NOT NEW.voided_at
            BEGIN
                INSERT INTO cash_corrections(session_id,entry_id,changed_at,before_cents,after_cents,before_chips,after_chips,before_note,after_note,voided)
                VALUES(NEW.session_id,NEW.id,unixepoch(),OLD.amount_cents,NEW.amount_cents,OLD.chips,NEW.chips,OLD.note,NEW.note,NEW.voided_at IS NOT NULL);
            END;")?;
        // Seat invariants as partial unique indexes, so they hold
        // at the database level and not only by check-then-insert
        // under the global DB mutex (import apply takes that
        // mutex too; see api::transfer). Creation is best-effort:
        // a database that already contains duplicate active rows
        // (written before these indexes existed) must still open
        // — the mutex-guarded checks prevent new duplicates, and
        // the index lands on a later start once the duplicates
        // are cleaned up. Waitlist positions are deliberately
        // not indexed: renumbering rewrites them in place.
        for (index, sql) in [
            (
                "idx_cash_seats_active_player",
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_cash_seats_active_player \
                 ON cash_seats(session_id, player_id) WHERE status != 'left'",
            ),
            (
                "idx_cash_seats_seated_no",
                "CREATE UNIQUE INDEX IF NOT EXISTS idx_cash_seats_seated_no \
                 ON cash_seats(session_id, seat_no) \
                 WHERE status = 'seated' AND seat_no IS NOT NULL",
            ),
        ] {
            if let Err(err) = conn.execute_batch(sql) {
                tracing::warn!(
                    "could not create {index} (existing duplicate cash seat rows?): {err}"
                );
            }
        }
    }
    Ok(())
}

/// Older versions allowed independently voiding both entries. Release the
/// recording lock while leaving the external payment decision to the host.
pub fn detach_voided_recordings(conn: &Connection) -> rusqlite::Result<usize> {
    conn.execute(
        "UPDATE settlements SET credit_recorded_at=NULL,
        credit_repayment_txn_id=NULL,credit_withdrawal_txn_id=NULL
        WHERE credit_recorded_at IS NOT NULL
        AND EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=credit_repayment_txn_id)
        AND EXISTS(SELECT 1 FROM credit_transactions WHERE reverses_id=credit_withdrawal_txn_id)",
        [],
    )
}

/// `ALTER TABLE ... ADD COLUMN` guarded by a column-exists check, so opening
/// a database created by an older version upgrades it in place.
fn add_column_if_missing(conn: &Connection, table: &str, column: &str) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names: Vec<String> = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !names.iter().any(|n| n == column) {
        let definition = if column == "options" {
            "TEXT NOT NULL DEFAULT '{}'"
        } else if column == "clock_notice"
            || column == "payment_method"
            || column == "payment_handle"
            || column == "portable_id"
        {
            "TEXT NOT NULL DEFAULT ''"
        } else if column == "season_id" {
            // Nullable foreign key (cash_sessions.season_id):
            // NULL = not in a season; deleting the season unlinks.
            "INTEGER REFERENCES seasons(id) ON DELETE SET NULL"
        } else if column == "deal_payout_cents" {
            // -1 = no deal override; finalize uses the payout table.
            "INTEGER NOT NULL DEFAULT -1"
        } else if matches!(
            column,
            "tournament_id"
                | "credit_repayment_txn_id"
                | "credit_withdrawal_txn_id"
                | "edited_at"
                | "original_amount_cents"
        ) {
            // Nullable settle-up identity / credit-ledger links
            // (NULL = not a mixed checklist / not recorded) and
            // the cash entry edit audit trail (NULL = unedited).
            "INTEGER"
        } else {
            "INTEGER NOT NULL DEFAULT 0"
        };
        conn.execute_batch(&format!(
            "ALTER TABLE {table} ADD COLUMN {column} {definition}"
        ))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Row types
// ---------------------------------------------------------------------------

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Player {
    pub id: i64,
    pub name: String,
    pub nickname: String,
    pub email: String,
    pub notes: String,
    /// Admin-only settle-up payment handle (see settle.rs);
    /// absent in exports from before settle-up existed.
    #[serde(default)]
    pub payment_method: String,
    #[serde(default)]
    pub payment_handle: String,
    pub active: bool,
    pub created_at: i64,
    /// Stable identity across exports/imports (see transfer.rs);
    /// absent in exports from before it existed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub portable_id: String,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Level {
    #[serde(default)]
    pub level_no: i64,
    #[serde(default)]
    pub small_blind: i64,
    #[serde(default)]
    pub big_blind: i64,
    #[serde(default)]
    pub ante: i64,
    pub duration_secs: i64,
    #[serde(default)]
    pub is_break: bool,
}

/// What happens to a surrendered player's bounty head value when
/// they surrender-and-re-enter. Recorded per surrender entry
/// (`entries.surrendered_bounty_cents`) so pool displays and finalize
/// conserve money exactly in every mode.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SurrenderBounty {
    /// Added to the prize pool (the house default for new games).
    #[default]
    PrizePool,
    /// Stays in the bounty pool as unclaimed; the winner collects it
    /// at finalize (pre-option fixed-bounty behaviour).
    Winner,
    /// Leaves play; the bounty pool shrinks by the surrendered head
    /// (pre-option progressive behaviour).
    Removed,
}

/// Clock events a custom sound can be assigned to. The keys match
/// the trigger points in static/clock.html: level/break transitions,
/// countdown warnings, and the spoken-announcement moments.
pub const SOUND_EVENTS: [&str; 11] = [
    "level_change",
    "break_start",
    "break_end",
    "warning_60",
    "warning_10",
    "registration_closing",
    "bubble",
    "in_the_money",
    "heads_up",
    "hand_for_hand",
    "winner",
];

/// Per-event custom sound assignments: sound-library IDs, or None
/// for the built-in tone / voice behaviour.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SoundAssignments {
    pub level_change: Option<i64>,
    pub break_start: Option<i64>,
    pub break_end: Option<i64>,
    pub warning_60: Option<i64>,
    pub warning_10: Option<i64>,
    pub registration_closing: Option<i64>,
    pub bubble: Option<i64>,
    pub in_the_money: Option<i64>,
    pub heads_up: Option<i64>,
    pub hand_for_hand: Option<i64>,
    pub winner: Option<i64>,
}

impl SoundAssignments {
    pub fn iter(&self) -> [(&'static str, Option<i64>); 11] {
        [
            ("level_change", self.level_change),
            ("break_start", self.break_start),
            ("break_end", self.break_end),
            ("warning_60", self.warning_60),
            ("warning_10", self.warning_10),
            ("registration_closing", self.registration_closing),
            ("bubble", self.bubble),
            ("in_the_money", self.in_the_money),
            ("heads_up", self.heads_up),
            ("hand_for_hand", self.hand_for_hand),
            ("winner", self.winner),
        ]
    }

    fn slot(&mut self, event: &str) -> Option<&mut Option<i64>> {
        Some(match event {
            "level_change" => &mut self.level_change,
            "break_start" => &mut self.break_start,
            "break_end" => &mut self.break_end,
            "warning_60" => &mut self.warning_60,
            "warning_10" => &mut self.warning_10,
            "registration_closing" => &mut self.registration_closing,
            "bubble" => &mut self.bubble,
            "in_the_money" => &mut self.in_the_money,
            "heads_up" => &mut self.heads_up,
            "hand_for_hand" => &mut self.hand_for_hand,
            "winner" => &mut self.winner,
            _ => return None,
        })
    }

    pub fn get(&self, event: &str) -> Option<i64> {
        self.iter()
            .into_iter()
            .find_map(|(name, id)| (name == event).then_some(id).flatten())
    }

    pub fn assigned_ids(&self) -> Vec<i64> {
        self.iter().into_iter().filter_map(|(_, id)| id).collect()
    }

    /// Rewrite every assignment through an ID map (import). Returns
    /// false if an assigned ID is missing from the map.
    pub fn remap(&mut self, map: &std::collections::HashMap<i64, i64>) -> bool {
        for (event, id) in self.iter() {
            if let Some(old) = id {
                match map.get(&old) {
                    Some(new) => *self.slot(event).expect("known event") = Some(*new),
                    None => return false,
                }
            }
        }
        true
    }
}

/// Legacy global custom-sound/voice setting. It is accepted when
/// reading older databases, API requests and exports, then migrated
/// to per-event [`EventSoundMode`] values; it is never serialized.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SoundVoiceMode {
    /// Custom sound replaces the tone; voice still speaks.
    #[default]
    Both,
    /// Custom sound only; the spoken announcement is suppressed
    /// for events with a custom sound (for recorded announcements).
    SoundOnly,
}

/// How one clock event sounds. The per-screen Sound and Voice
/// buttons remain master gates: tone/custom need Sound enabled on
/// that screen, voice needs Voice enabled.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum EventSoundMode {
    /// Silent for this event.
    Off,
    /// Built-in oscillator tone only.
    Tone,
    /// Automated spoken announcement only.
    Voice,
    /// Built-in tone plus automated voice. This was the behaviour
    /// before per-event modes, so it is the default.
    #[default]
    ToneVoice,
    /// Uploaded custom sound only (requires an assignment).
    Custom,
    /// Uploaded custom sound plus automated voice (requires an
    /// assignment).
    CustomVoice,
}

impl EventSoundMode {
    pub fn uses_custom(self) -> bool {
        matches!(self, Self::Custom | Self::CustomVoice)
    }
}

/// Per-event sound modes, keyed like [`SoundAssignments`].
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SoundModes {
    pub level_change: EventSoundMode,
    pub break_start: EventSoundMode,
    pub break_end: EventSoundMode,
    pub warning_60: EventSoundMode,
    pub warning_10: EventSoundMode,
    pub registration_closing: EventSoundMode,
    pub bubble: EventSoundMode,
    pub in_the_money: EventSoundMode,
    pub heads_up: EventSoundMode,
    pub hand_for_hand: EventSoundMode,
    pub winner: EventSoundMode,
}

impl SoundModes {
    pub fn iter(&self) -> [(&'static str, EventSoundMode); 11] {
        [
            ("level_change", self.level_change),
            ("break_start", self.break_start),
            ("break_end", self.break_end),
            ("warning_60", self.warning_60),
            ("warning_10", self.warning_10),
            ("registration_closing", self.registration_closing),
            ("bubble", self.bubble),
            ("in_the_money", self.in_the_money),
            ("heads_up", self.heads_up),
            ("hand_for_hand", self.hand_for_hand),
            ("winner", self.winner),
        ]
    }

    pub fn get(&self, event: &str) -> Option<EventSoundMode> {
        self.iter()
            .into_iter()
            .find_map(|(name, mode)| (name == event).then_some(mode))
    }

    pub fn set(&mut self, event: &str, mode: EventSoundMode) -> bool {
        let slot = match event {
            "level_change" => &mut self.level_change,
            "break_start" => &mut self.break_start,
            "break_end" => &mut self.break_end,
            "warning_60" => &mut self.warning_60,
            "warning_10" => &mut self.warning_10,
            "registration_closing" => &mut self.registration_closing,
            "bubble" => &mut self.bubble,
            "in_the_money" => &mut self.in_the_money,
            "heads_up" => &mut self.heads_up,
            "hand_for_hand" => &mut self.hand_for_hand,
            "winner" => &mut self.winner,
            _ => return false,
        };
        *slot = mode;
        true
    }

    /// Preserve the pre-mode audible behaviour exactly: an assigned
    /// custom sound replaced the tone and either spoke alongside
    /// (`both`) or played alone (`sound_only`); unassigned events
    /// could produce both tone and voice, subject to each screen's
    /// Sound/Voice opt-ins. The countdown warnings never had a
    /// spoken announcement, so an assigned warning migrates to
    /// `custom` even under `both` (switching it to `custom_voice`
    /// afterwards opts into spoken warnings).
    pub fn from_legacy(assignments: &SoundAssignments, legacy: SoundVoiceMode) -> Self {
        let mut modes = Self::default();
        for (event, assigned) in assignments.iter() {
            if assigned.is_some() {
                modes.set(
                    event,
                    match legacy {
                        SoundVoiceMode::Both if !matches!(event, "warning_60" | "warning_10") => {
                            EventSoundMode::CustomVoice
                        }
                        _ => EventSoundMode::Custom,
                    },
                );
            }
        }
        modes
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize)]
pub struct Options {
    pub progressive: bool,
    pub mystery: bool,
    /// Disposition of the bounty head on surrender-and-re-enter.
    /// Absent in older profiles/exports: defaults to the prize pool.
    /// (Pre-existing tournaments are migrated explicitly in
    /// `migrate_surrender_bounty` to preserve their old behaviour.)
    #[serde(default)]
    pub surrender_bounty: SurrenderBounty,
    pub mystery_prizes_cents: Vec<i64>,
    pub seats_per_table: usize,
    pub brand: String,
    pub theme: String,
    /// Clock display layout: "" / "hero" (default) or "broadcast".
    #[serde(default)]
    pub layout: String,
    pub accent: String,
    pub background: String,
    pub countdown: String,
    /// Empty strings use the display browser's regional defaults.
    pub locale: String,
    pub time_zone: String,
    pub time_format: String,
    pub hide_finish: bool,
    pub chips: Vec<Denomination>,
    /// Ask clock screens to enable spoken announcements. Each screen
    /// still needs one tap (browser autoplay rules) before it can speak.
    pub voice_announcements: bool,
    /// Default speech rate for announcements (0.5–2.0).
    #[serde(default = "default_voice_rate")]
    pub voice_rate: f64,
    /// Custom sounds per clock event (sound-library IDs).
    #[serde(default)]
    pub sounds: SoundAssignments,
    /// How each clock event sounds: off, tone, voice, tone+voice,
    /// custom, or custom+voice. Assignments in `sounds` are kept
    /// even when an event is switched away from a custom mode.
    #[serde(default)]
    pub sound_modes: SoundModes,
    /// Rotate the clock side panel (payouts / players / bounty leaders /
    /// tournament info) instead of showing payouts + players statically.
    #[serde(default = "default_true")]
    pub panels_enabled: bool,
    /// Seconds each rotating panel stays up.
    #[serde(default = "default_panel_interval")]
    pub panel_interval_secs: u64,
    /// Show the seat-lookup QR code (linking to the public
    /// `/seat/{id}` page) on the clock and dashboard. Only shown
    /// while automatic seating is on; absent in older
    /// profiles/exports, where it defaults on.
    #[serde(default = "default_true")]
    pub seat_qr_enabled: bool,
}

/// Deserialization shape for [`Options`], including the legacy
/// global `sound_voice_mode`. When `sound_modes` is absent, modes
/// are derived from assignments + the legacy setting (see
/// [`SoundModes::from_legacy`]); when present, they win and the
/// legacy field is ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct OptionsWire {
    progressive: bool,
    mystery: bool,
    surrender_bounty: SurrenderBounty,
    mystery_prizes_cents: Vec<i64>,
    seats_per_table: usize,
    brand: String,
    theme: String,
    layout: String,
    accent: String,
    background: String,
    countdown: String,
    locale: String,
    time_zone: String,
    time_format: String,
    hide_finish: bool,
    chips: Vec<Denomination>,
    voice_announcements: bool,
    #[serde(default = "default_voice_rate")]
    voice_rate: f64,
    sounds: SoundAssignments,
    sound_modes: Option<SoundModes>,
    sound_voice_mode: Option<SoundVoiceMode>,
    #[serde(default = "default_true")]
    panels_enabled: bool,
    #[serde(default = "default_panel_interval")]
    panel_interval_secs: u64,
    #[serde(default = "default_true")]
    seat_qr_enabled: bool,
}

// Keep the legacy input adapter separate from the serialized schema.
impl<'de> Deserialize<'de> for Options {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        OptionsWire::deserialize(deserializer).map(Self::from)
    }
}

impl From<OptionsWire> for Options {
    fn from(wire: OptionsWire) -> Self {
        let sound_modes = wire.sound_modes.unwrap_or_else(|| {
            SoundModes::from_legacy(&wire.sounds, wire.sound_voice_mode.unwrap_or_default())
        });
        Self {
            progressive: wire.progressive,
            mystery: wire.mystery,
            surrender_bounty: wire.surrender_bounty,
            mystery_prizes_cents: wire.mystery_prizes_cents,
            seats_per_table: wire.seats_per_table,
            brand: wire.brand,
            theme: wire.theme,
            layout: wire.layout,
            accent: wire.accent,
            background: wire.background,
            countdown: wire.countdown,
            locale: wire.locale,
            time_zone: wire.time_zone,
            time_format: wire.time_format,
            hide_finish: wire.hide_finish,
            chips: wire.chips,
            voice_announcements: wire.voice_announcements,
            voice_rate: wire.voice_rate,
            sounds: wire.sounds,
            sound_modes,
            panels_enabled: wire.panels_enabled,
            panel_interval_secs: wire.panel_interval_secs,
            seat_qr_enabled: wire.seat_qr_enabled,
        }
    }
}

fn default_voice_rate() -> f64 {
    1.0
}

fn default_true() -> bool {
    true
}

fn default_panel_interval() -> u64 {
    10
}

impl Default for Options {
    fn default() -> Self {
        Self {
            progressive: false,
            mystery: false,
            surrender_bounty: SurrenderBounty::PrizePool,
            mystery_prizes_cents: Vec::new(),
            seats_per_table: 0,
            brand: String::new(),
            theme: String::new(),
            layout: String::new(),
            accent: String::new(),
            background: String::new(),
            countdown: String::new(),
            locale: String::new(),
            time_zone: String::new(),
            time_format: String::new(),
            hide_finish: false,
            chips: Vec::new(),
            voice_announcements: false,
            voice_rate: default_voice_rate(),
            sounds: SoundAssignments::default(),
            sound_modes: SoundModes::default(),
            panels_enabled: true,
            panel_interval_secs: default_panel_interval(),
            seat_qr_enabled: true,
        }
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Denomination {
    pub value: i64,
    pub color: String,
    /// Remove after this play level, or keep in play when zero.
    pub remove_after: i64,
}

/// Settings shared by profiles and tournament snapshots.
#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize, bon::Builder)]
#[builder(on(_, default))]
pub struct Settings {
    pub options: Options,
    /// -1 closes at start, 0 is unlimited, positive values count play levels.
    pub registration_until_level: i64,
    #[builder(default = "NLHE".to_owned(), into)]
    pub game: String,
    #[builder(default = 10_000)]
    pub buyin_cents: i64,
    #[builder(default = 20_000)]
    pub starting_stack: i64,
    pub bounty_cents: i64,
    /// Portion of each buy-in / re-entry that goes to a promotions jackpot
    /// instead of the prize pool. 0 = none.
    pub promo_cents: i64,
    /// Portion of each buy-in / re-entry kept as a house fee instead
    /// of the prize pool. 0 = none. Like the promo slice it leaves
    /// the pool: finalize discards it and settle-up treats it as
    /// residual. Absent in exports from before house fees existed.
    #[serde(default)]
    pub house_fee_cents: i64,
    /// Portion of each buy-in / re-entry withheld as per-player
    /// event credit (toward a future main event) instead of the
    /// prize pool. 0 = off. Each funded entry accrues this amount
    /// to that player's event-credit balance. Absent in exports
    /// from before event credit existed.
    #[serde(default)]
    pub event_credit_cents: i64,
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
    #[builder(default = json!({"mode": "auto"}))]
    pub payout_structure: Value,
    #[builder(default = json!({"type": "sqrt", "base": 10, "participation": 1}))]
    pub points_formula: Value,
}

impl Default for Settings {
    fn default() -> Self {
        Self::builder().build()
    }
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub id: i64,
    pub name: String,
    pub notes: String,
    #[serde(flatten)]
    pub settings: Settings,
    pub levels: Vec<Level>,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Season {
    pub id: i64,
    pub name: String,
    pub starts_on: String,
    pub ends_on: String,
    pub points_formula: Option<Value>,
    pub best_n_results: i64,
}

#[cfg_attr(test, derive(ts_rs::TS))]
#[derive(Debug, Clone, Serialize, Deserialize)]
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
    /// Hand-for-hand mode: 0 = off, 1 = on (clock resumes when turned
    /// off), 2 = on (clock was already paused; stays paused).
    #[serde(default)]
    pub hand_for_hand: i64,
    /// Hands completed since hand-for-hand was turned on.
    #[serde(default)]
    pub h4h_hands: i64,
    /// Set when the clock had to snap after downtime/sleep (see
    /// state::advance_clock); empty = nothing to surface. Not part of
    /// the portable archive semantics: imports reset it.
    #[serde(default, skip_serializing)]
    pub clock_notice: String,
    pub created_at: i64,
    pub finished_at: Option<i64>,
}

// ---------------------------------------------------------------------------
// Row readers
// ---------------------------------------------------------------------------

const SETTINGS_COLS: &str = "game, buyin_cents, starting_stack, bounty_cents, promo_cents, \
    rebuy_enabled, rebuy_cost_cents, rebuy_chips, rebuy_max, rebuy_until_level, \
    reentry_enabled, reentry_cost_cents, reentry_chips, reentry_max, reentry_until_level, \
    addon_enabled, addon_cost_cents, addon_chips, payout_structure, points_formula, registration_until_level, options, house_fee_cents, event_credit_cents";

fn settings_from_row(row: &rusqlite::Row, offset: usize) -> rusqlite::Result<Settings> {
    let parse = |s: String| serde_json::from_str(&s).unwrap_or_else(|_| json!({}));
    Ok(Settings {
        options: serde_json::from_str(&row.get::<_, String>(offset + 21)?).map_err(|e| {
            rusqlite::Error::FromSqlConversionFailure(
                offset + 21,
                rusqlite::types::Type::Text,
                Box::new(e),
            )
        })?,
        registration_until_level: row.get(offset + 20)?,
        game: row.get(offset)?,
        buyin_cents: row.get(offset + 1)?,
        starting_stack: row.get(offset + 2)?,
        bounty_cents: row.get(offset + 3)?,
        promo_cents: row.get(offset + 4)?,
        rebuy_enabled: row.get::<_, i64>(offset + 5)? != 0,
        rebuy_cost_cents: row.get(offset + 6)?,
        rebuy_chips: row.get(offset + 7)?,
        rebuy_max: row.get(offset + 8)?,
        rebuy_until_level: row.get(offset + 9)?,
        reentry_enabled: row.get::<_, i64>(offset + 10)? != 0,
        reentry_cost_cents: row.get(offset + 11)?,
        reentry_chips: row.get(offset + 12)?,
        reentry_max: row.get(offset + 13)?,
        reentry_until_level: row.get(offset + 14)?,
        addon_enabled: row.get::<_, i64>(offset + 15)? != 0,
        addon_cost_cents: row.get(offset + 16)?,
        addon_chips: row.get(offset + 17)?,
        payout_structure: parse(row.get(offset + 18)?),
        points_formula: parse(row.get(offset + 19)?),
        // Appended last in SETTINGS_COLS so every earlier offset
        // (and the tournament row indices after the settings block,
        // shifted by exactly one) stays put.
        house_fee_cents: row.get(offset + 22)?,
        event_credit_cents: row.get(offset + 23)?,
    })
}

pub fn get_player(conn: &Connection, id: i64) -> Result<Option<Player>> {
    Ok(conn
        .query_row(
            &format!("SELECT {PLAYER_COLS} FROM players WHERE id=?1"),
            [id],
            player_from_row,
        )
        .optional()?)
}

pub const PLAYER_COLS: &str =
    "id,name,nickname,email,notes,payment_method,payment_handle,active,created_at,portable_id";
pub fn player_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Player> {
    Ok(Player {
        id: r.get(0)?,
        name: r.get(1)?,
        nickname: r.get(2)?,
        email: r.get(3)?,
        notes: r.get(4)?,
        payment_method: r.get(5)?,
        payment_handle: r.get(6)?,
        active: r.get::<_, i64>(7)? != 0,
        created_at: r.get(8)?,
        portable_id: r.get(9)?,
    })
}

pub fn list_players(conn: &Connection, include_inactive: bool) -> Result<Vec<Player>> {
    let filter = if include_inactive {
        ""
    } else {
        "WHERE active=1"
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {PLAYER_COLS} FROM players {filter} ORDER BY name"
    ))?;
    let rows = stmt.query_map([], player_from_row)?;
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

fn profile_from_row(r: &rusqlite::Row) -> rusqlite::Result<Profile> {
    Ok(Profile {
        id: r.get(0)?,
        name: r.get(1)?,
        notes: r.get(2)?,
        settings: settings_from_row(r, 3)?,
        levels: Vec::new(),
    })
}

pub fn get_profile(conn: &Connection, id: i64) -> Result<Option<Profile>> {
    let sql = format!("SELECT id, name, notes, {SETTINGS_COLS} FROM profiles WHERE id = ?1");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(r) => {
            let mut profile = profile_from_row(r)?;
            profile.levels = profile_levels(conn, id)?;
            Ok(Some(profile))
        }
        None => Ok(None),
    }
}

/// All profiles with levels in two queries total (was 1 + 2 per
/// profile — public/dashboard/export paths paid that under the lock).
pub fn list_profiles(conn: &Connection) -> Result<Vec<Profile>> {
    let sql = format!("SELECT id, name, notes, {SETTINGS_COLS} FROM profiles ORDER BY name");
    let mut stmt = conn.prepare(&sql)?;
    let mut profiles = stmt
        .query_map([], profile_from_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut stmt = conn.prepare(
        "SELECT profile_id, level_no, small_blind, big_blind, ante, duration_secs, is_break \
         FROM profile_levels ORDER BY profile_id, level_no",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            Level {
                level_no: r.get(1)?,
                small_blind: r.get(2)?,
                big_blind: r.get(3)?,
                ante: r.get(4)?,
                duration_secs: r.get(5)?,
                is_break: r.get::<_, i64>(6)? != 0,
            },
        ))
    })?;
    let mut by_id: std::collections::HashMap<i64, Vec<Level>> = Default::default();
    for row in rows {
        let (pid, level) = row?;
        by_id.entry(pid).or_default().push(level);
    }
    for profile in &mut profiles {
        profile.levels = by_id.remove(&profile.id).unwrap_or_default();
    }
    Ok(profiles)
}

fn season_from_row(r: &rusqlite::Row) -> rusqlite::Result<Season> {
    let pf: Option<String> = r.get(4)?;
    Ok(Season {
        id: r.get(0)?,
        name: r.get(1)?,
        starts_on: r.get(2)?,
        ends_on: r.get(3)?,
        points_formula: pf.and_then(|s| serde_json::from_str(&s).ok()),
        best_n_results: r.get(5)?,
    })
}

pub fn get_season(conn: &Connection, id: i64) -> Result<Option<Season>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, starts_on, ends_on, points_formula, best_n_results FROM seasons WHERE id = ?1",
    )?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(r) => Ok(Some(season_from_row(r)?)),
        None => Ok(None),
    }
}

pub fn list_seasons(conn: &Connection) -> Result<Vec<Season>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, starts_on, ends_on, points_formula, best_n_results \
         FROM seasons ORDER BY starts_on DESC, id DESC",
    )?;
    let rows = stmt.query_map([], season_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

fn tournament_from_row(r: &rusqlite::Row) -> rusqlite::Result<Tournament> {
    Ok(Tournament {
        id: r.get(0)?,
        profile_id: r.get(1)?,
        season_id: r.get(2)?,
        name: r.get(3)?,
        scheduled_at: r.get(4)?,
        status: r.get(5)?,
        settings: settings_from_row(r, 6)?,
        // Settings block is 24 columns (6..=29) since event_credit_cents
        // was appended to SETTINGS_COLS; the clock fields follow it.
        current_level: r.get(30)?,
        level_ends_at: r.get(31)?,
        paused_remaining_secs: r.get(32)?,
        created_at: r.get(33)?,
        finished_at: r.get(34)?,
        hand_for_hand: r.get(35)?,
        h4h_hands: r.get(36)?,
        clock_notice: r.get(37)?,
    })
}

const TOURNAMENT_COLS: &str = "id, profile_id, season_id, name, scheduled_at, status";

fn tournament_sql(where_clause: &str, order: &str) -> String {
    format!(
        "SELECT {TOURNAMENT_COLS}, {SETTINGS_COLS}, \
         current_level, level_ends_at, paused_remaining_secs, created_at, finished_at, \
         hand_for_hand, h4h_hands, clock_notice \
         FROM tournaments {where_clause} {order}"
    )
}

pub fn get_tournament(conn: &Connection, id: i64) -> Result<Option<Tournament>> {
    let sql = tournament_sql("WHERE id = ?1", "");
    let mut stmt = conn.prepare(&sql)?;
    let mut rows = stmt.query(params![id])?;
    match rows.next()? {
        Some(r) => Ok(Some(tournament_from_row(r)?)),
        None => Ok(None),
    }
}

/// One query for every tournament (was 1 + 1 per tournament).
pub fn list_tournaments(conn: &Connection) -> Result<Vec<Tournament>> {
    ordered_tournaments(conn, "")
}

pub fn dashboard_tournaments(conn: &Connection) -> Result<Vec<Tournament>> {
    ordered_tournaments(conn, "WHERE status IN ('running','paused','scheduled') OR id IN (
        SELECT id FROM tournaments WHERE status='finished' ORDER BY COALESCE(finished_at,created_at) DESC,id DESC LIMIT 8)")
}

fn ordered_tournaments(conn: &Connection, filter: &str) -> Result<Vec<Tournament>> {
    let sql = tournament_sql(
        filter,
        "ORDER BY CASE status WHEN 'running' THEN 0 WHEN 'paused' THEN 1 \
         WHEN 'scheduled' THEN 2 ELSE 3 END, \
         CASE WHEN status IN ('running','paused','scheduled') THEN scheduled_at END, \
         CASE WHEN status = 'finished' THEN COALESCE(finished_at, created_at) \
              WHEN status = 'cancelled' THEN created_at END DESC, id DESC",
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], tournament_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Only live tournaments, for the 250 ms clock engine: years of
/// finished events must not tax every tick.
pub fn list_live_tournaments(conn: &Connection) -> Result<Vec<Tournament>> {
    let sql = tournament_sql("WHERE status IN ('running', 'paused')", "ORDER BY id");
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], tournament_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// Pre-option tournaments keep the behaviour they started under:
/// fixed-bounty surrendered heads went to the winner, progressive
/// heads left play. Stamp that choice into their options JSON so an
/// in-flight (or finished) game never silently changes disposition.
/// Profiles are left unstamped: they only seed future tournaments,
/// which get the new prize-pool default.
///
/// Fixed-bounty surrender entries are backfilled with the exact head
/// value (the fixed bounty). Progressive surrendered heads were
/// never recorded and cannot be reconstructed exactly, so those rows
/// stay 0: in `removed` mode the displays/finalize match the old
/// behaviour, and switching such a tournament to another mode only
/// applies to surrenders recorded from then on.
fn migrate_surrender_bounty(conn: &Connection) -> Result<()> {
    let mut stmt = conn.prepare("SELECT id, options FROM tournaments")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    for (id, options) in rows {
        let mut value: Value = serde_json::from_str(&options).unwrap_or_else(|_| json!({}));
        let Some(obj) = value.as_object_mut() else {
            continue;
        };
        if obj.contains_key("surrender_bounty") {
            continue;
        }
        let progressive = obj
            .get("progressive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        obj.insert(
            "surrender_bounty".into(),
            json!(if progressive { "removed" } else { "winner" }),
        );
        conn.execute(
            "UPDATE tournaments SET options = ?1 WHERE id = ?2",
            params![value.to_string(), id],
        )?;
        if !progressive {
            conn.execute(
                "UPDATE entries SET surrendered_bounty_cents = \
                     (SELECT bounty_cents FROM tournaments WHERE id = ?1) \
                 WHERE tournament_id = ?1 AND kind = 'surrender' \
                   AND surrendered_bounty_cents = 0",
                params![id],
            )?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Built-in tournament templates
// ---------------------------------------------------------------------------

/// (small_blind, big_blind, ante, duration_secs, is_break)
type SeedLevel = (i64, i64, i64, i64, bool);

/// Standard 18-minute levels, with a big-blind ante from level 5.
fn standard_structure() -> Vec<SeedLevel> {
    let lvl = |sb: i64, bb: i64, ante: i64| (sb, bb, ante, 18 * 60, false);
    let short_break = (0, 0, 0, 5 * 60, true);
    vec![
        lvl(50, 100, 0),            // 1
        lvl(100, 200, 0),           // 2
        lvl(150, 300, 0),           // 3
        lvl(200, 400, 0),           // 4
        short_break,                // extra 5-min break (placeholder placement)
        lvl(300, 600, 600),         // 5  (BB ante from here: placeholder)
        lvl(400, 800, 800),         // 6
        lvl(500, 1000, 1000),       // 7
        (0, 0, 0, 15 * 60, true),   // first break, 15 min — re-entry closes after this
        lvl(600, 1200, 1200),       // 8
        lvl(800, 1600, 1600),       // 9
        lvl(1000, 2000, 2000),      // 10
        lvl(1500, 3000, 3000),      // 11
        short_break,                // extra 5-min break (placeholder placement)
        lvl(2000, 4000, 4000),      // 12
        lvl(3000, 6000, 6000),      // 13
        lvl(4000, 8000, 8000),      // 14
        (0, 0, 0, 10 * 60, true),   // break, 10 min
        lvl(5000, 10000, 10000),    // 15
        lvl(6000, 12000, 12000),    // 16
        lvl(8000, 16000, 16000),    // 17
        lvl(10000, 20000, 20000),   // 18
        lvl(15000, 30000, 30000),   // 19
        lvl(20000, 40000, 40000),   // 20
        lvl(25000, 50000, 50000),   // 21
        lvl(30000, 60000, 60000),   // 22
        lvl(40000, 80000, 80000),   // 23
        lvl(50000, 100000, 100000), // 24
    ]
}

/// Rotating-format structure: the standard blind ladder at
/// 15-minute levels with no mini-breaks — only the two full
/// breaks (15 minutes after level 7, 10 after level 14) remain.
fn rotating_structure() -> Vec<SeedLevel> {
    standard_structure()
        .into_iter()
        .filter(|&(_, _, _, dur, is_break)| !(is_break && dur == 5 * 60))
        .map(|(sb, bb, ante, dur, is_break)| {
            (sb, bb, ante, if is_break { dur } else { 15 * 60 }, is_break)
        })
        .collect()
}

/// Rotating $50/$100/$150 buy-in profiles: $5 of every buy-in
/// (and every re-entry) is withheld as per-player event credit
/// toward a future main event; the rest reaches the prize pool.
/// 15-minute levels, no mini-breaks. The stack, blind ladder,
/// ante-from-level-5 and re-entry-through-level-7 conventions
/// match the other stock profiles; only the buy-in rotates.
fn insert_event_credit_profiles(conn: &Connection) -> Result<()> {
    for (name, price, prize) in [
        ("NLHE $50 Event Credit", 5_000, "$45"),
        ("NLHE $100 Event Credit", 10_000, "$95"),
        ("NLHE $150 Event Credit", 15_000, "$145"),
    ] {
        let exists: i64 = conn.query_row(
            "SELECT COUNT(*) FROM profiles WHERE name=?1",
            params![name],
            |r| r.get(0),
        )?;
        if exists > 0 {
            continue;
        }
        let settings = Settings::builder()
            .game("NLHE")
            .buyin_cents(price)
            .starting_stack(25_000)
            .event_credit_cents(500)
            .reentry_enabled(true)
            .reentry_cost_cents(price)
            .reentry_chips(25_000)
            .reentry_until_level(7)
            .build();
        insert_profile(
            conn,
            name,
            &format!(
                "{prize} to the prize pool and $5 withheld as event credit \
                 per entry; every re-entry accrues another $5 of credit \
                 toward a future main event. 25,000 stack, 15-minute \
                 levels, no mini-breaks, re-entry through level 7."
            ),
            &settings,
            &rotating_structure(),
        )?;
    }
    Ok(())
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
         promo_cents, rebuy_enabled, rebuy_cost_cents, rebuy_chips, rebuy_max, rebuy_until_level, \
         reentry_enabled, reentry_cost_cents, reentry_chips, reentry_max, reentry_until_level, \
         addon_enabled, addon_cost_cents, addon_chips, payout_structure, points_formula, registration_until_level, options, house_fee_cents, event_credit_cents) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26)",
        params![
            name,
            notes,
            s.game,
            s.buyin_cents,
            s.starting_stack,
            s.bounty_cents,
            s.promo_cents,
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
            s.registration_until_level,
            serde_json::to_string(&s.options).unwrap_or_else(|_| "{}".into()),
            s.house_fee_cents,
            s.event_credit_cents,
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

// Upgrade stock schedules once. An edited level or break makes the whole
// schedule custom. Tournament snapshots are never touched.
fn upgrade_pot_limit_templates(conn: &Connection) -> Result<()> {
    if conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? >= 1 {
        return Ok(());
    }
    let original = standard_structure();
    let profiles = list_profiles(conn)?;
    for p in &profiles {
        if !matches!(
            (p.name.as_str(), p.settings.game.as_str()),
            ("PLO $100 Re-Entry" | "PLO $120 Bounty", "PLO") | ("Drawmaha $100", "Drawmaha")
        ) {
            continue;
        }
        if p.levels
            .iter()
            .map(|l| {
                (
                    l.small_blind,
                    l.big_blind,
                    l.ante,
                    l.duration_secs,
                    l.is_break,
                )
            })
            .eq(original.iter().copied())
        {
            conn.execute("UPDATE profile_levels SET small_blind=big_blind,ante=0 WHERE profile_id=?1 AND is_break=0",[p.id])?;
        }
    }
    if !profiles.iter().any(|p| p.name == "PLO5 $100") {
        insert_plo5(conn)?;
    }
    conn.pragma_update(None, "user_version", 1)?;
    Ok(())
}

fn pot_limit_structure() -> Vec<SeedLevel> {
    standard_structure()
        .into_iter()
        .map(|(_, bb, _, duration, is_break)| (bb, bb, 0, duration, is_break))
        .collect()
}

/// Holiday special: $100 = $37 prize pool + $24 progressive bounty +
/// $24 Twelve Hands + $10 Three Kings + $5 promotions. The three promo
/// slices ride in promo_cents ($39); only the $37 reaches the prize pool.
/// No antes; surrender-and-re-enter at the first break.
fn insert_christmas(conn: &Connection) -> Result<()> {
    let settings = Settings::builder()
        .game("NLHE")
        .buyin_cents(10_000)
        .starting_stack(25_000)
        .bounty_cents(2_400)
        .promo_cents(3_900)
        .reentry_enabled(true)
        .reentry_cost_cents(10_000)
        .reentry_chips(25_000)
        .reentry_until_level(7)
        .options(Options {
            progressive: true,
            ..Options::default()
        })
        .build();
    let no_antes: Vec<SeedLevel> = standard_structure()
        .into_iter()
        .map(|(sb, bb, _, dur, is_break)| (sb, bb, 0, dur, is_break))
        .collect();
    insert_profile(
        conn,
        "Christmas Progressive Bounty",
        "$100 buy-in: $37 to the prize pool, $24 progressive bounty, $24 Twelve Hands, \
         $10 Three Kings and $5 to promotions per entry. 25,000 stack, 18-minute levels, \
         no antes. Re-entry before the first break ends; at the break a player may \
         surrender their stack and re-enter fresh. Gift chip and mandatory straddle \
         are house rules and are not modelled.",
        &settings,
        &no_antes,
    )?;
    Ok(())
}

fn insert_plo5(conn: &Connection) -> Result<()> {
    let settings = Settings::builder()
        .game("PLO5")
        .starting_stack(25000)
        .reentry_enabled(true)
        .reentry_chips(25000)
        .reentry_cost_cents(10000)
        .reentry_until_level(7)
        .build();
    insert_profile(conn,"PLO5 $100","Five-card pot-limit Omaha. Equal blinds, no ante, 18-minute levels and re-entry through level 7.",&settings,&pot_limit_structure())?;
    Ok(())
}

// Name, game, buy-in cents, bounty cents, starting chips, description.
const DEFAULT_PROFILES: &[(&str, &str, i64, i64, i64, &str)] = &[
    (
        "NLHE $100 Re-Entry",
        "NLHE",
        10_000,
        0,
        25_000,
        "$95 to the prize pool and $5 to promotions per entry.",
    ),
    (
        "NLHE $120 Re-Entry",
        "NLHE",
        12_000,
        0,
        30_000,
        "$115 to the prize pool and $5 to promotions per entry.",
    ),
    (
        "NLHE $100 Bounty",
        "NLHE",
        10_000,
        2_500,
        25_000,
        "$70 to the prize pool, $25 bounty and $5 to promotions per entry.",
    ),
    (
        "PLO $100 Re-Entry",
        "PLO",
        10_000,
        0,
        25_000,
        "Pot-limit Omaha with equal blinds, no ante and $5 to promotions per entry.",
    ),
    (
        "PLO $120 Bounty",
        "PLO",
        12_000,
        3_000,
        30_000,
        "Pot-limit Omaha with equal blinds, no ante, a $30 bounty and $5 to promotions per entry.",
    ),
    (
        "Main Event $200",
        "NLHE",
        20_000,
        0,
        40_000,
        "Deep-stack hold’em with 40,000 chips and $5 to promotions per entry.",
    ),
    (
        "Drawmaha $100",
        "Drawmaha",
        10_000,
        0,
        25_000,
        "Split pot between Omaha and 2-7 triple draw. Equal blinds and no ante.",
    ),
];

// Older built-ins shared a three-letter club prefix in the name and notes.
// Match the stock metadata without changing tournament snapshots or schedules.
fn update_template_labels(conn: &Connection) -> Result<()> {
    for &(name, game, _, _, _, notes) in DEFAULT_PROFILES {
        conn.execute(
            "UPDATE profiles SET name=?1, notes=?2
             WHERE game=?3 AND (
                (name GLOB '[A-Z][A-Z][A-Z] ' || ?1
                 AND substr(notes,1,4)=substr(name,1,4)
                 AND notes LIKE '%Promotions Jackpot%No rebuys/add-ons.')
                OR (name=?1 AND game='Drawmaha' AND notes LIKE
                    'Drawmaha tournament (Omaha + 2-7 triple draw split). $100 buy-in, 25,000 stack, ___-style 18-min structure, re-entry through level 7. No promo deduction, no rebuys/add-ons.')
             )",
            params![name,notes,game],
        )?;
    }
    Ok(())
}

fn seed(conn: &Connection) -> Result<()> {
    let count: i64 = conn.query_row("SELECT COUNT(*) FROM profiles", [], |r| r.get(0))?;
    if count > 0 {
        return Ok(());
    }

    let standard = standard_structure();
    let pot_limit = pot_limit_structure();
    for &(name, game, price, bounty, stack, notes) in DEFAULT_PROFILES {
        let settings = Settings::builder()
            .game(game)
            .buyin_cents(price)
            .starting_stack(stack)
            .bounty_cents(bounty)
            .promo_cents(if game == "Drawmaha" { 0 } else { 500 })
            .reentry_enabled(true)
            .reentry_cost_cents(price)
            .reentry_chips(stack)
            .reentry_until_level(7)
            .build();
        let levels = if game == "NLHE" {
            &standard
        } else {
            &pot_limit
        };
        insert_profile(conn, name, notes, &settings, levels)?;
    }
    insert_plo5(conn)?;
    insert_event_credit_profiles(conn)?;
    insert_christmas(conn)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cash_seat_unique_indexes_are_migration_safe() {
        // Fresh database: the partial unique indexes exist and
        // reject a second active row / second player in a seat.
        let conn = open(":memory:").unwrap();
        conn.execute_batch(
            "INSERT INTO players(name, created_at) VALUES ('Ann', 1), ('Ben', 1);
             INSERT INTO cash_sessions(name, opened_at) VALUES ('Cash', 100);
             INSERT INTO cash_seats(session_id, player_id, seat_no, status, joined_at)
                 VALUES (1, 1, 1, 'seated', 110);",
        )
        .unwrap();
        assert!(conn
            .execute(
                "INSERT INTO cash_seats(session_id, player_id, seat_no, status, joined_at)
                 VALUES (1, 1, 2, 'seated', 120)",
                []
            )
            .is_err());
        assert!(conn
            .execute(
                "INSERT INTO cash_seats(session_id, player_id, seat_no, status, joined_at)
                 VALUES (1, 2, 1, 'seated', 120)",
                []
            )
            .is_err());
        // A left row frees both the player and the seat.
        conn.execute(
            "UPDATE cash_seats SET status='left', left_at=200 WHERE id=1",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO cash_seats(session_id, player_id, seat_no, status, joined_at)
                 VALUES (1, 1, 1, 'seated', 210)",
            [],
        )
        .unwrap();

        // A database that already contains duplicates (written
        // before the indexes existed) still opens; the index
        // lands once the duplicates are cleaned up.
        let dir = std::env::temp_dir().join(format!(
            "poker-clock-db-seat-index-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("poker-clock.db");
        let path = path.to_string_lossy().into_owned();
        {
            let conn = open(&path).unwrap();
            conn.execute_batch(
                "DROP INDEX idx_cash_seats_active_player;
                 DROP INDEX idx_cash_seats_seated_no;
                 INSERT INTO players(name, created_at) VALUES ('Ann', 1);
                 INSERT INTO cash_sessions(name, opened_at) VALUES ('Cash', 100);
                 INSERT INTO cash_seats(session_id, player_id, seat_no, status, joined_at)
                     VALUES (1, 1, 1, 'seated', 110), (1, 1, 1, 'seated', 120);",
            )
            .unwrap();
        }
        let conn = open(&path).unwrap();
        let indexes: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' \
                 AND name LIKE 'idx_cash_seats_%_player' OR name='idx_cash_seats_seated_no'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexes, 0, "duplicates block index creation, not startup");
        conn.execute("DELETE FROM cash_seats WHERE id=2", [])
            .unwrap();
        drop(conn);
        let conn = open(&path).unwrap();
        let indexes: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' \
                 AND name IN ('idx_cash_seats_active_player', 'idx_cash_seats_seated_no')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(indexes, 2, "indexes land after cleanup");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn database_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "poker-clock-db-perms-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("poker-clock.db");
        let path = path.to_string_lossy().into_owned();
        // A pre-existing world-readable database (created by an older
        // version under umask 022) is tightened on open, sidecars too.
        std::fs::write(&path, b"").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let conn = open(&path).unwrap();
        for suffix in ["", "-wal", "-shm"] {
            let sidecar = format!("{path}{suffix}");
            if let Ok(meta) = std::fs::metadata(&sidecar) {
                assert_eq!(
                    meta.permissions().mode() & 0o777,
                    0o600,
                    "{sidecar} must be owner-only"
                );
            }
        }
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn surrender_bounty_migration_preserves_legacy_tournaments() {
        let conn = open(":memory:").unwrap();
        // Pre-option tournaments: fixed (no progressive flag) and
        // progressive, each with a surrender entry already recorded.
        for (name, options) in [("Fixed", "{}"), ("Progressive", "{\"progressive\":true}")] {
            conn.execute(
                "INSERT INTO tournaments (name, bounty_cents, options, created_at) \
                 VALUES (?1, 2500, ?2, 1)",
                params![name, options],
            )
            .unwrap();
            let tid = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO players (name, created_at) VALUES (?1, 1)",
                params![name],
            )
            .unwrap();
            let pid = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO entries (tournament_id, player_id, kind, amount_cents, chips, created_at) \
                 VALUES (?1, ?2, 'surrender', 10000, 0, 1)",
                params![tid, pid],
            )
            .unwrap();
        }
        migrate_surrender_bounty(&conn).unwrap();
        let tournaments = list_tournaments(&conn).unwrap();
        let fixed = tournaments.iter().find(|t| t.name == "Fixed").unwrap();
        let progressive = tournaments
            .iter()
            .find(|t| t.name == "Progressive")
            .unwrap();
        // Legacy behaviour preserved, not the new prize-pool default.
        assert_eq!(
            fixed.settings.options.surrender_bounty,
            SurrenderBounty::Winner
        );
        assert_eq!(
            progressive.settings.options.surrender_bounty,
            SurrenderBounty::Removed
        );
        // Fixed surrender backfilled exactly; progressive head was
        // never recorded and stays 0.
        let backfilled: Vec<i64> = {
            let mut stmt = conn
                .prepare("SELECT surrendered_bounty_cents FROM entries ORDER BY tournament_id")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(backfilled, [2500, 0]);
        // Idempotent: a second run changes nothing.
        migrate_surrender_bounty(&conn).unwrap();
        assert_eq!(
            list_tournaments(&conn)
                .unwrap()
                .iter()
                .find(|t| t.name == "Fixed")
                .unwrap()
                .settings
                .options
                .surrender_bounty,
            SurrenderBounty::Winner
        );
    }

    #[test]
    fn seed_profiles_match_defaults() {
        let conn = open(":memory:").unwrap();
        let profiles = list_profiles(&conn).unwrap();
        let by_name = |name: &str| {
            profiles
                .iter()
                .find(|p| p.name == name)
                .unwrap_or_else(|| panic!("missing seed profile {name}"))
        };

        // (name, game, buyin, bounty, promo, event credit, stack)
        let expected = [
            ("NLHE $100 Re-Entry", "NLHE", 10_000, 0, 500, 0, 25_000),
            ("NLHE $120 Re-Entry", "NLHE", 12_000, 0, 500, 0, 30_000),
            ("NLHE $100 Bounty", "NLHE", 10_000, 2_500, 500, 0, 25_000),
            ("PLO $100 Re-Entry", "PLO", 10_000, 0, 500, 0, 25_000),
            ("PLO $120 Bounty", "PLO", 12_000, 3_000, 500, 0, 30_000),
            ("Main Event $200", "NLHE", 20_000, 0, 500, 0, 40_000),
            ("Drawmaha $100", "Drawmaha", 10_000, 0, 0, 0, 25_000),
            ("PLO5 $100", "PLO5", 10_000, 0, 0, 0, 25_000),
            // $37 prize + $24 PKO bounty + $39 promos (24+10+5) = $100.
            (
                "Christmas Progressive Bounty",
                "NLHE",
                10_000,
                2_400,
                3_900,
                0,
                25_000,
            ),
            // Rotating format: $5 of every entry withheld as
            // event credit, no promo slice.
            ("NLHE $50 Event Credit", "NLHE", 5_000, 0, 0, 500, 25_000),
            ("NLHE $100 Event Credit", "NLHE", 10_000, 0, 0, 500, 25_000),
            ("NLHE $150 Event Credit", "NLHE", 15_000, 0, 0, 500, 25_000),
        ];
        assert_eq!(profiles.len(), expected.len());
        // Seeded profiles default surrendered bounties to the prize pool.
        assert!(profiles
            .iter()
            .all(|p| p.settings.options.surrender_bounty == SurrenderBounty::PrizePool));
        for (name, game, buyin, bounty, promo, event_credit, stack) in expected {
            let p = by_name(name);
            let s = &p.settings;
            if matches!(game, "PLO" | "PLO5" | "Drawmaha") {
                assert!(p
                    .levels
                    .iter()
                    .filter(|l| !l.is_break)
                    .all(|l| l.small_blind == l.big_blind && l.ante == 0));
                assert_eq!(p.levels[0].small_blind, 100);
            } else if name == "Christmas Progressive Bounty" {
                assert_eq!(p.levels[0].small_blind, 50);
                assert!(p.levels.iter().all(|l| l.ante == 0), "no antes");
                assert!(s.options.progressive, "progressive bounty");
            } else {
                assert_eq!(p.levels[0].small_blind, 50);
                assert!(p.levels.iter().any(|l| l.ante > 0));
            }
            assert_eq!(s.game, game, "{name} game");
            assert_eq!(s.buyin_cents, buyin, "{name} buyin");
            assert_eq!(s.bounty_cents, bounty, "{name} bounty");
            assert_eq!(s.promo_cents, promo, "{name} promo");
            assert_eq!(s.event_credit_cents, event_credit, "{name} event credit");
            assert_eq!(s.starting_stack, stack, "{name} stack");
            // Default re-entry rules: full buy-in, fresh stack, through L7.
            assert!(s.reentry_enabled, "{name} re-entry enabled");
            assert_eq!(s.reentry_cost_cents, buyin, "{name} re-entry cost");
            assert_eq!(s.reentry_chips, stack, "{name} re-entry chips");
            assert_eq!(s.reentry_until_level, 7, "{name} re-entry window");
            assert!(!s.rebuy_enabled, "{name} no rebuys");
            assert!(!s.addon_enabled, "{name} no add-ons");
        }
        // Rotating presets: 15-minute play levels, no 5-minute
        // mini-breaks, full breaks retained (15 after L7, 10
        // after L14 in the standard ladder).
        for name in [
            "NLHE $50 Event Credit",
            "NLHE $100 Event Credit",
            "NLHE $150 Event Credit",
        ] {
            let p = by_name(name);
            assert!(
                p.levels
                    .iter()
                    .filter(|l| !l.is_break)
                    .all(|l| l.duration_secs == 15 * 60),
                "{name} 15-minute levels"
            );
            let breaks: Vec<i64> = p
                .levels
                .iter()
                .filter(|l| l.is_break)
                .map(|l| l.duration_secs)
                .collect();
            assert_eq!(breaks, [15 * 60, 10 * 60], "{name} full breaks only");
        }
    }

    #[test]
    fn event_credit_profiles_added_once_to_existing_db() {
        // Simulate a pre-feature database: seeded, then the
        // rotating profiles removed and the version rewound.
        // (open_with_modules on :memory: cannot be reopened, so
        // drive the same steps the version gate runs.)
        let conn = open(":memory:").unwrap();
        conn.execute(
            "UPDATE profiles SET buyin_cents=12345 WHERE name='NLHE $100 Re-Entry'",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM profiles WHERE name LIKE '%Event Credit'", [])
            .unwrap();
        insert_event_credit_profiles(&conn).unwrap();
        let profiles = list_profiles(&conn).unwrap();
        assert_eq!(
            profiles
                .iter()
                .filter(|p| p.settings.event_credit_cents == 500)
                .count(),
            3
        );
        // Saved profiles are untouched by the addition.
        assert_eq!(
            profiles
                .iter()
                .find(|p| p.name == "NLHE $100 Re-Entry")
                .unwrap()
                .settings
                .buyin_cents,
            12_345
        );
        // Idempotent by name: a second run adds nothing, and a
        // deleted preset is only re-added by an explicit call —
        // the user_version gate means startup never re-runs it.
        insert_event_credit_profiles(&conn).unwrap();
        assert_eq!(list_profiles(&conn).unwrap().len(), profiles.len());
    }

    #[test]
    fn credit_tables_only_created_when_module_enabled() {
        let tables = |conn: &Connection, like: &str| -> Vec<String> {
            let mut stmt = conn
                .prepare(
                    "SELECT name FROM sqlite_master WHERE type='table'                      AND name LIKE ?1 ORDER BY name",
                )
                .unwrap();
            stmt.query_map([like], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        // Fresh DB, credit off (cash on by default): no credit
        // tables, cash tables present.
        let conn = Connection::open_in_memory().unwrap();
        migrate(
            &conn,
            crate::modules::Modules {
                credit: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(tables(&conn, "credit_%").is_empty());
        assert_eq!(tables(&conn, "cash_%").len(), 4);
        // Enabling later creates them; data then survives a
        // disabled run (tables are never dropped).
        migrate(
            &conn,
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(tables(&conn, "credit_%").len(), 3);
        conn.execute(
            "INSERT INTO credit_settings(id, settings) VALUES (1, '{}')",
            [],
        )
        .unwrap();
        migrate(
            &conn,
            crate::modules::Modules {
                credit: false,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(tables(&conn, "credit_%").len(), 3);
        let kept: i64 = conn
            .query_row("SELECT COUNT(*) FROM credit_settings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 1);
    }

    #[test]
    fn settlements_table_follows_source_modules_and_payment_columns_migrate() {
        let has_settlements = |conn: &Connection| -> bool {
            conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='settlements'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
                == 1
        };
        // Neither source module: no settlements table. Either one
        // alone (cash-only or tournaments-only) creates it, and
        // turning both off afterwards never drops it.
        let conn = Connection::open_in_memory().unwrap();
        let off = crate::modules::Modules {
            tournaments: false,
            cash: false,
            ..Default::default()
        };
        migrate(&conn, off).unwrap();
        assert!(!has_settlements(&conn));
        migrate(
            &conn,
            crate::modules::Modules {
                tournaments: false,
                cash: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert!(has_settlements(&conn), "cash alone needs settle-up");
        migrate(&conn, off).unwrap();
        assert!(has_settlements(&conn), "never dropped on disable");

        // A pre-settle-up players table gains the payment columns
        // with empty defaults, existing rows intact.
        let old = Connection::open_in_memory().unwrap();
        old.execute_batch(
            "CREATE TABLE players (id INTEGER PRIMARY KEY AUTOINCREMENT, \
             name TEXT NOT NULL, nickname TEXT NOT NULL DEFAULT '', \
             email TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '', \
             active INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL); \
             INSERT INTO players(name, created_at) VALUES ('Ann', 1);",
        )
        .unwrap();
        migrate(&old, crate::modules::Modules::default()).unwrap();
        let ann = get_player(&old, 1).unwrap().unwrap();
        assert_eq!(ann.payment_method, "");
        assert_eq!(ann.payment_handle, "");
    }

    #[test]
    fn legacy_mixed_settlements_rekey_to_tournament_once() {
        // Pre-aggregate mixed rows were keyed by cash session
        // with no tournament stamp. Migration moves linked rows
        // to their tournament, stamps unlinked rows inert
        // (tournament_id = 0), backfills checklist headers, and
        // never reinterprets rows on a later start.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE cash_sessions (
                 id INTEGER PRIMARY KEY, tournament_id INTEGER);
             INSERT INTO cash_sessions VALUES (10, 7), (11, NULL);
             CREATE TABLE settlements (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 source_kind TEXT NOT NULL, source_id INTEGER NOT NULL,
                 mode TEXT NOT NULL DEFAULT 'minimised',
                 host_player_id INTEGER,
                 absorb_residual INTEGER NOT NULL DEFAULT 0,
                 from_player_id INTEGER NOT NULL,
                 to_player_id INTEGER NOT NULL,
                 amount_cents INTEGER NOT NULL,
                 paid_at INTEGER, credit_recorded_at INTEGER,
                 created_at INTEGER NOT NULL);
             INSERT INTO settlements(source_kind, source_id, from_player_id,
                 to_player_id, amount_cents, paid_at, created_at) VALUES
                 ('mixed', 10, 1, 2, 5000, 100, 90),
                 ('mixed', 11, 1, 2, 3000, NULL, 91),
                 ('cash', 10, 2, 1, 1000, NULL, 92);",
        )
        .unwrap();
        migrate(&conn, crate::modules::Modules::default()).unwrap();
        let rows: Vec<(String, i64, Option<i64>)> = conn
            .prepare(
                "SELECT source_kind, source_id, tournament_id                  FROM settlements ORDER BY id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("mixed".to_string(), 7, Some(7)),
                ("mixed".to_string(), 11, Some(0)),
                ("cash".to_string(), 10, None),
            ]
        );
        let headers: i64 = conn
            .query_row("SELECT COUNT(*) FROM settlement_checklists", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(headers, 3, "headers backfilled for legacy rows");
        // Linking the previously unlinked session afterwards
        // must not resurrect its inert row under the new
        // tournament on the next start.
        conn.execute("UPDATE cash_sessions SET tournament_id=9 WHERE id=11", [])
            .unwrap();
        migrate(&conn, crate::modules::Modules::default()).unwrap();
        let (source_id, tournament_id): (i64, Option<i64>) = conn
            .query_row(
                "SELECT source_id, tournament_id FROM settlements WHERE id=2",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((source_id, tournament_id), (11, Some(0)));
        let headers: i64 = conn
            .query_row("SELECT COUNT(*) FROM settlement_checklists", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(headers, 3, "backfill is idempotent");
    }

    #[test]
    fn cash_gap_and_edit_audit_columns_migrate_onto_old_tables() {
        // Cash tables from before closed-gap accounting and the
        // entry edit audit trail: gap defaults to 0, edit fields
        // start NULL (unedited), existing rows survive.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE cash_sessions (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL,
                 opened_at INTEGER NOT NULL
             );
             INSERT INTO cash_sessions(name, opened_at) VALUES ('Friday', 1);
             CREATE TABLE cash_entries (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 session_id INTEGER NOT NULL,
                 player_id INTEGER NOT NULL,
                 kind TEXT NOT NULL,
                 amount_cents INTEGER NOT NULL,
                 created_at INTEGER NOT NULL
             );
             INSERT INTO cash_entries(session_id, player_id, kind, amount_cents, created_at)
             VALUES (1, 1, 'buyin', 10000, 2);",
        )
        .unwrap();
        migrate(&conn, crate::modules::Modules::default()).unwrap();
        let gap: i64 = conn
            .query_row(
                "SELECT closed_gap_secs FROM cash_sessions WHERE id=1",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(gap, 0, "old session has no closed gap");
        let portable_id = || {
            conn.query_row(
                "SELECT portable_id FROM cash_sessions WHERE id=1",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
        };
        let id = portable_id();
        assert_eq!(id.len(), 32);
        migrate(&conn, crate::modules::Modules::default()).unwrap();
        assert_eq!(portable_id(), id);
        let (edited_at, original): (Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT edited_at, original_amount_cents FROM cash_entries WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (edited_at, original),
            (None, None),
            "old entry reads unedited"
        );
        // Idempotent on a second start.
        migrate(&conn, crate::modules::Modules::default()).unwrap();
    }

    #[test]
    fn cash_session_season_column_migrates_onto_old_table() {
        // A cash_sessions table from before the season link: the
        // column arrives nullable, existing rows read as unlinked,
        // and deleting a season unlinks rather than cascading.
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE cash_sessions (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL,
                 stakes_label TEXT NOT NULL DEFAULT '',
                 small_blind_cents INTEGER NOT NULL DEFAULT 0,
                 big_blind_cents INTEGER NOT NULL DEFAULT 0,
                 min_buyin_cents INTEGER NOT NULL DEFAULT 0,
                 max_buyin_cents INTEGER NOT NULL DEFAULT 0,
                 seats INTEGER NOT NULL DEFAULT 9,
                 status TEXT NOT NULL DEFAULT 'open',
                 tournament_id INTEGER,
                 opened_at INTEGER NOT NULL,
                 closed_at INTEGER,
                 counted_chips_cents INTEGER,
                 close_discrepancy_cents INTEGER,
                 notes TEXT NOT NULL DEFAULT ''
             );
             INSERT INTO cash_sessions(name, opened_at) VALUES ('Friday', 1);",
        )
        .unwrap();
        migrate(&conn, crate::modules::Modules::default()).unwrap();
        let season_id: Option<i64> = conn
            .query_row("SELECT season_id FROM cash_sessions WHERE id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(season_id, None, "old session starts unlinked");
        conn.execute("INSERT INTO seasons(name) VALUES ('Winter')", [])
            .unwrap();
        conn.execute("UPDATE cash_sessions SET season_id=1 WHERE id=1", [])
            .unwrap();
        conn.execute("DELETE FROM seasons WHERE id=1", []).unwrap();
        let season_id: Option<i64> = conn
            .query_row("SELECT season_id FROM cash_sessions WHERE id=1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(season_id, None, "deleting the season unlinks the session");
        let kept: i64 = conn
            .query_row("SELECT COUNT(*) FROM cash_sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, 1, "the session itself survives");
    }

    #[test]
    fn legacy_template_labels_preserve_custom_notes_and_levels() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(
            &conn,
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
        )
        .unwrap();
        let levels = standard_structure();
        let settings = Settings::default();
        let stock = insert_profile(
            &conn,
            "ABC NLHE $100 Re-Entry",
            "ABC Saturday tournament, $5 Promotions Jackpot. No rebuys/add-ons.",
            &settings,
            &levels,
        )
        .unwrap();
        let custom = insert_profile(
            &conn,
            "ABC NLHE $100 Bounty",
            "My custom notes",
            &settings,
            &levels,
        )
        .unwrap();
        update_template_labels(&conn).unwrap();
        let profile = get_profile(&conn, stock).unwrap().unwrap();
        assert_eq!(profile.name, "NLHE $100 Re-Entry");
        assert_eq!(profile.notes, DEFAULT_PROFILES[0].5);
        assert_eq!(profile.levels.len(), levels.len());
        let unchanged = get_profile(&conn, custom).unwrap().unwrap();
        assert_eq!(unchanged.name, "ABC NLHE $100 Bounty");
        assert_eq!(unchanged.notes, "My custom notes");
    }

    #[test]
    fn upgrade_converts_only_original_schedules_once() {
        let conn = Connection::open_in_memory().unwrap();
        migrate(
            &conn,
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
        )
        .unwrap();
        let settings = Settings::builder().game("PLO").build();
        let mut levels = standard_structure();
        let stock = insert_profile(&conn, "PLO $100 Re-Entry", "", &settings, &levels).unwrap();
        levels[0].3 = 900;
        let custom = insert_profile(&conn, "PLO $120 Bounty", "", &settings, &levels).unwrap();
        upgrade_pot_limit_templates(&conn).unwrap();
        assert_eq!(profile_levels(&conn, stock).unwrap()[0].small_blind, 100);
        assert_eq!(profile_levels(&conn, custom).unwrap()[0].small_blind, 50);
        upgrade_pot_limit_templates(&conn).unwrap();
        assert_eq!(list_profiles(&conn).unwrap().len(), 3);
    }

    #[test]
    fn standard_structure_shape() {
        let levels = standard_structure();
        let play: Vec<&SeedLevel> = levels.iter().filter(|l| !l.4).collect();
        // 18-minute levels starting 50/100.
        assert!(play.iter().all(|l| l.3 == 18 * 60));
        assert_eq!((play[0].0, play[0].1), (50, 100));
        // First real break: 15 minutes, immediately after play level 7.
        let break_idx = levels
            .iter()
            .position(|l| l.4 && l.3 == 15 * 60)
            .expect("15-min first break");
        let play_before = levels[..break_idx].iter().filter(|l| !l.4).count();
        assert_eq!(play_before, 7);
        // Blinds strictly increase across play levels.
        assert!(play.windows(2).all(|w| w[1].1 > w[0].1));
    }

    #[test]
    fn legacy_sound_options_migrate_to_per_event_modes() {
        let both: Options = serde_json::from_value(json!({
            "sounds": {"level_change": 7, "winner": null, "warning_60": 7},
            "sound_voice_mode": "both"
        }))
        .unwrap();
        assert_eq!(both.sound_modes.level_change, EventSoundMode::CustomVoice);
        assert_eq!(both.sound_modes.winner, EventSoundMode::ToneVoice);
        // Warnings never spoke, so both still migrates them to custom.
        assert_eq!(both.sound_modes.warning_60, EventSoundMode::Custom);
        assert_eq!(both.sound_modes.bubble, EventSoundMode::ToneVoice);

        let sound_only: Options = serde_json::from_value(json!({
            "sounds": {"level_change": 7},
            "sound_voice_mode": "sound_only"
        }))
        .unwrap();
        assert_eq!(sound_only.sound_modes.level_change, EventSoundMode::Custom);
        assert_eq!(sound_only.sound_modes.winner, EventSoundMode::ToneVoice);

        // No legacy field at all (pre-custom-sounds): assigned events
        // get the old default, unassigned events tone+voice.
        let older: Options = serde_json::from_value(json!({"sounds": {"bubble": 3}})).unwrap();
        assert_eq!(older.sound_modes.bubble, EventSoundMode::CustomVoice);
        assert_eq!(older.sound_modes.level_change, EventSoundMode::ToneVoice);

        // Explicit modes win over a legacy field sent alongside, and
        // serialization carries modes only.
        let explicit: Options = serde_json::from_value(json!({
            "sounds": {"level_change": 7},
            "sound_modes": {"level_change": "voice", "winner": "off"},
            "sound_voice_mode": "sound_only"
        }))
        .unwrap();
        assert_eq!(explicit.sound_modes.level_change, EventSoundMode::Voice);
        assert_eq!(explicit.sound_modes.winner, EventSoundMode::Off);
        assert_eq!(explicit.sound_modes.bubble, EventSoundMode::ToneVoice);
        let serialized = serde_json::to_value(&explicit).unwrap();
        assert_eq!(serialized["sound_modes"]["level_change"], "voice");
        assert!(serialized.get("sound_voice_mode").is_none());

        // Unknown events / modes are rejected, not defaulted.
        assert!(
            serde_json::from_value::<Options>(json!({"sound_modes": {"nope": "tone"}})).is_err()
        );
        assert!(
            serde_json::from_value::<Options>(json!({"sound_modes": {"winner": "airhorn"}}))
                .is_err()
        );
    }

    #[test]
    fn migrate_adds_promo_and_house_fee_cents_to_old_db() {
        // Simulate a pre-promo database: profiles/tournaments without the
        // promo_cents column, then run migrate().
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE profiles (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
             CREATE TABLE tournaments (id INTEGER PRIMARY KEY, name TEXT NOT NULL, status TEXT, finished_at INTEGER, created_at INTEGER);
             INSERT INTO profiles (name) VALUES ('old profile');",
        )
        .unwrap();
        migrate(
            &conn,
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
        )
        .unwrap();
        for table in ["profiles", "tournaments"] {
            let mut stmt = conn
                .prepare(&format!("PRAGMA table_info({table})"))
                .unwrap();
            let names: Vec<String> = stmt
                .query_map([], |r| r.get::<_, String>(1))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap();
            assert!(names.iter().any(|n| n == "registration_until_level"));
            assert!(
                names.iter().any(|n| n == "promo_cents"),
                "{table} should gain promo_cents"
            );
            assert!(
                names.iter().any(|n| n == "house_fee_cents"),
                "{table} should gain house_fee_cents"
            );
        }
        // Existing rows default to no promo/house-fee deduction; migrate is idempotent.
        let promo: i64 = conn
            .query_row(
                "SELECT promo_cents FROM profiles WHERE name='old profile'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(promo, 0);
        let house: i64 = conn
            .query_row(
                "SELECT house_fee_cents FROM profiles WHERE name='old profile'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(house, 0);
        migrate(
            &conn,
            crate::modules::Modules {
                credit: true,
                ..Default::default()
            },
        )
        .unwrap();
    }
}
