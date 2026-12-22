# ♠️ Poker Clock — home game manager

[![CI](https://github.com/slawlor/poker-clock/actions/workflows/ci.yml/badge.svg)](https://github.com/slawlor/poker-clock/actions/workflows/ci.yml)
[![Latest release](https://img.shields.io/github/v/release/slawlor/poker-clock)](https://github.com/slawlor/poker-clock/releases/latest)

Poker Clock is a home game manager for poker night, written in Rust as
a single self-contained binary. It runs the tournament clock (buy-ins /
rebuys / re-entries / add-ons / bounties and payouts), cash games with
seats and a waitlist, cash payouts and optional deferred payments,
season-long points standings, and casting the clock to a TV — plus an
optional host credit ledger, off by default. Everything lives in one
SQLite file, served as a web UI you can put on the TV and drive from
your phone. No account, no cloud, no rake.

![Live tournament clock showing blinds, registration and break countdowns, payouts and player bounties](docs/screenshots/clock.png)

📖 **[Read the manual](docs/README.md)** — installation, quick
start, configuration, running as a service, tournaments, cash games
and settle-up, casting, the optional credit ledger, mobile/PWA,
backups, troubleshooting and the CLI reference, chapter by chapter. The same manual is built into the app at `/help` (Help in the navigation) with full-text search, offline and without the admin PIN.

[Get started](#running) · [Tournament setup](#tournament-setup-and-late-registration) · [Import and export](#portable-imports-and-exports)

## Features

- **Clock display** (`/clock/<id>`): huge countdown, blinds/ante, next
  level, players left, entries, prize pool, average stack, payout table,
  break state. Open it on as many screens as you like — every screen stays
  in sync over WebSocket, server-authoritative, auto-reconnecting.
  Two layouts, switchable live per tournament under **Clock appearance**
  (or set on the profile): **Hero** (default) — giant timer with a level
  progress bar, next-then preview, rotating side panel (payouts, bounty
  leaders, structure ahead, players, info) and a five-stat strip; and
  **Broadcast** — sports-TV scorebug, segmented per-minute progress,
  chip/bounty leader rail, scrolling payout ticker and full-width state
  banners. Colour always means something in both: red is the final
  minute or hand-for-hand, amber is the bubble or a break coming, blue
  is a break. Themes and custom colours apply to either layout.

  ![Broadcast clock layout with scorebug, chip and bounty leader rail, and payout ticker](docs/screenshots/clock-broadcast.png)
- **Dashboard** (`/`): a "Happening now" hero card for the live
  tournament, one-tap quick-start cards for every profile (buy-in split
  shown up front), upcoming tournaments, season standings with movement
  arrows, recent results, and the club branding card.

  ![Dashboard with the Happening now hero for the live tournament and quick-start profile cards](docs/screenshots/dashboard.png)
- **Control room** (`/admin/tournaments/<id>`): start/pause/resume, skip
  levels, adjust time, hand-for-hand bubble mode, register players (or
  quick-add by name), record rebuys / re-entries / add-ons, bust players
  (with "who busted them" for bounties), undo a bust, set finish
  positions manually for chops, and finalize to lock payouts, bounties
  and points. **Copy tournament** (also on the tournaments list)
  duplicates the settings/structure snapshot into a fresh scheduled
  tournament — no entries or results — and opens its control room. On a phone it becomes a one-thumb remote: pinned clock
  header, summary chips, stack-sorted player cards with big actions, a
  bust-out bottom sheet, a 12-second undo strip, and a bottom thumb bar.
- **Profiles**: reusable tournament templates — game (NLHE, PLO, Drawmaha,
  Omaha Hi-Lo, Mixed…), buy-in, starting stack, bounty portion, promo
  portion, rebuy / re-entry / add-on rules (cost, chips, max per player,
  through which level), blind structure editor with breaks, payout
  structure, points formula. **Copy** (on the profiles list and in the
  profile editor) duplicates a template and opens the copy for tweaking. Editing a profile never
  changes a tournament already created from it (settings are snapshotted).
  Seeded templates include the regular $100/$120 re-entry and bounty
  formats plus **Christmas Progressive Bounty**: $100 = $37 prize pool +
  $24 progressive bounty + $24 Twelve Hands + $10 Three Kings + $5
  promotions (the $39 of promo slices ride in the promo portion), 25,000
  stack, 18-minute levels, no antes.
- **Surrender-and-re-enter**: while the re-entry window is open, a live
  player's **Surrender + re-enter** button in the control room gives up
  their stack and buys a fresh entry — handy at the first break of the
  Christmas format. It counts as a re-entry for the per-player cap,
  pools and points; the bounty resets to its starting head value, and
  the surrendered head value (the grown head in progressive games) is
  disposed of per the tournament's **Surrendered bounty goes to**
  setting: **prize pool** (default — added to the pot), **winner**
  (stays unclaimed and the champion collects it), or **removed**
  (leaves play and the bounty pool shrinks). The setting lives on the
  profile and is snapshotted into each tournament; pool displays
  reflect it live. Tournaments created before this option keep their
  old behaviour (fixed bounties to the winner, progressive heads
  removed) until edited. Chips in play assume
  the surrendered stack was a starting stack unless a chip count was
  recorded for the player. Not available in mystery bounty tournaments
  (it would strand an envelope).
- **Players**: roster with nickname/email/notes (email and notes are
  admin-only when a PIN is set; the public API serves name/nickname
  only); each player gets a public stats page (events, wins, cashes,
  points, bounties, net, full history).
- **Seasons**: series of tournaments with points standings. Points formulas:
  square-root (`base × √(entries ÷ place)`), inverse, fixed table, or
  linear — set per profile or overridden per season, plus participation
  points and optional "best N results count". Tie-breakers: wins, top-3
  finishes, total won.
- **Money math**: prize pool carves the bounty, promo and house-fee
  portions out of buy-ins and re-entries (rebuys/add-ons count in
  full), so a re-entry must cost at least the bounty + promo +
  house fee it funds; the promo and house-fee slices leave the pool
  and are discarded at finalize exactly as displayed; auto payout table
  (~top 15% paid) or custom percentages, with paid places capped at the
  number of unique players so re-entries can't create places nobody can
  finish in; payouts rounded to whole dollars with the remainder to 1st
  place. In fixed-bounty games the winner collects their own bounty plus
  any unclaimed heads (no-hunter busts, manual finishes), so the bounty
  pool always pays out in full; surrendered heads follow the
  tournament's surrender disposition (above), and finalize conserves
  money exactly in every mode. Finalize refuses to run unless finish
  positions are exactly 1st..last and payouts add up to the pool.
- **Cash games**: cash sessions with seats and a waitlist, buy-ins
  (with a confirm-past-the-range warning that top-ups, repeated
  buy-ins and edits cannot walk around, and a warning on
  cash-outs larger than everything on the table), top-ups,
  cash-outs by counted chip value, signed adjustments,
  per-player in/out/net, money on table and a balancing chip
  count before closing. Closing with players still seated or
  chips counted on the table confirms specifically (the session
  is not settle-ready until everyone cashes out individually)
  and marks everyone left; reopening excludes the closed gap
  from elapsed/seated time. Entries are editable (original
  amount kept as an audit trail) and voidable, never deleted.
  Admin-only, on by default (`--no-cash` turns it off).
- **Settle-up**: cash sessions and finished tournaments get a
  who-pays-whom panel — fewest-transfers minimisation or
  host-is-bank, one saved paid checklist per night (saving a
  different mode/host/absorb setting, or the combined
  mixed-night checklist, replaces the old one and confirms
  before replacing paid/recorded marks), an explicit residual
  for money
  that left the pool (promo/house-fee slices, adjustments) that the host can
  absorb, PayPal.Me amount links and Interac e-Transfer
  instructions from admin-only roster payment handles, a
  copy/email/download text recap, and an optional
  record-in-credit-ledger action per transfer. Gates per source
  module; checklists and handles travel in exports.
- **Feature modules**: major features switch per deployment —
  `tournaments` (clock, profiles, seating), `cash` (cash-game
  sessions), `credit` (host credit ledger), `seasons` (points,
  standings) and `casting` (clock to a TV). Everything is on by
  default except credit. A disabled module's pages and API routes
  return 404, its nav links and admin cards are hidden, exports
  omit its data and imports skip its sections with a note;
  existing data is kept, so re-enabling restores it. Seasons and
  casting need tournaments (switching either on without it warns
  at startup and serves it as off); cash and credit stand alone,
  so `--no-tournaments` gives a cash-only deployment (player
  pages then show no retained tournament history, the dashboard
  shows a cash-games card, and running clocks are not advanced
  while the module is off). Configure via flags, `*_ENABLED`
  env vars or `[modules]` in the config file;
  `GET /api/features` reports the switches.
- **Host credit** (optional module, **off by default**; enable per
  deployment with `--credit` or `CREDIT_ENABLED=1`): a player bank for
  hosts who run credit. With the module off, credit routes return 404,
  the admin UI shows no credit surfaces, exports omit credit data, and
  a fresh database doesn't even create the credit tables — existing
  credit data is left untouched, so re-enabling restores it. When
  enabled it lives at `/admin/credit` (admin-only). Each player has a signed balance — positive is money
  held on deposit for them, negative is money they owe the host — backed
  by an immutable transaction ledger (deposited / withdrew / borrowed /
  paid back / interest / adjustment; corrections are offsetting entries,
  never deletions). Configurable policy: host name and currency symbol
  for statements,
  same-night repayment reminder, grace period (default 21 days) after
  which debts flag overdue, optional annual interest rate (off by
  default; simple interest on unpaid principal past the grace period,
  previewed and posted explicitly), per-player credit limits with a
  host-wide default (over-limit borrows warn or block, per policy), and
  payment-instructions text. Debt ageing is FIFO against repayments.
  Credit limits apply to negative adjustments as well as borrows
  ("block" mode blocks both), entries cannot be future-dated, and
  backdating to before the last interest posting asks for
  confirmation. Voiding an interest posting makes its period
  chargeable again. Currency symbols may be letters (`kr`, `CHF`)
  as well as symbols (`$`, `€`); statements round-trip through
  import either way.
  Generate a plain-text statement / payment notice per player
  (`<Player Name>.txt`: current balance, recent transactions newest
  first with running balances, prior-balance row, payment instructions
  when money is owed), download all statements combined, copy one to
  the clipboard, or open a prefilled email when the player has an email
  on file. An existing statement in the same format can be imported to
  seed an empty account (running balances validated, all-or-nothing).
  The tournament control room shows entered players' balances with
  quick borrow / paid-back / withdraw actions; credit entries never
  touch prize or bounty pools. With the module enabled, credit
  settings, accounts and transactions travel in all-data (and players)
  JSON exports and are deduped on re-import; importing a file that
  carries credit data while the module is off skips the ledger (the
  import report says so) and imports everything else. Older exports
  import unchanged.
- **Admin PIN** (optional): set `ADMIN_PIN` and the admin pages plus all
  mutating API calls require it. Clock/dashboard/standings stay public —
  handy on a home LAN. Login creates a server-side session
  (tower-sessions, stored in the same SQLite database; 30-day
  inactivity expiry, HttpOnly cookie, `Secure` when you log in over
  HTTPS) — the PIN itself is never stored in the browser or the
  database (sessions carry a random epoch; the change-detection
  verifier is keyed by a secret in `<database>.secret`, next to the
  database with owner-only permissions, like the database file
  itself). Changing the PIN signs every device out, and **Admin →
  Session → Log out** ends a session server-side. Mutations also
  reject cross-origin browser requests (`Origin`/`Referer` must match
  the host), so another website cannot ride the admin cookie. This is LAN-grade auth for a single
  shared PIN: no login rate limiting and no user accounts, by
  design. A longer PIN (6+ digits, or a passphrase) is still a good
  idea, and a public-internet deployment would want multi-tenant
  auth instead.
- **Club logo**: drag-and-drop a PNG, JPEG, WebP or SVG (up to 2 MiB,
  checked by content) onto the **Club branding** card on the dashboard
  (or **Admin → Club logo**). It shows on the clock display (both
  layouts), dashboard and admin header, the printable structure sheet
  and the browser favicon, is stored in the database (survives
  restarts and the Docker volume), and travels in all-data JSON exports.
  Replace or remove it from the same card; no logo means a designed
  spade tile fallback.

## Running

### Docker

Build locally with `docker build -t poker-clock .` or pull the published image.

```sh
docker pull ghcr.io/slawlor/poker-clock:0.7.0
```

Or use the [compose example](docker-compose.yml) in this repo —
`docker compose up -d` (localhost-only by default; set
`ADMIN_PIN` and switch the port binding for LAN access),
named volume for the
database, version-pinned image, hardened container
(read-only rootfs, dropped capabilities), healthcheck wired
to `poker-clock healthcheck`. To build the image yourself from a
checkout:

```sh
docker build -t poker-clock .
```

**Persistent game** — use a named volume to keep the SQLite database when
you replace the container. Repeat the run command with the same volume
to reopen the game.

```sh
docker run --rm --name poker-clock -p 3000:3000 \
  -v poker-clock-data:/data poker-clock
```

**Ephemeral game** — use an in-memory database for a demo or a one-off
game. All records disappear when the process exits. Export any results
you want to keep before stopping it.

```sh
docker run --rm -p 3000:3000 poker-clock --ephemeral
```

Open <http://localhost:3000>. The examples publish the port on all host
interfaces for LAN access. Set `ADMIN_PIN` in your shell and pass
`-e ADMIN_PIN` before the image name to protect the admin pages. The
optional host credit module is off unless you pass `-e CREDIT_ENABLED=1`
(or append `--credit` after the image name).
For access from the host alone, use `-p 127.0.0.1:3000:3000`.

The container runs as UID/GID `10001:10001` with working directory `/data`.
To use a host directory, replace the volume argument with
`-v "/absolute/path/to/game:/data"`. Make the directory writable by that
user and mount the whole directory so SQLite can create its WAL and
shared-memory files. The default file is `/data/poker-clock.db`. With no
mount the file lives in the container's writable layer and disappears
when the container is removed.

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

### Installers

The v0.7.0 release workflow packages these native installers. CI builds
and tests each installer on every pull request.

| Platform | File | Installs |
| --- | --- | --- |
| Windows x86_64 | `poker-clock-<version>-windows-x86_64.msi` | Per-machine to `Program Files\Poker Clock`, Start Menu shortcuts ("Poker Clock" = `run` mode, "Poker Clock Admin" = browser), system PATH entry, and — unless you uncheck it in the Customize dialog — the Windows Service registered and started (firewall rules included). Silent: `msiexec /i <file>.msi /qn` (add `ADDLOCAL=Application,PathFeature` to skip the service). Uninstall deregisters the service and firewall rules but keeps config/data/logs in `%ProgramData%\Poker Clock`. |
| macOS universal | `poker-clock-<version>-macos-universal.pkg` | Universal (Apple silicon + Intel) binary to `/usr/local/bin/poker-clock`, man page, shell completions, docs in `/usr/local/share/doc/poker-clock/`. Does **not** register a service; run `poker-clock run`, or `poker-clock service install` (login) / `sudo poker-clock service install --system` (boot). Uninstall: `sudo /usr/local/share/doc/poker-clock/uninstall.sh` (`--purge` also deletes config/data/logs). |
| Debian/Ubuntu amd64 + arm64 | `poker-clock_<version>-1_<arch>.deb` | Binary to `/usr/bin`, systemd unit (shipped, **not** auto-enabled), conffile `/etc/poker-clock/config.toml`, man page + bash/zsh/fish completions. `sudo apt install ./poker-clock_*.deb`, then `sudo systemctl enable --now poker-clock`. Remove keeps config + `/var/lib/poker-clock` data; `apt purge` deletes them. |
| Fedora/RHEL x86_64 + aarch64 | `poker-clock-<version>-1.<arch>.rpm` | Same layout as the .deb. `sudo dnf install --nogpgcheck ./poker-clock-*.rpm` (unsigned), then enable the service as above. Erase keeps config (modified conffile saved as `.rpmsave`) and data. |

**Unsigned installers — the click-through.** Signing certificates
cost money this project doesn't spend, so the downloads are
unsigned and your OS will warn once:

- **Windows SmartScreen:** "Windows protected your PC" →
  **More info** → **Run anyway**. (Verify `SHA256SUMS` first if
  you want to be sure the file is the one CI built.)
- **macOS Gatekeeper:** right-click (or Control-click) the `.pkg`
  → **Open** → **Open** again in the dialog. If macOS still
  refuses ("cannot be opened because the developer cannot be
  verified" with no Open button), go to **System Settings →
  Privacy & Security**, scroll to the blocked-installer message,
  and click **Open Anyway**, then re-open the `.pkg`. The
  installed binary itself is not quarantined once the package
  installs; on first service start macOS may separately ask for
  **Local Network** permission (needed for LAN access and
  `pokerclock.local`).

After installing, see [Running as a service](#running-as-a-service)
for service management, config/data/log locations per platform,
and the admin PIN.

### Build from source

```sh
cargo run --release
# or: cargo build --release && ./target/release/poker-clock
```

Then open <http://localhost:3000>. On game night:

- TV / big screen: `http://<host>:3000/clock/<tournament-id>`
- Your phone: `http://<host>:3000/admin` → tournament → control room

### Command-line options, config file and subcommands

Run `poker-clock --help` for all options. Settings resolve with
precedence **command-line flag > environment variable > config file >
built-in default**. With no config file present, behaviour is exactly
the flag/env-only behaviour.

| Option | Environment variable | Default | Purpose |
| --- | --- | --- | --- |
| `--config` | `POKER_CLOCK_CONFIG` | discovered | TOML config file to load |
| `--no-config` | — | Off | Do not load any config file |
| `--bind` | `BIND_ADDRESS` | `0.0.0.0` | Listening address for HTTP and WebSockets |
| `-p`, `--port` | `PORT` | `3000` | Listening port |
| `--database-path` | `DATABASE_PATH` | `./poker-clock.db` | SQLite file in a writable directory |
| `--ephemeral` | — | Off | In-memory SQLite for the lifetime of the process |
| `--admin-pin` | `ADMIN_PIN` | Unset | PIN for the admin UI and protected API calls |
| `--tls` / `--no-tls` | `TLS` | Off | Serve HTTPS with a generated self-signed certificate |
| `--tls-cert` | `TLS_CERT` | Unset | Your own TLS certificate PEM (implies `--tls`; needs `--tls-key`) |
| `--tls-key` | `TLS_KEY` | Unset | Your own TLS private key PEM (needs `--tls-cert`) |
| `--tls-dir` | `TLS_DIR` | `tls/` next to the DB | Where the generated cert/key live |
| `--tls-regenerate` | — | Off | Regenerate the self-signed certificate (devices must re-trust) |
| `--http-port` | `HTTP_PORT` | `3001` | With `--tls`, plain-HTTP TV port (`0` disables) |
| `--http-admin` / `--no-http-admin` | `HTTP_ADMIN` | Off | Allow admin over the plain-HTTP port (cleartext PIN/session) |
| `--mdns-name` | `MDNS_NAME` | `pokerclock` | mDNS/Bonjour name to advertise (`<name>.local`) |
| `--mdns` / `--no-mdns` | `MDNS_ENABLED` / `NO_MDNS` | On | Advertise an mDNS/Bonjour name |
| `--tournaments` / `--no-tournaments` | `TOURNAMENTS_ENABLED` | On | Tournaments module (clock, profiles, seating) |
| `--cash` / `--no-cash` | `CASH_ENABLED` | On | Cash-game module (cash sessions) |
| `--credit` / `--no-credit` | `CREDIT_ENABLED` | Off | Enable the optional host credit ledger module |
| `--seasons` / `--no-seasons` | `SEASONS_ENABLED` | On | Seasons module (points, standings; needs tournaments) |
| `--casting` / `--no-casting` | `CASTING_ENABLED` | On | Casting module (clock to a TV; needs tournaments) |
| `--log-level` | `LOG_LEVEL` | `info` | `error`, `warn`, `info`, `debug` or `trace` |
| `--log-filter` | `RUST_LOG` | Unset | `RUST_LOG`-style filter directives; overrides log level |
| `--log-format` | `LOG_FORMAT` | `text` | `text` or `json` log lines |
| `--log-file` | `LOG_FILE` | Unset | Also append log lines to this file |
| `--update-check` / `--no-update-check` | `UPDATE_CHECK` | On | Daily GitHub Releases check for the Admin update banner |

Boolean env vars accept the usual spellings (`1/true/yes/on`,
`0/false/no/off`). The `--no-*` flags (module flags, `--no-tls`,
`--no-mdns`, `--no-http-admin`, `--no-update-check`) override both
the config file and the corresponding env var, so they work as an
escape hatch in service units/compose files that set the env var;
if both spellings are given, the `--no-*` form wins. For module
switches an empty env value (`CASH_ENABLED=`) means unset, and a
module flag overrides even an unparsable env value without parsing
it; an unparsable value with no flag is a startup error. Use either a
database path or `--ephemeral` (`database_path = ":memory:"` in a
config file is an error — it would silently lose data on restart.
`port = 0` lets the OS assign a free port, which `config check`
warns about since clients/healthcheck cannot know it in advance;
`http_port = 0` disables the TV listener). An empty PIN (`admin_pin = ""`, `ADMIN_PIN=`,
`--admin-pin ""`) is a startup error, never "no PIN". Prefer
`ADMIN_PIN` over a command-line PIN to keep it out of process
listings.

```sh
./poker-clock --port 8080 --database-path /var/lib/poker-clock/game.db
./poker-clock --bind 127.0.0.1 --ephemeral
```

**Config file.** TOML, every key optional, unknown keys are errors.
Discovery order: `--config`/`POKER_CLOCK_CONFIG`, then
`./poker-clock.toml`, then the per-user location
(`$XDG_CONFIG_HOME/poker-clock/config.toml`,
`~/Library/Application Support/Poker Clock/config.toml`, or
`%APPDATA%\Poker Clock\config.toml`), then the system location
(`/etc/poker-clock/config.toml`,
`/Library/Application Support/Poker Clock/config.toml`, or
`%ProgramData%\Poker Clock\config.toml`). The startup banner names
the file used. Relative paths in the file resolve relative to the
file's directory. **Trust note:** `./poker-clock.toml` in the
working directory is trusted wholesale — it can set the admin PIN,
database/TLS/log paths, bind address and modules — so only run
the binary in directories you trust (not inside an extracted
archive or shared folder), or pass `--config <path>`/`--no-config`.
When a working-directory config sets those keys, startup prints a
loud warning naming them. `config check` validates the same
flag/env override layer `serve` would run with, and prints the
effective bind/port/database. See
[`docs/poker-clock.example.toml`](docs/poker-clock.example.toml), or
generate one:

```sh
./poker-clock config init            # commented example, per-user location
./poker-clock config init --service  # system/service locations
./poker-clock config check           # validate what would be loaded
./poker-clock config path            # which file would be loaded
```

**Logging.** Diagnostics go to **stderr** (timestamped, level-gated;
colours only on a terminal), so stdout stays clean for the listening
line, `run`-mode URLs/QR code and subcommand output. Set the level
with `--log-level`/`LOG_LEVEL` or `[logging] level`
(`error|warn|info|debug|trace`), or use `RUST_LOG`-style directives
for per-target control — `--log-filter`, the `RUST_LOG` env var, or
`[logging] filter`, e.g. `RUST_LOG=poker_clock=debug,mdns_sd=warn`
(flag/env beats config; a filter overrides the level).
`[logging] format = "json"` (or `--log-format json`) emits JSON
lines for log collectors. `[logging] file = "/path/pc.log"` (or
`--log-file`) also appends to a file, creating parent directories;
stderr stays on unless `[logging] stderr = false`. The file sink
rotates by size (10 MiB, keeping `pc.log.1` … `pc.log.3`), which is
what the Windows/macOS service installs use; systemd installs log
to the journal instead. A log file that cannot be opened fails
startup, naming the path.

**Subcommands.** Bare `poker-clock` (with or without flags) serves,
exactly as before; `serve` is the same thing spelled out.

| Command | Purpose |
| --- | --- |
| `poker-clock run` | One-time game night: persistent per-user database, next-free-port fallback, LAN URLs + terminal QR code, opens the admin page (`--no-qr` / `--no-open` to suppress). TLS off unless configured/flagged. |
| `poker-clock config init\|check\|path` | Create/validate/locate the config file |
| `poker-clock backup [dir]` | Consistent backup bundle (database + PIN secret + TLS dir); safe while serving |
| `poker-clock restore <dir> [--force]` | Restore a bundle; refuses while a server holds the database |
| `poker-clock healthcheck [--url …]` | Exit 0 if a running instance answers `/health` (for Docker/systemd) |
| `poker-clock service install\|uninstall\|start\|stop\|status` | Manage the OS service (next section) |
| `poker-clock version` | Print version |

### Running as a service

`poker-clock service install` registers the binary with your OS
service manager so the clock starts at boot/login, restarts if it
crashes, and stops gracefully (a tournament in progress resumes
from the database on the next start — clock state is persisted).
The same commands work everywhere:

```sh
./poker-clock service install            # register + enable + start
./poker-clock service status             # state + config/data/log locations
./poker-clock service stop               # stop (stays installed)
./poker-clock service start
./poker-clock service uninstall          # deregister; config/data/logs kept
./poker-clock service uninstall --purge  # …and delete config, database, logs
                                        # (paths outside the service dirs are kept + reported)
```

Install creates the platform config file (with an absolute
database path) and data/log directories if they don't exist, and
**never overwrites an existing config** — re-running install after
replacing the binary is the upgrade path: it updates the
registration and restarts the service. `install --no-start`
registers without starting; `install --config <path>` points the
service at a config file of your choosing (created if absent).
After editing the config, restart with `service stop` +
`service start`. `service status` exit codes are scriptable:
**0** running, **3** installed but not running, **4** not
installed. While the service is running, a second copy on the
same database refuses to start and says so (single-instance lock).

| | Linux (systemd) | macOS (launchd) | Windows (Service) |
| --- | --- | --- | --- |
| Default install | per-user unit, starts at login, no sudo | LaunchAgent, starts at login, no sudo | system service, delayed auto-start at boot, needs Administrator |
| System-wide | `service install --system` (sudo): hardened unit, `DynamicUser`, starts at boot | `service install --system` (sudo): LaunchDaemon, starts at boot | — (already system-wide) |
| Registration | `~/.config/systemd/user/poker-clock.service` or `/etc/systemd/system/poker-clock.service` | `~/Library/LaunchAgents/com.pokerclock.server.plist` or `/Library/LaunchDaemons/…` | service `PokerClock` ("Poker Clock") in the SCM |
| Config | `~/.config/poker-clock/config.toml` or `/etc/poker-clock/config.toml` | `~/Library/Application Support/Poker Clock/config.toml` or `/Library/Application Support/Poker Clock/config.toml` | `%ProgramData%\Poker Clock\config.toml` |
| Database | `~/.local/state/poker-clock/` or `/var/lib/poker-clock/` | next to the config | `%ProgramData%\Poker Clock\data\` |
| Logs | journald: `journalctl [--user] -u poker-clock.service -f` | `~/Library/Logs/Poker Clock/poker-clock.log` (rotating; `/Library/Logs/…` for the daemon) | `%ProgramData%\Poker Clock\logs\poker-clock.log` (rotating) |
| Runs as | you (user unit) / a dynamic user (system unit) | you (agent) / `_pokerclock` service account (daemon; install refuses to run it as root) | virtual service account `NT SERVICE\PokerClock` |
| Restart on failure | `Restart=on-failure` | `KeepAlive` on crash | SCM recovery: restart after 5s/15s/60s |

Platform notes:

- **Linux:** a user service only runs while you have a session
  unless you run `loginctl enable-linger $USER` (headless boxes).
  For `--system`, the binary and config must be root-owned and
  not group/world-writable (install refuses otherwise — a system
  service executing a user-writable binary is a privilege-
  escalation path); `/usr/local/bin` is ideal. Secrets such as
  `ADMIN_PIN` belong in `poker-clock.env` next to the config
  (mode `0600`, loaded via `EnvironmentFile`), not in the
  world-readable system config. The system unit is hardened (`ProtectSystem=strict`,
  `PrivateTmp`, `NoNewPrivileges`, empty capability set unless
  you configure a port below 1024, only the data directory
  writable), so keep the database in `/var/lib/poker-clock`. If
  systemd is unavailable, install still writes the config and
  unit and tells you how to finish by hand.
- **macOS:** the LaunchAgent is the right default for a laptop or
  desktop that sleeps; use `--system` for an always-on machine
  that must serve before anyone logs in. On first start macOS may
  ask for **Local Network** permission for the binary (System
  Settings → Privacy & Security → Local Network) — LAN access and
  the `pokerclock.local` name need it granted. The daemon
  refuses to run as root: `--system` requires a hidden
  `_pokerclock` account (install prints the exact `dscl`
  commands to create it) and chowns the data/log directories
  and config (mode `0600`) to it.
- **Windows:** run install/uninstall from an elevated terminal
  (PowerShell → Run as Administrator). Install also adds named
  inbound firewall rules — **"Poker Clock"** (TCP, your configured
  port, plus the plain-HTTP TV port when TLS is on) and
  **"Poker Clock (mDNS)"** (UDP 5353), private/domain profiles
  and scoped to the poker-clock binary — and uninstall removes
  them (only rules it created). If you change the port in
  the config, re-run `service install` so the rule follows. The
  service runs as the virtual account `NT SERVICE\PokerClock`
  (install fails rather than falling back to LocalSystem), and
  the `%ProgramData%\Poker Clock` directories get a protected
  ACL (SYSTEM/Administrators/service account only). A
  pre-existing config there that non-admin users can write is
  refused, in case it was pre-planted. There is no console or Event Log source:
  the rotating log file above is the log, and the generated
  config points at it — don't remove the `[logging] file` lines.
- **Unsigned binaries:** releases are currently unsigned, so
  Windows SmartScreen / macOS Gatekeeper may warn about a
  downloaded binary before you can install it as a service. The
  service registration itself needs no signing.

### Install as an app (PWA)

Poker Clock is an installable web app: phones and tablets can add it to
the home screen and open it full-screen with its own icon, like a native
app. The server still runs on your LAN host (laptop, Raspberry Pi,
whatever runs the binary) — the installed app is just a client, and the
device still needs to be on the same Wi-Fi as the server. If the server
is unreachable, the app says so instead of showing a browser error.

<table>
  <tr>
    <td><img src="docs/screenshots/dashboard-mobile.png" width="220" alt="Phone dashboard with the Happening now card and the Install the app suggestion"></td>
    <td><img src="docs/screenshots/control-room-mobile.png" width="220" alt="Phone control room with pinned clock header, summary chips and bottom thumb bar"></td>
    <td><img src="docs/screenshots/bust-sheet-mobile.png" width="220" alt="Bust-out bottom sheet asking who busted the player, for the bounty"></td>
    <td><img src="docs/screenshots/clock-mobile.png" width="220" alt="Tournament clock on a phone, showing level, blinds, players left and prize pool"></td>
  </tr>
</table>

- **Android (Chrome):** open the dashboard and tap **Install app** when
  the card appears, or use Chrome's ⋮ menu → **Install app** /
  **Add to Home screen**.
- **iPhone/iPad (Safari):** open the dashboard, tap **Share**, then
  **Add to Home Screen**.

One browser rule to know: the install prompt and the offline shell need
a *secure context* — HTTPS, or `localhost` on the host machine itself.
Over plain `http://192.168.…` on the LAN, Android Chrome won't offer the
install prompt and the service worker won't register (everything else
works exactly as before). iOS home-screen adds work over HTTP, just
without the offline shell. For the full install experience on the LAN,
run the server with `--tls` (next section).

The clock display also holds a screen wake lock where the browser
supports it, so a tablet or TV stick showing the clock doesn't go to
sleep mid-level.

### HTTPS on your LAN (for PWA install)

`--tls` makes the binary serve HTTPS directly, with a self-signed
certificate it generates on first run and reuses after that (stored in
a `tls` directory next to the database; `--tls-dir` to move it,
`--tls-regenerate` to replace it). The certificate covers `localhost`,
the machine's hostname, `hostname.local`, and its LAN IP addresses,
and startup prints the URLs plus the certificate's SHA-256
fingerprint. It also covers the mDNS name (`pokerclock.local` by
default, see below), so the friendly name validates once trusted;
a certificate generated before the name was configured won't —
run once with `--tls-regenerate` to replace it (devices must
re-trust).

**Dual publish — phones HTTPS, TVs HTTP.** With `--tls`, both ports
serve at once, but the HTTP side is public/read-only (clock,
dashboard, standings): admin pages, login, mutations and
admin-only reads (cash, settle-up, credit, exports, …) are
HTTPS-only there, so the PIN, session cookie and admin data never
cross the LAN in cleartext — no-PIN mode included. `--http-admin` opts back into full admin over HTTP at
your own risk (see the security note below).

- **Phones/tablets (installable app):** `https://<host>:3000` —
  HTTPS is what unlocks the install prompt and offline shell.
- **TV displays:** `http://<host>:3001/clock/<tournament-id>` — plain
  HTTP on `--http-port` (default 3001; `0` disables it). TV browsers
  (Fire TV Silk, Google TV) can't click through self-signed warnings
  with a remote, so they never see one. Chromecast has no browser:
  use the **Cast to TV** card in the control room or Admin home
  (DashCast receiver; see the manual's Running the clock chapter),
  or open the HTTP URL — or the `/tv` picker — in a Google TV /
  Fire TV browser. WebSocket updates work on both sides,
  and everyone must be on the same Wi-Fi.

**Trusting the certificate (once per phone/tablet).** Until a device
trusts it, the browser warns — that's expected for self-signed.
Admin → **HTTPS** has the certificate download and steps; in short:

- **Android:** download the certificate, then Settings → Security &
  privacy → More security settings → Install a certificate → CA
  certificate, and pick the file.
- **iPhone/iPad:** open the downloaded file and install the profile
  (Settings → General → VPN & Device Management), then Settings →
  General → About → Certificate Trust Settings and enable full trust
  for Poker Clock.

After that the warning disappears and **Install app** appears. If the
browser shows a fingerprint, check it matches the one printed at
startup / shown in Admin — that's how you know it's really your
server. The private key never leaves the host (only the public
certificate is downloadable — even if a bring-your-own cert file is a
combined cert+key bundle, only the certificate blocks are served) and
is stored with owner-only permissions. The generated certificate is a
name-constrained CA: it is only valid for this server's own names
(`localhost`, hostname, `hostname.local`, the mDNS name, LAN IPs),
so trusting it
does not let it vouch for any other site. Certificates generated by
older versions were unconstrained; startup warns about those — run
once with `--tls-regenerate` to replace one (devices must re-trust).
Never commit the `tls` directory or `key.pem` to git; the repo's
`.gitignore` covers them, but a leaked key lets its holder impersonate
this server to every device that trusted the certificate.

**Alternatives.** `--tls-cert`/`--tls-key` take your own PEM pair —
for example from [mkcert](https://github.com/FiloSottile/mkcert),
whose local CA is nicer to trust if you already use it. If the server
has a real domain name, a reverse proxy with a public certificate is
cleanest (no per-device trust step), e.g. Caddy:

```
clock.example.com {
    reverse_proxy localhost:3000
}
```

(run Poker Clock without `--tls` behind it), or Tailscale Serve if
everyone is on your tailnet.

**Security note.** The plain-HTTP side is ordinary unauthenticated LAN
traffic for the public pages, exactly as before `--tls` existed, but
it no longer serves admin: login, admin pages and mutations on the
HTTP port are refused (403), and cookies are ignored there. That
matters because a session is valid on both listeners — logging in
over HTTP would put the PIN and a 30-day session cookie on the wire
in cleartext for any passive sniffer to replay over HTTPS. If you
really need admin over HTTP on a network you fully trust, pass
`--http-admin` (startup warns). Without `--tls` there is only the
HTTP listener and admin works there as before; set an admin PIN, and
disable the TV port with `--http-port 0` if it is reachable beyond
your LAN.

### Friendly LAN name (mDNS/Bonjour)

On startup the server advertises itself over mDNS/Bonjour as
**`pokerclock.local`** (change with `--mdns-name game-night`,
disable with `--no-mdns`), so nobody has to remember or retype a
LAN IP that changes with DHCP:

- **Phones/tablets:** `https://pokerclock.local:3000/` with
  `--tls` (the generated certificate covers the name), or
  `http://pokerclock.local:3000/` without it.
- **TV displays:** `http://pokerclock.local:3001/clock/<tournament-id>`
  on the plain-HTTP port.

Startup prints the `.local` URLs next to the IP URLs. If another
device already uses the name, the server registers a suffixed name
(`pokerclock-2.local`) and prints a warning with the actual name;
pick a unique `--mdns-name` to avoid that. Registration is
**best effort by design**: if multicast is blocked it logs one
warning and everything else works exactly as before via the IP
URLs. It is skipped when bound to loopback (`--bind 127.0.0.1`),
where the name could not reach the server anyway.

Platform reality, roughly:

- **macOS / iOS:** `.local` resolution is built in (Bonjour).
- **Android:** Chrome on Android 12+ generally resolves `.local`;
  some versions and OEM builds are flaky. If the name fails, use
  the IP URL once and install the app — the installed app keeps
  working either way.
- **Windows:** Windows 11 resolves `.local` natively; older
  Windows needs Bonjour (bundled with iTunes) installed.
- **Fire TV / Chromecast:** Silk's `.local` support is spotty and
  Chromecast has no browser, so for TV displays the **IP URL
  remains the reliable path**; try the name, fall back to the IP.
- **Docker:** mDNS is multicast, so the container needs host
  networking (`--network host`) for the name to reach the LAN. In
  the default bridge mode registration is a no-op in practice —
  use the IP URLs, or `--no-mdns` to silence it.
- **Networks:** some Wi-Fi setups (client isolation, multicast
  filtering, separate VLANs/SSIDs) block mDNS between devices.
  Same Wi-Fi, no isolation, and the name should just work.

## Data & backups

### Import from another system

Use **Admin → Import & export → Import from another system** to load
players, tournament templates, seasons or opening credit and ledger history.
Read the [migration guide](docs/10-data-and-backups.md#import-from-another-system)
for examples. The server hosts Swagger UI at `/admin/bootstrap/` and a
machine-readable [OpenAPI definition](src/api/bootstrap.openapi.json) at
`/api/data/bootstrap/openapi.json`. Preview first and keep the same source
IDs for safe retries.

### Portable imports and exports

Open **Admin → Import & export** (`/admin/data`). Choose **All data** for a
versioned Poker Clock JSON file, or export a roster, template, season
settings, tournament or season with tournament history. Tournament files
include linked players, seasons, templates, level snapshots, entries,
results, bounty history, seats, check-ins, waitlists and any custom
sounds they assign (all-data exports carry the whole sound library). Standings are
computed from the imported results. Treat files as private because they
include player emails, notes and — when the optional credit module is
enabled — (in all-data/players exports) the credit ledger. The admin
PIN stays outside the file.

Choose a file and **Preview import** to see additions and matches. The
preview merges into a scratch copy of the database, so it never blocks
the clock. **Import records** validates again and saves the batch
atomically. File IDs are remapped to local IDs. Matching player details
(excluding creation time), templates and seasons are reused. Different
details create separate records. A tournament with the same name,
scheduled date and creation timestamp *and* identical contents is
skipped as already imported; if its contents have changed, the preview
reports it as a conflict and you can choose to import it as a separate
copy (the existing tournament is never overwritten). Imported money
must reconcile: entry amounts must match the tournament settings, and
a finished tournament's positions, payouts, bounties and points must
add up to its pools and formulas. Running clocks arrive paused with
the time left at export. Imports are additive and limited to 64 MiB
per request.

### CSV downloads and printable structure sheet

**Results CSV** in the control room downloads one row per player
(finish, entries, spent, prize, bounties, points, net; money as plain
decimals for spreadsheets). **Standings CSV** on a season page does the
same for the season table. **Structure sheet** (control room, or next to
each profile) opens a print-friendly page with the buy-in breakdown,
entry rules, points formula, full blind structure and current payouts —
print it for the table or save as PDF.

**Player CSV** supports UTF-8 with a header row. Only `name` is required.
Optional columns are `nickname,email,notes,active,created_at`. Use true or
false for active and Unix seconds for creation time. The Data page offers
a blank CSV. CSV transfers roster information only.

![Import preview showing new and matching records before saving](docs/screenshots/import-preview.png)

### SQLite backup

Everything lives in the single SQLite file at `DATABASE_PATH`, kept
owner-only (`0600`, including WAL sidecars) because it holds player
emails/notes and live session IDs. `poker-clock backup [dir]`
writes a bundle (consistent database snapshot, PIN secret, TLS
files — symlinked cert/key files are copied by content, with any
skipped entries named in `MANIFEST.txt`) and is safe while
serving; `poker-clock restore <dir> [--force]` refuses while a
server holds the database, replaces files atomically without
following symlinks, and refuses to silently keep a PIN secret
that does not match the bundle (with `--force` the old secret is
removed so a fresh one is generated). Treat backups as private.
The `<database>.secret` file next to it keys the PIN verifier —
back it up too if you want logins to survive a restore, or delete
it to sign every device out. Symlinked database paths are
resolved to the real file, so the instance lock, secret and WAL
sidecars always sit next to the actual database. Databases from
older versions are upgraded in place on startup (new columns are added
with defaults; existing profiles/tournaments keep working, with a $0
promo and house-fee portion until edited; older exports import
with a $0 house fee).

## Tournament setup and late registration

In **Admin → Tournaments**, choose a profile first. Expand **Blind structure**
to edit small and big blinds, antes and minutes, move rows, or add breaks.
**Apply to all except breaks** sets the play duration in one step. The
buy-in, stack, bounty, promo, house fee and extra entry settings are also editable.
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

![Tournament setup with a late registration cutoff, equal pot-limit blinds and a scheduled break](docs/screenshots/tournament-setup.png)

## Running the room

![Control room with live clock controls, player registration and two balanced tables](docs/screenshots/control-room.png)


- **Hand-for-hand** (bubble play): **🤚 Hand for hand** in the control
  room freezes the level timer and puts a HAND FOR HAND banner on every
  clock screen. Press **Next hand** as each hand finishes (the screens
  show the hand count); the timer does not move during the mode.
  **End hand-for-hand** resumes the clock from where it froze if it was
  running when the mode started, or leaves it paused if it was already
  paused. Resume/start are blocked while the mode is on so the timer
  can't restart by accident.
- **Check in** and **Waitlist** track arrivals without taking money or
  adding chips. Buy in from either list before registration closes. The
  waitlist shows arrival order and the host chooses whom to admit.
- Choose **2–12 seats per table** during setup or use **Draw random seats**
  in the control room. A draw randomizes the field. Subsequent buy-ins,
  eliminations, re-entries and undos balance tables automatically. Table
  sizes differ by at most one player. T2 · S3 means table 2, seat 3.
  With seating on, the clock and dashboard show a **Find your seat**
  QR code to the public `/seat/:id` page, where entered players type
  their name to get their table and seat (no PIN, read-only,
  self-refreshing; toggle it in clock options).
- Under **Blind structure** in the control room, use **Edit** on a future
  row to change its duration, blinds or ante. Breaks have duration only.
  Current and elapsed rows are protected.
- In **Buy-in, bounties, starting stack and extra entries**, set the bounty
  contribution and choose **Fixed**, **Mystery** or **Progressive**.
  Use Fixed with a zero contribution to disable bounties.
- **Mystery** draws one random envelope per knockout without replacement.
  Leave prizes blank for a low and high prize per pair of entries, or
  enter a list such as `10, 10, 20, 60` for a $25 contribution. Each full
  group funds another set. Extra entries fund standard envelopes, which
  can form new sets as players join or re-enter. Paid prizes stay paid.
  The control room shows remaining prizes, and the TV announces the last
  draw. Undo reverses the award. The champion gets the last envelope.
- **Progressive knockout** pays half of the eliminated player's current
  bounty in cash. The remainder, including any odd cent, increases the
  eliminator's bounty. Re-entry gives a fresh bounty. Identify the winner
  of every knockout and finalize with one survivor, who collects their own
  bounty. Manual chops and undo across a re-entry are unavailable in PKO.
- Configure **chip values, colours and removal levels** during setup. The
  clock and control room show colour-up reminders. Physical exchanges and
  chip races are handled by the host.
- **Current time** appears on the TV and in the control room even when
  the tournament is paused. Under **Clock appearance**, choose a time
  zone, region and 12- or 24-hour display, or hide the clock. Leaving the
  defaults uses each screen’s own regional settings. Choose a specific
  zone and region to keep all screens consistent. The estimated finish
  uses the same time zone and regional formatting. Set these preferences
  in a profile or during setup under **Tables, chip colours and clock appearance**.
- Choose a **TV theme** and optional club or sponsor name during setup.
  In the control room use **Clock appearance** to preview a theme and
  custom background, countdown and accent colours. **Apply to displays**
  updates all connected clocks while scheduled, running or paused.
  It leaves the timer, seating and template intact. **Reset colours**
  restores the selected theme’s palette. Warnings retain their alert colours.
  Click **Sound off** on the TV to enable tones for level changes and
  warnings at 60 seconds, 10 seconds and each of the final five seconds.
  Sound is local to each screen. When casting, select **Sound on TV**
  and **Voice on TV** before pressing **Cast to TV**.
- **Voice announcements**: click **Voice off** on a clock screen to have
  the browser speak level changes ("Level 8. Blinds 600, 1200. Ante
  1200."), breaks, registration/re-entry closing, the bubble, in the
  money, heads-up, hand-for-hand, and the winner. It uses the device's
  built-in speech synthesis — no audio files, works offline. Enable
  **Voice announcements** in a profile, during setup, or live in the
  control room to highlight the button on every screen as a reminder;
  some browsers require a tap to allow autoplay. Speech rate
  (0.5–2.0×) is set with the profile.
- **Event sounds**: each clock event — level change, break start/end,
  60-second and 10-second/countdown warnings, registration/re-entry
  closing, bubble, in the money, heads-up, hand-for-hand and winner —
  has a per-profile/tournament mode under **Event sounds** in setup:
  *Tone + voice* (default), *Tone only*, *Voice only*, *Custom sound
  only*, *Custom sound + voice*, or *Off*. Upload custom clips under
  **Admin → Sounds** (MP3, WAV, Ogg or M4A, up to 5 MiB each, 64 sounds
  / 24 MiB total; files are identified by content, not extension);
  switching an event away from a custom mode keeps its clip assigned
  for later. The per-screen Sound/Voice buttons remain master gates:
  tone/custom need Sound on for that screen, voice needs Voice on, so
  a Voice-only event is silent on a screen with Sound on but Voice
  off. Custom clips are preloaded so they play without network delay;
  if one fails to decode, the tone plays instead. Sounds are stored
  in the database, travel in exports (referenced sounds with
  profile/tournament exports, the whole library in all-data exports),
  and deleting one unassigns it everywhere, falling its events back
  to tone / tone+voice.
- **Rotating info panels**: the clock's side panel cycles through
  payouts, players (with chip counts when recorded), bounty leaders
  (bounty tournaments) and tournament info (players left, bubble
  distance, average stack, pools) every 10 seconds by default, with dot
  indicators. Set the interval in the profile/setup appearance section,
  or toggle **Rotating panels** live in the control room — off restores
  the static payouts + players stack.
- **Chip counts & deal calculator**: record stacks for the players still
  in under **Chip counts & deal calculator** in the control room (counts
  show on the clock's players panel). **Calculate deal** compares an ICM
  (Malmuth–Harville) split, a chip chop and an even split of the prizes
  for the places still in play, rounded to whole dollars. **Apply …
  & finalize** sets finish positions by chip count and locks the chosen
  payouts. With progressive or mystery bounties the calculator is a
  guide only — unsettled heads/envelopes can't be split cleanly, so
  applying is refused. ICM is exact up to 12 players. If the recorded
  counts don't add up to the chips in play, the calculator warns and
  applying needs an explicit confirmation — stale counts expire when
  chips move (a hunter's count clears on a bust, rebuys/add-ons add to a
  recorded count).
- **Structure planner**: **Plan my structure…** in the blind structure
  editor starts from how many players you expect and how long you want
  to play. Pick a stack depth (turbo ~100, standard ~250 or deep ~400
  big blinds), a level length or let it derive one from the duration,
  ante style and break cadence — then either use your own chip
  denominations or have a set suggested (smallest chip and count are
  yours to choose; the default ladder is 25/100/500/1000/5000). It
  proposes a starting stack and blinds, an exact per-player chip
  breakdown, and the total chips needed for the field including extra
  stacks for re-entries/add-ons — with a warning if that exceeds the
  inventory counts you enter. Blinds grow geometrically to the level
  where the field holds ~20 big blinds in total, snapped to the
  denominations still in play at each level, with colour-up levels
  filled in. The preview is editable and nothing changes until you
  press **Apply plan**; applied levels, denominations and stack then
  save with the profile like any hand-written structure.
- The clock and control room show time to the next break and registration
  cutoff in `h:mm:ss`. Toggle **Show estimated finish** in the control
  room to show or hide the estimate and schedule-end fallback on every
  display. Break and registration countdowns stay visible either way.
  **Estimated finish** uses the end of the first remaining level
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
Mutating calls need the admin cookie when `ADMIN_PIN` is set, and
browser mutations whose `Origin`/`Referer` host does not match the
request host are refused with 403 (CSRF guard; non-browser clients
that send neither header are unaffected). Player `email`/`notes`
fields are only included for admin callers when a PIN is set.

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
GET    /api/seasons/:id/standings.csv  standings spreadsheet download
GET    /api/tournaments                POST /api/tournaments
GET    /api/tournaments/:id            DELETE /api/tournaments/:id
POST   /api/tournaments/:id/duplicate  fresh copy, no entries/results
GET    /api/tournaments/:id/state
GET    /api/tournaments/:id/results.csv  results spreadsheet download
POST   /api/tournaments/:id/clock      {action: start|pause|resume|next_level|
                                        prev_level|set_level|adjust_seconds|
                                        hand_for_hand_on|hand_for_hand_off|
                                        next_hand|finish|cancel, level?, seconds?}
GET    /api/data/export?scope=all      admin JSON download
GET    /api/data/bootstrap/openapi.json  admin starter import schema and examples
POST   /api/data/bootstrap?apply=false   admin starter preview (true to save)
POST   /api/data/import?apply=false    admin JSON preview (true to save;
                                        changed_as_copy=true imports changed
                                        tournaments as copies)
GET    /api/tournaments/:id/desk       admin check-in and waitlist
POST   /api/tournaments/:id/desk       {action: checkin|wait|remove|draw|appearance|edit_level, ...}
POST   /api/tournaments/:id/register   {player_id} or {name} (quick-add)
POST   /api/tournaments/:id/entries    {player_id, kind: rebuy|reentry|surrender|addon}
POST   /api/tournaments/:id/bust       {player_id, eliminated_by_player_id?}
POST   /api/tournaments/:id/undo_bust
POST   /api/tournaments/:id/set_finish {player_id, position}
POST   /api/tournaments/:id/finalize
POST   /api/tournaments/:id/chip_counts {counts: [{player_id, chips}]}
GET    /api/tournaments/:id/deal       ICM / chip-chop / even proposal
POST   /api/tournaments/:id/deal/apply {method: icm|chip_chop|even}
POST   /api/structure/generate         {starting_stack, entries, ...} → levels
GET    /api/branding                   logo status
GET    /api/branding/logo              logo image (ETag/cache headers)
POST   /api/branding/logo              upload logo (raw image body, admin)
DELETE /api/branding/logo              remove logo (admin)
GET    /api/sounds                     sound library list (admin)
POST   /api/sounds?name=Air%20horn     upload sound (raw audio body, admin)
GET    /api/sounds/:id                 sound audio (ETag/range, public for clocks)
DELETE /api/sounds/:id                 delete + unassign everywhere (admin)
GET    /api/features                   module switches {tournaments,cash,credit,seasons,casting,mixed}
GET    /api/cast/devices               admin Cast device discovery (404 unless casting + tournaments)
POST   /api/cast/start                 {device, tournament_id|tv, sound?, voice?} launch DashCast (admin, optional booleans)
POST   /api/cast/stop                  {device?} stop DashCast (admin)
GET    /api/qr.svg?path=/tv            QR code (SVG) for a local path on this host
GET    /api/tournaments/:id/seats      public seat lookup (entered players, table/seat)
GET    /api/credit                     admin credit overview + policy (404 unless --credit)
PUT    /api/credit/settings            admin credit policy
GET    /api/credit/players/:id         admin account + history
PUT    /api/credit/players/:id/account admin credit limit
POST   /api/credit/players/:id/transactions  {kind, amount_cents, note?,
                                        created_at?, tournament_id?, confirm?}
POST   /api/credit/players/:id/transactions/:txn/void  offsetting entry
POST   /api/credit/players/:id/post-interest  post accrued interest
GET    /api/credit/players/:id/statement.txt  admin statement download
GET    /api/credit/statements.txt      admin all statements, combined
POST   /api/credit/players/:id/import-statement  {text, tz_offset_minutes}
GET    /api/tournaments/:id/credit     admin entered players' balances
GET    /api/cash/sessions              admin cash sessions (404 unless cash module)
POST   /api/cash/sessions              {name, stakes_label?, blinds?, buy-in range?, seats?}
GET    /api/cash/sessions/:id          admin session detail + balancing
PATCH  /api/cash/sessions/:id          edit session settings
DELETE /api/cash/sessions/:id          delete an empty session
POST   /api/cash/sessions/:id/seats    {player_id, seat_no?, waitlist?}
POST   /api/cash/sessions/:id/seats/:seat/admit
DELETE /api/cash/sessions/:id/seats/:seat  mark left
POST   /api/cash/sessions/:id/entries  {player_id, kind, amount_cents, chips?, note?, confirm?}
PATCH  /api/cash/sessions/:id/entries/:entry  {amount_cents?, chips?, note?, confirm?, expected_amount_cents?}
POST   /api/cash/sessions/:id/entries/:entry/void
POST   /api/cash/sessions/:id/close    {counted_chips_cents?, confirm?}
POST   /api/cash/sessions/:id/reopen
GET    /api/cash/players/stats         admin per-player cash history summaries
GET    /api/cash/sessions/:id/entries.csv  admin ledger CSV download
GET    /api/cash/sessions/:id/summary.csv  admin per-player summary CSV
GET    /api/cash/sessions/:id/settle   admin settle-up preview
                                        (?mode=host_bank&host_player_id=&absorb_residual=1)
POST   /api/cash/sessions/:id/settle/generate  {mode?, host_player_id?, absorb_residual?, confirm?}
POST   /api/cash/sessions/:id/settle/transfers/:tid/paid  {paid}
POST   /api/cash/sessions/:id/settle/transfers/:tid/record-credit  {confirm?}
GET    /api/cash/sessions/:id/settle.txt  admin text recap
GET    /api/tournaments/:id/payouts    admin cash payouts (finished only)
PUT    /api/tournaments/:id/payouts    {player_id, prize_paid, bounty_paid_cents, revision}
GET    /api/tournaments/:id/settle     admin settle-up preview (finished only)
POST   /api/tournaments/:id/settle/generate
POST   /api/tournaments/:id/settle/transfers/:tid/paid  {paid}
POST   /api/tournaments/:id/settle/transfers/:tid/record-credit  {confirm?}
GET    /api/tournaments/:id/settle.txt admin text recap
GET    /api/mixed/tournaments/:id      admin mixed-night overview (linked + linkable sessions)
POST   /api/mixed/tournaments/:id/cash-sessions  open a cash session linked to the tournament
POST   /api/mixed/tournaments/:id/link    {cash_session_id} link an existing session
POST   /api/mixed/tournaments/:id/unlink  {cash_session_id} unlink (session/ledger kept)
POST   /api/mixed/tournaments/:id/cash-sessions/:sid/seat-busted  seat a busted player in cash
GET    /api/mixed/cash-sessions/:id/combined  admin combined nets (tournament + all linked sessions)
GET    /api/mixed/cash-sessions/:id/settle    admin combined settle-up preview
POST   /api/mixed/cash-sessions/:id/settle/generate  {mode?, host_player_id?, absorb_residual?, confirm?}
POST   /api/mixed/cash-sessions/:id/settle/transfers/:tid/paid  {paid}
POST   /api/mixed/cash-sessions/:id/settle/transfers/:tid/record-credit  {confirm?}
GET    /api/mixed/cash-sessions/:id/settle.txt  admin text recap
WS     /ws/tournaments/:id             full state JSON on connect + every change
POST   /admin/login                    {pin}
POST   /admin/logout                   clear the session cookie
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

## Updates and verifying downloads

**Update banner.** Once a day at most, the server checks whether a
newer release exists and shows a dismissible banner in Admin
linking to it. Nothing is downloaded or installed automatically.
The check is a single unauthenticated HTTPS GET to
`api.github.com/repos/slawlor/poker-clock/releases` with a
`User-Agent: poker-clock/<version>` header — no identifiers, no
usage data, no request body. Redirects are not followed and
proxy environment variables (`ALL_PROXY`/`HTTPS_PROXY`/…) are
ignored, so the request only ever goes directly to that endpoint.
The result is cached in the
database; offline hosts simply never see a banner (failures also
back off for a day). Prereleases are only offered to hosts already
running a prerelease. Turn it off for a fully offline host:

```toml
[updates]
check = false
```

(or `--no-update-check` / `UPDATE_CHECK=false`.)

**Verifying downloads.** The v0.7.0 release workflow provides
`SHA256SUMS` and `SHA256SUMS.sigstore.json`, a keyless
[Sigstore](https://www.sigstore.dev/) signature proving the
checksums were produced by this repo's GitHub Actions release
workflow (no signing keys exist to steal). With
[cosign](https://github.com/sigstore/cosign) installed:

```sh
cosign verify-blob \
  --bundle SHA256SUMS.sigstore.json \
  --certificate-identity-regexp 'https://github.com/slawlor/poker-clock/\.github/workflows/ci\.yml@refs/tags/v.*' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  SHA256SUMS
sha256sum --check --ignore-missing SHA256SUMS
```

(Match the tag in the identity regexp to the release you
downloaded — `v.*` accepts any release tag.) The GHCR image is
signed the same way, by manifest digest:

```sh
cosign verify \
  --certificate-identity-regexp 'https://github.com/slawlor/poker-clock/\.github/workflows/ci\.yml@refs/tags/v.*' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  ghcr.io/slawlor/poker-clock:<version>
```

The binaries and installers themselves are unsigned (no paid
Apple/Microsoft signing certificates), so Windows SmartScreen and
macOS Gatekeeper may ask for a one-time click-through on first
run — *More info → Run anyway* on Windows, right-click → *Open*
(or System Settings → Privacy & Security) on macOS. The checksum
+ signature check above is the stronger guarantee anyway.

**Package managers.** Homebrew, winget and Scoop
manifests live in [`packaging/`](packaging/README.md), with the
one-time tap/bucket/submission steps for the repo owner.

## Architecture

Single Rust binary ([axum](https://github.com/tokio-rs/axum) + tokio,
[rusqlite](https://github.com/rusqlite/rusqlite) with bundled SQLite):

- `src/main.rs` — config, routes, startup
- `src/db.rs` — SQLite schema, migrations and row types
- `src/state.rs` — server-authoritative clock engine (250 ms tick,
  drift-free level advance), live state computation, WebSocket broadcast hub
- `src/money.rs` — payout tables, pool math, points formulas,
  payout/points config validation (unit-tested)
- `src/limits.rs` — input caps enforced at every API/import boundary
- `src/auth.rs` — admin PIN sessions, CSRF and HTTP-admin guards
- `src/api.rs` — JSON API, standings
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
node --test tests/frontend/*.test.mjs
```

`cargo test` runs the unit tests plus the API flow tests in
`tests/api_flows.rs`, which spawn the real binary on an ephemeral port
with an in-memory database and drive full tournament lifecycles over
HTTP (bounty/PKO/mystery flows, hand-for-hand, ICM deals, logo
upload/export/import, structure generation, admin PIN, season
standings), asserting pools, payouts and points at each step.
The frontend tests syntax-check every script in `static/` and
unit-test the pure helpers in `static/app.js`.

CI (`.github/workflows/ci.yml`) checks pushes and pull requests to
`main`: unit/API/CLI/frontend tests, cargo audit, real service-manager
cycles per OS, both Docker storage modes plus the image healthcheck
on amd64 and arm64, the five platform archives, and every installer
(.deb/.rpm/.msi/.pkg) built and put through a real
install/run/uninstall cycle on its native runner. Pushing a `v*` tag
(which must match the Cargo version) publishes the archives,
installers and `SHA256SUMS` as a GitHub Release and the multi-arch
image to GHCR — both only after every check above has passed: the
publish jobs run no repo code, hold the write tokens, and are gated
on the test/audit/package jobs. `:latest` only ever moves forward
to a newer release, and an existing release is never overwritten.
