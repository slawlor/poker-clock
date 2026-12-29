# Data and backups

All Poker Clock data lives in one SQLite database file. Use a **SQLite backup** to preserve everything (including game nights, RSVPs, promotion journals, drawer counts, and cash correction history); use **JSON export/import** to move or merge records between installations.

> **Warning:** Backups and exports contain private player data (emails, notes, payment handles, and credit ledgers when enabled). Store and share them privately.

- [What lives where](#what-lives-where)
- [Back up the whole bundle](#back-up-the-whole-bundle)
- [Restore a bundle](#restore-a-bundle)
- [REST API and Swagger UI](#rest-api-and-swagger-ui)
- [JSON export](#json-export)
- [Import from another system](#import-from-another-system)
- [JSON import](#json-import)
- [CSV downloads and the structure sheet](#csv-downloads-and-the-structure-sheet)
- [Moving to a new machine](#moving-to-a-new-machine)
- [Docker volumes](#docker-volumes)
- [Database upgrades](#database-upgrades)
- [Deleting data](#deleting-data)

## What lives where

| File | Contents |
| --- | --- |
| `poker-clock.db` (`--database-path` / `DATABASE_PATH`) | SQLite database: players, profiles, seasons, tournaments, cash games, promotions, event credit, host credit, logo, sounds, sessions |
| `<database>.secret` | Key for the admin-PIN verifier; back up to keep logins valid across restores, or delete to sign every device out |
| `tls/` next to DB (`--tls-dir`) | Self-signed TLS certificate and key |
| `<database>-wal`, `<database>-shm` | Live SQLite WAL sidecars; do not copy or delete manually |

Database, `.secret`, and TLS keys stay owner-only (`0600` on Unix). Symlinked database paths resolve to the real file so locks and sidecars sit beside it. See [Where things live, per operating system](04-running-as-a-service.md#where-things-live-per-operating-system) for service paths.

## Back up the whole bundle

```sh
poker-clock backup                  # creates ./poker-clock-backup-<timestamp>
poker-clock backup /path/to/bundle  # custom directory (must not exist yet)
```

Safe to run **while the server is running** — it takes a consistent SQLite snapshot plus `<database>.secret`, `tls/` (dereferencing symlinked certs/keys), and `MANIFEST.txt`. Pass `--config` or `--database-path` to target a specific install. Ephemeral (`--ephemeral`) databases cannot be backed up; export JSON instead.

## Restore a bundle

Stop the server first (`poker-clock service stop` for services — restore refuses while the instance lock is held):

```sh
poker-clock restore /path/to/bundle            # fresh target path
poker-clock restore /path/to/bundle --force    # overwrite existing database
```

> **Warning:** `--force` overwrites the existing database. Back up the current database first if you may need it.

Safety checks:

- Refuses mismatched PIN secrets (bundle without secret over an existing secret) unless `--force` removes the old secret so everyone logs in fresh.
- Refuses partial TLS pairs (cert without key or vice versa).
- Replaces files atomically without following symlinks and removes stale WAL sidecars.

See [Backups and restores](04-running-as-a-service.md#backups-and-restores).

## REST API and Swagger UI

Open **Admin → REST API** (`/admin/api/`) for bundled Swagger UI, or download the OpenAPI 3.0.3 spec from `GET /api/openapi.json`. **Try it out** mutates the live database. To practice safely on a disposable local server:

```sh
poker-clock run --no-config --ephemeral --bind 127.0.0.1 --port 3100 --no-mdns
```

### Sign in from a script

Target the main origin (the read-only TV port rejects admin requests). Omit the login step and `-b "$jar"` if no PIN is set:

```bash
BASE=http://127.0.0.1:3100
jar=$(mktemp)
trap 'rm -f "$jar"' EXIT
read -rsp 'Admin PIN: ' pin
printf '\n'
printf '%s' "$pin" | jq -Rs '{pin: .}' |
  curl --fail-with-body -c "$jar" --json @- "$BASE/admin/login"
unset pin
curl --fail-with-body -b "$jar" "$BASE/api/openapi.json" -o poker-clock.openapi.json
curl --fail-with-body -b "$jar" "$BASE/api/players?all=1"
```

Treat the cookie jar like a password and sign out with `POST /admin/logout` when finished. Common errors: `401` (sign in), `403` (cross-origin browser request), `404` (missing record or disabled module).

### Manage a game programmatically

1. Fetch templates via `GET /api/profiles`, create an event via `POST /api/tournaments` (`profile_id`, optional overrides), and keep `tournament.id`.
2. Register players via `POST /api/tournaments/{id}/register` (`{"player_id": 17}`), or check in via `POST /api/tournaments/{id}/desk` (`{"action": "checkin", ...}`).
3. Start the clock via `POST /api/tournaments/{id}/clock` (`{"action": "start"}`); read state via `GET /api/tournaments/{id}/state` or stream updates via WebSocket `/ws/tournaments/{id}`.
4. After finalizing, manage [Cash payouts](05-tournaments.md#cash-payouts) via `GET` / `PUT /api/tournaments/{id}/payouts` using each row's `revision`.

Money is integer cents and durations are seconds. Live credit transactions use positive magnitudes for borrows/withdrawals; [starter credit](#credit-migration) uses signed amounts. On `409` with `requires_confirmation: true`, review `warnings` before retrying with `confirm: true`.

### Choose a data transfer method

| Goal | Method |
| --- | --- |
| Simple player roster | [Player CSV](07-players-and-seasons.md#player-csv-import-and-export) |
| Migrate players, templates, seasons, or opening credit from another app | [Starter JSON](#import-from-another-system) |
| Move or merge Poker Clock archives | [JSON export](#json-export) / [JSON import](#json-import) |
| Full exact backup/recovery (including game nights, drawer, promotions, migration keys) | [Backup](#back-up-the-whole-bundle) / [Restore](#restore-a-bundle) |

## JSON export

Open **Admin → Import & export** (`/admin/data`), choose a scope, and click **Download JSON** (or script `GET /api/data/export?scope=<scope>[&id=<id>]`):

| Scope | Contents |
| --- | --- |
| `all` | All enabled modules' data: players (with payment handles), seasons, templates, tournaments (with full history and per-entry event credit), all event-credit adjustments, club logo, sound library, cash sessions/seats/entries, settle-up checklists, and host credit (when enabled). Excludes game nights, drawer counts, cash edit history, and promotions. |
| `players` | Roster (including inactive) plus host credit when enabled. No event credit or tournament history. |
| `profiles` | All templates or one (`&id=`), plus referenced sounds. |
| `seasons` | Season settings only (all or one). |
| `season` (`&id=`) | Selected season, all its tournaments, linked templates/players/sounds, settle-up checklists, and event credit adjustments for players who accrued in them. |
| `tournaments` | All tournaments or one (`&id=`), plus linked season/template/players/sounds, settle-up checklists, and event credit adjustments for players who accrued in them. |

Admin PINs never export. Tournament and season exports carry the full event-credit adjustment history of every player who accrued in the exported events so partial exports never resurrect redeemed credit (imports are refused if redemptions exceed vested credit in the file plus local credit — use an `all` export in that case).

## Import from another system

Use **Admin → Import & export → Import from another system** (or `POST /api/data/bootstrap`, Swagger at `/admin/bootstrap/`, OpenAPI at `/api/data/bootstrap/openapi.json`) to migrate players, templates, seasons, or credit history in batches up to 16 MiB. Imports are atomic: any error rolls back the entire batch.

Use a stable `source` name and per-section `external_id` strings so retries match safely:

```json
{
  "version": 1,
  "source": "legacy-club",
  "players": [{"external_id": "p-17", "name": "Example Player"}],
  "seasons": [{"external_id": "s-1", "name": "Winter series", "best_n_results": 8}],
  "profiles": [{
    "external_id": "plo-01",
    "name": "Winter PLO",
    "game": "PLO",
    "buyin_cents": 10000,
    "starting_stack": 20000,
    "registration_until_level": 2,
    "levels": [
      {"small_blind": 100, "big_blind": 100, "ante": 0, "duration_secs": 1200},
      {"small_blind": 200, "big_blind": 200, "ante": 0, "duration_secs": 1200},
      {"is_break": true, "duration_secs": 300}
    ]
  }]
}
```

Preview first, then apply the exact same file:

```sh
curl --fail-with-body -b "$jar" --json @starter.json "$BASE/api/data/bootstrap"
curl --fail-with-body -b "$jar" --json @starter.json "$BASE/api/data/bootstrap?apply=true"
```

### Credit migration

Enable the credit module first and load each player's entire history into an **empty** account in one batch, oldest first (signed cents: positive = on deposit, negative = owed to host):

```json
{
  "version": 1,
  "source": "legacy-club",
  "credit": [{
    "external_id": "balance-17",
    "player_ref": "p-17",
    "kind": "opening_balance",
    "amount_cents": -2500,
    "created_at": 1735689600
  }]
}
```

- Reference players by `player_ref` (same `source`) or existing local `player_id` — never by name.
- Use `opening_balance` only for the balance immediately before the first included transaction. Paid cash buy-ins and redeemed chips need no credit rows.
- Kinds: positive for `deposit`/`repayment`, negative for `withdrawal`/`borrow`/`interest`, signed for `opening_balance`/`adjustment`.

### Retries and conflicts

Identical `(source, section, external_id)` payloads match on retry; changed payloads, duplicate names, or non-empty credit accounts return `409`. Disabled module sections must be omitted or enabled first. Migration keys live in SQLite and travel with backups, not portable JSON exports.

## JSON import

Upload a Poker Clock JSON archive (up to **64 MiB**) under **Admin → Import & export → Import data**:

1. Click **Preview import** — merges into a scratch copy without blocking the clock.
2. Review additions, matches, warnings, and any checkboxes required (copy conflicting tournaments, replace local credit policy, preserve legacy fixed bounties, or confirm event credit changes).
3. Click **Import records** — re-validates and commits atomically.

![Import preview showing new and matching records before saving](screenshots/import-preview.png)

Merge rules:

- **IDs & matching:** File IDs remap to local IDs. Players match by portable ID (surviving renames/edits; local details stay) or legacy details. Identical templates, seasons, and tournaments are reused; matching tournaments accept newer cash payout marks without duplicating.
- **Conflicting tournaments:** Same name/date/creation time with different contents conflict; tick **Import changed tournaments as separate copies** to add them separately (copies carry no event credit accrual).
- **Event credit:** Previews show per-player before/after balances and require confirmation if positive adjustments are added, balances drop, or an older file lacks the completeness marker. Adjustments are held while tournaments conflict, and imports that would push a balance below zero are refused.
- **Money & clocks:** Finished tournaments must reconcile pools, payouts, bounties, and points (legacy v0.1 fixed-bounty archives with unawarded heads require confirming preservation). Running clocks arrive paused with remaining time intact.
- **Disabled modules:** Sections for disabled modules are skipped without validation and listed in the report.
- **Cash & settle-up:** Re-importing stale files never resurrects edited/voided entries, left seats, or old transfer marks. Overlapping checklists are skipped. Credit-recorded transfer marks travel only when the credit ledger travels with matching repayment/withdrawal pairs. One-sided credit reversals and future timestamps (>5 min) are rejected.

API: `POST /api/data/import?apply=false|true` (`Content-Type: application/json`), with optional `changed_as_copy=true`, `replace_credit_settings=true`, `preserve_legacy_bounties=true`, and `confirm_event_credit=<event_credit_digest>`.

## CSV downloads and the structure sheet

- **Results CSV** (control room) & **Standings CSV** (season page): Plain-decimal spreadsheet downloads.
- **Player CSV** (Data page): Roster export/import (UTF-8, `name` required, optional `nickname,email,notes,active,created_at`).
- **Structure sheet** (control room / profile): Print-friendly rules, buy-in split, blinds, and payouts.

## Moving to a new machine

- **Exact clone (recommended):** Run `poker-clock backup`, copy the bundle privately to the new host, stop any running service, and run `poker-clock restore <bundle> --force`. Preserves everything including game nights, promotions, drawer snapshots, and cash corrections.
- **Merge into existing data:** Export **All data** JSON on the old host and preview/import on the new host.

After moving, set `ADMIN_PIN` on the new host, update bookmarks/PWA installs if the URL changed, and re-trust the TLS certificate if regenerated (see [Trust the certificate on each device](09-mobile-and-pwa.md#trust-the-certificate-on-each-device)).

## Docker volumes

The container runs as UID/GID `10001:10001` with data in `/data` (`poker-clock.db`, `.secret`, `tls/`):

- **Named volume (recommended):** `-v poker-clock-data:/data`.
- **Bind mount:** `-v /abs/path:/data` after `sudo chown -R 10001:10001 /abs/path` (mount the full directory for WAL sidecars).
- **Backup while running:** `docker exec poker-clock poker-clock backup /data/backup-<date>` and copy the directory out (or stop the container before copying the volume raw).

> **Warning:** Running with `--ephemeral` or no volume mount discards all data when the container stops/is removed.

## Database upgrades

Databases upgrade **in place on startup** — new columns receive safe defaults (e.g. `$0` promo, house fee, and event credit on older rows/exports). Always take a backup first (`poker-clock backup`), replace the binary or image, start the server (or re-run `service install` — see [Upgrading](04-running-as-a-service.md#upgrading)), and verify a past event.

> **Warning:** In-place upgrades are one-way; downgrading requires restoring your pre-upgrade backup bundle.

## Deleting data

- **Keep data:** `poker-clock service uninstall` (or `apt remove` / `dnf remove` / MSI uninstall / `docker rm`).
- **Delete everything:** `poker-clock service uninstall --purge` (see [Install, start, stop, status, uninstall](04-running-as-a-service.md#install-start-stop-status-uninstall)), `apt purge`, macOS `uninstall.sh --purge`, or `docker volume rm poker-clock-data`.
- **Sign everyone out only:** Delete `<database>.secret` and restart (or change `ADMIN_PIN` — see [Admin PIN and sessions](09-mobile-and-pwa.md#admin-pin-and-sessions)).

---
[← Manual home](README.md) · [Previous: Mobile and PWA](09-mobile-and-pwa.md) · [Next: Troubleshooting](11-troubleshooting.md)
