# ♠️ Poker Clock — home game manager

[![CI](https://github.com/slawlor/poker-clock/actions/workflows/ci.yml/badge.svg)](https://github.com/slawlor/poker-clock/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/slawlor/poker-clock)](https://github.com/slawlor/poker-clock/releases/latest)

Poker Clock is a self-hosted home game manager in one Rust binary and one SQLite file. Run the tournament clock on a TV, drive the room from your phone, track cash games, promotions, payouts and season standings, and optionally run a host credit ledger. No account, no cloud, no rake.

![Live tournament clock showing blinds, registration and break countdowns, payouts and player bounties](docs/screenshots/clock.png)

📖 **[Read the manual](docs/README.md)** — installation, quick start, configuration, services, tournaments, clock displays, cash games, promotions, credit, mobile/PWA, backups, troubleshooting, and CLI reference. The full manual is also built into the app at `/help` with offline full-text search (no admin PIN required).

[Get started](#running) · [Tournament flow](#how-a-tournament-flows) · [Data & backups](#data--backups) · [API](#api)

## A Friday game on one server

1. [Invite the group](docs/14-game-night.md#schedule-a-game) and rotate PLO, PLO5, and Drawmaha every eight hands. RSVPs stay separate from buy-ins.
2. [Run a $25 high hand](docs/14-game-night.md#verify-a-winner) every 30 minutes and publish the leading hand and countdown to the TV.
3. [Count stacks and cash](docs/14-game-night.md#cash-count), mark prizes paid, and [share a recap](docs/14-game-night.md#share-results).

![Public high hand board with a $25 prize, aces full of kings at table 1 and time remaining](docs/screenshots/promotion-board.png)

## Features

- **Live clock display** (`/clock/<id>`): Server-authoritative WebSocket clock across any number of screens. Two live-switchable layouts — **Hero** (large timer, rotating info panels) and **Broadcast** (scorebug, leader rail, payout ticker, banners) — plus themes, custom colours, club logo, tones, voice announcements, and custom event sounds. See [Running the clock](docs/06-running-the-clock.md).

  ![Broadcast clock layout with scorebug, chip and bounty leader rail, and payout ticker](docs/screenshots/clock-broadcast.png)

- **Dashboard** (`/`): Live tournament hero card, one-tap quick-start profile cards, upcoming events, season standings with rank movement, recent results, and club branding upload.

  ![Dashboard with the Happening now hero for the live tournament and quick-start profile cards](docs/screenshots/dashboard.png)

- **Control room & phone remote** (`/admin/tournaments/<id>`): Start/pause, skip levels, adjust time, hand-for-hand mode, check-ins/waitlists, auto-balanced seating (with a public **Find your seat** QR table map at `/seat/<id>`), busts, undo, rebuys, re-entries, surrender-and-re-enter, add-ons, chip counts, ICM/chip-chop/even deals, and finalize. On phones it adapts into a one-thumb remote with a pinned clock header, bust sheet, 12-second undo strip, and bottom thumb bar.

  <table>
    <tr>
      <td><img src="docs/screenshots/dashboard-mobile.png" width="220" alt="Phone dashboard with live tournament and app install prompt"></td>
      <td><img src="docs/screenshots/control-room-mobile.png" width="220" alt="Phone control room with pinned clock header and bottom thumb bar"></td>
      <td><img src="docs/screenshots/bust-sheet-mobile.png" width="220" alt="Bust-out bottom sheet for bounty attribution"></td>
      <td><img src="docs/screenshots/clock-mobile.png" width="220" alt="Tournament clock on a phone"></td>
    </tr>
  </table>

- **Profiles & structure planner**: Reusable templates (seeded with NLHE, PLO, PLO5, Drawmaha, Christmas Progressive Bounty, and rotating $50/$100/$150 Event Credit formats). Each tournament snapshots its settings at creation. Use **Plan my structure…** to build blind levels, chip breakdowns, and colour-ups from expected players and target hours. See [Tournaments](docs/05-tournaments.md).
- **Bounties & money math**: Fixed, Mystery, and Progressive (PKO) bounties. Each buy-in and re-entry splits cleanly into prize pool, bounty, promo, house fee, and per-player **Event credit** (pending until finalize, redeemable under **Admin → Event credit**, separate from host credit). Payouts auto-scale (~top 15%) or use custom percentages, capped by unique players and reconciled strictly on finalize.
- **Cash games & mixed nights**: Open tables with seats and waitlists, buy-ins, top-ups, cash-outs by chip denomination, signed adjustments, edit/void audit history, live timers and hourly rates, table balancing, and cash drawer reconciliation. Link a cash session to a tournament to seat busted players in one tap. See [Cash games](docs/13-cash-games.md).
- **Payouts & optional settle-up**: Mark gross **Cash payouts** directly when buy-ins were collected in cash, or open **Optional · Settle deferred payments** (fewest transfers or host-as-bank) when the group settles nets at the end. See [Cash payouts](docs/05-tournaments.md#cash-payouts) and [Settle up](docs/13-cash-games.md#settle-up).
- **Game night & promotions**: Recurring invites, host-managed RSVPs, mixed-game rotations (`/rotation/<id>`), pot-limit and side-pot calculators, shareable recaps, shared promotion funds, high hands, bad beats, attendance draws, and a public TV board (`/promotions`). See [Game night tools](docs/14-game-night.md).
- **Players & seasons**: Public player stats pages (email, notes, and payment handles stay admin-only when a PIN is set) and season standings with square-root, inverse, table, or linear points formulas and optional best-N scoring. See [Players and seasons](docs/07-players-and-seasons.md).
- **Casting & TV kiosk**: Cast clocks, `/tv`, or `/promotions` to a Chromecast or Google TV via DashCast, or open `/tv` in any TV browser.
- **Optional host credit ledger** (off by default): Enable with `--credit` or `CREDIT_ENABLED=1` for an immutable player bank with FIFO debt ageing, limits, optional simple interest, and plain-text statements. See [Credit ledger](docs/08-credit-ledger.md).
- **Modular & LAN-safe**: Toggle `tournaments`, `cash`, `credit`, `seasons`, and `casting` per deployment. Protect admin pages with `ADMIN_PIN`, serve HTTPS on your LAN with `--tls` (for PWA install, with plain HTTP on port 3001 for TVs), and reach the server at `pokerclock.local`.

## Running

### Quick start (game night)

Download an installer or archive from [GitHub Releases](https://github.com/slawlor/poker-clock/releases), or build from source:

```sh
cargo build --release
ADMIN_PIN=123456 ./target/release/poker-clock run
```

`run` mode uses a persistent per-user database, falls back to the next free port if 3000 is busy, prints LAN URLs and a QR code, and opens `/admin` in your browser. See [Quick start](docs/02-quick-start.md) and [Installation](docs/01-installation.md).

### Docker

Pull the multi-arch image (`linux/amd64`, `linux/arm64`) or use [`docker-compose.yml`](docker-compose.yml):

```sh
docker pull ghcr.io/slawlor/poker-clock:0.10.1

# Persistent game (named volume)
docker run --rm --name poker-clock -p 3000:3000 \
  -e ADMIN_PIN=123456 -v poker-clock-data:/data \
  ghcr.io/slawlor/poker-clock:0.10.1

# Ephemeral demo (in-memory DB, discarded on exit)
docker run --rm -p 3000:3000 ghcr.io/slawlor/poker-clock:0.10.1 --ephemeral
```

The container runs as UID/GID `10001:10001` with `/data/poker-clock.db`. See [Installation → Docker](docs/01-installation.md#docker) for Compose, host mounts, and networking notes.

### Installers & services

On macOS (recommended, no Gatekeeper prompt) and Linux with Homebrew:

```sh
brew install slawlor/poker-clock/poker-clock
```

Native installers are also published for Windows (`.msi`), macOS (universal `.pkg`), Debian/Ubuntu (`.deb`), and Fedora/RHEL (`.rpm`). Downloads are unsigned — verify `SHA256SUMS` (and `SHA256SUMS.sigstore.json` with `cosign`) before clicking through OS prompts. See [Installation](docs/01-installation.md#verifying-downloads).

To start Poker Clock automatically at login or boot on Linux (systemd), macOS (launchd), or Windows (SCM):

```sh
poker-clock service install          # register, enable, and start
poker-clock service status           # 0 running, 3 stopped, 4 not installed
poker-clock service stop
poker-clock service start
poker-clock service uninstall        # add --purge to also delete config/data/logs
```

See [Running as a service](docs/04-running-as-a-service.md) for `--system`, firewall rules, and platform paths.

### Configuration & CLI

Settings resolve in order: **CLI flag > environment variable > TOML config file > default**. Run `poker-clock --help` or see [Configuration](docs/03-configuration.md) and the [CLI reference](docs/12-cli-reference.md).

Common flags:

| Flag | Env var | Default | Purpose |
| --- | --- | --- | --- |
| `--config <path>` | `POKER_CLOCK_CONFIG` | discovered | TOML config file (`--no-config` disables) |
| `--bind <ip>` / `-p <port>` | `BIND_ADDRESS` / `PORT` | `0.0.0.0` / `3000` | Listen address and port |
| `--database-path <path>` | `DATABASE_PATH` | `./poker-clock.db` | SQLite file (`--ephemeral` for in-memory) |
| `--admin-pin <pin>` | `ADMIN_PIN` | unset | Admin PIN (prefer env var; empty is an error) |
| `--tls` / `--http-port <p>` | `TLS` / `HTTP_PORT` | off / `3001` | Self-signed HTTPS + read-only HTTP TV port |
| `--mdns-name <name>` | `MDNS_NAME` | `pokerclock` | Advertise `<name>.local` (`--no-mdns` disables) |
| `--credit` / `--no-cash` / … | `CREDIT_ENABLED`, … | credit off, rest on | Enable/disable feature modules |
| `--log-level` / `--log-file` | `LOG_LEVEL` / `LOG_FILE` | `info` / stderr | Logging level, filter, JSON format, rotating file |
| `--no-update-check` | `UPDATE_CHECK` | on | Disable daily GitHub Releases check |

Subcommands: `serve` (default), `run`, `config init|check|path`, `backup`, `restore`, `healthcheck`, `service`, `version`.

## How a tournament flows

![Control room with live clock controls, player registration and two balanced tables](docs/screenshots/control-room.png)

1. **Create**: Go to **Admin → Tournaments → New** (or tap a Quick start card on the dashboard), choose a profile, and adjust any one-off settings or levels.
2. **Register & seat**: Register players as they buy in, draw seats if desired, and click **▶ Start clock**.
3. **Run**: Tap **Bust** as players go out (picking the bounty winner in bounty games). Record re-entries, rebuys, and add-ons in one tap. Use **Hand for hand** on the bubble.
4. **Finalize**: Click **Finalize tournament** when heads-up ends (or apply a deal / set manual finish positions first). Payouts, bounties, points, and event credit lock and vest.
5. **Pay out**: Open [Cash payouts](docs/05-tournaments.md#cash-payouts) to track bounties already handed out and mark remaining prizes paid.

## Data & backups

- **SQLite backup** (`poker-clock backup [dir]`): Consistent snapshot of the database, PIN secret, and TLS files — safe while serving. Restore with `poker-clock restore <dir> [--force]` while the server is stopped. Preserves everything, including game nights, RSVPs, drawer counts, and cash corrections.
- **Portable JSON** (**Admin → Import & export**): Export all data or a subset (`players`, `profiles`, `seasons`, `season`, `tournaments`). Preview imports safely on a scratch copy before saving. See [JSON import](docs/10-data-and-backups.md#json-import).
- **Starter migration**: Load players, templates, seasons, or opening credit history from another system via **Import from another system** (`/admin/bootstrap/`). See [Import from another system](docs/10-data-and-backups.md#import-from-another-system).
- **Promotions**: Export and restore promotion journals separately under **Admin → Promotions**. See [TV and data](docs/14-game-night.md#tv-and-data).
- **CSV & print**: Download Results CSV, Standings CSV, Player CSV, Cash CSVs, and printable Structure sheets.

![Import preview showing new and matching records before saving](docs/screenshots/import-preview.png)

## API

Open **Admin → REST API** (`/admin/api/`) for the bundled Swagger UI, or download the OpenAPI 3.0.3 spec from `GET /api/openapi.json`. Live clock state streams over WebSocket at `/ws/tournaments/<id>`. Money values are integer cents and durations are seconds. See the [REST API guide](docs/10-data-and-backups.md#rest-api-and-swagger-ui).

## Architecture

Single Rust binary (`axum` + `tokio` + bundled `rusqlite`):

- `src/main.rs`, `src/config.rs`, `src/auth.rs`, `src/modules.rs` — CLI, config, sessions, CSRF, module gating
- `src/db.rs`, `src/state.rs`, `src/money.rs`, `src/structure.rs` — SQLite schema, 250 ms clock engine, WebSocket hub, payout/points/structure math
- `src/api.rs`, `src/api/` — REST handlers (`cash`, `cast`, `credit`, `drawer`, `event_credit`, `mixed`, `nights`, `payouts`, `promotions`, `settle`, `sounds`, `transfer`, `bootstrap`, `openapi`)
- `src/pages.rs`, `src/help.rs`, `src/bindings.rs` — embedded HTML/JS pages, `/help` renderer, `ts-rs` TypeScript bindings
- `static/`, `ui/`, `ui/dist/` — page markup/CSS, TypeScript sources, and compiled browser scripts embedded at build time

## Development

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
```

For UI work (Node 24, `npm ci --ignore-scripts` once):

```sh
npm run bindings  # regenerate ui/backend.d.ts after changing Rust wire types
npm run build     # type-check and build ui/dist/ and ui/controls.d.ts
npm run check     # verify checked-in assets match sources
npm test          # run frontend unit and syntax tests
```

Commit generated files (`ui/backend.d.ts`, `ui/controls.d.ts`, `ui/dist/`) alongside their sources. Package-manager manifest templates live in [`packaging/`](packaging/README.md). See [SECURITY.md](SECURITY.md) for vulnerability reporting and dependency audit status.
