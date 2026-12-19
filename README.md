# ♠️ Poker Clock

A poker tournament clock for home games, written in Rust as a single
self-contained binary. It runs the clock, tracks buy-ins / rebuys /
re-entries / add-ons / bounties, computes payouts, and keeps season-long
points standings — all in one SQLite file, served as a web UI you can put
on the TV and drive from your phone.

Tournaments only (no cash-game features). The seed profiles match the
GPB (Geoff's Poker Basement) Saturday formats — see
[GPB formats](#gpb-formats) below.

## Features

- **Clock display** (`/clock/<id>`): huge countdown, blinds/ante, next
  level, players left, entries, prize pool, average stack, payout table,
  break state. Open it on as many screens as you like — every screen stays
  in sync over WebSocket, server-authoritative, auto-reconnecting.
- **Control room** (`/admin/tournaments/<id>`): start/pause/resume, skip
  levels, adjust time, register players (or quick-add by name), record
  rebuys / re-entries / add-ons, bust players (with "who busted them" for
  bounties), undo a bust, set finish positions manually for chops, and
  finalize to lock payouts, bounties and points.
- **Profiles**: reusable tournament templates — game (NLHE, PLO, Drawmaha,
  Omaha Hi-Lo, Mixed…), buy-in, starting stack, bounty portion, promo
  portion, rebuy / re-entry / add-on rules (cost, chips, max per player,
  through which level), blind structure editor with breaks, payout
  structure, points formula. Duplicate and tweak. Editing a profile never
  changes a tournament already created from it (settings are snapshotted).
- **Players**: roster with nickname/email/notes; each player gets a public
  stats page (events, wins, cashes, points, bounties, net, full history).
- **Seasons**: series of tournaments with points standings. Points formulas:
  square-root (`base × √(entries ÷ place)`), inverse, fixed table, or
  linear — set per profile or overridden per season, plus participation
  points and optional "best N results count". Tie-breakers: wins, top-3
  finishes, total won.
- **Money math**: prize pool carves the bounty and promo portions out of
  buy-ins and re-entries (rebuys/add-ons count in full); auto payout table
  (~top 15% paid) or custom percentages; payouts rounded to whole dollars
  with the remainder to 1st place.
- **Admin PIN** (optional): set `ADMIN_PIN` and the admin pages plus all
  mutating API calls require it. Clock/dashboard/standings stay public —
  handy on a home LAN.

Seeded on first run (profiles only, no players): the GPB formats below,
plus **Drawmaha $100** and **PLO5 $100** profiles.

## GPB formats

The seed profiles match Geoff's Poker Basement (GPB), per Geoff's own
documents (Sep 18, 2026 "Major Changes" email, Nov 2 + Dec 1, 2026
emails, GPB newsletters/calendar):

- Saturday tournaments twice monthly, alternating bounty / non-bounty;
  one $100 and one $120 per month; 4 of 24 yearly tournaments are PLO;
  September Main Event is $200.
- **Every buy-in includes $5 to the Promotions Jackpot**, deducted from
  the prize pool. Geoff's notation: `"$95/$5 Re-Entry"` = $100 total
  ($95 prize + $5 promo); `"$70+$25/$5 Bounty"` = $100 ($70 prize + $25
  bounty + $5 promo); `"$85+$30/$5 PLO Bounty"` = $120; `"$115/$5
  Re-Entry"` = $120. The app models this as `promo_cents` on the profile,
  carved out of every buy-in and re-entry, with the running promo total
  shown on the clock and in the control room.
- Starting stacks: $100 tournaments 25,000; $120 tournaments 30,000;
  Main Event 40,000.
- All tournaments are re-entry style — **no rebuys, no add-ons, ever**.
  Re-entry (full buy-in, fresh stack, fresh bounty in bounty events) is
  open until the end of the first break. "Through level N" windows count
  play levels only (breaks don't count), so re-entry through level 7
  stays open during the break after level 7 and closes when level 8
  starts.
- 18-minute NLHE blind levels starting at 50/100 (12 → 20 min in October 2026,
  then 18 from November; confirmed as the new normal in December). First
  break after level 7, 15 minutes; extra 5-minute breaks are inserted
  between the "real" breaks. Antes are used in regular tournaments.

Seeded profiles: **GPB NLHE $100 Re-Entry**, **GPB NLHE $120 Re-Entry**,
**GPB NLHE $100 Bounty** ($25 bounty), **GPB PLO $100 Re-Entry**,
**GPB PLO $120 Bounty** ($30 bounty), **GPB Main Event $200**, and
**Drawmaha $100** and **PLO5 $100** (both without a promo deduction).

The PLO, PLO5 and Drawmaha templates use **equal blinds and no ante**.
They start at 100/100 and keep the same big-blind progression and breaks
as NLHE. The first startup upgrades unchanged stock PLO and Drawmaha
schedules and adds PLO5. Custom schedules and tournament snapshots stay
intact. In the profile editor, choosing a pot-limit game applies this rule.
You can also apply it manually under **Blind structure**.

### Placeholders — unverified against Geoff's actual clock

Geoff's documents don't publish these, so the seeds use reasonable
stand-ins. Verify and edit the profiles once the real numbers are known:

- **Blind progression steps** beyond the confirmed 50/100 start (the seed
  uses 50/100, 100/200, 150/300, 200/400, 300/600, 400/800, 500/1000,
  break, 600/1200, …, 50000/100000).
- **NLHE ante size and start level** (seed: big-blind ante from level 5).
- **Placement of the extra 5-minute breaks** (seed: after levels 4
  and 11).
- **Payout percentages** (seed: the generic auto table, ~top 15% paid).

### Not yet modelled

- **Christmas Tournament** ($100 = $37 prize + $24 progressive bounty +
  $24 Twelve Hands promo + $10 Three Kings promo + $5 Promotions
  Jackpot; 25,000 chips; re-entry before the first break plus
  surrender-and-re-enter at the break; mandatory straddle; no antes).
  Progressive bounties are available separately.
- **"$35+$80/$5 Eight Bounties"** ($120 special format).

## Running

### Pre-built binaries

Download the archive for your machine from [GitHub Releases](https://github.com/slawlor/poker-clock/releases).
For the latest main build, open a successful [CI run](https://github.com/slawlor/poker-clock/actions/workflows/ci.yml)
and download its artifact while signed in to GitHub. Unzip the artifact
first, then extract the platform archive inside.

| Platform | Architecture | Run from the extracted directory |
| --- | --- | --- |
| Linux | x86_64 or ARM64 | `./poker-clock` |
| macOS | Apple silicon (arm64) or Intel (x86_64) | `./poker-clock` |
| Windows | x86_64 | `.\poker-clock.exe` in PowerShell |

Use a writable directory for the database. The binaries are unsigned.
Release downloads include a separate `SHA256SUMS` file for verification.

### Build from source

```sh
cargo run --release
# or: cargo build --release && ./target/release/poker-clock
```

Then open <http://localhost:3000>. On game night:

- TV / big screen: `http://<host>:3000/clock/<tournament-id>`
- Your phone: `http://<host>:3000/admin` → tournament → control room

### Configuration (environment variables)

| Variable        | Default           | Meaning                                             |
| --------------- | ----------------- | --------------------------------------------------- |
| `PORT`          | `3000`            | Port to listen on (binds `0.0.0.0`)                 |
| `DATABASE_PATH` | `./poker-clock.db`| SQLite database file                                |
| `ADMIN_PIN`     | _(unset)_         | If set, admin UI + mutating API require this PIN    |

```sh
PORT=8080 DATABASE_PATH=/var/lib/poker-clock/game.db ADMIN_PIN=4242 ./poker-clock
```

No internet needed at runtime: the HTML/CSS/JS is embedded in the binary
(vanilla JS, no CDN), so it works fine on an isolated LAN.

## Data & backups

### Portable imports and exports

Open **Admin → Import & export** (`/admin/data`). Choose **All data** for a
versioned Poker Clock JSON file, or export a roster, template, season
settings, tournament or season with tournament history. Tournament files
include linked players, seasons, templates, level snapshots, entries,
results, bounty history, seats, check-ins and waitlists. Standings are
computed from the imported results. Treat files as private because they
include player emails and notes. The admin PIN stays outside the file.

Choose a file and **Preview import** to see additions and matches. The
preview runs in a rolled-back transaction. **Import records** validates
again and saves the batch atomically. File IDs are remapped to local IDs.
Matching player details (excluding creation time), templates and seasons
are reused. Different details create separate records. A tournament with
the same name, scheduled date and creation timestamp is skipped, even if
its results have changed. Running clocks arrive paused with the time left
at export. Imports are additive and limited to 64 MiB per request.

**Player CSV** supports UTF-8 with a header row. Only `name` is required.
Optional columns are `nickname,email,notes,active,created_at`. Use true or
false for active and Unix seconds for creation time. The Data page offers
a blank CSV. CSV transfers roster information only.

### SQLite backup

Everything lives in the single SQLite file at `DATABASE_PATH`. Back it up
by copying the file (stop the server first, or use
`sqlite3 poker-clock.db ".backup backup.db"`). Delete the file to start
fresh — schema and seed profiles are recreated on startup. Databases from
older versions are upgraded in place on startup (new columns are added
with defaults; existing profiles/tournaments keep working, with a $0
promo portion until edited).

## Tournament setup and late registration

In **Admin → Tournaments**, choose a profile first. Expand **Blind structure**
to edit small and big blinds, antes and minutes, move rows, or add breaks.
**Apply to all except breaks** sets the play duration in one step. The
buy-in, stack, bounty, promo and extra entry settings are also editable.
Choosing another profile resets these edits. Creating the event saves a
separate copy. For recurring changes, use **Admin → Profiles**.

**Late registration** controls first buy-ins only. All scheduled events
accept players. Choose **Close at start**, **No cutoff** (the default,
including existing events), or **Through level N**. For example, through
level 7 includes the break after level 7 and closes when level 8 begins.
The current play level determines eligibility even while paused. Rewinding
the clock can reopen registration. The final level repeats until the event
ends, so choosing that level keeps registration open until the end.
Re-entry and rebuy windows are independent.

## Running the room

- **Check in** and **Waitlist** track arrivals without taking money or
  adding chips. Buy in from either list before registration closes. The
  waitlist shows arrival order and the host chooses whom to admit.
- Choose **2–12 seats per table** during setup or use **Draw random seats**
  in the control room. A draw randomizes the field. Subsequent buy-ins,
  eliminations, re-entries and undos balance tables automatically. Table
  sizes differ by at most one player. T2 · S3 means table 2, seat 3.
- Under **Blind structure** in the control room, use **Edit** on a future
  row to change its duration, blinds or ante. Breaks have duration only.
  Current and elapsed rows are protected.
- **Progressive knockout** pays half of the eliminated player's current
  bounty in cash. The remainder, including any odd cent, increases the
  eliminator's bounty. Re-entry gives a fresh bounty. Identify the winner
  of every knockout and finalize with one survivor, who collects their own
  bounty. Manual chops and undo across a re-entry are unavailable in PKO.
- Configure **chip values, colours and removal levels** during setup. The
  clock and control room show colour-up reminders. Physical exchanges and
  chip races are handled by the host.
- Choose a **TV theme** and optional club or sponsor name during setup.
  In the control room use **Clock appearance** to preview a theme and
  custom background, countdown and accent colours. **Apply to displays**
  updates all connected clocks while scheduled, running or paused.
  It leaves the timer, seating and template intact. **Reset colours**
  restores the selected theme’s palette. Warnings retain their alert colours.
  Click **Sound off** on the TV to enable tones for level changes and
  warnings at 60 seconds, 10 seconds and each of the final five seconds.
  Sound is local to each screen and starts off on reload.
- The clock and control room show time to the next break and registration
  cutoff. **Estimated finish** uses the end of the first remaining level
  where all chips in play total 20 big blinds or less. It recalculates
  when chips or timing change. **Schedule end** is shown when there are
  no chips or the structure never reaches that threshold.

## How a tournament flows

1. **Admin → Tournaments → New**: pick a profile, optional season, date.
2. **Control room**: register players as they buy in; start the clock.
3. As players bust, tap **Bust** and pick who busted them (collects the
   bounty in bounty tournaments). Busted players can **Re-enter** while
   the window is open; rebuys/add-ons are one tap each. Finish positions
   are recorded automatically as players bust.
4. Heads-up ends → **Finalize**: winner is assigned 1st, payouts/bounties/
   points are computed and locked, season standings update.
   Chopping early? Set finish positions manually (✎) first, then finalize.

## API

JSON API under `/api/` mirrors the UI; the admin pages use it via `fetch`.
Mutating calls need the admin cookie when `ADMIN_PIN` is set.

```
GET    /api/dashboard
GET    /api/players[?all=1]            POST /api/players
GET    /api/players/:id                PUT  /api/players/:id
DELETE /api/players/:id                GET  /api/players/:id/stats
GET    /api/profiles                   POST /api/profiles
GET    /api/profiles/:id               PUT  /api/profiles/:id
DELETE /api/profiles/:id               POST /api/profiles/:id/duplicate
GET    /api/seasons                    POST /api/seasons
PUT    /api/seasons/:id                DELETE /api/seasons/:id
GET    /api/seasons/:id/standings
GET    /api/tournaments                POST /api/tournaments
GET    /api/tournaments/:id            DELETE /api/tournaments/:id
GET    /api/tournaments/:id/state
POST   /api/tournaments/:id/clock      {action: start|pause|resume|next_level|
                                        prev_level|set_level|adjust_seconds|
                                        finish|cancel, level?, seconds?}
GET    /api/data/export?scope=all      admin JSON download
POST   /api/data/import?apply=false    admin JSON preview (true to save)
GET    /api/tournaments/:id/desk       admin check-in and waitlist
POST   /api/tournaments/:id/desk       {action: checkin|wait|remove|draw|appearance|edit_level, ...}
POST   /api/tournaments/:id/register   {player_id} or {name} (quick-add)
POST   /api/tournaments/:id/entries    {player_id, kind: rebuy|reentry|addon}
POST   /api/tournaments/:id/bust       {player_id, eliminated_by_player_id?}
POST   /api/tournaments/:id/undo_bust
POST   /api/tournaments/:id/set_finish {player_id, position}
POST   /api/tournaments/:id/finalize
WS     /ws/tournaments/:id             full state JSON on connect + every change
POST   /admin/login                    {pin}
```

Export scopes are `all`, `players`, `profiles`, `seasons` and `tournaments`.
Append `&id=123` for a single record in a category. Use `scope=season&id=123`
for a full season with its tournaments. Send the JSON download unchanged
as the import request body with `Content-Type: application/json`.

Money is integer cents everywhere (`buyin_cents`, `prize_pool_cents`, …).

`POST /api/tournaments` requires `profile_id`. Optional top-level settings
override the profile for this event. Supply `levels` to replace the entire
schedule in order. Play rows use `small_blind`, `big_blind`, `ante` and
`duration_secs`. Break rows use `is_break: true` and `duration_secs`.
Profiles and tournaments use `registration_until_level` of -1 for close at
start, 0 for no cutoff, or a positive play level. Live state reports
`registration_open`. A closed registration request returns HTTP 409.

## Architecture

Single Rust binary ([axum](https://github.com/tokio-rs/axum) + tokio,
[rusqlite](https://github.com/rusqlite/rusqlite) with bundled SQLite):

- `src/main.rs` — config, routes, startup
- `src/db.rs` — schema/migrations, row types, seed profiles
- `src/state.rs` — server-authoritative clock engine (250 ms tick,
  drift-free level advance), live state computation, WebSocket broadcast hub
- `src/money.rs` — payout tables, pool math, points formulas (unit-tested)
- `src/api.rs` — JSON API, admin PIN auth, standings
- `src/pages.rs` — embedded HTML pages + clock WebSocket
- `static/` — pages/CSS/JS, embedded at compile time via `include_str!`

The clock is server-authoritative: level end times are stored as Unix
timestamps, screens render the countdown locally from the server's clock,
and a background task advances levels and broadcasts state every second
(and immediately on any change).

## Development

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo build
cargo test
```

CI (`.github/workflows/ci.yml`) checks pushes and pull requests to `main`.
Pushes to `main`, version tags and manual runs also build five platform
archives. Pushing a `v*` tag publishes the archives and checksums as a
GitHub Release after checks and builds pass.
