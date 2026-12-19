# ♠️ Poker Clock

A poker tournament clock for home games, written in Rust as a single
self-contained binary. It runs the clock, tracks buy-ins / rebuys /
re-entries / add-ons / bounties, computes payouts, and keeps season-long
points standings — all in one SQLite file, served as a web UI you can put
on the TV and drive from your phone.

Tournaments only (no cash-game features). Built for formats like a Saturday
NLHE tournament, bounty weeks, PLO and Drawmaha tournaments.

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
  Omaha Hi-Lo, Mixed…), buy-in, starting stack, bounty portion, rebuy /
  re-entry / add-on rules (cost, chips, max per player, through which
  level), blind structure editor with breaks, payout structure, points
  formula. Duplicate and tweak. Editing a profile never changes a
  tournament already created from it (settings are snapshotted).
- **Players**: roster with nickname/email/notes; each player gets a public
  stats page (events, wins, cashes, points, bounties, net, full history).
- **Seasons**: series of tournaments with points standings. Points formulas:
  square-root (`base × √(entries ÷ place)`), inverse, fixed table, or
  linear — set per profile or overridden per season, plus participation
  points and optional "best N results count". Tie-breakers: wins, top-3
  finishes, total won.
- **Money math**: prize pool carves the bounty portion out of buy-ins and
  re-entries; auto payout table (~top 15% paid) or custom percentages;
  payouts rounded to whole dollars with the remainder to 1st place.
- **Admin PIN** (optional): set `ADMIN_PIN` and the admin pages plus all
  mutating API calls require it. Clock/dashboard/standings stay public —
  handy on a home LAN.

Seeded on first run (profiles only, no players): **Saturday NLHE** ($100,
20k stack, re-entry ×2 through level 6, 20-min levels, BB ante from level
5), **Saturday NLHE Bounty** ($120 with $25 bounty), **PLO Tournament**,
**Drawmaha Tournament**.

## Running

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

Everything lives in the single SQLite file at `DATABASE_PATH`. Back it up
by copying the file (stop the server first, or use
`sqlite3 poker-clock.db ".backup backup.db"`). Delete the file to start
fresh — schema and seed profiles are recreated on startup.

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
POST   /api/tournaments/:id/register   {player_id} or {name} (quick-add)
POST   /api/tournaments/:id/entries    {player_id, kind: rebuy|reentry|addon}
POST   /api/tournaments/:id/bust       {player_id, eliminated_by_player_id?}
POST   /api/tournaments/:id/undo_bust
POST   /api/tournaments/:id/set_finish {player_id, position}
POST   /api/tournaments/:id/finalize
WS     /ws/tournaments/:id             full state JSON on connect + every change
POST   /admin/login                    {pin}
```

Money is integer cents everywhere (`buyin_cents`, `prize_pool_cents`, …).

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

CI (`.github/workflows/ci.yml`) runs exactly that on pushes and pull
requests to `main`.
