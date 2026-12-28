# Data and backups

Everything Poker Clock knows — players, profiles, seasons,
tournaments, entries, results, money, sessions — lives in one
SQLite file. This chapter covers what sits next to that file, how
to back it up and restore it, how to move records between
installations with JSON import/export, the CSV downloads, Docker
volumes, database upgrades, and deleting your data.

Use a SQLite backup to preserve game nights, RSVPs, drawer snapshots
and correction history. The general JSON export omits these records and
the promotion journal. Promotions have a separate export and restore
workflow described in [Game night tools](14-game-night.md).

> **Warning:** backups and export files contain player emails,
> notes and — when the optional credit module is enabled — the
> credit ledger. Treat them as private: store them somewhere only
> you can read, and think before emailing one anywhere.

## Contents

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

| File | What it is |
| --- | --- |
| `poker-clock.db` (default `./poker-clock.db`; `--database-path` / `DATABASE_PATH` to move it) | The SQLite database: players, profiles, seasons, tournaments, entries, results, bounties, points, club logo, custom sounds, admin sessions |
| `<database>.secret` | Server secret that keys the admin-PIN verifier. Back it up if you want logins to survive a restore; delete it to sign every device out |
| `tls/` next to the database | Generated TLS certificate and private key (`--tls-dir` moves it) |
| `<database>-wal`, `<database>-shm` | SQLite write-ahead-log sidecars while the server runs. Normal; do not copy or delete them by hand |

- The database file is kept owner-only (`0600`, including the WAL
  sidecars) because it holds player emails/notes and live session
  IDs. The `.secret` file and TLS key get the same treatment.
- Symlinked database paths are resolved to the real file, so the
  instance lock, secret and WAL sidecars always sit next to the
  actual database.
- `--ephemeral` runs on an in-memory database instead: all records
  disappear when the process exits. Export anything you want to
  keep before stopping it.
- Running as a service puts the database in the platform data
  directory; `poker-clock service status` prints the exact path.
  See [Running as a service](04-running-as-a-service.md#where-things-live-per-operating-system).

## Back up the whole bundle

```sh
poker-clock backup                  # creates ./poker-clock-backup-<timestamp>
poker-clock backup /path/to/bundle  # …or name the bundle directory
```

1. Run the command. It is **safe while the server is serving** —
   the database copy is a consistent snapshot, not a file copy of a
   live database.
2. Check the output: it prints where the bundle was written, and
   warns about anything it skipped.
3. Store the bundle somewhere private, ideally off the machine.

The bundle is a directory containing:

- `poker-clock.db` — the consistent database snapshot.
- `poker-clock.db.secret` — the PIN secret, if present.
- `tls/` — the TLS certificate/key, if present next to the
  database. Symlinked cert/key files (common with mkcert or
  Let's Encrypt layouts) are copied by content, so the bundle is
  self-contained.
- `MANIFEST.txt` — what was included, what was skipped (with
  reasons), when, and from which database. Read it if the command
  warned about skipped entries.

Notes:

- The bundle directory must not already exist; pick a fresh name
  or let the timestamped default do it.
- The PIN secret and TLS files are copied immediately after the
  database snapshot, so avoid rotating the PIN or regenerating
  certificates during the backup if an exact match matters.
- Point the command at a specific installation with `--config
  <path>` or `--database-path <file>` (the same location flags the
  other ops commands take). Without them, it uses the discovered
  config, like the server does.
- An in-memory (`--ephemeral`) database cannot be backed up; export
  JSON instead (below).

## Restore a bundle

```sh
poker-clock restore /path/to/bundle            # into a fresh location
poker-clock restore /path/to/bundle --force    # overwrite the existing database
```

1. **Stop the server first.** Restore refuses while a server holds
   the database (the single-instance lock). For a service:
   `poker-clock service stop` (with `--system` if needed). See
   [Running as a service](04-running-as-a-service.md#backups-and-restores).
2. Run `restore`, adding `--config`/`--database-path` if the target
   is not the discovered default.
3. Start the server again and check the dashboard.

> **Warning:** `--force` overwrites the existing database with the
> bundle's. Whatever is in the current database — tonight's
> results included — is replaced. Back up the current database
> first if there is anything in it you might want back.

Rules restore enforces for you:

- Without `--force`, it refuses if the target database already
  exists.
- It refuses while a server holds the database, `--force` or not.
  Stop the server; do not try to force past a running clock.
- **PIN secret mismatch:** if the bundle contains no PIN secret but
  a `<database>.secret` already exists at the target, restore
  refuses rather than silently keeping a secret that does not
  match the restored database. With `--force`, the old secret is
  removed so a fresh one is generated — every device signs out and
  logs in again. If the bundle does contain a secret, it lands
  alongside the database and existing logins survive.
- A bundle whose `tls/` holds a certificate without its key (or
  vice versa) is refused — no mismatched pairs. A bundle with no
  TLS files keeps the existing `tls/` directory.
- Files are replaced atomically and symlinks are never followed,
  so a planted symlink at the destination cannot redirect the
  restore. Old WAL sidecars are removed before the restored
  database lands, so a stale log can never replay onto it.

## REST API and Swagger UI

Open **Admin → REST API** (`/admin/api/`) on the main server. Expand
a group such as **Players** or **Control room**, select an operation,
then choose **Try it out**. **Execute** sends a real request using your
current session. Start with `GET /api/features` to check enabled modules.
For practice, run a separate server with a temporary database. The
following command limits access to this machine and discards changes
at shutdown. Open `http://127.0.0.1:3100/admin/api/`.

```sh
poker-clock run --no-config --ephemeral --bind 127.0.0.1 --port 3100 --no-mdns
```

For scripts and agents, download `GET /api/openapi.json` from the target
server. It describes the REST operations, request fields, response models
and examples in OpenAPI 3.0.3. Swagger UI and its assets are bundled
with Poker Clock. No hosted documentation service is needed.

### Sign in from a script

Use the main origin, including its port. The read-only TV listener
refuses admin requests. For a remote server use trusted HTTPS. This Bash
example uses `jq`. Adjust `BASE` to your installation. If you have no
PIN, skip the login request and omit the cookie options.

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

Treat the cookie file like a password. When you finish, run
`curl --fail-with-body -b "$jar" -X POST "$BASE/admin/logout"`.
Browser clients should run on the same origin. A different origin can
trigger a 403 even with a valid session. A 401 means you need to sign
in again. A 404 can mean the module is disabled or the record is missing.

### Manage a game programmatically

1. List templates with `GET /api/profiles`. Send a chosen `profile_id`
   and optional `name` to `POST /api/tournaments`. Keep `tournament.id`
   from the response. Use that value for `{id}` below.
2. Read `GET /api/players`, then send `{"player_id":17}` with the
   correct local ID to `POST /api/tournaments/{id}/register`. This records
   a buy-in. For check-in only, use `/desk` with `action` set to `checkin`.
3. Send `{"action":"start"}` to `POST /api/tournaments/{id}/clock`.
   Read `GET /api/tournaments/{id}/state` for the live display, including
   `current_level` and `seconds_remaining`.
4. After finalization, read `GET /api/tournaments/{id}/payouts`. Use the
   player's latest `revision` when recording a [cash payout](05-tournaments.md#cash-payouts)
   with `PUT`. Refresh on a conflict and check what has already been paid.

For display updates, `POST /api/tournaments/{id}/desk` accepts a
partial change such as `{"action":"appearance","hide_finish":true}`.
For live updates, connect to `/ws/tournaments/{id}` over WebSocket.
The server sends the full state on connection and after each change.

Use integer cents for money and seconds for level durations. Live credit
transactions use positive amounts for borrowing and withdrawals. The
[starter ledger](#credit-migration) uses signed amounts. Avoid retrying
a write after a timeout until you check whether it succeeded. For a 409
with `requires_confirmation`, review the warnings with the host before
resubmitting with `confirm: true`.

### Choose a data transfer method

| Goal | Method |
| --- | --- |
| Load a simple roster | [Player CSV](07-players-and-seasons.md#player-csv-import-and-export) |
| Bring over templates, seasons, players or opening balances from another app | [Starter JSON](#import-from-another-system) |
| Move Poker Clock records and tournament results | [Export](#json-export) and [import](#json-import) an archive |
| Recover the installation including migration keys | [Restore a backup](#restore-a-bundle) |

## JSON export

Open **Admin → Import & export** (`/admin/data`). Under **Export
data**, pick **What to include**, then **Download JSON**:

| Choice | Scope | Contents |
| --- | --- | --- |
| All data | `all` | Records for enabled modules listed here, excluding the separate game night records described above — players (including payment handles), seasons, templates, tournaments with full history (including per-entry event-credit accruals) and event-credit redemptions/adjustments, club logo, custom sound library, cash-game sessions (seats and ledger entries), settle-up checklists with their paid marks, and — with the credit module enabled — credit settings, accounts and transactions. A disabled module's data is omitted |
| Players, including inactive players | `players` | The roster (plus host credit data when the module is enabled). **No event credit balances** — tournament history and event credit travel with tournament records, not here |
| Tournament templates | `profiles` | All templates, or pick one. No event credit balances |
| Season settings | `seasons` | All seasons' settings, or pick one. Settings only, no event credit balances — for standings, export a season with its tournaments |
| One season with tournament records | `season` | The selected season, all its tournaments, and their linked templates and players. Standings rebuild from finalized results. Event credit accruals travel with the entries, plus the full adjustment history of every player who accrued in these tournaments (see below) |
| Tournament records | `tournaments` | All tournaments, or pick one; each includes its full history, schedule, linked season and template, participating/waiting players, any custom sounds it assigns, and its settle-up checklist (a host who did not play is included in the roster so the checklist can travel). Event credit accruals travel with the entries, plus the full adjustment history of every player who accrued in the exported tournaments (see below) |

Tournament files include linked players, seasons, templates, level
snapshots, entries, results, bounty history, seats, check-ins,
waitlists and any custom sounds they assign. Standings are computed
from the imported results, never carried as numbers.

> **Warning:** treat export files as private. They include player
> emails and notes and, in all-data/players exports with the credit
> module enabled, the credit ledger. Tournament and season exports
> likewise contain private event credit adjustment history. The
> admin PIN itself stays outside the file. See
> [Credit ledger](08-credit-ledger.md) for what the ledger holds.

**Event credit in partial exports.** Accruals ride on tournament
entries, so all-data, tournament and season exports also carry
event credit adjustments — every adjustment in an all-data export,
and in a tournament/season export the full adjustment history of
each player who accrued in an exported tournament. That history is
what stops a partial export from resurrecting credit that was
already redeemed: importing one elsewhere restores the balance net
of redemptions, never the gross accrual. A partial export may
still *under-transfer* (credit funded by tournaments outside the
file, and adjustments for players who did not accrue in it, stay
behind), and an import is refused — whole file, nothing lands —
when its redemptions exceed the vested credit in the file plus
what is already on the importing installation; use an all-data
export, or cure the balance in the source, in that case. Players,
templates and season-settings exports carry no event credit
balances at all. Files mark this completeness explicitly
(`event_credit_complete`); older files without the mark that carry
accrual but no adjustments need explicit confirmation at import,
because a missing redemption history cannot be told apart from a
complete one.

Scripting it: `GET /api/data/export?scope=all` (admin) downloads
the file; append `&id=123` for a single record in a category, or
use `scope=season&id=123` for a full season with its tournaments.

## Import from another system

Use **Admin → Import & export → Import from another system** for a
partial migration. Choose **Download example JSON**, adapt the file, then
select **Preview starter data**. Review additions, matches and amounts
before selecting **Import starter data**. Each request can contain up to
16 MiB of JSON. The import is atomic. A rejected row leaves the entire
database unchanged.

**For an agent or conversion script**, fetch `GET /api/data/bootstrap/openapi.json`
from the target installation. The OpenAPI 3 document includes field types,
limits and sample requests. Open `/admin/bootstrap/` for a local Swagger UI
with **Try it out**. Both use the normal admin session. When a PIN is
configured, sign in on the same host. Keep the session cookie private.

Use a stable `source` for the old system and a stable string `external_id`
for each record within its section. Include only the sections you need.
This example creates one player, a season and a tournament template.
Blind amounts are chips, monetary values are integer cents and durations
are seconds. Each row in `levels` is played in file order.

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

Use `POST /api/data/bootstrap` with `Content-Type: application/json`.
Preview is the default. Save the example as `starter.json`. Use the
`BASE` and cookie file from [sign-in](#sign-in-from-a-script), omitting
`-b "$jar"` if the server has no PIN.

```sh
curl --fail-with-body -b "$jar" --json @starter.json "$BASE/api/data/bootstrap"
```

For each section, check `added`, `matched` and `ids` under `records`.
Verify `credit_changes_cents` for each affected local player. The IDs in
a preview are provisional. After review, apply the **same file**.

```sh
curl --fail-with-body -b "$jar" --json @starter.json "$BASE/api/data/bootstrap?apply=true"
```

Save `records.players.ids` from the applied response for local IDs.
A script can also use `player_ref` to refer to a player imported in the
same batch or previously under the same source.

### Credit migration

Enable credit before loading ledger rows. Load each player's history
into an empty account in a single request, oldest first. Use Unix seconds
for `created_at`. A positive amount is money held for the player. A
negative amount is money owed to the host. For example, the following
file carries forward a $25 debt for the player above.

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

- Use `player_id` instead of `player_ref` for an existing local account.
  Names are never used to route money.
- An opening balance becomes a signed adjustment. If importing later
  history, begin with the balance immediately before the first transaction.
  Including a closing balance as well would count the same money twice.
- Use positive amounts for `deposit` and `repayment`, negative amounts
  for `withdrawal`, `borrow` and `interest`, and either sign for `adjustment`.
  Historical dates affect interest accrual. Check the credit policy first.
- Paid tournament entries and redeemed cash chips need no credit rows.

### Retries and conflicts

Identical source keys and contents match on retry. Reusing a key with
different contents, colliding with an existing name or trying to seed
a nonempty credit account returns a conflict. Review the local record
before correcting it in Admin. Validation errors identify the section
and zero-based row index. Disabled sections must be omitted or enabled.

Source mappings live in the target SQLite database and travel in a
database backup. Portable JSON exports carry the records without those
migration keys. Keep the original source files and applied ID mappings.
Use the regular import below for tournament history and full Poker Clock
archives.

## JSON import

An archive merges into the current database. Review new records,
matches, conflicts, payout changes and any replacement settings before
saving. Take a backup first if you might need to undo a merge.

1. On **Admin → Import & export**, under **Import data**, choose
   the file (Poker Clock JSON, up to **64 MiB** per request).
2. Click **Preview import**. The preview merges the file into a
   scratch copy of the database — it never blocks the clock — and
   shows what would be added and what matches existing records.
3. Read the preview. If it reports changed tournaments (below),
   decide whether to tick **Import changed tournaments as separate
   copies**.
4. Click **Import records**. The file is validated again and the
   batch is saved atomically — all of it, or none of it.

![Import preview showing new and matching records before saving](screenshots/import-preview.png)

How records are matched:

- **IDs are remapped.** File IDs never collide with local IDs;
  references inside the file are rewritten to the new local IDs.
- **Matching records are reused.** Players carry a portable
  identity in the file, so a player edited or renamed after
  exporting still matches on re-import — the local details are
  kept and the preview notes the difference. Two different portable IDs
  stay separate even when the players have identical contact details.
  If you created the same person independently on two servers, review
  the preview before accepting a second roster record. Older files without
  that identity match players by identical details (creation time
  excluded), or by name, nickname and creation time when that is
  unambiguous. Matching templates and seasons are likewise
  reused instead of duplicated. Genuinely different people who
  share a name stay separate records; an import that would
  duplicate credit entries under a same-name second record is
  refused instead of doubling the ledger.
- **Identical tournaments match.** The name, scheduled date and creation
  time identify the event. Differences in cash payout marks alone do
  not create a new event. A newer payout revision updates that player's
  marks. Equal or older conflicting revisions keep the local marks.
  Check the preview before handing out more cash.
- **Changed tournaments conflict.** Same identity but different
  contents: the preview reports a conflict, and you can choose to
  import it as a separate copy. The existing tournament is never
  overwritten.
- **Event credit amounts are shown and confirmed.** The preview
  lists each affected player's balance before and after, accrual
  added (vested and pending), positive and negative adjustments,
  and any accrual excluded or held back. Confirmation is required
  before applying when the file adds positive adjustments, lowers
  anyone's balance, or is an older file whose adjustment history
  may be incomplete (above). Changed tournaments imported as
  copies carry no accrual — the original already granted it — and
  when conflicting tournaments arrive with adjustments, the
  adjustments are held in the preview and applying is refused
  until the tournaments are imported as copies or the conflict is
  resolved, so redemptions never land against the wrong version.
  An import that would take a balance below zero is refused;
  a balance that was already negative and is not made worse is
  allowed with a warning.
- **Money must reconcile.** Entry amounts must match the
  tournament settings, and a finished tournament's positions,
  payouts, bounties and points must add up to its pools and
  formulas. A file whose money does not add up is refused, not
  partially imported.
- **Running clocks arrive paused,** with the time left at export.
  Resume from the control room when you are ready. See
  [Running the clock](06-running-the-clock.md).
- **Disabled modules' data is skipped.** Importing a file that
  carries a disabled module's data (tournaments, seasons, cash, credit,
  templates, sounds) skips those sections without validating them —
  the import report names them — and imports everything else, even
  if a skipped section is corrupt or from an older version.
  Re-enable the module and import again to pick them up.
- **Stale files do not resurrect old state.** Cash sessions, seats
  and entries, and settle-up checklists, match by identity as well
  as by content: re-importing an export taken before an entry was
  edited or voided, a player left, a session closed, or a transfer
  was marked paid keeps the current local version and notes it in
  the preview, instead of adding a duplicate row. A checklist that
  overlaps a different saved checklist for the same night (or whose
  transfers differ from the saved one) is skipped whole — one
  active checklist per night, imports included. Seat rows that
  conflict with who is already seated are skipped and counted as
  skipped, not matched. An entry that would lose its required
  seat can cause the whole file to be rejected. For transfer marks the
  latest change wins. If timestamps match, the transfer stays unpaid.
- **Credit conflicts stop the import.** If two hosts independently
  record the same transfer, choose the authoritative ledger and reconcile
  the duplicate before retrying. Import rejects one-sided reversals and
  credit entries dated more than five minutes ahead of the server clock.
  A failed import rolls back the entire batch. Replaying an unchanged
  archive keeps the original postings.
- **Credit-recorded marks need the ledger.** A settle-up transfer
  recorded in the credit ledger only keeps that mark in an export
  when the credit section travels with it (all-data/players scope
  with the module enabled). Otherwise the mark is cleared in the
  file — and on import, for older files — so the transfer can be
  recorded on the importing installation instead of claiming a
  ledger entry that is not there. When the ledger does travel,
  the recorded pair must match the transfer (payer repayment,
  recipient withdrawal, same amount); a file pointing the mark at
  unrelated ledger entries is refused. Exports likewise omit disabled modules' data,
  so an all-data export from a cash-only deployment carries no
  tournament history. With the
  module on, credit settings, accounts and transactions are
  compared on re-import. Matching transactions are reused. A full export
  can restore missing tournament links after importing the roster first.
  Review any ambiguous matches. Policy and account changes require
  opting in to **Replace local credit policy**.
- **Early fixed-bounty exports** may have paid only the named hunters.
  Review the unawarded amount in the preview and confirm that you want
  to preserve the actual payments. No extra amount goes to the winner.
  Other unexplained discrepancies still prevent import.

Scripting it: `POST /api/data/import?apply=false` previews,
`apply=true` saves, and `changed_as_copy=true` imports changed
tournaments as copies (send it on the preview too, so the preview
shows the copy outcome). Send the JSON download unchanged as the
request body with `Content-Type: application/json`. Add
`replace_credit_settings=true` to replace policy and account settings, or
`preserve_legacy_bounties=true` to acknowledge historical unawarded
fixed bounties, after reviewing the preview. When the preview
report sets `event_credit_requires_confirmation`, apply with
`confirm_event_credit=<event_credit_digest from the preview>` to
confirm exactly the event credit changes shown.

## CSV downloads and the structure sheet

CSV is for spreadsheets and paper, not for moving installations —
use JSON or a backup bundle for that.

- **Results CSV** (in the control room): one row per player —
  finish, entries, spent, prize, bounties, points, net. Money is
  plain decimals, ready for a spreadsheet.
- **Standings CSV** (on a season page): the season table as a
  spreadsheet. See [Players and seasons](07-players-and-seasons.md).
- **Player CSV** (Admin → Import & export): the full roster,
  including inactive players, as **Player spreadsheet (CSV)**.
  Import accepts the same format: UTF-8 with a header row, only
  `name` required, optional columns
  `nickname,email,notes,active,created_at` (`true`/`false` for
  active, Unix seconds for creation time). **Download blank CSV**
  on the same page gives you an empty template to fill in. CSV
  transfers roster information only — no history, no money.
- **Structure sheet** (control room, or next to each profile):
  a print-friendly page with the buy-in breakdown, entry rules,
  points formula, full blind structure and current payouts. Print
  it for the table or save it as PDF from the browser's print
  dialog.

## Moving to a new machine

Two routes; pick based on what you want to carry.

**Route 1 — backup/restore (everything, exactly).** Best for
replacing a machine or cloning the whole setup, sessions and
certificate included:

1. On the old machine: `poker-clock backup` (safe while serving).
2. Copy the bundle to the new machine, privately — it contains
   emails, notes, the PIN secret and the TLS key.
3. Install Poker Clock on the new machine (see
   [Installation](01-installation.md)); stop the service if one is
   running.
4. `poker-clock restore <bundle> --force` against the new
   database location, then start the server.

**Route 2 — export/import (records only).** Best for merging into
an installation that already has data, or moving just a season:

1. On the old machine: **Admin → Import & export** → **All data**
   (or a narrower scope) → **Download JSON**.
2. On the new machine: **Preview import**, read the preview, then
   **Import records**. Matching players/templates/seasons are
   reused; running clocks arrive paused.

For an exact move that retains RSVP lists, the promotion journal,
drawer snapshots and cash corrections, use Route 1. The separate
promotion restore checks local IDs. Route 2 can remap those IDs.

Either way, expect to re-do the device-side setup:

- **Certificate trust:** if the new machine generates a fresh
  self-signed certificate (or the bundle's certificate does not
  cover the new hostname/IPs), each phone/tablet must trust it
  again. Restoring the bundle's `tls/` keeps the old certificate,
  which only helps if the names still match. See
  [Mobile and PWA](09-mobile-and-pwa.md#trust-the-certificate-on-each-device).
- **Installed app / bookmarks:** point them at the new host's URL
  or `pokerclock.local` name; reinstall the app if the address
  changed.
- **Admin PIN:** the PIN lives in your config/environment, not in
  the database or the export file. Set it on the new machine. With
  route 1 and the bundled secret, existing logins survive; with
  route 2, everyone logs in fresh.

## Docker volumes

The container runs as UID/GID `10001:10001` with working directory
`/data`, and the default database is `/data/poker-clock.db`. The
PIN secret and TLS material live alongside it, so whatever you
mount at `/data` is the whole state.

- **Named volume (recommended):**

  ```sh
  docker run --rm --name poker-clock -p 3000:3000 \
    -v poker-clock-data:/data poker-clock
  ```

  Replace the container freely; repeat the run command with the
  same volume to reopen the game. The compose example does this
  for you, with a healthcheck wired to `poker-clock healthcheck`.
- **Host directory (bind mount):** replace the volume argument
  with `-v "/absolute/path/to/game:/data"`. Make the directory
  writable by the container user first —
  `sudo chown -R 10001:10001 <dir>` (do not `chmod 777`) — and
  mount the whole directory, not just the database file, so
  SQLite can create its WAL and shared-memory files.
- **No mount:** the database lives in the container's writable
  layer and disappears when the container is removed.

> **Warning:** `--ephemeral` (in-memory database) and an unmounted
> container both lose everything on exit/removal. They are for
> demos and one-off games. Export results you want to keep before
> stopping.

Backing up a Docker install: run the backup command against the
volume's database (for example `docker exec poker-clock
poker-clock backup /data/backup-<date>`, then copy the bundle out),
or back up the volume itself while the container is stopped. The
bundle route is safe while serving; a raw volume copy is not,
unless the container is stopped first.

## Database upgrades

Databases from older versions are upgraded **in place on startup**:
new columns are added with defaults, and existing
profiles/tournaments keep working (for example, a `$0` promo and
house-fee portion until edited). Exports written by older versions
import the same way: a missing house fee reads as `$0`, so old
files reconcile exactly as they did when written. There is no
separate migration step to run.

1. Back up before upgrading (`poker-clock backup` — safe while
   serving).
2. Replace the binary / pull the new image.
3. Start the server (or re-run `service install` to upgrade the
   registration and restart; see
   [Running as a service](04-running-as-a-service.md#upgrading)).
4. Check the dashboard and one finished tournament's results.

> **Warning:** an in-place upgrade is one-way. If you need to go
> back to the old version, restore the pre-upgrade backup bundle —
> which replaces everything recorded since. That is the trade you
> are making, so back up first.

## Deleting data

- **Remove the service, keep the data:**
  `poker-clock service uninstall`. Config, database and logs stay
  put.
- **Remove the service and the data:**
  `poker-clock service uninstall --purge` deletes the config,
  database and logs. Paths outside the service directories are
  kept and reported — delete those manually. Back up first if
  there is any chance you want the records back; purge is not
  undoable. See
  [Running as a service](04-running-as-a-service.md#install-start-stop-status-uninstall).
- **Package uninstalls** behave the same way: removing the
  .deb/.rpm/.msi keeps config and data; `apt purge` (or the macOS
  uninstall script's `--purge`) deletes them. See
  [Installation](01-installation.md).
- **Docker:** removing the container keeps the named volume;
  deleting the volume deletes the database. Do not delete
  `poker-clock-data` unless you mean it.
- **Sign everyone out without deleting data:** delete
  `<database>.secret` and restart; a fresh secret is generated and
  every device must log in again. Changing the admin PIN does the
  same. See
  [Mobile and PWA](09-mobile-and-pwa.md#admin-pin-and-sessions).

Stuck on any of this? See [Troubleshooting](11-troubleshooting.md)
and the [CLI reference](12-cli-reference.md).

---
[← Manual home](README.md) · [Previous: Mobile and PWA](09-mobile-and-pwa.md) · [Next: Troubleshooting](11-troubleshooting.md)
